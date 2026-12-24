use crate::engine3d::geometry::{Blas, Mesh3D, MeshLibrary};
use crate::engine3d::math::Mat4;
use crate::engine3d::render::gpu_scene::GpuSceneBuffers;
use std::collections::{HashMap, VecDeque};
use wgpu::util::DeviceExt;

const GPU_SKIN_BLAS_WGSL: &str = r#"
struct SkinVertexIn {
    pos: vec4<f32>,
    norm: vec4<f32>,
    tangent: vec4<f32>,
    uv: vec4<f32>,
    joints: vec4<u32>,
    weights: vec4<f32>,
};

struct GpuTriangle {
    v0: vec4<f32>,
    v1: vec4<f32>,
    v2: vec4<f32>,
    n0: vec4<f32>,
    n1: vec4<f32>,
    n2: vec4<f32>,
    t0: vec4<f32>,
    t1: vec4<f32>,
    t2: vec4<f32>,
    uv0_uv1: vec4<f32>,
    uv2_mat: vec4<f32>,
};

struct GpuBvhNode {
    aabb_min: vec3<f32>,
    left_or_first: u32,
    aabb_max: vec3<f32>,
    prim_count: u32,
};

struct SkinBlasParams {
    tri_offset: u32,
    tri_count: u32,
    node_offset: u32,
    level_offset: u32,
    level_count: u32,
    _p0: u32,
    _p1: u32,
    _p2: u32,
};

@group(0) @binding(0) var<uniform> params: SkinBlasParams;
@group(0) @binding(1) var<storage, read> joints_mat: array<mat4x4<f32>>;
@group(0) @binding(2) var<storage, read> verts_in: array<SkinVertexIn>;
@group(0) @binding(3) var<storage, read> tri_indices: array<vec4<u32>>;
@group(0) @binding(4) var<storage, read> level_nodes: array<u32>;
@group(0) @binding(5) var<storage, read_write> triangles: array<GpuTriangle>;
@group(0) @binding(6) var<storage, read_write> blas_nodes: array<GpuBvhNode>;
@group(0) @binding(7) var<storage, read_write> rt_pos: array<vec4<f32>>;

struct SkinnedVert {
    p: vec3<f32>,
    n: vec3<f32>,
    t: vec4<f32>,
};

fn skin_vertex(idx: u32) -> SkinnedVert {
    let v = verts_in[idx];
    let m = joints_mat[v.joints.x] * v.weights.x
        + joints_mat[v.joints.y] * v.weights.y
        + joints_mat[v.joints.z] * v.weights.z
        + joints_mat[v.joints.w] * v.weights.w;
    let p = (m * vec4<f32>(v.pos.xyz, 1.0)).xyz;
    let n_raw = (m * vec4<f32>(v.norm.xyz, 0.0)).xyz;
    let n_len = length(n_raw);
    let n = select(vec3<f32>(0.0, 1.0, 0.0), n_raw / n_len, n_len > 1e-6);
    let t_raw = (m * vec4<f32>(v.tangent.xyz, 0.0)).xyz;
    let t_proj = t_raw - n * dot(n, t_raw);
    let t_len = length(t_proj);
    let t = select(vec3<f32>(1.0, 0.0, 0.0), t_proj / t_len, t_len > 1e-6);
    return SkinnedVert(p, n, vec4<f32>(t, v.tangent.w));
}

@compute @workgroup_size(128, 1, 1)
fn cs_skin_tris(@builtin(global_invocation_id) gid: vec3<u32>) {
    let tid = gid.x;
    if tid >= params.tri_count {
        return;
    }
    let idx = tri_indices[tid];
    let s0 = skin_vertex(idx.x);
    let s1 = skin_vertex(idx.y);
    let s2 = skin_vertex(idx.z);
    let dst = params.tri_offset + tid;
    triangles[dst].v0 = vec4<f32>(s0.p, triangles[dst].v0.w);
    triangles[dst].v1 = vec4<f32>(s1.p, triangles[dst].v1.w);
    triangles[dst].v2 = vec4<f32>(s2.p, triangles[dst].v2.w);
    triangles[dst].n0 = vec4<f32>(s0.n, triangles[dst].n0.w);
    triangles[dst].n1 = vec4<f32>(s1.n, triangles[dst].n1.w);
    triangles[dst].n2 = vec4<f32>(s2.n, triangles[dst].n2.w);
    triangles[dst].t0 = s0.t;
    triangles[dst].t1 = s1.t;
    triangles[dst].t2 = s2.t;
    if params._p0 != 0u {
        let base_v = dst * 3u;
        rt_pos[base_v] = vec4<f32>(s0.p, 1.0);
        rt_pos[base_v + 1u] = vec4<f32>(s1.p, 1.0);
        rt_pos[base_v + 2u] = vec4<f32>(s2.p, 1.0);
    }
}

@compute @workgroup_size(64, 1, 1)
fn cs_refit_blas_level(@builtin(global_invocation_id) gid: vec3<u32>) {
    let i = gid.x;
    if i >= params.level_count {
        return;
    }
    let local_n = level_nodes[params.level_offset + i];
    let n_idx = params.node_offset + local_n;
    var node = blas_nodes[n_idx];
    var bmin = vec3<f32>(1e30, 1e30, 1e30);
    var bmax = vec3<f32>(-1e30, -1e30, -1e30);
    if node.prim_count > 0u {
        let first = params.tri_offset + node.left_or_first;
        for (var k = 0u; k < node.prim_count; k = k + 1u) {
            let tri = triangles[first + k];
            bmin = min(bmin, min(tri.v0.xyz, min(tri.v1.xyz, tri.v2.xyz)));
            bmax = max(bmax, max(tri.v0.xyz, max(tri.v1.xyz, tri.v2.xyz)));
        }
    } else {
        let l = blas_nodes[params.node_offset + node.left_or_first];
        let r = blas_nodes[params.node_offset + node.left_or_first + 1u];
        bmin = min(l.aabb_min, r.aabb_min);
        bmax = max(l.aabb_max, r.aabb_max);
    }
    node.aabb_min = bmin;
    node.aabb_max = bmax;
    blas_nodes[n_idx] = node;
}
"#;

#[repr(C)]
#[derive(Clone, Copy, Default, bytemuck::Pod, bytemuck::Zeroable)]
struct SkinBlasParams {
    tri_offset: u32,
    tri_count: u32,
    node_offset: u32,
    level_offset: u32,
    level_count: u32,
    _p0: u32,
    _p1: u32,
    _p2: u32,
}

struct GpuSkinnedBlasEntry {
    mesh_rev: u64,
    uploaded_skin_rev: u64,
    tri_offset: u32,
    tri_count: u32,
    node_offset: u32,
    joints_buf: wgpu::Buffer,
    _verts_in_buf: wgpu::Buffer,
    _tri_indices_buf: wgpu::Buffer,
    _level_nodes_buf: wgpu::Buffer,
    level_ranges: Vec<(u32, u32)>,
    _level_param_bufs: Vec<wgpu::Buffer>,
    level_bgs: Vec<wgpu::BindGroup>,
    _tri_param_buf: wgpu::Buffer,
    tri_bg: wgpu::BindGroup,
}

fn build_blas_levels(blas: &Blas) -> (Vec<u32>, Vec<(u32, u32)>) {
    if blas.nodes.is_empty() {
        return (Vec::new(), Vec::new());
    }
    let mut by_depth: Vec<Vec<u32>> = Vec::new();
    let mut q = VecDeque::new();
    q.push_back((0u32, 0usize));
    while let Some((nid, depth)) = q.pop_front() {
        if depth >= by_depth.len() {
            by_depth.resize(depth + 1, Vec::new());
        }
        by_depth[depth].push(nid);
        let node = blas.nodes[nid as usize];
        if node.prim_count == 0 {
            let l = node.left_or_first;
            let r = l + 1;
            if (l as usize) < blas.nodes.len() {
                q.push_back((l, depth + 1));
            }
            if (r as usize) < blas.nodes.len() {
                q.push_back((r, depth + 1));
            }
        }
    }
    let mut flat = Vec::with_capacity(blas.nodes.len());
    let mut ranges = Vec::with_capacity(by_depth.len());
    for level in by_depth.into_iter().rev() {
        let off = flat.len() as u32;
        let cnt = level.len() as u32;
        flat.extend_from_slice(&level);
        ranges.push((off, cnt));
    }
    (flat, ranges)
}

pub struct GpuSkinBlasPipeline {
    bgl: wgpu::BindGroupLayout,
    skin_tris_pipe: wgpu::ComputePipeline,
    refit_level_pipe: wgpu::ComputePipeline,
    entries: HashMap<usize, GpuSkinnedBlasEntry>,
}

impl GpuSkinBlasPipeline {
    pub fn new(device: &wgpu::Device) -> Self {
        let uniform = |binding: u32| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        };
        let ro = |binding: u32| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Storage { read_only: true },
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        };
        let rw = |binding: u32| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Storage { read_only: false },
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        };
        let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("e3d_skin_blas_bgl"),
            entries: &[uniform(0), ro(1), ro(2), ro(3), ro(4), rw(5), rw(6), rw(7)],
        });
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("e3d_skin_blas_mod"),
            source: wgpu::ShaderSource::Wgsl(GPU_SKIN_BLAS_WGSL.into()),
        });
        let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("e3d_skin_blas_pl"),
            bind_group_layouts: &[&bgl],
            immediate_size: 0,
        });
        let skin_tris_pipe = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("e3d_skin_tris_pipe"),
            layout: Some(&pl),
            module: &module,
            entry_point: Some("cs_skin_tris"),
            compilation_options: Default::default(),
            cache: None,
        });
        let refit_level_pipe = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("e3d_refit_blas_level_pipe"),
            layout: Some(&pl),
            module: &module,
            entry_point: Some("cs_refit_blas_level"),
            compilation_options: Default::default(),
            cache: None,
        });
        Self {
            bgl,
            skin_tris_pipe,
            refit_level_pipe,
            entries: HashMap::new(),
        }
    }

    pub fn invalidate(&mut self) {
        self.entries.clear();
    }

    fn build_bg(
        device: &wgpu::Device,
        bgl: &wgpu::BindGroupLayout,
        param_buf: &wgpu::Buffer,
        joints_buf: &wgpu::Buffer,
        verts_in_buf: &wgpu::Buffer,
        tri_indices_buf: &wgpu::Buffer,
        level_nodes_buf: &wgpu::Buffer,
        scene_buffers: &GpuSceneBuffers,
    ) -> wgpu::BindGroup {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("e3d_skin_blas_bg"),
            layout: bgl,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: param_buf.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: joints_buf.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 2, resource: verts_in_buf.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 3, resource: tri_indices_buf.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 4, resource: level_nodes_buf.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 5, resource: scene_buffers.tri_buf.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 6, resource: scene_buffers.blas_buf.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 7, resource: scene_buffers.hw_rt.rt_pos_buf.as_entire_binding() },
            ],
        })
    }

    fn build_entry(
        &self,
        device: &wgpu::Device,
        mesh: &Mesh3D,
        blas: &Blas,
        node_offset: u32,
        tri_offset: u32,
        scene_buffers: &GpuSceneBuffers,
    ) -> Option<GpuSkinnedBlasEntry> {
        let skin = mesh.skin.as_ref()?;
        let nv = mesh.vertices.len().min(skin.weights.len());
        if nv == 0 || blas.prim_indices.is_empty() {
            return None;
        }
        let mut verts_in = Vec::with_capacity(nv);
        for i in 0..nv {
            let v = mesh.vertices[i];
            let w = skin.weights[i];
            verts_in.push(super::GpuSkinVertexIn {
                pos: [v.position[0], v.position[1], v.position[2], 1.0],
                norm: [v.normal[0], v.normal[1], v.normal[2], 0.0],
                tangent: v.tangent,
                uv: [v.uv[0], v.uv[1], 0.0, 0.0],
                joints: [
                    w.joints[0] as u32,
                    w.joints[1] as u32,
                    w.joints[2] as u32,
                    w.joints[3] as u32,
                ],
                weights: w.weights,
            });
        }
        let mut tri_indices: Vec<[u32; 4]> = Vec::with_capacity(blas.prim_indices.len());
        for &orig_tri in &blas.prim_indices {
            let b = orig_tri as usize * 3;
            if b + 2 < mesh.indices.len() {
                tri_indices.push([mesh.indices[b], mesh.indices[b + 1], mesh.indices[b + 2], 0]);
            } else {
                tri_indices.push([0, 0, 0, 0]);
            }
        }
        let hw_rt = scene_buffers.hw_rt.enabled;
        let (level_nodes, level_ranges) = if hw_rt {
            (vec![0u32], Vec::new())
        } else {
            build_blas_levels(blas)
        };
        let joints_init: Vec<[[f32; 4]; 4]> = if skin.bone_matrices.is_empty() {
            vec![Mat4::IDENTITY.cols]
        } else {
            skin.bone_matrices.iter().map(|m| m.cols).collect()
        };

        let joints_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("e3d_skin_blas_joints"),
            contents: bytemuck::cast_slice(&joints_init),
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        });
        let verts_in_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("e3d_skin_blas_verts"),
            contents: bytemuck::cast_slice(&verts_in),
            usage: wgpu::BufferUsages::STORAGE,
        });
        let tri_indices_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("e3d_skin_blas_tri_idx"),
            contents: bytemuck::cast_slice(&tri_indices),
            usage: wgpu::BufferUsages::STORAGE,
        });
        let level_nodes_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("e3d_skin_blas_levels"),
            contents: bytemuck::cast_slice(&level_nodes),
            usage: wgpu::BufferUsages::STORAGE,
        });

        let tri_count = tri_indices.len() as u32;
        let tri_params = SkinBlasParams {
            tri_offset,
            tri_count,
            node_offset,
            level_offset: 0,
            level_count: 0,
            _p0: if scene_buffers.hw_rt.enabled { 1 } else { 0 },
            _p1: 0,
            _p2: 0,
        };
        let tri_param_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("e3d_skin_blas_tri_p"),
            contents: bytemuck::bytes_of(&tri_params),
            usage: wgpu::BufferUsages::UNIFORM,
        });
        let tri_bg = Self::build_bg(
            device,
            &self.bgl,
            &tri_param_buf,
            &joints_buf,
            &verts_in_buf,
            &tri_indices_buf,
            &level_nodes_buf,
            scene_buffers,
        );

        let mut level_param_bufs = Vec::with_capacity(level_ranges.len());
        let mut level_bgs = Vec::with_capacity(level_ranges.len());
        for &(lo, lc) in &level_ranges {
            let lp = SkinBlasParams {
                tri_offset,
                tri_count,
                node_offset,
                level_offset: lo,
                level_count: lc,
                _p0: 0,
                _p1: 0,
                _p2: 0,
            };
            let pbuf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("e3d_skin_blas_lvl_p"),
                contents: bytemuck::bytes_of(&lp),
                usage: wgpu::BufferUsages::UNIFORM,
            });
            let bg = Self::build_bg(
                device,
                &self.bgl,
                &pbuf,
                &joints_buf,
                &verts_in_buf,
                &tri_indices_buf,
                &level_nodes_buf,
                scene_buffers,
            );
            level_param_bufs.push(pbuf);
            level_bgs.push(bg);
        }

        Some(GpuSkinnedBlasEntry {
            mesh_rev: mesh.revision,
            uploaded_skin_rev: 0,
            tri_offset,
            tri_count,
            node_offset,
            joints_buf,
            _verts_in_buf: verts_in_buf,
            _tri_indices_buf: tri_indices_buf,
            _level_nodes_buf: level_nodes_buf,
            level_ranges,
            _level_param_bufs: level_param_bufs,
            level_bgs,
            _tri_param_buf: tri_param_buf,
            tri_bg,
        })
    }

    pub fn sync_and_dispatch(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        scene_buffers: &mut GpuSceneBuffers,
        meshes: &MeshLibrary,
        force_rebind: bool,
    ) {
        if force_rebind {
            self.entries.clear();
        }
        let hw_rt = scene_buffers.hw_rt.enabled;
        let mut dirty_hw_meshes: Vec<usize> = Vec::new();
        for (mi, mesh) in meshes.meshes.iter().enumerate() {
            let Some(skin) = &mesh.skin else {
                continue;
            };
            let Some((node_off, tri_off, _)) = scene_buffers.blas_offset(mi) else {
                continue;
            };
            let Some((_, blas)) = scene_buffers.blas_cache.get(mi) else {
                continue;
            };
            let needs_rebuild = match self.entries.get(&mi) {
                Some(e) => {
                    e.mesh_rev != mesh.revision
                        || e.node_offset != node_off
                        || e.tri_offset != tri_off
                }
                None => true,
            };
            if needs_rebuild {
                if let Some(entry) =
                    self.build_entry(device, mesh, blas, node_off, tri_off, scene_buffers)
                {
                    self.entries.insert(mi, entry);
                } else {
                    continue;
                }
            }
            let Some(entry) = self.entries.get_mut(&mi) else {
                continue;
            };
            if entry.uploaded_skin_rev == skin.revision && !force_rebind {
                continue;
            }
            if !skin.bone_matrices.is_empty() {
                let cols: Vec<[[f32; 4]; 4]> = skin.bone_matrices.iter().map(|m| m.cols).collect();
                queue.write_buffer(&entry.joints_buf, 0, bytemuck::cast_slice(&cols));
            }
            {
                let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                    label: Some("e3d_gpu_skin_tris"),
                    timestamp_writes: None,
                });
                pass.set_pipeline(&self.skin_tris_pipe);
                pass.set_bind_group(0, &entry.tri_bg, &[]);
                pass.dispatch_workgroups(entry.tri_count.div_ceil(128), 1, 1);
            }
            if hw_rt {
                dirty_hw_meshes.push(mi);
            } else {
                for (li, &(_, lc)) in entry.level_ranges.iter().enumerate() {
                    if lc == 0 {
                        continue;
                    }
                    let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                        label: Some("e3d_gpu_blas_refit"),
                        timestamp_writes: None,
                    });
                    pass.set_pipeline(&self.refit_level_pipe);
                    pass.set_bind_group(0, &entry.level_bgs[li], &[]);
                    pass.dispatch_workgroups(lc.div_ceil(64), 1, 1);
                }
            }
            entry.uploaded_skin_rev = skin.revision;
        }
        for mi in dirty_hw_meshes {
            scene_buffers.hw_rt.mark_blas_dirty(mi);
        }
    }
}
