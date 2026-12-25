use filecast_core::job::{ConversionContext, ConversionError, Converter};
use filecast_core::planner::ConversionEdge;
use quick_xml::Reader;
use quick_xml::events::Event;
use serde_json::{Value, json};
use std::fs;
use std::path::PathBuf;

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
                        let val = a.unescape_value().unwrap_or_default();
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
                        let val = a.unescape_value().unwrap_or_default();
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
                    let txt = t.unescape().unwrap_or_default().into_owned();
                    if cur_tag == "name" {
                        p.name = txt;
                    } else if cur_tag == "ele" {
                        p.ele = txt.parse::<f64>().ok();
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
                let txt = t.unescape().unwrap_or_default().into_owned();
                if cur_tag == "name" {
                    cur_name = txt;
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

impl Converter for GeoConverter {
    fn id(&self) -> &'static str {
        "geo-rs"
    }

    fn description(&self) -> &'static str {
        "Built-in pure-Rust geospatial converter (GeoJSON, GPX, KML, SHP, CSV)"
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
