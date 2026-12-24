#[cfg(all(target_os = "linux", not(target_arch = "wasm32")))]
use super::ngx;
use super::taau;

use bytemuck::{Pod, Zeroable};
use wgpu::util::DeviceExt;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Dlss5Config {
    pub passes: u32,
    pub style: u32,
    pub intensity: f32,
    pub local_tone: f32,
    pub local_structure: f32,
    pub sharpness: f32,
    pub working_scale: f32,
}

impl Default for Dlss5Config {
    fn default() -> Self {
        Self {
            passes: 0,
            style: 0,
            intensity: 1.0,
            local_tone: 1.0,
            local_structure: 1.0,
            sharpness: 0.0,
            working_scale: 0.67,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum UpscalerMode {
    #[default]
    Auto,
    DlssRr,
    DlssSr,
    Taau,
    Off,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResolvedUpscaler {
    DlssRr,
    DlssSr,
    Taau,
    Off,
}

impl ResolvedUpscaler {
    pub fn label(self) -> &'static str {
        match self {
            Self::DlssRr => "DLSS RR",
            Self::DlssSr => "DLSS SR",
            Self::Taau => "TAAU",
            Self::Off => "Native",
        }
    }
}

const WGSL_EXPORT_UPSCALER: &str = r#"
struct ExportUniform {
    dims: vec4<u32>,
    cam_pos: vec4<f32>,
    cam_fwd: vec4<f32>,
    proj: vec4<f32>,
};

@group(0) @binding(0) var<uniform> u_exp: ExportUniform;
@group(0) @binding(1) var<storage, read> hdr_in: array<vec2<u32>>;
@group(0) @binding(2) var<storage, read> aov_albedo: array<vec2<u32>>;
@group(0) @binding(3) var<storage, read> aov_nd: array<vec4<f32>>;
@group(0) @binding(4) var<storage, read> aov_mv: array<vec2<u32>>;
@group(0) @binding(5) var out_color: texture_storage_2d<rgba16float, write>;
@group(0) @binding(6) var out_depth: texture_storage_2d<r32float, write>;
@group(0) @binding(7) var out_mv: texture_storage_2d<rg16float, write>;
@group(0) @binding(8) var out_diff: texture_storage_2d<rgba16float, write>;
@group(0) @binding(9) var out_spec: texture_storage_2d<rgba16float, write>;
@group(0) @binding(10) var out_norm: texture_storage_2d<rgba16float, write>;

fn unpack_f16x4(p: vec2<u32>) -> vec4<f32> {
    return vec4<f32>(unpack2x16float(p.x), unpack2x16float(p.y));
}

@compute @workgroup_size(8, 8, 1)
fn cs_export_upscaler(@builtin(global_invocation_id) gid: vec3<u32>) {
    let w = u_exp.dims.x;
    let h = u_exp.dims.y;
    if gid.x >= w || gid.y >= h {
        return;
    }
    let idx = gid.y * w + gid.x;
    let p = vec2<i32>(gid.xy);
    let demod_mode = u_exp.dims.z != 0u;

    let raw_c = unpack_f16x4(hdr_in[idx]).xyz;
    let alb4 = unpack_f16x4(aov_albedo[idx]);
    let albedo = max(alb4.xyz, vec3<f32>(0.0));
    let rough = clamp(alb4.w, 0.04, 0.99);
    let nd = aov_nd[idx];
    let mv4 = unpack_f16x4(aov_mv[idx]);

    let color = select(raw_c, raw_c * max(albedo, vec3<f32>(0.06)), demod_mode);
    let near_p = u_exp.proj.x;
    let far_p = u_exp.proj.y;
    let half_w = u_exp.proj.z;
    let half_h = u_exp.proj.w;
    let hit_t = nd.w;

    var hw_depth = 1.0;
    if hit_t < 5e4 {
        let jx = u_exp.cam_pos.x;
        let jy = u_exp.cam_pos.y;
        let ndc_x = ((f32(gid.x) + 0.5 + jx) / f32(w)) * 2.0 - 1.0;
        let ndc_y = 1.0 - ((f32(gid.y) + 0.5 + jy) / f32(h)) * 2.0;
        let ray_len = sqrt(1.0 + (ndc_x * half_w) * (ndc_x * half_w) + (ndc_y * half_h) * (ndc_y * half_h));
        let vz = max(hit_t / ray_len, near_p);
        hw_depth = clamp(((vz - near_p) * far_p) / max((far_p - near_p) * vz, 1e-5), 0.0, 1.0);
    }

    let mv_px = select(
        vec2<f32>(0.0, 0.0),
        -mv4.xy * vec2<f32>(f32(w), f32(h)),
        hit_t < 5e4 && abs(mv4.x) < 1.5 && abs(mv4.y) < 1.5,
    );

    let safe_col = clamp(max(color, vec3<f32>(0.0)), vec3<f32>(0.0), vec3<f32>(65000.0));
    let metallic = select(0.0, clamp(mv4.z, 0.0, 1.0), u_exp.dims.w != 0u);
    let diff_alb = select(
        vec3<f32>(0.0),
        clamp(albedo * (1.0 - metallic), vec3<f32>(0.0), vec3<f32>(1.0)),
        hit_t < 5e4,
    );
    let spec_alb = select(
        vec3<f32>(0.0),
        clamp(mix(vec3<f32>(0.04), albedo, metallic), vec3<f32>(0.0), vec3<f32>(1.0)),
        hit_t < 5e4,
    );
    let n_world = select(vec3<f32>(0.0, 0.0, 0.0), normalize(nd.xyz), hit_t < 5e4);

    textureStore(out_color, p, vec4<f32>(safe_col, 1.0));
    textureStore(out_depth, p, vec4<f32>(hw_depth, 0.0, 0.0, 0.0));
    textureStore(out_mv, p, vec4<f32>(mv_px.x, mv_px.y, 0.0, 0.0));
    textureStore(out_diff, p, vec4<f32>(diff_alb, 1.0));
    textureStore(out_spec, p, vec4<f32>(spec_alb, 1.0));
    textureStore(out_norm, p, vec4<f32>(n_world, rough));
}
"#;

#[repr(C)]
#[derive(Clone, Copy, Default, Pod, Zeroable)]
struct ExportUniform {
    dims: [u32; 4],
    cam_pos: [f32; 4],
    cam_fwd: [f32; 4],
    proj: [f32; 4],
}

pub struct UpscalerTextures {
    pub render_dims: (u32, u32),
    pub display_dims: (u32, u32),
    pub in_color: wgpu::Texture,
    pub in_color_view: wgpu::TextureView,
    pub in_depth: wgpu::Texture,
    pub in_depth_view: wgpu::TextureView,
    pub in_mv: wgpu::Texture,
    pub in_mv_view: wgpu::TextureView,
    pub in_diff: wgpu::Texture,
    pub in_diff_view: wgpu::TextureView,
    pub in_spec: wgpu::Texture,
    pub in_spec_view: wgpu::TextureView,
    pub in_norm: wgpu::Texture,
    pub in_norm_view: wgpu::TextureView,
    pub out_hdr: wgpu::Texture,
    pub out_hdr_view: wgpu::TextureView,
    pub out_initialized: bool,
}

pub struct UpscalerPipeline {
    #[cfg(all(target_os = "linux", not(target_arch = "wasm32")))]
    ngx: Option<ngx::NgxBackend>,
    #[cfg(all(target_os = "linux", not(target_arch = "wasm32")))]
    ngx_probed: bool,
    taau: taau::TaauBackend,
    export_buf: wgpu::Buffer,
    export_bgl: wgpu::BindGroupLayout,
    export_pipe: wgpu::ComputePipeline,
    textures: Option<UpscalerTextures>,
    active: ResolvedUpscaler,
}

fn halton(mut index: u32, base: u32) -> f32 {
    let mut f = 1.0f32;
    let mut r = 0.0f32;
    while index > 0 {
        f /= base as f32;
        r += f * (index % base) as f32;
        index /= base;
    }
    r
}

pub fn halton_jitter_px(frame_index: u32, render_w: u32, display_w: u32) -> [f32; 2] {
    let ratio = (display_w.max(1) as f32 / render_w.max(1) as f32).clamp(1.0, 3.0);
    let phase_count = (8.0 * ratio * ratio).round().clamp(8.0, 64.0) as u32;
    let idx = (frame_index % phase_count) + 1;
    [halton(idx, 2) - 0.5, halton(idx, 3) - 0.5]
}

fn mk_tex(
    device: &wgpu::Device,
    label: &str,
    w: u32,
    h: u32,
    format: wgpu::TextureFormat,
    render_attachment: bool,
) -> (wgpu::Texture, wgpu::TextureView) {
    let mut usage = wgpu::TextureUsages::STORAGE_BINDING
        | wgpu::TextureUsages::TEXTURE_BINDING
        | wgpu::TextureUsages::COPY_SRC;
    if render_attachment {
        usage |= wgpu::TextureUsages::RENDER_ATTACHMENT;
    }
    let tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width: w.max(1),
            height: h.max(1),
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage,
        view_formats: &[],
    });
    let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
    (tex, view)
}

impl UpscalerPipeline {
    pub fn new(device: &wgpu::Device) -> Self {
        let export_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("e3d_ups_exp_u"),
            contents: bytemuck::bytes_of(&ExportUniform::default()),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });
        let ro_buf = |binding: u32| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Storage { read_only: true },
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        };
        let wo_tex = |binding: u32, format: wgpu::TextureFormat| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty: wgpu::BindingType::StorageTexture {
                access: wgpu::StorageTextureAccess::WriteOnly,
                format,
                view_dimension: wgpu::TextureViewDimension::D2,
            },
            count: None,
        };
        let export_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("e3d_ups_exp_bgl"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                ro_buf(1),
                ro_buf(2),
                ro_buf(3),
                ro_buf(4),
                wo_tex(5, wgpu::TextureFormat::Rgba16Float),
                wo_tex(6, wgpu::TextureFormat::R32Float),
                wo_tex(7, wgpu::TextureFormat::Rg16Float),
                wo_tex(8, wgpu::TextureFormat::Rgba16Float),
                wo_tex(9, wgpu::TextureFormat::Rgba16Float),
                wo_tex(10, wgpu::TextureFormat::Rgba16Float),
            ],
        });
        let exp_mod = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("e3d_ups_exp_shader"),
            source: wgpu::ShaderSource::Wgsl(WGSL_EXPORT_UPSCALER.into()),
        });
        let exp_pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("e3d_ups_exp_pl"),
            bind_group_layouts: &[&export_bgl],
            immediate_size: 0,
        });
        let export_pipe = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("e3d_ups_exp_pipe"),
            layout: Some(&exp_pl),
            module: &exp_mod,
            entry_point: Some("cs_export_upscaler"),
            compilation_options: Default::default(),
            cache: None,
        });

        Self {
            #[cfg(all(target_os = "linux", not(target_arch = "wasm32")))]
            ngx: None,
            #[cfg(all(target_os = "linux", not(target_arch = "wasm32")))]
            ngx_probed: false,
            taau: taau::TaauBackend::new(device),
            export_buf,
            export_bgl,
            export_pipe,
            textures: None,
            active: ResolvedUpscaler::Off,
        }
    }

    pub fn active(&self) -> ResolvedUpscaler {
        self.active
    }

    pub fn active_label(&self) -> &'static str {
        self.active.label()
    }

    pub fn set_off(&mut self) {
        self.active = ResolvedUpscaler::Off;
    }

    pub fn resolve_mode(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        requested: UpscalerMode,
        render_dims: (u32, u32),
        display_dims: (u32, u32),
    ) -> ResolvedUpscaler {
        if requested == UpscalerMode::Off {
            self.active = ResolvedUpscaler::Off;
            return ResolvedUpscaler::Off;
        }
        #[cfg(all(target_os = "linux", not(target_arch = "wasm32")))]
        {
            let wants_ngx = matches!(
                requested,
                UpscalerMode::Auto | UpscalerMode::DlssRr | UpscalerMode::DlssSr
            );
            if wants_ngx && !self.ngx_probed {
                self.ngx_probed = true;
                self.ngx = ngx::NgxBackend::try_init(device);
            }
            if let Some(ngx_b) = self.ngx.as_mut() {
                match requested {
                    UpscalerMode::DlssRr => {
                        if ngx_b.rr_supported()
                            && ngx_b.ensure_feature(
                                device,
                                queue,
                                ngx::NgxFeatureKind::RayReconstruction,
                                render_dims,
                                display_dims,
                            )
                        {
                            self.active = ResolvedUpscaler::DlssRr;
                            return ResolvedUpscaler::DlssRr;
                        }
                    }
                    UpscalerMode::DlssSr => {
                        if ngx_b.sr_supported()
                            && ngx_b.ensure_feature(
                                device,
                                queue,
                                ngx::NgxFeatureKind::SuperResolution,
                                render_dims,
                                display_dims,
                            )
                        {
                            self.active = ResolvedUpscaler::DlssSr;
                            return ResolvedUpscaler::DlssSr;
                        }
                    }
                    UpscalerMode::Auto => {
                        if ngx_b.rr_supported()
                            && ngx_b.ensure_feature(
                                device,
                                queue,
                                ngx::NgxFeatureKind::RayReconstruction,
                                render_dims,
                                display_dims,
                            )
                        {
                            self.active = ResolvedUpscaler::DlssRr;
                            return ResolvedUpscaler::DlssRr;
                        }
                        if ngx_b.sr_supported()
                            && ngx_b.ensure_feature(
                                device,
                                queue,
                                ngx::NgxFeatureKind::SuperResolution,
                                render_dims,
                                display_dims,
                            )
                        {
                            self.active = ResolvedUpscaler::DlssSr;
                            return ResolvedUpscaler::DlssSr;
                        }
                    }
                    UpscalerMode::Taau | UpscalerMode::Off => {}
                }
            }
        }
        #[cfg(not(all(target_os = "linux", not(target_arch = "wasm32"))))]
        let _ = (device, queue, render_dims, display_dims);

        self.active = ResolvedUpscaler::Taau;
        ResolvedUpscaler::Taau
    }

    pub fn ensure_textures(
        &mut self,
        device: &wgpu::Device,
        render_dims: (u32, u32),
        display_dims: (u32, u32),
    ) -> &UpscalerTextures {
        let same = self
            .textures
            .as_ref()
            .is_some_and(|t| t.render_dims == render_dims && t.display_dims == display_dims);
        if !same {
            let (rw, rh) = render_dims;
            let (dw, dh) = display_dims;
            let (in_color, in_color_view) = mk_tex(
                device,
                "e3d_ups_color",
                rw,
                rh,
                wgpu::TextureFormat::Rgba16Float,
                false,
            );
            let (in_depth, in_depth_view) = mk_tex(
                device,
                "e3d_ups_depth",
                rw,
                rh,
                wgpu::TextureFormat::R32Float,
                false,
            );
            let (in_mv, in_mv_view) = mk_tex(
                device,
                "e3d_ups_mv",
                rw,
                rh,
                wgpu::TextureFormat::Rg16Float,
                false,
            );
            let (in_diff, in_diff_view) = mk_tex(
                device,
                "e3d_ups_diff",
                rw,
                rh,
                wgpu::TextureFormat::Rgba16Float,
                false,
            );
            let (in_spec, in_spec_view) = mk_tex(
                device,
                "e3d_ups_spec",
                rw,
                rh,
                wgpu::TextureFormat::Rgba16Float,
                false,
            );
            let (in_norm, in_norm_view) = mk_tex(
                device,
                "e3d_ups_norm",
                rw,
                rh,
                wgpu::TextureFormat::Rgba16Float,
                false,
            );
            let (out_hdr, out_hdr_view) = mk_tex(
                device,
                "e3d_ups_out",
                dw,
                dh,
                wgpu::TextureFormat::Rgba16Float,
                true,
            );
            self.textures = Some(UpscalerTextures {
                render_dims,
                display_dims,
                in_color,
                in_color_view,
                in_depth,
                in_depth_view,
                in_mv,
                in_mv_view,
                in_diff,
                in_diff_view,
                in_spec,
                in_spec_view,
                in_norm,
                in_norm_view,
                out_hdr,
                out_hdr_view,
                out_initialized: false,
            });
        }
        self.textures.as_ref().unwrap()
    }

    pub fn out_hdr_view(&self) -> Option<&wgpu::TextureView> {
        self.textures.as_ref().map(|t| &t.out_hdr_view)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn execute(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        mode: ResolvedUpscaler,
        hdr_buf: &wgpu::Buffer,
        aov_albedo: &wgpu::Buffer,
        aov_nd: &wgpu::Buffer,
        aov_mv: &wgpu::Buffer,
        demodulated_input: bool,
        render_dims: (u32, u32),
        display_dims: (u32, u32),
        near: f32,
        far: f32,
        half_w: f32,
        half_h: f32,
        jitter_px: [f32; 2],
        reset: bool,
        frame_delta_ms: f32,
        world_to_view: [f32; 16],
        view_to_clip: [f32; 16],
    ) -> &wgpu::TextureView {
        self.ensure_textures(device, render_dims, display_dims);
        if let Some(t) = self.textures.as_mut() {
            if !t.out_initialized {
                t.out_initialized = true;
                let _rp = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("e3d_ups_out_init"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &t.out_hdr_view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
            }
        }
        let tex = self.textures.as_ref().unwrap();

        let exp_u = ExportUniform {
            dims: [
                render_dims.0,
                render_dims.1,
                if demodulated_input { 1 } else { 0 },
                if mode == ResolvedUpscaler::DlssRr { 1 } else { 0 },
            ],
            cam_pos: [jitter_px[0], jitter_px[1], 0.0, 0.0],
            cam_fwd: [0.0; 4],
            proj: [near.max(0.01), far.max(10.0), half_w.max(1e-4), half_h.max(1e-4)],
        };
        queue.write_buffer(&self.export_buf, 0, bytemuck::bytes_of(&exp_u));

        let exp_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("e3d_ups_exp_bg"),
            layout: &self.export_bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: self.export_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: hdr_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: aov_albedo.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: aov_nd.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: aov_mv.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 5,
                    resource: wgpu::BindingResource::TextureView(&tex.in_color_view),
                },
                wgpu::BindGroupEntry {
                    binding: 6,
                    resource: wgpu::BindingResource::TextureView(&tex.in_depth_view),
                },
                wgpu::BindGroupEntry {
                    binding: 7,
                    resource: wgpu::BindingResource::TextureView(&tex.in_mv_view),
                },
                wgpu::BindGroupEntry {
                    binding: 8,
                    resource: wgpu::BindingResource::TextureView(&tex.in_diff_view),
                },
                wgpu::BindGroupEntry {
                    binding: 9,
                    resource: wgpu::BindingResource::TextureView(&tex.in_spec_view),
                },
                wgpu::BindGroupEntry {
                    binding: 10,
                    resource: wgpu::BindingResource::TextureView(&tex.in_norm_view),
                },
            ],
        });
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("e3d_ups_export"),
                timestamp_writes: None,
            });
            pass.set_pipeline(&self.export_pipe);
            pass.set_bind_group(0, &exp_bg, &[]);
            pass.dispatch_workgroups(render_dims.0.div_ceil(8), render_dims.1.div_ceil(8), 1);
        }

        let mut used_ngx = false;
        #[cfg(all(target_os = "linux", not(target_arch = "wasm32")))]
        if matches!(mode, ResolvedUpscaler::DlssRr | ResolvedUpscaler::DlssSr) {
            if let Some(ngx_b) = self.ngx.as_mut() {
                let eval_res = ngx::NgxEvalResources {
                    color: (
                        &tex.in_color,
                        &tex.in_color_view,
                        ash::vk::Format::R16G16B16A16_SFLOAT,
                    ),
                    depth: (
                        &tex.in_depth,
                        &tex.in_depth_view,
                        ash::vk::Format::R32_SFLOAT,
                    ),
                    motion: (
                        &tex.in_mv,
                        &tex.in_mv_view,
                        ash::vk::Format::R16G16_SFLOAT,
                    ),
                    diffuse_albedo: (
                        &tex.in_diff,
                        &tex.in_diff_view,
                        ash::vk::Format::R16G16B16A16_SFLOAT,
                    ),
                    specular_albedo: (
                        &tex.in_spec,
                        &tex.in_spec_view,
                        ash::vk::Format::R16G16B16A16_SFLOAT,
                    ),
                    normals_roughness: (
                        &tex.in_norm,
                        &tex.in_norm_view,
                        ash::vk::Format::R16G16B16A16_SFLOAT,
                    ),
                    output: (
                        &tex.out_hdr,
                        &tex.out_hdr_view,
                        ash::vk::Format::R16G16B16A16_SFLOAT,
                    ),
                    render_dims,
                    display_dims,
                    jitter_px: [-jitter_px[0], -jitter_px[1]],
                    reset,
                    frame_delta_ms,
                    world_to_view,
                    view_to_clip,
                };
                used_ngx = ngx_b.evaluate(device, queue, encoder, &eval_res);
            }
        }
        #[cfg(not(all(target_os = "linux", not(target_arch = "wasm32"))))]
        let _ = (frame_delta_ms, world_to_view, view_to_clip, mode);

        if !used_ngx {
            self.active = ResolvedUpscaler::Taau;
            self.taau.evaluate(
                device,
                queue,
                encoder,
                &tex.in_color_view,
                &tex.in_depth_view,
                &tex.in_mv_view,
                &tex.out_hdr_view,
                render_dims,
                display_dims,
                jitter_px,
                reset,
            );
        }

        &self.textures.as_ref().unwrap().out_hdr_view
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_upscaler_dlss_sr_rr_and_taau_live_gpu() {
        let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor {
            backends: wgpu::Backends::VULKAN,
            ..Default::default()
        });
        let Some(adapter) = pollster::block_on(instance.request_adapter(
            &wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::HighPerformance,
                compatible_surface: None,
                force_fallback_adapter: false,
            },
        ))
        .ok() else {
            return;
        };
        let want = wgpu::Features::SHADER_F16
            | wgpu::Features::FLOAT32_FILTERABLE
            | wgpu::Features::TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES
            | wgpu::Features::EXPERIMENTAL_RAY_QUERY;
        let features = adapter.features() & want;
        let exp = if features.contains(wgpu::Features::EXPERIMENTAL_RAY_QUERY) {
            unsafe { wgpu::ExperimentalFeatures::enabled() }
        } else {
            wgpu::ExperimentalFeatures::disabled()
        };
        let (device, queue) = pollster::block_on(
            crate::gpu::vk_device::request_device_for_adapter(
                &adapter,
                &wgpu::DeviceDescriptor {
                    label: Some("upscaler_test"),
                    required_features: features,
                    required_limits: adapter.limits(),
                    experimental_features: exp,
                    ..Default::default()
                },
            ),
        )
        .expect("open device with NGX extensions");

        let rw = 640u32;
        let rh = 360u32;
        let dw = 1280u32;
        let dh = 720u32;
        let px_count = (rw * rh) as usize;

        let pack_f16x4 = |a: f32, b: f32, c: f32, d: f32| -> [u32; 2] {
            let f32_to_f16 = |v: f32| -> u16 {
                let bits = v.to_bits();
                let sign = ((bits >> 16) & 0x8000) as u16;
                let exp = ((bits >> 23) & 0xff) as i32 - 127 + 15;
                let mant = (bits >> 13) & 0x03ff;
                if exp <= 0 {
                    sign
                } else if exp >= 31 {
                    sign | 0x7c00
                } else {
                    sign | ((exp as u16) << 10) | (mant as u16)
                }
            };
            let lo = (f32_to_f16(a) as u32) | ((f32_to_f16(b) as u32) << 16);
            let hi = (f32_to_f16(c) as u32) | ((f32_to_f16(d) as u32) << 16);
            [lo, hi]
        };

        let hdr_data: Vec<[u32; 2]> = (0..px_count)
            .map(|i| {
                let x = (i as u32 % rw) as f32 / rw as f32;
                let y = (i as u32 / rw) as f32 / rh as f32;
                pack_f16x4(0.4 + 0.5 * x, 0.3 + 0.4 * y, 0.25, 1.0)
            })
            .collect();
        let alb_data = vec![pack_f16x4(0.6, 0.55, 0.5, 0.4); px_count];
        let nd_data = vec![[0.0f32, 0.0, 1.0, 5.0]; px_count];
        let mv_data = vec![pack_f16x4(0.0, 0.0, 0.5, 0.01); px_count];

        let mk_buf = |label: &str, bytes: &[u8]| {
            device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some(label),
                contents: bytes,
                usage: wgpu::BufferUsages::STORAGE,
            })
        };
        let hdr_buf = mk_buf("t_hdr", bytemuck::cast_slice(&hdr_data));
        let alb_buf = mk_buf("t_alb", bytemuck::cast_slice(&alb_data));
        let nd_buf = mk_buf("t_nd", bytemuck::cast_slice(&nd_data));
        let mv_buf = mk_buf("t_mv", bytemuck::cast_slice(&mv_data));

        let mut ups = UpscalerPipeline::new(&device);
        let id = [
            1.0f32, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
        ];
        let proj = [
            1.0f32, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 0.0, 0.0, -0.05, 0.0,
        ];

        for req in [UpscalerMode::DlssRr, UpscalerMode::DlssSr, UpscalerMode::Taau] {
            let resolved = ups.resolve_mode(&device, &queue, req, (rw, rh), (dw, dh));
            eprintln!("upscaler test: requested={req:?} resolved={resolved:?}");
            let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("t_ups_enc"),
            });
            let _ = ups.execute(
                &device,
                &queue,
                &mut enc,
                resolved,
                &hdr_buf,
                &alb_buf,
                &nd_buf,
                &mv_buf,
                false,
                (rw, rh),
                (dw, dh),
                0.05,
                200.0,
                0.8,
                0.45,
                [0.0, 0.0],
                true,
                16.6,
                id,
                proj,
            );
            queue.submit(std::iter::once(enc.finish()));
            let _ = device.poll(wgpu::PollType::wait_indefinitely());

            let out_tex = &ups.textures.as_ref().unwrap().out_hdr;
            let row_bytes = (dw * 8).div_ceil(256) * 256;
            let rb = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("t_ups_rb"),
                size: (row_bytes * dh) as u64,
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            });
            let mut copy_enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("t_ups_copy"),
            });
            copy_enc.copy_texture_to_buffer(
                wgpu::TexelCopyTextureInfo {
                    texture: out_tex,
                    mip_level: 0,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                wgpu::TexelCopyBufferInfo {
                    buffer: &rb,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(row_bytes),
                        rows_per_image: Some(dh),
                    },
                },
                wgpu::Extent3d {
                    width: dw,
                    height: dh,
                    depth_or_array_layers: 1,
                },
            );
            queue.submit(std::iter::once(copy_enc.finish()));
            let slice = rb.slice(..);
            let (tx, rx) = std::sync::mpsc::channel();
            slice.map_async(wgpu::MapMode::Read, move |r| {
                let _ = tx.send(r);
            });
            let _ = device.poll(wgpu::PollType::wait_indefinitely());
            rx.recv().unwrap().unwrap();
            let raw = slice.get_mapped_range();
            let f16_to_f32 = |h: u16| -> f32 {
                let sign = ((h & 0x8000) as u32) << 16;
                let exp = ((h >> 10) & 0x1f) as i32;
                let mant = (h & 0x03ff) as u32;
                if exp == 0 {
                    f32::from_bits(sign)
                } else if exp == 31 {
                    f32::from_bits(sign | 0x7f80_0000 | (mant << 13))
                } else {
                    f32::from_bits(sign | (((exp - 15 + 127) as u32) << 23) | (mant << 13))
                }
            };
            let cy = (dh / 2) as usize;
            let cx = (dw / 2) as usize;
            let off = cy * row_bytes as usize + cx * 8;
            let r = f16_to_f32(u16::from_le_bytes([raw[off], raw[off + 1]]));
            let g = f16_to_f32(u16::from_le_bytes([raw[off + 2], raw[off + 3]]));
            let b = f16_to_f32(u16::from_le_bytes([raw[off + 4], raw[off + 5]]));
            drop(raw);
            rb.unmap();
            eprintln!(
                "upscaler test: evaluated {:?} -> active={} center_rgb=({r:.3}, {g:.3}, {b:.3})",
                req,
                ups.active_label()
            );
            assert!(r.is_finite() && g.is_finite() && b.is_finite());
            assert!(r > 0.2 && g > 0.2 && b > 0.1, "expected non-black upscaled output");
            if adapter.get_info().vendor == 0x10de {
                match req {
                    UpscalerMode::DlssRr => assert_eq!(ups.active(), ResolvedUpscaler::DlssRr),
                    UpscalerMode::DlssSr => assert_eq!(ups.active(), ResolvedUpscaler::DlssSr),
                    UpscalerMode::Taau => assert_eq!(ups.active(), ResolvedUpscaler::Taau),
                    _ => {}
                }
            }
        }
    }
}
