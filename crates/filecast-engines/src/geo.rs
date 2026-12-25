use filecast_core::job::{ConversionContext, ConversionError, Converter};
use filecast_core::planner::ConversionEdge;
use quick_xml::{Reader, XmlVersion};
use quick_xml::events::Event;
use serde_json::{Value, json};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

const EDGES: &[ConversionEdge] = &[
    ConversionEdge::new("geojson", "gpx", 10),
    ConversionEdge::new("geojson", "kml", 10),
    ConversionEdge::new("geojson", "csv", 10),
    ConversionEdge::new("gpx", "geojson", 10),
    ConversionEdge::new("gpx", "kml", 10),
    ConversionEdge::new("gpx", "csv", 10),
    ConversionEdge::new("kml", "geojson", 10),
    ConversionEdge::new("kml", "gpx", 10),
    ConversionEdge::new("kml", "csv", 10),
    ConversionEdge::new("shp", "geojson", 10),
    ConversionEdge::new("shp", "gpx", 10),
    ConversionEdge::new("shp", "kml", 10),
    ConversionEdge::new("shp", "csv", 10),
    ConversionEdge::new("gpkg", "geojson", 10),
    ConversionEdge::new("gpkg", "gpx", 10),
    ConversionEdge::new("gpkg", "kml", 10),
    ConversionEdge::new("gpkg", "csv", 10),
];

#[derive(Debug, Clone)]
struct GeoPoint {
    name: String,
    lat: f64,
    lon: f64,
    ele: Option<f64>,
}

pub struct GeoConverter;

impl GeoConverter {
    pub fn new() -> Self {
        Self
    }
}

impl Default for GeoConverter {
    fn default() -> Self {
        Self::new()
    }
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn parse_geojson(raw: &str) -> Result<Vec<GeoPoint>, ConversionError> {
    let v: Value = serde_json::from_str(raw)
        .map_err(|e| ConversionError::Failed(format!("invalid GeoJSON: {e}")))?;
    let mut pts = Vec::new();
    let features = match v.get("type").and_then(|t| t.as_str()) {
        Some("FeatureCollection") => v.get("features").and_then(|f| f.as_array()).cloned().unwrap_or_default(),
        Some("Feature") => vec![v],
        _ => Vec::new(),
    };

    for feat in features {
        let name = feat
            .get("properties")
            .and_then(|p| p.get("name"))
            .and_then(|n| n.as_str())
            .unwrap_or("")
            .to_string();
        let Some(geom) = feat.get("geometry") else {
            continue;
        };
        let gtype = geom.get("type").and_then(|t| t.as_str()).unwrap_or("");
        let Some(coords) = geom.get("coordinates") else {
            continue;
        };
        match gtype {
            "Point" => {
                if let Some(arr) = coords.as_array()
                    && arr.len() >= 2
                    && let (Some(lon), Some(lat)) = (arr[0].as_f64(), arr[1].as_f64())
                {
                    pts.push(GeoPoint {
                        name,
                        lat,
                        lon,
                        ele: arr.get(2).and_then(|e| e.as_f64()),
                    });
                }
            }
            "LineString" => {
                if let Some(arr) = coords.as_array() {
                    for c in arr {
                        if let Some(p) = c.as_array()
                            && p.len() >= 2
                            && let (Some(lon), Some(lat)) = (p[0].as_f64(), p[1].as_f64())
                        {
                            pts.push(GeoPoint {
                                name: name.clone(),
                                lat,
                                lon,
                                ele: p.get(2).and_then(|e| e.as_f64()),
                            });
                        }
                    }
                }
            }
            _ => {}
        }
    }
    Ok(pts)
}

fn parse_gpx(raw: &str) -> Result<Vec<GeoPoint>, ConversionError> {
    let mut reader = Reader::from_str(raw);
    reader.config_mut().trim_text(true);
    let mut pts = Vec::new();
    let mut cur: Option<GeoPoint> = None;
    let mut cur_tag = String::new();

    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                let tag = String::from_utf8_lossy(e.name().as_ref()).into_owned();
                if matches!(tag.as_str(), "wpt" | "trkpt" | "rtept") {
                    let mut lat = None;
                    let mut lon = None;
                    for a in e.attributes().flatten() {
                        let k = String::from_utf8_lossy(a.key.as_ref());
                        let val = a.normalized_value(XmlVersion::Implicit1_0).unwrap_or_default();
                        if k == "lat" {
                            lat = val.parse::<f64>().ok();
                        } else if k == "lon" {
                            lon = val.parse::<f64>().ok();
                        }
                    }
                    if let (Some(lat), Some(lon)) = (lat, lon) {
                        cur = Some(GeoPoint {
                            name: String::new(),
                            lat,
                            lon,
                            ele: None,
                        });
                    }
                } else {
                    cur_tag = tag;
                }
            }
            Ok(Event::Empty(e)) => {
                let tag = String::from_utf8_lossy(e.name().as_ref()).into_owned();
                if matches!(tag.as_str(), "wpt" | "trkpt" | "rtept") {
                    let mut lat = None;
                    let mut lon = None;
                    for a in e.attributes().flatten() {
                        let k = String::from_utf8_lossy(a.key.as_ref());
                        let val = a.normalized_value(XmlVersion::Implicit1_0).unwrap_or_default();
                        if k == "lat" {
                            lat = val.parse::<f64>().ok();
                        } else if k == "lon" {
                            lon = val.parse::<f64>().ok();
                        }
                    }
                    if let (Some(lat), Some(lon)) = (lat, lon) {
                        pts.push(GeoPoint {
                            name: String::new(),
                            lat,
                            lon,
                            ele: None,
                        });
                    }
                }
            }
            Ok(Event::Text(t)) => {
                if let Some(p) = cur.as_mut() {
                    let txt = t.xml_content(XmlVersion::Implicit1_0).unwrap_or_default();
                    if cur_tag == "name" {
                        p.name.push_str(&txt);
                    } else if cur_tag == "ele" {
                        p.ele = txt.parse::<f64>().ok();
                    }
                }
            }
            Ok(Event::GeneralRef(r)) => {
                if let Some(p) = cur.as_mut()
                    && cur_tag == "name"
                {
                    let raw = format!("&{};", r.decode().unwrap_or_default());
                    if let Ok(ch) = quick_xml::escape::unescape(&raw) {
                        p.name.push_str(&ch);
                    }
                }
            }
            Ok(Event::End(e)) => {
                let tag = String::from_utf8_lossy(e.name().as_ref()).into_owned();
                if matches!(tag.as_str(), "wpt" | "trkpt" | "rtept") {
                    if let Some(p) = cur.take() {
                        pts.push(p);
                    }
                } else if tag == cur_tag {
                    cur_tag.clear();
                }
            }
            Ok(Event::Eof) => break,
            Err(e) => return Err(ConversionError::Failed(format!("invalid GPX: {e}"))),
            _ => {}
        }
    }
    Ok(pts)
}

fn parse_kml(raw: &str) -> Result<Vec<GeoPoint>, ConversionError> {
    let mut reader = Reader::from_str(raw);
    reader.config_mut().trim_text(true);
    let mut pts = Vec::new();
    let mut cur_name = String::new();
    let mut cur_tag = String::new();

    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                cur_tag = String::from_utf8_lossy(e.name().as_ref()).into_owned();
            }
            Ok(Event::Text(t)) => {
                let txt = t.xml_content(XmlVersion::Implicit1_0).unwrap_or_default();
                if cur_tag == "name" {
                    cur_name.push_str(&txt);
                } else if cur_tag == "coordinates" {
                    for tuple in txt.split_whitespace() {
                        let parts: Vec<&str> = tuple.split(',').collect();
                        if parts.len() >= 2
                            && let (Ok(lon), Ok(lat)) =
                                (parts[0].parse::<f64>(), parts[1].parse::<f64>())
                        {
                            pts.push(GeoPoint {
                                name: cur_name.clone(),
                                lat,
                                lon,
                                ele: parts.get(2).and_then(|s| s.parse::<f64>().ok()),
                            });
                        }
                    }
                }
            }
            Ok(Event::End(e)) => {
                let tag = String::from_utf8_lossy(e.name().as_ref()).into_owned();
                if tag == "Placemark" {
                    cur_name.clear();
                }
                if tag == cur_tag {
                    cur_tag.clear();
                }
            }
            Ok(Event::Eof) => break,
            Err(e) => return Err(ConversionError::Failed(format!("invalid KML: {e}"))),
            _ => {}
        }
    }
    Ok(pts)
}

fn serialize_geo(to: &str, pts: &[GeoPoint]) -> Result<String, ConversionError> {
    match to {
        "geojson" => {
            let features: Vec<Value> = pts
                .iter()
                .map(|p| {
                    let coords = match p.ele {
                        Some(ele) => json!([p.lon, p.lat, ele]),
                        None => json!([p.lon, p.lat]),
                    };
                    json!({
                        "type": "Feature",
                        "properties": { "name": p.name },
                        "geometry": { "type": "Point", "coordinates": coords }
                    })
                })
                .collect();
            serde_json::to_string_pretty(&json!({
                "type": "FeatureCollection",
                "features": features
            }))
            .map_err(|e| ConversionError::Failed(e.to_string()))
        }
        "gpx" => {
            let mut out = String::from(
                "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<gpx version=\"1.1\" creator=\"FileCast\" xmlns=\"http://www.topografix.com/GPX/1/1\">\n",
            );
            for p in pts {
                out.push_str(&format!("  <wpt lat=\"{}\" lon=\"{}\">\n", p.lat, p.lon));
                if let Some(ele) = p.ele {
                    out.push_str(&format!("    <ele>{ele}</ele>\n"));
                }
                if !p.name.is_empty() {
                    out.push_str(&format!("    <name>{}</name>\n", xml_escape(&p.name)));
                }
                out.push_str("  </wpt>\n");
            }
            out.push_str("</gpx>\n");
            Ok(out)
        }
        "kml" => {
            let mut out = String::from(
                "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<kml xmlns=\"http://www.opengis.net/kml/2.2\">\n<Document>\n",
            );
            for p in pts {
                out.push_str("  <Placemark>\n");
                if !p.name.is_empty() {
                    out.push_str(&format!("    <name>{}</name>\n", xml_escape(&p.name)));
                }
                let coords = match p.ele {
                    Some(ele) => format!("{},{},{}", p.lon, p.lat, ele),
                    None => format!("{},{}", p.lon, p.lat),
                };
                out.push_str(&format!("    <Point><coordinates>{coords}</coordinates></Point>\n"));
                out.push_str("  </Placemark>\n");
            }
            out.push_str("</Document>\n</kml>\n");
            Ok(out)
        }
        "csv" => {
            let mut wtr = csv::Writer::from_writer(Vec::new());
            wtr.write_record(["name", "lat", "lon", "ele"])
                .map_err(|e| ConversionError::Failed(e.to_string()))?;
            for p in pts {
                wtr.write_record([
                    p.name.as_str(),
                    &p.lat.to_string(),
                    &p.lon.to_string(),
                    &p.ele.map(|e| e.to_string()).unwrap_or_default(),
                ])
                .map_err(|e| ConversionError::Failed(e.to_string()))?;
            }
            let bytes = wtr
                .into_inner()
                .map_err(|e| ConversionError::Failed(e.to_string()))?;
            String::from_utf8(bytes).map_err(|e| ConversionError::Failed(e.to_string()))
        }
        _ => Err(ConversionError::Unsupported(format!(
            "geo-rs cannot write '{to}'"
        ))),
    }
}

/// Parses ESRI Shapefile (`.shp`) Point, PolyLine, and Polygon records into GeoPoints.
fn parse_shp(bytes: &[u8]) -> Result<Vec<GeoPoint>, ConversionError> {
    if bytes.len() < 100 {
        return Err(ConversionError::Failed("truncated shapefile header".into()));
    }
    let file_code = i32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
    if file_code != 9994 {
        return Err(ConversionError::Failed("not a valid ESRI shapefile (magic != 9994)".into()));
    }
    let mut pos = 100usize;
    let mut pts = Vec::new();
    let f64_le = |off: usize| -> Option<f64> {
        let s = bytes.get(off..off + 8)?;
        Some(f64::from_le_bytes([s[0], s[1], s[2], s[3], s[4], s[5], s[6], s[7]]))
    };
    let i32_le = |off: usize| -> Option<i32> {
        let s = bytes.get(off..off + 4)?;
        Some(i32::from_le_bytes([s[0], s[1], s[2], s[3]]))
    };

    while pos + 8 <= bytes.len() {
        let rec_num = i32::from_be_bytes([bytes[pos], bytes[pos + 1], bytes[pos + 2], bytes[pos + 3]]);
        let words = i32::from_be_bytes([
            bytes[pos + 4],
            bytes[pos + 5],
            bytes[pos + 6],
            bytes[pos + 7],
        ]) as usize;
        pos += 8;
        let rec_bytes = words.saturating_mul(2);
        let rec_end = (pos + rec_bytes).min(bytes.len());
        let Some(stype) = i32_le(pos) else {
            break;
        };
        match stype {
            1 | 11 | 21 => {
                // Point / PointZ / PointM
                if let (Some(lon), Some(lat)) = (f64_le(pos + 4), f64_le(pos + 12)) {
                    pts.push(GeoPoint {
                        name: format!("Point {rec_num}"),
                        lat,
                        lon,
                        ele: if stype == 11 { f64_le(pos + 20) } else { None },
                    });
                }
            }
            3 | 5 => {
                // PolyLine / Polygon
                if let (Some(num_parts), Some(num_points)) = (i32_le(pos + 36), i32_le(pos + 40)) {
                    let pts_start = pos + 44 + (num_parts.max(0) as usize) * 4;
                    for i in 0..num_points.max(0) as usize {
                        let off = pts_start + i * 16;
                        if off + 16 > rec_end {
                            break;
                        }
                        if let (Some(lon), Some(lat)) = (f64_le(off), f64_le(off + 8)) {
                            pts.push(GeoPoint {
                                name: format!("Feature {rec_num}"),
                                lat,
                                lon,
                                ele: None,
                            });
                        }
                    }
                }
            }
            _ => {}
        }
        pos = rec_end;
    }
    Ok(pts)
}

/// Decodes a hex string into raw bytes.
fn decode_hex(s: &str) -> Option<Vec<u8>> {
    let clean = s.trim();
    if clean.is_empty() || !clean.len().is_multiple_of(2) {
        return None;
    }
    let bytes = clean.as_bytes();
    let mut out = Vec::with_capacity(bytes.len() / 2);
    for i in (0..bytes.len()).step_by(2) {
        let hi = (bytes[i] as char).to_digit(16)?;
        let lo = (bytes[i + 1] as char).to_digit(16)?;
        out.push(((hi << 4) | lo) as u8);
    }
    Some(out)
}

fn read_u32_dir(bytes: &[u8], off: usize, le: bool) -> Option<u32> {
    let s = bytes.get(off..off + 4)?;
    Some(if le {
        u32::from_le_bytes([s[0], s[1], s[2], s[3]])
    } else {
        u32::from_be_bytes([s[0], s[1], s[2], s[3]])
    })
}

fn read_f64_dir(bytes: &[u8], off: usize, le: bool) -> Option<f64> {
    let s = bytes.get(off..off + 8)?;
    Some(if le {
        f64::from_le_bytes([s[0], s[1], s[2], s[3], s[4], s[5], s[6], s[7]])
    } else {
        f64::from_be_bytes([s[0], s[1], s[2], s[3], s[4], s[5], s[6], s[7]])
    })
}

/// Parses an OGC WKB geometry starting at `*pos`, appending extracted coordinates.
fn parse_wkb_geom(bytes: &[u8], pos: &mut usize, name: &str, out: &mut Vec<GeoPoint>) {
    let Some(&bo) = bytes.get(*pos) else { return };
    *pos += 1;
    let le = bo == 1;
    let Some(raw_type) = read_u32_dir(bytes, *pos, le) else {
        return;
    };
    *pos += 4;

    // Support both EWKB flag bits and ISO SQL/MM type ranges (1000=Z, 2000=M, 3000=ZM).
    let ewkb_z = (raw_type & 0x8000_0000) != 0;
    let ewkb_m = (raw_type & 0x4000_0000) != 0;
    let has_srid = (raw_type & 0x2000_0000) != 0;
    let stripped = raw_type & 0x1FFF_FFFF;
    let iso_group = stripped / 1000;
    let gtype = stripped % 1000;
    let has_z = ewkb_z || iso_group == 1 || iso_group == 3;
    let has_m = ewkb_m || iso_group == 2 || iso_group == 3;
    if has_srid {
        *pos = pos.saturating_add(4);
    }

    let read_coord = |p: &mut usize| -> Option<(f64, f64, Option<f64>)> {
        let lon = read_f64_dir(bytes, *p, le)?;
        let lat = read_f64_dir(bytes, *p + 8, le)?;
        *p += 16;
        let ele = if has_z {
            let z = read_f64_dir(bytes, *p, le)?;
            *p += 8;
            Some(z)
        } else {
            None
        };
        if has_m {
            *p += 8;
        }
        Some((lon, lat, ele))
    };

    match gtype {
        1 => {
            if let Some((lon, lat, ele)) = read_coord(pos) {
                out.push(GeoPoint {
                    name: name.to_string(),
                    lat,
                    lon,
                    ele,
                });
            }
        }
        2 => {
            let Some(n) = read_u32_dir(bytes, *pos, le) else { return };
            *pos += 4;
            for _ in 0..n {
                if let Some((lon, lat, ele)) = read_coord(pos) {
                    out.push(GeoPoint {
                        name: name.to_string(),
                        lat,
                        lon,
                        ele,
                    });
                } else {
                    break;
                }
            }
        }
        3 => {
            let Some(rings) = read_u32_dir(bytes, *pos, le) else { return };
            *pos += 4;
            for _ in 0..rings {
                let Some(n) = read_u32_dir(bytes, *pos, le) else { return };
                *pos += 4;
                for _ in 0..n {
                    if let Some((lon, lat, ele)) = read_coord(pos) {
                        out.push(GeoPoint {
                            name: name.to_string(),
                            lat,
                            lon,
                            ele,
                        });
                    } else {
                        return;
                    }
                }
            }
        }
        4..=7 => {
            let Some(count) = read_u32_dir(bytes, *pos, le) else { return };
            *pos += 4;
            for _ in 0..count {
                parse_wkb_geom(bytes, pos, name, out);
            }
        }
        _ => {}
    }
}

fn quote_sql_ident(s: &str) -> String {
    format!("\"{}\"", s.replace('"', "\"\""))
}

/// Parses an OGC GeoPackage (`.gpkg`, SQLite3 database) using system `sqlite3`.
fn parse_gpkg(path: &Path) -> Result<Vec<GeoPoint>, ConversionError> {
    let sqlite3 = crate::find_in_path("sqlite3").ok_or_else(|| {
        ConversionError::EngineUnavailable {
            engine: "sqlite3".into(),
        }
    })?;

    let meta_out = Command::new(&sqlite3)
        .arg("-readonly")
        .arg("-separator")
        .arg("\x1f")
        .arg(path)
        .arg("SELECT table_name, column_name FROM gpkg_geometry_columns;")
        .output()
        .map_err(|e| ConversionError::Failed(format!("failed to invoke sqlite3: {e}")))?;

    if !meta_out.status.success() {
        let stderr = String::from_utf8_lossy(&meta_out.stderr);
        return Err(ConversionError::Failed(format!(
            "sqlite3 failed reading gpkg_geometry_columns: {}",
            stderr.trim()
        )));
    }

    let meta = String::from_utf8_lossy(&meta_out.stdout);
    let mut pts = Vec::new();
    for line in meta.lines() {
        let Some((table, col)) = line.split_once('\x1f') else {
            continue;
        };
        let table = table.trim();
        let col = col.trim();
        if table.is_empty() || col.is_empty() {
            continue;
        }
        let sql = format!(
            "SELECT hex({}) FROM {} WHERE {} IS NOT NULL;",
            quote_sql_ident(col),
            quote_sql_ident(table),
            quote_sql_ident(col)
        );
        let rows_out = Command::new(&sqlite3)
            .arg("-readonly")
            .arg(path)
            .arg(&sql)
            .output()
            .map_err(|e| ConversionError::Failed(format!("failed to query gpkg table: {e}")))?;
        if !rows_out.status.success() {
            continue;
        }
        let rows_str = String::from_utf8_lossy(&rows_out.stdout);
        for (idx, hex_row) in rows_str.lines().enumerate() {
            let Some(blob) = decode_hex(hex_row) else {
                continue;
            };
            // GeoPackage binary header: magic "GP", version (1B), flags (1B), srs_id (4B), envelope.
            if blob.len() < 8 || &blob[0..2] != b"GP" {
                continue;
            }
            let flags = blob[3];
            if (flags & 0x10) != 0 {
                // empty geometry
                continue;
            }
            let env_len = match (flags >> 1) & 0x07 {
                0 => 0usize,
                1 => 32,
                2 | 3 => 48,
                4 => 64,
                _ => continue,
            };
            let mut pos = 8 + env_len;
            if pos >= blob.len() {
                continue;
            }
            let label = format!("{table} {}", idx + 1);
            parse_wkb_geom(&blob, &mut pos, &label, &mut pts);
        }
    }

    if pts.is_empty() {
        return Err(ConversionError::Failed(
            "no geometry features found in GeoPackage".into(),
        ));
    }
    Ok(pts)
}

impl Converter for GeoConverter {
    fn id(&self) -> &'static str {
        "geo-rs"
    }

    fn description(&self) -> &'static str {
        "Built-in geospatial converter (GeoJSON, GPX, KML, SHP, GPKG*, CSV)"
    }

    fn is_available(&self) -> bool {
        true
    }

    fn edges(&self) -> &[ConversionEdge] {
        EDGES
    }

    fn convert(&self, ctx: &ConversionContext<'_>) -> Result<Vec<PathBuf>, ConversionError> {
        let pts = match ctx.from {
            "geojson" => parse_geojson(&fs::read_to_string(ctx.input)?)?,
            "gpx" => parse_gpx(&fs::read_to_string(ctx.input)?)?,
            "kml" => parse_kml(&fs::read_to_string(ctx.input)?)?,
            "shp" => parse_shp(&fs::read(ctx.input)?)?,
            "gpkg" => parse_gpkg(ctx.input)?,
            _ => {
                return Err(ConversionError::Unsupported(format!(
                    "geo-rs cannot read '{}'",
                    ctx.from
                )));
            }
        };
        let rendered = serialize_geo(ctx.to, &pts)?;
        fs::write(ctx.output, rendered)?;
        Ok(vec![ctx.output.clone()])
    }
}
