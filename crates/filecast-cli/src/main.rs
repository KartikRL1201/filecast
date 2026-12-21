use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand};
use filecast_core::config::{Config, DEFAULT_CONFIG_TOML, default_config_path};
use filecast_core::formats::FormatRegistry;
use filecast_core::job::{ConversionOptions, JobRequest};
use filecast_core::planner::PlanRequest;
use filecast_core::presets::{ConflictPolicy, FolderMode};
use filecast_engines::EngineRegistry;
use filecast_platform::ipc::{IpcRequest, IpcResponse, send_request};
use std::fs;
use std::io::{self, Read};
use std::path::PathBuf;

#[derive(Parser)]
#[command(
    name = "filecast",
    version,
    about = "Ultra-lightweight Rust file converter inspired by Filee"
)]
struct Cli {
    /// Path to a custom config.toml file
    #[arg(long, global = true)]
    config: Option<PathBuf>,

    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Convert one or more files to a target format
    Convert {
        /// Input file(s) or directories
        #[arg(required = true)]
        inputs: Vec<PathBuf>,

        /// Target format (e.g., png, webp, jpg, pdf, zip, tar.gz, yaml, html, folder)
        #[arg(short, long)]
        to: String,

        /// Output directory (defaults to next to source)
        #[arg(short, long)]
        output_dir: Option<PathBuf>,

        /// Encoding quality (1-100, used by JPEG/ImageMagick)
        #[arg(short, long)]
        quality: Option<u8>,

        /// Resize width in pixels (preserves aspect ratio if height omitted)
        #[arg(long)]
        width: Option<u32>,

        /// Resize height in pixels (preserves aspect ratio if width omitted)
        #[arg(long)]
        height: Option<u32>,

        /// Rasterization DPI for vector sources (default 96)
        #[arg(long)]
        dpi: Option<u32>,

        /// Convert images to grayscale
        #[arg(long)]
        grayscale: bool,

        /// Combine all inputs into a single output file (e.g., ZIP, TAR.GZ, merged PDF)
        #[arg(long)]
        combine: bool,

        /// Overwrite existing output files (never overwrites the source file directly)
        #[arg(long, conflicts_with = "skip")]
        overwrite: bool,

        /// Skip files whose output path already exists
        #[arg(long)]
        skip: bool,

        /// Print machine-readable JSON result
        #[arg(long)]
        json: bool,
    },

    /// Show the planned conversion route between two formats
    Routes { from: String, to: String },

    /// List all target formats reachable from a source format
    Targets { from: String },

    /// List built-in and detected external conversion engines
    Engines,

    /// Download & SHA-256 verify an optional external engine (7z, rhwp, pandoc, exiftool, calibre)
    InstallEngine { name: String },

    /// List known file formats grouped by category
    Formats,

    /// Inspect or initialize ~/.config/filecast/config.toml
    Config {
        /// Print the resolved config path
        #[arg(long)]
        path: bool,

        /// Write the default config.toml if it does not already exist
        #[arg(long)]
        init: bool,
    },

    /// Open the donut menu for the given files (uses filecastd if running, else runs standalone)
    Show {
        /// Files to convert
        #[arg(required = true)]
        inputs: Vec<PathBuf>,
    },

    /// Query filecastd daemon status
    Status,

    /// Pause or resume filecastd global drag triggers
    Pause,

    /// Reload config.toml in the running filecastd daemon
    Reload,

    /// Gracefully stop the running filecastd daemon
    Quit,

    /// Show recent conversion history
    History {
        /// Maximum number of entries to show
        #[arg(short, long, default_value_t = 20)]
        limit: usize,
    },

    /// Internal worker mode: reads a JobRequest JSON on stdin, outputs JobResult JSON on stdout
    Worker,
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    let cfg = Config::load_or_default(cli.config.as_deref())
        .context("failed to load FileCast configuration")?;
    let registry = EngineRegistry::with_defaults();

    match cli.command {
        Commands::Convert {
            inputs,
            to,
            output_dir,
            quality,
            width,
            height,
            dpi,
            grayscale,
            combine,
            overwrite,
            skip,
            json,
        } => {
            let mut output_rule = cfg.output.clone();
            if let Some(dir) = output_dir {
                output_rule.folder_mode = FolderMode::Fixed;
                output_rule.fixed_dir = Some(dir);
            }
            if overwrite {
                output_rule.conflict_policy = ConflictPolicy::Overwrite;
            } else if skip {
                output_rule.conflict_policy = ConflictPolicy::Skip;
            }

            let req = JobRequest {
                inputs,
                target_format: to,
                options: ConversionOptions {
                    quality,
                    resize_width: width,
                    resize_height: height,
                    dpi,
                    grayscale,
                    combine,
                    ..Default::default()
                },
                output: output_rule,
            };

            let result = registry.execute_job(&req, &cfg.general.engine_priority);
            if json {
                println!("{}", serde_json::to_string_pretty(&result)?);
            } else {
                let mut had_error = false;
                for o in &result.outcomes {
                    if let Some(err) = &o.error {
                        had_error = true;
                        eprintln!("ERR  {}: {err}", o.input.display());
                    } else if o.skipped {
                        println!("SKIP {} (exists: {})", o.input.display(), o.outputs[0].display());
                    } else {
                        let out_list: Vec<String> =
                            o.outputs.iter().map(|p| p.display().to_string()).collect();
                        println!(
                            "OK   {} -> {}  [{}]",
                            o.input.display(),
                            out_list.join(", "),
                            o.route.join(" | ")
                        );
                    }
                }
                if had_error {
                    std::process::exit(1);
                }
            }
        }

        Commands::Routes { from, to } => {
            let src = FormatRegistry::resolve(&from)
                .map(|f| f.id)
                .unwrap_or(&from);
            let dst = FormatRegistry::resolve(&to).map(|f| f.id).unwrap_or(&to);
            let planner = registry.planner(&cfg.general.engine_priority);
            let source_is_image = FormatRegistry::by_id(src)
                .is_some_and(|f| f.category == filecast_core::FormatCategory::Image);

            match planner.plan(
                src,
                dst,
                PlanRequest {
                    source_is_image,
                    ..Default::default()
                },
            ) {
                Some(route) => {
                    println!("Route {src} -> {dst} (total cost {}):", route.total_cost);
                    for (i, step) in route.steps.iter().enumerate() {
                        println!(
                            "  {}. {} -> {} via {} (edge {}, effective {})",
                            i + 1,
                            step.from,
                            step.to,
                            step.engine_id,
                            step.edge_cost,
                            step.total_step_cost
                        );
                    }
                }
                None => bail!("no conversion route found from '{src}' to '{dst}'"),
            }
        }

        Commands::Targets { from } => {
            let src = FormatRegistry::resolve(&from)
                .map(|f| f.id)
                .unwrap_or(&from);
            let planner = registry.planner(&cfg.general.engine_priority);
            let source_is_image = FormatRegistry::by_id(src)
                .is_some_and(|f| f.category == filecast_core::FormatCategory::Image);
            let targets = planner.reachable_targets(
                src,
                PlanRequest {
                    source_is_image,
                    ..Default::default()
                },
            );
            if targets.is_empty() {
                println!("No reachable target formats from '{src}'.");
            } else {
                println!("Reachable from '{src}' ({}):", targets.len());
                println!("  {}", targets.join(", "));
            }
        }

        Commands::Engines => {
            for eng in registry.all() {
                let status = if eng.is_available() { "ready" } else { "missing" };
                println!(
                    "{:<12} [{:<7}] {:>3} edges  {}",
                    eng.id(),
                    status,
                    eng.edges().len(),
                    eng.description()
                );
            }
        }

        Commands::InstallEngine { name } => {
            match filecast_engines::installer::install_engine(&name) {
                Ok(dir) => println!("Installed '{name}' into {}", dir.display()),
                Err(e) => bail!("{e}"),
            }
        }

        Commands::Formats => {
            for fmt in FormatRegistry::ALL {
                if fmt.extensions.is_empty() {
                    continue;
                }
                println!(
                    "{:<10} {:<14} {}",
                    fmt.id,
                    format!("{:?}", fmt.category).to_lowercase(),
                    fmt.extensions.join(", ")
                );
            }
        }

        Commands::Config { path, init } => {
            let cfg_path = cli
                .config
                .or_else(default_config_path)
                .context("could not determine config path")?;
            if init {
                if cfg_path.exists() {
                    println!("Config already exists: {}", cfg_path.display());
                } else {
                    if let Some(parent) = cfg_path.parent() {
                        fs::create_dir_all(parent)?;
                    }
                    fs::write(&cfg_path, DEFAULT_CONFIG_TOML)?;
                    println!("Wrote default config: {}", cfg_path.display());
                }
            } else if path {
                println!("{}", cfg_path.display());
            } else if cfg_path.exists() {
                print!("{}", fs::read_to_string(&cfg_path)?);
            } else {
                print!("{DEFAULT_CONFIG_TOML}");
            }
        }

        Commands::Show { inputs } => {
            if let Ok(IpcResponse::Ok { .. }) = send_request(&IpcRequest::ShowDonut {
                files: inputs.clone(),
                drag: false,
            }) {
                return Ok(());
            }

            // Fallback when filecastd is not running: invoke sibling filecast-donut directly and
            // convert right here.
            let donut_bin = std::env::current_exe()
                .ok()
                .and_then(|p| p.parent().map(|d| d.join("filecast-donut")))
                .filter(|p| p.is_file())
                .unwrap_or_else(|| PathBuf::from("filecast-donut"));

            let mut cmd = std::process::Command::new(&donut_bin);
            cmd.arg("--json").arg("--files");
            for f in &inputs {
                cmd.arg(f);
            }
            let out = cmd
                .output()
                .with_context(|| format!("failed to launch {}", donut_bin.display()))?;
            if !out.status.success() {
                bail!("filecast-donut exited with {}", out.status);
            }
            let val: serde_json::Value = serde_json::from_slice(&out.stdout)?;
            if val.get("cancelled").and_then(|v| v.as_bool()).unwrap_or(true) {
                return Ok(());
            }
            let target = val
                .get("target_format")
                .and_then(|v| v.as_str())
                .context("donut selection missing target_format")?;
            let preset = val
                .get("preset_id")
                .and_then(|v| v.as_str())
                .and_then(|id| cfg.preset_by_id(id));

            let req = JobRequest {
                inputs,
                target_format: target.to_string(),
                options: ConversionOptions {
                    quality: preset.and_then(|p| p.quality),
                    grayscale: preset.is_some_and(|p| p.grayscale),
                    combine: preset.is_some_and(|p| p.combine),
                    ..Default::default()
                },
                output: preset
                    .and_then(|p| p.output.clone())
                    .unwrap_or_else(|| cfg.output.clone()),
            };
            let result = registry.execute_job(&req, &cfg.general.engine_priority);
            for o in &result.outcomes {
                if let Some(err) = &o.error {
                    eprintln!("ERR  {}: {err}", o.input.display());
                } else if !o.skipped {
                    println!(
                        "OK   {} -> {}  [{}]",
                        o.input.display(),
                        o.outputs
                            .iter()
                            .map(|p| p.display().to_string())
                            .collect::<Vec<_>>()
                            .join(", "),
                        o.route.join(" | ")
                    );
                }
            }
        }

        Commands::Status => match send_request(&IpcRequest::Status)? {
            IpcResponse::Status {
                paused,
                active_jobs,
                completed_jobs,
                failed_jobs,
                donut_open,
                evdev_active,
                version,
            } => {
                println!(
                    "filecastd {version} | {} | evdev: {} | donut: {} | jobs: {} active, {} done, {} failed",
                    if paused { "paused" } else { "running" },
                    if evdev_active { "on" } else { "off" },
                    if donut_open { "open" } else { "closed" },
                    active_jobs,
                    completed_jobs,
                    failed_jobs
                );
            }
            other => println!("{other:?}"),
        },

        Commands::Pause => match send_request(&IpcRequest::TogglePause)? {
            IpcResponse::Ok { message } => println!("{message}"),
            IpcResponse::Error { message } => bail!("{message}"),
            _ => {}
        },

        Commands::Reload => match send_request(&IpcRequest::ReloadConfig)? {
            IpcResponse::Ok { message } => println!("{message}"),
            IpcResponse::Error { message } => bail!("{message}"),
            _ => {}
        },

        Commands::Quit => match send_request(&IpcRequest::Shutdown)? {
            IpcResponse::Ok { message } => println!("{message}"),
            IpcResponse::Error { message } => bail!("{message}"),
            _ => {}
        },

        Commands::History { limit } => {
            let entries = filecast_platform::history::read_recent(limit);
            if entries.is_empty() {
                println!("No conversion history yet.");
            } else {
                for e in entries {
                    let status = if e.error.is_some() { "ERR " } else { "OK  " };
                    let inp = e
                        .inputs
                        .first()
                        .map(|p| p.display().to_string())
                        .unwrap_or_default();
                    let route = e.route.join(" | ");
                    if let Some(err) = e.error {
                        println!("{status} {inp} -> {}  ({err})", e.target_format);
                    } else {
                        println!("{status} {inp} -> {}  [{route}]", e.target_format);
                    }
                }
            }
        }

        Commands::Worker => {
            let mut input = String::new();
            io::stdin().read_to_string(&mut input)?;
            let req: JobRequest = serde_json::from_str(&input)
                .context("invalid JobRequest JSON passed to `filecast worker`")?;
            let result = registry.execute_job(&req, &cfg.general.engine_priority);
            println!("{}", serde_json::to_string(&result)?);
        }
    }

    Ok(())
}
