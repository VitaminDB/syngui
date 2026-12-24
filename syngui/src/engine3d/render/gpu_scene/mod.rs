pub mod bc_compress;
pub mod hw_rt;
pub mod tmu;

use crate::engine3d::geometry::{
    apply_vertex_colors_to_blas, build_blas_flat, build_blas_sah, build_tlas_sah,
    bvh::transform_aabb, refit_blas, Blas, GpuBvhNode, GpuInstance, GpuTriangle, MeshLibrary,
};
use crate::engine3d::materials::{GpuMaterial, GpuTextureMeta, TextureFormat3D};
use crate::engine3d::math::{Aabb, DVec3, Mat4, Vec3};
use crate::engine3d::render::decals::GpuDecal;
use crate::engine3d::scene::{LightKind, Scene3D};

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, bytemuck::Pod, bytemuck::Zeroable)]
pub struct GpuCameraUniform {
    pub cam_pos: [f32; 4],
    pub cam_right: [f32; 4],
    pub cam_up: [f32; 4],
    pub cam_forward: [f32; 4],
    pub prev_cam_pos: [f32; 4],
    pub prev_cam_right: [f32; 4],
    pub prev_cam_up: [f32; 4],
    pub prev_cam_forward: [f32; 4],
    pub lens_params: [f32; 4],
    pub shutter_params: [f32; 4],
    pub sky_sun_dir: [f32; 4],
    pub sky_params: [f32; 4],
    pub sky_ground: [f32; 4],
    pub ambient_color: [f32; 4],
    pub render_dims: [u32; 4],
    pub render_flags: [u32; 4],
    pub vol_min: [f32; 4],
    pub vol_max: [f32; 4],
    pub vol_dims: [u32; 4],
    pub scene_extra: [u32; 4],
    pub sky_zenith: [f32; 4],
    pub sky_horizon: [f32; 4],
    pub sun_rad: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, bytemuck::Pod, bytemuck::Zeroable)]
pub struct GpuLight {
    pub pos_type: [f32; 4],
    pub dir_radius: [f32; 4],
    pub color_intensity: [f32; 4],
    pub area_params: [f32; 4],
}

#[derive(Clone, Copy, Debug)]
pub struct GpuVolumeHeader {
    pub bounds_min: [f32; 3],
    pub bounds_max: [f32; 3],
    pub dims: [u32; 3],
    pub majorant: f32,
    pub enabled: bool,
}

impl Default for GpuVolumeHeader {
    fn default() -> Self {
        Self {
            bounds_min: [-1.0, 0.0, -1.0],
            bounds_max: [1.0, 2.0, 1.0],
            dims: [0, 0, 0],
            majorant: 1.0,
            enabled: false,
        }
    }
}

pub struct GpuSceneBuffers {
    pub tlas_buf: wgpu::Buffer,
    pub inst_buf: wgpu::Buffer,
    pub blas_buf: wgpu::Buffer,
    pub tri_buf: wgpu::Buffer,
    pub mat_buf: wgpu::Buffer,
    pub light_buf: wgpu::Buffer,
    pub vol_buf: wgpu::Buffer,
    pub tex_meta_buf: wgpu::Buffer,
    pub tex_data_buf: wgpu::Buffer,
    pub decal_buf: wgpu::Buffer,
    pub hw_rt: hw_rt::HwRtScene,
    pub hw_tmu: tmu::HwTmuPool,
    pub draw_spans: Vec<(u32, u32)>,
    pub cutout_draw_spans: Vec<(u32, u32)>,
    pub tlas_node_count: u32,
    pub instance_count: u32,
    pub triangle_count: u32,
    pub light_count: u32,
    pub decal_count: u32,
    pub has_transmissive: bool,
    pub volume_header: GpuVolumeHeader,
    pub blas_cache: Vec<(u64, Blas)>,
    blas_offsets: Vec<(u32, u32, Aabb)>,
    tex_layout: Vec<(u32, u32, u32, u32)>,
    last_models: std::collections::HashMap<u32, [[f32; 4]; 4]>,
    pub uploaded_scene_rev: u64,
    pub uploaded_mesh_rev: u64,
    pub uploaded_texture_rev: u64,
    pub uploaded_decal_rev: u64,
}

fn create_growable_buf(device: &wgpu::Device, label: &str, min_bytes: u64) -> wgpu::Buffer {
    let lim = device.limits();
    let max_bind = (lim.max_storage_buffer_binding_size as u64).min(lim.max_buffer_size) & !15;
    let aligned_min = ((min_bytes.max(256) + 255) & !255).min(max_bind);
    let cap = if aligned_min >= 4 * 1024 * 1024 {
        ((aligned_min.saturating_add(aligned_min / 8) + 65535) & !65535).min(max_bind) & !15
    } else {
        aligned_min.next_power_of_two().min(max_bind) & !15
    };
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size: cap.max(256),
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

fn write_buffer_chunked(queue: &wgpu::Queue, buf: &wgpu::Buffer, data: &[u8]) {
    const CHUNK: usize = 16 * 1024 * 1024;
    if data.len() <= CHUNK {
        queue.write_buffer(buf, 0, data);
        return;
    }
    let mut off = 0usize;
    while off < data.len() {
        let end = (off + CHUNK).min(data.len());
        queue.write_buffer(buf, off as u64, &data[off..end]);
        off = end;
    }
}

fn upload_slice_inplace<T: bytemuck::Pod>(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    buf: &mut wgpu::Buffer,
    label: &str,
    data: &[T],
) -> bool {
    let bytes = if data.is_empty() {
        let zero = T::zeroed();
        let needed = std::mem::size_of::<T>().max(16) as u64;
        if buf.size() < needed {
            *buf = create_growable_buf(device, label, needed);
            queue.write_buffer(buf, 0, bytemuck::bytes_of(&zero));
            return true;
        }
        queue.write_buffer(buf, 0, bytemuck::bytes_of(&zero));
        return false;
    } else {
        bytemuck::cast_slice(data)
    };
    let needed = bytes.len() as u64;
    let lim = device.limits();
    let max_bind = (lim.max_storage_buffer_binding_size as u64).min(lim.max_buffer_size) & !15;
    let clamped = needed.min(max_bind);
    let write_slice = &bytes[..clamped as usize];
    if buf.size() < clamped {
        *buf = create_growable_buf(device, label, clamped);
        write_buffer_chunked(queue, buf, write_slice);
        true
    } else {
        write_buffer_chunked(queue, buf, write_slice);
        false
    }
}

fn build_mip_pyramid_u32(width: u32, height: u32, rgba: &[u8]) -> (Vec<u32>, u32) {
    let base_px = (width as usize) * (height as usize);
    if base_px == 0 || rgba.len() != base_px * 4 {
        return (Vec::new(), 0);
    }
    let mut out: Vec<u32> = Vec::with_capacity((base_px * 4) / 3 + 16);
    let base_u32: &[u32] = bytemuck::cast_slice(rgba);
    out.extend_from_slice(base_u32);

    let mut cur_w = width as usize;
    let mut cur_h = height as usize;
    let mut prev_start = 0usize;
    let mut mip_count = 1u32;

    while (cur_w > 1 || cur_h > 1) && mip_count < 14 {
        let next_w = (cur_w / 2).max(1);
        let next_h = (cur_h / 2).max(1);
        let next_start = out.len();
        out.resize(next_start + next_w * next_h, 0);
        for y in 0..next_h {
            let sy0 = (y * 2).min(cur_h - 1);
            let sy1 = (sy0 + 1).min(cur_h - 1);
            for x in 0..next_w {
                let sx0 = (x * 2).min(cur_w - 1);
                let sx1 = (sx0 + 1).min(cur_w - 1);
                let p00 = out[prev_start + sy0 * cur_w + sx0];
                let p10 = out[prev_start + sy0 * cur_w + sx1];
                let p01 = out[prev_start + sy1 * cur_w + sx0];
                let p11 = out[prev_start + sy1 * cur_w + sx1];
                let r = ((p00 & 0xFF) + (p10 & 0xFF) + (p01 & 0xFF) + (p11 & 0xFF) + 2) >> 2;
                let g = (((p00 >> 8) & 0xFF)
                    + ((p10 >> 8) & 0xFF)
                    + ((p01 >> 8) & 0xFF)
                    + ((p11 >> 8) & 0xFF)
                    + 2)
                    >> 2;
                let b = (((p00 >> 16) & 0xFF)
                    + ((p10 >> 16) & 0xFF)
                    + ((p01 >> 16) & 0xFF)
                    + ((p11 >> 16) & 0xFF)
                    + 2)
                    >> 2;
                let a = (((p00 >> 24) & 0xFF)
                    + ((p10 >> 24) & 0xFF)
                    + ((p01 >> 24) & 0xFF)
                    + ((p11 >> 24) & 0xFF)
                    + 2)
                    >> 2;
                out[next_start + y * next_w + x] = r | (g << 8) | (b << 16) | (a << 24);
            }
        }
        prev_start = next_start;
        cur_w = next_w;
        cur_h = next_h;
        mip_count += 1;
    }

    (out, mip_count)
}

impl GpuSceneBuffers {
    pub fn empty(device: &wgpu::Device) -> Self {
        Self {
            tlas_buf: create_growable_buf(device, "e3d_tlas", 4096),
            inst_buf: create_growable_buf(device, "e3d_inst", 16384),
            blas_buf: create_growable_buf(device, "e3d_blas", 65536),
            tri_buf: create_growable_buf(device, "e3d_tri", 262144),
            mat_buf: create_growable_buf(device, "e3d_mat", 4096),
            light_buf: create_growable_buf(device, "e3d_light", 4096),
            vol_buf: create_growable_buf(device, "e3d_vol", 65536),
            tex_meta_buf: create_growable_buf(device, "e3d_tex_meta", 1024),
            tex_data_buf: create_growable_buf(device, "e3d_tex_data", 4096),
            decal_buf: create_growable_buf(device, "e3d_decals", 4096),
            hw_rt: hw_rt::HwRtScene::new(device),
            hw_tmu: tmu::HwTmuPool::new(device),
            draw_spans: Vec::new(),
            cutout_draw_spans: Vec::new(),
            tlas_node_count: 0,
            instance_count: 0,
            triangle_count: 0,
            light_count: 0,
            decal_count: 0,
            has_transmissive: false,
            volume_header: GpuVolumeHeader::default(),
            blas_cache: Vec::new(),
            blas_offsets: Vec::new(),
            tex_layout: Vec::new(),
            last_models: std::collections::HashMap::new(),
            uploaded_scene_rev: 0,
            uploaded_mesh_rev: 0,
            uploaded_texture_rev: 0,
            uploaded_decal_rev: 0,
        }
    }

    pub fn blas_offset(&self, mesh_idx: usize) -> Option<(u32, u32, Aabb)> {
        self.blas_offsets.get(mesh_idx).copied()
    }

    pub fn sync_volume(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        header: GpuVolumeHeader,
        voxels: &[[f32; 2]],
    ) -> bool {
        self.volume_header = header;
        upload_slice_inplace(device, queue, &mut self.vol_buf, "e3d_vol", voxels)
    }

    pub fn ensure_volume_capacity(&mut self, device: &wgpu::Device, voxel_count: usize) -> bool {
        let needed = (voxel_count.max(1) * 8) as u64;
        if self.vol_buf.size() < needed {
            self.vol_buf = create_growable_buf(device, "e3d_vol", needed);
            true
        } else {
            false
        }
    }

    pub fn sync_scene(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        scene: &Scene3D,
        meshes: &MeshLibrary,
    ) -> (bool, bool) {
        let meshes_dirty = self.uploaded_mesh_rev != meshes.revision;
        let scene_dirty = self.uploaded_scene_rev != scene.revision;
        let textures_dirty = self.uploaded_texture_rev != scene.texture_revision;
        let decals_dirty = self.uploaded_decal_rev != scene.decal_revision;
        if !meshes_dirty && !scene_dirty && !textures_dirty && !decals_dirty {
            return (false, false);
        }

        let mut rebind = false;

        if decals_dirty {
            let gpu_decals: Vec<GpuDecal> = scene.decals.iter().map(|d| d.to_gpu()).collect();
            self.decal_count = gpu_decals.len() as u32;
            rebind |= upload_slice_inplace(
                device,
                queue,
                &mut self.decal_buf,
                "e3d_decals",
                &gpu_decals,
            );
            self.uploaded_decal_rev = scene.decal_revision;
        }

        if textures_dirty {
            let can_partial = !scene.dirty_textures.is_empty()
                && self.tex_layout.len() == scene.textures.len()
                && scene.dirty_textures.iter().all(|&ti| {
                    scene.textures.get(ti).is_some_and(|t| {
                        self.tex_layout[ti].0 == t.width && self.tex_layout[ti].1 == t.height
                    })
                });
            if can_partial {
                for &ti in &scene.dirty_textures {
                    let tex = &scene.textures[ti];
                    let off_bytes = (self.tex_layout[ti].2 as u64) * 4;
                    let (pyr, mip_count) = build_mip_pyramid_u32(tex.width, tex.height, &tex.rgba);
                    if self.hw_tmu.enabled && ti < tmu::MAX_TMU_TEXTURES as usize {
                        self.hw_tmu
                            .sync_partial(queue, ti, tex.width, tex.height, &pyr, mip_count);
                    }
                    if !self.hw_tmu.enabled || scene.textures.len() > tmu::MAX_TMU_TEXTURES as usize {
                        if pyr.len() == self.tex_layout[ti].3 as usize {
                            queue.write_buffer(&self.tex_data_buf, off_bytes, bytemuck::cast_slice(&pyr));
                        }
                    }
                }
            } else {
                let mut metas = Vec::with_capacity(scene.textures.len());
                self.tex_layout.clear();
                let need_sw_data =
                    !self.hw_tmu.enabled || scene.textures.len() > tmu::MAX_TMU_TEXTURES as usize;
                let mut pixels: Vec<u32> = Vec::new();
                let mut tmu_pyramids: Vec<(Vec<u32>, u32)> = if self.hw_tmu.enabled {
                    Vec::with_capacity(scene.textures.len())
                } else {
                    Vec::new()
                };
                for (ti, tex) in scene.textures.iter().enumerate() {
                    let (fmt, bc_mips) = scene
                        .texture_formats
                        .get(ti)
                        .copied()
                        .unwrap_or((TextureFormat3D::Rgba8Unorm, 0));
                    let offset = pixels.len() as u32;
                    if fmt != TextureFormat3D::Rgba8Unorm && tex.width > 0 && tex.height > 0 && !tex.rgba.is_empty() {
                        let mc = bc_mips.max(1);
                        let bc5_flag = if fmt == TextureFormat3D::Bc5RgUnorm { 4u32 } else { 0u32 };
                        let flags = (if tex.repeat { 1u32 } else { 0u32 }) | bc5_flag | ((mc & 0xFF) << 8);
                        metas.push(GpuTextureMeta {
                            width: tex.width,
                            height: tex.height,
                            offset,
                            flags,
                        });
                        self.tex_layout.push((tex.width, tex.height, offset, 0));
                        if self.hw_tmu.enabled {
                            tmu_pyramids.push((Vec::new(), mc));
                        }
                        continue;
                    }
                    let (pyr, mip_count) = build_mip_pyramid_u32(tex.width, tex.height, &tex.rgba);
                    if !pyr.is_empty() {
                        let pyr_len = pyr.len() as u32;
                        if need_sw_data {
                            pixels.extend_from_slice(&pyr);
                        }
                        let flags =
                            (if tex.repeat { 1u32 } else { 0u32 }) | ((mip_count & 0xFF) << 8);
                        metas.push(GpuTextureMeta {
                            width: tex.width,
                            height: tex.height,
                            offset,
                            flags,
                        });
                        self.tex_layout.push((tex.width, tex.height, offset, pyr_len));
                    } else {
                        metas.push(GpuTextureMeta::default());
                        self.tex_layout.push((0, 0, offset, 0));
                    }
                    if self.hw_tmu.enabled {
                        tmu_pyramids.push((pyr, mip_count));
                    }
                }
                if self.hw_tmu.enabled {
                    self.hw_tmu.sync_all(
                        device,
                        queue,
                        &scene.textures,
                        &scene.texture_formats,
                        &tmu_pyramids,
                    );
                }
                rebind |= upload_slice_inplace(
                    device,
                    queue,
                    &mut self.tex_meta_buf,
                    "e3d_tex_meta",
                    &metas,
                );
                if need_sw_data {
                    rebind |= upload_slice_inplace(
                        device,
                        queue,
                        &mut self.tex_data_buf,
                        "e3d_tex_data",
                        &pixels,
                    );
                }
            }
            self.uploaded_texture_rev = scene.texture_revision;
        }

        if meshes_dirty {
            let can_partial_refit = self.blas_offsets.len() == meshes.meshes.len()
                && self.blas_cache.len() == meshes.meshes.len()
                && meshes.meshes.iter().enumerate().all(|(i, mesh)| {
                    if self.blas_cache[i].0 == mesh.revision {
                        true
                    } else {
                        let blas = &self.blas_cache[i].1;
                        !blas.nodes.is_empty() && blas.triangles.len() == mesh.indices.len() / 3
                    }
                });

            if can_partial_refit {
                let node_stride = std::mem::size_of::<GpuBvhNode>() as u64;
                let tri_stride = std::mem::size_of::<GpuTriangle>() as u64;
                for (i, mesh) in meshes.meshes.iter().enumerate() {
                    if self.blas_cache[i].0 != mesh.revision {
                        refit_blas(&mut self.blas_cache[i].1, mesh);
                        let vcols = meshes
                            .vertex_colors
                            .get(i)
                            .and_then(|c| c.as_deref());
                        apply_vertex_colors_to_blas(&mut self.blas_cache[i].1, mesh, vcols);
                        self.blas_cache[i].0 = mesh.revision;
                        let blas = &self.blas_cache[i].1;
                        let (node_off, tri_off, _) = self.blas_offsets[i];
                        self.blas_offsets[i].2 = blas.bounds;
                        queue.write_buffer(
                            &self.blas_buf,
                            node_off as u64 * node_stride,
                            bytemuck::cast_slice(&blas.nodes),
                        );
                        queue.write_buffer(
                            &self.tri_buf,
                            tri_off as u64 * tri_stride,
                            bytemuck::cast_slice(&blas.triangles),
                        );
                        self.hw_rt
                            .sync_partial_mesh(queue, i, tri_off, &blas.triangles);
                    }
                }
            } else {
                if self.blas_cache.len() < meshes.meshes.len() {
                    self.blas_cache
                        .resize_with(meshes.meshes.len(), || (0, Blas::default()));
                }
                self.blas_offsets.clear();
                let mut all_blas_nodes = Vec::new();
                let mut all_tris = Vec::new();

                for (i, mesh) in meshes.meshes.iter().enumerate() {
                    if self.blas_cache[i].0 != mesh.revision {
                        let can_refit_one = !self.blas_cache[i].1.nodes.is_empty()
                            && self.blas_cache[i].1.triangles.len() == mesh.indices.len() / 3;
                        if can_refit_one {
                            refit_blas(&mut self.blas_cache[i].1, mesh);
                            self.blas_cache[i].0 = mesh.revision;
                        } else if self.hw_rt.enabled
                            && mesh.skin.is_none()
                            && mesh.indices.len() / 3 > 250_000
                        {
                            self.blas_cache[i] = (mesh.revision, build_blas_flat(mesh));
                        } else {
                            self.blas_cache[i] = (mesh.revision, build_blas_sah(mesh));
                        }
                        let vcols = meshes
                            .vertex_colors
                            .get(i)
                            .and_then(|o| o.as_deref());
                        apply_vertex_colors_to_blas(&mut self.blas_cache[i].1, mesh, vcols);
                    }
                    let blas = &self.blas_cache[i].1;
                    let node_off = all_blas_nodes.len() as u32;
                    let tri_off = all_tris.len() as u32;
                    let b = if mesh.skin.is_some() {
                        let pad = Vec3::splat(0.45);
                        Aabb::new(blas.bounds.min - pad, blas.bounds.max + pad)
                    } else {
                        blas.bounds
                    };
                    self.blas_offsets.push((node_off, tri_off, b));
                    all_blas_nodes.extend_from_slice(&blas.nodes);
                    all_tris.extend_from_slice(&blas.triangles);
                }

                self.triangle_count = all_tris.len() as u32;
                rebind |= upload_slice_inplace(
                    device,
                    queue,
                    &mut self.blas_buf,
                    "e3d_blas",
                    &all_blas_nodes,
                );
                rebind |=
                    upload_slice_inplace(device, queue, &mut self.tri_buf, "e3d_tri", &all_tris);
                let mut alpha_meshes = vec![false; meshes.meshes.len()];
                for (_, mi) in scene.components.meshes.iter() {
                    let mid = mi.material.0 as usize;
                    if let Some(mat) = scene.materials.get(mid) {
                        if mat.optical.alpha_cutoff > 0.001 {
                            if let Some(slot) = alpha_meshes.get_mut(mi.mesh.0 as usize) {
                                *slot = true;
                            }
                        }
                    }
                }
                rebind |= self.hw_rt.sync_meshes(
                    device,
                    queue,
                    meshes,
                    &self.blas_cache,
                    &self.blas_offsets,
                    &all_tris,
                    &alpha_meshes,
                );
            }
            self.uploaded_mesh_rev = meshes.revision;
        }

        if !scene_dirty && !meshes_dirty {
            return (true, rebind);
        }

        let mut instances = Vec::new();
        let mut inst_aabbs: Vec<Aabb> = Vec::new();
        let mut hw_inst_specs: Vec<(usize, [[f32; 4]; 4], u32, u8)> = Vec::new();
        self.draw_spans.clear();
        self.cutout_draw_spans.clear();
        let mut next_models = std::collections::HashMap::with_capacity(self.last_models.len().max(64));
        for (entity, mi) in scene.components.meshes.iter() {
            if !mi.visible {
                continue;
            }
            let Some(&(node_off, tri_off, local_bounds)) = self.blas_offsets.get(mi.mesh.0 as usize)
            else {
                continue;
            };
            let Some((_, blas_ref)) = self.blas_cache.get(mi.mesh.0 as usize) else {
                continue;
            };
            if blas_ref.nodes.is_empty() {
                continue;
            }
            let tri_count = blas_ref.triangles.len() as u32;
            let world = scene
                .components
                .worlds
                .get(entity)
                .copied()
                .unwrap_or_default();
            let model = world.to_camera_relative_mat4(DVec3::ZERO);
            let prev_model = if let Some(&m) = self.last_models.get(&entity.index) {
                Mat4 { cols: m }
            } else {
                scene
                    .components
                    .prev_worlds
                    .get(entity)
                    .copied()
                    .unwrap_or(world)
                    .to_camera_relative_mat4(DVec3::ZERO)
            };
            next_models.insert(entity.index, model.cols);
            let inv_model = model.inverse().unwrap_or(Mat4::IDENTITY);
            let cur_aabb = transform_aabb(local_bounds, &model);
            let prev_aabb = transform_aabb(local_bounds, &prev_model);
            inst_aabbs.push(cur_aabb.union(prev_aabb));
            let split_side = scene
                .components
                .split_sides
                .get(entity)
                .copied()
                .unwrap_or(0) as u32;
            let packed_entity = (entity.index & 0x3FFF_FFFF) | ((split_side & 3) << 30);
            let inst_idx = instances.len() as u32;
            if self.hw_rt.enabled {
                let mask = match split_side & 3 {
                    1 => 0x01u8,
                    2 => 0x02u8,
                    _ => 0xFFu8,
                };
                let mat_idx = mi.material.0.min(scene.materials.len().saturating_sub(1) as u32) as usize;
                let is_cutout = scene
                    .materials
                    .get(mat_idx)
                    .is_some_and(|m| m.optical.alpha_cutoff > 0.001);
                hw_inst_specs.push((mi.mesh.0 as usize, model.cols, inst_idx, mask));
                if is_cutout {
                    self.cutout_draw_spans.push((inst_idx, tri_count));
                } else {
                    self.draw_spans.push((inst_idx, tri_count));
                }
            }
            instances.push(GpuInstance {
                inv_model: inv_model.cols,
                model: model.cols,
                prev_model: prev_model.cols,
                blas_node_offset: node_off,
                blas_tri_offset: tri_off,
                material_id: mi.material.0.min(scene.materials.len().saturating_sub(1) as u32),
                entity_id: packed_entity,
            });
        }
        self.last_models = next_models;

        let gpu_mats: Vec<GpuMaterial> = scene
            .materials
            .iter()
            .map(|m| GpuMaterial::from(&m.optical))
            .collect();
        self.has_transmissive = scene
            .materials
            .iter()
            .any(|m| m.optical.transmission > 0.12);

        let mut gpu_lights = Vec::new();
        for (entity, light) in scene.components.lights.iter() {
            if light.intensity <= 1e-4 {
                continue;
            }
            let world = scene
                .components
                .worlds
                .get(entity)
                .copied()
                .unwrap_or_default();
            let pos = world.position.as_vec3();
            let dir = world
                .rotation
                .rotate_vec3(DVec3::new(0.0, -1.0, 0.0))
                .as_vec3()
                .normalize();
            let (ltype, radius, area_w, area_h) = match light.kind {
                LightKind::Directional {
                    angular_diameter_rad,
                } => (0.0, angular_diameter_rad, 0.0, 0.0),
                LightKind::Point { radius } => (1.0, radius, 0.0, 0.0),
                LightKind::RectArea { width, height } => (2.0, 0.0, width, height),
                LightKind::Spot {
                    radius,
                    inner_cone_rad,
                    outer_cone_rad,
                } => (3.0, radius, inner_cone_rad, outer_cone_rad),
            };
            gpu_lights.push(GpuLight {
                pos_type: [pos.x, pos.y, pos.z, ltype],
                dir_radius: [dir.x, dir.y, dir.z, radius],
                color_intensity: [
                    light.color.x,
                    light.color.y,
                    light.color.z,
                    light.intensity,
                ],
                area_params: [area_w, area_h, light.temperature_k, 0.0],
            });
        }

        if self.hw_rt.enabled {
            self.tlas_node_count = instances.len() as u32;
            self.instance_count = instances.len() as u32;
            rebind |= upload_slice_inplace(
                device,
                queue,
                &mut self.inst_buf,
                "e3d_inst",
                &instances,
            );
            rebind |= self.hw_rt.sync_instances(device, &hw_inst_specs);
        } else {
            let tlas = build_tlas_sah(instances, &inst_aabbs);
            self.tlas_node_count = tlas.nodes.len() as u32;
            self.instance_count = tlas.instances.len() as u32;
            rebind |=
                upload_slice_inplace(device, queue, &mut self.tlas_buf, "e3d_tlas", &tlas.nodes);
            rebind |= upload_slice_inplace(
                device,
                queue,
                &mut self.inst_buf,
                "e3d_inst",
                &tlas.instances,
            );
        }
        self.light_count = gpu_lights.len() as u32;
        rebind |= upload_slice_inplace(device, queue, &mut self.mat_buf, "e3d_mat", &gpu_mats);
        rebind |= upload_slice_inplace(device, queue, &mut self.light_buf, "e3d_light", &gpu_lights);

        self.uploaded_scene_rev = scene.revision;
        (true, rebind)
    }
}
