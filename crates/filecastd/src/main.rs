mod evdev_trigger;
mod watch;

use anyhow::{Context, Result, bail};
use clap::Parser;
use filecast_core::config::Config;
use filecast_core::job::{ConversionOptions, JobRequest, JobResult};
use filecast_core::presets::OutputRule;
use filecast_platform::history::{HistoryEntry, append_entry};
use filecast_platform::ipc::{IpcRequest, IpcResponse};
use filecast_platform::paths::{
    ensure_private_dir, lock_path, runtime_dir, runtime_socket_path, xdg_cache_home,
};
use rustix::fs::{FlockOperation, flock};
use serde::Deserialize;
use std::fs::{self, File};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, RwLock};
use std::time::{Duration, SystemTime};

#[derive(Parser)]
#[command(name = "filecastd", version, about = "Ultra-low-RAM daemon for FileCast")]
struct Cli {
    /// Path to custom config.toml
    #[arg(long)]
    config: Option<PathBuf>,

    /// Disable global evdev Ctrl+drag listener even if /dev/input is readable
    #[arg(long)]
    no_evdev: bool,
}

#[derive(Debug, Deserialize)]
struct DonutSelectionJson {
    cancelled: bool,
    preset_id: Option<String>,
    target_format: Option<String>,
    #[serde(default)]
    files: Vec<PathBuf>,
}

struct DaemonState {
    config: RwLock<Config>,
    config_path: Option<PathBuf>,
    paused: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
    donut_open: AtomicBool,
    evdev_active: AtomicBool,
    active_jobs: AtomicU64,
    completed_jobs: AtomicU64,
    failed_jobs: AtomicU64,
}

fn sibling_binary(name: &str) -> PathBuf {
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        let candidate = dir.join(name);
        if candidate.is_file() {
            return candidate;
        }
    }
    PathBuf::from(name)
}

fn notify(summary: &str, body: &str) {
    let _ = Command::new("notify-send")
        .args(["-a", "FileCast", "-t", "3500", summary, body])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
}

fn cleanup_stale_work_dirs() {
    let Some(cache) = xdg_cache_home() else {
        return;
    };
    let work = cache.join("filecast").join("work");
    let Ok(entries) = fs::read_dir(&work) else {
        return;
    };
    let max_age = Duration::from_secs(24 * 3600);
    let now = SystemTime::now();
    for entry in entries.flatten() {
        if let Ok(meta) = entry.metadata()
            && let Ok(modified) = meta.modified()
            && now.duration_since(modified).is_ok_and(|age| age > max_age)
        {
            let p = entry.path();
            if p.is_dir() {
                let _ = fs::remove_dir_all(p);
            }
        }
    }
}

fn launch_donut_and_convert(state: Arc<DaemonState>, files: Vec<PathBuf>, drag: bool) {
    // Prevent stacking multiple donuts at once.
    if state
        .donut_open
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return;
    }

    std::thread::spawn(move || {
        let donut_bin = sibling_binary("filecast-donut");
        let mut cmd = Command::new(&donut_bin);
        cmd.arg("--json");
        if let Some(cfg_path) = &state.config_path {
            cmd.args(["--config", &cfg_path.to_string_lossy()]);
        }
        if drag {
            cmd.arg("--drag");
        } else {
            cmd.arg("--files");
            for f in &files {
                cmd.arg(f);
            }
        }

        let output = cmd.stdout(Stdio::piped()).stderr(Stdio::piped()).output();
        state.donut_open.store(false, Ordering::SeqCst);

        let Ok(out) = output else {
            eprintln!("filecastd: failed to launch {}", donut_bin.display());
            return;
        };
        if !out.status.success() {
            let err = String::from_utf8_lossy(&out.stderr);
            eprintln!(
                "filecastd: filecast-donut exited with {}: {}",
                out.status,
                err.trim()
            );
            return;
        }
        let stdout = String::from_utf8_lossy(&out.stdout);
        let Ok(sel) = serde_json::from_str::<DonutSelectionJson>(stdout.trim()) else {
            return;
        };
        if sel.cancelled {
            return;
        }
        let target_files = if sel.files.is_empty() { files } else { sel.files };
        let Some(target_format) = sel.target_format else {
            return;
        };
        if target_files.is_empty() {
            return;
        }

        let (combine, quality, grayscale, output_rule) = {
            let cfg = state.config.read().unwrap();
            let preset = sel.preset_id.as_deref().and_then(|id| cfg.preset_by_id(id));
            (
                preset.is_some_and(|p| p.combine),
                preset.and_then(|p| p.quality),
                preset.is_some_and(|p| p.grayscale),
                preset
                    .and_then(|p| p.output.clone())
                    .unwrap_or_else(|| cfg.output.clone()),
            )
        };

        run_worker(
            state,
            JobRequest {
                inputs: target_files,
                target_format,
                options: ConversionOptions {
                    quality,
                    grayscale,
                    combine,
                    ..Default::default()
                },
                output: output_rule,
            },
        );
    });
}

fn run_worker(state: Arc<DaemonState>, req: JobRequest) {
    state.active_jobs.fetch_add(1, Ordering::Relaxed);
    let target_label = req.target_format.to_ascii_uppercase();
    let count = req.inputs.len();

    let worker_bin = sibling_binary("filecast");
    let mut cmd = Command::new(&worker_bin);
    if let Some(cfg_path) = &state.config_path {
        cmd.args(["--config", &cfg_path.to_string_lossy()]);
    }
    cmd.arg("worker")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());

    let res = (|| -> Result<JobResult> {
        let mut child = cmd.spawn().context("failed to spawn filecast worker")?;
        if let Some(mut stdin) = child.stdin.take() {
            let payload = serde_json::to_string(&req)?;
            stdin.write_all(payload.as_bytes())?;
        }
        let output = child.wait_with_output()?;
        if !output.status.success() {
            bail!("worker exited with {}", output.status);
        }
        Ok(serde_json::from_slice(&output.stdout)?)
    })();

    state.active_jobs.fetch_sub(1, Ordering::Relaxed);

    match res {
        Ok(job_res) => {
            for o in &job_res.outcomes {
                append_entry(&HistoryEntry::now(
                    vec![o.input.clone()],
                    o.outputs.clone(),
                    req.target_format.clone(),
                    o.route.clone(),
                    o.error.clone(),
                ));
            }
            let errs: Vec<&str> = job_res
                .outcomes
                .iter()
                .filter_map(|o| o.error.as_deref())
                .collect();
            if errs.is_empty() {
                state.completed_jobs.fetch_add(1, Ordering::Relaxed);
                let msg = if count == 1 {
                    format!("Converted to {target_label}")
                } else {
                    format!("Converted {count} files to {target_label}")
                };
                notify("FileCast", &msg);
            } else {
                state.failed_jobs.fetch_add(1, Ordering::Relaxed);
                notify("FileCast Error", errs[0]);
            }
        }
        Err(e) => {
            state.failed_jobs.fetch_add(1, Ordering::Relaxed);
            notify("FileCast Error", &e.to_string());
        }
    }
}

fn handle_client(mut stream: UnixStream, state: &Arc<DaemonState>) {
    let mut line = String::new();
    let Ok(read_stream) = stream.try_clone() else {
        return;
    };
    let mut reader = BufReader::new(read_stream);
    if reader.read_line(&mut line).is_err() || line.trim().is_empty() {
        return;
    }

    let req: IpcRequest = match serde_json::from_str(&line) {
        Ok(r) => r,
        Err(e) => {
            write_response(
                &mut stream,
                &IpcResponse::Error {
                    message: format!("invalid request: {e}"),
                },
            );
            return;
        }
    };

    let resp = match req {
        IpcRequest::Ping => IpcResponse::Ok {
            message: "pong".into(),
        },
        IpcRequest::Status => IpcResponse::Status {
            paused: state.paused.load(Ordering::Relaxed),
            active_jobs: state.active_jobs.load(Ordering::Relaxed),
            completed_jobs: state.completed_jobs.load(Ordering::Relaxed),
            failed_jobs: state.failed_jobs.load(Ordering::Relaxed),
            donut_open: state.donut_open.load(Ordering::Relaxed),
            evdev_active: state.evdev_active.load(Ordering::Relaxed),
            version: env!("CARGO_PKG_VERSION").into(),
        },
        IpcRequest::ShowDonut { files, drag } => {
            launch_donut_and_convert(Arc::clone(state), files, drag);
            IpcResponse::Ok {
                message: "donut launched".into(),
            }
        }
        IpcRequest::StartJob {
            files,
            target_format,
            combine,
            quality,
            grayscale,
        } => {
            let output_rule: OutputRule = state.config.read().unwrap().output.clone();
            let st = Arc::clone(state);
            std::thread::spawn(move || {
                run_worker(
                    st,
                    JobRequest {
                        inputs: files,
                        target_format,
                        options: ConversionOptions {
                            quality,
                            grayscale,
                            combine,
                            ..Default::default()
                        },
                        output: output_rule,
                    },
                );
            });
            IpcResponse::Ok {
                message: "job queued".into(),
            }
        }
        IpcRequest::TogglePause => {
            let next = !state.paused.load(Ordering::Relaxed);
            state.paused.store(next, Ordering::Relaxed);
            IpcResponse::Ok {
                message: if next { "paused".into() } else { "resumed".into() },
            }
        }
        IpcRequest::SetPaused { paused } => {
            state.paused.store(paused, Ordering::Relaxed);
            IpcResponse::Ok {
                message: if paused { "paused".into() } else { "resumed".into() },
            }
        }
        IpcRequest::ReloadConfig => match Config::load_or_default(state.config_path.as_deref()) {
            Ok(cfg) => {
                *state.config.write().unwrap() = cfg;
                IpcResponse::Ok {
                    message: "config reloaded".into(),
                }
            }
            Err(e) => IpcResponse::Error {
                message: e.to_string(),
            },
        },
        IpcRequest::Shutdown => {
            state.stop.store(true, Ordering::SeqCst);
            IpcResponse::Ok {
                message: "shutting down".into(),
            }
        }
    };

    write_response(&mut stream, &resp);
}

fn write_response(stream: &mut UnixStream, resp: &IpcResponse) {
    if let Ok(mut json) = serde_json::to_string(resp) {
        json.push('\n');
        let _ = stream.write_all(json.as_bytes());
        let _ = stream.flush();
    }
}

fn acquire_lock(path: &Path) -> Result<File> {
    if let Some(parent) = path.parent() {
        ensure_private_dir(parent)?;
    }
    let file = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(path)?;
    flock(&file, FlockOperation::NonBlockingLockExclusive)
        .context("another filecastd instance is already running")?;
    Ok(file)
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    let rt = runtime_dir();
    ensure_private_dir(&rt)?;

    let _lock = acquire_lock(&lock_path())?;
    cleanup_stale_work_dirs();

    let cfg = Config::load_or_default(cli.config.as_deref())
        .context("failed to load FileCast configuration")?;
    let trigger_cfg = cfg.trigger.clone();
    let watch_rules = cfg.watch.clone();

    let state = Arc::new(DaemonState {
        config: RwLock::new(cfg),
        config_path: cli.config,
        paused: Arc::new(AtomicBool::new(false)),
        stop: Arc::new(AtomicBool::new(false)),
        donut_open: AtomicBool::new(false),
        evdev_active: AtomicBool::new(false),
        active_jobs: AtomicU64::new(0),
        completed_jobs: AtomicU64::new(0),
        failed_jobs: AtomicU64::new(0),
    });

    if !cli.no_evdev {
        let trig_state = Arc::clone(&state);
        let active = evdev_trigger::spawn_listener(
            trigger_cfg,
            Arc::clone(&state.paused),
            Arc::clone(&state.stop),
            move || launch_donut_and_convert(Arc::clone(&trig_state), Vec::new(), true),
        );
        state.evdev_active.store(active, Ordering::Relaxed);
        if active {
            eprintln!("filecastd: evdev drag listener active");
        } else {
            eprintln!("filecastd: evdev inactive (no readable /dev/input/event* devices)");
        }
    }

    if !watch_rules.is_empty() {
        let w_state = Arc::clone(&state);
        watch::spawn_watchers(
            watch_rules,
            Arc::clone(&state.paused),
            Arc::clone(&state.stop),
            move |path, rule| {
                let output_rule = w_state.config.read().unwrap().output.clone();
                let st = Arc::clone(&w_state);
                std::thread::spawn(move || {
                    run_worker(
                        st,
                        JobRequest {
                            inputs: vec![path],
                            target_format: rule.target_format,
                            options: ConversionOptions {
                                quality: rule.quality,
                                ..Default::default()
                            },
                            output: output_rule,
                        },
                    );
                });
            },
        );
        eprintln!("filecastd: watch folders active");
    }

    let sock_path = runtime_socket_path();
    if sock_path.exists() {
        let _ = fs::remove_file(&sock_path);
    }
    let listener = UnixListener::bind(&sock_path)
        .with_context(|| format!("failed to bind {}", sock_path.display()))?;
    let _ = fs::set_permissions(&sock_path, fs::Permissions::from_mode(0o600));
    listener.set_nonblocking(true)?;

    eprintln!("filecastd: listening on {}", sock_path.display());

    while !state.stop.load(Ordering::SeqCst) {
        match listener.accept() {
            Ok((stream, _)) => {
                let _ = stream.set_nonblocking(false);
                handle_client(stream, &state);
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(e) => {
                eprintln!("filecastd: accept error: {e}");
                std::thread::sleep(Duration::from_millis(50));
            }
        }
    }

    let _ = fs::remove_file(&sock_path);
    eprintln!("filecastd: stopped cleanly");
    Ok(())
}
