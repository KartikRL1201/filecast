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

        if ctx.to == "gif" {
            args.push("-vf".into());
            args.push("fps=12,scale=min(480\\,iw):-2:flags=lanczos".into());
        } else if AUDIO_OUT.contains(&ctx.to) {
            args.push("-vn".into());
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
        Self {
            bin: find_in_path("magick"),
            edges: magick_edges().to_vec(),
        }
    }
}

fn magick_edges() -> &'static [ConversionEdge] {
    static EDGES: OnceLock<Vec<ConversionEdge>> = OnceLock::new();
    EDGES.get_or_init(|| {
        let mut out = Vec::new();
        for &from in MAGICK_IN {
            for &to in MAGICK_OUT {
                if from != to {
                    // Slightly higher cost than pure-Rust `image-rs` (10) so built-in wins ties.
                    out.push(ConversionEdge::new(from, to, 18));
                }
            }
        }
        out
    })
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
        args.push(ctx.output.to_string_lossy().into_owned());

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
