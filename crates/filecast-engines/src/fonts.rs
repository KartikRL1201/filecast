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
    ConversionEdge::new("ttf", "woff2", 10),
    ConversionEdge::new("otf", "woff", 10),
    ConversionEdge::new("otf", "woff2", 10),
    ConversionEdge::new("woff", "ttf", 10),
    ConversionEdge::new("woff", "otf", 10),
    ConversionEdge::new("woff", "woff2", 10),
    ConversionEdge::new("woff2", "ttf", 10),
    ConversionEdge::new("woff2", "otf", 10),
    ConversionEdge::new("woff2", "woff", 10),
];

const WOFF_SIGNATURE: u32 = 0x774F_4646; // 'wOFF'
const WOFF2_SIGNATURE: u32 = 0x774F_4632; // 'wOF2'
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

fn write_base128(out: &mut Vec<u8>, mut val: usize) {
    let mut buf = [0u8; 5];
    let mut len = 0usize;
    buf[len] = (val & 0x7F) as u8;
    len += 1;
    val >>= 7;
    while val > 0 && len < 5 {
        buf[len] = ((val & 0x7F) | 0x80) as u8;
        len += 1;
        val >>= 7;
    }
    for i in (0..len).rev() {
        out.push(buf[i]);
    }
}

fn read_base128(data: &[u8], pos: &mut usize) -> Result<usize, ConversionError> {
    let mut accum = 0usize;
    for i in 0..5 {
        let b = *data
            .get(*pos)
            .ok_or_else(|| ConversionError::Failed("truncated WOFF2 UIntBase128".into()))?;
        *pos += 1;
        if i == 0 && b == 0x80 {
            return Err(ConversionError::Failed("invalid leading WOFF2 base128 byte".into()));
        }
        accum = (accum << 7) | usize::from(b & 0x7F);
        if b & 0x80 == 0 {
            return Ok(accum);
        }
    }
    Err(ConversionError::Failed("WOFF2 UIntBase128 overflow".into()))
}

/// Encodes an SFNT (TTF/OTF) font into a valid WOFF2 container using untransformed Brotli-compressed tables
/// (WOFF2 spec §4.2: flag byte `0x3F` = arbitrary tag, no transform bit).
fn sfnt_to_woff2(sfnt: &[u8]) -> Result<Vec<u8>, ConversionError> {
    if sfnt.len() < 12 {
        return Err(ConversionError::Failed("invalid SFNT font file".into()));
    }
    let flavor = be_u32(sfnt, 0)?;
    let num_tables = be_u16(sfnt, 4)? as usize;
    if sfnt.len() < 12 + num_tables * 16 {
        return Err(ConversionError::Failed("truncated SFNT table directory".into()));
    }

    let mut dir = Vec::new();
    let mut raw_stream = Vec::new();
    let mut total_sfnt_size = (12 + num_tables * 16) as u32;

    for i in 0..num_tables {
        let off = 12 + i * 16;
        let tag = &sfnt[off..off + 4];
        let table_off = be_u32(sfnt, off + 8)? as usize;
        let orig_len = be_u32(sfnt, off + 12)? as usize;
        let raw = sfnt
            .get(table_off..table_off + orig_len)
            .ok_or_else(|| ConversionError::Failed("font table out of bounds".into()))?;

        // Flag 0x3F = explicit 4-byte tag; transformVersion = 0 (for glyf/loca, 0 means untransformed
        // if we use transform version 3; spec uses version 3 for untransformed glyf/loca and 0 for all others!).
        let is_glyf_loca = tag == b"glyf" || tag == b"loca";
        let flag = if is_glyf_loca { 0x3F | (3 << 6) } else { 0x3F };
        dir.push(flag);
        dir.extend_from_slice(tag);
        write_base128(&mut dir, orig_len);
        raw_stream.extend_from_slice(raw);
        total_sfnt_size = total_sfnt_size.saturating_add((orig_len + pad4(orig_len)) as u32);
    }

    let mut compressed = Vec::new();
    {
        let mut enc = brotli::CompressorWriter::new(&mut compressed, 4096, 6, 22);
        enc.write_all(&raw_stream)?;
        enc.flush()?;
    }

    let total_len = (48 + dir.len() + compressed.len()) as u32;
    let mut out = Vec::with_capacity(total_len as usize);
    out.extend_from_slice(&WOFF2_SIGNATURE.to_be_bytes());
    out.extend_from_slice(&flavor.to_be_bytes());
    out.extend_from_slice(&total_len.to_be_bytes());
    out.extend_from_slice(&(num_tables as u16).to_be_bytes());
    out.extend_from_slice(&0u16.to_be_bytes()); // reserved
    out.extend_from_slice(&total_sfnt_size.to_be_bytes());
    out.extend_from_slice(&(compressed.len() as u32).to_be_bytes());
    out.extend_from_slice(&1u16.to_be_bytes()); // majorVersion
    out.extend_from_slice(&0u16.to_be_bytes()); // minorVersion
    out.extend_from_slice(&0u32.to_be_bytes()); // metaOffset
    out.extend_from_slice(&0u32.to_be_bytes()); // metaLength
    out.extend_from_slice(&0u32.to_be_bytes()); // metaOrigLength
    out.extend_from_slice(&0u32.to_be_bytes()); // privOffset
    out.extend_from_slice(&0u32.to_be_bytes()); // privLength
    out.extend_from_slice(&dir);
    out.extend_from_slice(&compressed);
    Ok(out)
}

const WOFF2_KNOWN_TAGS: &[&[u8; 4]] = &[
    b"cmap", b"head", b"hhea", b"hmtx", b"maxp", b"name", b"OS/2", b"post", b"cvt ", b"fpgm",
    b"glyf", b"loca", b"prep", b"CFF ", b"VORG", b"EBDT", b"EBLC", b"gasp", b"hdmx", b"kern",
    b"LTSH", b"PCLT", b"VDMX", b"vhea", b"vmtx", b"BASE", b"GDEF", b"GPOS", b"GSUB", b"EBSC",
    b"JSTF", b"MATH", b"CBDT", b"CBLC", b"COLR", b"CPAL", b"SVG ", b"sbix", b"acnt", b"avar",
    b"bdat", b"bloc", b"bsln", b"cvar", b"cvt ", b"feat", b"fmtx", b"fvar", b"gvar", b"hsty",
    b"just", b"lcar", b"mort", b"morx", b"opbd", b"prop", b"trak", b"Zapf", b"Silf", b"Glat",
    b"Gloc", b"Feat", b"Sill",
];

fn sfnt_checksum(data: &[u8]) -> u32 {
    let mut sum = 0u32;
    let mut chunks = data.chunks_exact(4);
    for c in &mut chunks {
        sum = sum.wrapping_add(u32::from_be_bytes([c[0], c[1], c[2], c[3]]));
    }
    let rem = chunks.remainder();
    if !rem.is_empty() {
        let mut last = [0u8; 4];
        last[..rem.len()].copy_from_slice(rem);
        sum = sum.wrapping_add(u32::from_be_bytes(last));
    }
    sum
}

/// Decodes untransformed WOFF2 fonts back into SFNT (TTF/OTF).
fn woff2_to_sfnt(woff2: &[u8]) -> Result<Vec<u8>, ConversionError> {
    if woff2.len() < 48 || be_u32(woff2, 0)? != WOFF2_SIGNATURE {
        return Err(ConversionError::Failed("not a valid WOFF2 font".into()));
    }
    let flavor = be_u32(woff2, 4)?;
    let num_tables = be_u16(woff2, 12)? as usize;
    let comp_len = be_u32(woff2, 20)? as usize;
    let mut pos = 48usize;

    let mut table_defs = Vec::with_capacity(num_tables);
    for _ in 0..num_tables {
        let flag = *woff2
            .get(pos)
            .ok_or_else(|| ConversionError::Failed("truncated WOFF2 directory".into()))?;
        pos += 1;
        let idx = (flag & 0x3F) as usize;
        let xform_ver = (flag >> 6) & 0x03;
        let tag: [u8; 4] = if idx == 0x3F {
            let t = woff2
                .get(pos..pos + 4)
                .ok_or_else(|| ConversionError::Failed("truncated WOFF2 tag".into()))?;
            pos += 4;
            [t[0], t[1], t[2], t[3]]
        } else {
            **WOFF2_KNOWN_TAGS
                .get(idx)
                .ok_or_else(|| ConversionError::Failed("unknown WOFF2 table tag index".into()))?
        };
        let orig_len = read_base128(woff2, &mut pos)?;
        let is_glyf_loca = &tag == b"glyf" || &tag == b"loca";
        let stream_len = if (is_glyf_loca && xform_ver == 0) || (!is_glyf_loca && xform_ver != 0) {
            let tl = read_base128(woff2, &mut pos)?;
            if is_glyf_loca && xform_ver == 0 {
                return Err(ConversionError::Failed(
                    "transformed WOFF2 glyf/loca tables require full glyph decoder".into(),
                ));
            }
            tl
        } else {
            orig_len
        };
        table_defs.push((tag, stream_len));
    }

    let comp = woff2
        .get(pos..pos + comp_len)
        .ok_or_else(|| ConversionError::Failed("WOFF2 Brotli stream out of bounds".into()))?;
    let mut raw_stream = Vec::new();
    let mut dec = brotli::Decompressor::new(comp, 4096);
    dec.read_to_end(&mut raw_stream)?;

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
    let mut stream_pos = 0usize;
    let mut body = Vec::new();
    for (tag, len) in table_defs {
        let slice = raw_stream
            .get(stream_pos..stream_pos + len)
            .ok_or_else(|| ConversionError::Failed("WOFF2 table data truncated".into()))?;
        stream_pos += len;
        out.extend_from_slice(&tag);
        out.extend_from_slice(&sfnt_checksum(slice).to_be_bytes());
        out.extend_from_slice(&(data_off as u32).to_be_bytes());
        out.extend_from_slice(&(len as u32).to_be_bytes());
        body.extend_from_slice(slice);
        let pad = pad4(len);
        body.resize(body.len() + pad, 0);
        data_off += len + pad;
    }
    out.extend_from_slice(&body);
    Ok(out)
}

impl Converter for FontConverter {
    fn id(&self) -> &'static str {
        "font-rs"
    }

    fn description(&self) -> &'static str {
        "Built-in pure-Rust font converter (TTF / OTF <-> WOFF / WOFF2)"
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
            ("ttf" | "otf", "woff2") => {
                fs::write(ctx.output, sfnt_to_woff2(&bytes)?)?;
            }
            ("woff", "ttf" | "otf") => {
                let (sfnt, flavor) = woff_to_sfnt(&bytes)?;
                let _ = flavor == SFNT_OTTO;
                fs::write(ctx.output, sfnt)?;
            }
            ("woff", "woff2") => {
                let (sfnt, _) = woff_to_sfnt(&bytes)?;
                fs::write(ctx.output, sfnt_to_woff2(&sfnt)?)?;
            }
            ("woff2", "ttf" | "otf") => {
                fs::write(ctx.output, woff2_to_sfnt(&bytes)?)?;
            }
            ("woff2", "woff") => {
                let sfnt = woff2_to_sfnt(&bytes)?;
                fs::write(ctx.output, sfnt_to_woff(&sfnt)?)?;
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
