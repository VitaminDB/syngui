use crate::engine3d::geometry::{build_blas_sah, Blas, MeshLibrary};
use crate::engine3d::math::{DVec3, Mat4, Ray, Vec3};
use crate::engine3d::scene::{EntityId, Scene3D};

#[derive(Clone, Copy, Debug)]
pub struct PickHit {
    pub entity: EntityId,
    pub distance: f32,
    pub world_point: Vec3,
    pub triangle_index: u32,
}

pub fn pick_entity(
    scene: &Scene3D,
    meshes: &MeshLibrary,
    screen_x: f32,
    screen_y: f32,
    viewport_w: f32,
    viewport_h: f32,
) -> Option<PickHit> {
    pick_entity_cached(scene, meshes, &[], screen_x, screen_y, viewport_w, viewport_h)
}

pub fn pick_entity_cached(
    scene: &Scene3D,
    meshes: &MeshLibrary,
    blas_cache: &[(u64, Blas)],
    screen_x: f32,
    screen_y: f32,
    viewport_w: f32,
    viewport_h: f32,
) -> Option<PickHit> {
    if viewport_w <= 1.0 || viewport_h <= 1.0 {
        return None;
    }
    let ndc_x = (screen_x / viewport_w) * 2.0 - 1.0;
    let ndc_y = 1.0 - (screen_y / viewport_h) * 2.0;
    let ray = scene.camera.ray_for_ndc(ndc_x, ndc_y, viewport_w / viewport_h);

    let mut best: Option<PickHit> = None;
    let mut best_t = f32::INFINITY;

    for (entity, mi) in scene.components.meshes.iter() {
        if !mi.visible {
            continue;
        }
        let Some(mesh) = meshes.get(mi.mesh) else {
            continue;
        };
        let world = scene
            .components
            .worlds
            .get(entity)
            .copied()
            .unwrap_or_default();
        let model = world.to_camera_relative_mat4(DVec3::ZERO);
        let inv = model.inverse().unwrap_or(Mat4::IDENTITY);
        let local_ro = inv.transform_point3(ray.origin);
        let local_rd = inv.transform_vector3(ray.direction);
        let local_len = local_rd.length();
        if local_len < 1e-8 {
            continue;
        }
        let local_dir = local_rd / local_len;
        let inv_dir = Vec3::new(
            1.0 / if local_dir.x.abs() < 1e-12 { 1e-12 } else { local_dir.x },
            1.0 / if local_dir.y.abs() < 1e-12 { 1e-12 } else { local_dir.y },
            1.0 / if local_dir.z.abs() < 1e-12 { 1e-12 } else { local_dir.z },
        );
        let local_tmax = best_t * local_len;
        if mesh.bounds.intersect_ray(local_ro, inv_dir, local_tmax).is_none() {
            continue;
        }
        let local_ray = Ray::new(local_ro, local_dir);
        let hit = if let Some((rev, cached)) = blas_cache.get(mi.mesh.0 as usize) {
            if *rev == mesh.revision && !cached.nodes.is_empty() {
                cached.intersect_ray(&local_ray, local_tmax)
            } else {
                build_blas_sah(mesh).intersect_ray(&local_ray, local_tmax)
            }
        } else {
            build_blas_sah(mesh).intersect_ray(&local_ray, local_tmax)
        };
        if let Some((lt, tri_idx, _, _)) = hit {
            let wt = lt / local_len;
            if wt < best_t {
                best_t = wt;
                best = Some(PickHit {
                    entity,
                    distance: wt,
                    world_point: ray.at(wt),
                    triangle_index: tri_idx,
                });
            }
        }
    }
    best
}
