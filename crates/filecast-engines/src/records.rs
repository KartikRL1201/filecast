use filecast_core::job::{ConversionContext, ConversionError, Converter};
use filecast_core::planner::ConversionEdge;
use serde_json::{Value, json};
use std::fs;
use std::path::PathBuf;

const EDGES: &[ConversionEdge] = &[
    // Contacts (vCard)
    ConversionEdge::new("vcf", "csv", 10),
    ConversionEdge::new("vcf", "json", 10),
    // Calendar (iCalendar)
    ConversionEdge::new("ics", "csv", 10),
    ConversionEdge::new("ics", "json", 10),
    // Email (EML)
    ConversionEdge::new("eml", "txt", 10),
    ConversionEdge::new("eml", "html", 10),
    ConversionEdge::new("eml", "json", 10),
    // HAR (HTTP Archive)
    ConversionEdge::new("har", "csv", 10),
    ConversionEdge::new("har", "json", 10),
    // Bioinformatics sequence alignments
    ConversionEdge::new("fasta", "nex", 10),
    ConversionEdge::new("fasta", "phy", 10),
    ConversionEdge::new("nex", "fasta", 10),
    ConversionEdge::new("nex", "phy", 10),
    ConversionEdge::new("phy", "fasta", 10),
    ConversionEdge::new("phy", "nex", 10),
    // Obsidian JSON Canvas
    ConversionEdge::new("canvas", "md", 10),
    ConversionEdge::new("canvas", "svg", 10),
    ConversionEdge::new("canvas", "txt", 10),
];

pub struct RecordsConverter;

impl RecordsConverter {
    pub fn new() -> Self {
        Self
    }
}

impl Default for RecordsConverter {
    fn default() -> Self {
        Self::new()
    }
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn html_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn write_csv_rows(headers: &[&str], rows: &[Vec<String>]) -> Result<String, ConversionError> {
    let mut wtr = csv::Writer::from_writer(Vec::new());
    wtr.write_record(headers)
        .map_err(|e| ConversionError::Failed(e.to_string()))?;
    for r in rows {
        wtr.write_record(r)
            .map_err(|e| ConversionError::Failed(e.to_string()))?;
    }
    let bytes = wtr
        .into_inner()
        .map_err(|e| ConversionError::Failed(e.to_string()))?;
    String::from_utf8(bytes).map_err(|e| ConversionError::Failed(e.to_string()))
}

// --- vCard ---

fn convert_vcf(raw: &str, to: &str) -> Result<String, ConversionError> {
    let mut cards: Vec<(String, String, String, String)> = Vec::new();
    let (mut name, mut email, mut phone, mut org) =
        (String::new(), String::new(), String::new(), String::new());
    let mut in_card = false;

    for line in raw.lines() {
        let t = line.trim();
        let upper = t.to_ascii_uppercase();
        if upper == "BEGIN:VCARD" {
            in_card = true;
            name.clear();
            email.clear();
            phone.clear();
            org.clear();
        } else if upper == "END:VCARD" && in_card {
            cards.push((name.clone(), email.clone(), phone.clone(), org.clone()));
            in_card = false;
        } else if in_card
            && let Some((k, v)) = t.split_once(':')
        {
            let key = k.split(';').next().unwrap_or("").to_ascii_uppercase();
            match key.as_str() {
                "FN" => name = v.trim().to_string(),
                "EMAIL" if email.is_empty() => email = v.trim().to_string(),
                "TEL" if phone.is_empty() => phone = v.trim().to_string(),
                "ORG" => org = v.trim().trim_end_matches(';').to_string(),
                _ => {}
            }
        }
    }

    match to {
        "csv" => {
            let rows: Vec<Vec<String>> = cards
                .into_iter()
                .map(|(n, e, p, o)| vec![n, e, p, o])
                .collect();
            write_csv_rows(&["name", "email", "phone", "org"], &rows)
        }
        "json" => {
            let arr: Vec<Value> = cards
                .into_iter()
                .map(|(n, e, p, o)| json!({"name": n, "email": e, "phone": p, "org": o}))
                .collect();
            serde_json::to_string_pretty(&arr).map_err(|e| ConversionError::Failed(e.to_string()))
        }
        _ => Err(ConversionError::Unsupported(format!("vcf -> {to}"))),
    }
}

// --- iCalendar ---

fn convert_ics(raw: &str, to: &str) -> Result<String, ConversionError> {
    let mut events: Vec<(String, String, String, String)> = Vec::new();
    let (mut summary, mut dtstart, mut dtend, mut location) =
        (String::new(), String::new(), String::new(), String::new());
    let mut in_ev = false;

    for line in raw.lines() {
        let t = line.trim();
        let upper = t.to_ascii_uppercase();
        if upper == "BEGIN:VEVENT" {
            in_ev = true;
            summary.clear();
            dtstart.clear();
            dtend.clear();
            location.clear();
        } else if upper == "END:VEVENT" && in_ev {
            events.push((summary.clone(), dtstart.clone(), dtend.clone(), location.clone()));
            in_ev = false;
        } else if in_ev
            && let Some((k, v)) = t.split_once(':')
        {
            let key = k.split(';').next().unwrap_or("").to_ascii_uppercase();
            match key.as_str() {
                "SUMMARY" => summary = v.trim().to_string(),
                "DTSTART" => dtstart = v.trim().to_string(),
                "DTEND" => dtend = v.trim().to_string(),
                "LOCATION" => location = v.trim().to_string(),
                _ => {}
            }
        }
    }

    match to {
        "csv" => {
            let rows: Vec<Vec<String>> = events
                .into_iter()
                .map(|(s, st, en, l)| vec![s, st, en, l])
                .collect();
            write_csv_rows(&["summary", "start", "end", "location"], &rows)
        }
        "json" => {
            let arr: Vec<Value> = events
                .into_iter()
                .map(|(s, st, en, l)| {
                    json!({"summary": s, "start": st, "end": en, "location": l})
                })
                .collect();
            serde_json::to_string_pretty(&arr).map_err(|e| ConversionError::Failed(e.to_string()))
        }
        _ => Err(ConversionError::Unsupported(format!("ics -> {to}"))),
    }
}

// --- Email (EML) ---

fn convert_eml(raw: &str, to: &str) -> Result<String, ConversionError> {
    let norm = raw.replace("\r\n", "\n");
    let (headers_raw, body) = norm.split_once("\n\n").unwrap_or((norm.as_str(), ""));
    let mut from = String::new();
    let mut to_hdr = String::new();
    let mut subject = String::new();
    let mut date = String::new();

    for line in headers_raw.lines() {
        if let Some((k, v)) = line.split_once(':') {
            match k.trim().to_ascii_lowercase().as_str() {
                "from" => from = v.trim().to_string(),
                "to" => to_hdr = v.trim().to_string(),
                "subject" => subject = v.trim().to_string(),
                "date" => date = v.trim().to_string(),
                _ => {}
            }
        }
    }

    match to {
        "txt" => Ok(format!(
            "From: {from}\nTo: {to_hdr}\nDate: {date}\nSubject: {subject}\n\n{body}\n"
        )),
        "html" => Ok(format!(
            "<!doctype html><html><head><meta charset=\"utf-8\"><title>{}</title></head><body style=\"font-family:system-ui,sans-serif;max-width:72ch;margin:2rem auto;padding:0 1rem\"><p><b>From:</b> {}<br><b>To:</b> {}<br><b>Date:</b> {}<br><b>Subject:</b> {}</p><hr><pre style=\"white-space:pre-wrap\">{}</pre></body></html>\n",
            html_escape(&subject),
            html_escape(&from),
            html_escape(&to_hdr),
            html_escape(&date),
            html_escape(&subject),
            html_escape(body),
        )),
        "json" => serde_json::to_string_pretty(&json!({
            "from": from, "to": to_hdr, "date": date, "subject": subject, "body": body
        }))
        .map_err(|e| ConversionError::Failed(e.to_string())),
        _ => Err(ConversionError::Unsupported(format!("eml -> {to}"))),
    }
}

// --- HAR ---

fn convert_har(raw: &str, to: &str) -> Result<String, ConversionError> {
    let val: Value = serde_json::from_str(raw)
        .map_err(|e| ConversionError::Failed(format!("invalid HAR JSON: {e}")))?;
    let entries = val
        .pointer("/log/entries")
        .and_then(|e| e.as_array())
        .cloned()
        .unwrap_or_default();

    let mut rows = Vec::new();
    let mut simplified = Vec::new();
    for entry in entries {
        let method = entry.pointer("/request/method").and_then(|v| v.as_str()).unwrap_or("");
        let url = entry.pointer("/request/url").and_then(|v| v.as_str()).unwrap_or("");
        let status = entry.pointer("/response/status").and_then(|v| v.as_i64()).unwrap_or(0);
        let size = entry.pointer("/response/bodySize").and_then(|v| v.as_i64()).unwrap_or(0);
        let time_ms = entry.get("time").and_then(|v| v.as_f64()).unwrap_or(0.0);
        rows.push(vec![
            method.into(),
            status.to_string(),
            size.to_string(),
            format!("{time_ms:.1}"),
            url.into(),
        ]);
        simplified.push(json!({
            "method": method, "status": status, "size": size, "time_ms": time_ms, "url": url
        }));
    }

    match to {
        "csv" => write_csv_rows(&["method", "status", "size", "time_ms", "url"], &rows),
        "json" => serde_json::to_string_pretty(&simplified)
            .map_err(|e| ConversionError::Failed(e.to_string())),
        _ => Err(ConversionError::Unsupported(format!("har -> {to}"))),
    }
}

// --- Bioinformatics: FASTA <-> NEXUS <-> PHYLIP ---

fn parse_seqs(from: &str, raw: &str) -> Vec<(String, String)> {
    let mut seqs: Vec<(String, String)> = Vec::new();
    match from {
        "fasta" => {
            let mut cur_name = String::new();
            let mut cur_seq = String::new();
            for line in raw.lines() {
                let t = line.trim();
                if let Some(h) = t.strip_prefix('>') {
                    if !cur_name.is_empty() {
                        seqs.push((cur_name, cur_seq.clone()));
                        cur_seq.clear();
                    }
                    cur_name = h.split_whitespace().next().unwrap_or("seq").to_string();
                } else if !t.is_empty() {
                    cur_seq.push_str(t);
                }
            }
            if !cur_name.is_empty() {
                seqs.push((cur_name, cur_seq));
            }
        }
        "phy" => {
            for line in raw.lines().skip(1) {
                let mut parts = line.split_whitespace();
                if let (Some(n), Some(s)) = (parts.next(), parts.next()) {
                    seqs.push((n.to_string(), s.to_string()));
                }
            }
        }
        "nex" => {
            let mut in_matrix = false;
            for line in raw.lines() {
                let t = line.trim();
                let low = t.to_ascii_lowercase();
                if low == "matrix" {
                    in_matrix = true;
                    continue;
                }
                if in_matrix {
                    if t.starts_with(';') || low == "end;" {
                        break;
                    }
                    let mut parts = t.split_whitespace();
                    if let (Some(n), Some(s)) = (parts.next(), parts.next()) {
                        seqs.push((n.to_string(), s.trim_end_matches(';').to_string()));
                    }
                }
            }
        }
        _ => {}
    }
    seqs
}

fn serialize_seqs(to: &str, seqs: &[(String, String)]) -> Result<String, ConversionError> {
    if seqs.is_empty() {
        return Err(ConversionError::Failed("no sequences found".into()));
    }
    let max_len = seqs.iter().map(|(_, s)| s.len()).max().unwrap_or(0);
    match to {
        "fasta" => Ok(seqs
            .iter()
            .map(|(n, s)| format!(">{n}\n{s}"))
            .collect::<Vec<_>>()
            .join("\n")
            + "\n"),
        "phy" => {
            let mut out = format!(" {} {}\n", seqs.len(), max_len);
            for (n, s) in seqs {
                out.push_str(&format!("{n:<12} {s}\n"));
            }
            Ok(out)
        }
        "nex" => {
            let mut out = format!(
                "#NEXUS\nBEGIN DATA;\n  DIMENSIONS NTAX={} NCHAR={};\n  FORMAT DATATYPE=DNA GAP=- MISSING=?;\nMATRIX\n",
                seqs.len(),
                max_len
            );
            for (n, s) in seqs {
                out.push_str(&format!("  {n:<12} {s}\n"));
            }
            out.push_str(";\nEND;\n");
            Ok(out)
        }
        _ => Err(ConversionError::Unsupported(format!("sequence -> {to}"))),
    }
}

// --- Obsidian JSON Canvas ---

fn convert_canvas(raw: &str, to: &str) -> Result<String, ConversionError> {
    let val: Value = serde_json::from_str(raw)
        .map_err(|e| ConversionError::Failed(format!("invalid JSON Canvas: {e}")))?;
    let nodes = val
        .get("nodes")
        .and_then(|n| n.as_array())
        .cloned()
        .unwrap_or_default();

    match to {
        "md" | "txt" => {
            let blocks: Vec<String> = nodes
                .iter()
                .filter_map(|n| {
                    n.get("text")
                        .and_then(|t| t.as_str())
                        .or_else(|| n.get("label").and_then(|l| l.as_str()))
                        .or_else(|| n.get("file").and_then(|f| f.as_str()))
                        .map(|s| s.trim().to_string())
                })
                .filter(|s| !s.is_empty())
                .collect();
            let sep = if to == "md" { "\n\n---\n\n" } else { "\n\n" };
            Ok(blocks.join(sep) + "\n")
        }
        "svg" => {
            let mut min_x = f64::MAX;
            let mut min_y = f64::MAX;
            let mut max_x = f64::MIN;
            let mut max_y = f64::MIN;
            for n in &nodes {
                let x = n.get("x").and_then(|v| v.as_f64()).unwrap_or(0.0);
                let y = n.get("y").and_then(|v| v.as_f64()).unwrap_or(0.0);
                let w = n.get("width").and_then(|v| v.as_f64()).unwrap_or(200.0);
                let h = n.get("height").and_then(|v| v.as_f64()).unwrap_or(100.0);
                min_x = min_x.min(x);
                min_y = min_y.min(y);
                max_x = max_x.max(x + w);
                max_y = max_y.max(y + h);
            }
            if !min_x.is_finite() {
                min_x = 0.0;
                min_y = 0.0;
                max_x = 400.0;
                max_y = 200.0;
            }
            let pad = 32.0;
            let vw = (max_x - min_x + pad * 2.0).max(100.0);
            let vh = (max_y - min_y + pad * 2.0).max(100.0);
            let mut out = format!(
                "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{vw:.0}\" height=\"{vh:.0}\" viewBox=\"{:.0} {:.0} {vw:.0} {vh:.0}\">\n  <rect x=\"{:.0}\" y=\"{:.0}\" width=\"{vw:.0}\" height=\"{vh:.0}\" fill=\"#16171f\"/>\n",
                min_x - pad,
                min_y - pad,
                min_x - pad,
                min_y - pad
            );
            for n in &nodes {
                let x = n.get("x").and_then(|v| v.as_f64()).unwrap_or(0.0);
                let y = n.get("y").and_then(|v| v.as_f64()).unwrap_or(0.0);
                let w = n.get("width").and_then(|v| v.as_f64()).unwrap_or(200.0);
                let h = n.get("height").and_then(|v| v.as_f64()).unwrap_or(100.0);
                let text = n
                    .get("text")
                    .and_then(|t| t.as_str())
                    .or_else(|| n.get("label").and_then(|l| l.as_str()))
                    .unwrap_or("");
                out.push_str(&format!(
                    "  <rect x=\"{x:.0}\" y=\"{y:.0}\" width=\"{w:.0}\" height=\"{h:.0}\" rx=\"10\" fill=\"#232533\" stroke=\"#7f77dd\" stroke-width=\"2\"/>\n"
                ));
                if !text.is_empty() {
                    let first = text.lines().next().unwrap_or("");
                    out.push_str(&format!(
                        "  <text x=\"{:.0}\" y=\"{:.0}\" fill=\"#eef0f8\" font-family=\"sans-serif\" font-size=\"16\">{}</text>\n",
                        x + 14.0,
                        y + 30.0,
                        xml_escape(first)
                    ));
                }
            }
            out.push_str("</svg>\n");
            Ok(out)
        }
        _ => Err(ConversionError::Unsupported(format!("canvas -> {to}"))),
    }
}

impl Converter for RecordsConverter {
    fn id(&self) -> &'static str {
        "records-rs"
    }

    fn description(&self) -> &'static str {
        "Built-in pure-Rust converter for vCard, iCalendar, EML, HAR, FASTA/NEXUS/PHYLIP, Obsidian Canvas"
    }

    fn is_available(&self) -> bool {
        true
    }

    fn edges(&self) -> &[ConversionEdge] {
        EDGES
    }

    fn convert(&self, ctx: &ConversionContext<'_>) -> Result<Vec<PathBuf>, ConversionError> {
        let raw = fs::read_to_string(ctx.input)?;
        let out = match ctx.from {
            "vcf" => convert_vcf(&raw, ctx.to)?,
            "ics" => convert_ics(&raw, ctx.to)?,
            "eml" => convert_eml(&raw, ctx.to)?,
            "har" => convert_har(&raw, ctx.to)?,
            "fasta" | "nex" | "phy" => serialize_seqs(ctx.to, &parse_seqs(ctx.from, &raw))?,
            "canvas" => convert_canvas(&raw, ctx.to)?,
            other => {
                return Err(ConversionError::Unsupported(format!(
                    "records-rs cannot read '{other}'"
                )));
            }
        };
        fs::write(ctx.output, out)?;
        Ok(vec![ctx.output.clone()])
    }
}
