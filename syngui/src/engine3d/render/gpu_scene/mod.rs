use crate::engine3d::geometry::{
    build_blas_sah, build_tlas_sah, bvh::transform_aabb, Blas, GpuInstance, MeshLibrary,
};
use crate::engine3d::materials::{GpuMaterial, GpuTextureMeta};
use crate::engine3d::math::{Aabb, DVec3, Mat4};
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
    pub tlas_node_count: u32,
    pub instance_count: u32,
    pub triangle_count: u32,
    pub light_count: u32,
    pub volume_header: GpuVolumeHeader,
    pub blas_cache: Vec<(u64, Blas)>,
    blas_offsets: Vec<(u32, u32, Aabb)>,
    tex_layout: Vec<(u32, u32, u32)>,
    pub uploaded_scene_rev: u64,
    pub uploaded_mesh_rev: u64,
    pub uploaded_texture_rev: u64,
}

fn create_growable_buf(device: &wgpu::Device, label: &str, min_bytes: u64) -> wgpu::Buffer {
    let cap = min_bytes.max(256).next_power_of_two();
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size: cap,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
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
    if buf.size() < needed {
        *buf = create_growable_buf(device, label, needed);
        queue.write_buffer(buf, 0, bytes);
        true
    } else {
        queue.write_buffer(buf, 0, bytes);
        false
    }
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
            tlas_node_count: 0,
            instance_count: 0,
            triangle_count: 0,
            light_count: 0,
            volume_header: GpuVolumeHeader::default(),
            blas_cache: Vec::new(),
            blas_offsets: Vec::new(),
            tex_layout: Vec::new(),
            uploaded_scene_rev: 0,
            uploaded_mesh_rev: 0,
            uploaded_texture_rev: 0,
        }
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
        if !meshes_dirty && !scene_dirty && !textures_dirty {
            return (false, false);
        }

        let mut rebind = false;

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
                    if tex.rgba.len() == (tex.width as usize) * (tex.height as usize) * 4 {
                        queue.write_buffer(&self.tex_data_buf, off_bytes, &tex.rgba);
                    }
                }
            } else {
                let mut metas = Vec::with_capacity(scene.textures.len());
                self.tex_layout.clear();
                let total_px: usize = scene
                    .textures
                    .iter()
                    .map(|t| (t.width as usize) * (t.height as usize))
                    .sum();
                let mut pixels: Vec<u32> = Vec::with_capacity(total_px.max(1));
                for tex in &scene.textures {
                    let offset = pixels.len() as u32;
                    let expected = (tex.width as usize) * (tex.height as usize);
                    if tex.rgba.len() == expected * 4 && expected > 0 {
                        let u32_slice: &[u32] = bytemuck::cast_slice(&tex.rgba);
                        pixels.extend_from_slice(u32_slice);
                        metas.push(GpuTextureMeta {
                            width: tex.width,
                            height: tex.height,
                            offset,
                            flags: if tex.repeat { 1 } else { 0 },
                        });
                        self.tex_layout.push((tex.width, tex.height, offset));
                    } else {
                        metas.push(GpuTextureMeta::default());
                        self.tex_layout.push((0, 0, offset));
                    }
                }
                rebind |= upload_slice_inplace(device, queue, &mut self.tex_meta_buf, "e3d_tex_meta", &metas);
                rebind |= upload_slice_inplace(device, queue, &mut self.tex_data_buf, "e3d_tex_data", &pixels);
            }
            self.uploaded_texture_rev = scene.texture_revision;
        }

        if meshes_dirty {
            if self.blas_cache.len() < meshes.meshes.len() {
                self.blas_cache
                    .resize_with(meshes.meshes.len(), || (0, Blas::default()));
            }
            self.blas_offsets.clear();
            let mut all_blas_nodes = Vec::new();
            let mut all_tris = Vec::new();

            for (i, mesh) in meshes.meshes.iter().enumerate() {
                if self.blas_cache[i].0 != mesh.revision {
                    self.blas_cache[i] = (mesh.revision, build_blas_sah(mesh));
                }
                let blas = &self.blas_cache[i].1;
                let node_off = all_blas_nodes.len() as u32;
                let tri_off = all_tris.len() as u32;
                self.blas_offsets.push((node_off, tri_off, blas.bounds));
                all_blas_nodes.extend_from_slice(&blas.nodes);
                all_tris.extend_from_slice(&blas.triangles);
            }

            self.triangle_count = all_tris.len() as u32;
            rebind |= upload_slice_inplace(device, queue, &mut self.blas_buf, "e3d_blas", &all_blas_nodes);
            rebind |= upload_slice_inplace(device, queue, &mut self.tri_buf, "e3d_tri", &all_tris);
            self.uploaded_mesh_rev = meshes.revision;
        }

        let mut instances = Vec::new();
        let mut inst_aabbs: Vec<Aabb> = Vec::new();
        for (entity, mi) in scene.components.meshes.iter() {
            if !mi.visible {
                continue;
            }
            let Some(&(node_off, tri_off, local_bounds)) = self.blas_offsets.get(mi.mesh.0 as usize)
            else {
                continue;
            };
            if self
                .blas_cache
                .get(mi.mesh.0 as usize)
                .is_none_or(|b| b.1.nodes.is_empty())
            {
                continue;
            }
            let world = scene
                .components
                .worlds
                .get(entity)
                .copied()
                .unwrap_or_default();
            let prev_world = scene
                .components
                .prev_worlds
                .get(entity)
                .copied()
                .unwrap_or(world);
            let model = world.to_camera_relative_mat4(DVec3::ZERO);
            let prev_model = prev_world.to_camera_relative_mat4(DVec3::ZERO);
            let inv_model = model.inverse().unwrap_or(Mat4::IDENTITY);
            let cur_aabb = transform_aabb(local_bounds, &model);
            let prev_aabb = transform_aabb(local_bounds, &prev_model);
            inst_aabbs.push(cur_aabb.union(prev_aabb));
            instances.push(GpuInstance {
                inv_model: inv_model.cols,
                model: model.cols,
                prev_model: prev_model.cols,
                blas_node_offset: node_off,
                blas_tri_offset: tri_off,
                material_id: mi.material.0.min(scene.materials.len().saturating_sub(1) as u32),
                entity_id: entity.index,
            });
        }

        let tlas = build_tlas_sah(instances, &inst_aabbs);
        let gpu_mats: Vec<GpuMaterial> = scene
            .materials
            .iter()
            .map(|m| GpuMaterial::from(&m.optical))
            .collect();

        let mut gpu_lights = Vec::new();
        for (entity, light) in scene.components.lights.iter() {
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

        self.tlas_node_count = tlas.nodes.len() as u32;
        self.instance_count = tlas.instances.len() as u32;
        self.light_count = gpu_lights.len() as u32;

        rebind |= upload_slice_inplace(device, queue, &mut self.tlas_buf, "e3d_tlas", &tlas.nodes);
        rebind |= upload_slice_inplace(device, queue, &mut self.inst_buf, "e3d_inst", &tlas.instances);
        rebind |= upload_slice_inplace(device, queue, &mut self.mat_buf, "e3d_mat", &gpu_mats);
        rebind |= upload_slice_inplace(device, queue, &mut self.light_buf, "e3d_light", &gpu_lights);

        self.uploaded_scene_rev = scene.revision;
        (true, rebind)
    }
}
