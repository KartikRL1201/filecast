use crate::paths::xdg_data_home;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum TrashError {
    #[error("file not found: {0}")]
    NotFound(PathBuf),
    #[error("could not locate XDG Trash directory")]
    NoTrashDir,
    #[error("failed to move file to Trash: {0}")]
    Io(#[from] std::io::Error),
}

/// Moves `path` to the user's freedesktop Trash (`$XDG_DATA_HOME/Trash`) with a `.trashinfo` file.
/// Never hard-deletes the file.
pub fn move_to_trash(path: &Path) -> Result<PathBuf, TrashError> {
    move_to_trash_root(
        path,
        &xdg_data_home().ok_or(TrashError::NoTrashDir)?.join("Trash"),
    )
}

pub fn move_to_trash_root(path: &Path, trash_root: &Path) -> Result<PathBuf, TrashError> {
    if !path.exists() {
        return Err(TrashError::NotFound(path.to_path_buf()));
    }
    let abs = fs::canonicalize(path)?;
    let files_dir = trash_root.join("files");
    let info_dir = trash_root.join("info");
    fs::create_dir_all(&files_dir)?;
    fs::create_dir_all(&info_dir)?;

    let orig_name = abs
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("file");
    let (target_name, dest) = unique_trash_name(&files_dir, orig_name);
    let info_path = info_dir.join(format!("{target_name}.trashinfo"));

    // Write `.trashinfo` first (spec requires recording original path and deletion time).
    let timestamp = unix_seconds();
    let encoded_path = percent_encode_path(&abs.to_string_lossy());
    let info_content = format!(
        "[Trash Info]\nPath={encoded_path}\nDeletionDate={}\n",
        format_utc_basic(timestamp)
    );
    fs::write(&info_path, info_content)?;

    // Fast path: atomic rename on the same filesystem. Fallback: copy + remove.
    if let Err(err) = fs::rename(&abs, &dest) {
        if err.raw_os_error() == Some(18 /* EXDEV */) {
            fs::copy(&abs, &dest)?;
            fs::remove_file(&abs)?;
        } else {
            let _ = fs::remove_file(&info_path);
            return Err(TrashError::Io(err));
        }
    }

    Ok(dest)
}

fn unique_trash_name(files_dir: &Path, name: &str) -> (String, PathBuf) {
    let candidate = files_dir.join(name);
    if !candidate.exists() {
        return (name.to_string(), candidate);
    }
    for n in 2..10_000 {
        let alt = format!("{name}.{n}");
        let p = files_dir.join(&alt);
        if !p.exists() {
            return (alt, p);
        }
    }
    let ts = unix_seconds();
    let alt = format!("{name}.{ts}");
    (alt.clone(), files_dir.join(alt))
}

fn percent_encode_path(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    for b in path.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'/' | b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn unix_seconds() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

/// Converts Unix seconds into `YYYY-MM-DDTHH:MM:SS` (UTC) without pulling in `chrono`/`time`.
fn format_utc_basic(secs: u64) -> String {
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let hour = rem / 3_600;
    let min = (rem % 3_600) / 60;
    let sec = rem % 60;

    // Howard Hinnant's civil_from_days algorithm.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if m <= 2 { y + 1 } else { y };

    format!("{year:04}-{m:02}-{d:02}T{hour:02}:{min:02}:{sec:02}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moves_file_to_trash_with_valid_trashinfo() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("my file.txt");
        fs::write(&src, "bye").unwrap();
        let trash = dir.path().join("Trash");

        let dest = move_to_trash_root(&src, &trash).unwrap();
        assert!(!src.exists());
        assert!(dest.exists());
        assert_eq!(fs::read_to_string(&dest).unwrap(), "bye");

        let info = fs::read_to_string(trash.join("info").join("my file.txt.trashinfo")).unwrap();
        assert!(info.starts_with("[Trash Info]\nPath="));
        assert!(info.contains("my%20file.txt"));
        assert!(info.contains("DeletionDate=20"));
    }
}
