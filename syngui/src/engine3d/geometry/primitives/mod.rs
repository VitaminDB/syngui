use super::mesh::{Mesh3D, Vertex3D};
use crate::engine3d::math::{Vec2, Vec3};
use hashbrown::HashMap;
use std::f32::consts::{PI, TAU};

pub fn box_mesh(half_extents: Vec3) -> Mesh3D {
    let hx = half_extents.x;
    let hy = half_extents.y;
    let hz = half_extents.z;
    let faces: [([Vec3; 4], Vec3); 6] = [
        (
            [
                Vec3::new(-hx, -hy, hz),
                Vec3::new(hx, -hy, hz),
                Vec3::new(hx, hy, hz),
                Vec3::new(-hx, hy, hz),
            ],
            Vec3::Z,
        ),
        (
            [
                Vec3::new(hx, -hy, -hz),
                Vec3::new(-hx, -hy, -hz),
                Vec3::new(-hx, hy, -hz),
                Vec3::new(hx, hy, -hz),
            ],
            -Vec3::Z,
        ),
        (
            [
                Vec3::new(hx, -hy, hz),
                Vec3::new(hx, -hy, -hz),
                Vec3::new(hx, hy, -hz),
                Vec3::new(hx, hy, hz),
            ],
            Vec3::X,
        ),
        (
            [
                Vec3::new(-hx, -hy, -hz),
                Vec3::new(-hx, -hy, hz),
                Vec3::new(-hx, hy, hz),
                Vec3::new(-hx, hy, -hz),
            ],
            -Vec3::X,
        ),
        (
            [
                Vec3::new(-hx, hy, hz),
                Vec3::new(hx, hy, hz),
                Vec3::new(hx, hy, -hz),
                Vec3::new(-hx, hy, -hz),
            ],
            Vec3::Y,
        ),
        (
            [
                Vec3::new(-hx, -hy, -hz),
                Vec3::new(hx, -hy, -hz),
                Vec3::new(hx, -hy, hz),
                Vec3::new(-hx, -hy, hz),
            ],
            -Vec3::Y,
        ),
    ];
    let uvs = [
        Vec2::new(0.0, 0.0),
        Vec2::new(1.0, 0.0),
        Vec2::new(1.0, 1.0),
        Vec2::new(0.0, 1.0),
    ];
    let mut vertices = Vec::with_capacity(24);
    let mut indices = Vec::with_capacity(36);
    for (pts, n) in faces {
        let base = vertices.len() as u32;
        for i in 0..4 {
            vertices.push(Vertex3D::new(pts[i], n, uvs[i]));
        }
        indices.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
    }
    Mesh3D::from_raw(vertices, indices)
}

pub fn uv_sphere(radius: f32, stacks: u32, slices: u32) -> Mesh3D {
    let stacks = stacks.max(3);
    let slices = slices.max(4);
    let mut vertices = Vec::new();
    let mut indices = Vec::new();
    for i in 0..=stacks {
        let v = i as f32 / stacks as f32;
        let phi = v * PI;
        let (sp, cp) = phi.sin_cos();
        for j in 0..=slices {
            let u = j as f32 / slices as f32;
            let theta = u * TAU;
            let (st, ct) = theta.sin_cos();
            let n = Vec3::new(sp * ct, cp, sp * st);
            vertices.push(Vertex3D::new(n * radius, n, Vec2::new(u, v)));
        }
    }
    let stride = slices + 1;
    for i in 0..stacks {
        for j in 0..slices {
            let a = i * stride + j;
            let b = a + stride;
            indices.extend_from_slice(&[a, a + 1, b, a + 1, b + 1, b]);
        }
    }
    Mesh3D::from_raw(vertices, indices)
}

pub fn icosphere(radius: f32, subdivisions: u32) -> Mesh3D {
    let t = (1.0 + 5.0f32.sqrt()) * 0.5;
    let mut verts: Vec<Vec3> = vec![
        Vec3::new(-1.0, t, 0.0),
        Vec3::new(1.0, t, 0.0),
        Vec3::new(-1.0, -t, 0.0),
        Vec3::new(1.0, -t, 0.0),
        Vec3::new(0.0, -1.0, t),
        Vec3::new(0.0, 1.0, t),
        Vec3::new(0.0, -1.0, -t),
        Vec3::new(0.0, 1.0, -t),
        Vec3::new(t, 0.0, -1.0),
        Vec3::new(t, 0.0, 1.0),
        Vec3::new(-t, 0.0, -1.0),
        Vec3::new(-t, 0.0, 1.0),
    ]
    .into_iter()
    .map(|v| v.normalize())
    .collect();

    let mut tris: Vec<[u32; 3]> = vec![
        [0, 11, 5], [0, 5, 1], [0, 1, 7], [0, 7, 10], [0, 10, 11],
        [1, 5, 9], [5, 11, 4], [11, 10, 2], [10, 7, 6], [7, 1, 8],
        [3, 9, 4], [3, 4, 2], [3, 2, 6], [3, 6, 8], [3, 8, 9],
        [4, 9, 5], [2, 4, 11], [6, 2, 10], [8, 6, 7], [9, 8, 1],
    ];

    for _ in 0..subdivisions.min(5) {
        let mut mid_cache: HashMap<(u32, u32), u32> = HashMap::new();
        let mut next = Vec::with_capacity(tris.len() * 4);
        let mut midpoint = |a: u32, b: u32, verts: &mut Vec<Vec3>| -> u32 {
            let key = if a < b { (a, b) } else { (b, a) };
            if let Some(&idx) = mid_cache.get(&key) {
                return idx;
            }
            let p = (verts[a as usize] + verts[b as usize]).normalize();
            let idx = verts.len() as u32;
            verts.push(p);
            mid_cache.insert(key, idx);
            idx
        };
        for [a, b, c] in tris {
            let ab = midpoint(a, b, &mut verts);
            let bc = midpoint(b, c, &mut verts);
            let ca = midpoint(c, a, &mut verts);
            next.push([a, ab, ca]);
            next.push([b, bc, ab]);
            next.push([c, ca, bc]);
            next.push([ab, bc, ca]);
        }
        tris = next;
    }

    let vertices = verts
        .into_iter()
        .map(|n| {
            let u = 0.5 + n.z.atan2(n.x) / TAU;
            let v = 0.5 - n.y.clamp(-1.0, 1.0).asin() / PI;
            Vertex3D::new(n * radius, n, Vec2::new(u, v))
        })
        .collect();
    let indices = tris.into_iter().flat_map(|t| t).collect();
    Mesh3D::from_raw(vertices, indices)
}

pub fn cylinder(radius: f32, height: f32, segments: u32) -> Mesh3D {
    let seg = segments.max(6);
    let half_h = height * 0.5;
    let mut vertices = Vec::new();
    let mut indices = Vec::new();
    for i in 0..=seg {
        let u = i as f32 / seg as f32;
        let a = u * TAU;
        let (s, c) = a.sin_cos();
        let n = Vec3::new(c, 0.0, s);
        vertices.push(Vertex3D::new(Vec3::new(c * radius, -half_h, s * radius), n, Vec2::new(u, 0.0)));
        vertices.push(Vertex3D::new(Vec3::new(c * radius, half_h, s * radius), n, Vec2::new(u, 1.0)));
    }
    for i in 0..seg {
        let b = i * 2;
        indices.extend_from_slice(&[b, b + 2, b + 1, b + 1, b + 2, b + 3]);
    }
    let top_center = vertices.len() as u32;
    vertices.push(Vertex3D::new(Vec3::new(0.0, half_h, 0.0), Vec3::Y, Vec2::new(0.5, 0.5)));
    let top_ring = vertices.len() as u32;
    for i in 0..seg {
        let a = (i as f32 / seg as f32) * TAU;
        let (s, c) = a.sin_cos();
        vertices.push(Vertex3D::new(
            Vec3::new(c * radius, half_h, s * radius),
            Vec3::Y,
            Vec2::new(0.5 + 0.5 * c, 0.5 + 0.5 * s),
        ));
    }
    for i in 0..seg {
        let next = (i + 1) % seg;
        indices.extend_from_slice(&[top_center, top_ring + next, top_ring + i]);
    }
    let bot_center = vertices.len() as u32;
    vertices.push(Vertex3D::new(Vec3::new(0.0, -half_h, 0.0), -Vec3::Y, Vec2::new(0.5, 0.5)));
    let bot_ring = vertices.len() as u32;
    for i in 0..seg {
        let a = (i as f32 / seg as f32) * TAU;
        let (s, c) = a.sin_cos();
        vertices.push(Vertex3D::new(
            Vec3::new(c * radius, -half_h, s * radius),
            -Vec3::Y,
            Vec2::new(0.5 + 0.5 * c, 0.5 + 0.5 * s),
        ));
    }
    for i in 0..seg {
        let next = (i + 1) % seg;
        indices.extend_from_slice(&[bot_center, bot_ring + i, bot_ring + next]);
    }
    Mesh3D::from_raw(vertices, indices)
}

pub fn capsule(radius: f32, half_height: f32, hemi_rings: u32, slices: u32) -> Mesh3D {
    let rings = hemi_rings.max(3);
    let slices = slices.max(6);
    let mut vertices = Vec::new();
    let mut indices = Vec::new();
    let total_rings = rings * 2 + 1;
    for i in 0..=total_rings {
        let (y_off, phi) = if i <= rings {
            (half_height, (i as f32 / rings as f32) * (PI * 0.5))
        } else {
            (
                -half_height,
                PI * 0.5 + ((i - rings - 1) as f32 / rings as f32) * (PI * 0.5),
            )
        };
        let (sp, cp) = phi.sin_cos();
        let v = i as f32 / total_rings as f32;
        for j in 0..=slices {
            let u = j as f32 / slices as f32;
            let theta = u * TAU;
            let (st, ct) = theta.sin_cos();
            let n = Vec3::new(sp * ct, cp, sp * st);
            let p = Vec3::new(n.x * radius, n.y * radius + y_off, n.z * radius);
            vertices.push(Vertex3D::new(p, n, Vec2::new(u, v)));
        }
    }
    let stride = slices + 1;
    for i in 0..total_rings {
        for j in 0..slices {
            let a = i * stride + j;
            let b = a + stride;
            indices.extend_from_slice(&[a, a + 1, b, a + 1, b + 1, b]);
        }
    }
    Mesh3D::from_raw(vertices, indices)
}

pub fn torus(major_radius: f32, minor_radius: f32, major_seg: u32, minor_seg: u32) -> Mesh3D {
    let maj = major_seg.max(8);
    let min = minor_seg.max(6);
    let mut vertices = Vec::new();
    let mut indices = Vec::new();
    for i in 0..=maj {
        let u = i as f32 / maj as f32;
        let phi = u * TAU;
        let (sp, cp) = phi.sin_cos();
        let center = Vec3::new(cp * major_radius, 0.0, sp * major_radius);
        for j in 0..=min {
            let v = j as f32 / min as f32;
            let theta = v * TAU;
            let (st, ct) = theta.sin_cos();
            let n = Vec3::new(cp * ct, st, sp * ct);
            let p = center + n * minor_radius;
            vertices.push(Vertex3D::new(p, n, Vec2::new(u, v)));
        }
    }
    let stride = min + 1;
    for i in 0..maj {
        for j in 0..min {
            let a = i * stride + j;
            let b = a + stride;
            indices.extend_from_slice(&[a, b, a + 1, a + 1, b, b + 1]);
        }
    }
    Mesh3D::from_raw(vertices, indices)
}

pub fn plane_grid(width: f32, depth: f32, sub_x: u32, sub_z: u32) -> Mesh3D {
    let sx = sub_x.max(1);
    let sz = sub_z.max(1);
    let mut vertices = Vec::with_capacity(((sx + 1) * (sz + 1)) as usize);
    let mut indices = Vec::with_capacity((sx * sz * 6) as usize);
    for iz in 0..=sz {
        let v = iz as f32 / sz as f32;
        let z = (v - 0.5) * depth;
        for ix in 0..=sx {
            let u = ix as f32 / sx as f32;
            let x = (u - 0.5) * width;
            vertices.push(Vertex3D::new(Vec3::new(x, 0.0, z), Vec3::Y, Vec2::new(u, v)));
        }
    }
    let stride = sx + 1;
    for iz in 0..sz {
        for ix in 0..sx {
            let a = iz * stride + ix;
            let b = a + stride;
            indices.extend_from_slice(&[a, b, a + 1, a + 1, b, b + 1]);
        }
    }
    Mesh3D::from_raw(vertices, indices)
}

pub fn prism(radius: f32, height: f32, sides: u32) -> Mesh3D {
    let n = sides.max(3);
    let half_h = height * 0.5;
    let mut vertices = Vec::new();
    let mut indices = Vec::new();
    let ring: Vec<(f32, f32)> = (0..n)
        .map(|i| {
            let a = (i as f32 / n as f32) * TAU;
            (a.cos() * radius, a.sin() * radius)
        })
        .collect();
    for i in 0..n as usize {
        let next = (i + 1) % n as usize;
        let p0 = Vec3::new(ring[i].0, -half_h, ring[i].1);
        let p1 = Vec3::new(ring[next].0, -half_h, ring[next].1);
        let p2 = Vec3::new(ring[next].0, half_h, ring[next].1);
        let p3 = Vec3::new(ring[i].0, half_h, ring[i].1);
        let normal = (p3 - p0).cross(p1 - p0).normalize();
        let base = vertices.len() as u32;
        vertices.push(Vertex3D::new(p0, normal, Vec2::new(0.0, 0.0)));
        vertices.push(Vertex3D::new(p3, normal, Vec2::new(0.0, 1.0)));
        vertices.push(Vertex3D::new(p2, normal, Vec2::new(1.0, 1.0)));
        vertices.push(Vertex3D::new(p1, normal, Vec2::new(1.0, 0.0)));
        indices.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
    }
    let tc = vertices.len() as u32;
    vertices.push(Vertex3D::new(Vec3::new(0.0, half_h, 0.0), Vec3::Y, Vec2::new(0.5, 0.5)));
    let tr = vertices.len() as u32;
    for &(x, z) in &ring {
        vertices.push(Vertex3D::new(Vec3::new(x, half_h, z), Vec3::Y, Vec2::new(0.5, 0.5)));
    }
    for i in 0..n {
        let next = (i + 1) % n;
        indices.extend_from_slice(&[tc, tr + next, tr + i]);
    }
    let bc = vertices.len() as u32;
    vertices.push(Vertex3D::new(Vec3::new(0.0, -half_h, 0.0), -Vec3::Y, Vec2::new(0.5, 0.5)));
    let br = vertices.len() as u32;
    for &(x, z) in &ring {
        vertices.push(Vertex3D::new(Vec3::new(x, -half_h, z), -Vec3::Y, Vec2::new(0.5, 0.5)));
    }
    for i in 0..n {
        let next = (i + 1) % n;
        indices.extend_from_slice(&[bc, br + i, br + next]);
    }
    Mesh3D::from_raw(vertices, indices)
}
