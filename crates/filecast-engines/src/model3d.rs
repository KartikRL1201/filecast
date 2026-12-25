use filecast_core::job::{ConversionContext, ConversionError, Converter};
use filecast_core::planner::ConversionEdge;
use serde_json::{Value, json};
use std::fs;
use std::path::PathBuf;

const EDGES: &[ConversionEdge] = &[
    ConversionEdge::new("obj", "stl", 10),
    ConversionEdge::new("obj", "ply", 10),
    ConversionEdge::new("obj", "glb", 10),
    ConversionEdge::new("stl", "obj", 10),
    ConversionEdge::new("stl", "ply", 10),
    ConversionEdge::new("stl", "glb", 10),
    ConversionEdge::new("ply", "obj", 10),
    ConversionEdge::new("ply", "stl", 10),
    ConversionEdge::new("ply", "glb", 10),
    ConversionEdge::new("glb", "obj", 10),
    ConversionEdge::new("glb", "stl", 10),
    ConversionEdge::new("glb", "ply", 10),
    ConversionEdge::new("gltf", "obj", 10),
    ConversionEdge::new("gltf", "stl", 10),
    ConversionEdge::new("gltf", "ply", 10),
    ConversionEdge::new("fbx", "obj", 12),
    ConversionEdge::new("fbx", "stl", 12),
    ConversionEdge::new("fbx", "ply", 12),
    ConversionEdge::new("fbx", "glb", 12),
];

#[derive(Debug, Clone, Copy)]
struct Vec3(f32, f32, f32);

#[derive(Debug, Clone, Copy)]
struct Triangle {
    v: [Vec3; 3],
}

impl Triangle {
    fn normal(&self) -> Vec3 {
        let ux = self.v[1].0 - self.v[0].0;
        let uy = self.v[1].1 - self.v[0].1;
        let uz = self.v[1].2 - self.v[0].2;
        let vx = self.v[2].0 - self.v[0].0;
        let vy = self.v[2].1 - self.v[0].1;
        let vz = self.v[2].2 - self.v[0].2;
        let nx = uy * vz - uz * vy;
        let ny = uz * vx - ux * vz;
        let nz = ux * vy - uy * vx;
        let len = (nx * nx + ny * ny + nz * nz).sqrt();
        if len > 1e-8 {
            Vec3(nx / len, ny / len, nz / len)
        } else {
            Vec3(0.0, 0.0, 0.0)
        }
    }
}

pub struct Model3dConverter;

impl Model3dConverter {
    pub fn new() -> Self {
        Self
    }
}

impl Default for Model3dConverter {
    fn default() -> Self {
        Self::new()
    }
}

fn parse_obj(raw: &str) -> Result<Vec<Triangle>, ConversionError> {
    let mut verts: Vec<Vec3> = Vec::new();
    let mut tris: Vec<Triangle> = Vec::new();

    for line in raw.lines() {
        let mut parts = line.split_whitespace();
        match parts.next() {
            Some("v") => {
                let (Some(x), Some(y), Some(z)) = (
                    parts.next().and_then(|s| s.parse::<f32>().ok()),
                    parts.next().and_then(|s| s.parse::<f32>().ok()),
                    parts.next().and_then(|s| s.parse::<f32>().ok()),
                ) else {
                    continue;
                };
                verts.push(Vec3(x, y, z));
            }
            Some("f") => {
                let idxs: Vec<usize> = parts
                    .filter_map(|tok| {
                        let first = tok.split('/').next()?;
                        let raw_i = first.parse::<isize>().ok()?;
                        if raw_i > 0 {
                            Some((raw_i - 1) as usize)
                        } else if raw_i < 0 {
                            verts.len().checked_add_signed(raw_i)
                        } else {
                            None
                        }
                    })
                    .collect();
                // Fan-triangulate quads / n-gons.
                if idxs.len() >= 3 {
                    for i in 1..idxs.len() - 1 {
                        if let (Some(&a), Some(&b), Some(&c)) =
                            (verts.get(idxs[0]), verts.get(idxs[i]), verts.get(idxs[i + 1]))
                        {
                            tris.push(Triangle { v: [a, b, c] });
                        }
                    }
                }
            }
            _ => {}
        }
    }
    Ok(tris)
}

fn parse_stl(bytes: &[u8]) -> Result<Vec<Triangle>, ConversionError> {
    // Check binary STL: 80-byte header + u32 count + count * 50 bytes.
    if bytes.len() >= 84 {
        let count = u32::from_le_bytes([bytes[80], bytes[81], bytes[82], bytes[83]]) as usize;
        if let Some(expected) = 84usize.checked_add(count.saturating_mul(50))
            && expected == bytes.len()
        {
            let mut tris = Vec::with_capacity(count);
            for i in 0..count {
                let off = 84 + i * 50 + 12; // skip normal
                let f = |o: usize| f32::from_le_bytes([bytes[o], bytes[o + 1], bytes[o + 2], bytes[o + 3]]);
                tris.push(Triangle {
                    v: [
                        Vec3(f(off), f(off + 4), f(off + 8)),
                        Vec3(f(off + 12), f(off + 16), f(off + 20)),
                        Vec3(f(off + 24), f(off + 28), f(off + 32)),
                    ],
                });
            }
            return Ok(tris);
        }
    }

    // Fallback: ASCII STL.
    let text = String::from_utf8_lossy(bytes);
    let mut tris = Vec::new();
    let mut cur = Vec::with_capacity(3);
    for line in text.lines() {
        let t = line.trim();
        if let Some(rest) = t.strip_prefix("vertex") {
            let nums: Vec<f32> = rest
                .split_whitespace()
                .filter_map(|s| s.parse::<f32>().ok())
                .collect();
            if nums.len() >= 3 {
                cur.push(Vec3(nums[0], nums[1], nums[2]));
                if cur.len() == 3 {
                    tris.push(Triangle {
                        v: [cur[0], cur[1], cur[2]],
                    });
                    cur.clear();
                }
            }
        }
    }
    Ok(tris)
}

fn parse_ply(raw: &str) -> Result<Vec<Triangle>, ConversionError> {
    let mut lines = raw.lines();
    let mut vert_count = 0usize;
    let mut face_count = 0usize;
    for line in lines.by_ref() {
        let t = line.trim();
        if let Some(n) = t.strip_prefix("element vertex ") {
            vert_count = n.trim().parse().unwrap_or(0);
        } else if let Some(n) = t.strip_prefix("element face ") {
            face_count = n.trim().parse().unwrap_or(0);
        } else if t == "end_header" {
            break;
        }
    }

    let mut verts = Vec::with_capacity(vert_count);
    for _ in 0..vert_count {
        let Some(line) = lines.next() else {
            break;
        };
        let nums: Vec<f32> = line
            .split_whitespace()
            .filter_map(|s| s.parse::<f32>().ok())
            .collect();
        if nums.len() >= 3 {
            verts.push(Vec3(nums[0], nums[1], nums[2]));
        }
    }

    let mut tris = Vec::with_capacity(face_count);
    for _ in 0..face_count {
        let Some(line) = lines.next() else {
            break;
        };
        let nums: Vec<usize> = line
            .split_whitespace()
            .filter_map(|s| s.parse::<usize>().ok())
            .collect();
        if nums.len() >= 4 {
            let n = nums[0].min(nums.len() - 1);
            for i in 1..n.saturating_sub(1) {
                if let (Some(&a), Some(&b), Some(&c)) =
                    (verts.get(nums[1]), verts.get(nums[1 + i]), verts.get(nums[2 + i]))
                {
                    tris.push(Triangle { v: [a, b, c] });
                }
            }
        }
    }
    Ok(tris)
}

fn write_binary_stl(tris: &[Triangle]) -> Vec<u8> {
    let mut out = Vec::with_capacity(84 + tris.len() * 50);
    let mut header = [0u8; 80];
    let tag = b"FileCast binary STL";
    header[..tag.len()].copy_from_slice(tag);
    out.extend_from_slice(&header);
    out.extend_from_slice(&(tris.len() as u32).to_le_bytes());

    for t in tris {
        let n = t.normal();
        for v in [n, t.v[0], t.v[1], t.v[2]] {
            out.extend_from_slice(&v.0.to_le_bytes());
            out.extend_from_slice(&v.1.to_le_bytes());
            out.extend_from_slice(&v.2.to_le_bytes());
        }
        out.extend_from_slice(&0u16.to_le_bytes());
    }
    out
}

fn write_obj(tris: &[Triangle]) -> String {
    let mut out = String::from("# Exported by FileCast\n");
    for t in tris {
        for v in t.v {
            out.push_str(&format!("v {} {} {}\n", v.0, v.1, v.2));
        }
    }
    for i in 0..tris.len() {
        let b = i * 3 + 1;
        out.push_str(&format!("f {} {} {}\n", b, b + 1, b + 2));
    }
    out
}

fn write_ply(tris: &[Triangle]) -> String {
    let mut out = format!(
        "ply\nformat ascii 1.0\nelement vertex {}\nproperty float x\nproperty float y\nproperty float z\nelement face {}\nproperty list uchar int vertex_indices\nend_header\n",
        tris.len() * 3,
        tris.len()
    );
    for t in tris {
        for v in t.v {
            out.push_str(&format!("{} {} {}\n", v.0, v.1, v.2));
        }
    }
    for i in 0..tris.len() {
        let b = i * 3;
        out.push_str(&format!("3 {} {} {}\n", b, b + 1, b + 2));
    }
    out
}

fn read_f32_le(bin: &[u8], off: usize) -> Option<f32> {
    let s = bin.get(off..off + 4)?;
    Some(f32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}

fn parse_gltf_json_and_bin(doc: &Value, bin: &[u8]) -> Result<Vec<Triangle>, ConversionError> {
    let views = doc
        .get("bufferViews")
        .and_then(|v| v.as_array())
        .ok_or_else(|| ConversionError::Failed("glTF missing bufferViews".into()))?;
    let accessors = doc
        .get("accessors")
        .and_then(|v| v.as_array())
        .ok_or_else(|| ConversionError::Failed("glTF missing accessors".into()))?;
    let meshes = doc
        .get("meshes")
        .and_then(|v| v.as_array())
        .ok_or_else(|| ConversionError::Failed("glTF missing meshes".into()))?;

    let mut tris = Vec::new();
    for mesh in meshes {
        let Some(prims) = mesh.get("primitives").and_then(|p| p.as_array()) else {
            continue;
        };
        for prim in prims {
            let Some(pos_idx) = prim
                .pointer("/attributes/POSITION")
                .and_then(|v| v.as_u64())
                .map(|i| i as usize)
            else {
                continue;
            };
            let Some(pos_acc) = accessors.get(pos_idx) else {
                continue;
            };
            let pos_count = pos_acc.get("count").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
            let pos_bv_idx = pos_acc.get("bufferView").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
            let pos_bv = match views.get(pos_bv_idx) {
                Some(bv) => bv,
                None => continue,
            };
            let pos_base = pos_bv.get("byteOffset").and_then(|v| v.as_u64()).unwrap_or(0) as usize
                + pos_acc.get("byteOffset").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
            let stride = pos_bv
                .get("byteStride")
                .and_then(|v| v.as_u64())
                .unwrap_or(12) as usize;

            let mut verts = Vec::with_capacity(pos_count);
            for i in 0..pos_count {
                let off = pos_base + i * stride;
                if let (Some(x), Some(y), Some(z)) = (
                    read_f32_le(bin, off),
                    read_f32_le(bin, off + 4),
                    read_f32_le(bin, off + 8),
                ) {
                    verts.push(Vec3(x, y, z));
                }
            }

            if let Some(idx_acc_i) = prim.get("indices").and_then(|v| v.as_u64()).map(|i| i as usize)
                && let Some(idx_acc) = accessors.get(idx_acc_i)
            {
                let count = idx_acc.get("count").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
                let comp = idx_acc.get("componentType").and_then(|v| v.as_u64()).unwrap_or(5123);
                let bv_idx = idx_acc.get("bufferView").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
                let Some(bv) = views.get(bv_idx) else {
                    continue;
                };
                let base = bv.get("byteOffset").and_then(|v| v.as_u64()).unwrap_or(0) as usize
                    + idx_acc.get("byteOffset").and_then(|v| v.as_u64()).unwrap_or(0) as usize;

                let mut indices = Vec::with_capacity(count);
                for i in 0..count {
                    let val = match comp {
                        5121 => bin.get(base + i).map(|&b| b as usize),
                        5123 => bin
                            .get(base + i * 2..base + i * 2 + 2)
                            .map(|s| u16::from_le_bytes([s[0], s[1]]) as usize),
                        5125 => bin
                            .get(base + i * 4..base + i * 4 + 4)
                            .map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]) as usize),
                        _ => None,
                    };
                    if let Some(v) = val {
                        indices.push(v);
                    }
                }
                for chunk in indices.chunks_exact(3) {
                    if let (Some(&a), Some(&b), Some(&c)) =
                        (verts.get(chunk[0]), verts.get(chunk[1]), verts.get(chunk[2]))
                    {
                        tris.push(Triangle { v: [a, b, c] });
                    }
                }
            } else {
                for chunk in verts.chunks_exact(3) {
                    tris.push(Triangle {
                        v: [chunk[0], chunk[1], chunk[2]],
                    });
                }
            }
        }
    }
    Ok(tris)
}

fn parse_glb(bytes: &[u8]) -> Result<Vec<Triangle>, ConversionError> {
    if bytes.len() < 20 || &bytes[0..4] != b"glTF" {
        return Err(ConversionError::Failed("not a valid GLB file".into()));
    }
    let mut pos = 12usize;
    let mut json_chunk: Option<&[u8]> = None;
    let mut bin_chunk: &[u8] = &[];
    while pos + 8 <= bytes.len() {
        let len = u32::from_le_bytes([bytes[pos], bytes[pos + 1], bytes[pos + 2], bytes[pos + 3]])
            as usize;
        let ctype = &bytes[pos + 4..pos + 8];
        pos += 8;
        let end = (pos + len).min(bytes.len());
        if ctype == b"JSON" {
            json_chunk = Some(&bytes[pos..end]);
        } else if ctype == b"BIN\x00" {
            bin_chunk = &bytes[pos..end];
        }
        pos = end;
    }
    let json_bytes = json_chunk.ok_or_else(|| ConversionError::Failed("GLB missing JSON chunk".into()))?;
    let doc: Value = serde_json::from_slice(json_bytes)
        .map_err(|e| ConversionError::Failed(format!("invalid GLB JSON: {e}")))?;
    parse_gltf_json_and_bin(&doc, bin_chunk)
}

fn parse_gltf(bytes: &[u8], base_path: &std::path::Path) -> Result<Vec<Triangle>, ConversionError> {
    let doc: Value = serde_json::from_slice(bytes)
        .map_err(|e| ConversionError::Failed(format!("invalid glTF JSON: {e}")))?;
    let uri = doc
        .pointer("/buffers/0/uri")
        .and_then(|v| v.as_str())
        .ok_or_else(|| ConversionError::Failed("glTF missing buffer URI".into()))?;
    let bin_path = base_path.parent().unwrap_or_else(|| std::path::Path::new(".")).join(uri);
    let bin = fs::read(&bin_path)
        .map_err(|e| ConversionError::Failed(format!("failed to read glTF buffer {}: {e}", bin_path.display())))?;
    parse_gltf_json_and_bin(&doc, &bin)
}

fn write_glb(tris: &[Triangle]) -> Vec<u8> {
    let mut bin = Vec::with_capacity(tris.len() * 36);
    let (mut min_v, mut max_v) = ([f32::MAX; 3], [f32::MIN; 3]);
    for t in tris {
        for v in t.v {
            let arr = [v.0, v.1, v.2];
            for k in 0..3 {
                min_v[k] = min_v[k].min(arr[k]);
                max_v[k] = max_v[k].max(arr[k]);
            }
            bin.extend_from_slice(&v.0.to_le_bytes());
            bin.extend_from_slice(&v.1.to_le_bytes());
            bin.extend_from_slice(&v.2.to_le_bytes());
        }
    }
    let vert_count = tris.len() * 3;
    let gltf = json!({
        "asset": { "version": "2.0", "generator": "FileCast" },
        "scene": 0,
        "scenes": [{ "nodes": [0] }],
        "nodes": [{ "mesh": 0 }],
        "meshes": [{ "primitives": [{ "attributes": { "POSITION": 0 }, "mode": 4 }] }],
        "buffers": [{ "byteLength": bin.len() }],
        "bufferViews": [{ "buffer": 0, "byteOffset": 0, "byteLength": bin.len(), "target": 34962 }],
        "accessors": [{
            "bufferView": 0,
            "componentType": 5126,
            "count": vert_count,
            "type": "VEC3",
            "min": min_v,
            "max": max_v
        }]
    });
    let mut json_bytes = serde_json::to_vec(&gltf).unwrap();
    while json_bytes.len() % 4 != 0 {
        json_bytes.push(b' ');
    }
    while bin.len() % 4 != 0 {
        bin.push(0);
    }
    let total_len = 12 + 8 + json_bytes.len() + 8 + bin.len();
    let mut out = Vec::with_capacity(total_len);
    out.extend_from_slice(b"glTF");
    out.extend_from_slice(&2u32.to_le_bytes());
    out.extend_from_slice(&(total_len as u32).to_le_bytes());
    out.extend_from_slice(&(json_bytes.len() as u32).to_le_bytes());
    out.extend_from_slice(b"JSON");
    out.extend_from_slice(&json_bytes);
    out.extend_from_slice(&(bin.len() as u32).to_le_bytes());
    out.extend_from_slice(b"BIN\x00");
    out.extend_from_slice(&bin);
    out
}

/// Parses ASCII FBX 7.x `Vertices:` and `PolygonVertexIndex:` blocks into triangles.
fn parse_fbx_ascii(raw: &str) -> Result<Vec<Triangle>, ConversionError> {
    if raw.starts_with("Kaydara FBX Binary") {
        return Err(ConversionError::Failed(
            "binary FBX is not yet supported; export as ASCII FBX or convert to GLB/OBJ".into(),
        ));
    }

    let collect_nums = |start_key: &str| -> Vec<String> {
        let mut out = Vec::new();
        let mut in_block = false;
        let mut collecting = false;
        for line in raw.lines() {
            let t = line.trim();
            if t.starts_with(start_key) {
                in_block = true;
                if t.contains("a:") {
                    collecting = true;
                    if let Some(after) = t.split_once("a:").map(|x| x.1) {
                        out.push(after.to_string());
                    }
                }
                continue;
            }
            if in_block {
                if t.contains('}') {
                    break;
                }
                if let Some(after) = t.strip_prefix("a:") {
                    collecting = true;
                    out.push(after.to_string());
                } else if collecting {
                    out.push(t.to_string());
                }
            }
        }
        out
    };

    let vert_nums: Vec<f32> = collect_nums("Vertices:")
        .join(",")
        .split(|c: char| c == ',' || c.is_whitespace())
        .filter(|s| !s.is_empty())
        .filter_map(|s| s.parse::<f32>().ok())
        .collect();
    let verts: Vec<Vec3> = vert_nums
        .chunks_exact(3)
        .map(|c| Vec3(c[0], c[1], c[2]))
        .collect();

    let idx_nums: Vec<i64> = collect_nums("PolygonVertexIndex:")
        .join(",")
        .split(|c: char| c == ',' || c.is_whitespace())
        .filter(|s| !s.is_empty())
        .filter_map(|s| s.parse::<i64>().ok())
        .collect();

    let mut tris = Vec::new();
    let mut poly: Vec<usize> = Vec::new();
    for raw_i in idx_nums {
        // FBX terminates every polygon with a bitwise-inverted (negative) index: `-(i + 1)`.
        let (idx, end_poly) = if raw_i < 0 {
            ((-raw_i - 1) as usize, true)
        } else {
            (raw_i as usize, false)
        };
        poly.push(idx);
        if end_poly {
            if poly.len() >= 3 {
                for i in 1..poly.len() - 1 {
                    if let (Some(&a), Some(&b), Some(&c)) =
                        (verts.get(poly[0]), verts.get(poly[i]), verts.get(poly[i + 1]))
                    {
                        tris.push(Triangle { v: [a, b, c] });
                    }
                }
            }
            poly.clear();
        }
    }
    Ok(tris)
}

impl Converter for Model3dConverter {
    fn id(&self) -> &'static str {
        "model3d-rs"
    }

    fn description(&self) -> &'static str {
        "Built-in pure-Rust 3D mesh converter (OBJ, STL, PLY, GLB, glTF, ASCII FBX)"
    }

    fn is_available(&self) -> bool {
        true
    }

    fn edges(&self) -> &[ConversionEdge] {
        EDGES
    }

    fn convert(&self, ctx: &ConversionContext<'_>) -> Result<Vec<PathBuf>, ConversionError> {
        let bytes = fs::read(ctx.input)?;
        let tris = match ctx.from {
            "obj" => parse_obj(&String::from_utf8_lossy(&bytes))?,
            "stl" => parse_stl(&bytes)?,
            "ply" => parse_ply(&String::from_utf8_lossy(&bytes))?,
            "glb" => parse_glb(&bytes)?,
            "gltf" => parse_gltf(&bytes, ctx.input)?,
            "fbx" => parse_fbx_ascii(&String::from_utf8_lossy(&bytes))?,
            _ => {
                return Err(ConversionError::Unsupported(format!(
                    "model3d-rs cannot read '{}'",
                    ctx.from
                )));
            }
        };
        if tris.is_empty() {
            return Err(ConversionError::Failed("no triangles found in 3D model".into()));
        }

        match ctx.to {
            "stl" => fs::write(ctx.output, write_binary_stl(&tris))?,
            "obj" => fs::write(ctx.output, write_obj(&tris))?,
            "ply" => fs::write(ctx.output, write_ply(&tris))?,
            "glb" => fs::write(ctx.output, write_glb(&tris))?,
            other => {
                return Err(ConversionError::Unsupported(format!(
                    "model3d-rs cannot write '{other}'"
                )));
            }
        }
        Ok(vec![ctx.output.clone()])
    }
}
