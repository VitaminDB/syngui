use super::clean;
use super::math::{cross3, dot3, len3, sub3, uv_dist_sq, HeapEntry, Quadric, Tri};
use super::DecimateOptions;
use std::collections::{BinaryHeap, HashMap};
use std::sync::atomic::{AtomicBool, Ordering as AtomicOrd};

pub fn run_fast_manifold_precollapse(
    v_pos: &mut Vec<[f64; 3]>,
    tris: &mut Vec<Tri>,
    target_tris: usize,
    ext: f64,
    max_edge_frac: f32,
    protect_seams: bool,
    _allow_seam_collapse: bool,
    cancel: Option<&AtomicBool>,
    progress: Option<&dyn Fn(f32)>,
) -> bool {
    let pre_target = (target_tris * 5).max(160_000);
    let mut alive_tris = tris.iter().filter(|t| t.alive).count();
    if alive_tris <= pre_target {
        return false;
    }
    let start_alive = alive_tris;
    let max_len = ext * (max_edge_frac.clamp(0.002, 0.008) as f64);
    let mut edge_thresh = (ext * 0.0012).min(max_len);
    let cur_protect_seams = protect_seams;

    let mut counts: Vec<u32> = Vec::new();
    let mut offsets: Vec<u32> = Vec::new();
    let mut csr_tris = Vec::<u32>::new();
    let mut locked: Vec<bool> = Vec::new();
    let mut is_boundary: Vec<bool> = Vec::new();
    let mut neigh_u = Vec::<u32>::with_capacity(16);
    let mut neigh_v = Vec::<u32>::with_capacity(16);

    for pass in 0..24 {
        if alive_tris <= pre_target {
            break;
        }
        if let Some(c) = cancel {
            if c.load(AtomicOrd::Relaxed) {
                return true;
            }
        }
        if tris.len() > 200_000 && alive_tris * 2 < tris.len() {
            let (np, nt) = clean::compact_alive_mesh(std::mem::take(v_pos), std::mem::take(tris));
            *v_pos = np;
            *tris = nt;
        }
        let nv = v_pos.len();
        counts.resize(nv, 0);
        counts.fill(0);
        offsets.resize(nv + 1, 0);
        locked.resize(nv, false);
        is_boundary.resize(nv, false);
        for t in tris.iter() {
            if !t.alive {
                continue;
            }
            counts[t.v[0] as usize] += 1;
            counts[t.v[1] as usize] += 1;
            counts[t.v[2] as usize] += 1;
        }
        let mut sum = 0u32;
        for i in 0..nv {
            offsets[i] = sum;
            sum += counts[i];
        }
        offsets[nv] = sum;
        csr_tris.resize(sum as usize, 0);
        counts.copy_from_slice(&offsets[..nv]);
        for (ti, t) in tris.iter().enumerate() {
            if !t.alive {
                continue;
            }
            for &vid in &t.v {
                let pos = counts[vid as usize] as usize;
                csr_tris[pos] = ti as u32;
                counts[vid as usize] += 1;
            }
        }

        is_boundary.fill(false);
        for u in 0..nv {
            let ts = &csr_tris[offsets[u] as usize..offsets[u + 1] as usize];
            if ts.is_empty() {
                continue;
            }
            neigh_u.clear();
            let mut non_paired = false;
            for &ti in ts {
                let t = &tris[ti as usize];
                for &w in &t.v {
                    if w != u as u32 {
                        neigh_u.push(w);
                    }
                }
            }
            neigh_u.sort_unstable();
            let mut i = 0;
            while i < neigh_u.len() {
                let w = neigh_u[i];
                let mut j = i + 1;
                while j < neigh_u.len() && neigh_u[j] == w {
                    j += 1;
                }
                if j - i != 2 {
                    non_paired = true;
                    break;
                }
                i = j;
            }
            if non_paired {
                is_boundary[u] = true;
            }
        }

        locked.fill(false);
        let thresh_sq = edge_thresh * edge_thresh;
        let mut collapsed_this_pass = 0usize;
        let nt = tris.len();

        for ti in 0..nt {
            if alive_tris <= pre_target {
                break;
            }
            if !tris[ti].alive {
                continue;
            }
            let tv = tris[ti].v;
            let mut best_pair: Option<(u32, u32)> = None;
            let mut best_d2 = thresh_sq;
            for k in 0..3 {
                let u = tv[k];
                let v = tv[(k + 1) % 3];
                if locked[u as usize] || locked[v as usize] {
                    continue;
                }
                if is_boundary[u as usize] || is_boundary[v as usize] {
                    continue;
                }
                let d = sub3(v_pos[v as usize], v_pos[u as usize]);
                let d2 = dot3(d, d);
                if d2 < best_d2 {
                    best_d2 = d2;
                    best_pair = Some((u, v));
                }
            }
            let Some((u, v)) = best_pair else {
                continue;
            };

            let u_ts = &csr_tris[offsets[u as usize] as usize..offsets[u as usize + 1] as usize];
            let v_ts = &csr_tris[offsets[v as usize] as usize..offsets[v as usize + 1] as usize];

            let mut shared = 0u32;
            neigh_u.clear();
            let mut u_has_seam = false;
            let mut u_ref_uv: Option<[f32; 2]> = None;
            for &uti in u_ts {
                let t = &tris[uti as usize];
                if !t.alive {
                    continue;
                }
                let has_v = t.v[0] == v || t.v[1] == v || t.v[2] == v;
                if has_v {
                    shared += 1;
                }
                for k in 0..3 {
                    let w = t.v[k];
                    if w == u {
                        if let Some(ru) = u_ref_uv {
                            if uv_dist_sq(ru, t.uv[k]) > 1e-4 {
                                u_has_seam = true;
                            }
                        } else {
                            u_ref_uv = Some(t.uv[k]);
                        }
                    } else if w != v && !neigh_u.contains(&w) {
                        neigh_u.push(w);
                    }
                }
            }
            if shared != 2 {
                continue;
            }
            if cur_protect_seams && u_has_seam {
                continue;
            }

            let mut common = 0u32;
            neigh_v.clear();
            let mut v_uv_at_shared: Option<[f32; 2]> = None;
            let mut v_has_seam = false;
            let mut v_ref_uv: Option<[f32; 2]> = None;
            for &vti in v_ts {
                let t = &tris[vti as usize];
                if !t.alive {
                    continue;
                }
                let has_u = t.v[0] == u || t.v[1] == u || t.v[2] == u;
                for k in 0..3 {
                    let w = t.v[k];
                    if w == v {
                        if let Some(rv) = v_ref_uv {
                            if uv_dist_sq(rv, t.uv[k]) > 1e-4 {
                                v_has_seam = true;
                            }
                        } else {
                            v_ref_uv = Some(t.uv[k]);
                        }
                        if has_u && v_uv_at_shared.is_none() {
                            v_uv_at_shared = Some(t.uv[k]);
                        }
                    } else if w != u && !neigh_v.contains(&w) {
                        neigh_v.push(w);
                        if neigh_u.contains(&w) {
                            common += 1;
                        }
                    }
                }
            }
            if common != 2 {
                continue;
            }
            if cur_protect_seams && v_has_seam {
                continue;
            }

            let p_dst = v_pos[v as usize];
            let mut norm_ok = true;
            for &uti in u_ts {
                let t = &tris[uti as usize];
                if !t.alive || t.v[0] == v || t.v[1] == v || t.v[2] == v {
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
                let np0 = if t.v[0] == u { p_dst } else { p0 };
                let np1 = if t.v[1] == u { p_dst } else { p1 };
                let np2 = if t.v[2] == u { p_dst } else { p2 };
                let new_n = cross3(sub3(np1, np0), sub3(np2, np0));
                let new_l = len3(new_n);
                if new_l < 1e-14 || dot3(old_n, new_n) < 0.85 * old_l * new_l {
                    norm_ok = false;
                    break;
                }
            }
            if !norm_ok {
                continue;
            }
            if let (Some(ur), Some(vr)) = (u_ref_uv, v_uv_at_shared) {
                if uv_dist_sq(ur, vr) > 0.0025 {
                    continue;
                }
            }

            let dst_uv = v_uv_at_shared.or(u_ref_uv).unwrap_or([0.0, 0.0]);
            for &uti in u_ts {
                let t = &mut tris[uti as usize];
                if !t.alive {
                    continue;
                }
                if t.v[0] == v || t.v[1] == v || t.v[2] == v {
                    t.alive = false;
                    alive_tris -= 1;
                } else {
                    for k in 0..3 {
                        if t.v[k] == u {
                            t.v[k] = v;
                            if !u_has_seam && !v_has_seam {
                                t.uv[k] = dst_uv;
                            }
                        }
                    }
                }
            }

            locked[u as usize] = true;
            locked[v as usize] = true;
            for &w in &neigh_u {
                locked[w as usize] = true;
            }
            for &w in &neigh_v {
                locked[w as usize] = true;
            }
            collapsed_this_pass += 1;
        }

        if let Some(cb) = progress {
            let frac = (start_alive.saturating_sub(alive_tris) as f32)
                / (start_alive.saturating_sub(pre_target).max(1) as f32);
            cb(0.18 + 0.32 * frac.clamp(0.0, 1.0));
        }

        if collapsed_this_pass < 64 {
            if edge_thresh >= max_len * 0.99 {
                break;
            } else {
                edge_thresh = (edge_thresh * 1.8).min(max_len);
            }
        } else if pass >= 1 {
            edge_thresh = (edge_thresh * 1.4).min(max_len);
        }
    }
    false
}

fn find_matching_uv(
    tris: &[Tri],
    vert_tris: &[Vec<u32>],
    src: u32,
    dst: u32,
    ref_uv: [f32; 2],
    relaxed: bool,
) -> Option<[f32; 2]> {
    let mut best: Option<([f32; 2], f32)> = None;
    let mut fallback: Option<([f32; 2], f32)> = None;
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
            if uv_dist_sq(us, ud) < 0.02 {
                if d2 < 1e-4 && best.map_or(true, |b| d2 < b.1) {
                    best = Some((ud, d2));
                }
                if relaxed && fallback.map_or(true, |b| d2 < b.1) {
                    fallback = Some((ud, d2));
                }
            }
        }
    }
    if best.is_some() {
        return best.map(|b| b.0);
    }
    if relaxed {
        if let Some((ud, d2)) = fallback {
            if d2 < 0.0025 {
                return Some(ud);
            }
        }
        let mut nearest: Option<([f32; 2], f32)> = None;
        for &ti in &vert_tris[dst as usize] {
            let t = &tris[ti as usize];
            if !t.alive {
                continue;
            }
            for k in 0..3 {
                if t.v[k] == dst {
                    let d2 = uv_dist_sq(t.uv[k], ref_uv);
                    if d2 < 0.0025 && nearest.map_or(true, |b| d2 < b.1) {
                        nearest = Some((t.uv[k], d2));
                    }
                }
            }
        }
        return nearest.map(|b| b.0).or(Some(ref_uv));
    }
    None
}

fn can_collapse_uv(
    tris: &[Tri],
    vert_tris: &[Vec<u32>],
    src: u32,
    dst: u32,
    relaxed: bool,
) -> bool {
    if relaxed {
        return true;
    }
    for &ti in &vert_tris[src as usize] {
        let t = &tris[ti as usize];
        if !t.alive {
            continue;
        }
        if t.v[0] == dst || t.v[1] == dst || t.v[2] == dst {
            continue;
        }
        for k in 0..3 {
            if t.v[k] == src && find_matching_uv(tris, vert_tris, src, dst, t.uv[k], false).is_none()
            {
                return false;
            }
        }
    }
    true
}

fn link_and_manifold_status(
    tris: &[Tri],
    vert_tris: &[Vec<u32>],
    is_boundary: &[bool],
    u: u32,
    v: u32,
    allow_pinch: bool,
) -> u8 {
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
        return 0;
    }
    if shared_tris == 2 && is_boundary[u as usize] && is_boundary[v as usize] {
        return 0;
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
    if common == shared_tris {
        1
    } else if allow_pinch && common > shared_tris {
        2
    } else {
        0
    }
}

#[allow(clippy::too_many_arguments)]
fn normals_ok_after_collapse(
    v_pos: &[[f64; 3]],
    tris: &[Tri],
    vert_tris: &[Vec<u32>],
    u: u32,
    v: u32,
    p_new: [f64; 3],
    move_u: bool,
    move_v: bool,
    min_cos: f64,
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
            if dot3(old_n, new_n) < min_cos * old_l * new_l {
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

#[allow(clippy::too_many_arguments)]
fn evaluate_edge(
    v_pos: &[[f64; 3]],
    quadrics: &[Quadric],
    tris: &[Tri],
    vert_tris: &[Vec<u32>],
    is_boundary: &[bool],
    vert_ver: &[u32],
    u: u32,
    v: u32,
    relaxed_uv: bool,
) -> Option<HeapEntry> {
    let (u, v) = if u < v { (u, v) } else { (v, u) };
    if vert_ver[u as usize] == u32::MAX || vert_ver[v as usize] == u32::MAX {
        return None;
    }
    let bu = is_boundary[u as usize];
    let bv = is_boundary[v as usize];
    let ok_u_to_v = !bu || bv;
    let ok_v_to_u = !bv || bu;
    let strict_u_to_v = ok_u_to_v && can_collapse_uv(tris, vert_tris, u, v, false);
    let strict_v_to_u = ok_v_to_u && can_collapse_uv(tris, vert_tris, v, u, false);
    let uv_u_to_v = if relaxed_uv { ok_u_to_v } else { strict_u_to_v };
    let uv_v_to_u = if relaxed_uv { ok_v_to_u } else { strict_v_to_u };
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

    let d_e = len3(sub3(pv, pu));
    let len_reg = (d_e * d_e) * (d_e * d_e) * 1e-4;
    let seam_penalty = |is_strict: bool| if is_strict { 1.0 } else { 2.0 };

    let mut best_cost = f64::INFINITY;
    let mut best_mode = 0u8;
    let mut best_p = pv;

    if uv_u_to_v {
        let c = (q_sum.eval(pv) + len_reg) * seam_penalty(strict_u_to_v);
        if c < best_cost {
            best_cost = c;
            best_mode = 1;
            best_p = pv;
        }
    }
    if uv_v_to_u {
        let c = (q_sum.eval(pu) + len_reg) * seam_penalty(strict_v_to_u);
        if c < best_cost {
            best_cost = c;
            best_mode = 2;
            best_p = pu;
        }
    }
    if uv_u_to_v && uv_v_to_u && (relaxed_uv || (strict_u_to_v && strict_v_to_u)) {
        let pen = seam_penalty(strict_u_to_v && strict_v_to_u);
        let cm = (q_sum.eval(pm) + len_reg) * pen;
        if cm < best_cost {
            best_cost = cm;
            best_mode = 0;
            best_p = pm;
        }
        if !bu && !bv {
            if let Some(po) = q_sum.solve_optimal() {
                if len3(sub3(po, pm)) <= d_e * 1.15 {
                    let co = (q_sum.eval(po) + len_reg) * pen;
                    if co < best_cost {
                        best_cost = co;
                        best_mode = 0;
                        best_p = po;
                    }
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

pub fn run_qem_collapse(
    v_pos: &mut Vec<[f64; 3]>,
    tris: &mut Vec<Tri>,
    target_tris: usize,
    ext: f64,
    opts: &DecimateOptions,
    cancel: Option<&AtomicBool>,
    progress: Option<&dyn Fn(f32)>,
) -> bool {
    let initial_alive = tris.iter().filter(|t| t.alive).count();
    if initial_alive <= target_tris {
        return false;
    }
    for round in 0..8 {
        let alive_now = tris.iter().filter(|t| t.alive).count();
        if alive_now <= target_tris {
            break;
        }
        let phases: &[(bool, f64, bool)] = if round == 0 {
            if opts.allow_seam_collapse {
                if opts.protect_uv_seams {
                    &[(false, 0.30, true), (true, 0.22, true)]
                } else {
                    &[(true, 0.25, true)]
                }
            } else {
                &[(false, 0.30, true)]
            }
        } else {
            let rel = opts.allow_seam_collapse || !opts.protect_uv_seams;
            &[(rel, 0.22, true)]
        };

        let cancelled = run_qem_pass(
            v_pos,
            tris,
            target_tris,
            initial_alive,
            ext,
            opts,
            phases,
            cancel,
            progress,
        );
        if cancelled {
            return true;
        }
        let after_alive = tris.iter().filter(|t| t.alive).count();
        if after_alive <= target_tris {
            break;
        }
        if opts.clean_non_manifold {
            clean::clean_non_manifold_edges(v_pos, tris, 1);
        } else {
            clean::remove_duplicate_faces(tris);
        }
        if opts.remove_small_components || opts.keep_largest_component {
            clean::filter_components(v_pos, tris, false, 0.005);
        }
        if opts.fill_small_holes && opts.max_hole_edges >= 3 {
            let max_h = opts.max_hole_edges.max(64);
            clean::fill_small_boundary_holes(v_pos, tris, max_h);
        }
        let (np, nt) = clean::compact_alive_mesh(std::mem::take(v_pos), std::mem::take(tris));
        *v_pos = np;
        *tris = nt;
        if tris.len() >= alive_now {
            break;
        }
    }
    false
}

#[allow(clippy::too_many_arguments)]
fn run_qem_pass(
    v_pos: &mut [[f64; 3]],
    tris: &mut [Tri],
    target_tris: usize,
    initial_alive: usize,
    ext: f64,
    opts: &DecimateOptions,
    phases: &[(bool, f64, bool)],
    cancel: Option<&AtomicBool>,
    progress: Option<&dyn Fn(f32)>,
) -> bool {
    let nv = v_pos.len();
    let mut alive_tris = tris.iter().filter(|t| t.alive).count();
    if alive_tris <= target_tris {
        return false;
    }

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
                if opts.protect_uv_seams
                    && (uv_dist_sq(e.1, u0) > 1e-4 || uv_dist_sq(e.2, u1) > 1e-4)
                {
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
                        elen * elen * 30.0
                    } else if is_seam != 0 {
                        elen * elen * 1.5
                    } else {
                        elen * elen * 1.0
                    };
                    let q = Quadric::from_plane(n[0], n[1], n[2], d, w);
                    quadrics[a as usize].add_assign(&q);
                    quadrics[b as usize].add_assign(&q);
                }
            }
        }
    }

    let mut vert_ver = vec![0u32; nv];
    let total_to_remove = initial_alive.saturating_sub(target_tris).max(1) as f32;
    let mut step_counter = 0usize;
    let mut neigh_buf: Vec<u32> = Vec::with_capacity(32);

    for (phase_i, &(relaxed, min_cos, allow_pinch)) in phases.iter().enumerate() {
        if alive_tris <= target_tris {
            break;
        }
        let mut heap: BinaryHeap<HeapEntry> = BinaryHeap::with_capacity(alive_tris);
        if phase_i == 0 {
            for (&(a, b), &(cnt, _, _, _, _, _)) in &edge_tris {
                if cnt > 2 {
                    continue;
                }
                if let Some(entry) = evaluate_edge(
                    v_pos,
                    &quadrics,
                    tris,
                    &vert_tris,
                    &is_boundary,
                    &vert_ver,
                    a,
                    b,
                    relaxed,
                ) {
                    heap.push(entry);
                }
            }
            edge_tris.clear();
            edge_tris.shrink_to_fit();
        } else {
            let mut seen_e: HashMap<(u32, u32), u32> = HashMap::with_capacity(alive_tris * 3 / 2);
            for t in tris.iter() {
                if !t.alive {
                    continue;
                }
                for k in 0..3 {
                    let a = t.v[k];
                    let b = t.v[(k + 1) % 3];
                    let ek = if a < b { (a, b) } else { (b, a) };
                    *seen_e.entry(ek).or_insert(0) += 1;
                }
            }
            for (&(a, b), &cnt) in &seen_e {
                if cnt > 2 {
                    continue;
                }
                if let Some(entry) = evaluate_edge(
                    v_pos,
                    &quadrics,
                    tris,
                    &vert_tris,
                    &is_boundary,
                    &vert_ver,
                    a,
                    b,
                    relaxed,
                ) {
                    heap.push(entry);
                }
            }
        }

        let pinch_cap = if allow_pinch { 2_500 } else { usize::MAX };
        let max_pinch_len_sq = (ext * 0.007) * (ext * 0.007);
        let mut pinch_count = 0usize;

        while alive_tris > target_tris && pinch_count < pinch_cap {
            step_counter += 1;
            if step_counter & 1023 == 0 {
                if let Some(c) = cancel {
                    if c.load(AtomicOrd::Relaxed) {
                        return true;
                    }
                }
                if let Some(cb) = progress {
                    let removed = initial_alive.saturating_sub(alive_tris) as f32;
                    cb(0.50 + 0.44 * (removed / total_to_remove).clamp(0.0, 1.0));
                }
            }
            let Some(top) = heap.pop() else {
                break;
            };
            if vert_ver[top.u as usize] != top.ver_u || vert_ver[top.v as usize] != top.ver_v {
                continue;
            }
            let link_st = link_and_manifold_status(
                tris,
                &vert_tris,
                &is_boundary,
                top.u,
                top.v,
                allow_pinch,
            );
            if link_st == 0 {
                continue;
            }

            let pu = v_pos[top.u as usize];
            let pv = v_pos[top.v as usize];
            if link_st == 2 {
                let d_uv = sub3(pv, pu);
                if dot3(d_uv, d_uv) > max_pinch_len_sq {
                    continue;
                }
            }
            let pm = [
                0.5 * (pu[0] + pv[0]),
                0.5 * (pu[1] + pv[1]),
                0.5 * (pu[2] + pv[2]),
            ];
            let bu = is_boundary[top.u as usize];
            let bv = is_boundary[top.v as usize];

            let mut chosen: Option<(u32, u32, f64, [f64; 3], bool)> = None;
            let candidates: [(u8, [f64; 3]); 4] = [
                (top.mode, top.p_new),
                (1, pv),
                (2, pu),
                (0, pm),
            ];
            for (ci, &(mode_c, p_c)) in candidates.iter().enumerate() {
                if ci > 0 && mode_c == top.mode {
                    continue;
                }
                if mode_c == 1 && bu && !bv {
                    continue;
                }
                if mode_c == 2 && bv && !bu {
                    continue;
                }
                if mode_c == 0 && (bu != bv) {
                    continue;
                }
                let (s_c, d_c, tp_c, move_d_c) = match mode_c {
                    1 => (top.u, top.v, 1.0f64, false),
                    2 => (top.v, top.u, 1.0f64, false),
                    _ => {
                        let d = sub3(pv, pu);
                        let dl2 = dot3(d, d);
                        let tp = if dl2 > 1e-18 {
                            (dot3(sub3(p_c, pu), d) / dl2).clamp(0.0, 1.0)
                        } else {
                            0.5
                        };
                        (top.u, top.v, tp, true)
                    }
                };
                if normals_ok_after_collapse(
                    v_pos,
                    tris,
                    &vert_tris,
                    s_c,
                    d_c,
                    p_c,
                    true,
                    move_d_c,
                    min_cos,
                ) {
                    chosen = Some((s_c, d_c, tp_c, p_c, move_d_c));
                    break;
                }
            }
            let Some((src, dst, t_param, p_new_final, move_dst)) = chosen else {
                continue;
            };

            if !relaxed {
                if move_dst {
                    if !can_collapse_uv(tris, &vert_tris, src, dst, false)
                        || !can_collapse_uv(tris, &vert_tris, dst, src, false)
                    {
                        continue;
                    }
                } else if !can_collapse_uv(tris, &vert_tris, src, dst, false) {
                    continue;
                }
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
                        let Some(uv_d) =
                            find_matching_uv(tris, &vert_tris, src, dst, t.uv[k], relaxed)
                        else {
                            uv_ok = false;
                            break;
                        };
                        let uv_n = [
                            t.uv[k][0] * (1.0 - tf) + uv_d[0] * tf,
                            t.uv[k][1] * (1.0 - tf) + uv_d[1] * tf,
                        ];
                        if uv_dist_sq(t.uv[k], uv_n) > 0.02 {
                            uv_ok = false;
                            break;
                        }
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
                                find_matching_uv(tris, &vert_tris, dst, src, t.uv[k], relaxed)
                            else {
                                uv_ok = false;
                                break;
                            };
                            let uv_n = [
                                uv_s[0] * (1.0 - tf) + t.uv[k][0] * tf,
                                uv_s[1] * (1.0 - tf) + t.uv[k][1] * tf,
                            ];
                            if uv_dist_sq(t.uv[k], uv_n) > 0.02 {
                                uv_ok = false;
                                break;
                            }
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
            v_pos[dst as usize] = p_new_final;
            let q_src = quadrics[src as usize];
            quadrics[dst as usize].add_assign(&q_src);
            is_boundary[dst as usize] = is_boundary[dst as usize] || is_boundary[src as usize];
            vert_ver[src as usize] = u32::MAX;
            vert_ver[dst as usize] = vert_ver[dst as usize].wrapping_add(1);
            if link_st == 2 {
                pinch_count += 1;
            }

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
                    v_pos,
                    &quadrics,
                    tris,
                    &vert_tris,
                    &is_boundary,
                    &vert_ver,
                    dst,
                    w,
                    relaxed,
                ) {
                    heap.push(entry);
                }
            }
        }
    }
    false
}
