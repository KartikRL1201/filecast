use std::env;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Debug, Clone, Copy)]
pub struct DownloadableEngine {
    pub id: &'static str,
    pub version: &'static str,
    pub url: &'static str,
    pub sha256: &'static str,
    pub archive_ext: &'static str,
    pub binaries: &'static [&'static str],
}

/// Pinned Linux x86_64 engine releases matching Filee's `engines.json`.
pub const DOWNLOADABLE_ENGINES: &[DownloadableEngine] = &[
    DownloadableEngine {
        id: "7z",
        version: "26.06",
        url: "https://github.com/ip7z/7zip/releases/download/26.06/7z2606-linux-x64.tar.xz",
        sha256: "2b539cf067b2ad48e1baa5093dbaa8818b73542d1222a0ffde9dc5f2922ea62e",
        archive_ext: "tar.xz",
        binaries: &["7zz", "7z"],
    },
    DownloadableEngine {
        id: "rhwp",
        version: "0.8.7",
        url: "https://github.com/edwardkim/rhwp/releases/download/v0.8.7/rhwp-v0.8.7-linux-x86_64.tar.gz",
        sha256: "f1e541a25cfe76b6bc1daf18bf9c1f9a5ac5e03e2c01b188daaf54107214f631",
        archive_ext: "tar.gz",
        binaries: &["rhwp"],
    },
    DownloadableEngine {
        id: "pandoc",
        version: "3.14",
        url: "https://github.com/jgm/pandoc/releases/download/3.14/pandoc-3.14-linux-amd64.tar.gz",
        sha256: "c5f4720cdefb3f7bdc5d07202ef579feef0d1370773c873804dd8fdaa8c4f1b8",
        archive_ext: "tar.gz",
        binaries: &["pandoc"],
    },
    DownloadableEngine {
        id: "exiftool",
        version: "13.68",
        url: "https://sourceforge.net/projects/exiftool/files/Image-ExifTool-13.68.tar.gz/download",
        sha256: "5924f8d1c12f1ac2327eaa0fc59516506d3ae14fdaf5e691b025a0946c2453ef",
        archive_ext: "tar.gz",
        binaries: &["exiftool"],
    },
    DownloadableEngine {
        id: "calibre",
        version: "9.17.0",
        url: "https://download.calibre-ebook.com/9.17.0/calibre-9.17.0-x86_64.txz",
        sha256: "953e4512a6482848cd803c88b6d942e6afca65dc3b67c7d1353ae048d616de53",
        archive_ext: "tar.xz",
        binaries: &["ebook-convert"],
    },
];

pub fn engines_root() -> Option<PathBuf> {
    let data = env::var_os("XDG_DATA_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|h| PathBuf::from(h).join(".local").join("share")))?;
    Some(data.join("filecast").join("engines"))
}

/// Searches FileCast-managed engine directories (`~/.local/share/filecast/engines/*`) for `binary`.
pub fn find_managed_binary(binary: &str) -> Option<PathBuf> {
    let root = engines_root()?;
    let entries = fs::read_dir(root).ok()?;
    for entry in entries.flatten() {
        let dir = entry.path();
        for rel in [binary.to_string(), format!("bin/{binary}")] {
            let candidate = dir.join(rel);
            if candidate.is_file()
                && let Ok(meta) = fs::metadata(&candidate)
                && meta.permissions().mode() & 0o111 != 0
            {
                return Some(candidate);
            }
        }
        // Check one nested archive root directory (e.g., pandoc-3.14/bin/pandoc).
        if let Ok(sub) = fs::read_dir(&dir) {
            for s in sub.flatten() {
                let sd = s.path();
                if sd.is_dir() {
                    for rel in [binary.to_string(), format!("bin/{binary}")] {
                        let candidate = sd.join(rel);
                        if candidate.is_file()
                            && let Ok(meta) = fs::metadata(&candidate)
                            && meta.permissions().mode() & 0o111 != 0
                        {
                            return Some(candidate);
                        }
                    }
                }
            }
        }
    }
    None
}

pub fn find_engine(id: &str) -> Option<&'static DownloadableEngine> {
    DOWNLOADABLE_ENGINES.iter().find(|e| e.id == id)
}

fn verify_sha256(path: &Path, expected_hex: &str) -> Result<(), String> {
    let out = Command::new("sha256sum")
        .arg(path)
        .output()
        .map_err(|e| format!("failed to run sha256sum: {e}"))?;
    if !out.status.success() {
        return Err("sha256sum failed".into());
    }
    let stdout = String::from_utf8_lossy(&out.stdout);
    let actual = stdout
        .split_whitespace()
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    if actual != expected_hex.to_ascii_lowercase() {
        return Err(format!(
            "SHA-256 mismatch! expected {expected_hex}, got {actual}"
        ));
    }
    Ok(())
}

/// Downloads, SHA-256 verifies, and extracts a pinned optional engine into
/// `~/.local/share/filecast/engines/<id>`. Uses system `curl`, `sha256sum`, and `tar` so
/// FileCast binaries carry zero TLS/HTTP bloat.
pub fn install_engine(id: &str) -> Result<PathBuf, String> {
    if !cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        return Err("automatic engine download is currently pinned for linux-x86_64 only".into());
    }
    let eng = find_engine(id).ok_or_else(|| {
        let names: Vec<&str> = DOWNLOADABLE_ENGINES.iter().map(|e| e.id).collect();
        format!("unknown engine '{id}'. Available: {}", names.join(", "))
    })?;

    let root = engines_root().ok_or("could not determine XDG_DATA_HOME")?;
    let dest = root.join(eng.id);
    let tmp_archive = root.join(format!("{}.download.{}", eng.id, eng.archive_ext));
    fs::create_dir_all(&root).map_err(|e| e.to_string())?;

    println!("Downloading {} v{}...", eng.id, eng.version);
    let status = Command::new("curl")
        .args(["-fL", "--progress-bar", "-o"])
        .arg(&tmp_archive)
        .arg(eng.url)
        .status()
        .map_err(|e| format!("failed to run curl: {e}"))?;
    if !status.success() {
        let _ = fs::remove_file(&tmp_archive);
        return Err(format!("curl failed with {status}"));
    }

    println!("Verifying SHA-256...");
    if let Err(e) = verify_sha256(&tmp_archive, eng.sha256) {
        let _ = fs::remove_file(&tmp_archive);
        return Err(e);
    }

    if dest.exists() {
        let _ = fs::remove_dir_all(&dest);
    }
    fs::create_dir_all(&dest).map_err(|e| e.to_string())?;

    println!("Extracting to {}...", dest.display());
    let flag = if eng.archive_ext == "tar.xz" { "-xf" } else { "-xzf" };
    let tar_status = Command::new("tar")
        .arg(flag)
        .arg(&tmp_archive)
        .arg("-C")
        .arg(&dest)
        .status()
        .map_err(|e| format!("failed to run tar: {e}"))?;
    let _ = fs::remove_file(&tmp_archive);
    if !tar_status.success() {
        let _ = fs::remove_dir_all(&dest);
        return Err(format!("tar extraction failed with {tar_status}"));
    }

    Ok(dest)
}
