use super::mesh::{Mesh3D, Vertex3D};
use crate::engine3d::math::{Vec2, Vec3};
use hashbrown::HashMap;

const CUBE_CORNERS: [[usize; 3]; 8] = [
    [0, 0, 0],
    [1, 0, 0],
    [1, 1, 0],
    [0, 1, 0],
    [0, 0, 1],
    [1, 0, 1],
    [1, 1, 1],
    [0, 1, 1],
];

const TET_SPLITS: [[usize; 4]; 6] = [
    [0, 5, 1, 6],
    [0, 1, 2, 6],
    [0, 2, 3, 6],
    [0, 3, 7, 6],
    [0, 7, 4, 6],
    [0, 4, 5, 6],
];

pub fn marching_cubes_extract(
    field: &[f32],
    dims: [usize; 3],
    origin: Vec3,
    voxel_size: f32,
    iso: f32,
) -> Mesh3D {
    let [nx, ny, nz] = dims;
    if nx < 2 || ny < 2 || nz < 2 {
        return Mesh3D::default();
    }
    let idx = |x: usize, y: usize, z: usize| (z * ny + y) * nx + x;
    let inv_q = 1.0 / (voxel_size * 0.05).max(1e-5);

    let mut positions: Vec<Vec3> = Vec::new();
    let mut welded: HashMap<(i32, i32, i32), u32> = HashMap::new();
    let mut indices: Vec<u32> = Vec::new();

    let mut add_vert = |p: Vec3| -> u32 {
        let key = (
            (p.x * inv_q).round() as i32,
            (p.y * inv_q).round() as i32,
            (p.z * inv_q).round() as i32,
        );
        if let Some(&id) = welded.get(&key) {
            return id;
        }
        let id = positions.len() as u32;
        positions.push(p);
        welded.insert(key, id);
        id
    };

    let sample_grad = |x: usize, y: usize, z: usize| -> Vec3 {
        let xm = x.saturating_sub(1);
        let xp = (x + 1).min(nx - 1);
        let ym = y.saturating_sub(1);
        let yp = (y + 1).min(ny - 1);
        let zm = z.saturating_sub(1);
        let zp = (z + 1).min(nz - 1);
        Vec3::new(
            field[idx(xm, y, z)] - field[idx(xp, y, z)],
            field[idx(x, ym, z)] - field[idx(x, yp, z)],
            field[idx(x, y, zm)] - field[idx(x, y, zp)],
        )
        .normalize_or(Vec3::Y)
    };

    for z in 0..(nz - 1) {
        for y in 0..(ny - 1) {
            for x in 0..(nx - 1) {
                let mut pos = [Vec3::ZERO; 8];
                let mut val = [0.0f32; 8];
                let mut grad = [Vec3::Y; 8];
                let mut any_in = false;
                let mut any_out = false;
                for c in 0..8 {
                    let cx = x + CUBE_CORNERS[c][0];
                    let cy = y + CUBE_CORNERS[c][1];
                    let cz = z + CUBE_CORNERS[c][2];
                    let v = field[idx(cx, cy, cz)] - iso;
                    val[c] = v;
                    if v >= 0.0 {
                        any_in = true;
                    } else {
                        any_out = true;
                    }
                    pos[c] = origin + Vec3::new(cx as f32, cy as f32, cz as f32) * voxel_size;
                }
                if !any_in || !any_out {
                    continue;
                }
                for c in 0..8 {
                    let cx = x + CUBE_CORNERS[c][0];
                    let cy = y + CUBE_CORNERS[c][1];
                    let cz = z + CUBE_CORNERS[c][2];
                    grad[c] = sample_grad(cx, cy, cz);
                }

                for tet in TET_SPLITS {
                    let mut inside = [0usize; 4];
                    let mut outside = [0usize; 4];
                    let mut ni = 0;
                    let mut no = 0;
                    for &c in &tet {
                        if val[c] >= 0.0 {
                            inside[ni] = c;
                            ni += 1;
                        } else {
                            outside[no] = c;
                            no += 1;
                        }
                    }
                    let interp = |a: usize, b: usize| -> (Vec3, Vec3) {
                        let denom = val[b] - val[a];
                        let t = if denom.abs() > 1e-8 {
                            (-val[a] / denom).clamp(0.0, 1.0)
                        } else {
                            0.5
                        };
                        (
                            pos[a].lerp(pos[b], t),
                            grad[a].lerp(grad[b], t).normalize_or(Vec3::Y),
                        )
                    };
                    let mut push_tri = |p0: (Vec3, Vec3), p1: (Vec3, Vec3), p2: (Vec3, Vec3)| {
                        let i0 = add_vert(p0.0);
                        let i1 = add_vert(p1.0);
                        let i2 = add_vert(p2.0);
                        if i0 == i1 || i1 == i2 || i2 == i0 {
                            return;
                        }
                        let gn = (p1.0 - p0.0).cross(p2.0 - p0.0);
                        let avg = p0.1 + p1.1 + p2.1;
                        if gn.dot(avg) >= 0.0 {
                            indices.extend_from_slice(&[i0, i1, i2]);
                        } else {
                            indices.extend_from_slice(&[i0, i2, i1]);
                        }
                    };

                    match (ni, no) {
                        (1, 3) => {
                            let a = inside[0];
                            push_tri(
                                interp(a, outside[0]),
                                interp(a, outside[1]),
                                interp(a, outside[2]),
                            );
                        }
                        (3, 1) => {
                            let b = outside[0];
                            push_tri(
                                interp(inside[0], b),
                                interp(inside[2], b),
                                interp(inside[1], b),
                            );
                        }
                        (2, 2) => {
                            let p00 = interp(inside[0], outside[0]);
                            let p01 = interp(inside[0], outside[1]);
                            let p10 = interp(inside[1], outside[0]);
                            let p11 = interp(inside[1], outside[1]);
                            push_tri(p00, p01, p11);
                            push_tri(p00, p11, p10);
                        }
                        _ => {}
                    }
                }
            }
        }
    }

    if positions.is_empty() || indices.is_empty() {
        return Mesh3D::default();
    }

    let vcount = positions.len();
    let mut sum = vec![Vec3::ZERO; vcount];
    let mut cnt = vec![0u32; vcount];
    for &factor in &[0.45f32, -0.42, 0.40, -0.37, 0.32] {
        sum.fill(Vec3::ZERO);
        cnt.fill(0);
        for tri in indices.chunks_exact(3) {
            let (a, b, c) = (tri[0] as usize, tri[1] as usize, tri[2] as usize);
            let pa = positions[a];
            let pb = positions[b];
            let pc = positions[c];
            sum[a] += pb + pc;
            cnt[a] += 2;
            sum[b] += pa + pc;
            cnt[b] += 2;
            sum[c] += pa + pb;
            cnt[c] += 2;
        }
        for i in 0..vcount {
            if cnt[i] > 0 {
                let avg = sum[i] / cnt[i] as f32;
                positions[i] = positions[i] + (avg - positions[i]) * factor;
            }
        }
    }

    let vertices = positions
        .into_iter()
        .map(|p| Vertex3D::new(p, Vec3::Y, Vec2::new(p.x, p.z)))
        .collect();
    let mut mesh = Mesh3D::from_raw(vertices, indices);
    mesh.recompute_normals();
    mesh.recompute_tangents();
    mesh
}
