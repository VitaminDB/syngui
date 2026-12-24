use super::storage::{ComponentStorage, EntityAllocator, EntityId};
use super::transform::Transform3D;
use crate::engine3d::camera::Camera3D;
use crate::engine3d::materials::{Material3D, Texture3D, TextureFormat3D};
use crate::engine3d::math::{DVec3, Vec3};
use crate::engine3d::render::{Decal3D, ParticleSpawn};
use compact_str::CompactString;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct MeshHandle(pub u32);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct MaterialHandle(pub u32);

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MeshInstance3D {
    pub mesh: MeshHandle,
    pub material: MaterialHandle,
    pub visible: bool,
    pub cast_shadows: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LightKind {
    Directional { angular_diameter_rad: f32 },
    Point { radius: f32 },
    RectArea { width: f32, height: f32 },
    Spot { radius: f32, inner_cone_rad: f32, outer_cone_rad: f32 },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Light3D {
    pub kind: LightKind,
    pub color: Vec3,
    pub intensity: f32,
    pub temperature_k: f32,
}

impl Default for Light3D {
    fn default() -> Self {
        Self {
            kind: LightKind::Point { radius: 0.1 },
            color: Vec3::ONE,
            intensity: 100.0,
            temperature_k: 5600.0,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct SkyConfig {
    pub enabled: bool,
    pub sun_direction: Vec3,
    pub sun_intensity: f32,
    pub sun_angular_radius_rad: f32,
    pub turbidity: f32,
    pub ozone_density: f32,
    pub altitude_m: f32,
    pub ground_albedo: Vec3,
    pub exposure_multiplier: f32,
}

impl Default for SkyConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            sun_direction: Vec3::new(0.45, 0.55, 0.70).normalize(),
            sun_intensity: 22.0,
            sun_angular_radius_rad: 0.00465,
            turbidity: 2.2,
            ozone_density: 1.0,
            altitude_m: 100.0,
            ground_albedo: Vec3::new(0.18, 0.16, 0.14),
            exposure_multiplier: 1.0,
        }
    }
}

pub struct EntityComponents {
    pub names: ComponentStorage<CompactString>,
    pub parents: ComponentStorage<EntityId>,
    pub locals: ComponentStorage<Transform3D>,
    pub worlds: ComponentStorage<Transform3D>,
    pub prev_worlds: ComponentStorage<Transform3D>,
    pub meshes: ComponentStorage<MeshInstance3D>,
    pub lights: ComponentStorage<Light3D>,
    pub split_sides: ComponentStorage<u8>,
}

impl Default for EntityComponents {
    fn default() -> Self {
        Self {
            names: ComponentStorage::new(),
            parents: ComponentStorage::new(),
            locals: ComponentStorage::new(),
            worlds: ComponentStorage::new(),
            prev_worlds: ComponentStorage::new(),
            meshes: ComponentStorage::new(),
            lights: ComponentStorage::new(),
            split_sides: ComponentStorage::new(),
        }
    }
}

pub struct Scene3D {
    pub allocator: EntityAllocator,
    pub components: EntityComponents,
    pub materials: Vec<Material3D>,
    pub textures: Vec<Texture3D>,
    pub texture_formats: Vec<(TextureFormat3D, u32)>,
    pub texture_revision: u64,
    pub dirty_textures: Vec<usize>,
    pub decals: Vec<Decal3D>,
    pub decal_revision: u64,
    pub pending_particles: Vec<ParticleSpawn>,
    pub camera: Camera3D,
    pub sky: SkyConfig,
    pub ambient_color: Vec3,
    pub pending_volume: Option<(crate::engine3d::render::GpuVolumeHeader, Vec<[f32; 2]>)>,
    pub gpu_fluid: crate::engine3d::physics::fluid_grid::GpuFluidConfig,
    pub revision: u64,
    pub time_sec: f64,
}

impl Default for Scene3D {
    fn default() -> Self {
        Self::new()
    }
}

impl Scene3D {
    pub fn new() -> Self {
        Self {
            allocator: EntityAllocator::new(),
            components: EntityComponents::default(),
            materials: vec![Material3D::default()],
            textures: Vec::new(),
            texture_formats: Vec::new(),
            texture_revision: 1,
            dirty_textures: Vec::new(),
            decals: Vec::new(),
            decal_revision: 1,
            pending_particles: Vec::new(),
            camera: Camera3D::default(),
            sky: SkyConfig::default(),
            ambient_color: Vec3::new(0.02, 0.025, 0.035),
            pending_volume: None,
            gpu_fluid: crate::engine3d::physics::fluid_grid::GpuFluidConfig::default(),
            revision: 1,
            time_sec: 0.0,
        }
    }

    pub fn add_decal(&mut self, decal: Decal3D) {
        const MAX_DECALS: usize = 512;
        if self.decals.len() >= MAX_DECALS {
            self.decals.remove(0);
        }
        self.decals.push(decal);
        self.decal_revision = self.decal_revision.wrapping_add(1);
    }

    pub fn clear_decals(&mut self) {
        self.decals.clear();
        self.decal_revision = self.decal_revision.wrapping_add(1);
    }

    pub fn spawn_particle(&mut self, p: ParticleSpawn) {
        self.pending_particles.push(p);
    }

    pub fn spawn_particles(&mut self, ps: impl IntoIterator<Item = ParticleSpawn>) {
        self.pending_particles.extend(ps);
    }

    pub fn set_volume(
        &mut self,
        header: crate::engine3d::render::GpuVolumeHeader,
        voxels: Vec<[f32; 2]>,
    ) {
        self.pending_volume = Some((header, voxels));
    }

    pub fn add_material(&mut self, mat: Material3D) -> MaterialHandle {
        let idx = self.materials.len() as u32;
        self.materials.push(mat);
        self.bump_revision();
        MaterialHandle(idx)
    }

    pub fn add_texture(&mut self, width: u32, height: u32, rgba: Vec<u8>) -> i32 {
        let idx = self.textures.len() as i32;
        self.textures.push(Texture3D {
            width,
            height,
            rgba,
            repeat: false,
        });
        self.texture_formats.push((TextureFormat3D::Rgba8Unorm, 0));
        self.dirty_textures.clear();
        self.texture_revision = self.texture_revision.wrapping_add(1);
        self.bump_revision();
        idx
    }

    pub fn add_tiled_texture(&mut self, width: u32, height: u32, rgba: Vec<u8>) -> i32 {
        let idx = self.textures.len() as i32;
        self.textures.push(Texture3D {
            width,
            height,
            rgba,
            repeat: true,
        });
        self.texture_formats.push((TextureFormat3D::Rgba8Unorm, 0));
        self.dirty_textures.clear();
        self.texture_revision = self.texture_revision.wrapping_add(1);
        self.bump_revision();
        idx
    }

    pub fn add_bc_texture(
        &mut self,
        width: u32,
        height: u32,
        mip_count: u32,
        format: TextureFormat3D,
        data: Vec<u8>,
        repeat: bool,
    ) -> i32 {
        let idx = self.textures.len() as i32;
        self.textures.push(Texture3D {
            width,
            height,
            rgba: data,
            repeat,
        });
        self.texture_formats.push((format, mip_count));
        self.dirty_textures.clear();
        self.texture_revision = self.texture_revision.wrapping_add(1);
        self.bump_revision();
        idx
    }

    pub fn update_texture(&mut self, idx: i32, width: u32, height: u32, rgba: Vec<u8>) {
        if let Some(tex) = self.textures.get_mut(idx as usize) {
            let same_size = tex.width == width && tex.height == height;
            tex.width = width;
            tex.height = height;
            tex.rgba = rgba;
            if same_size {
                self.dirty_textures.push(idx as usize);
            } else {
                self.dirty_textures.clear();
            }
            self.texture_revision = self.texture_revision.wrapping_add(1);
            self.bump_revision();
        }
    }

    pub fn spawn(&mut self, name: impl Into<CompactString>, transform: Transform3D) -> EntityId {
        let id = self.allocator.spawn();
        self.components.names.insert(id, name.into());
        self.components.locals.insert(id, transform);
        self.components.worlds.insert(id, transform);
        self.components.prev_worlds.insert(id, transform);
        self.bump_revision();
        id
    }

    pub fn set_parent(&mut self, child: EntityId, parent: Option<EntityId>) {
        match parent {
            Some(p) if self.allocator.is_alive(p) && p != child => {
                self.components.parents.insert(child, p);
            }
            _ => {
                self.components.parents.remove(child);
            }
        }
        self.bump_revision();
    }

    pub fn attach_mesh(&mut self, id: EntityId, mesh: MeshHandle, material: MaterialHandle) {
        self.components.meshes.insert(
            id,
            MeshInstance3D {
                mesh,
                material,
                visible: true,
                cast_shadows: true,
            },
        );
        self.bump_revision();
    }

    pub fn attach_light(&mut self, id: EntityId, light: Light3D) {
        self.components.lights.insert(id, light);
        self.bump_revision();
    }

    pub fn set_local_transform(&mut self, id: EntityId, transform: Transform3D) {
        self.components.locals.insert(id, transform);
        self.bump_revision();
    }

    pub fn set_split_side(&mut self, id: EntityId, side: u8) {
        if side == 0 {
            self.components.split_sides.remove(id);
        } else {
            self.components.split_sides.insert(id, side);
        }
        self.bump_revision();
    }

    pub fn despawn(&mut self, id: EntityId) -> bool {
        if !self.allocator.despawn(id) {
            return false;
        }
        self.components.names.remove(id);
        self.components.parents.remove(id);
        self.components.locals.remove(id);
        self.components.worlds.remove(id);
        self.components.prev_worlds.remove(id);
        self.components.meshes.remove(id);
        self.components.lights.remove(id);
        self.components.split_sides.remove(id);
        self.bump_revision();
        true
    }

    pub fn snapshot_previous_transforms(&mut self) {
        let worlds: Vec<(EntityId, Transform3D)> =
            self.components.worlds.iter().map(|(e, t)| (e, *t)).collect();
        for (e, t) in worlds {
            self.components.prev_worlds.insert(e, t);
        }
    }

    pub fn update_world_transforms(&mut self) {
        let ids: Vec<EntityId> = self.components.locals.iter().map(|(e, _)| e).collect();
        for id in ids {
            let world = self.compute_world_transform(id, 0);
            self.components.worlds.insert(id, world);
        }
    }

    fn compute_world_transform(&self, id: EntityId, depth: u32) -> Transform3D {
        let local = self
            .components
            .locals
            .get(id)
            .copied()
            .unwrap_or(Transform3D::IDENTITY);
        if depth > 64 {
            return local;
        }
        if let Some(&parent) = self.components.parents.get(id) {
            if self.allocator.is_alive(parent) {
                let pw = self.compute_world_transform(parent, depth + 1);
                return pw.mul_transform(&local);
            }
        }
        local
    }

    pub fn world_position(&self, id: EntityId) -> DVec3 {
        self.components
            .worlds
            .get(id)
            .map(|t| t.position)
            .unwrap_or(DVec3::ZERO)
    }

    #[inline]
    pub fn bump_revision(&mut self) {
        self.revision = self.revision.wrapping_add(1);
    }
}
