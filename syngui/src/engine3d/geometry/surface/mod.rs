use super::mesh::{Mesh3D, Vertex3D};
use crate::engine3d::math::{Vec2, Vec3};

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
    let mut vertices = Vec::new();
    let mut indices = Vec::new();
    if nx < 2 || ny < 2 || nz < 2 {
        return Mesh3D::default();
    }
    let idx = |x: usize, y: usize, z: usize| (z * ny + y) * nx + x;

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
                    pos[c] = origin
                        + Vec3::new(cx as f32, cy as f32, cz as f32) * voxel_size;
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
                        (pos[a].lerp(pos[b], t), grad[a].lerp(grad[b], t).normalize_or(Vec3::Y))
                    };
                    let mut push_tri = |p0: (Vec3, Vec3), p1: (Vec3, Vec3), p2: (Vec3, Vec3)| {
                        let base = vertices.len() as u32;
                        let gn = (p1.0 - p0.0).cross(p2.0 - p0.0);
                        let avg = p0.1 + p1.1 + p2.1;
                        if gn.dot(avg) >= 0.0 {
                            vertices.push(Vertex3D::new(p0.0, p0.1, Vec2::ZERO));
                            vertices.push(Vertex3D::new(p1.0, p1.1, Vec2::ZERO));
                            vertices.push(Vertex3D::new(p2.0, p2.1, Vec2::ZERO));
                        } else {
                            vertices.push(Vertex3D::new(p0.0, p0.1, Vec2::ZERO));
                            vertices.push(Vertex3D::new(p2.0, p2.1, Vec2::ZERO));
                            vertices.push(Vertex3D::new(p1.0, p1.1, Vec2::ZERO));
                        }
                        indices.extend_from_slice(&[base, base + 1, base + 2]);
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

    Mesh3D::from_raw(vertices, indices)
}
