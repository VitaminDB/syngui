use crate::engine3d::math::{DVec3, Vec3};

#[derive(Clone, Debug)]
pub struct ConvexHull3D {
    pub vertices: Vec<DVec3>,
    pub faces: Vec<[u32; 3]>,
    pub normals: Vec<DVec3>,
}

impl ConvexHull3D {
    pub fn support(&self, dir: DVec3) -> DVec3 {
        let mut best = self.vertices[0];
        let mut best_d = best.dot(dir);
        for &v in &self.vertices[1..] {
            let d = v.dot(dir);
            if d > best_d {
                best_d = d;
                best = v;
            }
        }
        best
    }

    pub fn from_box(half: DVec3) -> Self {
        let pts = vec![
            DVec3::new(-half.x, -half.y, -half.z),
            DVec3::new(half.x, -half.y, -half.z),
            DVec3::new(half.x, half.y, -half.z),
            DVec3::new(-half.x, half.y, -half.z),
            DVec3::new(-half.x, -half.y, half.z),
            DVec3::new(half.x, -half.y, half.z),
            DVec3::new(half.x, half.y, half.z),
            DVec3::new(-half.x, half.y, half.z),
        ];
        convex_hull_3d(&pts)
    }
}

pub fn convex_hull_3d(points: &[DVec3]) -> ConvexHull3D {
    if points.len() < 4 {
        return ConvexHull3D {
            vertices: points.to_vec(),
            faces: Vec::new(),
            normals: Vec::new(),
        };
    }

    let (mut i0, mut i1) = (0usize, 0usize);
    for (i, p) in points.iter().enumerate() {
        if p.x < points[i0].x {
            i0 = i;
        }
        if p.x > points[i1].x {
            i1 = i;
        }
    }
    if i0 == i1 {
        i1 = 1;
    }

    let line = (points[i1] - points[i0]).normalize_or(DVec3::X);
    let mut i2 = i0;
    let mut max_d2 = -1.0;
    for (i, &p) in points.iter().enumerate() {
        let d2 = (p - points[i0]).cross(line).length_sq();
        if d2 > max_d2 {
            max_d2 = d2;
            i2 = i;
        }
    }

    let tri_n = (points[i1] - points[i0])
        .cross(points[i2] - points[i0])
        .normalize_or(DVec3::Y);
    let mut i3 = i0;
    let mut max_h = -1.0;
    for (i, &p) in points.iter().enumerate() {
        let h = (p - points[i0]).dot(tri_n).abs();
        if h > max_h {
            max_h = h;
            i3 = i;
        }
    }

    if max_h < 1e-10 {
        return ConvexHull3D {
            vertices: points.to_vec(),
            faces: vec![[i0 as u32, i1 as u32, i2 as u32]],
            normals: vec![tri_n],
        };
    }

    let mut hull_faces: Vec<[usize; 3]> = if (points[i3] - points[i0]).dot(tri_n) > 0.0 {
        vec![[i0, i2, i1], [i0, i1, i3], [i1, i2, i3], [i2, i0, i3]]
    } else {
        vec![[i0, i1, i2], [i0, i3, i1], [i1, i3, i2], [i2, i3, i0]]
    };

    let eps = 1e-7;
    for (pi, &p) in points.iter().enumerate() {
        if pi == i0 || pi == i1 || pi == i2 || pi == i3 {
            continue;
        }
        let mut visible = vec![false; hull_faces.len()];
        let mut any = false;
        for (fi, &[a, b, c]) in hull_faces.iter().enumerate() {
            let n = (points[b] - points[a]).cross(points[c] - points[a]);
            if (p - points[a]).dot(n) > eps * n.length() {
                visible[fi] = true;
                any = true;
            }
        }
        if !any {
            continue;
        }
        let mut horizon = Vec::new();
        for (fi, &f) in hull_faces.iter().enumerate() {
            if !visible[fi] {
                continue;
            }
            for e in 0..3 {
                let u = f[e];
                let v = f[(e + 1) % 3];
                let shared_visible = hull_faces.iter().enumerate().any(|(oi, of)| {
                    oi != fi
                        && visible[oi]
                        && ((of[0] == v && of[1] == u)
                            || (of[1] == v && of[2] == u)
                            || (of[2] == v && of[0] == u))
                });
                if !shared_visible {
                    horizon.push((u, v));
                }
            }
        }
        let mut next_faces = Vec::with_capacity(hull_faces.len() + horizon.len());
        for (fi, f) in hull_faces.into_iter().enumerate() {
            if !visible[fi] {
                next_faces.push(f);
            }
        }
        for (u, v) in horizon {
            next_faces.push([u, v, pi]);
        }
        hull_faces = next_faces;
    }

    let mut remap = vec![u32::MAX; points.len()];
    let mut vertices = Vec::new();
    let mut faces = Vec::with_capacity(hull_faces.len());
    let mut normals = Vec::with_capacity(hull_faces.len());

    for [a, b, c] in hull_faces {
        let mut idx = [0u32; 3];
        for (k, v) in [a, b, c].into_iter().enumerate() {
            if remap[v] == u32::MAX {
                remap[v] = vertices.len() as u32;
                vertices.push(points[v]);
            }
            idx[k] = remap[v];
        }
        let n = (vertices[idx[1] as usize] - vertices[idx[0] as usize])
            .cross(vertices[idx[2] as usize] - vertices[idx[0] as usize])
            .normalize_or(DVec3::Y);
        faces.push(idx);
        normals.push(n);
    }

    ConvexHull3D {
        vertices,
        faces,
        normals,
    }
}

pub fn convex_hull_from_vec3(points: &[Vec3]) -> ConvexHull3D {
    let dpts: Vec<DVec3> = points.iter().map(|p| p.as_dvec3()).collect();
    convex_hull_3d(&dpts)
}
