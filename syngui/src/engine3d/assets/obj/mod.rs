use crate::engine3d::geometry::{Mesh3D, Vertex3D};
use crate::engine3d::materials::{Material3D, OpticalMaterial};
use crate::engine3d::math::{Vec2, Vec3};
use hashbrown::HashMap;

pub struct ObjScene {
    pub meshes: Vec<(String, Option<String>, Mesh3D)>,
    pub materials: HashMap<String, Material3D>,
}

pub fn load_obj_str(obj_text: &str, mtl_text: Option<&str>) -> ObjScene {
    let materials = mtl_text.map(parse_mtl).unwrap_or_default();
    let mut positions = Vec::new();
    let mut normals = Vec::new();
    let mut uvs = Vec::new();

    let mut cur_name = String::from("default");
    let mut cur_mtl: Option<String> = None;
    let mut cur_verts: Vec<Vertex3D> = Vec::new();
    let mut cur_indices: Vec<u32> = Vec::new();
    let mut vert_map: HashMap<(usize, usize, usize), u32> = HashMap::new();
    let mut meshes = Vec::new();

    let flush = |meshes: &mut Vec<(String, Option<String>, Mesh3D)>,
                 name: &str,
                 mtl: &Option<String>,
                 verts: &mut Vec<Vertex3D>,
                 indices: &mut Vec<u32>,
                 vmap: &mut HashMap<(usize, usize, usize), u32>| {
        if !indices.is_empty() {
            let mut m = Mesh3D::from_raw(std::mem::take(verts), std::mem::take(indices));
            if m.vertices.iter().all(|v| v.norm().length_sq() < 1e-6) {
                m.recompute_normals();
                m.recompute_tangents();
            }
            meshes.push((name.to_string(), mtl.clone(), m));
            vmap.clear();
        }
    };

    for raw_line in obj_text.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut parts = line.split_whitespace();
        let Some(tag) = parts.next() else { continue };
        match tag {
            "v" => {
                let x = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0.0);
                let y = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0.0);
                let z = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0.0);
                positions.push(Vec3::new(x, y, z));
            }
            "vn" => {
                let x = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0.0);
                let y = parts.next().and_then(|s| s.parse().ok()).unwrap_or(1.0);
                let z = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0.0);
                normals.push(Vec3::new(x, y, z).normalize_or(Vec3::Y));
            }
            "vt" => {
                let u = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0.0);
                let v = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0.0);
                uvs.push(Vec2::new(u, v));
            }
            "o" | "g" => {
                flush(&mut meshes, &cur_name, &cur_mtl, &mut cur_verts, &mut cur_indices, &mut vert_map);
                cur_name = parts.collect::<Vec<_>>().join(" ");
                if cur_name.is_empty() {
                    cur_name = "object".to_string();
                }
            }
            "usemtl" => {
                flush(&mut meshes, &cur_name, &cur_mtl, &mut cur_verts, &mut cur_indices, &mut vert_map);
                cur_mtl = parts.next().map(|s| s.to_string());
            }
            "f" => {
                let mut poly = Vec::new();
                for tok in parts {
                    let mut segs = tok.split('/');
                    let pi = parse_obj_idx(segs.next().unwrap_or(""), positions.len());
                    let ti = parse_obj_idx(segs.next().unwrap_or(""), uvs.len());
                    let ni = parse_obj_idx(segs.next().unwrap_or(""), normals.len());
                    let Some(pi) = pi else { continue };
                    let key = (pi, ti.unwrap_or(usize::MAX), ni.unwrap_or(usize::MAX));
                    let idx = *vert_map.entry(key).or_insert_with(|| {
                        let id = cur_verts.len() as u32;
                        let pos = positions[pi];
                        let uv = ti.and_then(|i| uvs.get(i).copied()).unwrap_or(Vec2::ZERO);
                        let norm = ni.and_then(|i| normals.get(i).copied()).unwrap_or(Vec3::ZERO);
                        cur_verts.push(Vertex3D::new(pos, norm, uv));
                        id
                    });
                    poly.push(idx);
                }
                for i in 1..poly.len().saturating_sub(1) {
                    cur_indices.push(poly[0]);
                    cur_indices.push(poly[i]);
                    cur_indices.push(poly[i + 1]);
                }
            }
            _ => {}
        }
    }
    flush(&mut meshes, &cur_name, &cur_mtl, &mut cur_verts, &mut cur_indices, &mut vert_map);

    ObjScene { meshes, materials }
}

fn parse_obj_idx(s: &str, len: usize) -> Option<usize> {
    if s.is_empty() || len == 0 {
        return None;
    }
    let v: isize = s.parse().ok()?;
    let idx = if v > 0 {
        (v - 1) as usize
    } else if v < 0 {
        len.checked_sub((-v) as usize)?
    } else {
        return None;
    };
    (idx < len).then_some(idx)
}

fn parse_mtl(text: &str) -> HashMap<String, Material3D> {
    let mut out = HashMap::new();
    let mut name: Option<String> = None;
    let mut opt = OpticalMaterial::default();

    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut parts = line.split_whitespace();
        let Some(tag) = parts.next() else { continue };
        match tag {
            "newmtl" => {
                if let Some(n) = name.take() {
                    out.insert(
                        n,
                        Material3D {
                            optical: opt,
                            ..Default::default()
                        },
                    );
                }
                name = parts.next().map(|s| s.to_string());
                opt = OpticalMaterial::default();
            }
            "Kd" => {
                let r = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0.8);
                let g = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0.8);
                let b = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0.8);
                opt.base_color = Vec3::new(r, g, b);
            }
            "Ke" => {
                let r: f32 = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0.0);
                let g: f32 = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0.0);
                let b: f32 = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0.0);
                let max_c = r.max(g).max(b);
                if max_c > 1e-4 {
                    opt.emission_color = Vec3::new(r / max_c, g / max_c, b / max_c);
                    opt.emission_strength = max_c;
                }
            }
            "Ns" => {
                let ns: f32 = parts.next().and_then(|s| s.parse().ok()).unwrap_or(50.0);
                opt.roughness = (2.0 / (ns + 2.0)).sqrt().clamp(0.02, 1.0);
            }
            "Pr" => {
                opt.roughness = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0.5);
            }
            "Pm" => {
                opt.metallic = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0.0);
            }
            "Ni" => {
                opt.ior = parts.next().and_then(|s| s.parse().ok()).unwrap_or(1.5);
            }
            "d" => {
                let d: f32 = parts.next().and_then(|s| s.parse().ok()).unwrap_or(1.0);
                opt.transmission = (1.0 - d).clamp(0.0, 1.0);
            }
            "Tr" => {
                let tr: f32 = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0.0);
                opt.transmission = tr.clamp(0.0, 1.0);
            }
            _ => {}
        }
    }
    if let Some(n) = name {
        out.insert(
            n,
            Material3D {
                optical: opt,
                ..Default::default()
            },
        );
    }
    out
}
