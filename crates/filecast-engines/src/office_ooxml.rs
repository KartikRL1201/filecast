use filecast_core::job::{ConversionContext, ConversionError, Converter};
use filecast_core::planner::{ConversionEdge, EdgeFlags};
use quick_xml::{Reader, XmlVersion};
use quick_xml::events::Event;
use serde_json::{Map, Value};
use std::collections::BTreeSet;
use std::fs::{self, File};
use std::io::{BufReader, Read, Write};
use std::path::{Path, PathBuf};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

const EDGES: &[ConversionEdge] = &[
    // Spreadsheets (pure Rust, zero LibreOffice overhead)
    ConversionEdge::new("xlsx", "csv", 9),
    ConversionEdge::new("xlsx", "tsv", 9),
    ConversionEdge::new("xlsx", "json", 9),
    ConversionEdge::new("csv", "tsv", 8),
    ConversionEdge::new("tsv", "csv", 8),
    ConversionEdge::new("csv", "xlsx", 10),
    ConversionEdge::new("tsv", "xlsx", 10),
    ConversionEdge::new("tsv", "json", 9),
    ConversionEdge::new("json", "xlsx", 10),
    ConversionEdge::new("json", "tsv", 10),
    // Word documents (pure Rust text/markdown/html + direct-only table extraction)
    ConversionEdge::new("docx", "md", 9),
    ConversionEdge::new("docx", "txt", 9),
    ConversionEdge::new("docx", "html", 9),
    ConversionEdge::with_flags("docx", "xlsx", 10, EdgeFlags::DIRECT_ONLY),
    ConversionEdge::with_flags("docx", "csv", 10, EdgeFlags::DIRECT_ONLY),
    // HTML tables (direct-only so images/text don't route to spreadsheets)
    ConversionEdge::with_flags("html", "xlsx", 10, EdgeFlags::DIRECT_ONLY),
    ConversionEdge::with_flags("html", "csv", 10, EdgeFlags::DIRECT_ONLY),
    // PowerPoint slides -> Markdown / TXT (one section per slide)
    ConversionEdge::new("pptx", "md", 9),
    ConversionEdge::new("pptx", "txt", 9),
];

pub struct OfficeOoxmlConverter;

impl OfficeOoxmlConverter {
    pub fn new() -> Self {
        Self
    }
}

impl Default for OfficeOoxmlConverter {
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

fn local_name(bytes: &[u8]) -> &[u8] {
    match bytes.iter().rposition(|&b| b == b':') {
        Some(idx) => &bytes[idx + 1..],
        None => bytes,
    }
}

fn read_zip_entry(archive: &mut ZipArchive<BufReader<File>>, name: &str) -> Option<String> {
    let mut entry = archive.by_name(name).ok()?;
    let mut buf = String::new();
    entry.read_to_string(&mut buf).ok()?;
    Some(buf)
}

fn col_letters(mut index: usize) -> String {
    let mut out = Vec::new();
    loop {
        out.push((b'A' + (index % 26) as u8) as char);
        if index < 26 {
            break;
        }
        index = index / 26 - 1;
    }
    out.into_iter().rev().collect()
}

fn parse_cell_col(reference: &str) -> Option<usize> {
    let mut col = 0usize;
    let mut saw = false;
    for b in reference.bytes() {
        if b.is_ascii_alphabetic() {
            saw = true;
            col = col * 26 + (b.to_ascii_uppercase() - b'A') as usize + 1;
        } else {
            break;
        }
    }
    saw.then_some(col - 1)
}

fn write_delimited(rows: &[Vec<String>], delimiter: u8) -> Result<String, ConversionError> {
    let mut wtr = csv::WriterBuilder::new()
        .delimiter(delimiter)
        .from_writer(Vec::new());
    for row in rows {
        wtr.write_record(row)
            .map_err(|e| ConversionError::Failed(e.to_string()))?;
    }
    let bytes = wtr
        .into_inner()
        .map_err(|e| ConversionError::Failed(e.to_string()))?;
    String::from_utf8(bytes).map_err(|e| ConversionError::Failed(e.to_string()))
}

fn parse_delimited(raw: &str, delimiter: u8) -> Result<Vec<Vec<String>>, ConversionError> {
    let mut rdr = csv::ReaderBuilder::new()
        .delimiter(delimiter)
        .has_headers(false)
        .flexible(true)
        .from_reader(raw.as_bytes());
    let mut rows = Vec::new();
    for rec in rdr.records() {
        let rec = rec.map_err(|e| ConversionError::Failed(format!("table parse failed: {e}")))?;
        rows.push(rec.iter().map(ToString::to_string).collect());
    }
    Ok(rows)
}

fn rows_to_json(rows: &[Vec<String>]) -> Result<String, ConversionError> {
    let Some(headers) = rows.first() else {
        return Ok("[]\n".into());
    };
    let mut out = Vec::with_capacity(rows.len().saturating_sub(1));
    for row in &rows[1..] {
        let mut obj = Map::new();
        for (i, h) in headers.iter().enumerate() {
            let key = if h.is_empty() {
                format!("col_{}", i + 1)
            } else {
                h.clone()
            };
            let cell = row.get(i).cloned().unwrap_or_default();
            obj.insert(key, Value::String(cell));
        }
        out.push(Value::Object(obj));
    }
    serde_json::to_string_pretty(&out).map_err(|e| ConversionError::Failed(e.to_string()))
}

fn json_to_rows(raw: &str) -> Result<Vec<Vec<String>>, ConversionError> {
    let val: Value = serde_json::from_str(raw)
        .map_err(|e| ConversionError::Failed(format!("invalid JSON: {e}")))?;
    let items = match val {
        Value::Array(arr) => arr,
        obj @ Value::Object(_) => vec![obj],
        _ => {
            return Err(ConversionError::Failed(
                "JSON must be an object or array of objects for spreadsheet export".into(),
            ));
        }
    };
    let mut headers = BTreeSet::new();
    for item in &items {
        if let Some(map) = item.as_object() {
            headers.extend(map.keys().cloned());
        }
    }
    let header_vec: Vec<String> = headers.into_iter().collect();
    let mut rows = Vec::with_capacity(items.len() + 1);
    rows.push(header_vec.clone());
    for item in &items {
        let map = item.as_object();
        rows.push(
            header_vec
                .iter()
                .map(|h| match map.and_then(|m| m.get(h)) {
                    Some(Value::String(s)) => s.clone(),
                    Some(Value::Null) | None => String::new(),
                    Some(other) => other.to_string(),
                })
                .collect(),
        );
    }
    Ok(rows)
}

/// Writes one or more `(sheet_name, rows)` tables into a valid, standards-compliant OOXML `.xlsx`.
pub fn write_xlsx(output: &Path, sheets: &[(String, Vec<Vec<String>>)]) -> Result<(), ConversionError> {
    if sheets.is_empty() {
        return Err(ConversionError::Failed("no sheets to write".into()));
    }
    let file = File::create(output)?;
    let mut zip = ZipWriter::new(file);
    let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);

    let mut content_types = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\">\n  <Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/>\n  <Default Extension=\"xml\" ContentType=\"application/xml\"/>\n  <Override PartName=\"/xl/workbook.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml\"/>\n  <Override PartName=\"/xl/styles.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml\"/>\n",
    );
    let mut wb_sheets = String::new();
    let mut wb_rels = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\n",
    );

    for (i, (name, _)) in sheets.iter().enumerate() {
        let idx = i + 1;
        let safe_name: String = name
            .chars()
            .filter(|c| !matches!(c, '[' | ']' | '*' | '?' | '/' | '\\' | ':'))
            .take(31)
            .collect();
        let display = if safe_name.trim().is_empty() {
            format!("Sheet{idx}")
        } else {
            safe_name
        };
        content_types.push_str(&format!(
            "  <Override PartName=\"/xl/worksheets/sheet{idx}.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml\"/>\n"
        ));
        wb_sheets.push_str(&format!(
            "    <sheet name=\"{}\" sheetId=\"{idx}\" r:id=\"rId{idx}\"/>\n",
            xml_escape(&display)
        ));
        wb_rels.push_str(&format!(
            "  <Relationship Id=\"rId{idx}\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet\" Target=\"worksheets/sheet{idx}.xml\"/>\n"
        ));
    }
    let styles_rid = sheets.len() + 1;
    wb_rels.push_str(&format!(
        "  <Relationship Id=\"rId{styles_rid}\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles\" Target=\"styles.xml\"/>\n</Relationships>\n"
    ));
    content_types.push_str("</Types>\n");

    let root_rels = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\n  <Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument\" Target=\"xl/workbook.xml\"/>\n</Relationships>\n";
    let workbook = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<workbook xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\" xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\">\n  <sheets>\n{wb_sheets}  </sheets>\n</workbook>\n"
    );
    let styles = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<styleSheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\"><fonts count=\"1\"><font><sz val=\"11\"/><name val=\"Calibri\"/></font></fonts><fills count=\"1\"><fill><patternFill patternType=\"none\"/></fill></fills><borders count=\"1\"><border/></borders><cellXfs count=\"1\"><xf fontId=\"0\" fillId=\"0\" borderId=\"0\"/></cellXfs></styleSheet>\n";

    let mut add = |path: &str, body: &str| -> Result<(), ConversionError> {
        zip.start_file(path, opts)
            .map_err(|e| ConversionError::Failed(e.to_string()))?;
        zip.write_all(body.as_bytes())?;
        Ok(())
    };
    add("[Content_Types].xml", &content_types)?;
    add("_rels/.rels", root_rels)?;
    add("xl/workbook.xml", &workbook)?;
    add("xl/_rels/workbook.xml.rels", &wb_rels)?;
    add("xl/styles.xml", styles)?;

    for (i, (_, rows)) in sheets.iter().enumerate() {
        let mut sheet_xml = String::from(
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\">\n  <sheetData>\n",
        );
        for (r_idx, row) in rows.iter().enumerate() {
            let rn = r_idx + 1;
            sheet_xml.push_str(&format!("    <row r=\"{rn}\">\n"));
            for (c_idx, cell) in row.iter().enumerate() {
                let cref = format!("{}{rn}", col_letters(c_idx));
                if let Ok(num) = cell.trim().parse::<f64>()
                    && !cell.trim().is_empty()
                    && num.is_finite()
                    && !(cell.trim().starts_with('0') && cell.trim().len() > 1 && !cell.trim().contains('.'))
                {
                    sheet_xml.push_str(&format!("      <c r=\"{cref}\"><v>{num}</v></c>\n"));
                } else {
                    sheet_xml.push_str(&format!(
                        "      <c r=\"{cref}\" t=\"inlineStr\"><is><t xml:space=\"preserve\">{}</t></is></c>\n",
                        xml_escape(cell)
                    ));
                }
            }
            sheet_xml.push_str("    </row>\n");
        }
        sheet_xml.push_str("  </sheetData>\n</worksheet>\n");
        add(&format!("xl/worksheets/sheet{}.xml", i + 1), &sheet_xml)?;
    }

    zip.finish()
        .map_err(|e| ConversionError::Failed(e.to_string()))?;
    Ok(())
}

// --- XLSX Reader ---

fn read_xlsx_rows(path: &Path) -> Result<Vec<Vec<String>>, ConversionError> {
    let mut archive = ZipArchive::new(BufReader::new(File::open(path)?))
        .map_err(|e| ConversionError::Failed(format!("invalid XLSX archive: {e}")))?;

    let shared_strings = read_zip_entry(&mut archive, "xl/sharedStrings.xml")
        .map(|xml| parse_shared_strings(&xml))
        .unwrap_or_default();

    let sheet_xml = read_zip_entry(&mut archive, "xl/worksheets/sheet1.xml")
        .or_else(|| {
            let first = (0..archive.len()).find_map(|i| {
                let n = archive.by_index(i).ok()?.name().to_string();
                (n.starts_with("xl/worksheets/") && n.ends_with(".xml")).then_some(n)
            })?;
            read_zip_entry(&mut archive, &first)
        })
        .ok_or_else(|| ConversionError::Failed("XLSX contains no worksheet XML".into()))?;

    Ok(parse_sheet_xml(&sheet_xml, &shared_strings))
}

fn parse_shared_strings(xml: &str) -> Vec<String> {
    let mut reader = Reader::from_str(xml);
    let mut strings = Vec::new();
    let mut in_si = false;
    let mut in_t = false;
    let mut cur = String::new();
    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => match local_name(e.name().as_ref()) {
                b"si" => {
                    in_si = true;
                    cur.clear();
                }
                b"t" if in_si => in_t = true,
                _ => {}
            },
            Ok(Event::Text(t)) if in_t => {
                cur.push_str(&t.xml_content(XmlVersion::Implicit1_0).unwrap_or_default());
            }
            Ok(Event::GeneralRef(r)) if in_t => {
                let raw = format!("&{};", r.decode().unwrap_or_default());
                if let Ok(ch) = quick_xml::escape::unescape(&raw) {
                    cur.push_str(&ch);
                }
            }
            Ok(Event::End(e)) => match local_name(e.name().as_ref()) {
                b"t" => in_t = false,
                b"si" => {
                    in_si = false;
                    strings.push(cur.clone());
                }
                _ => {}
            },
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    strings
}

fn parse_sheet_xml(xml: &str, shared: &[String]) -> Vec<Vec<String>> {
    let mut reader = Reader::from_str(xml);
    let mut rows: Vec<Vec<String>> = Vec::new();
    let mut cur_row: Vec<String> = Vec::new();
    let mut cur_col = 0usize;
    let mut cur_type = String::new();
    let mut in_v = false;
    let mut in_t = false;
    let mut val_buf = String::new();

    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => match local_name(e.name().as_ref()) {
                b"row" => cur_row.clear(),
                b"c" => {
                    cur_type.clear();
                    val_buf.clear();
                    cur_col = cur_row.len();
                    for a in e.attributes().flatten() {
                        match a.key.as_ref() {
                            b"t" => {
                                cur_type = a
                                    .normalized_value(XmlVersion::Implicit1_0)
                                    .unwrap_or_default()
                                    .into_owned()
                            }
                            b"r" => {
                                if let Some(idx) = parse_cell_col(
                                    &a.normalized_value(XmlVersion::Implicit1_0)
                                        .unwrap_or_default(),
                                ) {
                                    cur_col = idx;
                                }
                            }
                            _ => {}
                        }
                    }
                }
                b"v" => in_v = true,
                b"t" => in_t = true,
                _ => {}
            },
            Ok(Event::Text(t)) if in_v || in_t => {
                val_buf.push_str(&t.xml_content(XmlVersion::Implicit1_0).unwrap_or_default());
            }
            Ok(Event::GeneralRef(r)) if in_v || in_t => {
                let raw = format!("&{};", r.decode().unwrap_or_default());
                if let Ok(ch) = quick_xml::escape::unescape(&raw) {
                    val_buf.push_str(&ch);
                }
            }
            Ok(Event::End(e)) => match local_name(e.name().as_ref()) {
                b"v" => in_v = false,
                b"t" => in_t = false,
                b"c" => {
                    let cell = if cur_type == "s" {
                        val_buf
                            .trim()
                            .parse::<usize>()
                            .ok()
                            .and_then(|i| shared.get(i))
                            .cloned()
                            .unwrap_or_default()
                    } else if cur_type == "b" {
                        if val_buf.trim() == "1" { "TRUE" } else { "FALSE" }.to_string()
                    } else {
                        val_buf.clone()
                    };
                    while cur_row.len() < cur_col {
                        cur_row.push(String::new());
                    }
                    cur_row.push(cell);
                }
                b"row" => rows.push(cur_row.clone()),
                _ => {}
            },
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    rows
}

// --- DOCX Reader (text / markdown / html / tables) ---

enum DocxBlock {
    Heading(u8, String),
    Paragraph(String),
    Table(Vec<Vec<String>>),
}

fn read_docx_blocks(path: &Path) -> Result<Vec<DocxBlock>, ConversionError> {
    let mut archive = ZipArchive::new(BufReader::new(File::open(path)?))
        .map_err(|e| ConversionError::Failed(format!("invalid DOCX archive: {e}")))?;
    let xml = read_zip_entry(&mut archive, "word/document.xml")
        .ok_or_else(|| ConversionError::Failed("DOCX missing word/document.xml".into()))?;

    let mut reader = Reader::from_str(&xml);
    let mut blocks = Vec::new();
    let mut in_table = false;
    let mut cur_table: Vec<Vec<String>> = Vec::new();
    let mut cur_row: Vec<String> = Vec::new();
    let mut cur_cell = String::new();
    let mut in_tc = false;
    let mut in_p = false;
    let mut in_t = false;
    let mut p_text = String::new();
    let mut heading_level: Option<u8> = None;

    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => match local_name(e.name().as_ref()) {
                b"tbl" => {
                    in_table = true;
                    cur_table.clear();
                }
                b"tr" if in_table => cur_row.clear(),
                b"tc" if in_table => {
                    in_tc = true;
                    cur_cell.clear();
                }
                b"p" => {
                    in_p = true;
                    p_text.clear();
                    heading_level = None;
                }
                b"t" if in_p => in_t = true,
                b"br" if in_p => p_text.push('\n'),
                _ => {}
            },
            Ok(Event::Empty(e)) => match local_name(e.name().as_ref()) {
                b"pStyle" if in_p => {
                    for a in e.attributes().flatten() {
                        if local_name(a.key.as_ref()) == b"val" {
                            let val = a.normalized_value(XmlVersion::Implicit1_0).unwrap_or_default();
                            if let Some(rest) = val.strip_prefix("Heading")
                                && let Ok(lvl) = rest.parse::<u8>()
                            {
                                heading_level = Some(lvl.clamp(1, 6));
                            } else if val.eq_ignore_ascii_case("Title") {
                                heading_level = Some(1);
                            }
                        }
                    }
                }
                b"br" if in_p => p_text.push('\n'),
                b"tab" if in_p => p_text.push('\t'),
                _ => {}
            },
            Ok(Event::Text(t)) if in_t => {
                p_text.push_str(&t.xml_content(XmlVersion::Implicit1_0).unwrap_or_default());
            }
            Ok(Event::GeneralRef(r)) if in_t => {
                let raw = format!("&{};", r.decode().unwrap_or_default());
                if let Ok(ch) = quick_xml::escape::unescape(&raw) {
                    p_text.push_str(&ch);
                }
            }
            Ok(Event::End(e)) => match local_name(e.name().as_ref()) {
                b"t" => in_t = false,
                b"p" => {
                    in_p = false;
                    let text = p_text.trim().to_string();
                    if in_tc {
                        if !text.is_empty() {
                            if !cur_cell.is_empty() {
                                cur_cell.push(' ');
                            }
                            cur_cell.push_str(&text);
                        }
                    } else if !text.is_empty() {
                        if let Some(lvl) = heading_level {
                            blocks.push(DocxBlock::Heading(lvl, text));
                        } else {
                            blocks.push(DocxBlock::Paragraph(text));
                        }
                    }
                }
                b"tc" if in_table => {
                    in_tc = false;
                    cur_row.push(cur_cell.trim().to_string());
                }
                b"tr" if in_table => {
                    if !cur_row.is_empty() {
                        cur_table.push(cur_row.clone());
                    }
                }
                b"tbl" if in_table => {
                    in_table = false;
                    if !cur_table.is_empty() {
                        blocks.push(DocxBlock::Table(cur_table.clone()));
                    }
                }
                _ => {}
            },
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }

    Ok(blocks)
}

fn render_docx_as(blocks: &[DocxBlock], to: &str) -> Result<String, ConversionError> {
    match to {
        "txt" => {
            let mut out = Vec::new();
            for b in blocks {
                match b {
                    DocxBlock::Heading(_, s) | DocxBlock::Paragraph(s) => out.push(s.clone()),
                    DocxBlock::Table(rows) => {
                        for r in rows {
                            out.push(r.join("\t"));
                        }
                    }
                }
            }
            Ok(out.join("\n\n") + "\n")
        }
        "md" => {
            let mut out = Vec::new();
            for b in blocks {
                match b {
                    DocxBlock::Heading(lvl, s) => {
                        out.push(format!("{} {s}", "#".repeat(*lvl as usize)));
                    }
                    DocxBlock::Paragraph(s) => out.push(s.clone()),
                    DocxBlock::Table(rows) => {
                        if let Some(first) = rows.first() {
                            let mut t = format!("| {} |\n| {} |", first.join(" | "), vec!["---"; first.len()].join(" | "));
                            for r in &rows[1..] {
                                t.push_str(&format!("\n| {} |", r.join(" | ")));
                            }
                            out.push(t);
                        }
                    }
                }
            }
            Ok(out.join("\n\n") + "\n")
        }
        "html" => {
            let mut body = String::new();
            for b in blocks {
                match b {
                    DocxBlock::Heading(lvl, s) => {
                        body.push_str(&format!("<h{lvl}>{}</h{lvl}>\n", html_escape(s)));
                    }
                    DocxBlock::Paragraph(s) => {
                        body.push_str(&format!("<p>{}</p>\n", html_escape(s)));
                    }
                    DocxBlock::Table(rows) => {
                        body.push_str("<table border=\"1\" cellpadding=\"4\">\n");
                        for r in rows {
                            body.push_str("  <tr>");
                            for c in r {
                                body.push_str(&format!("<td>{}</td>", html_escape(c)));
                            }
                            body.push_str("</tr>\n");
                        }
                        body.push_str("</table>\n");
                    }
                }
            }
            Ok(format!(
                "<!doctype html>\n<html><head><meta charset=\"utf-8\"></head><body style=\"font-family:system-ui,sans-serif;max-width:72ch;margin:2rem auto;padding:0 1rem\">\n{body}</body></html>\n"
            ))
        }
        _ => Err(ConversionError::Unsupported(format!("docx -> {to}"))),
    }
}

// --- HTML Table Extractor ---

fn parse_html_tables(html: &str) -> Vec<Vec<Vec<String>>> {
    let mut reader = Reader::from_str(html);
    reader.config_mut().trim_text(true);
    let mut tables = Vec::new();
    let mut cur_table: Vec<Vec<String>> = Vec::new();
    let mut cur_row: Vec<String> = Vec::new();
    let mut cur_cell = String::new();
    let mut in_table = 0usize;
    let mut in_cell = false;

    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                let tag = String::from_utf8_lossy(e.name().as_ref()).to_ascii_lowercase();
                match tag.as_str() {
                    "table" => {
                        in_table += 1;
                        if in_table == 1 {
                            cur_table.clear();
                        }
                    }
                    "tr" if in_table == 1 => cur_row.clear(),
                    "td" | "th" if in_table == 1 => {
                        in_cell = true;
                        cur_cell.clear();
                    }
                    _ => {}
                }
            }
            Ok(Event::Text(t)) if in_cell => {
                let s = t.xml_content(XmlVersion::Implicit1_0).unwrap_or_default();
                if !s.is_empty() {
                    if !cur_cell.is_empty() {
                        cur_cell.push(' ');
                    }
                    cur_cell.push_str(&s);
                }
            }
            Ok(Event::GeneralRef(r)) if in_cell => {
                let raw = format!("&{};", r.decode().unwrap_or_default());
                if let Ok(ch) = quick_xml::escape::unescape(&raw) {
                    cur_cell.push_str(&ch);
                }
            }
            Ok(Event::End(e)) => {
                let tag = String::from_utf8_lossy(e.name().as_ref()).to_ascii_lowercase();
                match tag.as_str() {
                    "td" | "th" if in_table == 1 => {
                        in_cell = false;
                        cur_row.push(cur_cell.trim().to_string());
                    }
                    "tr" if in_table == 1 => {
                        if cur_row.iter().any(|c| !c.is_empty()) {
                            cur_table.push(cur_row.clone());
                        }
                    }
                    "table" if in_table > 0 => {
                        if in_table == 1 && !cur_table.is_empty() {
                            tables.push(cur_table.clone());
                        }
                        in_table -= 1;
                    }
                    _ => {}
                }
            }
            Ok(Event::Eof) => break,
            Err(_) => continue,
            _ => {}
        }
    }
    tables
}

// --- PPTX -> Markdown / TXT ---

fn parse_slide_paragraphs(xml: &str) -> Vec<String> {
    let mut reader = Reader::from_str(xml);
    let mut lines = Vec::new();
    let mut cur = String::new();
    let mut in_p = false;
    let mut in_t = false;
    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => match local_name(e.name().as_ref()) {
                b"p" => {
                    in_p = true;
                    cur.clear();
                }
                b"t" if in_p => in_t = true,
                _ => {}
            },
            Ok(Event::Text(t)) if in_t => {
                cur.push_str(&t.xml_content(XmlVersion::Implicit1_0).unwrap_or_default());
            }
            Ok(Event::GeneralRef(r)) if in_t => {
                let raw = format!("&{};", r.decode().unwrap_or_default());
                if let Ok(ch) = quick_xml::escape::unescape(&raw) {
                    cur.push_str(&ch);
                }
            }
            Ok(Event::End(e)) => match local_name(e.name().as_ref()) {
                b"t" => in_t = false,
                b"p" => {
                    in_p = false;
                    let t = cur.trim();
                    if !t.is_empty() {
                        lines.push(t.to_string());
                    }
                }
                _ => {}
            },
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    lines
}

fn convert_pptx_to_text(path: &Path, markdown: bool) -> Result<String, ConversionError> {
    let mut archive = ZipArchive::new(BufReader::new(File::open(path)?))
        .map_err(|e| ConversionError::Failed(format!("invalid PPTX archive: {e}")))?;

    let mut slide_names: Vec<(usize, String)> = Vec::new();
    for i in 0..archive.len() {
        let Ok(entry) = archive.by_index(i) else {
            continue;
        };
        let name = entry.name().to_string();
        if let Some(rest) = name.strip_prefix("ppt/slides/slide")
            && let Some(num_str) = rest.strip_suffix(".xml")
            && let Ok(num) = num_str.parse::<usize>()
        {
            slide_names.push((num, name));
        }
    }
    slide_names.sort_by_key(|(n, _)| *n);

    if slide_names.is_empty() {
        return Err(ConversionError::Failed("PPTX contains no slides".into()));
    }

    let mut sections = Vec::new();
    for (idx, (num, slide_path)) in slide_names.iter().enumerate() {
        let Some(xml) = read_zip_entry(&mut archive, slide_path) else {
            continue;
        };
        let paras = parse_slide_paragraphs(&xml);
        let note_paras = read_zip_entry(&mut archive, &format!("ppt/notesSlides/notesSlide{num}.xml"))
            .map(|nxml| parse_slide_paragraphs(&nxml))
            .unwrap_or_default();

        let mut sec = String::new();
        if let Some((title, body)) = paras.split_first() {
            if markdown {
                let hashes = if idx == 0 { "#" } else { "##" };
                sec.push_str(&format!("{hashes} {title}\n"));
                if !body.is_empty() {
                    sec.push('\n');
                    for line in body {
                        sec.push_str(&format!("- {line}\n"));
                    }
                }
            } else {
                sec.push_str(&format!("Slide {num}: {title}\n"));
                for line in body {
                    sec.push_str(&format!("  {line}\n"));
                }
            }
        } else if markdown {
            sec.push_str(&format!("<!-- slide {num} -->\n"));
        }

        let clean_notes: Vec<&str> = note_paras
            .iter()
            .map(String::as_str)
            .filter(|l| l.parse::<usize>().is_err())
            .collect();
        if !clean_notes.is_empty() {
            sec.push_str(if markdown { "\nNote:\n" } else { "\nNotes:\n" });
            for l in clean_notes {
                sec.push_str(&format!("{l}\n"));
            }
        }
        sections.push(sec.trim_end().to_string());
    }

    let sep = if markdown { "\n\n---\n\n" } else { "\n\n" };
    Ok(sections.join(sep) + "\n")
}

impl Converter for OfficeOoxmlConverter {
    fn id(&self) -> &'static str {
        "office-rs"
    }

    fn description(&self) -> &'static str {
        "Built-in pure-Rust OOXML converter (XLSX/CSV/TSV/JSON, DOCX->MD/TXT/HTML/tables, HTML tables, PPTX->MD/TXT)"
    }

    fn is_available(&self) -> bool {
        true
    }

    fn edges(&self) -> &[ConversionEdge] {
        EDGES
    }

    fn convert(&self, ctx: &ConversionContext<'_>) -> Result<Vec<PathBuf>, ConversionError> {
        match (ctx.from, ctx.to) {
            ("xlsx", "csv") => {
                let rows = read_xlsx_rows(ctx.input)?;
                fs::write(ctx.output, write_delimited(&rows, b',')?)?;
            }
            ("xlsx", "tsv") => {
                let rows = read_xlsx_rows(ctx.input)?;
                fs::write(ctx.output, write_delimited(&rows, b'\t')?)?;
            }
            ("xlsx", "json") => {
                let rows = read_xlsx_rows(ctx.input)?;
                fs::write(ctx.output, rows_to_json(&rows)?)?;
            }
            ("csv", "tsv") => {
                let rows = parse_delimited(&fs::read_to_string(ctx.input)?, b',')?;
                fs::write(ctx.output, write_delimited(&rows, b'\t')?)?;
            }
            ("tsv", "csv") => {
                let rows = parse_delimited(&fs::read_to_string(ctx.input)?, b'\t')?;
                fs::write(ctx.output, write_delimited(&rows, b',')?)?;
            }
            ("tsv", "json") => {
                let rows = parse_delimited(&fs::read_to_string(ctx.input)?, b'\t')?;
                fs::write(ctx.output, rows_to_json(&rows)?)?;
            }
            ("csv", "xlsx") => {
                let rows = parse_delimited(&fs::read_to_string(ctx.input)?, b',')?;
                write_xlsx(ctx.output, &[("Sheet1".into(), rows)])?;
            }
            ("tsv", "xlsx") => {
                let rows = parse_delimited(&fs::read_to_string(ctx.input)?, b'\t')?;
                write_xlsx(ctx.output, &[("Sheet1".into(), rows)])?;
            }
            ("json", "xlsx") => {
                let rows = json_to_rows(&fs::read_to_string(ctx.input)?)?;
                write_xlsx(ctx.output, &[("Sheet1".into(), rows)])?;
            }
            ("json", "tsv") => {
                let rows = json_to_rows(&fs::read_to_string(ctx.input)?)?;
                fs::write(ctx.output, write_delimited(&rows, b'\t')?)?;
            }
            ("docx", "md" | "txt" | "html") => {
                let blocks = read_docx_blocks(ctx.input)?;
                fs::write(ctx.output, render_docx_as(&blocks, ctx.to)?)?;
            }
            ("docx", "xlsx" | "csv") => {
                let blocks = read_docx_blocks(ctx.input)?;
                let tables: Vec<Vec<Vec<String>>> = blocks
                    .into_iter()
                    .filter_map(|b| match b {
                        DocxBlock::Table(t) if !t.is_empty() => Some(t),
                        _ => None,
                    })
                    .collect();
                if tables.is_empty() {
                    return Err(ConversionError::Failed(
                        "DOCX document contains no tables to export".into(),
                    ));
                }
                if ctx.to == "xlsx" {
                    let sheets: Vec<(String, Vec<Vec<String>>)> = tables
                        .into_iter()
                        .enumerate()
                        .map(|(i, t)| (format!("Table {}", i + 1), t))
                        .collect();
                    write_xlsx(ctx.output, &sheets)?;
                } else {
                    fs::write(ctx.output, write_delimited(&tables[0], b',')?)?;
                }
            }
            ("html", "xlsx" | "csv") => {
                let tables = parse_html_tables(&fs::read_to_string(ctx.input)?);
                if tables.is_empty() {
                    return Err(ConversionError::Failed(
                        "HTML file contains no tables to export".into(),
                    ));
                }
                if ctx.to == "xlsx" {
                    let sheets: Vec<(String, Vec<Vec<String>>)> = tables
                        .into_iter()
                        .enumerate()
                        .map(|(i, t)| (format!("Table {}", i + 1), t))
                        .collect();
                    write_xlsx(ctx.output, &sheets)?;
                } else {
                    fs::write(ctx.output, write_delimited(&tables[0], b',')?)?;
                }
            }
            ("pptx", "md") => {
                fs::write(ctx.output, convert_pptx_to_text(ctx.input, true)?)?;
            }
            ("pptx", "txt") => {
                fs::write(ctx.output, convert_pptx_to_text(ctx.input, false)?)?;
            }
            _ => {
                return Err(ConversionError::Unsupported(format!(
                    "office-rs cannot convert '{}' to '{}'",
                    ctx.from, ctx.to
                )));
            }
        }
        Ok(vec![ctx.output.clone()])
    }
}
