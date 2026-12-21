use crate::runner::find_in_path;
use filecast_core::job::{ConversionContext, ConversionError, Converter};
use filecast_core::planner::ConversionEdge;
use std::path::PathBuf;
use std::process::Command;
use std::sync::OnceLock;

fn run_cmd(bin: &PathBuf, args: &[String]) -> Result<(), ConversionError> {
    let out = Command::new(bin)
        .args(args)
        .output()
        .map_err(|e| ConversionError::Failed(format!("failed to spawn {}: {e}", bin.display())))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        let msg = stderr.trim();
        return Err(ConversionError::Failed(format!(
            "{} exited with {}: {}",
            bin.display(),
            out.status,
            if msg.is_empty() { "unknown error" } else { msg }
        )));
    }
    Ok(())
}

// --- FFmpeg ---

const VIDEO_IN: &[&str] = &[
    "mp4", "m4v", "mov", "mkv", "webm", "avi", "wmv", "flv", "mpg", "mpeg", "ts", "m2ts", "3gp",
    "3g2", "ogv", "vob", "mxf", "dv", "rm", "swf", "wtv", "asf", "mod", "h264", "h265", "flc",
    "bik", "m4s",
];
const VIDEO_OUT: &[&str] = &[
    "mp4", "m4v", "mov", "mkv", "webm", "avi", "mpg", "mpeg", "ts", "m2ts", "3gp", "3g2", "ogv",
    "vob", "mxf", "dv", "asf", "h264", "h265",
];
const AUDIO_IN: &[&str] = &[
    "mp3", "mp2", "m4a", "m4b", "m4r", "aac", "wav", "w64", "flac", "ogg", "opus", "spx", "weba",
    "mka", "wma", "aiff", "ac3", "eac3", "dts", "amr", "ape", "wv", "tta", "dsf", "dff", "au",
    "caf", "voc", "mpc", "tak", "dss", "qta", "xm", "it", "s3m",
];
const AUDIO_OUT: &[&str] = &[
    "mp3", "mp2", "m4a", "m4b", "m4r", "aac", "wav", "w64", "flac", "ogg", "opus", "spx", "weba",
    "mka", "aiff", "ac3", "eac3", "amr", "wv", "tta", "au", "caf", "voc",
];

pub struct FfmpegConverter {
    bin: Option<PathBuf>,
    edges: Vec<ConversionEdge>,
}

impl FfmpegConverter {
    pub fn detect() -> Self {
        Self {
            bin: find_in_path("ffmpeg"),
            edges: ffmpeg_edges().to_vec(),
        }
    }
}

fn ffmpeg_edges() -> &'static [ConversionEdge] {
    static EDGES: OnceLock<Vec<ConversionEdge>> = OnceLock::new();
    EDGES.get_or_init(|| {
        let mut out = Vec::new();
        for &v in VIDEO_IN {
            for &vt in VIDEO_OUT {
                if v != vt {
                    out.push(ConversionEdge::new(v, vt, 20));
                }
            }
            out.push(ConversionEdge::new(v, "gif", 25));
            for &at in AUDIO_OUT {
                out.push(ConversionEdge::new(v, at, 20));
            }
        }
        for &a in AUDIO_IN {
            for &at in AUDIO_OUT {
                if a != at {
                    out.push(ConversionEdge::new(a, at, 15));
                }
            }
        }
        out
    })
}

impl Converter for FfmpegConverter {
    fn id(&self) -> &'static str {
        "ffmpeg"
    }

    fn description(&self) -> &'static str {
        "External video & audio transcoder (ffmpeg)"
    }

    fn is_available(&self) -> bool {
        self.bin.is_some()
    }

    fn max_concurrency(&self) -> usize {
        1
    }

    fn edges(&self) -> &[ConversionEdge] {
        &self.edges
    }

    fn convert(&self, ctx: &ConversionContext<'_>) -> Result<Vec<PathBuf>, ConversionError> {
        let bin = self
            .bin
            .as_ref()
            .ok_or_else(|| ConversionError::EngineUnavailable {
                engine: self.id().into(),
            })?;

        let mut args = vec![
            "-y".into(),
            "-hide_banner".into(),
            "-loglevel".into(),
            "error".into(),
            "-i".into(),
            ctx.input.to_string_lossy().into_owned(),
        ];

        match ctx.to {
            "gif" => {
                args.push("-vf".into());
                args.push("fps=12,scale=min(480\\,iw):-2:flags=lanczos".into());
            }
            "m4r" => {
                args.extend(["-vn", "-c:a", "aac", "-f", "ipod"].into_iter().map(Into::into));
            }
            "weba" => {
                args.extend(["-vn", "-c:a", "libopus", "-f", "webm"].into_iter().map(Into::into));
            }
            "amr" => {
                args.extend(["-vn", "-ar", "8000", "-ac", "1"].into_iter().map(Into::into));
            }
            "mpeg" | "mpg" => {
                args.extend(["-c:v", "mpeg2video", "-c:a", "mp2", "-f", "mpeg"].into_iter().map(Into::into));
            }
            "3gp" => {
                args.extend(
                    ["-c:v", "libx264", "-pix_fmt", "yuv420p", "-c:a", "aac", "-ar", "44100", "-ac", "1", "-f", "3gp"]
                        .into_iter()
                        .map(Into::into),
                );
            }
            "mxf" => {
                args.extend(
                    ["-r", "25", "-c:v", "mpeg2video", "-pix_fmt", "yuv422p", "-c:a", "pcm_s16le", "-ar", "48000", "-f", "mxf"]
                        .into_iter()
                        .map(Into::into),
                );
            }
            "dv" => {
                args.extend(
                    ["-vf", "scale=720:480", "-r", "30000/1001", "-pix_fmt", "yuv411p", "-c:a", "pcm_s16le", "-ar", "48000", "-ac", "2", "-f", "dv"]
                        .into_iter()
                        .map(Into::into),
                );
            }
            t if AUDIO_OUT.contains(&t) => {
                args.push("-vn".into());
            }
            _ => {}
        }

        args.push(ctx.output.to_string_lossy().into_owned());
        run_cmd(bin, &args)?;
        Ok(vec![ctx.output.clone()])
    }
}

// --- ImageMagick ---

const MAGICK_IN: &[&str] = &[
    "heic", "avif", "jxl", "jp2", "psd", "psb", "xcf", "raw", "exr", "dcm", "pcd", "pcx", "xpm",
    "xbm", "pam", "pfm", "sgi", "ras", "miff", "wbmp", "mng", "cur", "png", "jpg", "webp", "tiff",
    "bmp", "gif", "ico", "pdf",
];
const MAGICK_OUT: &[&str] = &[
    "png", "jpg", "webp", "avif", "heic", "jxl", "jp2", "tiff", "bmp", "gif", "ico", "pcx", "xpm",
    "xbm", "pam", "pfm", "sgi", "ras", "miff", "wbmp", "mng", "cur", "pdf",
];

pub struct MagickConverter {
    bin: Option<PathBuf>,
    edges: Vec<ConversionEdge>,
}

impl MagickConverter {
    pub fn detect() -> Self {
        let bin = find_in_path("magick");
        let edges = match &bin {
            Some(path) => build_magick_edges(path),
            None => Vec::new(),
        };
        Self { bin, edges }
    }
}

/// Queries `magick -list format` so formats without a compiled delegate (e.g., AVIF/HEIC when
/// `libheif` is absent) are omitted instead of silently writing the source format under a fake extension.
fn build_magick_edges(bin: &PathBuf) -> Vec<ConversionEdge> {
    let format_table = Command::new(bin)
        .args(["-list", "format"])
        .output()
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default();

    let has_delegate = |id: &str| -> (bool, bool) {
        if format_table.is_empty() {
            return (true, true);
        }
        let key = match id {
            "jpg" => "JPEG",
            "tiff" => "TIFF",
            "raw" => "DNG",
            "jp2" => "JP2",
            other => {
                return delegate_caps(&format_table, &other.to_ascii_uppercase());
            }
        };
        delegate_caps(&format_table, key)
    };

    let readable: Vec<&str> = MAGICK_IN
        .iter()
        .copied()
        .filter(|&f| has_delegate(f).0)
        .collect();
    let writable: Vec<&str> = MAGICK_OUT
        .iter()
        .copied()
        .filter(|&t| has_delegate(t).1)
        .collect();

    let mut out = Vec::new();
    for &from in &readable {
        for &to in &writable {
            if from != to {
                // Slightly higher cost than pure-Rust `image-rs` (10) so built-in wins ties.
                out.push(ConversionEdge::new(from, to, 18));
            }
        }
    }
    out
}

fn delegate_caps(table: &str, name: &str) -> (bool, bool) {
    for line in table.lines() {
        let mut parts = line.split_whitespace();
        let Some(first) = parts.next() else {
            continue;
        };
        let clean = first.trim_end_matches('*');
        if clean.eq_ignore_ascii_case(name) {
            // Line format: `NAME* MODULE  rw+  Description`
            let mut mode = "";
            for tok in parts {
                if tok.len() == 3
                    && tok.bytes().all(|b| matches!(b, b'r' | b'w' | b'+' | b'-'))
                {
                    mode = tok;
                    break;
                }
            }
            if !mode.is_empty() {
                return (mode.contains('r'), mode.contains('w'));
            }
        }
    }
    (false, false)
}

impl Converter for MagickConverter {
    fn id(&self) -> &'static str {
        "magick"
    }

    fn description(&self) -> &'static str {
        "External image converter for RAW, HEIC, AVIF, JXL, PSD, PDF (ImageMagick)"
    }

    fn is_available(&self) -> bool {
        self.bin.is_some()
    }

    fn max_concurrency(&self) -> usize {
        2
    }

    fn edges(&self) -> &[ConversionEdge] {
        &self.edges
    }

    fn convert(&self, ctx: &ConversionContext<'_>) -> Result<Vec<PathBuf>, ConversionError> {
        let bin = self
            .bin
            .as_ref()
            .ok_or_else(|| ConversionError::EngineUnavailable {
                engine: self.id().into(),
            })?;

        let input_arg = if ctx.from == "pdf" && ctx.to != "pdf" {
            // Take first page when converting PDF to a single raster image output path.
            format!("{}[0]", ctx.input.display())
        } else {
            ctx.input.to_string_lossy().into_owned()
        };

        let mut args = vec![input_arg];
        if let Some(q) = ctx.options.quality {
            args.push("-quality".into());
            args.push(q.clamp(1, 100).to_string());
        }
        if ctx.options.grayscale {
            args.push("-colorspace".into());
            args.push("Gray".into());
        }
        if let (Some(w), Some(h)) = (ctx.options.resize_width, ctx.options.resize_height) {
            args.push("-resize".into());
            args.push(format!("{w}x{h}!"));
        } else if let Some(w) = ctx.options.resize_width {
            args.push("-resize".into());
            args.push(format!("{w}x"));
        } else if let Some(h) = ctx.options.resize_height {
            args.push("-resize".into());
            args.push(format!("x{h}"));
        }
        let magick_fmt = match ctx.to {
            "jpg" => "jpeg",
            other => other,
        };
        args.push(format!("{magick_fmt}:{}", ctx.output.display()));

        run_cmd(bin, &args)?;
        Ok(vec![ctx.output.clone()])
    }
}

// --- 7-Zip ---

const SEVENZIP_EDGES: &[ConversionEdge] = &[
    ConversionEdge::new("7z", "folder", 15),
    ConversionEdge::new("rar", "folder", 15),
    ConversionEdge::new("iso", "folder", 15),
    ConversionEdge::new("cab", "folder", 15),
    ConversionEdge::new("dmg", "folder", 15),
    ConversionEdge::new("msi", "folder", 15),
    ConversionEdge::new("cpio", "folder", 15),
    ConversionEdge::new("deb", "folder", 15),
    ConversionEdge::new("rpm", "folder", 15),
    ConversionEdge::new("bz2", "folder", 15),
    ConversionEdge::new("xz", "folder", 15),
    ConversionEdge::new("tar.bz2", "folder", 15),
    ConversionEdge::new("tar.xz", "folder", 15),
    ConversionEdge::new("cbr", "folder", 15),
    ConversionEdge::new("cb7", "folder", 15),
    ConversionEdge::new("jar", "folder", 15),
    ConversionEdge::new("nupkg", "folder", 15),
    ConversionEdge::new("apks", "folder", 15),
    ConversionEdge::new("lzma", "folder", 15),
    ConversionEdge::new("z", "folder", 15),
    ConversionEdge::new("lha", "folder", 15),
    ConversionEdge::new("arj", "folder", 15),
    ConversionEdge::new("img", "folder", 15),
    ConversionEdge::new("folder", "7z", 15),
];

pub struct SevenZipConverter {
    bin: Option<PathBuf>,
}

impl SevenZipConverter {
    pub fn detect() -> Self {
        Self {
            bin: find_in_path("7zz").or_else(|| find_in_path("7z")),
        }
    }
}

impl Converter for SevenZipConverter {
    fn id(&self) -> &'static str {
        "7z"
    }

    fn description(&self) -> &'static str {
        "External archive extractor/creator (7z / 7zz)"
    }

    fn is_available(&self) -> bool {
        self.bin.is_some()
    }

    fn max_concurrency(&self) -> usize {
        2
    }

    fn edges(&self) -> &[ConversionEdge] {
        SEVENZIP_EDGES
    }

    fn convert(&self, ctx: &ConversionContext<'_>) -> Result<Vec<PathBuf>, ConversionError> {
        let bin = self
            .bin
            .as_ref()
            .ok_or_else(|| ConversionError::EngineUnavailable {
                engine: self.id().into(),
            })?;

        let args = if ctx.to == "folder" {
            std::fs::create_dir_all(ctx.output)?;
            vec![
                "x".into(),
                "-y".into(),
                format!("-o{}", ctx.output.display()),
                ctx.input.to_string_lossy().into_owned(),
            ]
        } else {
            let mut a = vec!["a".into(), "-y".into(), ctx.output.to_string_lossy().into_owned()];
            for p in ctx.inputs {
                a.push(p.to_string_lossy().into_owned());
            }
            a
        };

        run_cmd(bin, &args)?;
        Ok(vec![ctx.output.clone()])
    }
}
