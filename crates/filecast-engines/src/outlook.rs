use filecast_core::job::{ConversionContext, ConversionError, Converter};
use filecast_core::planner::ConversionEdge;
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};
use zip::ZipWriter;
use zip::write::SimpleFileOptions;

const MSG_EDGES: &[ConversionEdge] = &[ConversionEdge::new("msg", "eml", 12)];
const PST_EDGES: &[ConversionEdge] = &[ConversionEdge::new("pst", "zip", 20)];

const CFBF_MAGIC: [u8; 8] = [0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];
const ENDOFCHAIN: u32 = 0xFFFFFFFE;
const FREESECT: u32 = 0xFFFFFFFF;
const MAX_CHAIN_STEPS: usize = 1_000_000;

/// Built-in pure-Rust OLE2/CFBF Outlook `.msg` parser (auto-chains `msg -> eml -> txt/html/json`).
pub struct MsgConverter;

impl MsgConverter {
    pub fn new() -> Self {
        Self
    }
}

impl Default for MsgConverter {
    fn default() -> Self {
        Self::new()
    }
}

fn u16_le(bytes: &[u8], off: usize) -> Option<u16> {
    let s = bytes.get(off..off + 2)?;
    Some(u16::from_le_bytes([s[0], s[1]]))
}

fn u32_le(bytes: &[u8], off: usize) -> Option<u32> {
    let s = bytes.get(off..off + 4)?;
    Some(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}

fn u64_le(bytes: &[u8], off: usize) -> Option<u64> {
    let s = bytes.get(off..off + 8)?;
    Some(u64::from_le_bytes([
        s[0], s[1], s[2], s[3], s[4], s[5], s[6], s[7],
    ]))
}

fn decode_utf16le(bytes: &[u8]) -> String {
    let units: Vec<u16> = bytes
        .chunks_exact(2)
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .take_while(|&u| u != 0)
        .collect();
    String::from_utf16_lossy(&units)
}

fn decode_ascii_or_latin1(bytes: &[u8]) -> String {
    let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
    let slice = &bytes[..end];
    match std::str::from_utf8(slice) {
        Ok(s) => s.to_string(),
        Err(_) => slice.iter().map(|&b| b as char).collect(),
    }
}

struct Cfbf<'a> {
    data: &'a [u8],
    sector_size: usize,
    mini_sector_size: usize,
    mini_cutoff: usize,
    fat: Vec<u32>,
    mini_fat: Vec<u32>,
    mini_stream: Vec<u8>,
    dirs: Vec<DirEntry>,
}

struct DirEntry {
    name: String,
    obj_type: u8,
    start_sector: u32,
    size: usize,
}

impl<'a> Cfbf<'a> {
    fn sector_slice(&self, sid: u32) -> Option<&'a [u8]> {
        let start = (sid as usize).checked_add(1)?.checked_mul(self.sector_size)?;
        let end = start.checked_add(self.sector_size)?;
        self.data.get(start..end)
    }

    fn read_fat_chain(&self, start: u32, limit: Option<usize>) -> Vec<u8> {
        let mut out = Vec::new();
        let mut sid = start;
        let mut steps = 0usize;
        while sid < 0xFFFFFFFC && steps < MAX_CHAIN_STEPS {
            let Some(sec) = self.sector_slice(sid) else {
                break;
            };
            out.extend_from_slice(sec);
            if let Some(lim) = limit
                && out.len() >= lim
            {
                out.truncate(lim);
                return out;
            }
            sid = match self.fat.get(sid as usize).copied() {
                Some(next) if next != sid => next,
                _ => break,
            };
            steps += 1;
        }
        if let Some(lim) = limit
            && out.len() > lim
        {
            out.truncate(lim);
        }
        out
    }

    fn read_mini_chain(&self, start: u32, size: usize) -> Vec<u8> {
        let mut out = Vec::with_capacity(size);
        let mut sid = start;
        let mut steps = 0usize;
        while sid < 0xFFFFFFFC && out.len() < size && steps < MAX_CHAIN_STEPS {
            let off = match (sid as usize).checked_mul(self.mini_sector_size) {
                Some(v) => v,
                None => break,
            };
            let Some(sec) = self.mini_stream.get(off..off + self.mini_sector_size) else {
                break;
            };
            out.extend_from_slice(sec);
            sid = match self.mini_fat.get(sid as usize).copied() {
                Some(next) if next != sid => next,
                _ => break,
            };
            steps += 1;
        }
        out.truncate(size);
        out
    }

    fn parse(data: &'a [u8]) -> Result<Self, ConversionError> {
        if data.len() < 512 || data[..8] != CFBF_MAGIC {
            return Err(ConversionError::Failed(
                "not a valid OLE2/CFBF Outlook MSG file".into(),
            ));
        }
        let sector_shift = u16_le(data, 0x1E).unwrap_or(9) as usize;
        let mini_shift = u16_le(data, 0x20).unwrap_or(6) as usize;
        if !(7..=16).contains(&sector_shift) || !(4..=12).contains(&mini_shift) {
            return Err(ConversionError::Failed("invalid CFBF sector shift".into()));
        }
        let sector_size = 1usize << sector_shift;
        let mini_sector_size = 1usize << mini_shift;
        let first_dir = u32_le(data, 0x30).unwrap_or(ENDOFCHAIN);
        let mini_cutoff = u32_le(data, 0x38).unwrap_or(4096) as usize;
        let first_mini_fat = u32_le(data, 0x3C).unwrap_or(ENDOFCHAIN);
        let num_mini_fat = u32_le(data, 0x40).unwrap_or(0) as usize;
        let first_difat = u32_le(data, 0x44).unwrap_or(ENDOFCHAIN);
        let num_difat = u32_le(data, 0x48).unwrap_or(0) as usize;

        let sector_at = |sid: u32| -> Option<&'a [u8]> {
            let start = (sid as usize).checked_add(1)?.checked_mul(sector_size)?;
            let end = start.checked_add(sector_size)?;
            data.get(start..end)
        };

        // Collect FAT sector IDs from header DIFAT (109 entries) + chained DIFAT sectors.
        let mut fat_sids = Vec::new();
        for i in 0..109 {
            if let Some(sid) = u32_le(data, 0x4C + i * 4)
                && sid != FREESECT
                && sid < 0xFFFFFFFC
            {
                fat_sids.push(sid);
            }
        }
        let mut difat_sid = first_difat;
        let entries_per_difat = (sector_size / 4).saturating_sub(1);
        for _ in 0..num_difat {
            if difat_sid >= 0xFFFFFFFC {
                break;
            }
            let Some(sec) = sector_at(difat_sid) else {
                break;
            };
            for i in 0..entries_per_difat {
                if let Some(sid) = u32_le(sec, i * 4)
                    && sid != FREESECT
                    && sid < 0xFFFFFFFC
                {
                    fat_sids.push(sid);
                }
            }
            difat_sid = u32_le(sec, entries_per_difat * 4).unwrap_or(ENDOFCHAIN);
        }

        // Build FAT table.
        let mut fat = Vec::with_capacity(fat_sids.len() * (sector_size / 4));
        for sid in fat_sids {
            if let Some(sec) = sector_at(sid) {
                for chunk in sec.chunks_exact(4) {
                    fat.push(u32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]));
                }
            }
        }

        let mut cfbf = Self {
            data,
            sector_size,
            mini_sector_size,
            mini_cutoff,
            fat,
            mini_fat: Vec::new(),
            mini_stream: Vec::new(),
            dirs: Vec::new(),
        };

        // Read directory stream and parse 128-byte entries.
        let dir_bytes = cfbf.read_fat_chain(first_dir, None);
        let major_ver = u16_le(data, 0x1A).unwrap_or(3);
        for entry in dir_bytes.chunks_exact(128) {
            let name_len = (u16_le(entry, 0x40).unwrap_or(0) as usize).min(64);
            let name = if name_len >= 2 {
                decode_utf16le(&entry[..name_len])
            } else {
                String::new()
            };
            let obj_type = entry[0x42];
            let start_sector = u32_le(entry, 0x74).unwrap_or(ENDOFCHAIN);
            let size = if major_ver == 3 {
                u32_le(entry, 0x78).unwrap_or(0) as usize
            } else {
                u64_le(entry, 0x78).unwrap_or(0) as usize
            };
            cfbf.dirs.push(DirEntry {
                name,
                obj_type,
                start_sector,
                size,
            });
        }

        // Root entry (obj_type == 5) holds the mini-stream.
        if let Some(root) = cfbf.dirs.iter().find(|d| d.obj_type == 5) {
            if root.start_sector < 0xFFFFFFFC && root.size > 0 {
                cfbf.mini_stream = cfbf.read_fat_chain(root.start_sector, Some(root.size));
            }
        }

        // Build mini-FAT.
        if first_mini_fat < 0xFFFFFFFC && num_mini_fat > 0 {
            let raw_mf = cfbf.read_fat_chain(first_mini_fat, Some(num_mini_fat * sector_size));
            cfbf.mini_fat = raw_mf
                .chunks_exact(4)
                .map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]]))
                .collect();
        }

        Ok(cfbf)
    }

    fn read_stream(&self, entry: &DirEntry) -> Vec<u8> {
        if entry.obj_type != 2 || entry.size == 0 || entry.start_sector >= 0xFFFFFFFC {
            return Vec::new();
        }
        if entry.size < self.mini_cutoff && !self.mini_stream.is_empty() && !self.mini_fat.is_empty()
        {
            self.read_mini_chain(entry.start_sector, entry.size)
        } else {
            self.read_fat_chain(entry.start_sector, Some(entry.size))
        }
    }
}

fn msg_to_eml(bytes: &[u8]) -> Result<String, ConversionError> {
    let cfbf = Cfbf::parse(bytes)?;
    let mut subject = String::new();
    let mut sender_name = String::new();
    let mut sender_email = String::new();
    let mut to = String::new();
    let mut cc = String::new();
    let mut body = String::new();
    let mut html_body = String::new();
    let mut headers = String::new();

    for entry in &cfbf.dirs {
        if entry.obj_type != 2 {
            continue;
        }
        let upper = entry.name.to_ascii_uppercase();
        let Some(rest) = upper.strip_prefix("__SUBSTG1.0_") else {
            continue;
        };
        if rest.len() < 8 {
            continue;
        }
        let prop_id = &rest[0..4];
        let prop_type = &rest[4..8];
        if !matches!(prop_type, "001F" | "001E") {
            continue;
        }
        let raw = cfbf.read_stream(entry);
        let text = if prop_type == "001F" {
            decode_utf16le(&raw)
        } else {
            decode_ascii_or_latin1(&raw)
        };
        let text = text.trim().to_string();
        if text.is_empty() {
            continue;
        }
        match prop_id {
            "0037" => subject = text,
            "0C1A" => sender_name = text,
            "0C1F" => sender_email = text,
            "0E04" => to = text,
            "0E03" => cc = text,
            "1000" => body = text,
            "1013" => html_body = text,
            "007D" => headers = text,
            _ => {}
        }
    }

    if subject.is_empty() && body.is_empty() && html_body.is_empty() && headers.is_empty() {
        return Err(ConversionError::Failed(
            "no readable MAPI email properties found in MSG file".into(),
        ));
    }

    let from_line = match (sender_name.is_empty(), sender_email.is_empty()) {
        (false, false) => format!("{sender_name} <{sender_email}>"),
        (false, true) => sender_name,
        (true, false) => sender_email,
        (true, true) => String::new(),
    };

    let mut out = String::new();
    // Preserve Date / Message-ID from original transport headers when available.
    for hline in headers.lines() {
        let lower = hline.to_ascii_lowercase();
        if lower.starts_with("date:") || lower.starts_with("message-id:") {
            out.push_str(hline.trim_end());
            out.push_str("\r\n");
        }
    }
    if !from_line.is_empty() {
        out.push_str(&format!("From: {from_line}\r\n"));
    }
    if !to.is_empty() {
        out.push_str(&format!("To: {to}\r\n"));
    }
    if !cc.is_empty() {
        out.push_str(&format!("Cc: {cc}\r\n"));
    }
    if !subject.is_empty() {
        out.push_str(&format!("Subject: {subject}\r\n"));
    }
    if !body.is_empty() {
        out.push_str("Content-Type: text/plain; charset=\"utf-8\"\r\n\r\n");
        out.push_str(&body);
        out.push('\n');
    } else {
        out.push_str("Content-Type: text/html; charset=\"utf-8\"\r\n\r\n");
        out.push_str(&html_body);
        out.push('\n');
    }
    Ok(out)
}

impl Converter for MsgConverter {
    fn id(&self) -> &'static str {
        "outlook-msg"
    }

    fn description(&self) -> &'static str {
        "Built-in pure-Rust OLE2/CFBF Outlook MSG parser (MSG -> EML)"
    }

    fn is_available(&self) -> bool {
        true
    }

    fn edges(&self) -> &[ConversionEdge] {
        MSG_EDGES
    }

    fn convert(&self, ctx: &ConversionContext<'_>) -> Result<Vec<PathBuf>, ConversionError> {
        let bytes = fs::read(ctx.input)?;
        let eml = msg_to_eml(&bytes)?;
        fs::write(ctx.output, eml)?;
        Ok(vec![ctx.output.clone()])
    }
}

/// Optional `libpst` (`readpst`) adapter exporting Outlook PST mailboxes to a ZIP of EML files.
pub struct PstConverter {
    bin: Option<PathBuf>,
}

impl PstConverter {
    pub fn detect() -> Self {
        Self {
            bin: crate::find_in_path("readpst"),
        }
    }
}

fn collect_files(dir: &Path, root: &Path, out: &mut Vec<(String, PathBuf)>) -> std::io::Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        if path.is_dir() {
            collect_files(&path, root, out)?;
        } else if path.is_file() {
            let rel = path
                .strip_prefix(root)
                .unwrap_or(&path)
                .to_string_lossy()
                .replace('\\', "/");
            out.push((rel, path));
        }
    }
    Ok(())
}

impl Converter for PstConverter {
    fn id(&self) -> &'static str {
        "readpst"
    }

    fn description(&self) -> &'static str {
        "libpst readpst adapter (PST -> ZIP archive of EML messages)"
    }

    fn is_available(&self) -> bool {
        self.bin.is_some()
    }

    fn edges(&self) -> &[ConversionEdge] {
        PST_EDGES
    }

    fn convert(&self, ctx: &ConversionContext<'_>) -> Result<Vec<PathBuf>, ConversionError> {
        let bin = self
            .bin
            .as_ref()
            .ok_or_else(|| ConversionError::EngineUnavailable {
                engine: self.id().into(),
            })?;

        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let tmp_dir = crate::work_root()?.join(format!("pst-{}-{nanos}", std::process::id()));
        fs::create_dir_all(&tmp_dir)?;

        let run = Command::new(bin)
            .arg("-e")
            .arg("-o")
            .arg(&tmp_dir)
            .arg(ctx.input)
            .output();

        let res = (|| -> Result<Vec<PathBuf>, ConversionError> {
            let out = run.map_err(|e| ConversionError::Failed(format!("failed to run readpst: {e}")))?;
            if !out.status.success() {
                let stderr = String::from_utf8_lossy(&out.stderr);
                return Err(ConversionError::Failed(format!(
                    "readpst failed: {}",
                    stderr.trim()
                )));
            }
            let mut files = Vec::new();
            collect_files(&tmp_dir, &tmp_dir, &mut files)?;
            if files.is_empty() {
                return Err(ConversionError::Failed(
                    "readpst produced no extracted messages".into(),
                ));
            }
            let f = File::create(ctx.output)?;
            let mut zip = ZipWriter::new(f);
            let opts = SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Deflated);
            for (rel, path) in files {
                zip.start_file(&rel, opts)
                    .map_err(|e| ConversionError::Failed(e.to_string()))?;
                zip.write_all(&fs::read(&path)?)?;
            }
            zip.finish()
                .map_err(|e| ConversionError::Failed(e.to_string()))?;
            Ok(vec![ctx.output.clone()])
        })();

        let _ = fs::remove_dir_all(&tmp_dir);
        res
    }
}
