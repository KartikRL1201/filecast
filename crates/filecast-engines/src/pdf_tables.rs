use crate::office_ooxml::write_xlsx;
use crate::runner::find_in_path;
use filecast_core::job::{ConversionContext, ConversionError, Converter};
use filecast_core::planner::{ConversionEdge, EdgeFlags};
use std::fs;
use std::path::PathBuf;
use std::process::Command;

/// Direct-only edges matching Filee's `PdfTablesConverter` so images turned into PDFs never
/// advertise spreadsheet exports.
const EDGES: &[ConversionEdge] = &[
    ConversionEdge::with_flags("pdf", "xlsx", 14, EdgeFlags::DIRECT_ONLY),
    ConversionEdge::with_flags("pdf", "csv", 14, EdgeFlags::DIRECT_ONLY),
];

pub struct PdfTablesConverter {
    pdftotext: Option<PathBuf>,
}

impl PdfTablesConverter {
    pub fn detect() -> Self {
        Self {
            pdftotext: find_in_path("pdftotext"),
        }
    }
}

/// Splits a `-layout` text line into cells separated by 2+ spaces or a tab.
fn split_columns(line: &str) -> Vec<String> {
    let mut cells = Vec::new();
    let mut cur = String::new();
    let mut spaces = 0usize;

    for ch in line.chars() {
        if ch == '\t' {
            if !cur.trim().is_empty() {
                cells.push(cur.trim().to_string());
                cur.clear();
            }
            spaces = 0;
        } else if ch == ' ' {
            spaces += 1;
            if spaces >= 2 {
                if !cur.trim().is_empty() {
                    cells.push(cur.trim().to_string());
                    cur.clear();
                }
            } else {
                cur.push(' ');
            }
        } else {
            spaces = 0;
            cur.push(ch);
        }
    }
    if !cur.trim().is_empty() {
        cells.push(cur.trim().to_string());
    }
    cells
}

fn extract_tables(layout_text: &str) -> Vec<Vec<Vec<String>>> {
    let mut tables = Vec::new();
    let mut cur_table: Vec<Vec<String>> = Vec::new();

    for page in layout_text.split('\x0c') {
        for line in page.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                if cur_table.len() >= 2 {
                    tables.push(std::mem::take(&mut cur_table));
                } else {
                    cur_table.clear();
                }
                continue;
            }
            let cols = split_columns(trimmed);
            if cols.len() >= 2 {
                cur_table.push(cols);
            } else if cur_table.len() >= 2 {
                tables.push(std::mem::take(&mut cur_table));
            } else {
                cur_table.clear();
            }
        }
        if cur_table.len() >= 2 {
            tables.push(std::mem::take(&mut cur_table));
        } else {
            cur_table.clear();
        }
    }
    tables
}

impl Converter for PdfTablesConverter {
    fn id(&self) -> &'static str {
        "pdf-tables"
    }

    fn description(&self) -> &'static str {
        "PDF table extractor -> XLSX / CSV (via poppler pdftotext -layout)"
    }

    fn is_available(&self) -> bool {
        self.pdftotext.is_some()
    }

    fn edges(&self) -> &[ConversionEdge] {
        EDGES
    }

    fn convert(&self, ctx: &ConversionContext<'_>) -> Result<Vec<PathBuf>, ConversionError> {
        let bin = self
            .pdftotext
            .as_ref()
            .ok_or_else(|| ConversionError::EngineUnavailable {
                engine: "pdftotext".into(),
            })?;

        let out = Command::new(bin)
            .args(["-layout", &ctx.input.to_string_lossy(), "-"])
            .output()
            .map_err(|e| ConversionError::Failed(format!("pdftotext failed: {e}")))?;
        if !out.status.success() {
            return Err(ConversionError::Failed(
                String::from_utf8_lossy(&out.stderr).trim().to_string(),
            ));
        }

        let text = String::from_utf8_lossy(&out.stdout);
        let tables = extract_tables(&text);
        if tables.is_empty() {
            return Err(ConversionError::Failed(
                "no tabular rows detected in PDF (scanned or non-tabular PDF)".into(),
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
            let mut wtr = csv::Writer::from_writer(Vec::new());
            for row in &tables[0] {
                wtr.write_record(row)
                    .map_err(|e| ConversionError::Failed(e.to_string()))?;
            }
            let bytes = wtr
                .into_inner()
                .map_err(|e| ConversionError::Failed(e.to_string()))?;
            fs::write(ctx.output, bytes)?;
        }
        Ok(vec![ctx.output.clone()])
    }
}
