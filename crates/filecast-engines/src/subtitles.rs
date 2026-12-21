use filecast_core::job::{ConversionContext, ConversionError, Converter};
use filecast_core::planner::ConversionEdge;
use std::fs;
use std::path::PathBuf;

const EDGES: &[ConversionEdge] = &[
    ConversionEdge::new("srt", "vtt", 8),
    ConversionEdge::new("srt", "ass", 10),
    ConversionEdge::new("srt", "lrc", 10),
    ConversionEdge::new("srt", "txt", 10),
    ConversionEdge::new("vtt", "srt", 8),
    ConversionEdge::new("vtt", "ass", 10),
    ConversionEdge::new("vtt", "lrc", 10),
    ConversionEdge::new("vtt", "txt", 10),
    ConversionEdge::new("ass", "srt", 10),
    ConversionEdge::new("ass", "vtt", 10),
    ConversionEdge::new("ass", "lrc", 10),
    ConversionEdge::new("ass", "txt", 10),
    ConversionEdge::new("ssa", "srt", 10),
    ConversionEdge::new("ssa", "vtt", 10),
    ConversionEdge::new("ssa", "ass", 5),
    ConversionEdge::new("ssa", "txt", 10),
    ConversionEdge::new("lrc", "srt", 10),
    ConversionEdge::new("lrc", "vtt", 10),
    ConversionEdge::new("lrc", "txt", 10),
];

#[derive(Debug, Clone, PartialEq, Eq)]
struct Cue {
    start_ms: u64,
    end_ms: u64,
    text: String,
}

pub struct SubtitleConverter;

impl SubtitleConverter {
    pub fn new() -> Self {
        Self
    }
}

impl Default for SubtitleConverter {
    fn default() -> Self {
        Self::new()
    }
}

fn strip_bom(s: &str) -> &str {
    s.strip_prefix('\u{feff}').unwrap_or(s)
}

fn parse_timestamp_ms(raw: &str) -> Option<u64> {
    let clean = raw.trim().replace(',', ".");
    let parts: Vec<&str> = clean.split(':').collect();
    let (h, m, s_part) = match parts.as_slice() {
        [h, m, s] => (h.parse::<u64>().ok()?, m.parse::<u64>().ok()?, *s),
        [m, s] => (0u64, m.parse::<u64>().ok()?, *s),
        _ => return None,
    };
    let (sec_str, frac_str) = match s_part.split_once('.') {
        Some((s, f)) => (s, f),
        None => (s_part, "0"),
    };
    let secs = sec_str.parse::<u64>().ok()?;
    let ms = match frac_str.len() {
        0 => 0,
        1 => frac_str.parse::<u64>().ok()? * 100,
        2 => frac_str.parse::<u64>().ok()? * 10,
        _ => frac_str[..3].parse::<u64>().ok()?,
    };
    Some((h * 3600 + m * 60 + secs) * 1000 + ms)
}

fn fmt_hms_ms(ms: u64, sep: char) -> String {
    let h = ms / 3_600_000;
    let m = (ms % 3_600_000) / 60_000;
    let s = (ms % 60_000) / 1000;
    let rem = ms % 1000;
    format!("{h:02}:{m:02}:{s:02}{sep}{rem:03}")
}

fn fmt_ass_time(ms: u64) -> String {
    let h = ms / 3_600_000;
    let m = (ms % 3_600_000) / 60_000;
    let s = (ms % 60_000) / 1000;
    let cs = (ms % 1000) / 10;
    format!("{h}:{m:02}:{s:02}.{cs:02}")
}

fn fmt_lrc_time(ms: u64) -> String {
    let m = ms / 60_000;
    let s = (ms % 60_000) / 1000;
    let cs = (ms % 1000) / 10;
    format!("{m:02}:{s:02}.{cs:02}")
}

fn strip_ass_tags(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut in_brace = false;
    for ch in text.chars() {
        match ch {
            '{' => in_brace = true,
            '}' => in_brace = false,
            _ if !in_brace => out.push(ch),
            _ => {}
        }
    }
    out.replace("\\N", "\n").replace("\\n", "\n")
}

fn parse_srt_or_vtt(input: &str) -> Vec<Cue> {
    let normalized = strip_bom(input).replace("\r\n", "\n").replace('\r', "\n");
    let mut cues = Vec::new();
    for block in normalized.split("\n\n") {
        let lines: Vec<&str> = block.lines().map(str::trim_end).collect();
        let Some(arrow_idx) = lines.iter().position(|l| l.contains("-->")) else {
            continue;
        };
        let time_line = lines[arrow_idx];
        let Some((lhs, rhs_all)) = time_line.split_once("-->") else {
            continue;
        };
        let rhs = rhs_all.split_whitespace().next().unwrap_or("");
        let (Some(start_ms), Some(end_ms)) = (parse_timestamp_ms(lhs), parse_timestamp_ms(rhs))
        else {
            continue;
        };
        let text = lines[arrow_idx + 1..].join("\n").trim().to_string();
        if !text.is_empty() {
            cues.push(Cue {
                start_ms,
                end_ms,
                text,
            });
        }
    }
    cues
}

fn parse_ass(input: &str) -> Vec<Cue> {
    let mut cues = Vec::new();
    for line in strip_bom(input).lines() {
        let Some(rest) = line.strip_prefix("Dialogue:") else {
            continue;
        };
        let fields: Vec<&str> = rest.splitn(10, ',').collect();
        if fields.len() < 10 {
            continue;
        }
        let (Some(start_ms), Some(end_ms)) =
            (parse_timestamp_ms(fields[1]), parse_timestamp_ms(fields[2]))
        else {
            continue;
        };
        let text = strip_ass_tags(fields[9]).trim().to_string();
        if !text.is_empty() {
            cues.push(Cue {
                start_ms,
                end_ms,
                text,
            });
        }
    }
    cues
}

fn parse_lrc(input: &str) -> Vec<Cue> {
    let mut raw: Vec<(u64, String)> = Vec::new();
    for line in strip_bom(input).lines() {
        let t = line.trim();
        let Some(after_open) = t.strip_prefix('[') else {
            continue;
        };
        let Some((ts, text)) = after_open.split_once(']') else {
            continue;
        };
        let Some(start_ms) = parse_timestamp_ms(ts) else {
            continue;
        };
        let text = text.trim();
        if !text.is_empty() {
            raw.push((start_ms, text.to_string()));
        }
    }
    raw.sort_by_key(|(ms, _)| *ms);
    let mut cues = Vec::with_capacity(raw.len());
    for (i, (start_ms, text)) in raw.iter().enumerate() {
        let end_ms = raw
            .get(i + 1)
            .map(|(next_ms, _)| *next_ms)
            .unwrap_or(start_ms + 3000)
            .max(*start_ms + 500);
        cues.push(Cue {
            start_ms: *start_ms,
            end_ms,
            text: text.clone(),
        });
    }
    cues
}

fn serialize_cues(to: &str, cues: &[Cue]) -> Result<String, ConversionError> {
    match to {
        "srt" => {
            let mut out = String::new();
            for (i, c) in cues.iter().enumerate() {
                if i > 0 {
                    out.push('\n');
                }
                out.push_str(&format!(
                    "{}\n{} --> {}\n{}\n",
                    i + 1,
                    fmt_hms_ms(c.start_ms, ','),
                    fmt_hms_ms(c.end_ms, ','),
                    c.text
                ));
            }
            Ok(out)
        }
        "vtt" => {
            let mut out = String::from("WEBVTT\n\n");
            for c in cues {
                out.push_str(&format!(
                    "{} --> {}\n{}\n\n",
                    fmt_hms_ms(c.start_ms, '.'),
                    fmt_hms_ms(c.end_ms, '.'),
                    c.text
                ));
            }
            Ok(out)
        }
        "ass" => {
            let mut out = String::from(
                "[Script Info]\nScriptType: v4.00+\nWrapStyle: 0\n\n[V4+ Styles]\nFormat: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\nStyle: Default,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1\n\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n",
            );
            for c in cues {
                let text = c.text.replace('\n', "\\N");
                out.push_str(&format!(
                    "Dialogue: 0,{},{},Default,,0,0,0,,{text}\n",
                    fmt_ass_time(c.start_ms),
                    fmt_ass_time(c.end_ms)
                ));
            }
            Ok(out)
        }
        "lrc" => {
            let mut out = String::new();
            for c in cues {
                let flat = c.text.replace('\n', " ");
                out.push_str(&format!("[{}]{flat}\n", fmt_lrc_time(c.start_ms)));
            }
            Ok(out)
        }
        "txt" => Ok(cues
            .iter()
            .map(|c| c.text.as_str())
            .collect::<Vec<_>>()
            .join("\n")
            + "\n"),
        _ => Err(ConversionError::Unsupported(format!(
            "subtitles-rs cannot write '{to}'"
        ))),
    }
}

impl Converter for SubtitleConverter {
    fn id(&self) -> &'static str {
        "subtitles-rs"
    }

    fn description(&self) -> &'static str {
        "Built-in pure-Rust subtitle converter (SRT, WebVTT, ASS/SSA, LRC, TXT)"
    }

    fn is_available(&self) -> bool {
        true
    }

    fn edges(&self) -> &[ConversionEdge] {
        EDGES
    }

    fn convert(&self, ctx: &ConversionContext<'_>) -> Result<Vec<PathBuf>, ConversionError> {
        let raw = fs::read_to_string(ctx.input)?;
        let cues = match ctx.from {
            "srt" | "vtt" => parse_srt_or_vtt(&raw),
            "ass" | "ssa" => parse_ass(&raw),
            "lrc" => parse_lrc(&raw),
            _ => {
                return Err(ConversionError::Unsupported(format!(
                    "subtitles-rs cannot read '{}'",
                    ctx.from
                )));
            }
        };
        if cues.is_empty() {
            return Err(ConversionError::Failed(
                "no subtitle cues found in input file".into(),
            ));
        }
        let rendered = serialize_cues(ctx.to, &cues)?;
        fs::write(ctx.output, rendered)?;
        Ok(vec![ctx.output.clone()])
    }
}
