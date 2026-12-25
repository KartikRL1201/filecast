use filecast_core::job::{ConversionContext, ConversionError, Converter};
use filecast_core::planner::ConversionEdge;
use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;

const EDGES: &[ConversionEdge] = &[ConversionEdge::new("mid", "musicxml", 10)];

const NOTE_STEPS: [&str; 12] = ["C", "C", "D", "D", "E", "F", "F", "G", "G", "A", "A", "B"];
const NOTE_ALTERS: [i8; 12] = [0, 1, 0, 1, 0, 0, 1, 0, 1, 0, 1, 0];

#[derive(Debug, Clone)]
struct MidiNote {
    pitch: u8,
    start_tick: u64,
    duration_tick: u64,
}

pub struct MidiConverter;

impl MidiConverter {
    pub fn new() -> Self {
        Self
    }
}

impl Default for MidiConverter {
    fn default() -> Self {
        Self::new()
    }
}

fn read_vlq(data: &[u8], pos: &mut usize) -> Option<u64> {
    let mut val = 0u64;
    for _ in 0..4 {
        let byte = *data.get(*pos)?;
        *pos += 1;
        val = (val << 7) | u64::from(byte & 0x7F);
        if byte & 0x80 == 0 {
            return Some(val);
        }
    }
    None
}

fn parse_midi(data: &[u8]) -> Result<(u16, Vec<MidiNote>), ConversionError> {
    if data.len() < 14 || &data[0..4] != b"MThd" {
        return Err(ConversionError::Failed("not a valid Standard MIDI file".into()));
    }
    let header_len = u32::from_be_bytes([data[4], data[5], data[6], data[7]]) as usize;
    let num_tracks = u16::from_be_bytes([data[10], data[11]]) as usize;
    let division = u16::from_be_bytes([data[12], data[13]]).max(1);
    let mut pos = 8 + header_len;
    let mut notes = Vec::new();

    for _ in 0..num_tracks {
        if pos + 8 > data.len() || &data[pos..pos + 4] != b"MTrk" {
            break;
        }
        let trk_len =
            u32::from_be_bytes([data[pos + 4], data[pos + 5], data[pos + 6], data[pos + 7]])
                as usize;
        pos += 8;
        let trk_end = (pos + trk_len).min(data.len());
        let mut tick = 0u64;
        let mut running_status = 0u8;
        let mut active: HashMap<(u8, u8), u64> = HashMap::new();

        while pos < trk_end {
            let Some(delta) = read_vlq(data, &mut pos) else {
                break;
            };
            tick += delta;
            let Some(&b) = data.get(pos) else {
                break;
            };
            let status = if b & 0x80 != 0 {
                pos += 1;
                if b < 0xF0 {
                    running_status = b;
                }
                b
            } else {
                running_status
            };

            match status {
                0xFF => {
                    // Meta event
                    let Some(&_meta_type) = data.get(pos) else {
                        break;
                    };
                    pos += 1;
                    let Some(len) = read_vlq(data, &mut pos) else {
                        break;
                    };
                    pos = (pos + len as usize).min(trk_end);
                }
                0xF0 | 0xF7 => {
                    let Some(len) = read_vlq(data, &mut pos) else {
                        break;
                    };
                    pos = (pos + len as usize).min(trk_end);
                }
                0x90..=0x9F => {
                    let ch = status & 0x0F;
                    if pos + 2 > trk_end {
                        break;
                    }
                    let pitch = data[pos];
                    let vel = data[pos + 1];
                    pos += 2;
                    if vel > 0 {
                        active.insert((ch, pitch), tick);
                    } else if let Some(start) = active.remove(&(ch, pitch)) {
                        notes.push(MidiNote {
                            pitch,
                            start_tick: start,
                            duration_tick: tick.saturating_sub(start).max(1),
                        });
                    }
                }
                0x80..=0x8F => {
                    let ch = status & 0x0F;
                    if pos + 2 > trk_end {
                        break;
                    }
                    let pitch = data[pos];
                    pos += 2;
                    if let Some(start) = active.remove(&(ch, pitch)) {
                        notes.push(MidiNote {
                            pitch,
                            start_tick: start,
                            duration_tick: tick.saturating_sub(start).max(1),
                        });
                    }
                }
                0xA0..=0xBF | 0xE0..=0xEF => pos = (pos + 2).min(trk_end),
                0xC0..=0xDF => pos = (pos + 1).min(trk_end),
                _ => break,
            }
        }
        pos = trk_end;
    }

    notes.sort_by_key(|n| (n.start_tick, n.pitch));
    Ok((division, notes))
}

fn to_musicxml(division: u16, notes: &[MidiNote]) -> String {
    let mut out = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE score-partwise PUBLIC \"-//Recordare//DTD MusicXML 3.1 Partwise//EN\" \"http://www.musicxml.org/dtds/partwise.dtd\">\n<score-partwise version=\"3.1\">\n  <part-list>\n    <score-part id=\"P1\"><part-name>MIDI</part-name></score-part>\n  </part-list>\n  <part id=\"P1\">\n    <measure number=\"1\">\n      <attributes>\n        <divisions>{division}</divisions>\n        <key><fifths>0</fifths></key>\n        <time><beats>4</beats><beat-type>4</beat-type></time>\n        <clef><sign>G</sign><line>2</line></clef>\n      </attributes>\n"
    );

    let ticks_per_measure = u64::from(division) * 4;
    let mut measure = 1u64;
    let mut prev_start: Option<u64> = None;

    for note in notes {
        let target_measure = note.start_tick / ticks_per_measure + 1;
        while measure < target_measure {
            out.push_str("    </measure>\n");
            measure += 1;
            out.push_str(&format!("    <measure number=\"{measure}\">\n"));
        }

        let is_chord = prev_start == Some(note.start_tick);
        prev_start = Some(note.start_tick);
        let idx = (note.pitch % 12) as usize;
        let step = NOTE_STEPS[idx];
        let alter = NOTE_ALTERS[idx];
        let octave = (note.pitch as i32 / 12) - 1;

        out.push_str("      <note>\n");
        if is_chord {
            out.push_str("        <chord/>\n");
        }
        out.push_str(&format!("        <pitch><step>{step}</step>"));
        if alter != 0 {
            out.push_str(&format!("<alter>{alter}</alter>"));
        }
        out.push_str(&format!("<octave>{octave}</octave></pitch>\n"));
        out.push_str(&format!("        <duration>{}</duration>\n", note.duration_tick));
        out.push_str("      </note>\n");
    }

    out.push_str("    </measure>\n  </part>\n</score-partwise>\n");
    out
}

impl Converter for MidiConverter {
    fn id(&self) -> &'static str {
        "midi-rs"
    }

    fn description(&self) -> &'static str {
        "Built-in pure-Rust Standard MIDI to MusicXML sheet music converter"
    }

    fn is_available(&self) -> bool {
        true
    }

    fn edges(&self) -> &[ConversionEdge] {
        EDGES
    }

    fn convert(&self, ctx: &ConversionContext<'_>) -> Result<Vec<PathBuf>, ConversionError> {
        let bytes = fs::read(ctx.input)?;
        let (division, notes) = parse_midi(&bytes)?;
        if notes.is_empty() {
            return Err(ConversionError::Failed("MIDI file contains no notes".into()));
        }
        fs::write(ctx.output, to_musicxml(division, &notes))?;
        Ok(vec![ctx.output.clone()])
    }
}
