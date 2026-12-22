use crate::engine3d::math::{Aabb, Ray, Vec3};
use crate::engine3d::physics::character::StaticColliderBox;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HitZone {
    Head,
    Chest,
    Stomach,
    LeftArm,
    RightArm,
    LeftLeg,
    RightLeg,
}

impl HitZone {
    pub fn damage_multiplier(self) -> f32 {
        match self {
            HitZone::Head => 4.0,
            HitZone::Chest => 1.0,
            HitZone::Stomach => 1.25,
            HitZone::LeftArm | HitZone::RightArm | HitZone::LeftLeg | HitZone::RightLeg => 0.75,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct HitboxCapsule {
    pub owner_id: u32,
    pub zone: HitZone,
    pub p0: Vec3,
    pub p1: Vec3,
    pub radius: f32,
}

#[derive(Clone, Copy, Debug)]
pub struct WorldHit {
    pub t_enter: f32,
    pub t_exit: f32,
    pub point: Vec3,
    pub normal: Vec3,
    pub thickness: f32,
    pub penetration_resistance: f32,
    pub surface_kind: u8,
}

#[derive(Clone, Copy, Debug)]
pub struct ActorHit {
    pub t: f32,
    pub point: Vec3,
    pub normal: Vec3,
    pub owner_id: u32,
    pub zone: HitZone,
    pub damage_scale: f32,
    pub wallbang: bool,
}

#[derive(Clone, Debug, Default)]
pub struct PenetratingRayResult {
    pub world_hits: Vec<WorldHit>,
    pub actor_hits: Vec<ActorHit>,
}

pub fn ray_intersect_aabb_slab(ray: Ray, b: Aabb, t_max: f32) -> Option<(f32, f32, Vec3)> {
    let inv = Vec3::new(
        1.0 / if ray.direction.x.abs() < 1e-12 { 1e-12 } else { ray.direction.x },
        1.0 / if ray.direction.y.abs() < 1e-12 { 1e-12 } else { ray.direction.y },
        1.0 / if ray.direction.z.abs() < 1e-12 { 1e-12 } else { ray.direction.z },
    );
    let t0 = (b.min - ray.origin) * inv;
    let t1 = (b.max - ray.origin) * inv;
    let tmin_v = Vec3::new(t0.x.min(t1.x), t0.y.min(t1.y), t0.z.min(t1.z));
    let tmax_v = Vec3::new(t0.x.max(t1.x), t0.y.max(t1.y), t0.z.max(t1.z));
    let t_enter = tmin_v.x.max(tmin_v.y).max(tmin_v.z);
    let t_exit = tmax_v.x.min(tmax_v.y).min(tmax_v.z);
    if t_exit < 0.0 || t_enter > t_exit || t_enter > t_max {
        return None;
    }
    let t_hit = t_enter.max(0.0);
    let normal = if (t_enter - tmin_v.x).abs() < 1e-5 {
        Vec3::new(-ray.direction.x.signum(), 0.0, 0.0)
    } else if (t_enter - tmin_v.y).abs() < 1e-5 {
        Vec3::new(0.0, -ray.direction.y.signum(), 0.0)
    } else {
        Vec3::new(0.0, 0.0, -ray.direction.z.signum())
    };
    Some((t_hit, t_exit.min(t_max), normal))
}

pub fn ray_intersect_capsule(ray: Ray, cap: HitboxCapsule, t_max: f32) -> Option<(f32, Vec3)> {
    let ba = cap.p1 - cap.p0;
    let oa = ray.origin - cap.p0;
    let baba = ba.dot(ba);
    let bard = ba.dot(ray.direction);
    let baoa = ba.dot(oa);
    let rdoa = ray.direction.dot(oa);
    let oaoa = oa.dot(oa);
    let r2 = cap.radius * cap.radius;

    if baba < 1e-8 {
        let b_q = rdoa;
        let c_q = oaoa - r2;
        let disc = b_q * b_q - c_q;
        if disc < 0.0 {
            return None;
        }
        let t = -b_q - disc.sqrt();
        if t < 0.0 || t > t_max {
            return None;
        }
        let p = ray.origin + ray.direction * t;
        return Some((t, (p - cap.p0).normalize_or(Vec3::Y)));
    }

    let a = baba - bard * bard;
    let b = baba * rdoa - baoa * bard;
    let c = baba * oaoa - baoa * baoa - r2 * baba;
    let h = b * b - a * c;
    if h >= 0.0 && a.abs() > 1e-8 {
        let t = (-b - h.sqrt()) / a;
        if t >= 0.0 && t <= t_max {
            let y = baoa + t * bard;
            if y > 0.0 && y < baba {
                let p = ray.origin + ray.direction * t;
                let proj = cap.p0 + ba * (y / baba);
                return Some((t, (p - proj).normalize_or(Vec3::Y)));
            }
        }
    }

    let mut best: Option<(f32, Vec3)> = None;
    for end in [cap.p0, cap.p1] {
        let oc = ray.origin - end;
        let b_q = oc.dot(ray.direction);
        let c_q = oc.dot(oc) - r2;
        let disc = b_q * b_q - c_q;
        if disc >= 0.0 {
            let t = -b_q - disc.sqrt();
            if t >= 0.0 && t <= t_max {
                if best.is_none_or(|(bt, _)| t < bt) {
                    let p = ray.origin + ray.direction * t;
                    best = Some((t, (p - end).normalize_or(Vec3::Y)));
                }
            }
        }
    }
    best
}

pub fn raycast_penetrating(
    ray: Ray,
    max_dist: f32,
    penetration_power: f32,
    max_penetrations: u32,
    world_boxes: &[StaticColliderBox],
    hitboxes: &[HitboxCapsule],
    ignore_owner: Option<u32>,
) -> PenetratingRayResult {
    let mut world_all: Vec<WorldHit> = Vec::new();
    for b in world_boxes {
        if let Some((te, tx, n)) = ray_intersect_aabb_slab(ray, b.aabb, max_dist) {
            world_all.push(WorldHit {
                t_enter: te,
                t_exit: tx,
                point: ray.origin + ray.direction * te,
                normal: n,
                thickness: (tx - te).max(0.01),
                penetration_resistance: b.penetration_resistance,
                surface_kind: b.surface_kind,
            });
        }
    }
    world_all.sort_by(|a, b| a.t_enter.total_cmp(&b.t_enter));

    let mut actor_all: Vec<(f32, Vec3, HitboxCapsule)> = Vec::new();
    for &hb in hitboxes {
        if ignore_owner == Some(hb.owner_id) {
            continue;
        }
        if let Some((t, n)) = ray_intersect_capsule(ray, hb, max_dist) {
            actor_all.push((t, n, hb));
        }
    }
    actor_all.sort_by(|a, b| a.0.total_cmp(&b.0));

    let mut result = PenetratingRayResult::default();
    let mut remaining_damage = 1.0f32;
    let mut pens = 0u32;
    let mut wi = 0usize;
    let mut ai = 0usize;
    let mut hit_owners: Vec<u32> = Vec::new();

    while wi < world_all.len() || ai < actor_all.len() {
        let wt = world_all.get(wi).map(|h| h.t_enter).unwrap_or(f32::INFINITY);
        let at = actor_all.get(ai).map(|h| h.0).unwrap_or(f32::INFINITY);

        if at <= wt {
            let (t, n, hb) = actor_all[ai];
            ai += 1;
            if !hit_owners.contains(&hb.owner_id) {
                hit_owners.push(hb.owner_id);
                result.actor_hits.push(ActorHit {
                    t,
                    point: ray.origin + ray.direction * t,
                    normal: n,
                    owner_id: hb.owner_id,
                    zone: hb.zone,
                    damage_scale: remaining_damage,
                    wallbang: pens > 0,
                });
            }
        } else {
            let wh = world_all[wi];
            wi += 1;
            result.world_hits.push(wh);
            let cost = wh.thickness * wh.penetration_resistance;
            if pens >= max_penetrations || cost >= penetration_power * remaining_damage {
                break;
            }
            remaining_damage *= (1.0 - cost / penetration_power.max(0.01)).clamp(0.15, 0.92);
            pens += 1;
        }
    }

    result
}
