use crate::engine3d::geometry::{Mesh3D, Vertex3D};
use crate::engine3d::math::{Vec2, Vec3};

pub fn load_stl_bytes(bytes: &[u8]) -> Result<Mesh3D, String> {
    if bytes.len() >= 84 {
        let tri_count = u32::from_le_bytes([bytes[80], bytes[81], bytes[82], bytes[83]]) as usize;
        if 84 + tri_count * 50 == bytes.len() {
            return parse_stl_binary(bytes, tri_count);
        }
    }
    let text = std::str::from_utf8(bytes).map_err(|_| "invalid STL data".to_string())?;
    parse_stl_ascii(text)
}

fn parse_stl_binary(bytes: &[u8], tri_count: usize) -> Result<Mesh3D, String> {
    let mut vertices = Vec::with_capacity(tri_count * 3);
    let mut indices = Vec::with_capacity(tri_count * 3);
    let read_f32 = |off: usize| -> f32 {
        f32::from_le_bytes([bytes[off], bytes[off + 1], bytes[off + 2], bytes[off + 3]])
    };
    for i in 0..tri_count {
        let off = 84 + i * 50;
        let nx = read_f32(off);
        let ny = read_f32(off + 4);
        let nz = read_f32(off + 8);
        let n = Vec3::new(nx, ny, nz);
        let p0 = Vec3::new(read_f32(off + 12), read_f32(off + 16), read_f32(off + 20));
        let p1 = Vec3::new(read_f32(off + 24), read_f32(off + 28), read_f32(off + 32));
        let p2 = Vec3::new(read_f32(off + 36), read_f32(off + 40), read_f32(off + 44));
        let norm = if n.length_sq() > 1e-6 {
            n.normalize()
        } else {
            (p1 - p0).cross(p2 - p0).normalize_or(Vec3::Y)
        };
        let base = vertices.len() as u32;
        vertices.push(Vertex3D::new(p0, norm, Vec2::ZERO));
        vertices.push(Vertex3D::new(p1, norm, Vec2::ZERO));
        vertices.push(Vertex3D::new(p2, norm, Vec2::ZERO));
        indices.extend_from_slice(&[base, base + 1, base + 2]);
    }
    Ok(Mesh3D::from_raw(vertices, indices))
}

fn parse_stl_ascii(text: &str) -> Result<Mesh3D, String> {
    let mut vertices = Vec::new();
    let mut indices = Vec::new();
    let mut cur_norm = Vec3::Y;
    let mut tri_pts = Vec::with_capacity(3);
    for raw in text.lines() {
        let line = raw.trim();
        if let Some(rest) = line.strip_prefix("facet normal") {
            let mut it = rest.split_whitespace();
            let x = it.next().and_then(|s| s.parse().ok()).unwrap_or(0.0);
            let y = it.next().and_then(|s| s.parse().ok()).unwrap_or(1.0);
            let z = it.next().and_then(|s| s.parse().ok()).unwrap_or(0.0);
            cur_norm = Vec3::new(x, y, z).normalize_or(Vec3::Y);
            tri_pts.clear();
        } else if let Some(rest) = line.strip_prefix("vertex") {
            let mut it = rest.split_whitespace();
            let x = it.next().and_then(|s| s.parse().ok()).unwrap_or(0.0);
            let y = it.next().and_then(|s| s.parse().ok()).unwrap_or(0.0);
            let z = it.next().and_then(|s| s.parse().ok()).unwrap_or(0.0);
            tri_pts.push(Vec3::new(x, y, z));
            if tri_pts.len() == 3 {
                let base = vertices.len() as u32;
                let n = if cur_norm.length_sq() > 1e-6 {
                    cur_norm
                } else {
                    (tri_pts[1] - tri_pts[0])
                        .cross(tri_pts[2] - tri_pts[0])
                        .normalize_or(Vec3::Y)
                };
                for &p in &tri_pts {
                    vertices.push(Vertex3D::new(p, n, Vec2::ZERO));
                }
                indices.extend_from_slice(&[base, base + 1, base + 2]);
                tri_pts.clear();
            }
        }
    }
    Ok(Mesh3D::from_raw(vertices, indices))
}

pub fn load_ply_bytes(bytes: &[u8]) -> Result<Mesh3D, String> {
    let text = std::str::from_utf8(bytes).map_err(|_| "only ASCII PLY supported".to_string())?;
    let mut lines = text.lines();
    let mut vert_count = 0usize;
    let mut face_count = 0usize;
    let mut in_vertex = false;
    let mut vert_props = Vec::new();
    for line in lines.by_ref() {
        let l = line.trim();
        if l == "end_header" {
            break;
        }
        let parts: Vec<&str> = l.split_whitespace().collect();
        if parts.first() == Some(&"element") && parts.len() >= 3 {
            in_vertex = parts[1] == "vertex";
            if parts[1] == "vertex" {
                vert_count = parts[2].parse().unwrap_or(0);
            } else if parts[1] == "face" {
                face_count = parts[2].parse().unwrap_or(0);
            }
        } else if in_vertex && parts.first() == Some(&"property") && parts.len() >= 3 {
            vert_props.push(parts[2].to_string());
        }
    }
    let px = vert_props.iter().position(|p| p == "x").unwrap_or(0);
    let py = vert_props.iter().position(|p| p == "y").unwrap_or(1);
    let pz = vert_props.iter().position(|p| p == "z").unwrap_or(2);
    let nx_i = vert_props.iter().position(|p| p == "nx");
    let ny_i = vert_props.iter().position(|p| p == "ny");
    let nz_i = vert_props.iter().position(|p| p == "nz");

    let mut vertices = Vec::with_capacity(vert_count);
    for _ in 0..vert_count {
        let Some(line) = lines.next() else { break };
        let vals: Vec<f32> = line
            .split_whitespace()
            .filter_map(|s| s.parse().ok())
            .collect();
        let pos = Vec3::new(
            vals.get(px).copied().unwrap_or(0.0),
            vals.get(py).copied().unwrap_or(0.0),
            vals.get(pz).copied().unwrap_or(0.0),
        );
        let norm = match (nx_i, ny_i, nz_i) {
            (Some(a), Some(b), Some(c)) => Vec3::new(
                vals.get(a).copied().unwrap_or(0.0),
                vals.get(b).copied().unwrap_or(1.0),
                vals.get(c).copied().unwrap_or(0.0),
            ),
            _ => Vec3::ZERO,
        };
        vertices.push(Vertex3D::new(pos, norm, Vec2::ZERO));
    }

    let mut indices = Vec::with_capacity(face_count * 3);
    for _ in 0..face_count {
        let Some(line) = lines.next() else { break };
        let vals: Vec<u32> = line
            .split_whitespace()
            .filter_map(|s| s.parse().ok())
            .collect();
        if vals.len() >= 4 {
            let n = vals[0] as usize;
            for i in 1..n.saturating_sub(1) {
                if 1 + i + 1 < vals.len() {
                    indices.push(vals[1]);
                    indices.push(vals[1 + i]);
                    indices.push(vals[1 + i + 1]);
                }
            }
        }
    }
    let mut mesh = Mesh3D::from_raw(vertices, indices);
    if nx_i.is_none() {
        mesh.recompute_normals();
        mesh.recompute_tangents();
    }
    Ok(mesh)
}
