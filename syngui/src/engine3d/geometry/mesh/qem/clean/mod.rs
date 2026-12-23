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
    let mut edge_counts: HashMap<(u32, u32), u32> = HashMap::with_capacity(triangles * 3 / 2);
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
        for (u, v) in [(a, b), (b, c), (c, a)] {
            let ek = if u < v { (u, v) } else { (v, u) };
            *edge_counts.entry(ek).or_insert(0) += 1;
        }
    }

    let mut roots = HashSet::new();
    for tri in mesh.indices.chunks_exact(3) {
        roots.insert(find_root(&mut parent, v_w[tri[0] as usize]));
    }
    let mut open_edges = 0usize;
    let mut non_manifold_edges = 0usize;
    for &cnt in edge_counts.values() {
        if cnt == 1 {
            open_edges += 1;
        } else if cnt > 2 {
            non_manifold_edges += 1;
        }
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

pub fn weld_positions_per_loop_uv(mesh: &Mesh3D, weld_dist_frac: f32) -> (Vec<[f64; 3]>, Vec<Tri>) {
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
        let mut weld_map: HashMap<(i64, i64, i64), u32> =
            HashMap::with_capacity((mesh.vertices.len() / 2).min(4_000_000));
        let mut v_remap = vec![0u32; mesh.vertices.len()];
        let mut v_sum: Vec<([f64; 3], u32)> =
            Vec::with_capacity((mesh.vertices.len() / 2).min(4_000_000));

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

    let mut seen_faces: HashSet<[u32; 3]> = HashSet::with_capacity(in_tris.min(2_000_000));
    let mut tris: Vec<Tri> = Vec::with_capacity(in_tris.min(2_000_000) + 512);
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
        let mut sorted = [a, b, c];
        if sorted[0] > sorted[1] {
            sorted.swap(0, 1);
        }
        if sorted[1] > sorted[2] {
            sorted.swap(1, 2);
        }
        if sorted[0] > sorted[1] {
            sorted.swap(0, 1);
        }
        if !seen_faces.insert(sorted) {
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
    (v_pos, tris)
}

pub fn clean_non_manifold_edges(v_pos: &[[f64; 3]], tris: &mut [Tri], passes: usize) {
    for _ in 0..passes {
        let mut edge_faces: HashMap<(u32, u32), Vec<(usize, f64)>> =
            HashMap::with_capacity(tris.len());
        for (ti, t) in tris.iter().enumerate() {
            if !t.alive {
                continue;
            }
            let p0 = v_pos[t.v[0] as usize];
            let p1 = v_pos[t.v[1] as usize];
            let p2 = v_pos[t.v[2] as usize];
            let area2 = len3(cross3(sub3(p1, p0), sub3(p2, p0)));
            for k in 0..3 {
                let a = t.v[k];
                let b = t.v[(k + 1) % 3];
                let ek = if a < b { (a, b) } else { (b, a) };
                edge_faces.entry(ek).or_default().push((ti, area2));
            }
        }
        let mut removed = 0usize;
        for faces in edge_faces.values_mut() {
            if faces.len() <= 2 {
                continue;
            }
            faces.sort_by(|a, b| b.1.total_cmp(&a.1));
            for &(ti, _) in faces.iter().skip(2) {
                if tris[ti].alive {
                    tris[ti].alive = false;
                    removed += 1;
                }
            }
        }
        if removed == 0 {
            break;
        }
    }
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
