use crate::engine3d::math::Vec3;
use crate::engine3d::render::gpu_scene::GpuSceneBuffers;
use crate::engine3d::render::pathtracer::ShadingMode;

pub(super) fn precompute_sky_sun(
    sky: &crate::engine3d::scene::SkyConfig,
    ambient: Vec3,
) -> (Vec3, Vec3, Vec3) {
    if !sky.enabled {
        return (ambient, ambient, Vec3::ZERO);
    }
    let sun_dir = sky.sun_direction.normalize_or(Vec3::new(0.4, 0.7, -0.5));
    let cos_s = sun_dir.y;
    let sun_zen = cos_s.max(0.015);
    let airmass =
        1.0 / (sun_zen + 0.15 * (sun_zen * 57.2958 + 3.885).max(0.5).powf(-1.253));
    let beta_r = Vec3::new(5.802e-6, 13.558e-6, 33.1e-6);
    let beta_m = Vec3::splat(3.996e-6 * sky.turbidity);
    let beta_o = Vec3::new(0.650e-6, 1.881e-6, 0.085e-6) * sky.ozone_density;
    let sun_opt = (beta_r * 8000.0 + beta_m * 1200.0 + beta_o * 15000.0) * airmass;
    let sun_trans = Vec3::new((-sun_opt.x).exp(), (-sun_opt.y).exp(), (-sun_opt.z).exp());
    let sun_rad = sun_trans * (sky.sun_intensity * sky.exposure_multiplier);

    let eval_dir = |rd: Vec3| -> Vec3 {
        let cos_v = rd.y.max(0.025);
        let cos_vs = rd.dot(sun_dir);
        let v_air = 1.0 / (cos_v + 0.15 * (cos_v * 57.2958 + 3.885).max(0.5).powf(-1.253));
        let v_opt = (beta_r * 8000.0 + beta_m * 1200.0 + beta_o * 15000.0) * v_air;
        let v_trans = Vec3::new((-v_opt.x).exp(), (-v_opt.y).exp(), (-v_opt.z).exp());
        let rayleigh_p = (3.0 / (16.0 * std::f32::consts::PI)) * (1.0 + cos_vs * cos_vs);
        let g = 0.78f32;
        let d = (1.0 + g * g - 2.0 * g * cos_vs).max(1e-4);
        let mie_p = (1.0 - g * g) / (4.0 * std::f32::consts::PI * d * d.sqrt());
        let in_s = beta_r * rayleigh_p + beta_m * mie_p;
        let ext = (beta_r + beta_m * 1.11 + beta_o).max(Vec3::splat(1e-9));
        let single = (in_s / ext) * (Vec3::ONE - v_trans) * sun_trans * sky.sun_intensity;
        let multi = Vec3::new(0.24, 0.36, 0.62)
            * (1.0 - v_trans.z * 0.65)
            * (cos_s + 0.18).max(0.02)
            * (sky.sun_intensity * 0.085);
        (single + multi).max(Vec3::ZERO) * sky.exposure_multiplier
    };

    let zenith = eval_dir(Vec3::new(0.0, 0.92, 0.39).normalize());
    let h0 = eval_dir(Vec3::new(1.0, 0.12, 0.0).normalize());
    let h1 = eval_dir(Vec3::new(-1.0, 0.12, 0.0).normalize());
    let h2 = eval_dir(Vec3::new(0.0, 0.12, 1.0).normalize());
    let h3 = eval_dir(Vec3::new(0.0, 0.12, -1.0).normalize());
    let horizon = (h0 + h1 + h2 + h3) * 0.25;
    (zenith, horizon, sun_rad)
}

pub(super) fn create_scene_bg(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    cam_buf: &wgpu::Buffer,
    s: &GpuSceneBuffers,
) -> wgpu::BindGroup {
    let mut entries = vec![
        wgpu::BindGroupEntry { binding: 0, resource: cam_buf.as_entire_binding() },
        wgpu::BindGroupEntry { binding: 1, resource: s.tlas_buf.as_entire_binding() },
        wgpu::BindGroupEntry { binding: 2, resource: s.inst_buf.as_entire_binding() },
        wgpu::BindGroupEntry { binding: 3, resource: s.blas_buf.as_entire_binding() },
        wgpu::BindGroupEntry { binding: 4, resource: s.tri_buf.as_entire_binding() },
        wgpu::BindGroupEntry { binding: 5, resource: s.mat_buf.as_entire_binding() },
        wgpu::BindGroupEntry { binding: 6, resource: s.light_buf.as_entire_binding() },
        wgpu::BindGroupEntry { binding: 7, resource: s.vol_buf.as_entire_binding() },
        wgpu::BindGroupEntry { binding: 8, resource: s.tex_meta_buf.as_entire_binding() },
        wgpu::BindGroupEntry { binding: 9, resource: s.tex_data_buf.as_entire_binding() },
        wgpu::BindGroupEntry { binding: 10, resource: s.decal_buf.as_entire_binding() },
    ];
    if let Some(tlas) = &s.hw_rt.tlas {
        entries.push(wgpu::BindGroupEntry {
            binding: 11,
            resource: wgpu::BindingResource::AccelerationStructure(tlas),
        });
    }
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("e3d_scene_bg"),
        layout,
        entries: &entries,
    })
}

pub(super) fn hash_camera(
    cam: &crate::engine3d::camera::Camera3D,
    sky: &crate::engine3d::scene::SkyConfig,
    shading: ShadingMode,
    hide_coplanar_wire: bool,
    split_screen_x: Option<f32>,
) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    shading.hash(&mut h);
    hide_coplanar_wire.hash(&mut h);
    split_screen_x.map(f32::to_bits).hash(&mut h);
    for v in [
        cam.position.x,
        cam.position.y,
        cam.position.z,
        cam.target.x,
        cam.target.y,
        cam.target.z,
        cam.up.x,
        cam.up.y,
        cam.up.z,
    ] {
        v.to_bits().hash(&mut h);
    }
    for v in [
        cam.focal_length_mm,
        cam.f_stop,
        cam.focus_distance_m,
        sky.sun_direction.x,
        sky.sun_direction.y,
        sky.sun_direction.z,
        sky.sun_intensity,
    ] {
        v.to_bits().hash(&mut h);
    }
    h.finish()
}

pub(super) fn f16_bits_to_f32(bits: u16) -> f32 {
    let sign = ((bits >> 15) as u32) << 31;
    let exp = ((bits >> 10) & 0x1F) as u32;
    let mant = (bits & 0x3FF) as u32;
    if exp == 0 {
        if mant == 0 {
            return f32::from_bits(sign);
        }
        let mut m = mant;
        let mut e = 127 - 14;
        while (m & 0x400) == 0 {
            m <<= 1;
            e -= 1;
        }
        m &= 0x3FF;
        return f32::from_bits(sign | (e << 23) | (m << 13));
    }
    if exp == 31 {
        return f32::from_bits(sign | (0xFF << 23) | (mant << 13));
    }
    f32::from_bits(sign | ((exp + (127 - 15)) << 23) | (mant << 13))
}

pub(super) fn lin_to_srgb_u8(c: f32) -> u8 {
    let v = c.clamp(0.0, 1.0);
    let s = if v <= 0.0031308 {
        v * 12.92
    } else {
        1.055 * v.powf(1.0 / 2.4) - 0.055
    };
    (s * 255.0 + 0.5).clamp(0.0, 255.0) as u8
}

pub(super) fn create_post_bgls(
    device: &wgpu::Device,
) -> (wgpu::BindGroupLayout, wgpu::BindGroupLayout) {
    let mk = |label: &str, src_ty: wgpu::BindingType| {
        device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some(label),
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
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: src_ty,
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
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 4,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        })
    };
    let post_bgl = mk(
        "e3d_post_bgl",
        wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Storage { read_only: true },
            has_dynamic_offset: false,
            min_binding_size: None,
        },
    );
    let post_tex_bgl = mk(
        "e3d_post_tex_bgl",
        wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: true },
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        },
    );
    (post_bgl, post_tex_bgl)
}
