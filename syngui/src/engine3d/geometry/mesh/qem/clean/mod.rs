use super::math::{cross3, len3, sub3, uv_chart, Tri};
use super::DecimateStageStats;
use crate::engine3d::geometry::mesh::{Mesh3D, Vertex3D};
use std::collections::{HashMap, HashSet};

fn find_root(p: &mut [u32], mut x: u32) -> u32 {
    while p[x as usize] != x {
        p[x as usize] = p[p[x as usize] as usize];
        x = p[x as usize];
    }
    x
}

#[inline]
fn edge_key_u64(a: u32, b: u32) -> u64 {
    if a < b {
        ((a as u64) << 32) | (b as u64)
    } else {
        ((b as u64) << 32) | (a as u64)
    }
}

pub fn compute_stage_stats(mesh: &Mesh3D) -> DecimateStageStats {
    let vertices = mesh.vertices.len();
    let triangles = mesh.indices.len() / 3;
    if vertices == 0 || triangles == 0 {
        return DecimateStageStats::default();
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
    let mut weld_map: HashMap<(i64, i64, i64), u32> = HashMap::with_capacity(vertices / 2);
    let mut v_w = vec![0u32; vertices];
    let mut nw = 0u32;
    for (vi, v) in mesh.vertices.iter().enumerate() {
        let key = (
            ((v.position[0] as f64 - bmin[0]) * inv_eps).round() as i64,
            ((v.position[1] as f64 - bmin[1]) * inv_eps).round() as i64,
            ((v.position[2] as f64 - bmin[2]) * inv_eps).round() as i64,
        );
        let id = *weld_map.entry(key).or_insert_with(|| {
            let id = nw;
            nw += 1;
            id
        });
        v_w[vi] = id;
    }

    let mut parent: Vec<u32> = (0..nw).collect();
    let mut edges: Vec<u64> = Vec::with_capacity(triangles * 3);
    for tri in mesh.indices.chunks_exact(3) {
        let a = v_w[tri[0] as usize];
        let b = v_w[tri[1] as usize];
        let c = v_w[tri[2] as usize];
        if a == b || b == c || a == c {
            continue;
        }
        let r0 = find_root(&mut parent, a);
        let r1 = find_root(&mut parent, b);
        let r2 = find_root(&mut parent, c);
        parent[r1 as usize] = r0;
        parent[r2 as usize] = r0;
        edges.push(edge_key_u64(a, b));
        edges.push(edge_key_u64(b, c));
        edges.push(edge_key_u64(c, a));
    }
    edges.sort_unstable();

    let mut roots = HashSet::new();
    for tri in mesh.indices.chunks_exact(3) {
        roots.insert(find_root(&mut parent, v_w[tri[0] as usize]));
    }
    let mut open_edges = 0usize;
    let mut non_manifold_edges = 0usize;
    let mut i = 0;
    while i < edges.len() {
        let k = edges[i];
        let mut j = i + 1;
        while j < edges.len() && edges[j] == k {
            j += 1;
        }
        let cnt = j - i;
        if cnt == 1 {
            open_edges += 1;
        } else if cnt > 2 {
            non_manifold_edges += 1;
        }
        i = j;
    }
    let smsh_bytes = 24
        + vertices * std::mem::size_of::<Vertex3D>()
        + mesh.indices.len() * std::mem::size_of::<u32>();
    let vram_geo_blas_bytes = vertices * std::mem::size_of::<Vertex3D>()
        + mesh.indices.len() * std::mem::size_of::<u32>()
        + triangles * 240;

    DecimateStageStats {
        vertices,
        triangles,
        connected_components: roots.len(),
        open_edges,
        non_manifold_edges,
        smsh_bytes,
        vram_geo_blas_bytes,
    }
}

pub fn weld_positions_per_loop_uv(mesh: &Mesh3D, weld_dist_frac: f32) -> (Vec<[f64; 3]>, Vec<Tri>, f64) {
    let in_tris = mesh.indices.len() / 3;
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

    let (v_pos, v_remap): (Vec<[f64; 3]>, Vec<u32>) = if weld_dist_frac > 0.0 {
        let eps = ext * (weld_dist_frac as f64).clamp(1e-7, 0.05);
        let inv_eps = 1.0 / eps;
        let cap = (mesh.vertices.len() / 2).min(4_000_000);
        let mut weld_map: HashMap<(i64, i64, i64), u32> = HashMap::with_capacity(cap);
        let mut v_remap = vec![0u32; mesh.vertices.len()];
        let mut v_sum: Vec<([f64; 3], u32)> = Vec::with_capacity(cap);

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

    let mut tris: Vec<Tri> = Vec::with_capacity(in_tris);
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
    (v_pos, tris, ext)
}

pub fn remove_duplicate_faces(tris: &mut [Tri]) {
    let alive_n = tris.iter().filter(|t| t.alive).count();
    let mut keys: Vec<([u32; 3], u32, bool)> = Vec::with_capacity(alive_n);
    for (ti, t) in tris.iter().enumerate() {
        if !t.alive {
            continue;
        }
        let mut s = t.v;
        let mut parity = false;
        if s[0] > s[1] {
            s.swap(0, 1);
            parity = !parity;
        }
        if s[1] > s[2] {
            s.swap(1, 2);
            parity = !parity;
        }
        if s[0] > s[1] {
            s.swap(0, 1);
            parity = !parity;
        }
        keys.push((s, ti as u32, parity));
    }
    keys.sort_unstable_by_key(|k| k.0);
    let mut i = 0;
    while i < keys.len() {
        let k = keys[i].0;
        let mut j = i + 1;
        while j < keys.len() && keys[j].0 == k {
            j += 1;
        }
        if j - i >= 2 {
            let mut pos_list: Vec<u32> = Vec::new();
            let mut neg_list: Vec<u32> = Vec::new();
            for &(_, ti, par) in &keys[i..j] {
                if par {
                    neg_list.push(ti);
                } else {
                    pos_list.push(ti);
                }
            }
            let pairs = pos_list.len().min(neg_list.len());
            for m in 0..pairs {
                tris[pos_list[m] as usize].alive = false;
                tris[neg_list[m] as usize].alive = false;
            }
            for &ti in pos_list.iter().skip(pairs + 1) {
                tris[ti as usize].alive = false;
            }
            for &ti in neg_list.iter().skip(pairs + 1) {
                tris[ti as usize].alive = false;
            }
        }
        i = j;
    }
}

pub fn split_non_manifold_fans(
    v_pos: &mut Vec<[f64; 3]>,
    tris: &mut [Tri],
    split_pinch_verts: bool,
) -> bool {
    remove_duplicate_faces(tris);
    let nv = v_pos.len();
    let mut edges: Vec<(u64, u32)> = Vec::with_capacity(tris.len() * 3);
    for (ti, t) in tris.iter().enumerate() {
        if !t.alive {
            continue;
        }
        edges.push((edge_key_u64(t.v[0], t.v[1]), ti as u32));
        edges.push((edge_key_u64(t.v[1], t.v[2]), ti as u32));
        edges.push((edge_key_u64(t.v[2], t.v[0]), ti as u32));
    }
    edges.sort_unstable_by_key(|e| e.0);

    let mut nm_vert = vec![split_pinch_verts; nv];
    let mut nm_edge_set: HashSet<u64> = HashSet::new();
    let mut i = 0;
    while i < edges.len() {
        let k = edges[i].0;
        let mut j = i + 1;
        while j < edges.len() && edges[j].0 == k {
            j += 1;
        }
        if j - i > 2 {
            nm_edge_set.insert(k);
            let a = (k >> 32) as usize;
            let b = (k & 0xFFFF_FFFF) as usize;
            nm_vert[a] = true;
            nm_vert[b] = true;
        }
        i = j;
    }
    if nm_edge_set.is_empty() && !split_pinch_verts {
        return false;
    }

    let mut v_tris: HashMap<u32, Vec<u32>> = HashMap::with_capacity(if split_pinch_verts {
        nv
    } else {
        nm_edge_set.len() * 2
    });
    for (ti, t) in tris.iter().enumerate() {
        if !t.alive {
            continue;
        }
        for &vid in &t.v {
            if nm_vert[vid as usize] {
                v_tris.entry(vid).or_default().push(ti as u32);
            }
        }
    }

    let mut adj: Vec<Vec<usize>> = Vec::new();
    let mut visited: Vec<bool> = Vec::new();
    let mut queue: Vec<usize> = Vec::new();
    let mut split_any = false;

    for (vid, inc) in v_tris {
        let m = inc.len();
        if m <= 2 {
            continue;
        }
        adj.clear();
        adj.resize_with(m, Vec::new);
        let mut spoke_map: HashMap<u32, Vec<usize>> = HashMap::with_capacity(m * 2);
        for (li, &ti) in inc.iter().enumerate() {
            let t = &tris[ti as usize];
            for &w in &t.v {
                if w != vid {
                    let ek = edge_key_u64(vid, w);
                    if !nm_edge_set.contains(&ek) {
                        spoke_map.entry(w).or_default().push(li);
                    }
                }
            }
        }
        for list in spoke_map.values() {
            if list.len() == 2 {
                adj[list[0]].push(list[1]);
                adj[list[1]].push(list[0]);
            }
        }

        visited.clear();
        visited.resize(m, false);
        let mut fan_idx = 0usize;
        for start in 0..m {
            if visited[start] {
                continue;
            }
            queue.clear();
            queue.push(start);
            visited[start] = true;
            let mut head = 0;
            while head < queue.len() {
                let cur = queue[head];
                head += 1;
                for &nx in &adj[cur] {
                    if !visited[nx] {
                        visited[nx] = true;
                        queue.push(nx);
                    }
                }
            }
            if fan_idx > 0 {
                split_any = true;
                let mut fnrm = [0.0f64; 3];
                for &li in &queue {
                    let t = &tris[inc[li] as usize];
                    let p0 = v_pos[t.v[0] as usize];
                    let p1 = v_pos[t.v[1] as usize];
                    let p2 = v_pos[t.v[2] as usize];
                    let c = cross3(sub3(p1, p0), sub3(p2, p0));
                    fnrm[0] += c[0];
                    fnrm[1] += c[1];
                    fnrm[2] += c[2];
                }
                let fl = len3(fnrm);
                let mut np = v_pos[vid as usize];
                if fl > 1e-14 {
                    let eps = 3e-5;
                    np[0] += (fnrm[0] / fl) * eps;
                    np[1] += (fnrm[1] / fl) * eps;
                    np[2] += (fnrm[2] / fl) * eps;
                }
                let new_vid = v_pos.len() as u32;
                v_pos.push(np);
                for &li in &queue {
                    let t = &mut tris[inc[li] as usize];
                    for k in 0..3 {
                        if t.v[k] == vid {
                            t.v[k] = new_vid;
                        }
                    }
                }
            }
            fan_idx += 1;
        }
    }
    !nm_edge_set.is_empty() || split_any
}

pub fn clean_non_manifold_edges(v_pos: &mut Vec<[f64; 3]>, tris: &mut [Tri], passes: usize) {
    let split_pinch = tris.len() <= 300_000;
    let had_nm = split_non_manifold_fans(v_pos, tris, split_pinch);
    if !had_nm {
        return;
    }
    remove_duplicate_faces(tris);
    let mut edges: Vec<(u64, u32)> = Vec::new();
    let mut run: Vec<(u32, f64)> = Vec::with_capacity(16);

    for _ in 0..passes {
        edges.clear();
        for (ti, t) in tris.iter().enumerate() {
            if !t.alive {
                continue;
            }
            edges.push((edge_key_u64(t.v[0], t.v[1]), ti as u32));
            edges.push((edge_key_u64(t.v[1], t.v[2]), ti as u32));
            edges.push((edge_key_u64(t.v[2], t.v[0]), ti as u32));
        }
        edges.sort_unstable_by_key(|e| e.0);

        let mut removed = 0usize;
        let mut i = 0;
        while i < edges.len() {
            let k = edges[i].0;
            let mut j = i + 1;
            while j < edges.len() && edges[j].0 == k {
                j += 1;
            }
            if j - i > 2 {
                run.clear();
                for &(_, ti) in &edges[i..j] {
                    let t = &tris[ti as usize];
                    if !t.alive {
                        continue;
                    }
                    let p0 = v_pos[t.v[0] as usize];
                    let p1 = v_pos[t.v[1] as usize];
                    let p2 = v_pos[t.v[2] as usize];
                    let area2 = len3(cross3(sub3(p1, p0), sub3(p2, p0)));
                    run.push((ti, area2));
                }
                if run.len() > 2 {
                    run.sort_by(|a, b| b.1.total_cmp(&a.1));
                    for &(ti, _) in run.iter().skip(2) {
                        if tris[ti as usize].alive {
                            tris[ti as usize].alive = false;
                            removed += 1;
                        }
                    }
                }
            }
            i = j;
        }
        if removed == 0 {
            break;
        }
    }
}

pub fn compact_alive_mesh(v_pos: Vec<[f64; 3]>, tris: Vec<Tri>) -> (Vec<[f64; 3]>, Vec<Tri>) {
    let mut remap = vec![u32::MAX; v_pos.len()];
    let mut new_pos = Vec::with_capacity(v_pos.len() / 2);
    let mut new_tris = Vec::with_capacity(tris.len());
    for mut t in tris {
        if !t.alive {
            continue;
        }
        for k in 0..3 {
            let old = t.v[k] as usize;
            let nid = if remap[old] != u32::MAX {
                remap[old]
            } else {
                let id = new_pos.len() as u32;
                remap[old] = id;
                new_pos.push(v_pos[old]);
                id
            };
            t.v[k] = nid;
        }
        new_tris.push(t);
    }
    (new_pos, new_tris)
}

pub fn filter_components(
    v_pos: &[[f64; 3]],
    tris: &mut [Tri],
    keep_largest_only: bool,
    min_ratio: f32,
) {
    let nv = v_pos.len();
    let nt = tris.len();
    if nt < 16 || nv == 0 {
        return;
    }
    let mut parent: Vec<u32> = (0..nv as u32).collect();
    for t in tris.iter() {
        if !t.alive {
            continue;
        }
        let r0 = find_root(&mut parent, t.v[0]);
        let r1 = find_root(&mut parent, t.v[1]);
        let r2 = find_root(&mut parent, t.v[2]);
        parent[r1 as usize] = r0;
        parent[r2 as usize] = r0;
    }
    let mut counts: HashMap<u32, usize> = HashMap::new();
    let mut total_alive = 0usize;
    for t in tris.iter() {
        if t.alive {
            let r = find_root(&mut parent, t.v[0]);
            *counts.entry(r).or_insert(0) += 1;
            total_alive += 1;
        }
    }
    let Some((&best_root, &max_c)) = counts.iter().max_by_key(|&(_, c)| c) else {
        return;
    };
    if keep_largest_only {
        for t in tris.iter_mut() {
            if t.alive && find_root(&mut parent, t.v[0]) != best_root {
                t.alive = false;
            }
        }
        return;
    }
    let thresh = ((total_alive as f32) * min_ratio.clamp(0.0, 0.5)) as usize;
    let thresh = thresh.min(max_c.saturating_sub(1));
    if thresh == 0 {
        return;
    }
    for t in tris.iter_mut() {
        if t.alive {
            let r = find_root(&mut parent, t.v[0]);
            if counts.get(&r).copied().unwrap_or(0) < thresh {
                t.alive = false;
            }
        }
    }
}

pub fn strip_bottom_shadow_skirt(
    v_pos: &[[f64; 3]],
    tris: &mut [Tri],
    height_frac: f32,
    width_ratio: f32,
) {
    let mut ymin = f64::INFINITY;
    let mut ymax = f64::NEG_INFINITY;
    for t in tris.iter() {
        if !t.alive {
            continue;
        }
        for &vid in &t.v {
            let y = v_pos[vid as usize][1];
            ymin = ymin.min(y);
            ymax = ymax.max(y);
        }
    }
    let sy = (ymax - ymin).max(1e-4);
    let cut_y = ymin + sy * (height_frac.clamp(0.005, 0.12) as f64);
    let ref_lo = ymin + sy * 0.04;
    let ref_hi = ymin + sy * 0.18;

    let mut bot_min = [f64::INFINITY; 2];
    let mut bot_max = [f64::NEG_INFINITY; 2];
    let mut ref_min = [f64::INFINITY; 2];
    let mut ref_max = [f64::NEG_INFINITY; 2];
    for t in tris.iter() {
        if !t.alive {
            continue;
        }
        for &vid in &t.v {
            let p = v_pos[vid as usize];
            if p[1] <= cut_y {
                bot_min[0] = bot_min[0].min(p[0]);
                bot_max[0] = bot_max[0].max(p[0]);
                bot_min[1] = bot_min[1].min(p[2]);
                bot_max[1] = bot_max[1].max(p[2]);
            } else if p[1] >= ref_lo && p[1] <= ref_hi {
                ref_min[0] = ref_min[0].min(p[0]);
                ref_max[0] = ref_max[0].max(p[0]);
                ref_min[1] = ref_min[1].min(p[2]);
                ref_max[1] = ref_max[1].max(p[2]);
            }
        }
    }
    let bot_w = (bot_max[0] - bot_min[0]).max(bot_max[1] - bot_min[1]);
    let ref_w = (ref_max[0] - ref_min[0]).max(ref_max[1] - ref_min[1]);
    if !bot_w.is_finite()
        || !ref_w.is_finite()
        || ref_w < 1e-4
        || bot_w <= ref_w * (width_ratio.max(1.02) as f64)
    {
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

pub fn fill_small_boundary_holes(v_pos: &mut Vec<[f64; 3]>, tris: &mut Vec<Tri>, max_loop_len: usize) {
    let mut edges: Vec<(u64, u32, u8)> = Vec::with_capacity(tris.len() * 3);
    for (ti, t) in tris.iter().enumerate() {
        if !t.alive {
            continue;
        }
        for k in 0..3 {
            let a = t.v[k];
            let b = t.v[(k + 1) % 3];
            edges.push((edge_key_u64(a, b), ti as u32, k as u8));
        }
    }
    edges.sort_unstable_by_key(|e| e.0);

    let mut next_map: HashMap<u32, Vec<(u32, u8, [f32; 2], [f32; 2])>> = HashMap::new();
    let mut i = 0;
    while i < edges.len() {
        let k = edges[i].0;
        let mut j = i + 1;
        while j < edges.len() && edges[j].0 == k {
            j += 1;
        }
        if j - i == 1 {
            let ti = edges[i].1 as usize;
            let slot = edges[i].2 as usize;
            let t = &tris[ti];
            let a = t.v[slot];
            let b = t.v[(slot + 1) % 3];
            let uva = t.uv[slot];
            let uvb = t.uv[(slot + 1) % 3];
            next_map.entry(b).or_default().push((a, t.chart, uvb, uva));
        }
        i = j;
    }
    if next_map.is_empty() {
        return;
    }

    let mut visited_edges: HashSet<(u32, u32)> = HashSet::new();
    let keys: Vec<u32> = next_map.keys().copied().collect();
    for start in keys {
        let Some(outs) = next_map.get(&start) else {
            continue;
        };
        for &(first_next, first_chart, first_uv0, first_uv1) in outs {
            if visited_edges.contains(&(start, first_next)) {
                continue;
            }
            let mut loop_v = vec![start, first_next];
            let mut loop_uv = vec![first_uv0, first_uv1];
            let mut cur = first_next;
            let mut prev = start;
            let mut closed = false;
            visited_edges.insert((start, first_next));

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
                    .find(|&&(nx, _, _, _)| nx != prev && !visited_edges.contains(&(cur, nx)))
                    .or_else(|| cands.iter().find(|&&(nx, _, _, _)| nx == start));
                let Some(&(nx, _, _, uv_nx)) = pick else {
                    break;
                };
                visited_edges.insert((cur, nx));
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
                for m in 0..loop_v.len() {
                    let p = v_pos[loop_v[m] as usize];
                    c_pos[0] += p[0] * inv;
                    c_pos[1] += p[1] * inv;
                    c_pos[2] += p[2] * inv;
                    c_uv[0] += loop_uv[m][0] * inv as f32;
                    c_uv[1] += loop_uv[m][1] * inv as f32;
                }
                let cid = v_pos.len() as u32;
                v_pos.push(c_pos);
                let n = loop_v.len();
                for m in 0..n {
                    let next_m = (m + 1) % n;
                    tris.push(Tri {
                        v: [loop_v[m], loop_v[next_m], cid],
                        uv: [loop_uv[m], loop_uv[next_m], c_uv],
                        chart: first_chart,
                        alive: true,
                    });
                }
            }
        }
    }
}
