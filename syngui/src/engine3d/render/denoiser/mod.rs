#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DenoiserConfig {
    pub enabled: bool,
    pub iterations: u32,
    pub phi_color: f32,
    pub phi_normal: f32,
    pub phi_depth: f32,
}

impl Default for DenoiserConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            iterations: 4,
            phi_color: 1.6,
            phi_normal: 64.0,
            phi_depth: 0.08,
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, bytemuck::Pod, bytemuck::Zeroable)]
pub struct GpuDenoiseUniform {
    pub dims: [u32; 4],
    pub params: [f32; 4],
}
