use filecast_core::job::{ConversionContext, ConversionError, Converter};
use filecast_core::planner::ConversionEdge;
use resvg::tiny_skia::{Pixmap, Transform};
use resvg::usvg;
use std::fs;
use std::path::PathBuf;

const EDGES: &[ConversionEdge] = &[
    ConversionEdge::new("svg", "png", 10),
    ConversionEdge::new("svgz", "png", 10),
];

pub struct SvgResvgConverter;

impl SvgResvgConverter {
    pub fn new() -> Self {
        Self
    }
}

impl Default for SvgResvgConverter {
    fn default() -> Self {
        Self::new()
    }
}

impl Converter for SvgResvgConverter {
    fn id(&self) -> &'static str {
        "svg-resvg"
    }

    fn description(&self) -> &'static str {
        "Built-in pure-Rust SVG/SVGZ rasterizer (resvg + tiny-skia)"
    }

    fn is_available(&self) -> bool {
        true
    }

    fn edges(&self) -> &[ConversionEdge] {
        EDGES
    }

    fn convert(&self, ctx: &ConversionContext<'_>) -> Result<Vec<PathBuf>, ConversionError> {
        let data = fs::read(ctx.input)?;
        let opt = usvg::Options::default();
        let tree = usvg::Tree::from_data(&data, &opt)
            .map_err(|e| ConversionError::Failed(format!("SVG parse failed: {e}")))?;

        let base_size = tree.size();
        let scale = match (ctx.options.resize_width, ctx.options.resize_height, ctx.options.dpi) {
            (Some(w), _, _) => w as f32 / base_size.width().max(1.0),
            (None, Some(h), _) => h as f32 / base_size.height().max(1.0),
            (None, None, Some(dpi)) => dpi as f32 / 96.0,
            _ => 1.0,
        };

        let width = ((base_size.width() * scale).round() as u32).max(1);
        let height = ((base_size.height() * scale).round() as u32).max(1);

        let mut pixmap = Pixmap::new(width, height).ok_or_else(|| {
            ConversionError::Failed(format!("failed to allocate {width}x{height} SVG pixmap"))
        })?;
        resvg::render(
            &tree,
            Transform::from_scale(scale, scale),
            &mut pixmap.as_mut(),
        );
        pixmap
            .save_png(ctx.output)
            .map_err(|e| ConversionError::Failed(format!("PNG save failed: {e}")))?;

        Ok(vec![ctx.output.clone()])
    }
}
