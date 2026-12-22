use crate::engine3d::geometry::{
    build_blas_sah, build_tlas_sah, bvh::transform_aabb, Blas, GpuBvhNode, GpuInstance,
    GpuTriangle, MeshLibrary,
};
use crate::engine3d::materials::GpuMaterial;
use crate::engine3d::math::{Aabb, DVec3, Mat4};
use crate::engine3d::scene::{LightKind, Scene3D};
use wgpu::util::DeviceExt;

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
    pub tlas_node_count: u32,
    pub light_count: u32,
    pub volume_header: GpuVolumeHeader,
    pub blas_cache: Vec<(u64, Blas)>,
    pub uploaded_scene_rev: u64,
    pub uploaded_mesh_rev: u64,
}

fn storage_buf<T: bytemuck::Pod>(device: &wgpu::Device, label: &str, data: &[T]) -> wgpu::Buffer {
    if data.is_empty() {
        let zero = T::zeroed();
        device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some(label),
            contents: bytemuck::bytes_of(&zero),
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        })
    } else {
        device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some(label),
            contents: bytemuck::cast_slice(data),
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        })
    }
}

impl GpuSceneBuffers {
    pub fn empty(device: &wgpu::Device) -> Self {
        Self {
            tlas_buf: storage_buf::<GpuBvhNode>(device, "e3d_tlas", &[]),
            inst_buf: storage_buf::<GpuInstance>(device, "e3d_inst", &[]),
            blas_buf: storage_buf::<GpuBvhNode>(device, "e3d_blas", &[]),
            tri_buf: storage_buf::<GpuTriangle>(device, "e3d_tri", &[]),
            mat_buf: storage_buf::<GpuMaterial>(device, "e3d_mat", &[]),
            light_buf: storage_buf::<GpuLight>(device, "e3d_light", &[]),
            vol_buf: storage_buf::<[f32; 2]>(device, "e3d_vol", &[[0.0, 0.0]]),
            tlas_node_count: 0,
            light_count: 0,
            volume_header: GpuVolumeHeader::default(),
            blas_cache: Vec::new(),
            uploaded_scene_rev: 0,
            uploaded_mesh_rev: 0,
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
        let bytes = bytemuck::cast_slice(voxels);
        let needed = bytes.len().max(8) as u64;
        if self.vol_buf.size() != needed {
            self.vol_buf = storage_buf(device, "e3d_vol", voxels);
            true
        } else {
            if !voxels.is_empty() {
                queue.write_buffer(&self.vol_buf, 0, bytes);
            }
            false
        }
    }

    pub fn sync_scene(
        &mut self,
        device: &wgpu::Device,
        scene: &Scene3D,
        meshes: &MeshLibrary,
    ) -> bool {
        if self.uploaded_scene_rev == scene.revision && self.uploaded_mesh_rev == meshes.revision {
            return false;
        }

        if self.blas_cache.len() < meshes.meshes.len() {
            self.blas_cache
                .resize_with(meshes.meshes.len(), || (0, Blas::default()));
        }
        let mut blas_offsets = Vec::with_capacity(meshes.meshes.len());
        let mut all_blas_nodes = Vec::new();
        let mut all_tris = Vec::new();

        for (i, mesh) in meshes.meshes.iter().enumerate() {
            if self.blas_cache[i].0 != mesh.revision {
                self.blas_cache[i] = (mesh.revision, build_blas_sah(mesh));
            }
            let blas = &self.blas_cache[i].1;
            let node_off = all_blas_nodes.len() as u32;
            let tri_off = all_tris.len() as u32;
            blas_offsets.push((node_off, tri_off, blas.bounds));
            all_blas_nodes.extend_from_slice(&blas.nodes);
            all_tris.extend_from_slice(&blas.triangles);
        }

        let mut instances = Vec::new();
        let mut inst_aabbs: Vec<Aabb> = Vec::new();
        for (entity, mi) in scene.components.meshes.iter() {
            if !mi.visible {
                continue;
            }
            let Some(&(node_off, tri_off, local_bounds)) = blas_offsets.get(mi.mesh.0 as usize)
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
        let gpu_mats: Vec<GpuMaterial> = scene.materials.iter().map(|m| GpuMaterial::from(&m.optical)).collect();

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
                LightKind::Directional { angular_diameter_rad } => (0.0, angular_diameter_rad, 0.0, 0.0),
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
        self.light_count = gpu_lights.len() as u32;
        self.tlas_buf = storage_buf(device, "e3d_tlas", &tlas.nodes);
        self.inst_buf = storage_buf(device, "e3d_inst", &tlas.instances);
        self.blas_buf = storage_buf(device, "e3d_blas", &all_blas_nodes);
        self.tri_buf = storage_buf(device, "e3d_tri", &all_tris);
        self.mat_buf = storage_buf(device, "e3d_mat", &gpu_mats);
        self.light_buf = storage_buf(device, "e3d_light", &gpu_lights);

        self.uploaded_scene_rev = scene.revision;
        self.uploaded_mesh_rev = meshes.revision;
        true
    }
}
