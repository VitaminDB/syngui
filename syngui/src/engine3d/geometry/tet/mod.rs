use super::hull::convex_hull_3d;
use super::mesh::{Mesh3D, Vertex3D};
use crate::engine3d::math::{DVec3, Vec2, Vec3};

#[derive(Clone, Debug)]
pub struct TetMesh {
    pub positions: Vec<Vec3>,
    pub rest_positions: Vec<Vec3>,
    pub tets: Vec<[u32; 4]>,
    pub surface_tris: Vec<[u32; 3]>,
}

impl TetMesh {
    pub fn box_grid(half_extents: Vec3, nx: u32, ny: u32, nz: u32) -> Self {
        let nx = nx.max(1);
        let ny = ny.max(1);
        let nz = nz.max(1);
        let mut positions = Vec::new();
        for iz in 0..=nz {
            let fz = iz as f32 / nz as f32 * 2.0 - 1.0;
            for iy in 0..=ny {
                let fy = iy as f32 / ny as f32 * 2.0 - 1.0;
                for ix in 0..=nx {
                    let fx = ix as f32 / nx as f32 * 2.0 - 1.0;
                    positions.push(Vec3::new(
                        fx * half_extents.x,
                        fy * half_extents.y,
                        fz * half_extents.z,
                    ));
                }
            }
        }
        let idx = |x: u32, y: u32, z: u32| -> u32 { (z * (ny + 1) + y) * (nx + 1) + x };
        let mut tets = Vec::new();
        let mut surface_tris = Vec::new();
        for z in 0..nz {
            for y in 0..ny {
                for x in 0..nx {
                    let v000 = idx(x, y, z);
                    let v100 = idx(x + 1, y, z);
                    let v010 = idx(x, y + 1, z);
                    let v110 = idx(x + 1, y + 1, z);
                    let v001 = idx(x, y, z + 1);
                    let v101 = idx(x + 1, y, z + 1);
                    let v011 = idx(x, y + 1, z + 1);
                    let v111 = idx(x + 1, y + 1, z + 1);
                    if (x + y + z) % 2 == 0 {
                        tets.push([v000, v100, v110, v101]);
                        tets.push([v000, v110, v010, v011]);
                        tets.push([v000, v011, v001, v101]);
                        tets.push([v110, v111, v011, v101]);
                        tets.push([v000, v110, v011, v101]);
                    } else {
                        tets.push([v100, v110, v010, v111]);
                        tets.push([v000, v100, v010, v001]);
                        tets.push([v100, v101, v001, v111]);
                        tets.push([v010, v001, v011, v111]);
                        tets.push([v100, v010, v001, v111]);
                    }
                    if z == 0 {
                        surface_tris.push([v000, v010, v110]);
                        surface_tris.push([v000, v110, v100]);
                    }
                    if z + 1 == nz {
                        surface_tris.push([v001, v111, v011]);
                        surface_tris.push([v001, v101, v111]);
                    }
                    if y == 0 {
                        surface_tris.push([v000, v100, v101]);
                        surface_tris.push([v000, v101, v001]);
                    }
                    if y + 1 == ny {
                        surface_tris.push([v010, v011, v111]);
                        surface_tris.push([v010, v111, v110]);
                    }
                    if x == 0 {
                        surface_tris.push([v000, v001, v011]);
                        surface_tris.push([v000, v011, v010]);
                    }
                    if x + 1 == nx {
                        surface_tris.push([v100, v110, v111]);
                        surface_tris.push([v100, v111, v101]);
                    }
                }
            }
        }
        let rest_positions = positions.clone();
        Self {
            positions,
            rest_positions,
            tets,
            surface_tris,
        }
    }

    pub fn to_surface_mesh(&self) -> Mesh3D {
        let vertices = self
            .positions
            .iter()
            .map(|&p| Vertex3D::new(p, Vec3::Y, Vec2::ZERO))
            .collect();
        let indices = self.surface_tris.iter().flat_map(|t| *t).collect();
        let mut m = Mesh3D::from_raw(vertices, indices);
        m.recompute_normals();
        m.recompute_tangents();
        m
    }
}

pub fn voronoi_fracture(half_extents: DVec3, seeds: &[DVec3]) -> Vec<(DVec3, Mesh3D)> {
    let mut fragments = Vec::new();
    let sample_n = 7;
    let mut cell_points: Vec<Vec<DVec3>> = vec![Vec::new(); seeds.len()];

    for iz in 0..=sample_n {
        let fz = iz as f64 / sample_n as f64 * 2.0 - 1.0;
        for iy in 0..=sample_n {
            let fy = iy as f64 / sample_n as f64 * 2.0 - 1.0;
            for ix in 0..=sample_n {
                let fx = ix as f64 / sample_n as f64 * 2.0 - 1.0;
                let p = DVec3::new(
                    fx * half_extents.x,
                    fy * half_extents.y,
                    fz * half_extents.z,
                );
                let mut best_i = 0;
                let mut best_d = f64::INFINITY;
                for (si, &s) in seeds.iter().enumerate() {
                    let d = (p - s).length_sq();
                    if d < best_d {
                        best_d = d;
                        best_i = si;
                    }
                }
                cell_points[best_i].push(p);
            }
        }
    }

    for pts in cell_points {
        if pts.len() < 4 {
            continue;
        }
        let mut center = DVec3::ZERO;
        for &p in &pts {
            center += p;
        }
        center /= pts.len() as f64;
        let local_pts: Vec<DVec3> = pts.into_iter().map(|p| p - center).collect();
        let hull = convex_hull_3d(&local_pts);
        if hull.faces.is_empty() {
            continue;
        }
        let mut vertices = Vec::with_capacity(hull.faces.len() * 3);
        let mut indices = Vec::with_capacity(hull.faces.len() * 3);
        for (fi, &[a, b, c]) in hull.faces.iter().enumerate() {
            let n = hull.normals[fi].as_vec3();
            let base = vertices.len() as u32;
            for idx in [a, b, c] {
                let p = hull.vertices[idx as usize].as_vec3();
                vertices.push(Vertex3D::new(p, n, Vec2::new(p.x, p.y)));
            }
            indices.extend_from_slice(&[base, base + 1, base + 2]);
        }
        fragments.push((center, Mesh3D::from_raw(vertices, indices)));
    }
    fragments
}
