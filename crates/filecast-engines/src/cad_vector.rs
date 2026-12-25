use filecast_core::job::{ConversionContext, ConversionError, Converter};
use filecast_core::planner::ConversionEdge;
use quick_xml::{Reader, XmlVersion};
use quick_xml::events::Event;
use std::fs;
use std::path::PathBuf;

const EDGES: &[ConversionEdge] = &[
    ConversionEdge::new("svg", "dxf", 12),
    ConversionEdge::new("dxf", "svg", 10),
];

pub struct CadVectorConverter;

impl CadVectorConverter {
    pub fn new() -> Self {
        Self
    }
}

impl Default for CadVectorConverter {
    fn default() -> Self {
        Self::new()
    }
}

fn attr_f64(e: &quick_xml::events::BytesStart<'_>, name: &[u8]) -> Option<f64> {
    for a in e.attributes().flatten() {
        if a.key.as_ref() == name {
            let v = a.normalized_value(XmlVersion::Implicit1_0).ok()?;
            let clean = v
                .trim()
                .trim_end_matches("px")
                .trim_end_matches("pt")
                .trim_end_matches("mm");
            return clean.parse::<f64>().ok();
        }
    }
    None
}

fn attr_str(e: &quick_xml::events::BytesStart<'_>, name: &[u8]) -> Option<String> {
    for a in e.attributes().flatten() {
        if a.key.as_ref() == name {
            return Some(
                a.normalized_value(XmlVersion::Implicit1_0)
                    .ok()?
                    .into_owned(),
            );
        }
    }
    None
}

fn parse_points(raw: &str) -> Vec<(f64, f64)> {
    let nums: Vec<f64> = raw
        .split(|c: char| c.is_whitespace() || c == ',')
        .filter(|s| !s.is_empty())
        .filter_map(|s| s.parse::<f64>().ok())
        .collect();
    nums.chunks_exact(2).map(|c| (c[0], c[1])).collect()
}

fn dxf_line(out: &mut String, x1: f64, y1: f64, x2: f64, y2: f64) {
    out.push_str(&format!(
        "0\nLINE\n8\n0\n10\n{x1:.4}\n20\n{y1:.4}\n30\n0.0\n11\n{x2:.4}\n21\n{y2:.4}\n31\n0.0\n"
    ));
}

fn svg_to_dxf(svg: &str) -> Result<String, ConversionError> {
    let mut reader = Reader::from_str(svg);
    let mut out = String::from("0\nSECTION\n2\nHEADER\n9\n$ACADVER\n1\nAC1009\n0\nENDSEC\n0\nSECTION\n2\nENTITIES\n");
    let mut count = 0usize;
    let mut flip_h = 0.0f64;

    loop {
        let ev = match reader.read_event() {
            Ok(e) => e,
            Err(e) => return Err(ConversionError::Failed(format!("invalid SVG: {e}"))),
        };
        let e = match ev {
            Event::Start(s) | Event::Empty(s) => s,
            Event::Eof => break,
            _ => continue,
        };
        let tag = e.name();
        let tag_bytes = tag.as_ref();
        match tag_bytes {
            b"svg" => {
                if let Some(h) = attr_f64(&e, b"height") {
                    flip_h = h;
                } else if let Some(vb) = attr_str(&e, b"viewBox") {
                    let vals: Vec<f64> = vb
                        .split_whitespace()
                        .filter_map(|s| s.parse().ok())
                        .collect();
                    if vals.len() == 4 {
                        flip_h = vals[3];
                    }
                }
            }
            b"line" => {
                let x1 = attr_f64(&e, b"x1").unwrap_or(0.0);
                let y1 = attr_f64(&e, b"y1").unwrap_or(0.0);
                let x2 = attr_f64(&e, b"x2").unwrap_or(0.0);
                let y2 = attr_f64(&e, b"y2").unwrap_or(0.0);
                let fy = |y: f64| if flip_h > 0.0 { flip_h - y } else { -y };
                dxf_line(&mut out, x1, fy(y1), x2, fy(y2));
                count += 1;
            }
            b"rect" => {
                let x = attr_f64(&e, b"x").unwrap_or(0.0);
                let y = attr_f64(&e, b"y").unwrap_or(0.0);
                let w = attr_f64(&e, b"width").unwrap_or(0.0);
                let h = attr_f64(&e, b"height").unwrap_or(0.0);
                let fy = |yy: f64| if flip_h > 0.0 { flip_h - yy } else { -yy };
                dxf_line(&mut out, x, fy(y), x + w, fy(y));
                dxf_line(&mut out, x + w, fy(y), x + w, fy(y + h));
                dxf_line(&mut out, x + w, fy(y + h), x, fy(y + h));
                dxf_line(&mut out, x, fy(y + h), x, fy(y));
                count += 4;
            }
            b"circle" => {
                let cx = attr_f64(&e, b"cx").unwrap_or(0.0);
                let cy = attr_f64(&e, b"cy").unwrap_or(0.0);
                let r = attr_f64(&e, b"r").unwrap_or(0.0);
                if r > 0.0 {
                    let y = if flip_h > 0.0 { flip_h - cy } else { -cy };
                    out.push_str(&format!(
                        "0\nCIRCLE\n8\n0\n10\n{cx:.4}\n20\n{y:.4}\n30\n0.0\n40\n{r:.4}\n"
                    ));
                    count += 1;
                }
            }
            b"ellipse" => {
                let cx = attr_f64(&e, b"cx").unwrap_or(0.0);
                let cy = attr_f64(&e, b"cy").unwrap_or(0.0);
                let rx = attr_f64(&e, b"rx").unwrap_or(0.0);
                let ry = attr_f64(&e, b"ry").unwrap_or(0.0);
                if rx > 0.0 && ry > 0.0 {
                    let y = if flip_h > 0.0 { flip_h - cy } else { -cy };
                    // Approximate ellipse as a closed 36-segment line loop for maximum R12 compatibility.
                    let segs = 36usize;
                    for i in 0..segs {
                        let a0 = (i as f64 / segs as f64) * std::f64::consts::TAU;
                        let a1 = ((i + 1) as f64 / segs as f64) * std::f64::consts::TAU;
                        dxf_line(
                            &mut out,
                            cx + rx * a0.cos(),
                            y + ry * a0.sin(),
                            cx + rx * a1.cos(),
                            y + ry * a1.sin(),
                        );
                    }
                    count += segs;
                }
            }
            b"polyline" | b"polygon" => {
                if let Some(pts_raw) = attr_str(&e, b"points") {
                    let pts = parse_points(&pts_raw);
                    let fy = |y: f64| if flip_h > 0.0 { flip_h - y } else { -y };
                    for w in pts.windows(2) {
                        dxf_line(&mut out, w[0].0, fy(w[0].1), w[1].0, fy(w[1].1));
                        count += 1;
                    }
                    if tag_bytes == b"polygon" && pts.len() >= 3 {
                        let first = pts[0];
                        let last = pts[pts.len() - 1];
                        dxf_line(&mut out, last.0, fy(last.1), first.0, fy(first.1));
                        count += 1;
                    }
                }
            }
            _ => {}
        }
    }

    if count == 0 {
        return Err(ConversionError::Failed(
            "no vector primitives (line/rect/circle/ellipse/polyline/polygon) found in SVG".into(),
        ));
    }

    out.push_str("0\nENDSEC\n0\nEOF\n");
    Ok(out)
}

#[derive(Debug)]
enum DxfEntity {
    Line(f64, f64, f64, f64),
    Circle(f64, f64, f64),
    Arc(f64, f64, f64, f64, f64),
    Polyline(Vec<(f64, f64)>, bool),
}

fn dxf_to_svg(raw: &str) -> Result<String, ConversionError> {
    let lines: Vec<&str> = raw.lines().map(str::trim).collect();
    let mut pairs = Vec::with_capacity(lines.len() / 2);
    let mut i = 0;
    while i + 1 < lines.len() {
        if let Ok(code) = lines[i].parse::<i32>() {
            pairs.push((code, lines[i + 1]));
        }
        i += 2;
    }

    let mut entities = Vec::new();
    let mut in_entities = false;
    let mut idx = 0;
    while idx < pairs.len() {
        let (code, val) = pairs[idx];
        if code == 2 && val.eq_ignore_ascii_case("ENTITIES") {
            in_entities = true;
            idx += 1;
            continue;
        }
        if in_entities && code == 0 && val.eq_ignore_ascii_case("ENDSEC") {
            break;
        }
        if in_entities && code == 0 {
            let etype = val.to_ascii_uppercase();
            idx += 1;
            let mut x1 = 0.0;
            let mut y1 = 0.0;
            let mut x2 = 0.0;
            let mut y2 = 0.0;
            let mut r = 0.0;
            let mut sa = 0.0;
            let mut ea = 0.0;
            let mut closed = false;
            let mut pts: Vec<(f64, f64)> = Vec::new();
            let mut pending_x: Option<f64> = None;

            while idx < pairs.len() && pairs[idx].0 != 0 {
                let (c, v) = pairs[idx];
                if let Ok(num) = v.parse::<f64>() {
                    match c {
                        10 => {
                            x1 = num;
                            pending_x = Some(num);
                        }
                        20 => {
                            y1 = num;
                            if let Some(px) = pending_x.take() {
                                pts.push((px, num));
                            }
                        }
                        11 => x2 = num,
                        21 => y2 = num,
                        40 => r = num,
                        50 => sa = num,
                        51 => ea = num,
                        70 => closed = (num as i32 & 1) != 0,
                        _ => {}
                    }
                }
                idx += 1;
            }

            match etype.as_str() {
                "LINE" => entities.push(DxfEntity::Line(x1, y1, x2, y2)),
                "CIRCLE" if r > 0.0 => entities.push(DxfEntity::Circle(x1, y1, r)),
                "ARC" if r > 0.0 => entities.push(DxfEntity::Arc(x1, y1, r, sa, ea)),
                "LWPOLYLINE" if pts.len() >= 2 => entities.push(DxfEntity::Polyline(pts, closed)),
                _ => {}
            }
            continue;
        }
        idx += 1;
    }

    if entities.is_empty() {
        return Err(ConversionError::Failed(
            "no LINE/CIRCLE/ARC/LWPOLYLINE entities found in DXF".into(),
        ));
    }

    let (mut min_x, mut min_y, mut max_x, mut max_y) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
    let mut grow = |x: f64, y: f64| {
        min_x = min_x.min(x);
        min_y = min_y.min(y);
        max_x = max_x.max(x);
        max_y = max_y.max(y);
    };
    for ent in &entities {
        match ent {
            DxfEntity::Line(x1, y1, x2, y2) => {
                grow(*x1, -*y1);
                grow(*x2, -*y2);
            }
            DxfEntity::Circle(cx, cy, r) | DxfEntity::Arc(cx, cy, r, _, _) => {
                grow(cx - r, -cy - r);
                grow(cx + r, -cy + r);
            }
            DxfEntity::Polyline(pts, _) => {
                for &(x, y) in pts {
                    grow(x, -y);
                }
            }
        }
    }

    let span_x = (max_x - min_x).max(1.0);
    let span_y = (max_y - min_y).max(1.0);
    let pad = (span_x.max(span_y) * 0.04).max(4.0);
    let sw = (span_x.max(span_y) * 0.004).max(0.5);
    let vw = span_x + pad * 2.0;
    let vh = span_y + pad * 2.0;
    let vx = min_x - pad;
    let vy = min_y - pad;

    let mut svg = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{:.0}\" height=\"{:.0}\" viewBox=\"{vx:.2} {vy:.2} {vw:.2} {vh:.2}\">\n  <rect x=\"{vx:.2}\" y=\"{vy:.2}\" width=\"{vw:.2}\" height=\"{vh:.2}\" fill=\"#ffffff\"/>\n  <g fill=\"none\" stroke=\"#111827\" stroke-width=\"{sw:.3}\" stroke-linecap=\"round\">\n",
        vw.clamp(128.0, 1600.0),
        vh.clamp(128.0, 1600.0)
    );

    for ent in entities {
        match ent {
            DxfEntity::Line(x1, y1, x2, y2) => {
                svg.push_str(&format!(
                    "    <line x1=\"{x1:.3}\" y1=\"{:.3}\" x2=\"{x2:.3}\" y2=\"{:.3}\"/>\n",
                    -y1, -y2
                ));
            }
            DxfEntity::Circle(cx, cy, r) => {
                svg.push_str(&format!(
                    "    <circle cx=\"{cx:.3}\" cy=\"{:.3}\" r=\"{r:.3}\"/>\n",
                    -cy
                ));
            }
            DxfEntity::Arc(cx, cy, r, sa, ea) => {
                let s = sa.to_radians();
                let mut e = ea.to_radians();
                if e <= s {
                    e += std::f64::consts::TAU;
                }
                let x1 = cx + r * s.cos();
                let y1 = -(cy + r * s.sin());
                let x2 = cx + r * e.cos();
                let y2 = -(cy + r * e.sin());
                let large = if e - s > std::f64::consts::PI { 1 } else { 0 };
                svg.push_str(&format!(
                    "    <path d=\"M {x1:.3} {y1:.3} A {r:.3} {r:.3} 0 {large} 0 {x2:.3} {y2:.3}\"/>\n"
                ));
            }
            DxfEntity::Polyline(pts, closed) => {
                let list = pts
                    .iter()
                    .map(|(x, y)| format!("{x:.3},{:.3}", -y))
                    .collect::<Vec<_>>()
                    .join(" ");
                let tag = if closed { "polygon" } else { "polyline" };
                svg.push_str(&format!("    <{tag} points=\"{list}\"/>\n"));
            }
        }
    }

    svg.push_str("  </g>\n</svg>\n");
    Ok(svg)
}

impl Converter for CadVectorConverter {
    fn id(&self) -> &'static str {
        "cad-rs"
    }

    fn description(&self) -> &'static str {
        "Built-in pure-Rust SVG <-> DXF converter (auto-chains DXF -> PNG/JPG/PDF)"
    }

    fn is_available(&self) -> bool {
        true
    }

    fn edges(&self) -> &[ConversionEdge] {
        EDGES
    }

    fn convert(&self, ctx: &ConversionContext<'_>) -> Result<Vec<PathBuf>, ConversionError> {
        let raw = fs::read_to_string(ctx.input)?;
        let out = match (ctx.from, ctx.to) {
            ("svg", "dxf") => svg_to_dxf(&raw)?,
            ("dxf", "svg") => dxf_to_svg(&raw)?,
            _ => {
                return Err(ConversionError::Unsupported(format!(
                    "cad-rs cannot convert '{}' to '{}'",
                    ctx.from, ctx.to
                )));
            }
        };
        fs::write(ctx.output, out)?;
        Ok(vec![ctx.output.clone()])
    }
}

const DWG_EDGES: &[ConversionEdge] = &[ConversionEdge::new("dwg", "dxf", 15)];

/// Optional LibreDWG `dwg2dxf` adapter (auto-chains `dwg -> dxf -> svg -> png/pdf`).
pub struct DwgConverter {
    bin: Option<PathBuf>,
}

impl DwgConverter {
    pub fn detect() -> Self {
        Self {
            bin: crate::find_in_path("dwg2dxf"),
        }
    }
}

impl Converter for DwgConverter {
    fn id(&self) -> &'static str {
        "dwg2dxf"
    }

    fn description(&self) -> &'static str {
        "LibreDWG dwg2dxf adapter (DWG -> DXF; auto-chains DXF -> SVG -> PNG/PDF)"
    }

    fn is_available(&self) -> bool {
        self.bin.is_some()
    }

    fn edges(&self) -> &[ConversionEdge] {
        DWG_EDGES
    }

    fn convert(&self, ctx: &ConversionContext<'_>) -> Result<Vec<PathBuf>, ConversionError> {
        let bin = self
            .bin
            .as_ref()
            .ok_or_else(|| ConversionError::EngineUnavailable {
                engine: self.id().into(),
            })?;
        let status = std::process::Command::new(bin)
            .arg("-y")
            .arg("-o")
            .arg(ctx.output)
            .arg(ctx.input)
            .output()
            .map_err(|e| ConversionError::Failed(format!("failed to run dwg2dxf: {e}")))?;
        if !status.status.success() {
            let err = String::from_utf8_lossy(&status.stderr);
            return Err(ConversionError::Failed(format!(
                "dwg2dxf failed: {}",
                err.trim()
            )));
        }
        if !ctx.output.exists() {
            return Err(ConversionError::Failed(
                "dwg2dxf exited cleanly but produced no output file".into(),
            ));
        }
        Ok(vec![ctx.output.clone()])
    }
}
