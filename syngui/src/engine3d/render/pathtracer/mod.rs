mod helpers;

use helpers::{create_scene_bg, f16_bits_to_f32, hash_camera, lin_to_srgb_u8, precompute_sky_sun};
use crate::engine3d::animation::GpuSkinBlasPipeline;
use crate::engine3d::geometry::MeshLibrary;
use crate::engine3d::math::Vec3;
use crate::engine3d::physics::fluid_grid::{GpuFluidConfig, GpuFluidSolver};
use crate::engine3d::post::{GpuPostUniform, PostProcessConfig, ToneMapMode};
use crate::engine3d::render::denoiser::{DenoiserConfig, GpuDenoiseUniform};
use crate::engine3d::render::gbuffer::{VisBufferPass, VisCameraUniform};
use crate::engine3d::render::gpu_scene::{GpuCameraUniform, GpuSceneBuffers, GpuVolumeHeader};
use crate::engine3d::render::particles::{GpuParticleSystem, ParticleSpawn};
use crate::engine3d::render::shaders;
#[cfg(all(target_os = "linux", not(target_arch = "wasm32")))]
use crate::engine3d::render::upscaler::Dlss5Pipeline;
use crate::engine3d::render::upscaler::{
    halton_jitter_px, Dlss5Config, ResolvedUpscaler, UpscalerMode, UpscalerPipeline,
};
use crate::engine3d::scene::Scene3D;
use crate::gpu::GpuShared;
use wgpu::util::DeviceExt;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RenderMode {
    Realtime,
    CinemaProgressive,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ShadingMode {
    #[default]
    Pbr,
    Clay,
    Wireframe,
    SolidWire,
    Normals,
    Tangents,
    UvChecker,
    VertexColor,
}

impl ShadingMode {
    pub fn as_u32(self) -> u32 {
        match self {
            Self::Pbr => 0,
            Self::Clay => 1,
            Self::Wireframe => 2,
            Self::SolidWire => 3,
            Self::Normals => 4,
            Self::Tangents => 5,
            Self::UvChecker => 6,
            Self::VertexColor => 7,
        }
    }

    pub fn is_diagnostic(self) -> bool {
        matches!(
            self,
            Self::Wireframe
                | Self::Normals
                | Self::Tangents
                | Self::UvChecker
                | Self::VertexColor
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RenderQuality {
    pub mode: RenderMode,
    pub spp_per_frame: u32,
    pub max_bounces: u32,
    pub adaptive_noise_threshold: f32,
    pub temporal_anti_flicker: bool,
    pub temporal_blend_alpha: f32,
    pub lock_noise_seed: bool,
    pub render_scale: f32,
    pub upscaler: UpscalerMode,
    pub dlss5: Dlss5Config,
    pub denoiser: DenoiserConfig,
    pub post: PostProcessConfig,
}

impl Default for RenderQuality {
    fn default() -> Self {
        Self {
            mode: RenderMode::CinemaProgressive,
            spp_per_frame: 2,
            max_bounces: 8,
            adaptive_noise_threshold: 0.008,
            temporal_anti_flicker: true,
            temporal_blend_alpha: 0.14,
            lock_noise_seed: false,
            render_scale: 1.0,
            upscaler: UpscalerMode::Auto,
            dlss5: Dlss5Config::default(),
            denoiser: DenoiserConfig::default(),
            post: PostProcessConfig::default(),
        }
    }
}

struct FrameTargets {
    width: u32,
    height: u32,
    display_width: u32,
    display_height: u32,
    generation: u64,
    accum_bufs: [wgpu::Buffer; 2],
    denoise_a: wgpu::Buffer,
    denoise_b: wgpu::Buffer,
    aov_albedo: wgpu::Buffer,
    nd_bufs: [wgpu::Buffer; 2],
    mv_bufs: [wgpu::Buffer; 2],
    output_tex: wgpu::Texture,
    output_view: wgpu::TextureView,
    _vis_tex: wgpu::Texture,
    vis_view: wgpu::TextureView,
    _depth_tex: wgpu::Texture,
    depth_view: wgpu::TextureView,
    pt_target_direct: [wgpu::BindGroup; 2],
    pt_target_filtered: [wgpu::BindGroup; 2],
    dn_bgs_direct: [Vec<wgpu::BindGroup>; 2],
    dn_bgs_filtered: [Vec<wgpu::BindGroup>; 2],
    particle_bg_accum: [wgpu::BindGroup; 2],
    particle_bg_a: [wgpu::BindGroup; 2],
    particle_bg_b: [wgpu::BindGroup; 2],
    post_bg_accum: [wgpu::BindGroup; 2],
    post_bg_a: wgpu::BindGroup,
    post_bg_b: wgpu::BindGroup,
}

pub struct Engine3dRenderer {
    pub quality: RenderQuality,
    pub shading: ShadingMode,
    pub hide_coplanar_wire: bool,
    pub split_screen_x: Option<f32>,
    pub scene_buffers: GpuSceneBuffers,
    cam_buf: wgpu::Buffer,
    dn_bufs: Vec<wgpu::Buffer>,
    post_buf: wgpu::Buffer,
    scene_bgl: wgpu::BindGroupLayout,
    pt_target_bgl: wgpu::BindGroupLayout,
    dn_bgl: wgpu::BindGroupLayout,
    post_bgl: wgpu::BindGroupLayout,
    post_tex_bgl: wgpu::BindGroupLayout,
    scene_bg: wgpu::BindGroup,
    pt_pipeline: wgpu::ComputePipeline,
    pt_rt_pipeline: wgpu::ComputePipeline,
    vis_pass: VisBufferPass,
    dn_pipeline: wgpu::ComputePipeline,
    post_pipeline: wgpu::ComputePipeline,
    post_tex_pipeline: wgpu::ComputePipeline,
    upscaler: UpscalerPipeline,
    #[cfg(all(target_os = "linux", not(target_arch = "wasm32")))]
    dlss5: Dlss5Pipeline,
    upscaler_reset: bool,
    last_frame_ms: f32,
    particles: GpuParticleSystem,
    gpu_skin_blas: GpuSkinBlasPipeline,
    uploaded_skin_rev: u64,
    gpu_fluid: Option<GpuFluidSolver>,
    targets: Option<FrameTargets>,
    next_generation: u64,
    pub frame_index: u32,
    pub accumulated_samples: u32,
    last_cam_hash: u64,
    last_rendered_cam: Option<([f32; 3], Vec3, Vec3, Vec3, f32, f32)>,
}

impl Engine3dRenderer {
    pub fn new(device: &wgpu::Device, quality: RenderQuality) -> Self {
        let scene_buffers = GpuSceneBuffers::empty(device);
        let particles = GpuParticleSystem::new(device);
        let gpu_skin_blas = GpuSkinBlasPipeline::new(device);

        let cam_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("e3d_cam"),
            contents: bytemuck::bytes_of(&GpuCameraUniform::default()),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });

        let dn_bufs: Vec<wgpu::Buffer> = (0..6)
            .map(|i| {
                device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some(&format!("e3d_dn_{i}")),
                    contents: bytemuck::bytes_of(&GpuDenoiseUniform::default()),
                    usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                })
            })
            .collect();

        let post_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("e3d_post"),
            contents: bytemuck::bytes_of(&GpuPostUniform::default()),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });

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
        let uniform_entry = |binding: u32| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        };

        let hw_rt = scene_buffers.hw_rt.enabled;
        let mut scene_entries = vec![
            uniform_entry(0),
            ro_storage(1),
            ro_storage(2),
            ro_storage(3),
            ro_storage(4),
            ro_storage(5),
            ro_storage(6),
            ro_storage(7),
            ro_storage(8),
            ro_storage(9),
            ro_storage(10),
        ];
        if hw_rt {
            scene_entries.push(wgpu::BindGroupLayoutEntry {
                binding: 11,
                visibility: wgpu::ShaderStages::COMPUTE,
                ty: wgpu::BindingType::AccelerationStructure {
                    vertex_return: false,
                },
                count: None,
            });
        }
        let scene_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("e3d_scene_bgl"),
            entries: &scene_entries,
        });

        let pt_target_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("e3d_pt_target_bgl"),
            entries: &[
                rw_storage(0),
                rw_storage(1),
                rw_storage(2),
                rw_storage(3),
                ro_storage(4),
                ro_storage(5),
                ro_storage(6),
                wgpu::BindGroupLayoutEntry {
                    binding: 7,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Uint,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
            ],
        });

        let dn_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("e3d_dn_bgl"),
            entries: &[
                uniform_entry(0),
                ro_storage(1),
                ro_storage(2),
                ro_storage(3),
                rw_storage(4),
                ro_storage(5),
            ],
        });

        let post_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("e3d_post_bgl"),
            entries: &[
                uniform_entry(0),
                ro_storage(1),
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::StorageTexture {
                        access: wgpu::StorageTextureAccess::WriteOnly,
                        format: wgpu::TextureFormat::Rgba16Float,
                        view_dimension: wgpu::TextureViewDimension::D2,
                    },
                    count: None,
                },
            ],
        });

        let post_tex_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("e3d_post_tex_bgl"),
            entries: &[
                uniform_entry(0),
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::StorageTexture {
                        access: wgpu::StorageTextureAccess::WriteOnly,
                        format: wgpu::TextureFormat::Rgba16Float,
                        view_dimension: wgpu::TextureViewDimension::D2,
                    },
                    count: None,
                },
            ],
        });

        let hw_tmu = scene_buffers.hw_tmu.enabled;
        let pt_src = shaders::build_pathtrace_shader(hw_rt, hw_tmu);
        let pt_mod = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("e3d_pathtrace"),
            source: wgpu::ShaderSource::Wgsl(pt_src.into()),
        });
        let mut pt_bgls: Vec<&wgpu::BindGroupLayout> = vec![&scene_bgl, &pt_target_bgl];
        if let Some(tmu_bgl) = &scene_buffers.hw_tmu.bgl {
            pt_bgls.push(tmu_bgl);
        }
        let pt_pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("e3d_pt_pl"),
            bind_group_layouts: &pt_bgls,
            immediate_size: 0,
        });
        let pt_pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("e3d_pt_pipe"),
            layout: Some(&pt_pl),
            module: &pt_mod,
            entry_point: Some("cs_pathtrace"),
            compilation_options: Default::default(),
            cache: None,
        });
        let pt_rt_pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("e3d_pt_rt_pipe"),
            layout: Some(&pt_pl),
            module: &pt_mod,
            entry_point: Some("cs_pathtrace_realtime"),
            compilation_options: Default::default(),
            cache: None,
        });

        let mut vis_pass = VisBufferPass::new(device, scene_buffers.hw_tmu.bgl.as_ref());
        vis_pass.rebind(
            device,
            &scene_buffers.inst_buf,
            &scene_buffers.hw_rt.rt_pos_buf,
            &scene_buffers.tri_buf,
            &scene_buffers.mat_buf,
            &scene_buffers.tex_meta_buf,
        );

        let dn_mod = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("e3d_denoise"),
            source: wgpu::ShaderSource::Wgsl(shaders::build_denoise_shader().into()),
        });
        let dn_pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("e3d_dn_pl"),
            bind_group_layouts: &[&dn_bgl],
            immediate_size: 0,
        });
        let dn_pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("e3d_dn_pipe"),
            layout: Some(&dn_pl),
            module: &dn_mod,
            entry_point: Some("cs_atrous"),
            compilation_options: Default::default(),
            cache: None,
        });

        let post_mod = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("e3d_post"),
            source: wgpu::ShaderSource::Wgsl(shaders::build_post_shader().into()),
        });
        let post_pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("e3d_post_pl"),
            bind_group_layouts: &[&post_bgl],
            immediate_size: 0,
        });
        let post_pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("e3d_post_pipe"),
            layout: Some(&post_pl),
            module: &post_mod,
            entry_point: Some("cs_post"),
            compilation_options: Default::default(),
            cache: None,
        });

        let post_tex_mod = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("e3d_post_tex"),
            source: wgpu::ShaderSource::Wgsl(shaders::build_post_tex_shader().into()),
        });
        let post_tex_pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("e3d_post_tex_pl"),
            bind_group_layouts: &[&post_tex_bgl],
            immediate_size: 0,
        });
        let post_tex_pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("e3d_post_tex_pipe"),
            layout: Some(&post_tex_pl),
            module: &post_tex_mod,
            entry_point: Some("cs_post_tex"),
            compilation_options: Default::default(),
            cache: None,
        });
        let upscaler = UpscalerPipeline::new(device);
        #[cfg(all(target_os = "linux", not(target_arch = "wasm32")))]
        let dlss5 = Dlss5Pipeline::new(device);

        let scene_bg = create_scene_bg(device, &scene_bgl, &cam_buf, &scene_buffers);

        Self {
            quality,
            shading: ShadingMode::Pbr,
            hide_coplanar_wire: false,
            split_screen_x: None,
            scene_buffers,
            cam_buf,
            dn_bufs,
            post_buf,
            scene_bgl,
            pt_target_bgl,
            dn_bgl,
            post_bgl,
            post_tex_bgl,
            scene_bg,
            pt_pipeline,
            pt_rt_pipeline,
            vis_pass,
            dn_pipeline,
            post_pipeline,
            post_tex_pipeline,
            upscaler,
            #[cfg(all(target_os = "linux", not(target_arch = "wasm32")))]
            dlss5,
            upscaler_reset: true,
            last_frame_ms: 16.6,
            particles,
            gpu_skin_blas,
            uploaded_skin_rev: 0,
            gpu_fluid: None,
            targets: None,
            next_generation: 1,
            frame_index: 0,
            accumulated_samples: 0,
            last_cam_hash: 0,
            last_rendered_cam: None,
        }
    }

    pub fn spawn_particles(&mut self, queue: &wgpu::Queue, spawns: &[ParticleSpawn]) {
        self.particles.upload_spawns(queue, spawns);
    }

    pub fn step_particles(
        &self,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        dt: f32,
    ) {
        self.particles.step(queue, encoder, dt);
    }

    pub fn step_gpu_fluid(
        &mut self,
        gpu: &GpuShared,
        encoder: &mut wgpu::CommandEncoder,
        cfg: &GpuFluidConfig,
        dt: f32,
    ) {
        if !cfg.enabled {
            self.scene_buffers.volume_header.enabled = false;
            return;
        }
        let need_new = self
            .gpu_fluid
            .as_ref()
            .is_none_or(|s| s.dims() != cfg.dims);
        if need_new {
            self.gpu_fluid = Some(GpuFluidSolver::new(&gpu.device, cfg.dims));
        }
        let solver = self.gpu_fluid.as_mut().unwrap();
        if self
            .scene_buffers
            .ensure_volume_capacity(&gpu.device, solver.voxel_count())
        {
            self.scene_bg =
                create_scene_bg(&gpu.device, &self.scene_bgl, &self.cam_buf, &self.scene_buffers);
        }
        let hdr = solver.step_and_copy(&gpu.queue, encoder, cfg, dt, &self.scene_buffers.vol_buf);
        self.scene_buffers.volume_header = hdr;
    }

    pub fn reset_accumulation(&mut self) {
        self.accumulated_samples = 0;
        self.upscaler_reset = true;
    }

    pub fn set_frame_delta_ms(&mut self, dt_ms: f32) {
        self.last_frame_ms = dt_ms.clamp(0.5, 200.0);
    }

    pub fn active_upscaler_name(&self) -> &'static str {
        self.upscaler.active_label()
    }

    pub fn active_dlss5_passes(&self) -> u32 {
        #[cfg(all(target_os = "linux", not(target_arch = "wasm32")))]
        {
            self.dlss5.active_passes()
        }
        #[cfg(not(all(target_os = "linux", not(target_arch = "wasm32"))))]
        {
            0
        }
    }

    pub fn invalidate_scene(&mut self) {
        self.scene_buffers.uploaded_mesh_rev = 0;
        self.scene_buffers.uploaded_scene_rev = 0;
        self.scene_buffers.uploaded_texture_rev = 0;
        self.scene_buffers.uploaded_decal_rev = 0;
        self.scene_buffers.blas_cache.clear();
        self.scene_buffers.hw_rt.invalidate();
        self.gpu_skin_blas.invalidate();
        self.uploaded_skin_rev = 0;
        self.gpu_fluid = None;
        self.accumulated_samples = 0;
        self.upscaler_reset = true;
    }

    pub fn update_volume(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        header: GpuVolumeHeader,
        voxels: &[[f32; 2]],
    ) {
        if self.scene_buffers.sync_volume(device, queue, header, voxels) {
            self.scene_bg =
                create_scene_bg(device, &self.scene_bgl, &self.cam_buf, &self.scene_buffers);
        }
        self.accumulated_samples = 0;
    }

    fn ensure_targets(
        &mut self,
        device: &wgpu::Device,
        width: u32,
        height: u32,
        display_width: u32,
        display_height: u32,
    ) {
        let w = width.max(1);
        let h = height.max(1);
        let dw = display_width.max(1);
        let dh = display_height.max(1);
        if self.targets.as_ref().is_some_and(|t| {
            t.width == w && t.height == h && t.display_width == dw && t.display_height == dh
        }) {
            return;
        }
        let px_bytes_16 = (w as u64) * (h as u64) * 16;
        let px_bytes_8 = (w as u64) * (h as u64) * 8;
        let mk_buf = |label: &str, bytes: u64| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: bytes,
                usage: wgpu::BufferUsages::STORAGE
                    | wgpu::BufferUsages::COPY_SRC
                    | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        };
        let accum_bufs = [mk_buf("e3d_accum_0", px_bytes_8), mk_buf("e3d_accum_1", px_bytes_8)];
        let denoise_a = mk_buf("e3d_dn_a", px_bytes_8);
        let denoise_b = mk_buf("e3d_dn_b", px_bytes_8);
        let aov_albedo = mk_buf("e3d_aov_albedo", px_bytes_8);
        let nd_bufs = [mk_buf("e3d_aov_nd_0", px_bytes_16), mk_buf("e3d_aov_nd_1", px_bytes_16)];
        let mv_bufs = [mk_buf("e3d_aov_mv_0", px_bytes_8), mk_buf("e3d_aov_mv_1", px_bytes_8)];

        let output_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("e3d_output"),
            size: wgpu::Extent3d {
                width: dw,
                height: dh,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba16Float,
            usage: wgpu::TextureUsages::STORAGE_BINDING
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let output_view = output_tex.create_view(&wgpu::TextureViewDescriptor::default());

        let vis_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("e3d_vis_tex"),
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba32Uint,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let vis_view = vis_tex.create_view(&wgpu::TextureViewDescriptor::default());

        let depth_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("e3d_vis_depth"),
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Depth32Float,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        let depth_view = depth_tex.create_view(&wgpu::TextureViewDescriptor::default());

        let mk_pt_bg = |out_acc: &wgpu::Buffer, slot: usize| {
            let prev = 1 - slot;
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("e3d_pt_target_bg"),
                layout: &self.pt_target_bgl,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: out_acc.as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 1, resource: aov_albedo.as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 2, resource: nd_bufs[slot].as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 3, resource: mv_bufs[slot].as_entire_binding() },
                    wgpu::BindGroupEntry {
                        binding: 4,
                        resource: accum_bufs[prev].as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 5,
                        resource: nd_bufs[prev].as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 6,
                        resource: mv_bufs[prev].as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 7,
                        resource: wgpu::BindingResource::TextureView(&vis_view),
                    },
                ],
            })
        };
        let pt_target_direct = [mk_pt_bg(&accum_bufs[0], 0), mk_pt_bg(&accum_bufs[1], 1)];
        let pt_target_filtered = [mk_pt_bg(&denoise_b, 0), mk_pt_bg(&denoise_b, 1)];

        let mk_dn_bg =
            |u_buf: &wgpu::Buffer, src: &wgpu::Buffer, dst: &wgpu::Buffer, slot: usize| {
                device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("e3d_dn_bg"),
                    layout: &self.dn_bgl,
                    entries: &[
                        wgpu::BindGroupEntry { binding: 0, resource: u_buf.as_entire_binding() },
                        wgpu::BindGroupEntry { binding: 1, resource: src.as_entire_binding() },
                        wgpu::BindGroupEntry { binding: 2, resource: aov_albedo.as_entire_binding() },
                        wgpu::BindGroupEntry {
                            binding: 3,
                            resource: nd_bufs[slot].as_entire_binding(),
                        },
                        wgpu::BindGroupEntry { binding: 4, resource: dst.as_entire_binding() },
                        wgpu::BindGroupEntry {
                            binding: 5,
                            resource: mv_bufs[slot].as_entire_binding(),
                        },
                    ],
                })
            };
        let mk_dn_direct_chain = |slot: usize| {
            vec![
                mk_dn_bg(&self.dn_bufs[0], &accum_bufs[slot], &denoise_a, slot),
                mk_dn_bg(&self.dn_bufs[1], &denoise_a, &denoise_b, slot),
                mk_dn_bg(&self.dn_bufs[2], &denoise_b, &denoise_a, slot),
                mk_dn_bg(&self.dn_bufs[3], &denoise_a, &denoise_b, slot),
                mk_dn_bg(&self.dn_bufs[4], &denoise_b, &denoise_a, slot),
            ]
        };
        let mk_dn_filtered_chain = |slot: usize| {
            vec![
                mk_dn_bg(&self.dn_bufs[0], &denoise_b, &accum_bufs[slot], slot),
                mk_dn_bg(&self.dn_bufs[1], &accum_bufs[slot], &denoise_a, slot),
                mk_dn_bg(&self.dn_bufs[2], &denoise_a, &denoise_b, slot),
                mk_dn_bg(&self.dn_bufs[3], &denoise_b, &denoise_a, slot),
                mk_dn_bg(&self.dn_bufs[4], &denoise_a, &denoise_b, slot),
            ]
        };
        let dn_bgs_direct = [mk_dn_direct_chain(0), mk_dn_direct_chain(1)];
        let dn_bgs_filtered = [mk_dn_filtered_chain(0), mk_dn_filtered_chain(1)];

        let particle_bg_accum = [
            self.particles.create_composite_bg(device, &self.cam_buf, &nd_bufs[0], &accum_bufs[0]),
            self.particles.create_composite_bg(device, &self.cam_buf, &nd_bufs[1], &accum_bufs[1]),
        ];
        let particle_bg_a = [
            self.particles.create_composite_bg(device, &self.cam_buf, &nd_bufs[0], &denoise_a),
            self.particles.create_composite_bg(device, &self.cam_buf, &nd_bufs[1], &denoise_a),
        ];
        let particle_bg_b = [
            self.particles.create_composite_bg(device, &self.cam_buf, &nd_bufs[0], &denoise_b),
            self.particles.create_composite_bg(device, &self.cam_buf, &nd_bufs[1], &denoise_b),
        ];

        let mk_post_bg = |src: &wgpu::Buffer| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("e3d_post_bg"),
                layout: &self.post_bgl,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: self.post_buf.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry { binding: 1, resource: src.as_entire_binding() },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::TextureView(&output_view),
                    },
                ],
            })
        };
        let post_bg_accum = [mk_post_bg(&accum_bufs[0]), mk_post_bg(&accum_bufs[1])];
        let post_bg_a = mk_post_bg(&denoise_a);
        let post_bg_b = mk_post_bg(&denoise_b);

        let generation = self.next_generation;
        self.next_generation += 1;
        self.accumulated_samples = 0;
        self.last_rendered_cam = None;
        self.upscaler_reset = true;

        self.targets = Some(FrameTargets {
            width: w,
            height: h,
            display_width: dw,
            display_height: dh,
            generation,
            accum_bufs,
            denoise_a,
            denoise_b,
            aov_albedo,
            nd_bufs,
            mv_bufs,
            output_tex,
            output_view,
            _vis_tex: vis_tex,
            vis_view,
            _depth_tex: depth_tex,
            depth_view,
            pt_target_direct,
            pt_target_filtered,
            dn_bgs_direct,
            dn_bgs_filtered,
            particle_bg_accum,
            particle_bg_a,
            particle_bg_b,
            post_bg_accum,
            post_bg_a,
            post_bg_b,
        });
    }

    pub fn render_frame(
        &mut self,
        gpu: &GpuShared,
        encoder: &mut wgpu::CommandEncoder,
        scene: &Scene3D,
        meshes: &MeshLibrary,
        width: u32,
        height: u32,
    ) -> (&wgpu::TextureView, u64) {
        self.render_frame_scaled(gpu, encoder, scene, meshes, width, height, width, height)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn render_frame_scaled(
        &mut self,
        gpu: &GpuShared,
        encoder: &mut wgpu::CommandEncoder,
        scene: &Scene3D,
        meshes: &MeshLibrary,
        render_width: u32,
        render_height: u32,
        display_width: u32,
        display_height: u32,
    ) -> (&wgpu::TextureView, u64) {
        let is_diag = self.shading.is_diagnostic();
        let is_realtime = self.quality.mode == RenderMode::Realtime || is_diag;
        let rw = render_width.max(1);
        let rh = render_height.max(1);
        let req_dw = display_width.max(rw);
        let req_dh = display_height.max(rh);

        let prev_upscaler = self.upscaler.active();
        let resolved_upscaler = if is_realtime
            && !is_diag
            && self.quality.upscaler != UpscalerMode::Off
        {
            self.upscaler.resolve_mode(
                &gpu.device,
                &gpu.queue,
                self.quality.upscaler,
                (rw, rh),
                (req_dw, req_dh),
            )
        } else {
            self.upscaler.set_off();
            ResolvedUpscaler::Off
        };
        if resolved_upscaler != prev_upscaler {
            self.upscaler_reset = true;
        }
        let (dw, dh) = if resolved_upscaler != ResolvedUpscaler::Off {
            (req_dw, req_dh)
        } else {
            (rw, rh)
        };

        self.ensure_targets(&gpu.device, rw, rh, dw, dh);
        let (scene_changed, rebind) =
            self.scene_buffers
                .sync_scene(&gpu.device, &gpu.queue, scene, meshes);
        if rebind {
            self.scene_bg =
                create_scene_bg(&gpu.device, &self.scene_bgl, &self.cam_buf, &self.scene_buffers);
            self.vis_pass.rebind(
                &gpu.device,
                &self.scene_buffers.inst_buf,
                &self.scene_buffers.hw_rt.rt_pos_buf,
                &self.scene_buffers.tri_buf,
                &self.scene_buffers.mat_buf,
                &self.scene_buffers.tex_meta_buf,
            );
        }
        if rebind || self.uploaded_skin_rev != meshes.skin_revision {
            self.gpu_skin_blas.sync_and_dispatch(
                &gpu.device,
                &gpu.queue,
                encoder,
                &mut self.scene_buffers,
                meshes,
                rebind,
            );
            self.uploaded_skin_rev = meshes.skin_revision;
        }
        self.scene_buffers.hw_rt.encode_builds(encoder);
        if scene_changed {
            self.accumulated_samples = 0;
        }

        let cam_hash = hash_camera(
            &scene.camera,
            &scene.sky,
            self.shading,
            self.hide_coplanar_wire,
            self.split_screen_x,
        );
        if cam_hash != self.last_cam_hash || is_realtime {
            self.last_cam_hash = cam_hash;
            self.accumulated_samples = 0;
        }

        self.frame_index = self.frame_index.wrapping_add(1);
        let accum_uniform = if is_realtime {
            0u32
        } else {
            self.accumulated_samples = self.accumulated_samples.saturating_add(1);
            self.accumulated_samples
        };

        let t = self.targets.as_ref().unwrap();
        let (right, up, fwd) = scene.camera.basis();
        let cur_pos = [
            scene.camera.position.x as f32,
            scene.camera.position.y as f32,
            scene.camera.position.z as f32,
        ];
        let half_h = (0.5 * scene.camera.fov_y_rad()).tan();
        let cur_squeeze = scene.camera.anamorphic_squeeze;
        let aspect = t.width as f32 / (t.height.max(1) as f32);
        let half_w = half_h * aspect * cur_squeeze;

        let (prev_pos, p_right, p_up, p_fwd, p_half_h, p_squeeze) = if is_realtime {
            self.last_rendered_cam
                .unwrap_or((cur_pos, right, up, fwd, half_h, cur_squeeze))
        } else {
            let mut prev_cam = scene.camera;
            prev_cam.position = scene.camera.prev_position;
            prev_cam.target = scene.camera.prev_target;
            let (pr, pu, pf) = prev_cam.basis();
            (
                [
                    scene.camera.prev_position.x as f32,
                    scene.camera.prev_position.y as f32,
                    scene.camera.prev_position.z as f32,
                ],
                pr,
                pu,
                pf,
                half_h,
                cur_squeeze,
            )
        };
        let vol = self.scene_buffers.volume_header;

        let is_dlss_rr = resolved_upscaler == ResolvedUpscaler::DlssRr;
        let jitter_px = if resolved_upscaler != ResolvedUpscaler::Off {
            halton_jitter_px(self.frame_index, t.width, t.display_width)
        } else {
            [0.0, 0.0]
        };

        let temporal_alpha = if is_realtime
            && !is_diag
            && !is_dlss_rr
            && self.quality.temporal_anti_flicker
            && !self.quality.lock_noise_seed
            && self.last_rendered_cam.is_some()
        {
            self.quality.temporal_blend_alpha.clamp(0.05, 0.5)
        } else {
            0.0
        };
        let split_fp = self
            .split_screen_x
            .map(|x| (x.clamp(0.02, 0.98) * 10000.0).round() as u32)
            .unwrap_or(0);
        let use_vis_buf = self.scene_buffers.hw_rt.enabled
            && is_realtime
            && !is_diag
            && self.split_screen_x.is_none()
            && self.quality.spp_per_frame <= 1
            && (!self.scene_buffers.draw_spans.is_empty()
                || !self.scene_buffers.cutout_draw_spans.is_empty());
        let vis_buf_bit = if use_vis_buf { 0x4000_0000u32 } else { 0u32 };
        let opaque_shadow_bit = if !self.scene_buffers.has_transmissive {
            0x8000_0000u32
        } else {
            0u32
        };
        let (sky_zenith, sky_horizon, sun_rad) = precompute_sky_sun(&scene.sky, scene.ambient_color);

        let cam_uniform = GpuCameraUniform {
            cam_pos: [cur_pos[0], cur_pos[1], cur_pos[2], 0.0],
            cam_right: [right.x, right.y, right.z, 0.0],
            cam_up: [up.x, up.y, up.z, 0.0],
            cam_forward: [fwd.x, fwd.y, fwd.z, 0.0],
            prev_cam_pos: [prev_pos[0], prev_pos[1], prev_pos[2], 0.0],
            prev_cam_right: [p_right.x, p_right.y, p_right.z, p_squeeze],
            prev_cam_up: [p_up.x, p_up.y, p_up.z, p_half_h],
            prev_cam_forward: [p_fwd.x, p_fwd.y, p_fwd.z, 0.0],
            lens_params: [
                half_h,
                scene.camera.aperture_radius_m(),
                scene.camera.focus_distance_m,
                scene.camera.anamorphic_squeeze,
            ],
            shutter_params: [
                scene.camera.shutter_angle_deg / 360.0,
                scene.camera.aperture_blades as f32,
                if scene.camera.motion_blur_enabled { 1.0 } else { 0.0 },
                self.quality.adaptive_noise_threshold,
            ],
            sky_sun_dir: [
                scene.sky.sun_direction.x,
                scene.sky.sun_direction.y,
                scene.sky.sun_direction.z,
                scene.sky.sun_intensity,
            ],
            sky_params: [
                scene.sky.sun_angular_radius_rad,
                scene.sky.turbidity,
                scene.sky.ozone_density,
                if scene.sky.enabled { 1.0 } else { 0.0 },
            ],
            sky_ground: [
                scene.sky.ground_albedo.x,
                scene.sky.ground_albedo.y,
                scene.sky.ground_albedo.z,
                scene.sky.exposure_multiplier,
            ],
            ambient_color: [
                scene.ambient_color.x,
                scene.ambient_color.y,
                scene.ambient_color.z,
                if self.quality.lock_noise_seed { 1.0 } else { 0.0 },
            ],
            render_dims: [t.width, t.height, self.frame_index, accum_uniform],
            render_flags: [
                self.quality.max_bounces.max(1),
                self.quality.spp_per_frame.max(1),
                self.scene_buffers.tlas_node_count,
                self.scene_buffers.light_count,
            ],
            vol_min: [vol.bounds_min[0], vol.bounds_min[1], vol.bounds_min[2], vol.majorant],
            vol_max: [vol.bounds_max[0], vol.bounds_max[1], vol.bounds_max[2], temporal_alpha],
            vol_dims: [
                vol.dims[0],
                vol.dims[1],
                vol.dims[2],
                if vol.enabled { 1 } else { 0 },
            ],
            scene_extra: [
                self.scene_buffers.decal_count,
                self.particles.active_high_water,
                self.shading.as_u32() | if self.hide_coplanar_wire { 0x10000 } else { 0 },
                (split_fp & 0x3FFF_FFFF) | vis_buf_bit | opaque_shadow_bit,
            ],
            sky_zenith: [sky_zenith.x, sky_zenith.y, sky_zenith.z, jitter_px[0]],
            sky_horizon: [sky_horizon.x, sky_horizon.y, sky_horizon.z, jitter_px[1]],
            sun_rad: [
                sun_rad.x,
                sun_rad.y,
                sun_rad.z,
                if is_dlss_rr { 1.0 } else { 0.0 },
            ],
        };
        gpu.queue
            .write_buffer(&self.cam_buf, 0, bytemuck::bytes_of(&cam_uniform));

        let wg_x = t.width.div_ceil(8);
        let wg_y = t.height.div_ceil(8);
        let dn = self.quality.denoiser;
        let iters = if is_diag || is_dlss_rr {
            0
        } else if is_realtime {
            if dn.enabled {
                dn.iterations.clamp(1, 5)
            } else {
                1
            }
        } else if dn.enabled {
            dn.iterations.clamp(1, 3)
        } else {
            0
        };
        let slot = if is_realtime {
            (self.frame_index & 1) as usize
        } else {
            0usize
        };
        let feed_filtered_history =
            temporal_alpha > 0.0 && is_realtime && dn.enabled && iters >= 2;
        let pt_bg = if feed_filtered_history {
            &t.pt_target_filtered[slot]
        } else {
            &t.pt_target_direct[slot]
        };

        let near = scene.camera.near.max(0.01);
        let far = scene.camera.far.max(10.0);
        if use_vis_buf {
            let jit_ndc_x = -2.0 * jitter_px[0] / (t.width.max(1) as f32);
            let jit_ndc_y = 2.0 * jitter_px[1] / (t.height.max(1) as f32);
            let vis_cam = VisCameraUniform {
                cam_pos: [cur_pos[0], cur_pos[1], cur_pos[2], jit_ndc_x],
                cam_right: [right.x, right.y, right.z, jit_ndc_y],
                cam_up: [up.x, up.y, up.z, 0.0],
                cam_forward: [fwd.x, fwd.y, fwd.z, 0.0],
                proj_params: [half_w, half_h, near, far],
            };
            self.vis_pass.encode(
                &gpu.queue,
                encoder,
                &t.vis_view,
                &t.depth_view,
                &vis_cam,
                &self.scene_buffers.draw_spans,
                &self.scene_buffers.cutout_draw_spans,
                self.scene_buffers.hw_tmu.bg.as_ref(),
            );
        }

        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("e3d_pathtrace_pass"),
                timestamp_writes: None,
            });
            pass.set_pipeline(if is_realtime && !is_diag {
                &self.pt_rt_pipeline
            } else {
                &self.pt_pipeline
            });
            pass.set_bind_group(0, &self.scene_bg, &[]);
            pass.set_bind_group(1, pt_bg, &[]);
            if let Some(tmu_bg) = &self.scene_buffers.hw_tmu.bg {
                pass.set_bind_group(2, tmu_bg, &[]);
            }
            pass.dispatch_workgroups(wg_x, wg_y, 1);
        }

        for i in 0..iters {
            let step = if iters == 2 && i == 1 {
                3u32
            } else {
                1u32 << i
            };
            let is_last = i + 1 == iters;
            let mode = if is_realtime {
                if !dn.enabled || is_last {
                    2u32
                } else {
                    1u32
                }
            } else {
                1u32
            };
            let svgf_flag = if is_realtime && dn.enabled { 1.0 } else { 0.0 };
            let u = GpuDenoiseUniform {
                dims: [t.width, t.height, if !dn.enabled && is_realtime { 0 } else { step }, mode],
                params: [dn.phi_color, dn.phi_normal, dn.phi_depth, svgf_flag],
            };
            gpu.queue
                .write_buffer(&self.dn_bufs[i as usize], 0, bytemuck::bytes_of(&u));
        }

        let (final_particle_bg, final_post_bg, final_hdr_buf) = if iters == 0 {
            (
                &t.particle_bg_accum[slot],
                &t.post_bg_accum[slot],
                &t.accum_bufs[slot],
            )
        } else {
            let chain = if feed_filtered_history {
                &t.dn_bgs_filtered[slot]
            } else {
                &t.dn_bgs_direct[slot]
            };
            for i in 0..iters {
                let bg = &chain[i as usize];
                let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                    label: Some("e3d_denoise_pass"),
                    timestamp_writes: None,
                });
                pass.set_pipeline(&self.dn_pipeline);
                pass.set_bind_group(0, bg, &[]);
                pass.dispatch_workgroups(wg_x, wg_y, 1);
            }
            if feed_filtered_history {
                if iters % 2 == 0 {
                    (&t.particle_bg_a[slot], &t.post_bg_a, &t.denoise_a)
                } else {
                    (&t.particle_bg_b[slot], &t.post_bg_b, &t.denoise_b)
                }
            } else if iters % 2 == 1 {
                (&t.particle_bg_a[slot], &t.post_bg_a, &t.denoise_a)
            } else {
                (&t.particle_bg_b[slot], &t.post_bg_b, &t.denoise_b)
            }
        };

        self.particles
            .composite(encoder, final_particle_bg, t.width, t.height);

        let exposure = if is_diag {
            1.0
        } else {
            self.quality
                .post
                .exposure_override
                .unwrap_or_else(|| scene.camera.exposure_scale() * 140.0)
        };
        let tm_mode = if is_diag {
            2u32
        } else {
            match self.quality.post.tonemap {
                ToneMapMode::AgX => 0u32,
                ToneMapMode::Aces => 1u32,
                ToneMapMode::LinearHdr => 2u32,
            }
        };

        if resolved_upscaler != ResolvedUpscaler::Off {
            let reset = self.upscaler_reset || self.last_rendered_cam.is_none();
            self.upscaler_reset = false;
            let pos_v = Vec3::new(cur_pos[0], cur_pos[1], cur_pos[2]);
            let world_to_view = [
                right.x,
                up.x,
                fwd.x,
                0.0,
                right.y,
                up.y,
                fwd.y,
                0.0,
                right.z,
                up.z,
                fwd.z,
                0.0,
                -pos_v.dot(right),
                -pos_v.dot(up),
                -pos_v.dot(fwd),
                1.0,
            ];
            let z_scale = far / (far - near).max(1e-3);
            let view_to_clip = [
                1.0 / half_w.max(1e-4),
                0.0,
                0.0,
                0.0,
                0.0,
                1.0 / half_h.max(1e-4),
                0.0,
                0.0,
                0.0,
                0.0,
                z_scale,
                1.0,
                0.0,
                0.0,
                -near * z_scale,
                0.0,
            ];
            let upscaled_view = self.upscaler.execute(
                &gpu.device,
                &gpu.queue,
                encoder,
                resolved_upscaler,
                final_hdr_buf,
                &t.aov_albedo,
                &t.nd_bufs[slot],
                &t.mv_bufs[slot],
                false,
                (t.width, t.height),
                (t.display_width, t.display_height),
                near,
                far,
                half_w,
                half_h,
                jitter_px,
                reset,
                self.last_frame_ms,
                world_to_view,
                view_to_clip,
            );
            let post_u = GpuPostUniform {
                dims: [t.display_width, t.display_height, tm_mode, self.frame_index],
                params0: [
                    exposure,
                    if is_diag { 0.0 } else { self.quality.post.bloom_strength },
                    if is_diag { 0.0 } else { self.quality.post.chromatic_aberration },
                    if is_diag { 0.0 } else { self.quality.post.vignette_strength },
                ],
                params1: [
                    if is_diag { 0.0 } else { self.quality.post.sensor_noise },
                    self.split_screen_x.unwrap_or(-1.0),
                    0.0,
                    0.0,
                ],
            };
            gpu.queue
                .write_buffer(&self.post_buf, 0, bytemuck::bytes_of(&post_u));
            let post_tex_bg = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("e3d_post_tex_bg"),
                layout: &self.post_tex_bgl,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: self.post_buf.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(upscaled_view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::TextureView(&t.output_view),
                    },
                ],
            });
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("e3d_post_tex_pass"),
                timestamp_writes: None,
            });
            pass.set_pipeline(&self.post_tex_pipeline);
            pass.set_bind_group(0, &post_tex_bg, &[]);
            pass.dispatch_workgroups(
                t.display_width.div_ceil(8),
                t.display_height.div_ceil(8),
                1,
            );
        } else {
            let post_u = GpuPostUniform {
                dims: [t.width, t.height, tm_mode, self.frame_index],
                params0: [
                    exposure,
                    if is_diag { 0.0 } else { self.quality.post.bloom_strength },
                    if is_diag { 0.0 } else { self.quality.post.chromatic_aberration },
                    if is_diag { 0.0 } else { self.quality.post.vignette_strength },
                ],
                params1: [
                    if is_diag { 0.0 } else { self.quality.post.sensor_noise },
                    self.split_screen_x.unwrap_or(-1.0),
                    0.0,
                    0.0,
                ],
            };
            gpu.queue
                .write_buffer(&self.post_buf, 0, bytemuck::bytes_of(&post_u));

            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("e3d_post_pass"),
                timestamp_writes: None,
            });
            pass.set_pipeline(&self.post_pipeline);
            pass.set_bind_group(0, final_post_bg, &[]);
            pass.dispatch_workgroups(wg_x, wg_y, 1);
        }

        self.last_rendered_cam = Some((cur_pos, right, up, fwd, half_h, cur_squeeze));
        #[cfg(all(target_os = "linux", not(target_arch = "wasm32")))]
        if is_realtime && !is_diag && self.quality.dlss5.passes > 0 {
            let t_ref = self.targets.as_ref().unwrap();
            let out_dims = (t_ref.display_width, t_ref.display_height);
            if let Some(pair) = self.dlss5.process(
                &gpu.device,
                &gpu.queue,
                encoder,
                self.quality.dlss5,
                &t_ref.output_view,
                out_dims,
            ) {
                return pair;
            }
        } else {
            self.dlss5.clear_active();
        }
        let t_final = self.targets.as_ref().unwrap();
        (&t_final.output_view, t_final.generation)
    }

    pub fn output_texture(&self) -> Option<&wgpu::Texture> {
        #[cfg(all(target_os = "linux", not(target_arch = "wasm32")))]
        if let Some(tex) = self.dlss5.final_texture() {
            return Some(tex);
        }
        self.targets.as_ref().map(|t| &t.output_tex)
    }

    pub fn readback_rgba8(&self, gpu: &GpuShared) -> Option<(u32, u32, Vec<u8>)> {
        let t = self.targets.as_ref()?;
        let src_tex = self.output_texture()?;
        let w = t.display_width;
        let h = t.display_height;
        let bpp = 8u32;
        let unpadded_row = w * bpp;
        let padded_row = unpadded_row.div_ceil(256) * 256;
        let read_buf = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("e3d_readback"),
            size: (padded_row * h) as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut enc = gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("e3d_readback_enc"),
            });
        enc.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: src_tex,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &read_buf,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded_row),
                    rows_per_image: Some(h),
                },
            },
            wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
        );
        gpu.queue.submit(std::iter::once(enc.finish()));

        let slice = read_buf.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |r| {
            let _ = tx.send(r);
        });
        let _ = gpu.device.poll(wgpu::PollType::Wait {
            submission_index: None,
            timeout: None,
        });
        rx.recv().ok()?.ok()?;

        let mapped = slice.get_mapped_range();
        let mut rgba = vec![0u8; (w * h * 4) as usize];
        for y in 0..h as usize {
            let src_row =
                &mapped[y * padded_row as usize..y * padded_row as usize + unpadded_row as usize];
            for x in 0..w as usize {
                let off = x * 8;
                let r = f16_bits_to_f32(u16::from_le_bytes([src_row[off], src_row[off + 1]]));
                let g = f16_bits_to_f32(u16::from_le_bytes([src_row[off + 2], src_row[off + 3]]));
                let b = f16_bits_to_f32(u16::from_le_bytes([src_row[off + 4], src_row[off + 5]]));
                let dst = (y * w as usize + x) * 4;
                rgba[dst] = lin_to_srgb_u8(r);
                rgba[dst + 1] = lin_to_srgb_u8(g);
                rgba[dst + 2] = lin_to_srgb_u8(b);
                rgba[dst + 3] = 255;
            }
        }
        drop(mapped);
        read_buf.unmap();
        Some((w, h, rgba))
    }
}

#[cfg(all(test, feature = "image"))]
mod tests {
    use super::*;

    #[test]
    fn test_engine3d_pipelines_compile() {
        let gpu = crate::shot::gpu_renderer_with((64, 64), 1.0, true, None).expect("gpu").0;
        let sb = GpuSceneBuffers::empty(&gpu.device);
        let _vp = VisBufferPass::new(&gpu.device, sb.hw_tmu.bgl.as_ref());
        let _r = Engine3dRenderer::new(&gpu.device, RenderQuality::default());
    }
}
