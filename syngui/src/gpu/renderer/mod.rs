mod effects;
mod pipelines;
mod render;

pub(crate) use render::reset_suboptimal_reconfigure_budget;

use crate::core::sync::Mutex;
use crate::gpu::image_cache::ImageGpuCache;
use crate::gpu::image_store::ImageStore;
use crate::gpu::GpuShared;
use crate::render::{Batcher, ShaderType};
use crate::text::FontAtlas;
use std::sync::Arc;
use wgpu::util::DeviceExt;

/// Уникальных клипов за кадр (uniform-слот на каждый, 256 байт). Свыше —
/// батч теряет скругление клипа, прямоугольный scissor остаётся.
const MAX_CLIP_SLOTS: usize = 256;

const UNIFORM_ALIGN: usize = 256;

#[repr(C)]
#[derive(Clone, Copy, Debug, bytemuck::Pod, bytemuck::Zeroable)]
struct Uniforms {
    resolution: [f32; 2],
    time: f32,
    scale_factor: f32,
    clip_rect: [f32; 4],
    clip_corner_radius: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, bytemuck::Pod, bytemuck::Zeroable)]
struct UniformSlot {
    uniforms: Uniforms,
    _pad: [u8; UNIFORM_ALIGN - std::mem::size_of::<Uniforms>()],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, bytemuck::Pod, bytemuck::Zeroable)]
struct BlurUniforms {
    resolution: [f32; 2],
    direction: [f32; 2],
    radius: f32,
    _padding: f32,
    _padding2: [f32; 2],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, bytemuck::Pod, bytemuck::Zeroable)]
struct PostProcessUniforms {
    resolution: [f32; 2],
    effect_type: f32,
    intensity: f32,
    params: [f32; 4],
    time: f32,
    _padding: [f32; 3],
    params2: [f32; 4],
    bounds: [f32; 4],
}

pub struct RenderStats {
    pub draw_calls: usize,
    pub vertex_count: usize,
}

impl Default for RenderStats {
    fn default() -> Self {
        Self {
            draw_calls: 0,
            vertex_count: 0,
        }
    }
}

#[repr(C)]
#[derive(Copy, Clone, Debug, bytemuck::Pod, bytemuck::Zeroable)]
pub(super) struct BlendUniforms {
    mode: u32,
    srgb_input: f32,
    _pad0: f32,
    _pad1: f32,
}

pub struct Renderer {
    rect_pipeline: wgpu::RenderPipeline,
    rect_flat_pipeline: wgpu::RenderPipeline,
    rect_rounded_pipeline: wgpu::RenderPipeline,
    text_pipeline: wgpu::RenderPipeline,
    text_mono_pipeline: wgpu::RenderPipeline,
    shadow_pipeline: wgpu::RenderPipeline,
    inner_shadow_pipeline: wgpu::RenderPipeline,
    line_pipeline: wgpu::RenderPipeline,
    blur_pipeline: wgpu::RenderPipeline,
    postprocess_pipeline: wgpu::RenderPipeline,
    blit_pipeline: wgpu::RenderPipeline,
    glow_shadow_pipeline: wgpu::RenderPipeline,
    glow_blit_pipeline: wgpu::RenderPipeline,
    blend_pipeline: wgpu::RenderPipeline,
    projected_pipeline: wgpu::RenderPipeline,
    image_pipeline: wgpu::RenderPipeline,
    /// Видеокадры в YUV (`ImageData::yuv`): перевод цвета в шейдере.
    yuv_pipeline: wgpu::RenderPipeline,

    uniform_buffer: wgpu::Buffer,
    uniform_bind_group: wgpu::BindGroup,
    /// Раскладки униформ проходов: у каждого прохода свой буфер (см. effects.rs).
    blur_uniform_bgl: wgpu::BindGroupLayout,
    postprocess_uniform_bgl: wgpu::BindGroupLayout,
    blend_uniform_bgl: wgpu::BindGroupLayout,

    text_bind_group: wgpu::BindGroup,

    pub font_atlas: std::sync::Arc<crate::core::sync::Mutex<FontAtlas>>,

    image_gpu_cache: ImageGpuCache,
    pub image_store: Arc<Mutex<ImageStore>>,

    #[cfg(feature = "map")]
    tile_atlas_bind_group: Option<wgpu::BindGroup>,
    #[cfg(feature = "map")]
    pub tile_atlas:
        Option<std::sync::Arc<crate::core::sync::Mutex<crate::gpu::tile_atlas::TileAtlas>>>,

    batcher: Batcher,
    width: u32,
    height: u32,
    logical_width: u32,
    logical_height: u32,

    scene_texture: Option<wgpu::Texture>,
    scene_view: Option<wgpu::TextureView>,
    scene_bind_group: Option<wgpu::BindGroup>,
    surface_format: wgpu::TextureFormat,

    texture_pool: crate::gpu::texture_pool::TexturePool,
    fullscreen_vertex_buffer: wgpu::Buffer,
    fullscreen_index_buffer: wgpu::Buffer,

    start_time: web_time::Instant,

    gpu_buffers: Vec<GpuBatchBuffers>,
    /// Геометрия всего кадра в двух общих буферах (вершины + индексы),
    /// заливаемых одним write_buffer: раньше на каждый draw call
    /// создавались и уничтожались два wgpu-буфера — на GL это ~900
    /// glGenBuffers/glBufferData за кадр. Две пары чередуются по кадрам,
    /// чтобы запись не ждала GPU, читающего предыдущий кадр.
    frame_geom: [FrameGeometry; 2],
    frame_geom_idx: usize,
    frame_vertices: Vec<crate::render::Vertex>,
    frame_indices: Vec<u32>,

    staging_belt: Option<wgpu::util::StagingBelt>,
    throughput_buffer: Option<wgpu::Buffer>,
    staging_belt_enabled: bool,

    /// Зовётся прямо перед выводом кадра (`present`): окно просит у
    /// композитора отклик кадра (Wayland frame callback), и следующий кадр
    /// winit отдаёт только после него. Без этого скрытое или свёрнутое окно,
    /// которое продолжает перерисовываться (прогресс фоновой работы),
    /// выводило кадры дальше; драйвер (Mesa Vulkan, FIFO) ждал отклика,
    /// которого композитор свёрнутому окну не шлёт, и главный поток вставал
    /// до разворачивания окна. Ставится на один кадр (`set_pre_present`).
    pre_present: Option<Box<dyn FnOnce() + Send>>,
}

#[derive(Default)]
struct FrameGeometry {
    vertex: Option<wgpu::Buffer>,
    vertex_cap: u64,
    index: Option<wgpu::Buffer>,
    index_cap: u64,
}

impl FrameGeometry {
    /// Гарантирует буфер ёмкостью ≥ `needed` байт (рост степенями двойки,
    /// минимум 64 КБ) и возвращает его.
    fn ensure(
        device: &wgpu::Device,
        slot: &mut Option<wgpu::Buffer>,
        cap: &mut u64,
        needed: u64,
        usage: wgpu::BufferUsages,
        label: &str,
    ) -> bool {
        if slot.is_some() && *cap >= needed {
            return false;
        }
        let mut size = (*cap).max(64 * 1024);
        while size < needed {
            size *= 2;
        }
        *slot = Some(device.create_buffer(&wgpu::BufferDescriptor {
            label: Some(label),
            size,
            usage: usage | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        }));
        *cap = size;
        true
    }
}

const FULLSCREEN_VERTICES: [[f32; 4]; 4] = [
    [-1.0, -1.0, 0.0, 1.0],
    [1.0, -1.0, 1.0, 1.0],
    [1.0, 1.0, 1.0, 0.0],
    [-1.0, 1.0, 0.0, 0.0],
];

const FULLSCREEN_INDICES: [u32; 6] = [0, 1, 2, 0, 2, 3];

/// Один draw call кадра: диапазон индексов в общем буфере кадра
/// (`FrameGeometry`); вершины уже смещены базой при сборке.
struct GpuBatchBuffers {
    index_start: u32,
    index_count: u32,
    shader_type: ShaderType,
    clip_rect: crate::render::ClipRect,
    texture_id: Option<crate::render::TextureId>,
    uniform_offset: u32,
}

#[derive(Clone, Copy, Debug)]
enum EffectTarget {
    Scene,
    Pool(crate::gpu::texture_pool::PoolHandle),
}

#[allow(dead_code)]
enum EffectRenderStep {
    DrawBatches {
        target: EffectTarget,
        buf_range: std::ops::Range<usize>,
        clear: bool,
        clear_color: [f64; 4],
    },
    BlurPass {
        source: crate::gpu::texture_pool::PoolHandle,
        dest: crate::gpu::texture_pool::PoolHandle,
        radius: f32,
        direction: [f32; 2],
        /// Область (логические px), за пределами которой результат прохода
        /// не нужен, и запас в физических пикселях вокруг неё. `None` —
        /// проход на весь кадр.
        region: Option<([f32; 4], u32)>,
    },
    PostProcess {
        source: crate::gpu::texture_pool::PoolHandle,
        dest: crate::gpu::texture_pool::PoolHandle,
        effect_type: f32,
        intensity: f32,
        params: [f32; 4],
        params2: [f32; 4],
        time: f32,
        bounds: [f32; 4],
    },
    Composite {
        source: crate::gpu::texture_pool::PoolHandle,
        dest: EffectTarget,
    },
    CompositeAdditive {
        source: crate::gpu::texture_pool::PoolHandle,
        dest: EffectTarget,
    },
    CompositeBounded {
        source: crate::gpu::texture_pool::PoolHandle,
        dest: EffectTarget,
        bounds: [f32; 4],
    },
    CopySceneToPool {
        dest: crate::gpu::texture_pool::PoolHandle,
    },
    CopyTargetToPool {
        source: EffectTarget,
        dest: crate::gpu::texture_pool::PoolHandle,
    },
    CompositeBlend {
        source: crate::gpu::texture_pool::PoolHandle,
        backdrop: crate::gpu::texture_pool::PoolHandle,
        dest: EffectTarget,
        mode: u32,
    },
    /// Слой четырёхугольниками в однородных координатах (3D, отражение).
    CompositeProjected {
        source: crate::gpu::texture_pool::PoolHandle,
        dest: EffectTarget,
        quads: Vec<crate::core::ProjectedQuad>,
    },
}

impl Renderer {
    pub fn new(
        gpu: &GpuShared,
        surface_format: wgpu::TextureFormat,
        width: u32,
        height: u32,
        logical_width: u32,
        logical_height: u32,
        preferred_font_family: Option<String>,
    ) -> Self {
        let uniform_buffer_size = (UNIFORM_ALIGN * MAX_CLIP_SLOTS) as u64;
        let uniform_buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("Uniform Buffer"),
            size: uniform_buffer_size,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let uniform_bgl = gpu
            .device
            .create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("Uniform BGL"),
                entries: &[wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX | wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: true,
                        min_binding_size: wgpu::BufferSize::new(
                            std::mem::size_of::<Uniforms>() as u64
                        ),
                    },
                    count: None,
                }],
            });
        let uniform_bind_group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Uniform BG"),
            layout: &uniform_bgl,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                    buffer: &uniform_buffer,
                    offset: 0,
                    size: wgpu::BufferSize::new(std::mem::size_of::<Uniforms>() as u64),
                }),
            }],
        });

        let font_atlas = FontAtlas::with_config(&gpu.device, &gpu.queue, preferred_font_family);

        let text_bgl = gpu
            .device
            .create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("Text BGL"),
                entries: &[
                    wgpu::BindGroupLayoutEntry {
                        binding: 0,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Texture {
                            sample_type: wgpu::TextureSampleType::Float { filterable: true },
                            view_dimension: wgpu::TextureViewDimension::D2,
                            multisampled: false,
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 1,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                        count: None,
                    },
                ],
            });
        let text_bind_group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Text BG"),
            layout: &text_bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&font_atlas.texture_view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&font_atlas.sampler),
                },
            ],
        });

        let texture_pool =
            crate::gpu::texture_pool::TexturePool::new(&gpu.device, surface_format, width, height);

        let blur_uniform_bgl =
            gpu.device
                .create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                    label: Some("Blur Uniform BGL"),
                    entries: &[wgpu::BindGroupLayoutEntry {
                        binding: 0,
                        visibility: wgpu::ShaderStages::VERTEX | wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Buffer {
                            ty: wgpu::BufferBindingType::Uniform,
                            has_dynamic_offset: false,
                            min_binding_size: None,
                        },
                        count: None,
                    }],
                });
        let pp_uniform_bgl =
            gpu.device
                .create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                    label: Some("PostProcess Uniform BGL"),
                    entries: &[wgpu::BindGroupLayoutEntry {
                        binding: 0,
                        visibility: wgpu::ShaderStages::VERTEX | wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Buffer {
                            ty: wgpu::BufferBindingType::Uniform,
                            has_dynamic_offset: false,
                            min_binding_size: None,
                        },
                        count: None,
                    }],
                });

        let fullscreen_vertex_buffer =
            gpu.device
                .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("Fullscreen Vertex Buffer"),
                    contents: bytemuck::cast_slice(&FULLSCREEN_VERTICES),
                    usage: wgpu::BufferUsages::VERTEX,
                });
        let fullscreen_index_buffer =
            gpu.device
                .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("Fullscreen Index Buffer"),
                    contents: bytemuck::cast_slice(&FULLSCREEN_INDICES),
                    usage: wgpu::BufferUsages::INDEX,
                });

        let rect_shader = gpu
            .device
            .create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("Rect Shader"),
                source: wgpu::ShaderSource::Wgsl(
                    encode_output(
                        &rect_shader_source(),
                        if vertex_srgb(surface_format) {
                            &["fs_main"]
                        } else {
                            &["fs_main", "fs_flat", "fs_rounded"]
                        },
                        encodes_srgb_output(surface_format),
                    )
                    .into(),
                ),
            });
        let rect_pipeline_layout =
            gpu.device
                .create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                    label: Some("Rect Pipeline Layout"),
                    bind_group_layouts: &[&uniform_bgl],
                    immediate_size: 0,
                });
        let rect_pipeline = Self::create_pipeline(
            &gpu.device,
            "Rect Pipeline",
            &rect_pipeline_layout,
            &rect_shader,
            surface_format,
        );
        let rect_flat_pipeline = Self::create_pipeline_fs(
            &gpu.device,
            "Rect Flat Pipeline",
            &rect_pipeline_layout,
            &rect_shader,
            surface_format,
            "fs_flat",
        );
        let rect_rounded_pipeline = Self::create_pipeline_fs(
            &gpu.device,
            "Rect Rounded Pipeline",
            &rect_pipeline_layout,
            &rect_shader,
            surface_format,
            "fs_rounded",
        );

        let text_shader = gpu
            .device
            .create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("Text Shader"),
                source: wgpu::ShaderSource::Wgsl(
                    encode_output(
                        &text_shader_source(vertex_srgb(surface_format)),
                        if vertex_srgb(surface_format) {
                            &["fs_main"]
                        } else {
                            &["fs_main", "fs_mono"]
                        },
                        encodes_srgb_output(surface_format),
                    )
                    .into(),
                ),
            });
        let text_pipeline_layout =
            gpu.device
                .create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                    label: Some("Text Pipeline Layout"),
                    bind_group_layouts: &[&uniform_bgl, &text_bgl],
                    immediate_size: 0,
                });
        let text_pipeline = Self::create_pipeline(
            &gpu.device,
            "Text Pipeline",
            &text_pipeline_layout,
            &text_shader,
            surface_format,
        );
        let text_mono_pipeline = Self::create_pipeline_fs(
            &gpu.device,
            "Text Mono Pipeline",
            &text_pipeline_layout,
            &text_shader,
            surface_format,
            "fs_mono",
        );

        let shadow_shader = gpu
            .device
            .create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("Shadow Shader"),
                source: wgpu::ShaderSource::Wgsl(
                    encode_output(
                        include_str!("../shadow.wgsl"),
                        if vertex_srgb(surface_format) {
                            &[]
                        } else {
                            &["fs_main"]
                        },
                        encodes_srgb_output(surface_format),
                    )
                    .into(),
                ),
            });
        let shadow_pipeline_layout =
            gpu.device
                .create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                    label: Some("Shadow Pipeline Layout"),
                    bind_group_layouts: &[&uniform_bgl],
                    immediate_size: 0,
                });
        let shadow_pipeline = Self::create_pipeline(
            &gpu.device,
            "Shadow Pipeline",
            &shadow_pipeline_layout,
            &shadow_shader,
            surface_format,
        );

        let glow_shadow_pipeline = Self::create_pipeline_additive(
            &gpu.device,
            "Glow Shadow Pipeline",
            &shadow_pipeline_layout,
            &shadow_shader,
            surface_format,
        );

        let inner_shadow_shader = gpu
            .device
            .create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("Inner Shadow Shader"),
                source: wgpu::ShaderSource::Wgsl(
                    encode_output(
                        include_str!("../inner_shadow.wgsl"),
                        &["fs_main"],
                        encodes_srgb_output(surface_format),
                    )
                    .into(),
                ),
            });
        let inner_shadow_pipeline_layout =
            gpu.device
                .create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                    label: Some("Inner Shadow Pipeline Layout"),
                    bind_group_layouts: &[&uniform_bgl],
                    immediate_size: 0,
                });
        let inner_shadow_pipeline = Self::create_pipeline(
            &gpu.device,
            "Inner Shadow Pipeline",
            &inner_shadow_pipeline_layout,
            &inner_shadow_shader,
            surface_format,
        );

        let line_shader = gpu
            .device
            .create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("Line Shader"),
                source: wgpu::ShaderSource::Wgsl(
                    encode_output(
                        include_str!("../line.wgsl"),
                        &["fs_main"],
                        encodes_srgb_output(surface_format),
                    )
                    .into(),
                ),
            });
        let line_pipeline_layout =
            gpu.device
                .create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                    label: Some("Line Pipeline Layout"),
                    bind_group_layouts: &[&uniform_bgl],
                    immediate_size: 0,
                });
        let line_pipeline = Self::create_pipeline(
            &gpu.device,
            "Line Pipeline",
            &line_pipeline_layout,
            &line_shader,
            surface_format,
        );

        let blur_shader = gpu
            .device
            .create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("Blur Shader"),
                source: wgpu::ShaderSource::Wgsl(include_str!("../blur.wgsl").into()),
            });
        let blur_pipeline_layout =
            gpu.device
                .create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                    label: Some("Blur Pipeline Layout"),
                    bind_group_layouts: &[&blur_uniform_bgl, texture_pool.bind_group_layout()],
                    immediate_size: 0,
                });
        let blur_pipeline = Self::create_fullscreen_pipeline(
            &gpu.device,
            "Blur Pipeline",
            &blur_pipeline_layout,
            &blur_shader,
            surface_format,
        );

        let postprocess_shader = gpu
            .device
            .create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("PostProcess Shader"),
                source: wgpu::ShaderSource::Wgsl(include_str!("../postprocess.wgsl").into()),
            });
        let postprocess_pipeline_layout =
            gpu.device
                .create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                    label: Some("PostProcess Pipeline Layout"),
                    bind_group_layouts: &[&pp_uniform_bgl, texture_pool.bind_group_layout()],
                    immediate_size: 0,
                });
        let postprocess_pipeline = Self::create_fullscreen_pipeline(
            &gpu.device,
            "PostProcess Pipeline",
            &postprocess_pipeline_layout,
            &postprocess_shader,
            surface_format,
        );

        let blit_shader = gpu
            .device
            .create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("Blit Shader"),
                source: wgpu::ShaderSource::Wgsl(include_str!("../blit.wgsl").into()),
            });
        let blit_pipeline_layout =
            gpu.device
                .create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                    label: Some("Blit Pipeline Layout"),
                    bind_group_layouts: &[texture_pool.bind_group_layout()],
                    immediate_size: 0,
                });
        let blit_pipeline = Self::create_fullscreen_pipeline(
            &gpu.device,
            "Blit Pipeline",
            &blit_pipeline_layout,
            &blit_shader,
            surface_format,
        );

        let glow_blit_pipeline = Self::create_fullscreen_pipeline_additive(
            &gpu.device,
            "Glow Blit Pipeline",
            &blit_pipeline_layout,
            &blit_shader,
            surface_format,
        );

        let blend_uniform_bgl =
            gpu.device
                .create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                    label: Some("Blend Uniform BGL"),
                    entries: &[wgpu::BindGroupLayoutEntry {
                        binding: 0,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Buffer {
                            ty: wgpu::BufferBindingType::Uniform,
                            has_dynamic_offset: false,
                            min_binding_size: wgpu::BufferSize::new(
                                std::mem::size_of::<BlendUniforms>() as u64,
                            ),
                        },
                        count: None,
                    }],
                });
        let blend_shader = gpu
            .device
            .create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("Blend Shader"),
                source: wgpu::ShaderSource::Wgsl(include_str!("../blend.wgsl").into()),
            });
        let blend_pipeline_layout =
            gpu.device
                .create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                    label: Some("Blend Pipeline Layout"),
                    bind_group_layouts: &[
                        texture_pool.bind_group_layout(),
                        texture_pool.bind_group_layout(),
                        &blend_uniform_bgl,
                    ],
                    immediate_size: 0,
                });
        let blend_pipeline = Self::create_fullscreen_pipeline_replace(
            &gpu.device,
            "Blend Pipeline",
            &blend_pipeline_layout,
            &blend_shader,
            surface_format,
        );

        let projected_shader = gpu
            .device
            .create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("Projected Blit Shader"),
                source: wgpu::ShaderSource::Wgsl(include_str!("../blit3d.wgsl").into()),
            });
        let projected_pipeline = Self::create_projected_pipeline(
            &gpu.device,
            "Projected Blit Pipeline",
            &blit_pipeline_layout,
            &projected_shader,
            surface_format,
        );

        let image_gpu_cache = ImageGpuCache::new(&gpu.device);
        let image_shader = gpu
            .device
            .create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("Image Shader"),
                source: wgpu::ShaderSource::Wgsl(
                    encode_output(
                        include_str!("../text.wgsl"),
                        &["fs_main"],
                        encodes_srgb_output(surface_format),
                    )
                    .into(),
                ),
            });
        let image_pipeline_layout =
            gpu.device
                .create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                    label: Some("Image Pipeline Layout"),
                    bind_group_layouts: &[&uniform_bgl, image_gpu_cache.bind_group_layout()],
                    immediate_size: 0,
                });
        let image_pipeline = Self::create_pipeline(
            &gpu.device,
            "Image Pipeline",
            &image_pipeline_layout,
            &image_shader,
            surface_format,
        );
        let yuv_shader = gpu
            .device
            .create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("YUV Shader"),
                source: wgpu::ShaderSource::Wgsl(
                    encode_output(
                        include_str!("../yuv.wgsl"),
                        &["fs_main"],
                        encodes_srgb_output(surface_format),
                    )
                    .into(),
                ),
            });
        let yuv_pipeline_layout =
            gpu.device
                .create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                    label: Some("YUV Pipeline Layout"),
                    bind_group_layouts: &[&uniform_bgl, image_gpu_cache.yuv_bind_group_layout()],
                    immediate_size: 0,
                });
        let yuv_pipeline = Self::create_pipeline(
            &gpu.device,
            "YUV Pipeline",
            &yuv_pipeline_layout,
            &yuv_shader,
            surface_format,
        );

        Self {
            rect_pipeline,
            rect_flat_pipeline,
            rect_rounded_pipeline,
            text_pipeline,
            text_mono_pipeline,
            shadow_pipeline,
            inner_shadow_pipeline,
            line_pipeline,
            blur_pipeline,
            postprocess_pipeline,
            blit_pipeline,
            glow_shadow_pipeline,
            glow_blit_pipeline,
            blend_pipeline,
            projected_pipeline,
            image_pipeline,
            yuv_pipeline,
            uniform_buffer,
            uniform_bind_group,
            blur_uniform_bgl: blur_uniform_bgl.clone(),
            postprocess_uniform_bgl: pp_uniform_bgl.clone(),
            blend_uniform_bgl,
            text_bind_group,
            font_atlas: std::sync::Arc::new(crate::core::sync::Mutex::new(font_atlas)),
            image_gpu_cache,
            image_store: Arc::new(Mutex::new(ImageStore::new())),
            #[cfg(feature = "map")]
            tile_atlas_bind_group: None,
            #[cfg(feature = "map")]
            tile_atlas: None,
            batcher: {
                let mut b = Batcher::new();
                // Цвет лёгких конвейеров кодируется в вершинах (их точки входа без обёртки sRGB).
                b.srgb_vertex = vertex_srgb(surface_format);
                b
            },
            width,
            height,
            logical_width,
            logical_height,
            scene_texture: None,
            scene_view: None,
            scene_bind_group: None,
            surface_format,
            texture_pool,
            fullscreen_vertex_buffer,
            fullscreen_index_buffer,
            start_time: web_time::Instant::now(),
            gpu_buffers: Vec::new(),
            frame_geom: [FrameGeometry::default(), FrameGeometry::default()],
            frame_geom_idx: 0,
            frame_vertices: Vec::new(),
            frame_indices: Vec::new(),
            staging_belt: None,
            throughput_buffer: None,
            staging_belt_enabled: false,
            pre_present: None,
        }
    }

    /// Действие перед выводом следующего кадра (один раз) — см. поле
    /// `pre_present`. Кадр без вывода (ошибка поверхности) действие не
    /// зовёт: отклик без коммита поверхности не пришёл бы никогда, и окно
    /// перестало бы рисоваться.
    pub fn set_pre_present(&mut self, f: Option<Box<dyn FnOnce() + Send>>) {
        self.pre_present = f;
    }

    pub fn set_staging_belt(&mut self, enabled: bool, device: &wgpu::Device) {
        self.staging_belt_enabled = enabled;
        if enabled {
            if self.staging_belt.is_none() {
                self.staging_belt = Some(wgpu::util::StagingBelt::new(device.clone(), 1024 * 1024));
            }
            if self.throughput_buffer.is_none() {
                self.throughput_buffer = Some(device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("throughput-belt"),
                    size: 4 * 1024 * 1024,
                    usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::VERTEX,
                    mapped_at_creation: false,
                }));
            }
        }
    }

    pub fn staging_belt_enabled(&self) -> bool {
        self.staging_belt_enabled
    }

    #[cfg(feature = "map")]
    pub fn ensure_tile_atlas(&mut self, gpu: &GpuShared) {
        if self.tile_atlas.is_some() {
            return;
        }

        let tile_atlas = crate::gpu::tile_atlas::TileAtlas::with_capacity(
            &gpu.device,
            &gpu.queue,
            self.tiles_for_viewport(),
        );

        let tile_bind_group = Self::create_tile_atlas_bind_group(
            gpu,
            self.image_gpu_cache.bind_group_layout(),
            &tile_atlas,
        );

        self.tile_atlas = Some(std::sync::Arc::new(crate::core::sync::Mutex::new(
            tile_atlas,
        )));
        self.tile_atlas_bind_group = Some(tile_bind_group);
    }

    #[cfg(feature = "map")]
    fn create_tile_atlas_bind_group(
        gpu: &GpuShared,
        layout: &wgpu::BindGroupLayout,
        atlas: &crate::gpu::tile_atlas::TileAtlas,
    ) -> wgpu::BindGroup {
        gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Tile Atlas BG"),
            layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&atlas.texture_view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&atlas.sampler),
                },
            ],
        })
    }

    #[cfg(feature = "map")]
    fn tiles_for_viewport(&self) -> usize {
        const TILE: f32 = 256.0;
        let cols = (self.logical_width as f32 / TILE).ceil() as usize + 1;
        let rows = (self.logical_height as f32 / TILE).ceil() as usize + 1;
        cols * rows * 5 / 4
    }

    #[cfg(feature = "map")]
    pub(super) fn sync_tile_atlas(&mut self, gpu: &GpuShared) {
        let Some(tile_atlas) = self.tile_atlas.clone() else {
            return;
        };
        let needed = self.tiles_for_viewport();

        let grown = {
            let Ok(mut atlas) = tile_atlas.lock() else {
                return;
            };
            atlas.upload(&gpu.queue);
            atlas.end_frame();
            atlas.ensure_capacity(&gpu.device, &gpu.queue, needed)
        };

        if grown {
            if let Ok(atlas) = tile_atlas.lock() {
                self.tile_atlas_bind_group = Some(Self::create_tile_atlas_bind_group(
                    gpu,
                    self.image_gpu_cache.bind_group_layout(),
                    &atlas,
                ));
            }
        }
    }

    fn ensure_scene_texture(&mut self, device: &wgpu::Device) {
        if self.scene_texture.is_some() {
            return;
        }
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("Scene Texture"),
            size: wgpu::Extent3d {
                width: self.width.max(1),
                height: self.height.max(1),
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: self.surface_format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_SRC
                | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Scene BG"),
            layout: self.texture_pool.bind_group_layout(),
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&device.create_sampler(
                        &wgpu::SamplerDescriptor {
                            label: Some("Scene Sampler"),
                            mag_filter: wgpu::FilterMode::Linear,
                            min_filter: wgpu::FilterMode::Linear,
                            ..Default::default()
                        },
                    )),
                },
            ],
        });
        self.scene_texture = Some(texture);
        self.scene_view = Some(view);
        self.scene_bind_group = Some(bind_group);
    }

    pub fn resize(
        &mut self,
        device: &wgpu::Device,
        width: u32,
        height: u32,
        logical_width: u32,
        logical_height: u32,
    ) {
        self.width = width;
        self.height = height;
        self.logical_width = logical_width;
        self.logical_height = logical_height;
        self.scene_texture = None;
        self.scene_view = None;
        self.scene_bind_group = None;
        self.texture_pool.resize(device, width, height);
    }

    /// Формат цели, под который собраны конвейеры: рендерер можно передать
    /// другой поверхности того же формата (см. [`Self::resize`]).
    pub fn surface_format(&self) -> wgpu::TextureFormat {
        self.surface_format
    }

    pub fn font_atlas_stats(&self) -> crate::text::FontAtlasStats {
        self.font_atlas
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .memory_stats()
    }
}

/// Отладка скорости GPU: `SYNGUI_DEBUG_SKIP=rect[_general|_flat|_rounded],text,shadow,inner_shadow,image,effect,line,glow_shadow`
/// (или `all`) — пакеты этих видов не рисуются; по разнице времени кадра видно, что дорого.
pub(super) fn debug_skip(t: crate::render::ShaderType) -> bool {
    use crate::render::ShaderType as S;
    static MASK: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    let mask = *MASK.get_or_init(|| {
        let v = std::env::var("SYNGUI_DEBUG_SKIP").unwrap_or_default();
        let mut m = 0u32;
        for name in v.split(',').map(str::trim) {
            m |= match name {
                "all" => u32::MAX,
                "rect" => {
                    1 << S::Rect as u32 | 1 << S::RectFlat as u32 | 1 << S::RectRounded as u32
                }
                "rect_general" => 1 << S::Rect as u32,
                "rect_flat" => 1 << S::RectFlat as u32,
                "rect_rounded" => 1 << S::RectRounded as u32,
                "text" => 1 << S::Text as u32 | 1 << S::TextMono as u32,
                "shadow" => 1 << S::Shadow as u32,
                "inner_shadow" => 1 << S::InnerShadow as u32,
                "image" => 1 << S::Image as u32,
                "effect" => 1 << S::Effect as u32,
                "line" => 1 << S::Line as u32,
                "glow_shadow" => 1 << S::GlowShadow as u32,
                _ => 0,
            };
        }
        m
    });
    mask != 0 && mask & (1 << t as u32) != 0
}

/// Шейдер прямоугольников; `SYNGUI_DEBUG_FLAT_RECT=1` (отладка скорости GPU) — заливка без SDF, рамок и обрезки.
fn rect_shader_source() -> std::borrow::Cow<'static, str> {
    let src = include_str!("../rect.wgsl");
    if std::env::var_os("SYNGUI_DEBUG_FLAT_RECT").is_none() {
        return src.into();
    }
    (src.replacen("fn fs_main(", "fn fs_main_full(", 1)
        + "\n@fragment\nfn fs_main(in: VertexOutput) -> @location(0) vec4<f32> { return in.color; }\n")
        .into()
}

/// Смешение альфы как в CSS (в гамма-пространстве sRGB): цель — 8-битный формат без
/// автоматического sRGB-кодирования, а шейдеры примитивов кодируют цвет сами. Для sRGB-
/// и HDR-целей (и `SYNGUI_LINEAR_BLEND=1` при выборе формата) — прежнее линейное смешение.
pub fn encodes_srgb_output(format: wgpu::TextureFormat) -> bool {
    matches!(
        format,
        wgpu::TextureFormat::Rgba8Unorm | wgpu::TextureFormat::Bgra8Unorm
    )
}

/// Перевести линейный цвет в sRGB (для цвета очистки не-sRGB цели).
pub fn linear_to_srgb(c: f64) -> f64 {
    if c <= 0.0031308 {
        c * 12.92
    } else {
        1.055 * c.max(0.0).powf(1.0 / 2.4) - 0.055
    }
}

/// Обернуть фрагментные точки входа шейдера примитивов: выход — sRGB-значения (цвет
/// внутри шейдера по-прежнему линейный). `entries` — имена `@fragment`-функций.
/// Кодировать sRGB лёгких конвейеров в вершинах (поверхность без аппаратного sRGB).
/// Отладка: `SYNGUI_SHADER_SRGB=1` — по-старому, `pow` в каждом пикселе.
fn vertex_srgb(format: wgpu::TextureFormat) -> bool {
    encodes_srgb_output(format) && std::env::var_os("SYNGUI_SHADER_SRGB").is_none()
}

/// Шейдер текста: `fs_mono` получает цвет в sRGB, если поверхность кодирует sRGB в шейдерах
/// (`Batcher::srgb_vertex`), — константа `SYNGUI_VERTEX_SRGB`.
fn text_shader_source(vertex_srgb: bool) -> String {
    include_str!("../text.wgsl").replace(
        "const SYNGUI_VERTEX_SRGB: bool = false;",
        if vertex_srgb {
            "const SYNGUI_VERTEX_SRGB: bool = true;"
        } else {
            "const SYNGUI_VERTEX_SRGB: bool = false;"
        },
    )
}

pub(crate) fn encode_output(src: &str, entries: &[&str], encode: bool) -> String {
    if !encode {
        return src.to_string();
    }
    let mut s = src.to_string();
    s.push_str(
        "\nfn syngui_out_srgb(c: vec4<f32>) -> vec4<f32> {\n    let x = max(c.rgb, vec3<f32>(0.0));\n    let hi = 1.055 * pow(x, vec3<f32>(1.0 / 2.4)) - 0.055;\n    return vec4<f32>(select(hi, x * 12.92, x <= vec3<f32>(0.0031308)), c.a);\n}\n",
    );
    for e in entries {
        let from = format!("@fragment\nfn {e}(");
        assert!(s.contains(&from), "шейдер без точки входа {e}");
        s = s.replacen(&from, &format!("fn {e}__linear("), 1);
        // у обычной функции не бывает @location на результате
        let sig = format!("fn {e}__linear(in: VertexOutput) -> @location(0) vec4<f32>");
        assert!(
            s.contains(&sig),
            "сигнатура {e} не (in: VertexOutput) -> @location(0) vec4<f32>"
        );
        s = s.replacen(
            &sig,
            &format!("fn {e}__linear(in: VertexOutput) -> vec4<f32>"),
            1,
        );
        s.push_str(&format!(
            "\n@fragment\nfn {e}(in: VertexOutput) -> @location(0) vec4<f32> {{ return syngui_out_srgb({e}__linear(in)); }}\n"
        ));
    }
    s
}
