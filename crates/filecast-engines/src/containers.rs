use filecast_core::job::{ConversionContext, ConversionError, Converter};
use filecast_core::planner::ConversionEdge;
use std::fs::{self, File};
use std::io::{self, BufReader};
use std::path::PathBuf;
use zip::ZipArchive;

const EDGES: &[ConversionEdge] = &[
    // Krita merged image preview -> PNG (auto-unlocks KRA -> JPG/WebP/PDF via Dijkstra!)
    ConversionEdge::new("kra", "png", 8),
    // Google Earth KMZ -> KML (auto-unlocks KMZ -> GeoJSON/GPX/CSV via Dijkstra!)
    ConversionEdge::new("kmz", "kml", 8),
    // iPhone Live Photo LIVP -> JPG / MOV
    ConversionEdge::new("livp", "jpg", 8),
    ConversionEdge::new("livp", "mov", 10),
    // ZIP-backed packages -> ZIP
    ConversionEdge::new("zxp", "zip", 5),
    ConversionEdge::new("aab", "zip", 5),
    ConversionEdge::new("msix", "zip", 5),
    ConversionEdge::new("mcpack", "zip", 5),
    ConversionEdge::new("mcaddon", "zip", 5),
    ConversionEdge::new("mcworld", "zip", 5),
    ConversionEdge::new("mctemplate", "zip", 5),
    ConversionEdge::new("mrpack", "zip", 5),
    ConversionEdge::new("cbt", "tar", 5),
    ConversionEdge::new("tgz", "tar.gz", 5),
    ConversionEdge::new("tbz2", "tar.bz2", 5),
    ConversionEdge::new("txz", "tar.xz", 5),
    ConversionEdge::new("tzst", "tar.zst", 5),
];

pub struct ContainerConverter;

impl ContainerConverter {
    pub fn new() -> Self {
        Self
    }
}

impl Default for ContainerConverter {
    fn default() -> Self {
        Self::new()
    }
}

fn extract_matching_zip_entry(
    zip_path: &std::path::Path,
    output: &std::path::Path,
    predicate: impl Fn(&str) -> bool,
) -> Result<(), ConversionError> {
    let mut archive = ZipArchive::new(BufReader::new(File::open(zip_path)?))
        .map_err(|e| ConversionError::Failed(format!("invalid zip container: {e}")))?;
    for i in 0..archive.len() {
        let mut entry = archive
            .by_index(i)
            .map_err(|e| ConversionError::Failed(format!("zip entry error: {e}")))?;
        if predicate(&entry.name().to_ascii_lowercase()) {
            let mut out = File::create(output)?;
            io::copy(&mut entry, &mut out)?;
            return Ok(());
        }
    }
    Err(ConversionError::Failed(
        "matching entry not found inside container".into(),
    ))
}

impl Converter for ContainerConverter {
    fn id(&self) -> &'static str {
        "containers-rs"
    }

    fn description(&self) -> &'static str {
        "Built-in pure-Rust container extractor (KRA, KMZ, LIVP, ZIP-backed packages)"
    }

    fn is_available(&self) -> bool {
        true
    }

    fn edges(&self) -> &[ConversionEdge] {
        EDGES
    }

    fn convert(&self, ctx: &ConversionContext<'_>) -> Result<Vec<PathBuf>, ConversionError> {
        match (ctx.from, ctx.to) {
            ("kra", "png") => {
                extract_matching_zip_entry(ctx.input, ctx.output, |n| n == "mergedimage.png")?;
            }
            ("kmz", "kml") => {
                extract_matching_zip_entry(ctx.input, ctx.output, |n| n.ends_with(".kml"))?;
            }
            ("livp", "jpg") => {
                extract_matching_zip_entry(ctx.input, ctx.output, |n| {
                    n.ends_with(".jpg") || n.ends_with(".jpeg")
                })?;
            }
            ("livp", "mov") => {
                extract_matching_zip_entry(ctx.input, ctx.output, |n| n.ends_with(".mov"))?;
            }
            (_, "zip" | "tar" | "tar.gz" | "tar.bz2" | "tar.xz" | "tar.zst") => {
                fs::copy(ctx.input, ctx.output)?;
            }
            _ => {
                return Err(ConversionError::Unsupported(format!(
                    "containers-rs cannot convert '{}' to '{}'",
                    ctx.from, ctx.to
                )));
            }
        }
        Ok(vec![ctx.output.clone()])
    }
}
