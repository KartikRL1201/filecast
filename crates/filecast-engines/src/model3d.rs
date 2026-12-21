use filecast_core::job::{ConversionContext, ConversionError, Converter};
use filecast_core::planner::ConversionEdge;
use std::fs;
use std::path::PathBuf;

const EDGES: &[ConversionEdge] = &[
    ConversionEdge::new("obj", "stl", 10),
    ConversionEdge::new("obj", "ply", 10),
    ConversionEdge::new("stl", "obj", 10),
    ConversionEdge::new("stl", "ply", 10),
    ConversionEdge::new("ply", "obj", 10),
    ConversionEdge::new("ply", "stl", 10),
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

impl Converter for Model3dConverter {
    fn id(&self) -> &'static str {
        "model3d-rs"
    }

    fn description(&self) -> &'static str {
        "Built-in pure-Rust 3D mesh converter (OBJ, STL ASCII/binary, PLY)"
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
            other => {
                return Err(ConversionError::Unsupported(format!(
                    "model3d-rs cannot write '{other}'"
                )));
            }
        }
        Ok(vec![ctx.output.clone()])
    }
}
