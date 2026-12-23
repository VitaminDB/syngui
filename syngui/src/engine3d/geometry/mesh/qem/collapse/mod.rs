use super::math::{cross3, dot3, len3, sub3, uv_dist_sq, HeapEntry, Quadric, Tri};
use super::DecimateOptions;
use std::collections::{BinaryHeap, HashMap};
use std::sync::atomic::{AtomicBool, Ordering as AtomicOrd};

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
            if d2 < 1e-4 && best.map_or(true, |b| d2 < b.1) {
                best = Some((ud, d2));
            }
            if relaxed && fallback.map_or(true, |b| d2 < b.1) {
                fallback = Some((ud, d2));
            }
        }
    }
    if best.is_some() {
        return best.map(|b| b.0);
    }
    if relaxed {
        if let Some((ud, _)) = fallback {
            return Some(ud);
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
                    if nearest.map_or(true, |b| d2 < b.1) {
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
            if t.v[k] == src && find_matching_uv(tris, vert_tris, src, dst, t.uv[k], false).is_none() {
                return false;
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

    let seam_penalty = |is_strict: bool| if is_strict { 1.0 } else { 4.5 };

    let mut best_cost = f64::INFINITY;
    let mut best_mode = 0u8;
    let mut best_p = pv;

    if uv_u_to_v {
        let c = q_sum.eval(pv) * seam_penalty(strict_u_to_v);
        if c < best_cost {
            best_cost = c;
            best_mode = 1;
            best_p = pv;
        }
    }
    if uv_v_to_u {
        let c = q_sum.eval(pu) * seam_penalty(strict_v_to_u);
        if c < best_cost {
            best_cost = c;
            best_mode = 2;
            best_p = pu;
        }
    }
    if uv_u_to_v && uv_v_to_u && (strict_u_to_v && strict_v_to_u) {
        let cm = q_sum.eval(pm);
        if cm < best_cost {
            best_cost = cm;
            best_mode = 0;
            best_p = pm;
        }
        if !bu && !bv {
            if let Some(po) = q_sum.solve_optimal() {
                let d_e = len3(sub3(pv, pu));
                if len3(sub3(po, pm)) <= d_e * 1.15 {
                    let co = q_sum.eval(po);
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
    v_pos: &mut [[f64; 3]],
    tris: &mut [Tri],
    target_tris: usize,
    opts: &DecimateOptions,
    cancel: Option<&AtomicBool>,
    progress: Option<&dyn Fn(f32)>,
) -> bool {
    let nv = v_pos.len();
    let start_alive = tris.iter().filter(|t| t.alive).count();
    let mut alive_tris = start_alive;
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
    let total_to_remove = start_alive.saturating_sub(target_tris).max(1) as f32;
    let mut step_counter = 0usize;
    let mut neigh_buf: Vec<u32> = Vec::with_capacity(32);

    let phases: &[bool] = if opts.allow_seam_collapse {
        if opts.protect_uv_seams {
            &[false, true]
        } else {
            &[true]
        }
    } else {
        &[false]
    };

    for (phase_i, &relaxed) in phases.iter().enumerate() {
        if alive_tris <= target_tris {
            break;
        }
        let min_cos = if relaxed { 0.12 } else { 0.25 };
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

        while alive_tris > target_tris {
            step_counter += 1;
            if step_counter & 1023 == 0 {
                if let Some(c) = cancel {
                    if c.load(AtomicOrd::Relaxed) {
                        return true;
                    }
                }
                if let Some(cb) = progress {
                    let removed = start_alive.saturating_sub(alive_tris) as f32;
                    cb(0.25 + 0.68 * (removed / total_to_remove).clamp(0.0, 1.0));
                }
            }
            let Some(top) = heap.pop() else {
                break;
            };
            if vert_ver[top.u as usize] != top.ver_u || vert_ver[top.v as usize] != top.ver_v {
                continue;
            }
            if !link_and_manifold_ok(tris, &vert_tris, &is_boundary, top.u, top.v) {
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
                v_pos,
                tris,
                &vert_tris,
                src,
                dst,
                top.p_new,
                move_src,
                move_dst,
                min_cos,
            ) {
                continue;
            }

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
                        let Some(uv_d) = find_matching_uv(tris, &vert_tris, src, dst, t.uv[k], relaxed)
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
                                find_matching_uv(tris, &vert_tris, dst, src, t.uv[k], relaxed)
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
