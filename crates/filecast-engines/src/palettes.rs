use filecast_core::job::{ConversionContext, ConversionError, Converter};
use filecast_core::planner::ConversionEdge;
use serde_json::{Value, json};
use std::fs;
use std::path::PathBuf;

const EDGES: &[ConversionEdge] = &[
    ConversionEdge::new("gpl", "act", 10),
    ConversionEdge::new("gpl", "json", 10),
    ConversionEdge::new("gpl", "txt", 10),
    ConversionEdge::new("gpl", "svg", 10),
    ConversionEdge::new("act", "gpl", 10),
    ConversionEdge::new("act", "json", 10),
    ConversionEdge::new("act", "txt", 10),
    ConversionEdge::new("act", "svg", 10),
    ConversionEdge::new("pal", "gpl", 10),
    ConversionEdge::new("pal", "act", 10),
    ConversionEdge::new("pal", "json", 10),
    ConversionEdge::new("pal", "txt", 10),
    ConversionEdge::new("pal", "svg", 10),
];

#[derive(Debug, Clone)]
struct Swatch {
    r: u8,
    g: u8,
    b: u8,
    name: String,
}

pub struct PaletteConverter;

impl PaletteConverter {
    pub fn new() -> Self {
        Self
    }
}

impl Default for PaletteConverter {
    fn default() -> Self {
        Self::new()
    }
}

fn parse_gpl(raw: &str) -> Vec<Swatch> {
    let mut out = Vec::new();
    for line in raw.lines() {
        let t = line.trim();
        if t.is_empty()
            || t.starts_with('#')
            || t.starts_with("GIMP")
            || t.starts_with("Name:")
            || t.starts_with("Columns:")
        {
            continue;
        }
        let mut parts = t.split_whitespace();
        let (Some(r), Some(g), Some(b)) = (
            parts.next().and_then(|s| s.parse::<u8>().ok()),
            parts.next().and_then(|s| s.parse::<u8>().ok()),
            parts.next().and_then(|s| s.parse::<u8>().ok()),
        ) else {
            continue;
        };
        let name = parts.collect::<Vec<_>>().join(" ");
        out.push(Swatch { r, g, b, name });
    }
    out
}

fn parse_act(bytes: &[u8]) -> Vec<Swatch> {
    let count = if bytes.len() >= 772 {
        u16::from_be_bytes([bytes[768], bytes[769]]).min(256) as usize
    } else {
        (bytes.len() / 3).min(256)
    };
    (0..count)
        .filter_map(|i| {
            let off = i * 3;
            Some(Swatch {
                r: *bytes.get(off)?,
                g: *bytes.get(off + 1)?,
                b: *bytes.get(off + 2)?,
                name: format!("Color {}", i + 1),
            })
        })
        .collect()
}

fn parse_pal(raw: &str) -> Vec<Swatch> {
    // Supports JASC-PAL text palettes.
    let mut out = Vec::new();
    for line in raw.lines().skip(3) {
        let mut parts = line.split_whitespace();
        if let (Some(r), Some(g), Some(b)) = (
            parts.next().and_then(|s| s.parse::<u8>().ok()),
            parts.next().and_then(|s| s.parse::<u8>().ok()),
            parts.next().and_then(|s| s.parse::<u8>().ok()),
        ) {
            out.push(Swatch {
                r,
                g,
                b,
                name: String::new(),
            });
        }
    }
    out
}

fn render_svg(swatches: &[Swatch]) -> String {
    let cols = swatches.len().clamp(1, 8);
    let rows = (swatches.len() + cols - 1) / cols;
    let cell = 64usize;
    let w = cols * cell;
    let h = rows * cell;
    let mut out = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{w}\" height=\"{h}\" viewBox=\"0 0 {w} {h}\">\n"
    );
    for (i, s) in swatches.iter().enumerate() {
        let x = (i % cols) * cell;
        let y = (i / cols) * cell;
        out.push_str(&format!(
            "  <rect x=\"{x}\" y=\"{y}\" width=\"{cell}\" height=\"{cell}\" fill=\"#{:02x}{:02x}{:02x}\"/>\n",
            s.r, s.g, s.b
        ));
    }
    out.push_str("</svg>\n");
    out
}

impl Converter for PaletteConverter {
    fn id(&self) -> &'static str {
        "palettes-rs"
    }

    fn description(&self) -> &'static str {
        "Built-in pure-Rust color palette converter (GPL, ACT, PAL, JSON, TXT, SVG swatch)"
    }

    fn is_available(&self) -> bool {
        true
    }

    fn edges(&self) -> &[ConversionEdge] {
        EDGES
    }

    fn convert(&self, ctx: &ConversionContext<'_>) -> Result<Vec<PathBuf>, ConversionError> {
        let bytes = fs::read(ctx.input)?;
        let swatches = match ctx.from {
            "gpl" => parse_gpl(&String::from_utf8_lossy(&bytes)),
            "act" => parse_act(&bytes),
            "pal" => parse_pal(&String::from_utf8_lossy(&bytes)),
            _ => {
                return Err(ConversionError::Unsupported(format!(
                    "palettes-rs cannot read '{}'",
                    ctx.from
                )));
            }
        };
        if swatches.is_empty() {
            return Err(ConversionError::Failed("no colors found in palette".into()));
        }

        match ctx.to {
            "gpl" => {
                let mut out = String::from("GIMP Palette\nName: FileCast Palette\nColumns: 8\n#\n");
                for s in &swatches {
                    out.push_str(&format!("{:3} {:3} {:3}\t{}\n", s.r, s.g, s.b, s.name));
                }
                fs::write(ctx.output, out)?;
            }
            "act" => {
                let mut buf = vec![0u8; 772];
                for (i, s) in swatches.iter().take(256).enumerate() {
                    buf[i * 3] = s.r;
                    buf[i * 3 + 1] = s.g;
                    buf[i * 3 + 2] = s.b;
                }
                let count = swatches.len().min(256) as u16;
                buf[768..770].copy_from_slice(&count.to_be_bytes());
                fs::write(ctx.output, buf)?;
            }
            "json" => {
                let arr: Vec<Value> = swatches
                    .iter()
                    .map(|s| {
                        json!({
                            "hex": format!("#{:02x}{:02x}{:02x}", s.r, s.g, s.b),
                            "r": s.r, "g": s.g, "b": s.b,
                            "name": s.name
                        })
                    })
                    .collect();
                fs::write(ctx.output, serde_json::to_string_pretty(&arr).unwrap())?;
            }
            "txt" => {
                let out = swatches
                    .iter()
                    .map(|s| format!("#{:02x}{:02x}{:02x}", s.r, s.g, s.b))
                    .collect::<Vec<_>>()
                    .join("\n")
                    + "\n";
                fs::write(ctx.output, out)?;
            }
            "svg" => fs::write(ctx.output, render_svg(&swatches))?,
            other => {
                return Err(ConversionError::Unsupported(format!(
                    "palettes-rs cannot write '{other}'"
                )));
            }
        }
        Ok(vec![ctx.output.clone()])
    }
}
