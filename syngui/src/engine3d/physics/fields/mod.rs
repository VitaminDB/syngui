use crate::engine3d::math::DVec3;
use crate::engine3d::physics::rigid::{ColliderShape, RigidBody};

pub const GRAVITY_STANDARD: f64 = 9.80665;
pub const GRAVITATIONAL_CONSTANT: f64 = 6.67430e-11;

#[derive(Clone, Copy, Debug)]
pub enum GravityMode {
    Uniform(DVec3),
    UniversalNBody { softening: f64 },
    None,
}

impl Default for GravityMode {
    fn default() -> Self {
        Self::Uniform(DVec3::new(0.0, -GRAVITY_STANDARD, 0.0))
    }
}

#[derive(Clone, Copy, Debug)]
pub struct AerodynamicsConfig {
    pub enabled: bool,
    pub air_density: f64,
    pub wind_velocity: DVec3,
    pub magnus_coeff: f64,
}

impl Default for AerodynamicsConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            air_density: 1.225,
            wind_velocity: DVec3::ZERO,
            magnus_coeff: 0.25,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct BuoyancyFluid {
    pub surface_y: f64,
    pub fluid_density: f64,
    pub linear_drag: f64,
    pub angular_drag: f64,
}

#[derive(Clone, Copy, Debug)]
pub enum ForceField {
    WindZone {
        origin: DVec3,
        radius: f64,
        velocity: DVec3,
    },
    Attractor {
        origin: DVec3,
        strength: f64,
        softening: f64,
    },
    Buoyancy(BuoyancyFluid),
}

pub fn apply_gravity(bodies: &mut [RigidBody], mode: GravityMode) {
    match mode {
        GravityMode::None => {}
        GravityMode::Uniform(g) => {
            for b in bodies.iter_mut() {
                if b.inv_mass > 0.0 && !b.sleeping {
                    b.force += g * b.mass;
                }
            }
        }
        GravityMode::UniversalNBody { softening } => {
            let n = bodies.len();
            let s2 = softening * softening;
            for i in 0..n {
                for j in (i + 1)..n {
                    let mi = bodies[i].mass;
                    let mj = bodies[j].mass;
                    if mi <= 0.0 || mj <= 0.0 {
                        continue;
                    }
                    let d = bodies[j].position - bodies[i].position;
                    let r2 = d.length_sq() + s2;
                    let inv_r3 = 1.0 / (r2 * r2.sqrt());
                    let f = d * (GRAVITATIONAL_CONSTANT * mi * mj * inv_r3);
                    if bodies[i].inv_mass > 0.0 {
                        bodies[i].force += f;
                    }
                    if bodies[j].inv_mass > 0.0 {
                        bodies[j].force -= f;
                    }
                }
            }
        }
    }
}

pub fn apply_aerodynamics(bodies: &mut [RigidBody], aero: AerodynamicsConfig) {
    if !aero.enabled || aero.air_density <= 0.0 {
        return;
    }
    for b in bodies.iter_mut() {
        if b.inv_mass <= 0.0 || b.sleeping {
            continue;
        }
        let v_rel = b.linear_velocity - aero.wind_velocity;
        let speed = v_rel.length();
        if speed > 1e-6 {
            let dir_local = b.rotation.conjugate().rotate_vec3(v_rel / speed);
            let area = b.shape.cross_section_area(dir_local);
            let drag_mag = 0.5 * aero.air_density * speed * speed * b.drag_coeff * area;
            b.force -= (v_rel / speed) * drag_mag;

            if aero.magnus_coeff > 0.0 && b.angular_velocity.length_sq() > 1e-8 {
                let radius = (area / std::f64::consts::PI).sqrt();
                let magnus = b.angular_velocity.cross(v_rel)
                    * (0.5 * aero.air_density * aero.magnus_coeff * area * radius);
                b.force += magnus;
            }
        }
    }
}

pub fn apply_force_fields(bodies: &mut [RigidBody], fields: &[ForceField], g_mag: f64) {
    for field in fields {
        match *field {
            ForceField::Buoyancy(fl) => {
                for b in bodies.iter_mut() {
                    if b.inv_mass <= 0.0 || b.sleeping {
                        continue;
                    }
                    let sub_vol = submerged_volume(b, fl.surface_y);
                    if sub_vol > 0.0 {
                        let f_buoy = DVec3::new(0.0, fl.fluid_density * sub_vol * g_mag, 0.0);
                        b.force += f_buoy;
                        let frac = (sub_vol / b.shape.volume().max(1e-12)).clamp(0.0, 1.0);
                        b.force -= b.linear_velocity * (fl.linear_drag * frac * b.mass);
                        b.torque -= b.angular_velocity * (fl.angular_drag * frac * b.mass);
                    }
                }
            }
            ForceField::WindZone {
                origin,
                radius,
                velocity,
            } => {
                let r2 = radius * radius;
                for b in bodies.iter_mut() {
                    if b.inv_mass <= 0.0 || b.sleeping {
                        continue;
                    }
                    let d2 = (b.position - origin).length_sq();
                    if d2 < r2 {
                        let falloff = 1.0 - (d2 / r2).sqrt();
                        let v_rel = velocity - b.linear_velocity;
                        let area = b.shape.cross_section_area(DVec3::X);
                        b.force += v_rel * (0.5 * 1.225 * b.drag_coeff * area * falloff * v_rel.length());
                    }
                }
            }
            ForceField::Attractor {
                origin,
                strength,
                softening,
            } => {
                let s2 = softening * softening;
                for b in bodies.iter_mut() {
                    if b.inv_mass <= 0.0 || b.sleeping {
                        continue;
                    }
                    let d = origin - b.position;
                    let r2 = d.length_sq() + s2;
                    b.force += d * (strength * b.mass / (r2 * r2.sqrt()));
                }
            }
        }
    }
}

fn submerged_volume(b: &RigidBody, surface_y: f64) -> f64 {
    use std::f64::consts::PI;
    match &b.shape {
        ColliderShape::Sphere { radius: r } => {
            let h = (surface_y - (b.position.y - *r)).clamp(0.0, 2.0 * *r);
            PI * h * h * (*r - h / 3.0)
        }
        _ => {
            let aabb = b.shape.world_aabb(b.position, b.rotation);
            let h_tot = (aabb.max.y - aabb.min.y).max(1e-9);
            let sub_h = (surface_y - aabb.min.y).clamp(0.0, h_tot);
            b.shape.volume() * (sub_h / h_tot)
        }
    }
}
