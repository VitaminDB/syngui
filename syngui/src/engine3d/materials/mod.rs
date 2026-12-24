pub mod optical;
pub mod physical;
pub mod presets;

pub use optical::{GpuMaterial, GpuTextureMeta, OpticalMaterial, Texture3D, TextureFormat3D};
pub use physical::PhysicalMaterial;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Material3D {
    pub optical: OpticalMaterial,
    pub physical: PhysicalMaterial,
}

impl Default for Material3D {
    fn default() -> Self {
        Self {
            optical: OpticalMaterial::default(),
            physical: PhysicalMaterial::default(),
        }
    }
}
