use filecast_core::job::{ConversionContext, ConversionError, Converter};
use filecast_core::planner::ConversionEdge;
use flate2::Compression;
use flate2::read::ZlibDecoder;
use flate2::write::ZlibEncoder;
use std::fs;
use std::io::{Read, Write};
use std::path::PathBuf;

const EDGES: &[ConversionEdge] = &[
    ConversionEdge::new("ttf", "woff", 10),
    ConversionEdge::new("otf", "woff", 10),
    ConversionEdge::new("woff", "ttf", 10),
    ConversionEdge::new("woff", "otf", 10),
];

const WOFF_SIGNATURE: u32 = 0x774F_4646; // 'wOFF'
const SFNT_OTTO: u32 = 0x4F54_544F; // 'OTTO' (CFF/OTF)

pub struct FontConverter;

impl FontConverter {
    pub fn new() -> Self {
        Self
    }
}

impl Default for FontConverter {
    fn default() -> Self {
        Self::new()
    }
}

fn be_u16(b: &[u8], off: usize) -> Result<u16, ConversionError> {
    let s = b
        .get(off..off + 2)
        .ok_or_else(|| ConversionError::Failed("truncated font header".into()))?;
    Ok(u16::from_be_bytes([s[0], s[1]]))
}

fn be_u32(b: &[u8], off: usize) -> Result<u32, ConversionError> {
    let s = b
        .get(off..off + 4)
        .ok_or_else(|| ConversionError::Failed("truncated font header".into()))?;
    Ok(u32::from_be_bytes([s[0], s[1], s[2], s[3]]))
}

fn pad4(len: usize) -> usize {
    (4 - (len % 4)) % 4
}

fn sfnt_to_woff(sfnt: &[u8]) -> Result<Vec<u8>, ConversionError> {
    if sfnt.len() < 12 {
        return Err(ConversionError::Failed("invalid SFNT font file".into()));
    }
    let flavor = be_u32(sfnt, 0)?;
    let num_tables = be_u16(sfnt, 4)? as usize;
    let dir_end = 12 + num_tables * 16;
    if sfnt.len() < dir_end {
        return Err(ConversionError::Failed("truncated SFNT table directory".into()));
    }

    struct WoffEntry {
        tag: [u8; 4],
        checksum: u32,
        orig_len: u32,
        comp_data: Vec<u8>,
    }

    let mut entries = Vec::with_capacity(num_tables);
    let mut total_sfnt_size = (12 + num_tables * 16) as u32;

    for i in 0..num_tables {
        let off = 12 + i * 16;
        let tag = [sfnt[off], sfnt[off + 1], sfnt[off + 2], sfnt[off + 3]];
        let checksum = be_u32(sfnt, off + 4)?;
        let table_off = be_u32(sfnt, off + 8)? as usize;
        let orig_len = be_u32(sfnt, off + 12)?;
        let table_end = table_off
            .checked_add(orig_len as usize)
            .ok_or_else(|| ConversionError::Failed("font table overflow".into()))?;
        let raw = sfnt
            .get(table_off..table_end)
            .ok_or_else(|| ConversionError::Failed("font table out of bounds".into()))?;

        let mut enc = ZlibEncoder::new(Vec::new(), Compression::best());
        enc.write_all(raw)?;
        let compressed = enc.finish()?;
        let comp_data = if compressed.len() < raw.len() {
            compressed
        } else {
            raw.to_vec()
        };

        total_sfnt_size = total_sfnt_size.saturating_add(orig_len + pad4(orig_len as usize) as u32);
        entries.push(WoffEntry {
            tag,
            checksum,
            orig_len,
            comp_data,
        });
    }

    let mut data_offset = 44 + num_tables * 20;
    let mut header = Vec::with_capacity(data_offset);
    let mut body = Vec::new();
    let mut dir = Vec::with_capacity(num_tables * 20);

    for e in &entries {
        dir.extend_from_slice(&e.tag);
        dir.extend_from_slice(&(data_offset as u32).to_be_bytes());
        dir.extend_from_slice(&(e.comp_data.len() as u32).to_be_bytes());
        dir.extend_from_slice(&e.orig_len.to_be_bytes());
        dir.extend_from_slice(&e.checksum.to_be_bytes());

        body.extend_from_slice(&e.comp_data);
        let pad = pad4(e.comp_data.len());
        body.resize(body.len() + pad, 0);
        data_offset += e.comp_data.len() + pad;
    }

    let total_len = (44 + dir.len() + body.len()) as u32;
    header.extend_from_slice(&WOFF_SIGNATURE.to_be_bytes());
    header.extend_from_slice(&flavor.to_be_bytes());
    header.extend_from_slice(&total_len.to_be_bytes());
    header.extend_from_slice(&(num_tables as u16).to_be_bytes());
    header.extend_from_slice(&0u16.to_be_bytes()); // reserved
    header.extend_from_slice(&total_sfnt_size.to_be_bytes());
    header.extend_from_slice(&1u16.to_be_bytes()); // majorVersion
    header.extend_from_slice(&0u16.to_be_bytes()); // minorVersion
    header.extend_from_slice(&0u32.to_be_bytes()); // metaOffset
    header.extend_from_slice(&0u32.to_be_bytes()); // metaLength
    header.extend_from_slice(&0u32.to_be_bytes()); // metaOrigLength
    header.extend_from_slice(&0u32.to_be_bytes()); // privOffset
    header.extend_from_slice(&0u32.to_be_bytes()); // privLength
    header.extend_from_slice(&dir);
    header.extend_from_slice(&body);
    Ok(header)
}

fn woff_to_sfnt(woff: &[u8]) -> Result<(Vec<u8>, u32), ConversionError> {
    if woff.len() < 44 || be_u32(woff, 0)? != WOFF_SIGNATURE {
        return Err(ConversionError::Failed("not a valid WOFF 1.0 font".into()));
    }
    let flavor = be_u32(woff, 4)?;
    let num_tables = be_u16(woff, 12)? as usize;
    if woff.len() < 44 + num_tables * 20 {
        return Err(ConversionError::Failed("truncated WOFF table directory".into()));
    }

    let mut max_pow2 = 1u16;
    let mut entry_sel = 0u16;
    while (max_pow2 as usize) * 2 <= num_tables {
        max_pow2 *= 2;
        entry_sel += 1;
    }
    let search_range = max_pow2 * 16;
    let range_shift = (num_tables as u16) * 16 - search_range;

    let mut out = Vec::new();
    out.extend_from_slice(&flavor.to_be_bytes());
    out.extend_from_slice(&(num_tables as u16).to_be_bytes());
    out.extend_from_slice(&search_range.to_be_bytes());
    out.extend_from_slice(&entry_sel.to_be_bytes());
    out.extend_from_slice(&range_shift.to_be_bytes());

    let mut data_off = 12 + num_tables * 16;
    let mut body = Vec::new();

    for i in 0..num_tables {
        let off = 44 + i * 20;
        let tag = &woff[off..off + 4];
        let tbl_off = be_u32(woff, off + 4)? as usize;
        let comp_len = be_u32(woff, off + 8)? as usize;
        let orig_len = be_u32(woff, off + 12)? as usize;
        let checksum = be_u32(woff, off + 16)?;

        let comp = woff
            .get(tbl_off..tbl_off + comp_len)
            .ok_or_else(|| ConversionError::Failed("WOFF table out of bounds".into()))?;
        let raw = if comp_len < orig_len {
            let mut dec = ZlibDecoder::new(comp);
            let mut buf = Vec::with_capacity(orig_len);
            dec.read_to_end(&mut buf)?;
            buf
        } else {
            comp.to_vec()
        };

        out.extend_from_slice(tag);
        out.extend_from_slice(&checksum.to_be_bytes());
        out.extend_from_slice(&(data_off as u32).to_be_bytes());
        out.extend_from_slice(&(raw.len() as u32).to_be_bytes());

        body.extend_from_slice(&raw);
        let pad = pad4(raw.len());
        body.resize(body.len() + pad, 0);
        data_off += raw.len() + pad;
    }

    out.extend_from_slice(&body);
    Ok((out, flavor))
}

impl Converter for FontConverter {
    fn id(&self) -> &'static str {
        "font-rs"
    }

    fn description(&self) -> &'static str {
        "Built-in pure-Rust font converter (TTF / OTF <-> WOFF 1.0)"
    }

    fn is_available(&self) -> bool {
        true
    }

    fn edges(&self) -> &[ConversionEdge] {
        EDGES
    }

    fn convert(&self, ctx: &ConversionContext<'_>) -> Result<Vec<PathBuf>, ConversionError> {
        let bytes = fs::read(ctx.input)?;
        match (ctx.from, ctx.to) {
            ("ttf" | "otf", "woff") => {
                fs::write(ctx.output, sfnt_to_woff(&bytes)?)?;
            }
            ("woff", "ttf" | "otf") => {
                let (sfnt, flavor) = woff_to_sfnt(&bytes)?;
                let _ = flavor == SFNT_OTTO;
                fs::write(ctx.output, sfnt)?;
            }
            _ => {
                return Err(ConversionError::Unsupported(format!(
                    "font-rs cannot convert '{}' to '{}'",
                    ctx.from, ctx.to
                )));
            }
        }
        Ok(vec![ctx.output.clone()])
    }
}
