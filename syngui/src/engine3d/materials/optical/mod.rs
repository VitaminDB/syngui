use crate::engine3d::math::Vec3;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OpticalMaterial {
    pub base_color: Vec3,
    pub metallic: f32,
    pub roughness: f32,
    pub anisotropy: f32,
    pub ior: f32,
    pub conductor_eta: Vec3,
    pub conductor_k: Vec3,
    pub use_conductor_nk: bool,
    pub transmission: f32,
    pub dispersion_abbe: f32,
    pub absorption_sigma: Vec3,
    pub scattering_sigma: Vec3,
    pub phase_g: f32,
    pub subsurface_weight: f32,
    pub subsurface_radius: Vec3,
    pub clearcoat_weight: f32,
    pub clearcoat_roughness: f32,
    pub clearcoat_ior: f32,
    pub sheen_weight: f32,
    pub sheen_color: Vec3,
    pub sheen_roughness: f32,
    pub thin_film_weight: f32,
    pub thin_film_thickness_nm: f32,
    pub thin_film_ior: f32,
    pub emission_color: Vec3,
    pub emission_strength: f32,
    pub albedo_tex: i32,
    pub normal_tex: i32,
    pub roughness_metallic_tex: i32,
    pub emission_tex: i32,
    pub ao_tex: i32,
    pub height_tex: i32,
    pub height_scale: f32,
    pub alpha_cutoff: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TextureFormat3D {
    #[default]
    Rgba8Unorm,
    Bc7RgbaUnorm,
    Bc5RgUnorm,
}

#[derive(Clone, Debug)]
pub struct Texture3D {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    pub repeat: bool,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, bytemuck::Pod, bytemuck::Zeroable)]
pub struct GpuTextureMeta {
    pub width: u32,
    pub height: u32,
    pub offset: u32,
    pub flags: u32,
}

impl Default for OpticalMaterial {
    fn default() -> Self {
        Self {
            base_color: Vec3::new(0.72, 0.72, 0.72),
            metallic: 0.0,
            roughness: 0.45,
            anisotropy: 0.0,
            ior: 1.5,
            conductor_eta: Vec3::new(0.18, 0.42, 1.37),
            conductor_k: Vec3::new(3.42, 2.35, 1.77),
            use_conductor_nk: false,
            transmission: 0.0,
            dispersion_abbe: 0.0,
            absorption_sigma: Vec3::ZERO,
            scattering_sigma: Vec3::ZERO,
            phase_g: 0.0,
            subsurface_weight: 0.0,
            subsurface_radius: Vec3::new(0.01, 0.004, 0.002),
            clearcoat_weight: 0.0,
            clearcoat_roughness: 0.05,
            clearcoat_ior: 1.5,
            sheen_weight: 0.0,
            sheen_color: Vec3::ONE,
            sheen_roughness: 0.5,
            thin_film_weight: 0.0,
            thin_film_thickness_nm: 450.0,
            thin_film_ior: 1.33,
            emission_color: Vec3::ZERO,
            emission_strength: 0.0,
            albedo_tex: -1,
            normal_tex: -1,
            roughness_metallic_tex: -1,
            emission_tex: -1,
            ao_tex: -1,
            height_tex: -1,
            height_scale: 0.025,
            alpha_cutoff: 0.0,
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, bytemuck::Pod, bytemuck::Zeroable)]
pub struct GpuMaterial {
    pub base_color_metallic: [f32; 4],
    pub roughness_ior_trans_abbe: [f32; 4],
    pub conductor_eta_flag: [f32; 4],
    pub conductor_k_aniso: [f32; 4],
    pub absorption_phase: [f32; 4],
    pub subsurface_radius_weight: [f32; 4],
    pub clearcoat_params: [f32; 4],
    pub sheen_color_weight: [f32; 4],
    pub thin_film_params: [f32; 4],
    pub emission_strength: [f32; 4],
    pub tex_indices: [i32; 4],
    pub tex_indices2: [i32; 4],
    pub extra_params: [f32; 4],
}

impl From<&OpticalMaterial> for GpuMaterial {
    fn from(m: &OpticalMaterial) -> Self {
        Self {
            base_color_metallic: [m.base_color.x, m.base_color.y, m.base_color.z, m.metallic],
            roughness_ior_trans_abbe: [
                m.roughness.clamp(0.002, 1.0),
                m.ior.max(1.0),
                m.transmission.clamp(0.0, 1.0),
                m.dispersion_abbe,
            ],
            conductor_eta_flag: [
                m.conductor_eta.x,
                m.conductor_eta.y,
                m.conductor_eta.z,
                if m.use_conductor_nk { 1.0 } else { 0.0 },
            ],
            conductor_k_aniso: [
                m.conductor_k.x,
                m.conductor_k.y,
                m.conductor_k.z,
                m.anisotropy,
            ],
            absorption_phase: [
                m.absorption_sigma.x,
                m.absorption_sigma.y,
                m.absorption_sigma.z,
                m.phase_g.clamp(-0.99, 0.99),
            ],
            subsurface_radius_weight: [
                m.subsurface_radius.x,
                m.subsurface_radius.y,
                m.subsurface_radius.z,
                m.subsurface_weight.clamp(0.0, 1.0),
            ],
            clearcoat_params: [
                m.clearcoat_weight.clamp(0.0, 1.0),
                m.clearcoat_roughness.clamp(0.002, 1.0),
                m.clearcoat_ior.max(1.0),
                m.sheen_roughness.clamp(0.05, 1.0),
            ],
            sheen_color_weight: [
                m.sheen_color.x,
                m.sheen_color.y,
                m.sheen_color.z,
                m.sheen_weight.clamp(0.0, 1.0),
            ],
            thin_film_params: [
                m.thin_film_weight.clamp(0.0, 1.0),
                m.thin_film_thickness_nm,
                m.thin_film_ior.max(1.0),
                0.0,
            ],
            emission_strength: [
                m.emission_color.x,
                m.emission_color.y,
                m.emission_color.z,
                m.emission_strength.max(0.0),
            ],
            tex_indices: [m.albedo_tex, m.normal_tex, m.roughness_metallic_tex, m.emission_tex],
            tex_indices2: [m.ao_tex, m.height_tex, -1, -1],
            extra_params: [
                m.height_scale.clamp(0.0, 0.25),
                m.alpha_cutoff.clamp(0.0, 0.99),
                0.0,
                0.0,
            ],
        }
    }
}
