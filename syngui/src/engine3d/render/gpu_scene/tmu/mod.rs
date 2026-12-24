use crate::engine3d::materials::TextureFormat3D;
use crate::engine3d::render::gpu_scene::bc_compress::bc_mip_level_bytes;
use crate::engine3d::Texture3D;
use std::num::NonZeroU32;

pub const MAX_TMU_TEXTURES: u32 = 256;

struct TmuSlotMeta {
    skip_mips: u32,
    width: u32,
    height: u32,
    mip_count: u32,
    is_dummy: bool,
}

pub struct HwTmuPool {
    pub enabled: bool,
    pub bgl: Option<wgpu::BindGroupLayout>,
    pub bg: Option<wgpu::BindGroup>,
    sampler_repeat: wgpu::Sampler,
    sampler_clamp: wgpu::Sampler,
    _dummy_tex: wgpu::Texture,
    dummy_view: wgpu::TextureView,
    textures: Vec<wgpu::Texture>,
    views: Vec<wgpu::TextureView>,
    metas: Vec<TmuSlotMeta>,
}

fn max_mip_levels(width: u32, height: u32) -> u32 {
    let m = width.max(height).max(1);
    32 - m.leading_zeros()
}

fn mip_offset(
    width: u32,
    height: u32,
    skip_mips: u32,
    level_size: impl Fn(u32, u32) -> usize,
) -> (usize, u32, u32) {
    let mut cur_w = width.max(1);
    let mut cur_h = height.max(1);
    let mut off = 0usize;
    for _ in 0..skip_mips {
        off += level_size(cur_w, cur_h);
        cur_w = (cur_w >> 1).max(1);
        cur_h = (cur_h >> 1).max(1);
    }
    (off, cur_w, cur_h)
}

fn create_dummy_texture(
    device: &wgpu::Device,
    queue: Option<&wgpu::Queue>,
) -> (wgpu::Texture, wgpu::TextureView) {
    let tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("e3d_tmu_dummy"),
        size: wgpu::Extent3d {
            width: 1,
            height: 1,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    if let Some(q) = queue {
        q.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &tex,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &[255u8, 255, 255, 255],
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(4),
                rows_per_image: Some(1),
            },
            wgpu::Extent3d {
                width: 1,
                height: 1,
                depth_or_array_layers: 1,
            },
        );
    }
    let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
    (tex, view)
}

fn upload_mip_chain_from(
    queue: &wgpu::Queue,
    tex: &wgpu::Texture,
    width: u32,
    height: u32,
    pyr: &[u32],
    skip_mips: u32,
    mip_count: u32,
) {
    let (mut off, mut cur_w, mut cur_h) = mip_offset(width, height, skip_mips, |w, h| (w as usize) * (h as usize));
    for mip in 0..mip_count {
        let count = (cur_w as usize) * (cur_h as usize);
        if off + count > pyr.len() {
            break;
        }
        let slice = &pyr[off..off + count];
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: tex,
                mip_level: mip,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            bytemuck::cast_slice(slice),
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(cur_w * 4),
                rows_per_image: Some(cur_h),
            },
            wgpu::Extent3d {
                width: cur_w,
                height: cur_h,
                depth_or_array_layers: 1,
            },
        );
        off += count;
        cur_w = (cur_w >> 1).max(1);
        cur_h = (cur_h >> 1).max(1);
    }
}

fn create_tmu_texture_checked(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    width: u32,
    height: u32,
    pyr: &[u32],
    mip_count: u32,
) -> Option<(wgpu::Texture, wgpu::TextureView, TmuSlotMeta)> {
    let max_dim = device.limits().max_texture_dimension_2d.max(1);
    let total_mips = mip_count.max(1).min(max_mip_levels(width, height));
    for skip in 0..total_mips {
        let (off, cur_w, cur_h) = mip_offset(width, height, skip, |w, h| (w as usize) * (h as usize));
        if cur_w > max_dim || cur_h > max_dim {
            continue;
        }
        if off + (cur_w as usize) * (cur_h as usize) > pyr.len() {
            break;
        }
        let sub_mips = (total_mips - skip).min(max_mip_levels(cur_w, cur_h)).max(1);
        #[cfg(not(target_arch = "wasm32"))]
        let scope_v = device.push_error_scope(wgpu::ErrorFilter::Validation);
        #[cfg(not(target_arch = "wasm32"))]
        let scope_oom = device.push_error_scope(wgpu::ErrorFilter::OutOfMemory);

        let tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("e3d_tmu_tex"),
            size: wgpu::Extent3d {
                width: cur_w,
                height: cur_h,
                depth_or_array_layers: 1,
            },
            mip_level_count: sub_mips,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        upload_mip_chain_from(queue, &tex, width, height, pyr, skip, sub_mips);
        let view = tex.create_view(&wgpu::TextureViewDescriptor::default());

        #[cfg(not(target_arch = "wasm32"))]
        {
            let oom = pollster::block_on(scope_oom.pop());
            let bad = pollster::block_on(scope_v.pop());
            if let Some(err) = oom.or(bad) {
                log::warn!("e3d_tmu_tex {}x{} (skip {}): {}", cur_w, cur_h, skip, err);
                continue;
            }
        }
        return Some((
            tex,
            view,
            TmuSlotMeta {
                skip_mips: skip,
                width: cur_w,
                height: cur_h,
                mip_count: sub_mips,
                is_dummy: false,
            },
        ));
    }
    None
}

fn upload_bc_mip_chain_from(
    queue: &wgpu::Queue,
    tex: &wgpu::Texture,
    width: u32,
    height: u32,
    bc_bytes: &[u8],
    skip_mips: u32,
    mip_count: u32,
) {
    let (mut off, mut cur_w, mut cur_h) = mip_offset(width, height, skip_mips, bc_mip_level_bytes);
    for mip in 0..mip_count {
        let bx = cur_w.div_ceil(4).max(1);
        let by = cur_h.div_ceil(4).max(1);
        let sz = (bx as usize) * (by as usize) * 16;
        if off + sz > bc_bytes.len() {
            break;
        }
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: tex,
                mip_level: mip,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &bc_bytes[off..off + sz],
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(bx * 16),
                rows_per_image: Some(by),
            },
            wgpu::Extent3d {
                width: bx * 4,
                height: by * 4,
                depth_or_array_layers: 1,
            },
        );
        off += sz;
        cur_w = (cur_w >> 1).max(1);
        cur_h = (cur_h >> 1).max(1);
    }
}

fn create_tmu_bc_texture_checked(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    width: u32,
    height: u32,
    bc_bytes: &[u8],
    mip_count: u32,
    format: TextureFormat3D,
) -> Option<(wgpu::Texture, wgpu::TextureView, TmuSlotMeta)> {
    if !device.features().contains(wgpu::Features::TEXTURE_COMPRESSION_BC) {
        return None;
    }
    let wgpu_fmt = match format {
        TextureFormat3D::Bc7RgbaUnorm => wgpu::TextureFormat::Bc7RgbaUnorm,
        TextureFormat3D::Bc5RgUnorm => wgpu::TextureFormat::Bc5RgUnorm,
        TextureFormat3D::Rgba8Unorm => return None,
    };
    let max_dim = device.limits().max_texture_dimension_2d.max(1);
    let total_mips = mip_count.max(1).min(max_mip_levels(width, height));
    for skip in 0..total_mips {
        let (off, cur_w, cur_h) = mip_offset(width, height, skip, bc_mip_level_bytes);
        if cur_w > max_dim || cur_h > max_dim || (cur_w % 4) != 0 || (cur_h % 4) != 0 {
            continue;
        }
        if off + bc_mip_level_bytes(cur_w, cur_h) > bc_bytes.len() {
            break;
        }
        let sub_mips = (total_mips - skip).min(max_mip_levels(cur_w, cur_h)).max(1);
        #[cfg(not(target_arch = "wasm32"))]
        let scope_v = device.push_error_scope(wgpu::ErrorFilter::Validation);
        #[cfg(not(target_arch = "wasm32"))]
        let scope_oom = device.push_error_scope(wgpu::ErrorFilter::OutOfMemory);

        let tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("e3d_tmu_bc_tex"),
            size: wgpu::Extent3d {
                width: cur_w,
                height: cur_h,
                depth_or_array_layers: 1,
            },
            mip_level_count: sub_mips,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu_fmt,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        upload_bc_mip_chain_from(queue, &tex, width, height, bc_bytes, skip, sub_mips);
        let view = tex.create_view(&wgpu::TextureViewDescriptor::default());

        #[cfg(not(target_arch = "wasm32"))]
        {
            let oom = pollster::block_on(scope_oom.pop());
            let bad = pollster::block_on(scope_v.pop());
            if let Some(err) = oom.or(bad) {
                log::warn!("e3d_tmu_bc_tex {}x{} (skip {}): {}", cur_w, cur_h, skip, err);
                continue;
            }
        }
        return Some((
            tex,
            view,
            TmuSlotMeta {
                skip_mips: skip,
                width: cur_w,
                height: cur_h,
                mip_count: sub_mips,
                is_dummy: false,
            },
        ));
    }
    None
}

impl HwTmuPool {
    pub fn new(device: &wgpu::Device) -> Self {
        let feats = device.features();
        let limits = device.limits();
        let enabled = feats.contains(wgpu::Features::TEXTURE_BINDING_ARRAY)
            && feats.contains(
                wgpu::Features::SAMPLED_TEXTURE_AND_STORAGE_BUFFER_ARRAY_NON_UNIFORM_INDEXING,
            )
            && limits.max_sampled_textures_per_shader_stage >= MAX_TMU_TEXTURES;

        let sampler_repeat = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("e3d_tmu_repeat"),
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::Repeat,
            address_mode_w: wgpu::AddressMode::Repeat,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            anisotropy_clamp: 4,
            ..Default::default()
        });
        let sampler_clamp = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("e3d_tmu_clamp"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            anisotropy_clamp: 4,
            ..Default::default()
        });
        let (dummy_tex, dummy_view) = create_dummy_texture(device, None);

        let bgl = if enabled {
            Some(
                device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                    label: Some("e3d_tmu_bgl"),
                    entries: &[
                        wgpu::BindGroupLayoutEntry {
                            binding: 0,
                            visibility: wgpu::ShaderStages::COMPUTE | wgpu::ShaderStages::FRAGMENT,
                            ty: wgpu::BindingType::Texture {
                                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                                view_dimension: wgpu::TextureViewDimension::D2,
                                multisampled: false,
                            },
                            count: NonZeroU32::new(MAX_TMU_TEXTURES),
                        },
                        wgpu::BindGroupLayoutEntry {
                            binding: 1,
                            visibility: wgpu::ShaderStages::COMPUTE | wgpu::ShaderStages::FRAGMENT,
                            ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                            count: None,
                        },
                        wgpu::BindGroupLayoutEntry {
                            binding: 2,
                            visibility: wgpu::ShaderStages::COMPUTE | wgpu::ShaderStages::FRAGMENT,
                            ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                            count: None,
                        },
                    ],
                }),
            )
        } else {
            None
        };

        let mut pool = Self {
            enabled,
            bgl,
            bg: None,
            sampler_repeat,
            sampler_clamp,
            _dummy_tex: dummy_tex,
            dummy_view,
            textures: Vec::new(),
            views: Vec::new(),
            metas: Vec::new(),
        };
        if enabled {
            pool.rebuild_bind_group(device);
        }
        pool
    }

    pub fn rebuild_bind_group(&mut self, device: &wgpu::Device) {
        let Some(bgl) = &self.bgl else {
            return;
        };
        let mut refs: Vec<&wgpu::TextureView> = Vec::with_capacity(MAX_TMU_TEXTURES as usize);
        for v in self.views.iter().take(MAX_TMU_TEXTURES as usize) {
            refs.push(v);
        }
        while refs.len() < MAX_TMU_TEXTURES as usize {
            refs.push(&self.dummy_view);
        }
        self.bg = Some(device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("e3d_tmu_bg"),
            layout: bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureViewArray(&refs),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&self.sampler_repeat),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(&self.sampler_clamp),
                },
            ],
        }));
    }

    pub fn sync_all(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        scene_textures: &[Texture3D],
        formats: &[(TextureFormat3D, u32)],
        pyramids: &[(Vec<u32>, u32)],
    ) {
        if !self.enabled {
            return;
        }
        self.textures.clear();
        self.views.clear();
        self.metas.clear();
        let count = scene_textures.len().min(MAX_TMU_TEXTURES as usize);
        self.textures.reserve(count);
        self.views.reserve(count);
        self.metas.reserve(count);

        for i in 0..count {
            let t = &scene_textures[i];
            let (fmt, bc_mips) = formats.get(i).copied().unwrap_or((TextureFormat3D::Rgba8Unorm, 0));
            if fmt != TextureFormat3D::Rgba8Unorm && t.width > 0 && t.height > 0 && !t.rgba.is_empty() {
                if let Some((tex, view, meta)) = create_tmu_bc_texture_checked(
                    device, queue, t.width, t.height, &t.rgba, bc_mips, fmt,
                ) {
                    self.textures.push(tex);
                    self.views.push(view);
                    self.metas.push(meta);
                    continue;
                }
            }
            let (pyr, mip_count) = &pyramids[i];
            if t.width > 0 && t.height > 0 && !pyr.is_empty() {
                if let Some((tex, view, meta)) =
                    create_tmu_texture_checked(device, queue, t.width, t.height, pyr, *mip_count)
                {
                    self.textures.push(tex);
                    self.views.push(view);
                    self.metas.push(meta);
                    continue;
                }
            }
            let (dt, dv) = create_dummy_texture(device, Some(queue));
            self.textures.push(dt);
            self.views.push(dv);
            self.metas.push(TmuSlotMeta {
                skip_mips: 0,
                width: 1,
                height: 1,
                mip_count: 1,
                is_dummy: true,
            });
        }
        self.rebuild_bind_group(device);
    }

    pub fn sync_partial(
        &mut self,
        queue: &wgpu::Queue,
        idx: usize,
        width: u32,
        height: u32,
        pyr: &[u32],
        mip_count: u32,
    ) {
        if !self.enabled || idx >= self.textures.len() || pyr.is_empty() {
            return;
        }
        let Some(meta) = self.metas.get(idx) else {
            return;
        };
        if meta.is_dummy {
            return;
        }
        let (_, expected_w, expected_h) = mip_offset(width, height, meta.skip_mips, |w, h| (w as usize) * (h as usize));
        if expected_w != meta.width || expected_h != meta.height {
            return;
        }
        let mips = mip_count
            .saturating_sub(meta.skip_mips)
            .min(meta.mip_count)
            .max(1);
        upload_mip_chain_from(
            queue,
            &self.textures[idx],
            width,
            height,
            pyr,
            meta.skip_mips,
            mips,
        );
    }
}
