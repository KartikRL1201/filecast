use filecast_core::job::{ConversionContext, ConversionError, Converter};
use filecast_core::planner::ConversionEdge;
use flate2::Compression;
use flate2::read::GzDecoder;
use flate2::write::GzEncoder;
use std::fs::{self, File};
use std::io::{self, BufReader, BufWriter};
use std::path::{Component, Path, PathBuf};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

const EDGES: &[ConversionEdge] = &[
    ConversionEdge::new("zip", "folder", 10),
    ConversionEdge::new("tar", "folder", 10),
    ConversionEdge::new("tar.gz", "folder", 10),
    ConversionEdge::new("tar.zst", "folder", 10),
    ConversionEdge::new("gz", "folder", 10),
    ConversionEdge::new("zst", "folder", 10),
    ConversionEdge::new("zip", "cbz", 5),
    ConversionEdge::new("cbz", "zip", 5),
    ConversionEdge::new("cbz", "folder", 10),
    ConversionEdge::new("folder", "zip", 10),
    ConversionEdge::new("folder", "tar", 10),
    ConversionEdge::new("folder", "tar.gz", 10),
    ConversionEdge::new("folder", "tar.zst", 10),
];

pub struct ArchiveConverter;

impl ArchiveConverter {
    pub fn new() -> Self {
        Self
    }
}

impl Default for ArchiveConverter {
    fn default() -> Self {
        Self::new()
    }
}

/// Ensures extracted archive entries cannot escape `dest` (zip-slip protection).
fn safe_join(dest: &Path, entry: &Path) -> Option<PathBuf> {
    let mut clean = PathBuf::new();
    for comp in entry.components() {
        match comp {
            Component::Normal(c) => clean.push(c),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    if clean.as_os_str().is_empty() {
        return None;
    }
    Some(dest.join(clean))
}

fn collect_entries(root: &Path, base: &Path, out: &mut Vec<(PathBuf, String)>) -> io::Result<()> {
    if root.is_file() {
        let rel = root
            .strip_prefix(base)
            .unwrap_or_else(|_| Path::new(root.file_name().unwrap_or_default()));
        out.push((root.to_path_buf(), rel.to_string_lossy().into_owned()));
        return Ok(());
    }
    for entry in fs::read_dir(root)? {
        let entry = entry?;
        let p = entry.path();
        if p.is_dir() {
            collect_entries(&p, base, out)?;
        } else if p.is_file() {
            let rel = p.strip_prefix(base).unwrap_or(&p);
            out.push((p.clone(), rel.to_string_lossy().into_owned()));
        }
    }
    Ok(())
}

fn pack_zip(inputs: &[PathBuf], output: &Path) -> Result<(), ConversionError> {
    let file = File::create(output)?;
    let mut zip = ZipWriter::new(BufWriter::new(file));
    let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);

    for input in inputs {
        let base = input.parent().unwrap_or_else(|| Path::new("."));
        let mut entries = Vec::new();
        collect_entries(input, base, &mut entries)?;
        for (src, rel) in entries {
            zip.start_file(&rel, opts)
                .map_err(|e| ConversionError::Failed(format!("zip write error: {e}")))?;
            let mut r = BufReader::new(File::open(&src)?);
            io::copy(&mut r, &mut zip)?;
        }
    }
    zip.finish()
        .map_err(|e| ConversionError::Failed(format!("zip finish error: {e}")))?;
    Ok(())
}

fn pack_tar_with<W: io::Write>(inputs: &[PathBuf], writer: W) -> Result<(), ConversionError> {
    let mut builder = tar::Builder::new(writer);
    for input in inputs {
        let base = input.parent().unwrap_or_else(|| Path::new("."));
        let mut entries = Vec::new();
        collect_entries(input, base, &mut entries)?;
        for (src, rel) in entries {
            builder.append_path_with_name(&src, &rel)?;
        }
    }
    builder.finish()?;
    Ok(())
}

fn extract_zip(input: &Path, dest: &Path) -> Result<(), ConversionError> {
    fs::create_dir_all(dest)?;
    let mut archive = ZipArchive::new(BufReader::new(File::open(input)?))
        .map_err(|e| ConversionError::Failed(format!("invalid zip: {e}")))?;

    for i in 0..archive.len() {
        let mut entry = archive
            .by_index(i)
            .map_err(|e| ConversionError::Failed(format!("zip entry error: {e}")))?;
        let Some(entry_path) = entry.enclosed_name().map(|p| p.to_path_buf()) else {
            continue;
        };
        let Some(out_path) = safe_join(dest, &entry_path) else {
            continue;
        };
        if entry.is_dir() {
            fs::create_dir_all(&out_path)?;
        } else {
            if let Some(parent) = out_path.parent() {
                fs::create_dir_all(parent)?;
            }
            let mut out = File::create(&out_path)?;
            io::copy(&mut entry, &mut out)?;
        }
    }
    Ok(())
}

fn extract_tar_reader<R: io::Read>(reader: R, dest: &Path) -> Result<(), ConversionError> {
    fs::create_dir_all(dest)?;
    let mut archive = tar::Archive::new(reader);
    for entry in archive.entries()? {
        let mut entry = entry?;
        let path = entry.path()?.into_owned();
        let Some(out_path) = safe_join(dest, &path) else {
            continue;
        };
        if entry.header().entry_type().is_dir() {
            fs::create_dir_all(&out_path)?;
        } else if entry.header().entry_type().is_file() {
            if let Some(parent) = out_path.parent() {
                fs::create_dir_all(parent)?;
            }
            let mut out = File::create(&out_path)?;
            io::copy(&mut entry, &mut out)?;
        }
    }
    Ok(())
}

impl Converter for ArchiveConverter {
    fn id(&self) -> &'static str {
        "archive-rs"
    }

    fn description(&self) -> &'static str {
        "Built-in pure-Rust archive packer/extractor (zip, tar, tar.gz, tar.zst)"
    }

    fn is_available(&self) -> bool {
        true
    }

    fn edges(&self) -> &[ConversionEdge] {
        EDGES
    }

    fn convert(&self, ctx: &ConversionContext<'_>) -> Result<Vec<PathBuf>, ConversionError> {
        match (ctx.from, ctx.to) {
            ("zip", "cbz") | ("cbz", "zip") => {
                fs::copy(ctx.input, ctx.output)?;
                Ok(vec![ctx.output.clone()])
            }
            (_, "zip") => {
                pack_zip(ctx.inputs, ctx.output)?;
                Ok(vec![ctx.output.clone()])
            }
            (_, "tar") => {
                pack_tar_with(ctx.inputs, BufWriter::new(File::create(ctx.output)?))?;
                Ok(vec![ctx.output.clone()])
            }
            (_, "tar.gz") => {
                let gz = GzEncoder::new(BufWriter::new(File::create(ctx.output)?), Compression::default());
                pack_tar_with(ctx.inputs, gz)?;
                Ok(vec![ctx.output.clone()])
            }
            (_, "tar.zst") => {
                let mut enc = zstd::Encoder::new(BufWriter::new(File::create(ctx.output)?), 3)
                    .map_err(|e| ConversionError::Failed(format!("zstd init failed: {e}")))?;
                pack_tar_with(ctx.inputs, &mut enc)?;
                enc.finish()
                    .map_err(|e| ConversionError::Failed(format!("zstd finish failed: {e}")))?;
                Ok(vec![ctx.output.clone()])
            }
            ("zip" | "cbz", "folder") => {
                extract_zip(ctx.input, ctx.output)?;
                Ok(vec![ctx.output.clone()])
            }
            ("tar", "folder") => {
                extract_tar_reader(BufReader::new(File::open(ctx.input)?), ctx.output)?;
                Ok(vec![ctx.output.clone()])
            }
            ("tar.gz", "folder") => {
                let dec = GzDecoder::new(BufReader::new(File::open(ctx.input)?));
                extract_tar_reader(dec, ctx.output)?;
                Ok(vec![ctx.output.clone()])
            }
            ("tar.zst", "folder") => {
                let dec = zstd::Decoder::new(BufReader::new(File::open(ctx.input)?))
                    .map_err(|e| ConversionError::Failed(format!("zstd decode failed: {e}")))?;
                extract_tar_reader(dec, ctx.output)?;
                Ok(vec![ctx.output.clone()])
            }
            ("gz", "folder") => {
                fs::create_dir_all(ctx.output)?;
                let stem = ctx.input.file_stem().and_then(|s| s.to_str()).unwrap_or("output");
                let out_file = ctx.output.join(stem);
                let mut dec = GzDecoder::new(BufReader::new(File::open(ctx.input)?));
                let mut out = File::create(&out_file)?;
                io::copy(&mut dec, &mut out)?;
                Ok(vec![out_file])
            }
            ("zst", "folder") => {
                fs::create_dir_all(ctx.output)?;
                let stem = ctx.input.file_stem().and_then(|s| s.to_str()).unwrap_or("output");
                let out_file = ctx.output.join(stem);
                let mut dec = zstd::Decoder::new(BufReader::new(File::open(ctx.input)?))
                    .map_err(|e| ConversionError::Failed(format!("zstd decode failed: {e}")))?;
                let mut out = File::create(&out_file)?;
                io::copy(&mut dec, &mut out)?;
                Ok(vec![out_file])
            }
            _ => Err(ConversionError::Unsupported(format!(
                "archive-rs cannot convert '{}' to '{}'",
                ctx.from, ctx.to
            ))),
        }
    }
}
