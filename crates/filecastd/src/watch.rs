use filecast_core::config::WatchRule;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime};

#[derive(Clone, Copy, PartialEq, Eq)]
struct FileSig {
    len: u64,
    modified: Option<SystemTime>,
}

/// Spawns a lightweight polling folder watcher ONLY when at least one `[[watch]]` rule is
/// configured. Waits one poll cycle for size/mtime to settle before firing so partially written
/// downloads are never converted prematurely.
pub fn spawn_watchers<F>(
    rules: Vec<WatchRule>,
    paused: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
    on_file: F,
) -> bool
where
    F: Fn(PathBuf, WatchRule) + Send + 'static,
{
    if rules.is_empty() {
        return false;
    }

    std::thread::Builder::new()
        .name("filecast-watch".into())
        .spawn(move || {
            let mut pending: HashMap<PathBuf, FileSig> = HashMap::new();
            let mut done: HashSet<(PathBuf, u64)> = HashSet::new();

            // Seed pre-existing files so starting the daemon never re-converts old files.
            for rule in &rules {
                if let Ok(entries) = fs::read_dir(&rule.dir) {
                    for entry in entries.flatten() {
                        let p = entry.path();
                        if let Ok(meta) = entry.metadata()
                            && meta.is_file()
                        {
                            done.insert((p, meta.len()));
                        }
                    }
                }
            }

            while !stop.load(Ordering::Relaxed) {
                std::thread::sleep(Duration::from_secs(2));
                if paused.load(Ordering::Relaxed) {
                    continue;
                }

                for rule in &rules {
                    let Ok(entries) = fs::read_dir(&rule.dir) else {
                        continue;
                    };
                    for entry in entries.flatten() {
                        let path = entry.path();
                        let Ok(meta) = entry.metadata() else {
                            continue;
                        };
                        if !meta.is_file() {
                            continue;
                        }
                        if !rule.extensions.is_empty() {
                            let ext = path
                                .extension()
                                .and_then(|e| e.to_str())
                                .unwrap_or("")
                                .to_ascii_lowercase();
                            if !rule.extensions.iter().any(|x| x.eq_ignore_ascii_case(&ext)) {
                                continue;
                            }
                        }
                        let sig = FileSig {
                            len: meta.len(),
                            modified: meta.modified().ok(),
                        };
                        if done.contains(&(path.clone(), sig.len)) {
                            continue;
                        }
                        if pending.get(&path) == Some(&sig) {
                            pending.remove(&path);
                            done.insert((path.clone(), sig.len));
                            on_file(path, rule.clone());
                        } else {
                            pending.insert(path, sig);
                        }
                    }
                }
            }
        })
        .is_ok()
}
