#[cfg(all(target_os = "linux", not(target_arch = "wasm32")))]
pub mod dlss5;
#[cfg(all(target_os = "linux", not(target_arch = "wasm32")))]
pub mod ngx;
pub mod pipeline;
pub mod taau;

#[cfg(all(target_os = "linux", not(target_arch = "wasm32")))]
pub use dlss5::Dlss5Pipeline;
pub use pipeline::{
    halton_jitter_px, Dlss5Config, ResolvedUpscaler, UpscalerMode, UpscalerPipeline,
    UpscalerTextures,
};
