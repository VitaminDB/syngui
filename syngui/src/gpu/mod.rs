pub mod context;
#[cfg(all(target_os = "linux", not(target_arch = "wasm32")))]
pub mod dmabuf;
#[cfg(all(target_os = "linux", not(target_arch = "wasm32")))]
pub mod external;
#[cfg(feature = "image")]
pub(crate) mod heif;
pub mod image_cache;
pub mod image_store;
pub mod pipeline;
pub mod renderer;
pub mod texture_pool;
#[cfg(feature = "map")]
pub mod tile_atlas;

pub use context::{
    hdr_passthrough, hdr_requested, hdr_surface, preferred_surface_format, request_hdr_surface,
    set_hdr_output, GpuContext, GpuShared, WindowSurface,
};
pub use image_cache::ImageGpuCache;
#[cfg(feature = "image")]
pub use image_store::image_file_size;
#[cfg(feature = "svg")]
pub use image_store::rasterize_svg;
pub use image_store::{
    set_yuv16_supported, yuv16_supported, AnimFrame, Animation, GpuProducedFrame,
    GpuTextureProducer, ImageData, ImageHandle, ImageLoadState, ImageSource, ImageStore,
    YuvDmaBuf, YuvFrame, YuvHdr, YuvLayout, YuvMatrix,
};
pub use pipeline::RenderPipeline;
pub use renderer::{RenderStats, Renderer};

/// Флаги wgpu Instance. Отладочные метки (labels) в GL-драйвер не передаём:
/// Mali (Android TV) в glPushDebugGroup читает фиксированные 1024 байта от
/// указателя на метку, игнорируя длину, и падает SIGSEGV, когда строка
/// оказывается у границы страницы. Остальные флаги — как в сборке
/// (`from_build_config`) с учётом переменных окружения WGPU_*.
pub fn instance_flags() -> wgpu::InstanceFlags {
    wgpu::InstanceFlags::from_build_config().with_env() | wgpu::InstanceFlags::DISCARD_HAL_LABELS
}
