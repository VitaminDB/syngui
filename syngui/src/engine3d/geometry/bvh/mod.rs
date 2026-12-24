use super::mesh::Mesh3D;
use crate::engine3d::math::{Aabb, Mat4, Ray, Triangle, Vec3};
use std::collections::HashMap;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, bytemuck::Pod, bytemuck::Zeroable)]
pub struct GpuBvhNode {
    pub aabb_min: [f32; 3],
    pub left_or_first: u32,
    pub aabb_max: [f32; 3],
    pub prim_count: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, bytemuck::Pod, bytemuck::Zeroable)]
pub struct Cwbvh8Node {
    pub origin: [f32; 3],
    pub child_base_idx: u32,
    pub exponent: [u8; 3],
    pub imask: u8,
    pub tri_base_idx: u32,
    pub meta: [u8; 8],
    pub q_min_x: [u8; 8],
    pub q_min_y: [u8; 8],
    pub q_min_z: [u8; 8],
    pub q_max_x: [u8; 8],
    pub q_max_y: [u8; 8],
    pub q_max_z: [u8; 8],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, bytemuck::Pod, bytemuck::Zeroable)]
pub struct GpuTriangle {
    pub v0: [f32; 4],
    pub v1: [f32; 4],
    pub v2: [f32; 4],
    pub n0: [f32; 4],
    pub n1: [f32; 4],
    pub n2: [f32; 4],
    pub t0: [f32; 4],
    pub t1: [f32; 4],
    pub t2: [f32; 4],
    pub uv0_uv1: [f32; 4],
    pub uv2_mat: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, bytemuck::Pod, bytemuck::Zeroable)]
pub struct GpuInstance {
    pub inv_model: [[f32; 4]; 4],
    pub model: [[f32; 4]; 4],
    pub prev_model: [[f32; 4]; 4],
    pub blas_node_offset: u32,
    pub blas_tri_offset: u32,
    pub material_id: u32,
    pub entity_id: u32,
}

#[derive(Clone, Debug, Default)]
pub struct Blas {
    pub nodes: Vec<GpuBvhNode>,
    pub triangles: Vec<GpuTriangle>,
    pub prim_indices: Vec<u32>,
    pub bounds: Aabb,
}

#[derive(Clone, Debug, Default)]
pub struct Tlas {
    pub nodes: Vec<GpuBvhNode>,
    pub instances: Vec<GpuInstance>,
    pub instance_indices: Vec<u32>,
    pub bounds: Aabb,
}

fn compute_coplanar_edge_masks(mesh: &Mesh3D) -> Vec<u32> {
    let tri_count = mesh.indices.len() / 3;
    let mut masks = vec![0u32; tri_count];
    if tri_count == 0 || mesh.vertices.is_empty() {
        return masks;
    }
    let ext = (mesh.bounds.max - mesh.bounds.min).length().max(1e-4);
    let inv_q = 1.0 / (ext * 1e-5).max(1e-6);
    let mut pos_map: HashMap<(i64, i64, i64), u32> = HashMap::with_capacity(mesh.vertices.len());
    let mut v_qid = Vec::with_capacity(mesh.vertices.len());
    let mut next_q = 0u32;
    for v in &mesh.vertices {
        let key = (
            (v.position[0] * inv_q).round() as i64,
            (v.position[1] * inv_q).round() as i64,
            (v.position[2] * inv_q).round() as i64,
        );
        let id = *pos_map.entry(key).or_insert_with(|| {
            let cur = next_q;
            next_q += 1;
            cur
        });
        v_qid.push(id);
    }

    let mut tri_norms = Vec::with_capacity(tri_count);
    let mut edge_map: HashMap<u64, (u32, u8, u8)> = HashMap::with_capacity(tri_count * 3 / 2);
    let cos_thresh = 1.0_f32.to_radians().cos();

    for t in 0..tri_count {
        let i0 = mesh.indices[t * 3] as usize;
        let i1 = mesh.indices[t * 3 + 1] as usize;
        let i2 = mesh.indices[t * 3 + 2] as usize;
        let p0 = mesh.vertices[i0].pos();
        let p1 = mesh.vertices[i1].pos();
        let p2 = mesh.vertices[i2].pos();
        let n = (p1 - p0).cross(p2 - p0).normalize_or(Vec3::Y);
        tri_norms.push(n);

        let q = [v_qid[i0], v_qid[i1], v_qid[i2]];
        let edges = [(q[1], q[2], 0u8), (q[2], q[0], 1u8), (q[0], q[1], 2u8)];
        for (a, b, bit) in edges {
            if a == b {
                continue;
            }
            let (lo, hi) = if a < b { (a, b) } else { (b, a) };
            let ek = ((lo as u64) << 32) | (hi as u64);
            if let Some(entry) = edge_map.get_mut(&ek) {
                if entry.2 == 1 {
                    let other_t = entry.0 as usize;
                    if tri_norms[other_t].dot(n) >= cos_thresh {
                        masks[other_t] |= 1u32 << entry.1;
                        masks[t] |= 1u32 << bit;
                    }
                    entry.2 = 2;
                } else {
                    let other_t = entry.0 as usize;
                    masks[other_t] &= !(1u32 << entry.1);
                    entry.2 = 3;
                }
            } else {
                edge_map.insert(ek, (t as u32, bit, 1));
            }
        }
    }
    masks
}

fn pack_gpu_triangle(mesh: &Mesh3D, t: usize, coplanar_mask: u32) -> (GpuTriangle, Aabb, Vec3) {
    let i0 = mesh.indices[t * 3] as usize;
    let i1 = mesh.indices[t * 3 + 1] as usize;
    let i2 = mesh.indices[t * 3 + 2] as usize;
    let v0 = mesh.vertices[i0];
    let v1 = mesh.vertices[i1];
    let v2 = mesh.vertices[i2];
    let p0 = v0.pos();
    let p1 = v1.pos();
    let p2 = v2.pos();
    let mut b = Aabb::EMPTY;
    b.grow_point(p0);
    b.grow_point(p1);
    b.grow_point(p2);
    let centroid = (p0 + p1 + p2) * (1.0 / 3.0);
    let world_area = (p1 - p0).cross(p2 - p0).length().max(1e-10);
    let du1 = v1.uv[0] - v0.uv[0];
    let dv1 = v1.uv[1] - v0.uv[1];
    let du2 = v2.uv[0] - v0.uv[0];
    let dv2 = v2.uv[1] - v0.uv[1];
    let uv_area = (du1 * dv2 - du2 * dv1).abs();
    let uv_world_scale = (uv_area / world_area).sqrt();
    let tri = GpuTriangle {
        v0: [p0.x, p0.y, p0.z, f32::from_bits(coplanar_mask)],
        v1: [p1.x, p1.y, p1.z, 0.0],
        v2: [p2.x, p2.y, p2.z, 0.0],
        n0: [v0.normal[0], v0.normal[1], v0.normal[2], 0.0],
        n1: [v1.normal[0], v1.normal[1], v1.normal[2], 0.0],
        n2: [v2.normal[0], v2.normal[1], v2.normal[2], 0.0],
        t0: v0.tangent,
        t1: v1.tangent,
        t2: v2.tangent,
        uv0_uv1: [v0.uv[0], v0.uv[1], v1.uv[0], v1.uv[1]],
        uv2_mat: [v2.uv[0], v2.uv[1], uv_world_scale, 0.0],
    };
    (tri, b, centroid)
}

pub fn build_blas_flat(mesh: &Mesh3D) -> Blas {
    let tri_count = mesh.indices.len() / 3;
    if tri_count == 0 {
        return Blas::default();
    }
    let coplanar_masks = compute_coplanar_edge_masks(mesh);
    let mut triangles = Vec::with_capacity(tri_count);
    let mut bounds = Aabb::EMPTY;
    for t in 0..tri_count {
        let (tri, b, _) = pack_gpu_triangle(mesh, t, coplanar_masks[t]);
        bounds.grow_point(b.min);
        bounds.grow_point(b.max);
        triangles.push(tri);
    }
    let root = GpuBvhNode {
        aabb_min: bounds.min.to_array(),
        left_or_first: 0,
        aabb_max: bounds.max.to_array(),
        prim_count: tri_count as u32,
    };
    Blas {
        nodes: vec![root],
        triangles,
        prim_indices: (0..tri_count as u32).collect(),
        bounds,
    }
}

pub fn build_blas_sah(mesh: &Mesh3D) -> Blas {
    let tri_count = mesh.indices.len() / 3;
    if tri_count == 0 {
        return Blas::default();
    }

    let coplanar_masks = compute_coplanar_edge_masks(mesh);
    let mut triangles = Vec::with_capacity(tri_count);
    let mut centroids = Vec::with_capacity(tri_count);
    let mut tri_aabbs = Vec::with_capacity(tri_count);
    let mut prim_indices: Vec<u32> = (0..tri_count as u32).collect();

    for t in 0..tri_count {
        let (tri, b, c) = pack_gpu_triangle(mesh, t, coplanar_masks[t]);
        tri_aabbs.push(b);
        centroids.push(c);
        triangles.push(tri);
    }

    let mut nodes = Vec::with_capacity(tri_count * 2);
    nodes.push(GpuBvhNode::default());
    subdivide_bvh(
        0,
        0,
        tri_count,
        &mut nodes,
        &mut prim_indices,
        &tri_aabbs,
        &centroids,
    );

    let ordered_tris: Vec<GpuTriangle> = prim_indices
        .iter()
        .map(|&idx| triangles[idx as usize])
        .collect();
    let bounds = Aabb::new(
        Vec3::from_array(nodes[0].aabb_min),
        Vec3::from_array(nodes[0].aabb_max),
    );
    Blas {
        nodes,
        triangles: ordered_tris,
        prim_indices,
        bounds,
    }
}

pub fn refit_blas(blas: &mut Blas, mesh: &Mesh3D) {
    if blas.nodes.is_empty() {
        return;
    }
    for (slot, &orig_tri) in blas.prim_indices.iter().enumerate() {
        let base = orig_tri as usize * 3;
        if base + 2 >= mesh.indices.len() {
            continue;
        }
        let v0 = mesh.vertices[mesh.indices[base] as usize];
        let v1 = mesh.vertices[mesh.indices[base + 1] as usize];
        let v2 = mesh.vertices[mesh.indices[base + 2] as usize];
        let t = &mut blas.triangles[slot];
        t.v0 = [v0.position[0], v0.position[1], v0.position[2], t.v0[3]];
        t.v1 = [v1.position[0], v1.position[1], v1.position[2], t.v1[3]];
        t.v2 = [v2.position[0], v2.position[1], v2.position[2], t.v2[3]];
        t.n0 = [v0.normal[0], v0.normal[1], v0.normal[2], t.n0[3]];
        t.n1 = [v1.normal[0], v1.normal[1], v1.normal[2], t.n1[3]];
        t.n2 = [v2.normal[0], v2.normal[1], v2.normal[2], t.n2[3]];
        t.t0 = v0.tangent;
        t.t1 = v1.tangent;
        t.t2 = v2.tangent;
    }

    for i in (0..blas.nodes.len()).rev() {
        let node = blas.nodes[i];
        let mut b = Aabb::EMPTY;
        if node.prim_count > 0 {
            let start = node.left_or_first as usize;
            let end = start + node.prim_count as usize;
            for t in &blas.triangles[start..end] {
                b.grow_point(Vec3::new(t.v0[0], t.v0[1], t.v0[2]));
                b.grow_point(Vec3::new(t.v1[0], t.v1[1], t.v1[2]));
                b.grow_point(Vec3::new(t.v2[0], t.v2[1], t.v2[2]));
            }
        } else {
            let l = blas.nodes[node.left_or_first as usize];
            let r = blas.nodes[node.left_or_first as usize + 1];
            b = Aabb::new(Vec3::from_array(l.aabb_min), Vec3::from_array(l.aabb_max))
                .union(Aabb::new(Vec3::from_array(r.aabb_min), Vec3::from_array(r.aabb_max)));
        }
        blas.nodes[i].aabb_min = b.min.to_array();
        blas.nodes[i].aabb_max = b.max.to_array();
    }
    blas.bounds = Aabb::new(
        Vec3::from_array(blas.nodes[0].aabb_min),
        Vec3::from_array(blas.nodes[0].aabb_max),
    );
}

pub fn apply_vertex_colors_to_blas(blas: &mut Blas, mesh: &Mesh3D, colors: Option<&[[u8; 4]]>) {
    let pack = |c: [u8; 4]| f32::from_bits(u32::from_le_bytes(c));
    for (slot, &orig_tri) in blas.prim_indices.iter().enumerate() {
        let base = orig_tri as usize * 3;
        if base + 2 >= mesh.indices.len() {
            continue;
        }
        let t = &mut blas.triangles[slot];
        if let Some(cols) = colors {
            let i0 = mesh.indices[base] as usize;
            let i1 = mesh.indices[base + 1] as usize;
            let i2 = mesh.indices[base + 2] as usize;
            let c0 = cols.get(i0).copied().unwrap_or([255, 255, 255, 255]);
            let c1 = cols.get(i1).copied().unwrap_or([255, 255, 255, 255]);
            let c2 = cols.get(i2).copied().unwrap_or([255, 255, 255, 255]);
            t.n0[3] = pack(c0);
            t.n1[3] = pack(c1);
            t.n2[3] = pack(c2);
            t.uv2_mat[3] = 1.0;
        } else {
            t.n0[3] = 0.0;
            t.n1[3] = 0.0;
            t.n2[3] = 0.0;
            t.uv2_mat[3] = 0.0;
        }
    }
}

pub fn build_tlas_sah(instances: Vec<GpuInstance>, instance_aabbs: &[Aabb]) -> Tlas {
    let count = instances.len();
    if count == 0 {
        return Tlas::default();
    }
    let centroids: Vec<Vec3> = instance_aabbs.iter().map(|b| b.center()).collect();
    let mut order: Vec<u32> = (0..count as u32).collect();
    let mut nodes = Vec::with_capacity(count * 2);
    nodes.push(GpuBvhNode::default());
    subdivide_bvh(0, 0, count, &mut nodes, &mut order, instance_aabbs, &centroids);
    let ordered_instances: Vec<GpuInstance> =
        order.iter().map(|&idx| instances[idx as usize]).collect();
    let bounds = Aabb::new(
        Vec3::from_array(nodes[0].aabb_min),
        Vec3::from_array(nodes[0].aabb_max),
    );
    Tlas {
        nodes,
        instances: ordered_instances,
        instance_indices: order,
        bounds,
    }
}

pub fn transform_aabb(local: Aabb, model: &Mat4) -> Aabb {
    let mut out = Aabb::EMPTY;
    let xs = [local.min.x, local.max.x];
    let ys = [local.min.y, local.max.y];
    let zs = [local.min.z, local.max.z];
    for &x in &xs {
        for &y in &ys {
            for &z in &zs {
                out.grow_point(model.transform_point3(Vec3::new(x, y, z)));
            }
        }
    }
    out
}

fn subdivide_bvh(
    node_idx: usize,
    first: usize,
    count: usize,
    nodes: &mut Vec<GpuBvhNode>,
    indices: &mut [u32],
    aabbs: &[Aabb],
    centroids: &[Vec3],
) {
    let mut bounds = Aabb::EMPTY;
    let mut c_bounds = Aabb::EMPTY;
    for i in first..(first + count) {
        let p = indices[i] as usize;
        bounds = bounds.union(aabbs[p]);
        c_bounds.grow_point(centroids[p]);
    }
    nodes[node_idx].aabb_min = bounds.min.to_array();
    nodes[node_idx].aabb_max = bounds.max.to_array();

    if count <= 2 {
        nodes[node_idx].left_or_first = first as u32;
        nodes[node_idx].prim_count = count as u32;
        return;
    }

    const BINS: usize = 12;
    let parent_area = bounds.surface_area().max(1e-12);
    let mut best_cost = count as f32;
    let mut best_axis = 0usize;
    let mut best_split = 0.0f32;
    let mut found = false;

    for axis in 0..3 {
        let c_min = c_bounds.min[axis];
        let c_max = c_bounds.max[axis];
        let extent = c_max - c_min;
        if extent < 1e-6 {
            continue;
        }
        let mut bin_bounds = [Aabb::EMPTY; BINS];
        let mut bin_counts = [0u32; BINS];
        let scale = BINS as f32 / extent;
        for i in first..(first + count) {
            let p = indices[i] as usize;
            let b = (((centroids[p][axis] - c_min) * scale) as usize).min(BINS - 1);
            bin_counts[b] += 1;
            bin_bounds[b] = bin_bounds[b].union(aabbs[p]);
        }

        let mut left_area = [0.0f32; BINS - 1];
        let mut left_cnt = [0u32; BINS - 1];
        let mut acc_b = Aabb::EMPTY;
        let mut acc_c = 0u32;
        for i in 0..(BINS - 1) {
            acc_c += bin_counts[i];
            acc_b = acc_b.union(bin_bounds[i]);
            left_cnt[i] = acc_c;
            left_area[i] = acc_b.surface_area();
        }

        acc_b = Aabb::EMPTY;
        acc_c = 0;
        for i in (1..BINS).rev() {
            acc_c += bin_counts[i];
            acc_b = acc_b.union(bin_bounds[i]);
            let right_area = acc_b.surface_area();
            let lc = left_cnt[i - 1];
            if lc == 0 || acc_c == 0 {
                continue;
            }
            let cost = 0.25 + (lc as f32 * left_area[i - 1] + acc_c as f32 * right_area) / parent_area;
            if cost < best_cost {
                best_cost = cost;
                best_axis = axis;
                best_split = c_min + (i as f32 / BINS as f32) * extent;
                found = true;
            }
        }
    }

    if !found {
        nodes[node_idx].left_or_first = first as u32;
        nodes[node_idx].prim_count = count as u32;
        return;
    }

    let mut i = first;
    let mut j = first + count - 1;
    while i <= j {
        if centroids[indices[i] as usize][best_axis] < best_split {
            i += 1;
        } else {
            indices.swap(i, j);
            if j == 0 {
                break;
            }
            j -= 1;
        }
    }

    let left_count = i - first;
    if left_count == 0 || left_count == count {
        let mid = first + count / 2;
        let left_idx = nodes.len();
        nodes.push(GpuBvhNode::default());
        nodes.push(GpuBvhNode::default());
        nodes[node_idx].left_or_first = left_idx as u32;
        nodes[node_idx].prim_count = 0;
        subdivide_bvh(left_idx, first, mid - first, nodes, indices, aabbs, centroids);
        subdivide_bvh(
            left_idx + 1,
            mid,
            first + count - mid,
            nodes,
            indices,
            aabbs,
            centroids,
        );
        return;
    }

    let left_idx = nodes.len();
    nodes.push(GpuBvhNode::default());
    nodes.push(GpuBvhNode::default());
    nodes[node_idx].left_or_first = left_idx as u32;
    nodes[node_idx].prim_count = 0;

    subdivide_bvh(left_idx, first, left_count, nodes, indices, aabbs, centroids);
    subdivide_bvh(
        left_idx + 1,
        i,
        count - left_count,
        nodes,
        indices,
        aabbs,
        centroids,
    );
}

pub fn build_cwbvh8(blas: &Blas) -> Vec<Cwbvh8Node> {
    if blas.nodes.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut queue = vec![0usize];
    let mut out_idx = 0usize;
    out.push(Cwbvh8Node::default());

    while out_idx < queue.len() {
        let bvh_idx = queue[out_idx];
        let root = blas.nodes[bvh_idx];
        let mut children = Vec::with_capacity(8);
        if root.prim_count > 0 {
            children.push(bvh_idx);
        } else {
            children.push(root.left_or_first as usize);
            children.push(root.left_or_first as usize + 1);
            while children.len() < 8 {
                let expand = children
                    .iter()
                    .enumerate()
                    .filter(|(_, &ci)| blas.nodes[ci].prim_count == 0)
                    .max_by(|(_, &a), (_, &b)| {
                        let aa = Aabb::new(
                            Vec3::from_array(blas.nodes[a].aabb_min),
                            Vec3::from_array(blas.nodes[a].aabb_max),
                        )
                        .surface_area();
                        let ab = Aabb::new(
                            Vec3::from_array(blas.nodes[b].aabb_min),
                            Vec3::from_array(blas.nodes[b].aabb_max),
                        )
                        .surface_area();
                        aa.total_cmp(&ab)
                    })
                    .map(|(idx, _)| idx);
                let Some(pos) = expand else { break };
                let ci = children.remove(pos);
                let cnode = blas.nodes[ci];
                children.push(cnode.left_or_first as usize);
                children.push(cnode.left_or_first as usize + 1);
            }
        }

        let pmin = Vec3::from_array(root.aabb_min);
        let pmax = Vec3::from_array(root.aabb_max);
        let ext = (pmax - pmin).max(Vec3::splat(1e-6));
        let mut exp = [0u8; 3];
        let mut inv_scale = [1.0f32; 3];
        for axis in 0..3 {
            let e = (ext[axis] / 255.0).log2().ceil() as i32;
            let biased = (e + 127).clamp(1, 254) as u8;
            exp[axis] = biased;
            let step = f32::from_bits((biased as u32) << 23);
            inv_scale[axis] = 1.0 / step.max(1e-20);
        }

        let child_base_idx = queue.len() as u32;
        let mut node = Cwbvh8Node {
            origin: pmin.to_array(),
            child_base_idx,
            exponent: exp,
            imask: 0,
            tri_base_idx: 0,
            meta: [0; 8],
            q_min_x: [0; 8],
            q_min_y: [0; 8],
            q_min_z: [0; 8],
            q_max_x: [0; 8],
            q_max_y: [0; 8],
            q_max_z: [0; 8],
        };

        let mut internal_slot = 0u8;
        for (slot, &ci) in children.iter().enumerate().take(8) {
            let cn = blas.nodes[ci];
            let cmin = Vec3::from_array(cn.aabb_min);
            let cmax = Vec3::from_array(cn.aabb_max);
            node.q_min_x[slot] = ((cmin.x - pmin.x) * inv_scale[0]).floor().clamp(0.0, 255.0) as u8;
            node.q_min_y[slot] = ((cmin.y - pmin.y) * inv_scale[1]).floor().clamp(0.0, 255.0) as u8;
            node.q_min_z[slot] = ((cmin.z - pmin.z) * inv_scale[2]).floor().clamp(0.0, 255.0) as u8;
            node.q_max_x[slot] = ((cmax.x - pmin.x) * inv_scale[0]).ceil().clamp(0.0, 255.0) as u8;
            node.q_max_y[slot] = ((cmax.y - pmin.y) * inv_scale[1]).ceil().clamp(0.0, 255.0) as u8;
            node.q_max_z[slot] = ((cmax.z - pmin.z) * inv_scale[2]).ceil().clamp(0.0, 255.0) as u8;

            if cn.prim_count == 0 {
                node.imask |= 1u8 << slot;
                node.meta[slot] = 0x20 | (24 + internal_slot);
                internal_slot += 1;
                queue.push(ci);
                out.push(Cwbvh8Node::default());
            } else {
                node.tri_base_idx = cn.left_or_first;
                let cnt = cn.prim_count.min(3) as u8;
                node.meta[slot] = (cnt << 5) | (slot as u8);
            }
        }

        out[out_idx] = node;
        out_idx += 1;
    }

    out
}

impl Blas {
    pub fn intersect_ray(&self, ray: &Ray, t_max: f32) -> Option<(f32, u32, f32, f32)> {
        if self.nodes.is_empty() {
            return None;
        }
        let inv_dir = Vec3::new(
            1.0 / if ray.direction.x.abs() < 1e-12 { 1e-12 } else { ray.direction.x },
            1.0 / if ray.direction.y.abs() < 1e-12 { 1e-12 } else { ray.direction.y },
            1.0 / if ray.direction.z.abs() < 1e-12 { 1e-12 } else { ray.direction.z },
        );
        let mut stack = [0u32; 64];
        let mut sp = 0usize;
        stack[0] = 0;
        let mut best_t = t_max;
        let mut best_hit = None;

        while sp < 64 {
            let idx = stack[sp] as usize;
            let node = self.nodes[idx];
            let aabb = Aabb::new(
                Vec3::from_array(node.aabb_min),
                Vec3::from_array(node.aabb_max),
            );
            if aabb.intersect_ray(ray.origin, inv_dir, best_t).is_none() {
                if sp == 0 {
                    break;
                }
                sp -= 1;
                continue;
            }
            if node.prim_count > 0 {
                let first = node.left_or_first as usize;
                let end = first + node.prim_count as usize;
                for ti in first..end {
                    let t = &self.triangles[ti];
                    let tri = Triangle {
                        a: Vec3::new(t.v0[0], t.v0[1], t.v0[2]),
                        b: Vec3::new(t.v1[0], t.v1[1], t.v1[2]),
                        c: Vec3::new(t.v2[0], t.v2[1], t.v2[2]),
                    };
                    if let Some((ht, u, v)) = tri.intersect_ray(ray, best_t) {
                        best_t = ht;
                        best_hit = Some((ht, ti as u32, u, v));
                    }
                }
                if sp == 0 {
                    break;
                }
                sp -= 1;
            } else {
                let l = node.left_or_first;
                let r = l + 1;
                stack[sp] = r;
                if sp + 1 < 64 {
                    sp += 1;
                    stack[sp] = l;
                }
            }
        }
        best_hit
    }
}
