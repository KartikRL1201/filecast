use crate::paths::xdg_data_home;
use serde::{Deserialize, Serialize};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

const MAX_ENTRIES: usize = 200;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HistoryEntry {
    pub timestamp: u64,
    pub inputs: Vec<PathBuf>,
    pub outputs: Vec<PathBuf>,
    pub target_format: String,
    pub route: Vec<String>,
    pub error: Option<String>,
}

impl HistoryEntry {
    pub fn now(
        inputs: Vec<PathBuf>,
        outputs: Vec<PathBuf>,
        target_format: String,
        route: Vec<String>,
        error: Option<String>,
    ) -> Self {
        let timestamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        Self {
            timestamp,
            inputs,
            outputs,
            target_format,
            route,
            error,
        }
    }
}

pub fn history_path() -> Option<PathBuf> {
    xdg_data_home().map(|d| d.join("filecast").join("history.jsonl"))
}

pub fn append_entry(entry: &HistoryEntry) {
    if let Some(path) = history_path() {
        let _ = append_entry_to(&path, entry);
    }
}

pub fn append_entry_to(path: &Path, entry: &HistoryEntry) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let line = serde_json::to_string(entry).unwrap_or_default();
    if line.is_empty() {
        return Ok(());
    }

    let mut file = OpenOptions::new().create(true).append(true).open(path)?;
    writeln!(file, "{line}")?;
    drop(file);

    // Periodically trim to keep history bounded at `MAX_ENTRIES`.
    if let Ok(contents) = fs::read_to_string(path) {
        let lines: Vec<&str> = contents.lines().filter(|l| !l.trim().is_empty()).collect();
        if lines.len() > MAX_ENTRIES + 40 {
            let trimmed = lines[lines.len() - MAX_ENTRIES..].join("\n") + "\n";
            let _ = fs::write(path, trimmed);
        }
    }
    Ok(())
}

pub fn read_recent(limit: usize) -> Vec<HistoryEntry> {
    let Some(path) = history_path() else {
        return Vec::new();
    };
    read_recent_from(&path, limit)
}

pub fn read_recent_from(path: &Path, limit: usize) -> Vec<HistoryEntry> {
    let Ok(contents) = fs::read_to_string(path) else {
        return Vec::new();
    };
    let mut entries: Vec<HistoryEntry> = contents
        .lines()
        .filter_map(|l| serde_json::from_str::<HistoryEntry>(l).ok())
        .collect();
    if entries.len() > limit {
        entries.drain(0..entries.len() - limit);
    }
    entries.reverse();
    entries
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn appends_and_reads_recent_entries_newest_first() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("history.jsonl");
        let e1 = HistoryEntry::now(vec!["a.png".into()], vec!["a.jpg".into()], "jpg".into(), vec![], None);
        let e2 = HistoryEntry::now(vec!["b.svg".into()], vec!["b.webp".into()], "webp".into(), vec![], None);
        append_entry_to(&path, &e1).unwrap();
        append_entry_to(&path, &e2).unwrap();

        let recent = read_recent_from(&path, 10);
        assert_eq!(recent.len(), 2);
        assert_eq!(recent[0].target_format, "webp");
        assert_eq!(recent[1].target_format, "jpg");
    }
}
