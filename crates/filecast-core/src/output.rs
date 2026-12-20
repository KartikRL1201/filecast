use crate::presets::{ConflictPolicy, FolderMode, OutputRule};
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResolvedOutput {
    Write { path: PathBuf, existed_before: bool },
    Skip { path: PathBuf },
}

/// Resolves safe, collision-free output paths and tracks reserved/created paths so failed jobs
/// can clean up without ever touching pre-existing user files.
#[derive(Debug, Default)]
pub struct OutputPathResolver {
    reserved: HashSet<PathBuf>,
    created_paths: Vec<PathBuf>,
    created_dirs: Vec<PathBuf>,
}

impl OutputPathResolver {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn resolve(
        &mut self,
        source: &Path,
        target_ext: &str,
        rule: &OutputRule,
    ) -> std::io::Result<ResolvedOutput> {
        let base_dir = match rule.folder_mode {
            FolderMode::NextToSource => source
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or_else(|| Path::new("."))
                .to_path_buf(),
            FolderMode::Subfolder => source
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or_else(|| Path::new("."))
                .join(&rule.subfolder_name),
            FolderMode::Fixed => rule
                .fixed_dir
                .clone()
                .unwrap_or_else(|| PathBuf::from(".")),
        };

        if !base_dir.exists() {
            fs::create_dir_all(&base_dir)?;
            self.created_dirs.push(base_dir.clone());
        }

        let stem = source_stem(source);
        let clean_ext = target_ext.trim_start_matches('.');
        let filename = if clean_ext.is_empty() {
            rule.filename_template
                .replace("{name}", &stem)
                .replace(".{ext}", "")
                .replace("{ext}", "")
        } else {
            rule.filename_template
                .replace("{name}", &stem)
                .replace("{ext}", clean_ext)
        };

        let candidate = base_dir.join(&filename);
        let is_same_as_source = paths_match(source, &candidate);

        if is_same_as_source {
            // Never write directly over the source file during conversion.
            let renamed = self.next_free_path(&base_dir, &stem, clean_ext);
            self.reserved.insert(renamed.clone());
            self.created_paths.push(renamed.clone());
            return Ok(ResolvedOutput::Write {
                path: renamed,
                existed_before: false,
            });
        }

        let exists = candidate.exists() || self.reserved.contains(&candidate);
        if !exists {
            self.reserved.insert(candidate.clone());
            self.created_paths.push(candidate.clone());
            return Ok(ResolvedOutput::Write {
                path: candidate,
                existed_before: false,
            });
        }

        match rule.conflict_policy {
            ConflictPolicy::Skip => Ok(ResolvedOutput::Skip { path: candidate }),
            ConflictPolicy::Overwrite => {
                self.reserved.insert(candidate.clone());
                Ok(ResolvedOutput::Write {
                    path: candidate,
                    existed_before: true,
                })
            }
            ConflictPolicy::Rename => {
                let renamed = self.next_free_path(&base_dir, &stem, clean_ext);
                self.reserved.insert(renamed.clone());
                self.created_paths.push(renamed.clone());
                Ok(ResolvedOutput::Write {
                    path: renamed,
                    existed_before: false,
                })
            }
        }
    }

    /// Removes only paths uniquely created by this resolver (and empty directories it created).
    pub fn rollback(&mut self) {
        for path in self.created_paths.drain(..) {
            if path.is_file() {
                let _ = fs::remove_file(&path);
            } else if path.is_dir() {
                let _ = fs::remove_dir_all(&path);
            }
            self.reserved.remove(&path);
        }
        for dir in self.created_dirs.drain(..).rev() {
            // `remove_dir` succeeds only when empty.
            let _ = fs::remove_dir(&dir);
        }
    }

    fn next_free_path(&self, dir: &Path, stem: &str, ext: &str) -> PathBuf {
        for n in 2..10_000 {
            let name = if ext.is_empty() {
                format!("{stem} ({n})")
            } else {
                format!("{stem} ({n}).{ext}")
            };
            let path = dir.join(name);
            if !path.exists() && !self.reserved.contains(&path) {
                return path;
            }
        }
        dir.join(if ext.is_empty() {
            format!("{stem}-out")
        } else {
            format!("{stem}-out.{ext}")
        })
    }
}

/// Strips compound archive suffixes like `.tar.gz` so `foo.tar.gz` -> stem `foo`.
fn source_stem(path: &Path) -> String {
    if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
        let lower = name.to_ascii_lowercase();
        for compound in [".tar.gz", ".tar.zst", ".tar.bz2", ".tar.xz"] {
            if lower.ends_with(compound) {
                return name[..name.len() - compound.len()].to_string();
            }
        }
    }
    path.file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("output")
        .to_string()
}

fn paths_match(a: &Path, b: &Path) -> bool {
    match (fs::canonicalize(a), fs::canonicalize(b)) {
        (Ok(ca), Ok(cb)) => ca == cb,
        _ => a == b,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn never_overwrites_source_and_renames_collisions() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("photo.png");
        fs::write(&src, b"orig").unwrap();

        let mut resolver = OutputPathResolver::new();
        let rule = OutputRule::default();

        // Same extension must not collide with source.
        let r1 = resolver.resolve(&src, "png", &rule).unwrap();
        let p1 = match r1 {
            ResolvedOutput::Write { path, .. } => path,
            _ => panic!("expected write"),
        };
        assert_eq!(p1.file_name().unwrap(), "photo (2).png");

        // Second reservation avoids first reserved path even before file exists on disk.
        let r2 = resolver.resolve(&src, "png", &rule).unwrap();
        let p2 = match r2 {
            ResolvedOutput::Write { path, .. } => path,
            _ => panic!("expected write"),
        };
        assert_eq!(p2.file_name().unwrap(), "photo (3).png");
    }

    #[test]
    fn subfolder_creation_and_rollback_leaves_existing_files() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("doc.md");
        fs::write(&src, b"# hi").unwrap();

        let rule = OutputRule {
            folder_mode: FolderMode::Subfolder,
            subfolder_name: "out".into(),
            ..Default::default()
        };

        let mut resolver = OutputPathResolver::new();
        let out = resolver.resolve(&src, "html", &rule).unwrap();
        let out_path = match out {
            ResolvedOutput::Write { path, .. } => path,
            _ => panic!("expected write"),
        };
        fs::write(&out_path, b"<h1>hi</h1>").unwrap();
        assert!(out_path.exists());

        resolver.rollback();
        assert!(!out_path.exists());
        assert!(!dir.path().join("out").exists());
        assert!(src.exists());
    }

    #[test]
    fn handles_compound_tar_gz_stem() {
        assert_eq!(source_stem(Path::new("/tmp/backup.tar.gz")), "backup");
        assert_eq!(source_stem(Path::new("/tmp/photo.jpg")), "photo");
    }
}
