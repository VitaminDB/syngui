pub mod blas_refit;

pub use blas_refit::GpuSkinBlasPipeline;

use crate::engine3d::animation::SkinWeight;
use crate::engine3d::geometry::{Mesh3D, Vertex3D};
use crate::engine3d::math::Mat4;
use wgpu::util::DeviceExt;

pub const GPU_SKINNING_WGSL: &str = r#"
struct SkinVertexIn {
    pos: vec4<f32>,
    norm: vec4<f32>,
    tangent: vec4<f32>,
    uv: vec4<f32>,
    joints: vec4<u32>,
    weights: vec4<f32>,
};

struct SkinVertexOut {
    pos: vec4<f32>,
    norm: vec4<f32>,
    tangent: vec4<f32>,
    uv: vec4<f32>,
};

@group(0) @binding(0) var<storage, read> joints_mat: array<mat4x4<f32>>;
@group(0) @binding(1) var<storage, read> verts_in: array<SkinVertexIn>;
@group(0) @binding(2) var<storage, read_write> verts_out: array<SkinVertexOut>;

@compute @workgroup_size(64, 1, 1)
fn cs_skin_mesh(@builtin(global_invocation_id) gid: vec3<u32>) {
    let i = gid.x;
    if i >= arrayLength(&verts_in) {
        return;
    }
    let v = verts_in[i];
    let m = joints_mat[v.joints.x] * v.weights.x
        + joints_mat[v.joints.y] * v.weights.y
        + joints_mat[v.joints.z] * v.weights.z
        + joints_mat[v.joints.w] * v.weights.w;
    let p = (m * vec4<f32>(v.pos.xyz, 1.0)).xyz;
    let n = normalize((m * vec4<f32>(v.norm.xyz, 0.0)).xyz);
    let t_raw = (m * vec4<f32>(v.tangent.xyz, 0.0)).xyz;
    let t_ortho = normalize(t_raw - n * dot(n, t_raw));
    verts_out[i] = SkinVertexOut(
        vec4<f32>(p, 0.0),
        vec4<f32>(n, 0.0),
        vec4<f32>(t_ortho, v.tangent.w),
        v.uv,
    );
}
"#;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, bytemuck::Pod, bytemuck::Zeroable)]
pub struct GpuSkinVertexIn {
    pub pos: [f32; 4],
    pub norm: [f32; 4],
    pub tangent: [f32; 4],
    pub uv: [f32; 4],
    pub joints: [u32; 4],
    pub weights: [f32; 4],
}

pub struct GpuSkinningPipeline {
    bgl: wgpu::BindGroupLayout,
    pipeline: wgpu::ComputePipeline,
}

impl GpuSkinningPipeline {
    pub fn new(device: &wgpu::Device) -> Self {
        let ro_storage = |binding: u32| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Storage { read_only: true },
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        };
        let rw_storage = |binding: u32| wgpu::BindGroupLayoutEntry {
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
            label: Some("e3d_skin_bgl"),
            entries: &[ro_storage(0), ro_storage(1), rw_storage(2)],
        });
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("e3d_skin_mod"),
            source: wgpu::ShaderSource::Wgsl(GPU_SKINNING_WGSL.into()),
        });
        let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("e3d_skin_pl"),
            bind_group_layouts: &[&bgl],
            immediate_size: 0,
        });
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("e3d_skin_pipe"),
            layout: Some(&pl),
            module: &module,
            entry_point: Some("cs_skin_mesh"),
            compilation_options: Default::default(),
            cache: None,
        });
        Self { bgl, pipeline }
    }

    pub fn create_mesh_buffers(
        &self,
        device: &wgpu::Device,
        bind_mesh: &Mesh3D,
        weights: &[SkinWeight],
        max_joints: usize,
    ) -> GpuSkinnedMesh {
        let n = bind_mesh.vertices.len().min(weights.len());
        let mut verts_in = Vec::with_capacity(n);
        for i in 0..n {
            let v = bind_mesh.vertices[i];
            let w = weights[i];
            verts_in.push(GpuSkinVertexIn {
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
        let joints_init = vec![Mat4::IDENTITY.cols; max_joints.max(1)];
        let joints_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("e3d_skin_joints"),
            contents: bytemuck::cast_slice(&joints_init),
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        });
        let in_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("e3d_skin_in"),
            contents: bytemuck::cast_slice(&verts_in),
            usage: wgpu::BufferUsages::STORAGE,
        });
        let out_bytes = (n.max(1) * std::mem::size_of::<Vertex3D>()) as u64;
        let out_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("e3d_skin_out"),
            size: out_bytes,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("e3d_skin_bg"),
            layout: &self.bgl,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: joints_buf.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: in_buf.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 2, resource: out_buf.as_entire_binding() },
            ],
        });
        GpuSkinnedMesh {
            joints_buf,
            _in_buf: in_buf,
            out_buf,
            bg,
            vertex_count: n as u32,
        }
    }

    pub fn dispatch(
        &self,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        mesh: &GpuSkinnedMesh,
        skin_matrices: &[Mat4],
    ) {
        if mesh.vertex_count == 0 || skin_matrices.is_empty() {
            return;
        }
        let cols: Vec<[[f32; 4]; 4]> = skin_matrices.iter().map(|m| m.cols).collect();
        queue.write_buffer(&mesh.joints_buf, 0, bytemuck::cast_slice(&cols));
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("e3d_skin_pass"),
            timestamp_writes: None,
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &mesh.bg, &[]);
        pass.dispatch_workgroups(mesh.vertex_count.div_ceil(64), 1, 1);
    }
}

pub struct GpuSkinnedMesh {
    joints_buf: wgpu::Buffer,
    _in_buf: wgpu::Buffer,
    pub out_buf: wgpu::Buffer,
    bg: wgpu::BindGroup,
    pub vertex_count: u32,
}
