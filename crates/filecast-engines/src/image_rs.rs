use filecast_core::job::{ConversionContext, ConversionError, Converter};
use filecast_core::planner::ConversionEdge;
use image::codecs::jpeg::JpegEncoder;
use image::{DynamicImage, ImageFormat, imageops};
use std::fs::File;
use std::io::BufWriter;
use std::path::PathBuf;
use std::sync::OnceLock;

const READ_FORMATS: &[&str] = &[
    "png", "jpg", "webp", "gif", "bmp", "tiff", "ico", "qoi", "tga", "ppm", "dds", "hdr", "ff",
];
const WRITE_FORMATS: &[&str] = &[
    "png", "jpg", "webp", "gif", "bmp", "tiff", "ico", "qoi", "tga", "ppm", "ff",
];

pub struct ImageRsConverter {
    edges: Vec<ConversionEdge>,
}

impl ImageRsConverter {
    pub fn new() -> Self {
        Self {
            edges: build_edges().to_vec(),
        }
    }
}

impl Default for ImageRsConverter {
    fn default() -> Self {
        Self::new()
    }
}

fn build_edges() -> &'static [ConversionEdge] {
    static EDGES: OnceLock<Vec<ConversionEdge>> = OnceLock::new();
    EDGES.get_or_init(|| {
        let mut out = Vec::new();
        for &from in READ_FORMATS {
            for &to in WRITE_FORMATS {
                if from != to {
                    // Pure Rust in-process decoding/encoding gets low cost (10).
                    out.push(ConversionEdge::new(from, to, 10));
                }
            }
        }
        out
    })
}

fn to_image_format(id: &str) -> Option<ImageFormat> {
    match id {
        "png" => Some(ImageFormat::Png),
        "jpg" => Some(ImageFormat::Jpeg),
        "webp" => Some(ImageFormat::WebP),
        "gif" => Some(ImageFormat::Gif),
        "bmp" => Some(ImageFormat::Bmp),
        "tiff" => Some(ImageFormat::Tiff),
        "ico" => Some(ImageFormat::Ico),
        "qoi" => Some(ImageFormat::Qoi),
        "tga" => Some(ImageFormat::Tga),
        "ppm" => Some(ImageFormat::Pnm),
        "ff" => Some(ImageFormat::Farbfeld),
        _ => None,
    }
}

fn apply_transforms(mut img: DynamicImage, ctx: &ConversionContext<'_>) -> DynamicImage {
    let w = ctx.options.resize_width;
    let h = ctx.options.resize_height;
    img = match (w, h) {
        (Some(tw), Some(th)) => img.resize_exact(tw, th, imageops::FilterType::Lanczos3),
        (Some(tw), None) => img.resize(tw, u32::MAX, imageops::FilterType::Lanczos3),
        (None, Some(th)) => img.resize(u32::MAX, th, imageops::FilterType::Lanczos3),
        (None, None) => img,
    };
    if ctx.options.grayscale {
        img = DynamicImage::ImageLuma8(img.to_luma8());
    }
    if ctx.to == "ico" && (img.width() > 256 || img.height() > 256) {
        img = img.resize(256, 256, imageops::FilterType::Lanczos3);
    }
    img
}

impl Converter for ImageRsConverter {
    fn id(&self) -> &'static str {
        "image-rs"
    }

    fn description(&self) -> &'static str {
        "Built-in pure-Rust raster image converter (image crate)"
    }

    fn is_available(&self) -> bool {
        true
    }

    fn max_concurrency(&self) -> usize {
        std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(2)
    }

    fn edges(&self) -> &[ConversionEdge] {
        &self.edges
    }

    fn convert(&self, ctx: &ConversionContext<'_>) -> Result<Vec<PathBuf>, ConversionError> {
        let target_fmt = to_image_format(ctx.to).ok_or_else(|| {
            ConversionError::Unsupported(format!("image-rs cannot write '{}'", ctx.to))
        })?;

        let img = image::open(ctx.input)
            .map_err(|e| ConversionError::Failed(format!("failed to decode image: {e}")))?;
        let img = apply_transforms(img, ctx);

        let file = File::create(ctx.output)?;
        let writer = BufWriter::new(file);

        if target_fmt == ImageFormat::Jpeg {
            let quality = ctx.options.quality.unwrap_or(88).clamp(1, 100);
            let mut enc = JpegEncoder::new_with_quality(writer, quality);
            enc.encode_image(&img.to_rgb8())
                .map_err(|e| ConversionError::Failed(format!("JPEG encode failed: {e}")))?;
        } else if target_fmt == ImageFormat::Bmp {
            img.to_rgb8()
                .write_to(&mut BufWriter::new(File::create(ctx.output)?), target_fmt)
                .map_err(|e| ConversionError::Failed(format!("BMP encode failed: {e}")))?;
        } else if matches!(target_fmt, ImageFormat::Gif | ImageFormat::Qoi | ImageFormat::Ico) {
            // GIF/QOI/ICO encoders reject 16-bit sources (e.g., Rgb16 PNGs from ImageMagick).
            img.to_rgba8()
                .write_to(&mut BufWriter::new(File::create(ctx.output)?), target_fmt)
                .map_err(|e| ConversionError::Failed(format!("{} encode failed: {e}", ctx.to)))?;
        } else if target_fmt == ImageFormat::Farbfeld {
            // Farbfeld requires 16-bit RGBA pixels.
            img.to_rgba16()
                .write_to(&mut BufWriter::new(File::create(ctx.output)?), target_fmt)
                .map_err(|e| ConversionError::Failed(format!("ff encode failed: {e}")))?;
        } else {
            img.write_to(&mut BufWriter::new(File::create(ctx.output)?), target_fmt)
                .map_err(|e| ConversionError::Failed(format!("{} encode failed: {e}", ctx.to)))?;
        }

        Ok(vec![ctx.output.clone()])
    }
}
