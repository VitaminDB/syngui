#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToneMapMode {
    AgX,
    Aces,
    LinearHdr,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PostProcessConfig {
    pub exposure_override: Option<f32>,
    pub bloom_strength: f32,
    pub chromatic_aberration: f32,
    pub vignette_strength: f32,
    pub sensor_noise: f32,
    pub tonemap: ToneMapMode,
}

impl Default for PostProcessConfig {
    fn default() -> Self {
        Self {
            exposure_override: None,
            bloom_strength: 0.06,
            chromatic_aberration: 0.0015,
            vignette_strength: 0.22,
            sensor_noise: 0.0,
            tonemap: ToneMapMode::AgX,
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, bytemuck::Pod, bytemuck::Zeroable)]
pub struct GpuPostUniform {
    pub dims: [u32; 4],
    pub params0: [f32; 4],
    pub params1: [f32; 4],
}
