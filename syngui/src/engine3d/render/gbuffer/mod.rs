use bytemuck::{Pod, Zeroable};
use wgpu::util::DeviceExt;

const WGSL_VIS_COMMON: &str = r#"
struct VisCamera {
    cam_pos: vec4<f32>,
    cam_right: vec4<f32>,
    cam_up: vec4<f32>,
    cam_forward: vec4<f32>,
    proj_params: vec4<f32>,
};

struct Instance {
    inv_model: mat4x4<f32>,
    model: mat4x4<f32>,
    prev_model: mat4x4<f32>,
    blas_node_offset: u32,
    blas_tri_offset: u32,
    material_id: u32,
    entity_id: u32,
};

@group(0) @binding(0) var<uniform> u_vis: VisCamera;
@group(0) @binding(1) var<storage, read> instances: array<Instance>;
@group(0) @binding(2) var<storage, read> rt_positions: array<vec4<f32>>;

struct VsOut {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) @interpolate(flat) inst_idx: u32,
    @location(1) @interpolate(flat) tri_idx: u32,
    @location(2) bary: vec2<f32>,
};

@vertex
fn vs_vis(
    @builtin(vertex_index) vid: u32,
    @builtin(instance_index) iid: u32,
) -> VsOut {
    let inst = instances[iid];
    let local_tri = vid / 3u;
    let corner = vid - local_tri * 3u;
    let global_tri = inst.blas_tri_offset + local_tri;
    let local_p = rt_positions[global_tri * 3u + corner].xyz;
    let world_p = (inst.model * vec4<f32>(local_p, 1.0)).xyz;
    let rel = world_p - u_vis.cam_pos.xyz;

    let vx = dot(rel, u_vis.cam_right.xyz);
    let vy = dot(rel, u_vis.cam_up.xyz);
    let vz = dot(rel, u_vis.cam_forward.xyz);

    let half_w = u_vis.proj_params.x;
    let half_h = u_vis.proj_params.y;
    let near = u_vis.proj_params.z;
    let far = u_vis.proj_params.w;

    let clip_x = vx / half_w + vz * u_vis.cam_pos.w;
    let clip_y = vy / half_h + vz * u_vis.cam_right.w;
    let clip_z = (vz - near) * (far / max(far - near, 1e-3));

    var bary = vec2<f32>(0.0, 0.0);
    if corner == 1u {
        bary = vec2<f32>(1.0, 0.0);
    } else if corner == 2u {
        bary = vec2<f32>(0.0, 1.0);
    }

    var out: VsOut;
    out.clip_pos = vec4<f32>(clip_x, clip_y, clip_z, vz);
    out.inst_idx = iid;
    out.tri_idx = global_tri;
    out.bary = bary;
    return out;
}

@fragment
fn fs_vis(in: VsOut) -> @location(0) vec4<u32> {
    let bu = clamp(in.bary.x, 0.0, 1.0);
    let bv = clamp(in.bary.y, 0.0, 1.0);
    return vec4<u32>(in.inst_idx, in.tri_idx, bitcast<u32>(bu), bitcast<u32>(bv));
}
"#;

const WGSL_VIS_CUTOUT_EXTRA: &str = r#"
struct Triangle {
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

struct Material {
    base_color_metallic: vec4<f32>,
    roughness_ior_trans_abbe: vec4<f32>,
    conductor_eta_flag: vec4<f32>,
    conductor_k_aniso: vec4<f32>,
    absorption_phase: vec4<f32>,
    subsurface_radius_weight: vec4<f32>,
    clearcoat_params: vec4<f32>,
    sheen_color_weight: vec4<f32>,
    thin_film_params: vec4<f32>,
    emission_strength: vec4<f32>,
    tex_indices: vec4<i32>,
    tex_indices2: vec4<i32>,
    extra_params: vec4<f32>,
};

struct TextureMeta {
    width: u32,
    height: u32,
    offset: u32,
    flags: u32,
};

@group(0) @binding(3) var<storage, read> triangles: array<Triangle>;
@group(0) @binding(4) var<storage, read> materials: array<Material>;
@group(0) @binding(5) var<storage, read> tex_meta: array<TextureMeta>;

@group(1) @binding(0) var tmu_textures: binding_array<texture_2d<f32>, 256>;
@group(1) @binding(1) var tmu_sampler_repeat: sampler;
@group(1) @binding(2) var tmu_sampler_clamp: sampler;

@fragment
fn fs_vis_cutout(in: VsOut) -> @location(0) vec4<u32> {
    let bu = clamp(in.bary.x, 0.0, 1.0);
    let bv = clamp(in.bary.y, 0.0, 1.0);
    let bw = max(1.0 - bu - bv, 0.0);
    let inst = instances[in.inst_idx];
    let mat = materials[inst.material_id];
    let cutoff = mat.extra_params.y;
    let tex_idx = mat.tex_indices.x;
    if cutoff > 0.0 && tex_idx >= 0 && u32(tex_idx) < 256u {
        let tri = triangles[in.tri_idx];
        let uv = tri.uv0_uv1.xy * bw + tri.uv0_uv1.zw * bu + tri.uv2_mat.xy * bv;
        let idx = u32(tex_idx);
        let repeat = (tex_meta[idx].flags & 1u) != 0u;
        var a = 1.0;
        if repeat {
            a = textureSampleLevel(tmu_textures[idx], tmu_sampler_repeat, uv, 0.0).w;
        } else {
            a = textureSampleLevel(tmu_textures[idx], tmu_sampler_clamp, uv, 0.0).w;
        }
        if a < cutoff {
            discard;
        }
    }
    return vec4<u32>(in.inst_idx, in.tri_idx, bitcast<u32>(bu), bitcast<u32>(bv));
}
"#;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub struct VisCameraUniform {
    pub cam_pos: [f32; 4],
    pub cam_right: [f32; 4],
    pub cam_up: [f32; 4],
    pub cam_forward: [f32; 4],
    pub proj_params: [f32; 4],
}

pub struct VisBufferPass {
    cam_buf: wgpu::Buffer,
    bgl: wgpu::BindGroupLayout,
    bg: Option<wgpu::BindGroup>,
    pipeline: wgpu::RenderPipeline,
    cutout_bgl: Option<wgpu::BindGroupLayout>,
    cutout_bg: Option<wgpu::BindGroup>,
    cutout_pipeline: Option<wgpu::RenderPipeline>,
}

fn ro_buf_entry(binding: u32, visibility: wgpu::ShaderStages) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Storage { read_only: true },
            has_dynamic_offset: false,
            min_binding_size: None,
        },
        count: None,
    }
}

impl VisBufferPass {
    pub fn new(device: &wgpu::Device, tmu_bgl: Option<&wgpu::BindGroupLayout>) -> Self {
        let cam_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("e3d_vis_cam"),
            contents: bytemuck::bytes_of(&VisCameraUniform::default()),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });

        let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("e3d_vis_bgl"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                ro_buf_entry(1, wgpu::ShaderStages::VERTEX),
                ro_buf_entry(2, wgpu::ShaderStages::VERTEX),
            ],
        });

        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("e3d_vis_shader"),
            source: wgpu::ShaderSource::Wgsl(WGSL_VIS_COMMON.into()),
        });
        let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("e3d_vis_pl"),
            bind_group_layouts: &[&bgl],
            immediate_size: 0,
        });

        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("e3d_vis_pipe"),
            layout: Some(&pl),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_vis"),
                buffers: &[],
                compilation_options: Default::default(),
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                strip_index_format: None,
                front_face: wgpu::FrontFace::Ccw,
                cull_mode: None,
                unclipped_depth: false,
                polygon_mode: wgpu::PolygonMode::Fill,
                conservative: false,
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: wgpu::TextureFormat::Depth32Float,
                depth_write_enabled: true,
                depth_compare: wgpu::CompareFunction::Less,
                stencil: wgpu::StencilState::default(),
                bias: wgpu::DepthBiasState::default(),
            }),
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_vis"),
                targets: &[Some(wgpu::ColorTargetState {
                    format: wgpu::TextureFormat::Rgba32Uint,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: Default::default(),
            }),
            multiview_mask: None,
            cache: None,
        });

        let (cutout_bgl, cutout_pipeline) = if let Some(tbgl) = tmu_bgl {
            let cbgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("e3d_vis_cutout_bgl"),
                entries: &[
                    wgpu::BindGroupLayoutEntry {
                        binding: 0,
                        visibility: wgpu::ShaderStages::VERTEX,
                        ty: wgpu::BindingType::Buffer {
                            ty: wgpu::BufferBindingType::Uniform,
                            has_dynamic_offset: false,
                            min_binding_size: None,
                        },
                        count: None,
                    },
                    ro_buf_entry(1, wgpu::ShaderStages::VERTEX | wgpu::ShaderStages::FRAGMENT),
                    ro_buf_entry(2, wgpu::ShaderStages::VERTEX),
                    ro_buf_entry(3, wgpu::ShaderStages::FRAGMENT),
                    ro_buf_entry(4, wgpu::ShaderStages::FRAGMENT),
                    ro_buf_entry(5, wgpu::ShaderStages::FRAGMENT),
                ],
            });
            let mut src = String::with_capacity(WGSL_VIS_COMMON.len() + WGSL_VIS_CUTOUT_EXTRA.len() + 2);
            src.push_str(WGSL_VIS_COMMON);
            src.push('\n');
            src.push_str(WGSL_VIS_CUTOUT_EXTRA);
            let cshader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("e3d_vis_cutout_shader"),
                source: wgpu::ShaderSource::Wgsl(src.into()),
            });
            let cpl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("e3d_vis_cutout_pl"),
                bind_group_layouts: &[&cbgl, tbgl],
                immediate_size: 0,
            });
            let cpipe = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("e3d_vis_cutout_pipe"),
                layout: Some(&cpl),
                vertex: wgpu::VertexState {
                    module: &cshader,
                    entry_point: Some("vs_vis"),
                    buffers: &[],
                    compilation_options: Default::default(),
                },
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleList,
                    strip_index_format: None,
                    front_face: wgpu::FrontFace::Ccw,
                    cull_mode: None,
                    unclipped_depth: false,
                    polygon_mode: wgpu::PolygonMode::Fill,
                    conservative: false,
                },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: wgpu::TextureFormat::Depth32Float,
                    depth_write_enabled: true,
                    depth_compare: wgpu::CompareFunction::Less,
                    stencil: wgpu::StencilState::default(),
                    bias: wgpu::DepthBiasState::default(),
                }),
                multisample: wgpu::MultisampleState::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &cshader,
                    entry_point: Some("fs_vis_cutout"),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: wgpu::TextureFormat::Rgba32Uint,
                        blend: None,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                    compilation_options: Default::default(),
                }),
                multiview_mask: None,
                cache: None,
            });
            (Some(cbgl), Some(cpipe))
        } else {
            (None, None)
        };

        Self {
            cam_buf,
            bgl,
            bg: None,
            pipeline,
            cutout_bgl,
            cutout_bg: None,
            cutout_pipeline,
        }
    }

    pub fn rebind(
        &mut self,
        device: &wgpu::Device,
        inst_buf: &wgpu::Buffer,
        rt_pos_buf: &wgpu::Buffer,
        tri_buf: &wgpu::Buffer,
        mat_buf: &wgpu::Buffer,
        tex_meta_buf: &wgpu::Buffer,
    ) {
        self.bg = Some(device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("e3d_vis_bg"),
            layout: &self.bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: self.cam_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: inst_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: rt_pos_buf.as_entire_binding(),
                },
            ],
        }));
        if let Some(cbgl) = &self.cutout_bgl {
            self.cutout_bg = Some(device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("e3d_vis_cutout_bg"),
                layout: cbgl,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: self.cam_buf.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: inst_buf.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: rt_pos_buf.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 3,
                        resource: tri_buf.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 4,
                        resource: mat_buf.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 5,
                        resource: tex_meta_buf.as_entire_binding(),
                    },
                ],
            }));
        }
    }

    pub fn encode(
        &self,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        vis_view: &wgpu::TextureView,
        depth_view: &wgpu::TextureView,
        cam: &VisCameraUniform,
        draw_spans: &[(u32, u32)],
        cutout_spans: &[(u32, u32)],
        tmu_bg: Option<&wgpu::BindGroup>,
    ) {
        let Some(bg) = &self.bg else {
            return;
        };
        queue.write_buffer(&self.cam_buf, 0, bytemuck::bytes_of(cam));
        let mut rpass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("e3d_vis_pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: vis_view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color {
                        r: u32::MAX as f64,
                        g: 0.0,
                        b: 0.0,
                        a: 0.0,
                    }),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: depth_view,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(1.0),
                    store: wgpu::StoreOp::Discard,
                }),
                stencil_ops: None,
            }),
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        rpass.set_pipeline(&self.pipeline);
        rpass.set_bind_group(0, bg, &[]);
        for &(inst_idx, tri_count) in draw_spans {
            if tri_count > 0 {
                rpass.draw(0..(tri_count * 3), inst_idx..(inst_idx + 1));
            }
        }
        if !cutout_spans.is_empty() {
            if let (Some(cpipe), Some(cbg), Some(tbg)) =
                (&self.cutout_pipeline, &self.cutout_bg, tmu_bg)
            {
                rpass.set_pipeline(cpipe);
                rpass.set_bind_group(0, cbg, &[]);
                rpass.set_bind_group(1, tbg, &[]);
                for &(inst_idx, tri_count) in cutout_spans {
                    if tri_count > 0 {
                        rpass.draw(0..(tri_count * 3), inst_idx..(inst_idx + 1));
                    }
                }
            } else {
                for &(inst_idx, tri_count) in cutout_spans {
                    if tri_count > 0 {
                        rpass.draw(0..(tri_count * 3), inst_idx..(inst_idx + 1));
                    }
                }
            }
        }
    }
}
