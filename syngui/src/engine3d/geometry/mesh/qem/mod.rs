use crate::engine3d::geometry::mesh::{Mesh3D, Vertex3D};
use crate::engine3d::math::{Vec2, Vec3};
use std::cmp::Ordering;
use std::collections::{BinaryHeap, HashMap};
use std::sync::atomic::{AtomicBool, Ordering as AtomicOrd};

#[derive(Clone, Copy, Debug)]
pub struct DecimateOptions {
    pub weld_vertices: bool,
    pub protect_uv_seams: bool,
    pub preserve_sharp_edges: bool,
    pub fill_small_holes: bool,
    pub max_hole_edges: usize,
    pub remove_small_components: bool,
    pub min_component_ratio: f32,
    pub remove_contact_shadow_plate: bool,
}

impl Default for DecimateOptions {
    fn default() -> Self {
        Self {
            weld_vertices: true,
            protect_uv_seams: true,
            preserve_sharp_edges: true,
            fill_small_holes: true,
            max_hole_edges: 32,
            remove_small_components: false,
            min_component_ratio: 0.015,
            remove_contact_shadow_plate: false,
        }
    }
}

#[derive(Clone, Copy, Default)]
struct Quadric([f64; 10]);

impl Quadric {
    fn from_plane(a: f64, b: f64, c: f64, d: f64, w: f64) -> Self {
        Self([
            a * a * w,
            a * b * w,
            a * c * w,
            a * d * w,
            b * b * w,
            b * c * w,
            b * d * w,
            c * c * w,
            c * d * w,
            d * d * w,
        ])
    }

    #[inline]
    fn add(&self, o: &Self) -> Self {
        let mut r = [0.0f64; 10];
        for i in 0..10 {
            r[i] = self.0[i] + o.0[i];
        }
        Self(r)
    }

    #[inline]
    fn add_assign(&mut self, o: &Self) {
        for i in 0..10 {
            self.0[i] += o.0[i];
        }
    }

    #[inline]
    fn eval(&self, p: [f64; 3]) -> f64 {
        let q = &self.0;
        let x = p[0];
        let y = p[1];
        let z = p[2];
        (q[0] * x * x
            + 2.0 * q[1] * x * y
            + 2.0 * q[2] * x * z
            + 2.0 * q[3] * x
            + q[4] * y * y
            + 2.0 * q[5] * y * z
            + 2.0 * q[6] * y
            + q[7] * z * z
            + 2.0 * q[8] * z
            + q[9])
            .max(0.0)
    }

    fn solve_optimal(&self) -> Option<[f64; 3]> {
        let q = &self.0;
        let a00 = q[0];
        let a01 = q[1];
        let a02 = q[2];
        let a11 = q[4];
        let a12 = q[5];
        let a22 = q[7];
        let b0 = -q[3];
        let b1 = -q[6];
        let b2 = -q[8];

        let c00 = a11 * a22 - a12 * a12;
        let c01 = a02 * a12 - a01 * a22;
        let c02 = a01 * a12 - a02 * a11;
        let det = a00 * c00 + a01 * c01 + a02 * c02;
        if det.abs() < 1e-12 {
            return None;
        }
        let inv = 1.0 / det;
        let c11 = a00 * a22 - a02 * a02;
        let c12 = a01 * a02 - a00 * a12;
        let c22 = a00 * a11 - a01 * a01;
        let x = (c00 * b0 + c01 * b1 + c02 * b2) * inv;
        let y = (c01 * b0 + c11 * b1 + c12 * b2) * inv;
        let z = (c02 * b0 + c12 * b1 + c22 * b2) * inv;
        if x.is_finite() && y.is_finite() && z.is_finite() {
            Some([x, y, z])
        } else {
            None
        }
    }
}

#[derive(Clone, Copy)]
struct Tri {
    v: [u32; 3],
    uv: [[f32; 2]; 3],
    chart: u8,
    alive: bool,
}

#[derive(Clone, Copy)]
struct HeapEntry {
    cost: f64,
    u: u32,
    v: u32,
    ver_u: u32,
    ver_v: u32,
    mode: u8,
    p_new: [f64; 3],
}

impl PartialEq for HeapEntry {
    fn eq(&self, other: &Self) -> bool {
        self.cost == other.cost && self.u == other.u && self.v == other.v
    }
}

impl Eq for HeapEntry {}

impl PartialOrd for HeapEntry {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for HeapEntry {
    fn cmp(&self, other: &Self) -> Ordering {
        other
            .cost
            .total_cmp(&self.cost)
            .then_with(|| self.u.cmp(&other.u))
            .then_with(|| self.v.cmp(&other.v))
    }
}

#[inline]
fn uv_chart(uv: [[f32; 2]; 3]) -> u8 {
    let mu = (uv[0][0] + uv[1][0] + uv[2][0]) / 3.0;
    let mv = (uv[0][1] + uv[1][1] + uv[2][1]) / 3.0;
    let cu = (mu * 3.0).floor().clamp(0.0, 2.0) as u8;
    let cv = (mv * 2.0).floor().clamp(0.0, 1.0) as u8;
    cu * 2 + cv
}

#[inline]
fn sub3(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

#[inline]
fn cross3(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

#[inline]
fn dot3(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

#[inline]
fn len3(a: [f64; 3]) -> f64 {
    dot3(a, a).sqrt()
}

#[inline]
fn uv_dist_sq(a: [f32; 2], b: [f32; 2]) -> f32 {
    let du = a[0] - b[0];
    let dv = a[1] - b[1];
    du * du + dv * dv
}

fn fill_small_boundary_holes(v_pos: &mut Vec<[f64; 3]>, tris: &mut Vec<Tri>, max_loop_len: usize) {
    let mut directed: HashMap<(u32, u32), (u8, [f32; 2], [f32; 2])> = HashMap::new();
    let mut edge_counts: HashMap<(u32, u32), u32> = HashMap::new();
    for t in tris.iter() {
        if !t.alive {
            continue;
        }
        for k in 0..3 {
            let a = t.v[k];
            let b = t.v[(k + 1) % 3];
            directed.insert((a, b), (t.chart, t.uv[k], t.uv[(k + 1) % 3]));
            let ek = if a < b { (a, b) } else { (b, a) };
            *edge_counts.entry(ek).or_insert(0) += 1;
        }
    }

    let mut next_map: HashMap<u32, Vec<(u32, u8, [f32; 2], [f32; 2])>> = HashMap::new();
    for (&(a, b), &(chart, uva, uvb)) in &directed {
        let ek = if a < b { (a, b) } else { (b, a) };
        if edge_counts.get(&ek).copied().unwrap_or(0) == 1 {
            next_map.entry(b).or_default().push((a, chart, uvb, uva));
        }
    }

    let mut visited_edges: HashMap<(u32, u32), bool> = HashMap::new();
    let keys: Vec<u32> = next_map.keys().copied().collect();
    for start in keys {
        let Some(outs) = next_map.get(&start) else {
            continue;
        };
        for &(first_next, first_chart, first_uv0, first_uv1) in outs {
            if visited_edges.contains_key(&(start, first_next)) {
                continue;
            }
            let mut loop_v = vec![start, first_next];
            let mut loop_uv = vec![first_uv0, first_uv1];
            let mut cur = first_next;
            let mut prev = start;
            let mut closed = false;
            visited_edges.insert((start, first_next), true);

            for _ in 0..max_loop_len {
                if cur == start {
                    closed = true;
                    break;
                }
                let Some(cands) = next_map.get(&cur) else {
                    break;
                };
                let pick = cands
                    .iter()
                    .find(|&&(nx, _, _, _)| nx != prev && !visited_edges.contains_key(&(cur, nx)))
                    .or_else(|| cands.iter().find(|&&(nx, _, _, _)| nx == start));
                let Some(&(nx, _, _, uv_nx)) = pick else {
                    break;
                };
                visited_edges.insert((cur, nx), true);
                prev = cur;
                cur = nx;
                if cur == start {
                    closed = true;
                    break;
                }
                loop_v.push(cur);
                loop_uv.push(uv_nx);
            }

            if !closed || loop_v.len() < 3 || loop_v.len() > max_loop_len {
                continue;
            }
            if loop_v.len() == 3 {
                tris.push(Tri {
                    v: [loop_v[0], loop_v[1], loop_v[2]],
                    uv: [loop_uv[0], loop_uv[1], loop_uv[2]],
                    chart: first_chart,
                    alive: true,
                });
            } else {
                let mut c_pos = [0.0f64; 3];
                let mut c_uv = [0.0f32; 2];
                let inv = 1.0 / loop_v.len() as f64;
                for i in 0..loop_v.len() {
                    let p = v_pos[loop_v[i] as usize];
                    c_pos[0] += p[0] * inv;
                    c_pos[1] += p[1] * inv;
                    c_pos[2] += p[2] * inv;
                    c_uv[0] += loop_uv[i][0] * inv as f32;
                    c_uv[1] += loop_uv[i][1] * inv as f32;
                }
                let cid = v_pos.len() as u32;
                v_pos.push(c_pos);
                let n = loop_v.len();
                for i in 0..n {
                    let j = (i + 1) % n;
                    tris.push(Tri {
                        v: [loop_v[i], loop_v[j], cid],
                        uv: [loop_uv[i], loop_uv[j], c_uv],
                        chart: first_chart,
                        alive: true,
                    });
                }
            }
        }
    }
}

fn find_matching_uv(
    tris: &[Tri],
    vert_tris: &[Vec<u32>],
    src: u32,
    dst: u32,
    ref_uv: [f32; 2],
) -> Option<[f32; 2]> {
    let mut best: Option<([f32; 2], f32)> = None;
    for &ti in &vert_tris[src as usize] {
        let t = &tris[ti as usize];
        if !t.alive {
            continue;
        }
        let mut uv_s = None;
        let mut uv_d = None;
        for k in 0..3 {
            if t.v[k] == src {
                uv_s = Some(t.uv[k]);
            } else if t.v[k] == dst {
                uv_d = Some(t.uv[k]);
            }
        }
        if let (Some(us), Some(ud)) = (uv_s, uv_d) {
            let d2 = uv_dist_sq(us, ref_uv);
            if d2 < 1e-4 && best.map_or(true, |b| d2 < b.1) {
                best = Some((ud, d2));
            }
        }
    }
    best.map(|b| b.0)
}

fn can_collapse_uv(
    tris: &[Tri],
    vert_tris: &[Vec<u32>],
    src: u32,
    dst: u32,
) -> bool {
    for &ti in &vert_tris[src as usize] {
        let t = &tris[ti as usize];
        if !t.alive {
            continue;
        }
        if t.v[0] == dst || t.v[1] == dst || t.v[2] == dst {
            continue;
        }
        for k in 0..3 {
            if t.v[k] == src {
                if find_matching_uv(tris, vert_tris, src, dst, t.uv[k]).is_none() {
                    return false;
                }
            }
        }
    }
    true
}

fn link_and_manifold_ok(
    tris: &[Tri],
    vert_tris: &[Vec<u32>],
    is_boundary: &[bool],
    u: u32,
    v: u32,
) -> bool {
    let mut shared_tris = 0u32;
    let mut neigh_u: Vec<u32> = Vec::with_capacity(16);
    for &ti in &vert_tris[u as usize] {
        let t = &tris[ti as usize];
        if !t.alive {
            continue;
        }
        let has_v = t.v[0] == v || t.v[1] == v || t.v[2] == v;
        if has_v {
            shared_tris += 1;
        }
        for &w in &t.v {
            if w != u && w != v && !neigh_u.contains(&w) {
                neigh_u.push(w);
            }
        }
    }
    if shared_tris == 0 || shared_tris > 2 {
        return false;
    }
    if shared_tris == 2 && is_boundary[u as usize] && is_boundary[v as usize] {
        return false;
    }

    let mut common = 0u32;
    let mut seen_v: Vec<u32> = Vec::with_capacity(16);
    for &ti in &vert_tris[v as usize] {
        let t = &tris[ti as usize];
        if !t.alive {
            continue;
        }
        for &w in &t.v {
            if w != u && w != v && !seen_v.contains(&w) {
                seen_v.push(w);
                if neigh_u.contains(&w) {
                    common += 1;
                }
            }
        }
    }
    common == shared_tris
}

fn normals_ok_after_collapse(
    v_pos: &[[f64; 3]],
    tris: &[Tri],
    vert_tris: &[Vec<u32>],
    u: u32,
    v: u32,
    p_new: [f64; 3],
    move_u: bool,
    move_v: bool,
) -> bool {
    let check_vertex = |vid: u32, other: u32| -> bool {
        for &ti in &vert_tris[vid as usize] {
            let t = &tris[ti as usize];
            if !t.alive {
                continue;
            }
            if t.v[0] == other || t.v[1] == other || t.v[2] == other {
                continue;
            }
            let p0 = v_pos[t.v[0] as usize];
            let p1 = v_pos[t.v[1] as usize];
            let p2 = v_pos[t.v[2] as usize];
            let old_n = cross3(sub3(p1, p0), sub3(p2, p0));
            let old_l = len3(old_n);
            if old_l < 1e-14 {
                continue;
            }
            let np0 = if t.v[0] == vid { p_new } else { p0 };
            let np1 = if t.v[1] == vid { p_new } else { p1 };
            let np2 = if t.v[2] == vid { p_new } else { p2 };
            let new_n = cross3(sub3(np1, np0), sub3(np2, np0));
            let new_l = len3(new_n);
            if new_l < 1e-14 {
                return false;
            }
            if dot3(old_n, new_n) < 0.25 * old_l * new_l {
                return false;
            }
        }
        true
    };
    if move_u && !check_vertex(u, v) {
        return false;
    }
    if move_v && !check_vertex(v, u) {
        return false;
    }
    true
}

fn evaluate_edge(
    v_pos: &[[f64; 3]],
    quadrics: &[Quadric],
    tris: &[Tri],
    vert_tris: &[Vec<u32>],
    is_boundary: &[bool],
    vert_ver: &[u32],
    u: u32,
    v: u32,
) -> Option<HeapEntry> {
    let (u, v) = if u < v { (u, v) } else { (v, u) };
    if vert_ver[u as usize] == u32::MAX || vert_ver[v as usize] == u32::MAX {
        return None;
    }
    let bu = is_boundary[u as usize];
    let bv = is_boundary[v as usize];
    let ok_u_to_v = !bu || bv;
    let ok_v_to_u = !bv || bu;
    let uv_u_to_v = ok_u_to_v && can_collapse_uv(tris, vert_tris, u, v);
    let uv_v_to_u = ok_v_to_u && can_collapse_uv(tris, vert_tris, v, u);
    if !uv_u_to_v && !uv_v_to_u {
        return None;
    }

    let q_sum = quadrics[u as usize].add(&quadrics[v as usize]);
    let pu = v_pos[u as usize];
    let pv = v_pos[v as usize];
    let pm = [
        0.5 * (pu[0] + pv[0]),
        0.5 * (pu[1] + pv[1]),
        0.5 * (pu[2] + pv[2]),
    ];

    let mut best_cost = f64::INFINITY;
    let mut best_mode = 0u8;
    let mut best_p = pv;

    if uv_u_to_v {
        let c = q_sum.eval(pv);
        if c < best_cost {
            best_cost = c;
            best_mode = 1;
            best_p = pv;
        }
    }
    if uv_v_to_u {
        let c = q_sum.eval(pu);
        if c < best_cost {
            best_cost = c;
            best_mode = 2;
            best_p = pu;
        }
    }
    if uv_u_to_v && uv_v_to_u {
        let cm = q_sum.eval(pm);
        if cm < best_cost {
            best_cost = cm;
            best_mode = 0;
            best_p = pm;
        }
        if let Some(po) = q_sum.solve_optimal() {
            let edge_len = len3(sub3(pv, pu)).max(1e-9);
            if len3(sub3(po, pm)) <= edge_len * 1.25 {
                let co = q_sum.eval(po);
                if co < best_cost {
                    best_cost = co;
                    best_mode = 0;
                    best_p = po;
                }
            }
        }
    }

    if !best_cost.is_finite() {
        return None;
    }
    Some(HeapEntry {
        cost: best_cost,
        u,
        v,
        ver_u: vert_ver[u as usize],
        ver_v: vert_ver[v as usize],
        mode: best_mode,
        p_new: best_p,
    })
}

fn remove_floating_components(v_pos: &[[f64; 3]], tris: &mut [Tri], min_ratio: f32) {
    let nv = v_pos.len();
    let nt = tris.len();
    if nt < 16 || nv == 0 {
        return;
    }
    let mut parent: Vec<u32> = (0..nv as u32).collect();
    fn find(p: &mut [u32], mut x: u32) -> u32 {
        while p[x as usize] != x {
            p[x as usize] = p[p[x as usize] as usize];
            x = p[x as usize];
        }
        x
    }
    for t in tris.iter() {
        if !t.alive {
            continue;
        }
        let r0 = find(&mut parent, t.v[0]);
        let r1 = find(&mut parent, t.v[1]);
        let r2 = find(&mut parent, t.v[2]);
        parent[r1 as usize] = r0;
        parent[r2 as usize] = r0;
    }
    let mut counts: HashMap<u32, usize> = HashMap::new();
    let mut total_alive = 0usize;
    for t in tris.iter() {
        if t.alive {
            let r = find(&mut parent, t.v[0]);
            *counts.entry(r).or_insert(0) += 1;
            total_alive += 1;
        }
    }
    let max_c = counts.values().copied().max().unwrap_or(0);
    let thresh = ((total_alive as f32) * min_ratio.clamp(0.0, 0.5)) as usize;
    let thresh = thresh.min(max_c.saturating_sub(1));
    if thresh == 0 {
        return;
    }
    for t in tris.iter_mut() {
        if t.alive {
            let r = find(&mut parent, t.v[0]);
            if counts.get(&r).copied().unwrap_or(0) < thresh {
                t.alive = false;
            }
        }
    }
}

fn strip_shadow_plate(v_pos: &[[f64; 3]], tris: &mut [Tri]) {
    let mut ymin = f64::INFINITY;
    let mut ymax = f64::NEG_INFINITY;
    for p in v_pos {
        ymin = ymin.min(p[1]);
        ymax = ymax.max(p[1]);
    }
    let sy = (ymax - ymin).max(1e-4);
    let cut_y = ymin + sy * 0.028;
    let ref_lo = ymin + sy * 0.04;
    let ref_hi = ymin + sy * 0.16;

    let mut bot_min = [f64::INFINITY; 2];
    let mut bot_max = [f64::NEG_INFINITY; 2];
    let mut ref_min = [f64::INFINITY; 2];
    let mut ref_max = [f64::NEG_INFINITY; 2];
    for p in v_pos {
        let y = p[1];
        if y <= cut_y {
            bot_min[0] = bot_min[0].min(p[0]);
            bot_max[0] = bot_max[0].max(p[0]);
            bot_min[1] = bot_min[1].min(p[2]);
            bot_max[1] = bot_max[1].max(p[2]);
        } else if y >= ref_lo && y <= ref_hi {
            ref_min[0] = ref_min[0].min(p[0]);
            ref_max[0] = ref_max[0].max(p[0]);
            ref_min[1] = ref_min[1].min(p[2]);
            ref_max[1] = ref_max[1].max(p[2]);
        }
    }
    let bot_w = (bot_max[0] - bot_min[0]).max(bot_max[1] - bot_min[1]);
    let ref_w = (ref_max[0] - ref_min[0]).max(ref_max[1] - ref_min[1]);
    if !bot_w.is_finite() || !ref_w.is_finite() || ref_w < 1e-4 || bot_w <= ref_w * 1.15 {
        return;
    }
    let mut kept = 0usize;
    for t in tris.iter() {
        if !t.alive {
            continue;
        }
        let y0 = v_pos[t.v[0] as usize][1];
        let y1 = v_pos[t.v[1] as usize][1];
        let y2 = v_pos[t.v[2] as usize][1];
        if !(y0 < cut_y && y1 < cut_y && y2 < cut_y) {
            kept += 1;
        }
    }
    if kept < 40 {
        return;
    }
    for t in tris.iter_mut() {
        if !t.alive {
            continue;
        }
        let y0 = v_pos[t.v[0] as usize][1];
        let y1 = v_pos[t.v[1] as usize][1];
        let y2 = v_pos[t.v[2] as usize][1];
        if y0 < cut_y && y1 < cut_y && y2 < cut_y {
            t.alive = false;
        }
    }
}

pub fn decimate_watertight(mesh: &Mesh3D, target_tris: usize) -> Mesh3D {
    let opts = DecimateOptions {
        weld_vertices: true,
        protect_uv_seams: true,
        preserve_sharp_edges: false,
        fill_small_holes: true,
        max_hole_edges: 32,
        remove_small_components: false,
        min_component_ratio: 0.0,
        remove_contact_shadow_plate: false,
    };
    decimate_with_options(mesh, target_tris, &opts, None, None)
}

pub fn decimate_with_options(
    mesh: &Mesh3D,
    target_tris: usize,
    opts: &DecimateOptions,
    cancel: Option<&AtomicBool>,
    progress: Option<&dyn Fn(f32)>,
) -> Mesh3D {
    let in_tris = mesh.indices.len() / 3;
    if mesh.vertices.is_empty() || in_tris == 0 {
        return mesh.clone();
    }
    if let Some(cb) = progress {
        cb(0.02);
    }

    let mut bmin = [f64::INFINITY; 3];
    let mut bmax = [f64::NEG_INFINITY; 3];
    for v in &mesh.vertices {
        for a in 0..3 {
            let c = v.position[a] as f64;
            bmin[a] = bmin[a].min(c);
            bmax[a] = bmax[a].max(c);
        }
    }
    let ext = (bmax[0] - bmin[0])
        .max(bmax[1] - bmin[1])
        .max(bmax[2] - bmin[2])
        .max(1e-4);
    let inv_eps = 1.0 / (ext * 1e-5);

    let (mut v_pos, v_remap): (Vec<[f64; 3]>, Vec<u32>) = if opts.weld_vertices {
        let mut weld_map: HashMap<(i64, i64, i64), u32> =
            HashMap::with_capacity(mesh.vertices.len() / 2);
        let mut v_remap = vec![0u32; mesh.vertices.len()];
        let mut v_sum: Vec<([f64; 3], u32)> = Vec::with_capacity(mesh.vertices.len() / 2);
        for (vi, v) in mesh.vertices.iter().enumerate() {
            let p = [v.position[0] as f64, v.position[1] as f64, v.position[2] as f64];
            let key = (
                ((p[0] - bmin[0]) * inv_eps).round() as i64,
                ((p[1] - bmin[1]) * inv_eps).round() as i64,
                ((p[2] - bmin[2]) * inv_eps).round() as i64,
            );
            let id = *weld_map.entry(key).or_insert_with(|| {
                let nid = v_sum.len() as u32;
                v_sum.push(([0.0; 3], 0));
                nid
            });
            v_remap[vi] = id;
            let e = &mut v_sum[id as usize];
            e.0[0] += p[0];
            e.0[1] += p[1];
            e.0[2] += p[2];
            e.1 += 1;
        }
        let pos = v_sum
            .into_iter()
            .map(|(s, c)| {
                let inv = 1.0 / c.max(1) as f64;
                [s[0] * inv, s[1] * inv, s[2] * inv]
            })
            .collect();
        (pos, v_remap)
    } else {
        let pos = mesh
            .vertices
            .iter()
            .map(|v| [v.position[0] as f64, v.position[1] as f64, v.position[2] as f64])
            .collect();
        let remap = (0..mesh.vertices.len() as u32).collect();
        (pos, remap)
    };

    let mut tris: Vec<Tri> = Vec::with_capacity(in_tris + 512);
    for tri in mesh.indices.chunks_exact(3) {
        let i0 = tri[0] as usize;
        let i1 = tri[1] as usize;
        let i2 = tri[2] as usize;
        let a = v_remap[i0];
        let b = v_remap[i1];
        let c = v_remap[i2];
        if a == b || b == c || a == c {
            continue;
        }
        let uv = [mesh.vertices[i0].uv, mesh.vertices[i1].uv, mesh.vertices[i2].uv];
        let chart = uv_chart(uv);
        tris.push(Tri {
            v: [a, b, c],
            uv,
            chart,
            alive: true,
        });
    }

    if opts.remove_contact_shadow_plate {
        strip_shadow_plate(&v_pos, &mut tris);
    }
    if opts.remove_small_components {
        remove_floating_components(&v_pos, &mut tris, opts.min_component_ratio);
    }
    if opts.fill_small_holes && opts.max_hole_edges >= 3 {
        fill_small_boundary_holes(&mut v_pos, &mut tris, opts.max_hole_edges);
    }

    let nv = v_pos.len();
    let start_alive = tris.iter().filter(|t| t.alive).count();
    let mut alive_tris = start_alive;
    if let Some(cb) = progress {
        cb(0.15);
    }

    if alive_tris > target_tris {
        let mut vert_tris: Vec<Vec<u32>> = vec![Vec::new(); nv];
        let mut edge_tris: HashMap<(u32, u32), (u32, [f32; 2], [f32; 2], u8, [f64; 3], u8)> =
            HashMap::with_capacity(alive_tris * 3 / 2);
        let mut quadrics = vec![Quadric::default(); nv];

        for (ti, t) in tris.iter().enumerate() {
            if !t.alive {
                continue;
            }
            let p0 = v_pos[t.v[0] as usize];
            let p1 = v_pos[t.v[1] as usize];
            let p2 = v_pos[t.v[2] as usize];
            let cr = cross3(sub3(p1, p0), sub3(p2, p0));
            let area2 = len3(cr);
            let mut fnrm = [0.0, 1.0, 0.0];
            if area2 > 1e-14 {
                let inv = 1.0 / area2;
                fnrm = [cr[0] * inv, cr[1] * inv, cr[2] * inv];
                let d = -dot3(fnrm, p0);
                let q = Quadric::from_plane(fnrm[0], fnrm[1], fnrm[2], d, area2 * 0.5);
                quadrics[t.v[0] as usize].add_assign(&q);
                quadrics[t.v[1] as usize].add_assign(&q);
                quadrics[t.v[2] as usize].add_assign(&q);
            }
            for k in 0..3 {
                let a = t.v[k];
                let b = t.v[(k + 1) % 3];
                let uva = t.uv[k];
                let uvb = t.uv[(k + 1) % 3];
                vert_tris[a as usize].push(ti as u32);
                let (ek, u0, u1) = if a < b {
                    ((a, b), uva, uvb)
                } else {
                    ((b, a), uvb, uva)
                };
                let e = edge_tris.entry(ek).or_insert((0, u0, u1, 0, fnrm, 0));
                if e.0 > 0 {
                    if opts.protect_uv_seams && (uv_dist_sq(e.1, u0) > 1e-4 || uv_dist_sq(e.2, u1) > 1e-4) {
                        e.3 = 1;
                    }
                    if opts.preserve_sharp_edges && dot3(e.4, fnrm) < 0.72 {
                        e.5 = 1;
                    }
                }
                e.0 += 1;
            }
        }

        let mut is_boundary = vec![false; nv];
        for (&(a, b), &(cnt, _, _, is_seam, _, is_sharp)) in &edge_tris {
            if cnt == 1 || is_seam != 0 || is_sharp != 0 {
                if cnt == 1 {
                    is_boundary[a as usize] = true;
                    is_boundary[b as usize] = true;
                }
                let pa = v_pos[a as usize];
                let pb = v_pos[b as usize];
                let evec = sub3(pb, pa);
                let elen = len3(evec);
                if elen > 1e-12 {
                    let mut n_tri = [0.0f64; 3];
                    for &ti in &vert_tris[a as usize] {
                        let t = &tris[ti as usize];
                        if t.alive && (t.v[0] == b || t.v[1] == b || t.v[2] == b) {
                            let c = cross3(
                                sub3(v_pos[t.v[1] as usize], v_pos[t.v[0] as usize]),
                                sub3(v_pos[t.v[2] as usize], v_pos[t.v[0] as usize]),
                            );
                            n_tri[0] += c[0];
                            n_tri[1] += c[1];
                            n_tri[2] += c[2];
                        }
                    }
                    let perp = cross3(evec, n_tri);
                    let plen = len3(perp);
                    if plen > 1e-14 {
                        let inv = 1.0 / plen;
                        let n = [perp[0] * inv, perp[1] * inv, perp[2] * inv];
                        let d = -dot3(n, pa);
                        let w = if cnt == 1 {
                            elen * elen * 100.0
                        } else if is_seam != 0 {
                            elen * elen * 8.0
                        } else {
                            elen * elen * 4.0
                        };
                        let q = Quadric::from_plane(n[0], n[1], n[2], d, w);
                        quadrics[a as usize].add_assign(&q);
                        quadrics[b as usize].add_assign(&q);
                    }
                }
            }
        }

        let mut vert_ver = vec![0u32; nv];
        let mut heap: BinaryHeap<HeapEntry> = BinaryHeap::with_capacity(edge_tris.len());
        for (&(a, b), &(cnt, _, _, _, _, _)) in &edge_tris {
            if cnt > 2 {
                continue;
            }
            if let Some(entry) = evaluate_edge(
                &v_pos,
                &quadrics,
                &tris,
                &vert_tris,
                &is_boundary,
                &vert_ver,
                a,
                b,
            ) {
                heap.push(entry);
            }
        }
        drop(edge_tris);

        let total_to_remove = start_alive.saturating_sub(target_tris).max(1) as f32;
        let mut step_counter = 0usize;
        let mut neigh_buf: Vec<u32> = Vec::with_capacity(32);
        while alive_tris > target_tris {
            step_counter += 1;
            if step_counter & 1023 == 0 {
                if let Some(c) = cancel {
                    if c.load(AtomicOrd::Relaxed) {
                        return mesh.clone();
                    }
                }
                if let Some(cb) = progress {
                    let removed = start_alive.saturating_sub(alive_tris) as f32;
                    cb(0.20 + 0.72 * (removed / total_to_remove).clamp(0.0, 1.0));
                }
            }
            let Some(top) = heap.pop() else {
                break;
            };
            if vert_ver[top.u as usize] != top.ver_u || vert_ver[top.v as usize] != top.ver_v {
                continue;
            }
            if !link_and_manifold_ok(&tris, &vert_tris, &is_boundary, top.u, top.v) {
                continue;
            }

            let (src, dst, t_param) = match top.mode {
                1 => (top.u, top.v, 1.0f64),
                2 => (top.v, top.u, 1.0f64),
                _ => {
                    let pu = v_pos[top.u as usize];
                    let pv = v_pos[top.v as usize];
                    let d = sub3(pv, pu);
                    let dl2 = dot3(d, d);
                    let tp = if dl2 > 1e-18 {
                        (dot3(sub3(top.p_new, pu), d) / dl2).clamp(0.0, 1.0)
                    } else {
                        0.5
                    };
                    (top.u, top.v, tp)
                }
            };

            let move_src = true;
            let move_dst = top.mode == 0;
            if !normals_ok_after_collapse(
                &v_pos,
                &tris,
                &vert_tris,
                src,
                dst,
                top.p_new,
                move_src,
                move_dst,
            ) {
                continue;
            }

            if move_dst {
                if !can_collapse_uv(&tris, &vert_tris, src, dst)
                    || !can_collapse_uv(&tris, &vert_tris, dst, src)
                {
                    continue;
                }
            } else if !can_collapse_uv(&tris, &vert_tris, src, dst) {
                continue;
            }

            let mut src_uv_updates: Vec<(u32, usize, [f32; 2])> = Vec::with_capacity(16);
            let mut dst_uv_updates: Vec<(u32, usize, [f32; 2])> = Vec::with_capacity(16);
            let mut uv_ok = true;
            let tf = t_param as f32;

            for &ti in &vert_tris[src as usize] {
                let t = &tris[ti as usize];
                if !t.alive || t.v[0] == dst || t.v[1] == dst || t.v[2] == dst {
                    continue;
                }
                for k in 0..3 {
                    if t.v[k] == src {
                        let Some(uv_d) = find_matching_uv(&tris, &vert_tris, src, dst, t.uv[k])
                        else {
                            uv_ok = false;
                            break;
                        };
                        let uv_n = [
                            t.uv[k][0] * (1.0 - tf) + uv_d[0] * tf,
                            t.uv[k][1] * (1.0 - tf) + uv_d[1] * tf,
                        ];
                        src_uv_updates.push((ti, k, uv_n));
                    }
                }
                if !uv_ok {
                    break;
                }
            }
            if !uv_ok {
                continue;
            }

            if move_dst {
                for &ti in &vert_tris[dst as usize] {
                    let t = &tris[ti as usize];
                    if !t.alive || t.v[0] == src || t.v[1] == src || t.v[2] == src {
                        continue;
                    }
                    for k in 0..3 {
                        if t.v[k] == dst {
                            let Some(uv_s) =
                                find_matching_uv(&tris, &vert_tris, dst, src, t.uv[k])
                            else {
                                uv_ok = false;
                                break;
                            };
                            let uv_n = [
                                uv_s[0] * (1.0 - tf) + t.uv[k][0] * tf,
                                uv_s[1] * (1.0 - tf) + t.uv[k][1] * tf,
                            ];
                            dst_uv_updates.push((ti, k, uv_n));
                        }
                    }
                    if !uv_ok {
                        break;
                    }
                }
                if !uv_ok {
                    continue;
                }
            }

            for &(ti, k, uv_n) in &src_uv_updates {
                let t = &mut tris[ti as usize];
                t.v[k] = dst;
                t.uv[k] = uv_n;
            }
            for &(ti, k, uv_n) in &dst_uv_updates {
                tris[ti as usize].uv[k] = uv_n;
            }

            let src_tris = std::mem::take(&mut vert_tris[src as usize]);
            for ti in src_tris {
                let t = &mut tris[ti as usize];
                if !t.alive {
                    continue;
                }
                if t.v[0] == src || t.v[1] == src || t.v[2] == src {
                    t.alive = false;
                    alive_tris -= 1;
                } else if t.v[0] == t.v[1] || t.v[1] == t.v[2] || t.v[0] == t.v[2] {
                    t.alive = false;
                    alive_tris -= 1;
                } else {
                    vert_tris[dst as usize].push(ti);
                }
            }

            vert_tris[dst as usize].retain(|&ti| tris[ti as usize].alive);
            v_pos[dst as usize] = top.p_new;
            let q_src = quadrics[src as usize];
            quadrics[dst as usize].add_assign(&q_src);
            is_boundary[dst as usize] = is_boundary[dst as usize] || is_boundary[src as usize];
            vert_ver[src as usize] = u32::MAX;
            vert_ver[dst as usize] = vert_ver[dst as usize].wrapping_add(1);

            neigh_buf.clear();
            for &ti in &vert_tris[dst as usize] {
                let t = &tris[ti as usize];
                for &w in &t.v {
                    if w != dst && !neigh_buf.contains(&w) {
                        neigh_buf.push(w);
                    }
                }
            }
            for &w in &neigh_buf {
                if let Some(entry) = evaluate_edge(
                    &v_pos,
                    &quadrics,
                    &tris,
                    &vert_tris,
                    &is_boundary,
                    &vert_ver,
                    dst,
                    w,
                ) {
                    heap.push(entry);
                }
            }
        }
    }

    let mut out_verts: Vec<Vertex3D> = Vec::with_capacity(alive_tris);
    let mut out_indices: Vec<u32> = Vec::with_capacity(alive_tris * 3);
    let mut out_dedup: HashMap<(u32, i32, i32), u32> = HashMap::with_capacity(alive_tris);

    for t in &tris {
        if !t.alive {
            continue;
        }
        let mut tri_idx = [0u32; 3];
        for k in 0..3 {
            let vid = t.v[k];
            let uv = t.uv[k];
            let key = (
                vid,
                (uv[0] * 16384.0).round() as i32,
                (uv[1] * 16384.0).round() as i32,
            );
            let idx = *out_dedup.entry(key).or_insert_with(|| {
                let id = out_verts.len() as u32;
                let p = v_pos[vid as usize];
                out_verts.push(Vertex3D::new(
                    Vec3::new(p[0] as f32, p[1] as f32, p[2] as f32),
                    Vec3::Y,
                    Vec2::new(uv[0], uv[1]),
                ));
                id
            });
            tri_idx[k] = idx;
        }
        if tri_idx[0] != tri_idx[1] && tri_idx[1] != tri_idx[2] && tri_idx[0] != tri_idx[2] {
            out_indices.extend_from_slice(&tri_idx);
        }
    }

    let mut out = Mesh3D::from_raw(out_verts, out_indices);
    out.recompute_normals();
    out.recompute_tangents();
    if let Some(cb) = progress {
        cb(1.0);
    }
    out
}
