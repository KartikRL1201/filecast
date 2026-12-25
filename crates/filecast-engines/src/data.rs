use filecast_core::job::{ConversionContext, ConversionError, Converter};
use filecast_core::planner::ConversionEdge;
use quick_xml::XmlVersion;
use quick_xml::events::{BytesEnd, BytesStart, BytesText, Event};
use quick_xml::{Reader, Writer};
use serde_json::{Map, Value};
use std::collections::BTreeSet;
use std::fs;
use std::io::Cursor;
use std::path::PathBuf;

const EDGES: &[ConversionEdge] = &[
    ConversionEdge::new("json", "yaml", 10),
    ConversionEdge::new("json", "toml", 10),
    ConversionEdge::new("json", "csv", 10),
    ConversionEdge::new("json", "xml", 10),
    ConversionEdge::new("yaml", "json", 10),
    ConversionEdge::new("yaml", "toml", 10),
    ConversionEdge::new("yaml", "csv", 10),
    ConversionEdge::new("yaml", "xml", 10),
    ConversionEdge::new("toml", "json", 10),
    ConversionEdge::new("toml", "yaml", 10),
    ConversionEdge::new("toml", "xml", 10),
    ConversionEdge::new("csv", "json", 10),
    ConversionEdge::new("csv", "yaml", 10),
    ConversionEdge::new("csv", "xml", 10),
    ConversionEdge::new("xml", "json", 10),
    ConversionEdge::new("xml", "yaml", 10),
    ConversionEdge::new("jsonl", "json", 10),
    ConversionEdge::new("json", "jsonl", 10),
];

pub struct DataConverter;

impl DataConverter {
    pub fn new() -> Self {
        Self
    }
}

impl Default for DataConverter {
    fn default() -> Self {
        Self::new()
    }
}

fn parse_input(fmt: &str, text: &str) -> Result<Value, ConversionError> {
    match fmt {
        "json" => serde_json::from_str(text)
            .map_err(|e| ConversionError::Failed(format!("invalid JSON: {e}"))),
        "jsonl" => {
            let mut items = Vec::new();
            for (idx, line) in text.lines().enumerate() {
                let t = line.trim();
                if t.is_empty() {
                    continue;
                }
                let v: Value = serde_json::from_str(t).map_err(|e| {
                    ConversionError::Failed(format!("invalid JSONL line {}: {e}", idx + 1))
                })?;
                items.push(v);
            }
            Ok(Value::Array(items))
        }
        "yaml" => serde_yaml_ng::from_str(text)
            .map_err(|e| ConversionError::Failed(format!("invalid YAML: {e}"))),
        "toml" => {
            let tv: toml::Value = toml::from_str(text)
                .map_err(|e| ConversionError::Failed(format!("invalid TOML: {e}")))?;
            serde_json::to_value(tv)
                .map_err(|e| ConversionError::Failed(format!("TOML conversion error: {e}")))
        }
        "csv" => parse_csv(text),
        "xml" => parse_xml(text),
        _ => Err(ConversionError::Unsupported(format!(
            "data-rs cannot read '{fmt}'"
        ))),
    }
}

fn parse_csv(text: &str) -> Result<Value, ConversionError> {
    let mut rdr = csv::Reader::from_reader(text.as_bytes());
    let headers: Vec<String> = rdr
        .headers()
        .map_err(|e| ConversionError::Failed(format!("invalid CSV header: {e}")))?
        .iter()
        .map(ToString::to_string)
        .collect();

    let mut rows = Vec::new();
    for rec in rdr.records() {
        let rec = rec.map_err(|e| ConversionError::Failed(format!("invalid CSV row: {e}")))?;
        let mut obj = Map::new();
        for (i, key) in headers.iter().enumerate() {
            let cell = rec.get(i).unwrap_or("");
            obj.insert(key.clone(), Value::String(cell.to_string()));
        }
        rows.push(Value::Object(obj));
    }
    Ok(Value::Array(rows))
}

fn parse_xml(text: &str) -> Result<Value, ConversionError> {
    let mut reader = Reader::from_str(text);
    reader.config_mut().trim_text(true);
    let mut stack: Vec<(String, Map<String, Value>, Option<String>)> = Vec::new();
    let mut root: Option<(String, Value)> = None;

    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                let name = String::from_utf8_lossy(e.name().as_ref()).into_owned();
                let mut map = Map::new();
                for attr in e.attributes().flatten() {
                    let k = format!("@{}", String::from_utf8_lossy(attr.key.as_ref()));
                    let v = attr
                        .normalized_value(XmlVersion::Implicit1_0)
                        .unwrap_or_default()
                        .into_owned();
                    map.insert(k, Value::String(v));
                }
                stack.push((name, map, None));
            }
            Ok(Event::Text(t)) => {
                let val = t
                    .xml_content(XmlVersion::Implicit1_0)
                    .unwrap_or_default()
                    .into_owned();
                if !val.is_empty()
                    && let Some(top) = stack.last_mut()
                {
                    match top.2.as_mut() {
                        Some(existing) => existing.push_str(&val),
                        None => top.2 = Some(val),
                    }
                }
            }
            Ok(Event::GeneralRef(r)) => {
                let raw = format!("&{};", r.decode().unwrap_or_default());
                let val = quick_xml::escape::unescape(&raw)
                    .unwrap_or_default()
                    .into_owned();
                if !val.is_empty()
                    && let Some(top) = stack.last_mut()
                {
                    match top.2.as_mut() {
                        Some(existing) => existing.push_str(&val),
                        None => top.2 = Some(val),
                    }
                }
            }
            Ok(Event::End(_)) => {
                if let Some((name, map, text_val)) = stack.pop() {
                    let node_val = if map.is_empty() {
                        Value::String(text_val.unwrap_or_default())
                    } else {
                        let mut m = map;
                        if let Some(t) = text_val {
                            m.insert("#text".into(), Value::String(t));
                        }
                        Value::Object(m)
                    };

                    if let Some(parent) = stack.last_mut() {
                        insert_xml_child(&mut parent.1, name, node_val);
                    } else {
                        root = Some((name, node_val));
                    }
                }
            }
            Ok(Event::Eof) => break,
            Err(e) => return Err(ConversionError::Failed(format!("invalid XML: {e}"))),
            _ => {}
        }
    }

    let mut out = Map::new();
    if let Some((k, v)) = root {
        out.insert(k, v);
    }
    Ok(Value::Object(out))
}

fn insert_xml_child(map: &mut Map<String, Value>, key: String, val: Value) {
    match map.remove(&key) {
        None => {
            map.insert(key, val);
        }
        Some(Value::Array(mut arr)) => {
            arr.push(val);
            map.insert(key, Value::Array(arr));
        }
        Some(existing) => {
            map.insert(key, Value::Array(vec![existing, val]));
        }
    }
}

fn serialize_output(fmt: &str, value: &Value) -> Result<String, ConversionError> {
    match fmt {
        "json" => serde_json::to_string_pretty(value)
            .map_err(|e| ConversionError::Failed(format!("JSON serialize failed: {e}"))),
        "jsonl" => {
            let items = match value {
                Value::Array(arr) => arr.as_slice(),
                other => std::slice::from_ref(other),
            };
            let mut lines = Vec::with_capacity(items.len());
            for item in items {
                lines.push(
                    serde_json::to_string(item)
                        .map_err(|e| ConversionError::Failed(format!("JSONL serialize failed: {e}")))?,
                );
            }
            Ok(lines.join("\n"))
        }
        "yaml" => serde_yaml_ng::to_string(value)
            .map_err(|e| ConversionError::Failed(format!("YAML serialize failed: {e}"))),
        "toml" => {
            let table = match value {
                Value::Object(_) => value.clone(),
                other => {
                    let mut m = Map::new();
                    m.insert("items".into(), other.clone());
                    Value::Object(m)
                }
            };
            toml::to_string_pretty(&table)
                .map_err(|e| ConversionError::Failed(format!("TOML serialize failed: {e}")))
        }
        "csv" => write_csv(value),
        "xml" => write_xml(value),
        _ => Err(ConversionError::Unsupported(format!(
            "data-rs cannot write '{fmt}'"
        ))),
    }
}

fn write_csv(value: &Value) -> Result<String, ConversionError> {
    let rows = match value {
        Value::Array(arr) => arr.as_slice(),
        Value::Object(_) => std::slice::from_ref(value),
        _ => {
            return Err(ConversionError::Failed(
                "CSV output requires an array of objects or an object".into(),
            ));
        }
    };

    let mut headers = BTreeSet::new();
    for row in rows {
        if let Value::Object(map) = row {
            headers.extend(map.keys().cloned());
        }
    }
    let header_vec: Vec<String> = headers.into_iter().collect();

    let mut wtr = csv::Writer::from_writer(Vec::new());
    wtr.write_record(&header_vec)
        .map_err(|e| ConversionError::Failed(format!("CSV header error: {e}")))?;
    for row in rows {
        let map = row.as_object();
        let record: Vec<String> = header_vec
            .iter()
            .map(|h| match map.and_then(|m| m.get(h)) {
                Some(Value::String(s)) => s.clone(),
                Some(Value::Null) | None => String::new(),
                Some(other) => other.to_string(),
            })
            .collect();
        wtr.write_record(&record)
            .map_err(|e| ConversionError::Failed(format!("CSV write error: {e}")))?;
    }
    let bytes = wtr
        .into_inner()
        .map_err(|e| ConversionError::Failed(format!("CSV flush error: {e}")))?;
    String::from_utf8(bytes).map_err(|e| ConversionError::Failed(e.to_string()))
}

fn write_xml_value(
    writer: &mut Writer<Cursor<Vec<u8>>>,
    tag: &str,
    val: &Value,
) -> Result<(), ConversionError> {
    match val {
        Value::Array(items) => {
            for item in items {
                write_xml_value(writer, tag, item)?;
            }
        }
        Value::Object(map) => {
            writer
                .write_event(Event::Start(BytesStart::new(tag)))
                .map_err(|e| ConversionError::Failed(e.to_string()))?;
            for (k, v) in map {
                let safe_tag = k.trim_start_matches('@').replace(' ', "_");
                write_xml_value(writer, &safe_tag, v)?;
            }
            writer
                .write_event(Event::End(BytesEnd::new(tag)))
                .map_err(|e| ConversionError::Failed(e.to_string()))?;
        }
        scalar => {
            let text = match scalar {
                Value::String(s) => s.clone(),
                Value::Null => String::new(),
                other => other.to_string(),
            };
            writer
                .write_event(Event::Start(BytesStart::new(tag)))
                .map_err(|e| ConversionError::Failed(e.to_string()))?;
            writer
                .write_event(Event::Text(BytesText::new(&text)))
                .map_err(|e| ConversionError::Failed(e.to_string()))?;
            writer
                .write_event(Event::End(BytesEnd::new(tag)))
                .map_err(|e| ConversionError::Failed(e.to_string()))?;
        }
    }
    Ok(())
}

fn write_xml(value: &Value) -> Result<String, ConversionError> {
    let mut writer = Writer::new_with_indent(Cursor::new(Vec::new()), b' ', 2);
    match value {
        Value::Object(map) if map.len() == 1 => {
            let (k, v) = map.iter().next().unwrap();
            write_xml_value(&mut writer, k, v)?;
        }
        Value::Array(items) => {
            writer
                .write_event(Event::Start(BytesStart::new("root")))
                .map_err(|e| ConversionError::Failed(e.to_string()))?;
            for item in items {
                write_xml_value(&mut writer, "item", item)?;
            }
            writer
                .write_event(Event::End(BytesEnd::new("root")))
                .map_err(|e| ConversionError::Failed(e.to_string()))?;
        }
        other => {
            write_xml_value(&mut writer, "root", other)?;
        }
    }
    let bytes = writer.into_inner().into_inner();
    String::from_utf8(bytes).map_err(|e| ConversionError::Failed(e.to_string()))
}

impl Converter for DataConverter {
    fn id(&self) -> &'static str {
        "data-rs"
    }

    fn description(&self) -> &'static str {
        "Built-in pure-Rust structured data converter (JSON, JSONL, YAML, TOML, CSV, XML)"
    }

    fn is_available(&self) -> bool {
        true
    }

    fn edges(&self) -> &[ConversionEdge] {
        EDGES
    }

    fn convert(&self, ctx: &ConversionContext<'_>) -> Result<Vec<PathBuf>, ConversionError> {
        let text = fs::read_to_string(ctx.input)?;
        let value = parse_input(ctx.from, &text)?;
        let rendered = serialize_output(ctx.to, &value)?;
        fs::write(ctx.output, rendered)?;
        Ok(vec![ctx.output.clone()])
    }
}
