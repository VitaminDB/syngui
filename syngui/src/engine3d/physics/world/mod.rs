use crate::engine3d::math::DVec3;
use crate::engine3d::physics::collision::{broadphase_pairs, collide_bodies, compute_ccd_toi, ContactManifold};
use crate::engine3d::physics::fields::{
    apply_aerodynamics, apply_force_fields, apply_gravity, AerodynamicsConfig, ForceField,
    GravityMode, GRAVITY_STANDARD,
};
use crate::engine3d::physics::joints::Joint3D;
use crate::engine3d::physics::rigid::{BodyHandle, RigidBody};
use crate::engine3d::physics::solver::{solve_positions, solve_velocities};
use crate::engine3d::scene::{Scene3D, Transform3D};

#[derive(Clone, Copy, Debug)]
pub struct PhysicsConfig {
    pub fixed_dt: f64,
    pub substeps: u32,
    pub velocity_iterations: u32,
    pub position_iterations: u32,
    pub gravity: GravityMode,
    pub aerodynamics: AerodynamicsConfig,
    pub sleep_linear_threshold: f64,
    pub sleep_angular_threshold: f64,
    pub sleep_time: f64,
    pub enable_sleeping: bool,
}

impl Default for PhysicsConfig {
    fn default() -> Self {
        Self {
            fixed_dt: 1.0 / 60.0,
            substeps: 4,
            velocity_iterations: 10,
            position_iterations: 4,
            gravity: GravityMode::default(),
            aerodynamics: AerodynamicsConfig::default(),
            sleep_linear_threshold: 0.02,
            sleep_angular_threshold: 0.02,
            sleep_time: 0.6,
            enable_sleeping: true,
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct PhysicsStats {
    pub sim_time: f64,
    pub step_count: u64,
    pub contact_count: usize,
    pub total_kinetic_energy: f64,
    pub total_potential_energy: f64,
    pub total_linear_momentum: DVec3,
    pub total_angular_momentum: DVec3,
}

pub struct PhysicsWorld {
    pub config: PhysicsConfig,
    pub bodies: Vec<RigidBody>,
    pub joints: Vec<Joint3D>,
    pub force_fields: Vec<ForceField>,
    pub last_manifolds: Vec<ContactManifold>,
    pub stats: PhysicsStats,
    accumulator: f64,
}

impl PhysicsWorld {
    pub fn new(config: PhysicsConfig) -> Self {
        Self {
            config,
            bodies: Vec::new(),
            joints: Vec::new(),
            force_fields: Vec::new(),
            last_manifolds: Vec::new(),
            stats: PhysicsStats::default(),
            accumulator: 0.0,
        }
    }

    pub fn add_body(&mut self, body: RigidBody) -> BodyHandle {
        let h = BodyHandle(self.bodies.len());
        self.bodies.push(body);
        h
    }

    pub fn add_joint(&mut self, joint: Joint3D) -> usize {
        let id = self.joints.len();
        self.joints.push(joint);
        id
    }

    pub fn add_force_field(&mut self, field: ForceField) {
        self.force_fields.push(field);
    }

    pub fn body(&self, h: BodyHandle) -> &RigidBody {
        &self.bodies[h.0]
    }

    pub fn body_mut(&mut self, h: BodyHandle) -> &mut RigidBody {
        &mut self.bodies[h.0]
    }

    pub fn step_frame(&mut self, frame_dt: f64) {
        self.accumulator += frame_dt.clamp(0.0, 0.1);
        let fixed = self.config.fixed_dt.max(1e-5);
        let mut steps = 0;
        while self.accumulator >= fixed && steps < 4 {
            self.step(fixed);
            self.accumulator -= fixed;
            steps += 1;
        }
    }

    pub fn step(&mut self, dt: f64) {
        let sub = self.config.substeps.max(1);
        let sub_dt = dt / sub as f64;
        let g_mag = match self.config.gravity {
            GravityMode::Uniform(g) => g.length(),
            _ => GRAVITY_STANDARD,
        };

        for _ in 0..sub {
            apply_gravity(&mut self.bodies, self.config.gravity);
            apply_aerodynamics(&mut self.bodies, self.config.aerodynamics);
            apply_force_fields(&mut self.bodies, &self.force_fields, g_mag);

            for j in &mut self.joints {
                j.apply_forces(&mut self.bodies);
            }

            for b in &mut self.bodies {
                if b.inv_mass <= 0.0 || b.sleeping {
                    b.force = DVec3::ZERO;
                    b.torque = DVec3::ZERO;
                    continue;
                }
                b.linear_velocity += b.force * (b.inv_mass * sub_dt);
                b.angular_velocity += b.world_inv_inertia * (b.torque * sub_dt);

                let lin_damp = (1.0 - b.material.linear_damping * sub_dt).clamp(0.0, 1.0);
                let ang_damp = (1.0 - b.material.angular_damping * sub_dt).clamp(0.0, 1.0);
                b.linear_velocity *= lin_damp;
                b.angular_velocity *= ang_damp;

                b.force = DVec3::ZERO;
                b.torque = DVec3::ZERO;
            }

            let pairs = broadphase_pairs(&self.bodies, sub_dt, 0.02);
            let mut min_toi = vec![1.0f64; self.bodies.len()];
            for &(ia, ib) in &pairs {
                if let Some(toi) = compute_ccd_toi(&self.bodies[ia], &self.bodies[ib], sub_dt) {
                    min_toi[ia] = min_toi[ia].min(toi);
                }
                if let Some(toi) = compute_ccd_toi(&self.bodies[ib], &self.bodies[ia], sub_dt) {
                    min_toi[ib] = min_toi[ib].min(toi);
                }
            }

            for (i, b) in self.bodies.iter_mut().enumerate() {
                if b.inv_mass <= 0.0 || b.sleeping {
                    continue;
                }
                let move_dt = sub_dt * min_toi[i].clamp(0.02, 1.0);
                b.position += b.linear_velocity * move_dt;
                b.integrate_rotation_rk4(move_dt);
            }

            let mut manifolds = Vec::new();
            for &(ia, ib) in &pairs {
                if let Some(m) = collide_bodies(&self.bodies[ia], &self.bodies[ib], ia, ib) {
                    if self.bodies[ia].inv_mass > 0.0 && !self.bodies[ib].sleeping {
                        self.bodies[ia].wake_up();
                    }
                    if self.bodies[ib].inv_mass > 0.0 && !self.bodies[ia].sleeping {
                        self.bodies[ib].wake_up();
                    }
                    manifolds.push(m);
                }
            }

            solve_velocities(
                &mut self.bodies,
                &mut manifolds,
                &mut self.joints,
                sub_dt,
                self.config.velocity_iterations,
            );
            solve_positions(
                &mut self.bodies,
                &manifolds,
                &self.joints,
                self.config.position_iterations,
            );

            for b in &mut self.bodies {
                if b.inv_mass > 0.0 {
                    b.update_world_inertia();
                }
            }

            if self.config.enable_sleeping {
                let lin_th2 = self.config.sleep_linear_threshold * self.config.sleep_linear_threshold;
                let ang_th2 = self.config.sleep_angular_threshold * self.config.sleep_angular_threshold;
                for b in &mut self.bodies {
                    if b.inv_mass <= 0.0 {
                        continue;
                    }
                    if b.linear_velocity.length_sq() < lin_th2
                        && b.angular_velocity.length_sq() < ang_th2
                    {
                        b.sleep_timer += sub_dt;
                        if b.sleep_timer >= self.config.sleep_time {
                            b.sleeping = true;
                            b.linear_velocity = DVec3::ZERO;
                            b.angular_velocity = DVec3::ZERO;
                        }
                    } else {
                        b.sleep_timer = 0.0;
                    }
                }
            }

            self.last_manifolds = manifolds;
            self.stats.sim_time += sub_dt;
        }

        self.stats.step_count += 1;
        self.recompute_diagnostics();
    }

    pub fn recompute_diagnostics(&mut self) {
        let mut ke = 0.0;
        let mut pe = 0.0;
        let mut p_lin = DVec3::ZERO;
        let mut l_ang = DVec3::ZERO;
        let g_vec = match self.config.gravity {
            GravityMode::Uniform(g) => g,
            _ => DVec3::ZERO,
        };
        for b in &self.bodies {
            if b.inv_mass <= 0.0 {
                continue;
            }
            ke += b.kinetic_energy();
            pe += -b.mass * g_vec.dot(b.position);
            p_lin += b.linear_momentum();
            l_ang += b.angular_momentum_about_origin();
        }
        self.stats.contact_count = self.last_manifolds.iter().map(|m| m.points.len()).sum();
        self.stats.total_kinetic_energy = ke;
        self.stats.total_potential_energy = pe;
        self.stats.total_linear_momentum = p_lin;
        self.stats.total_angular_momentum = l_ang;
    }

    pub fn sync_to_scene(&self, scene: &mut Scene3D) {
        for b in &self.bodies {
            if let Some(eid) = b.entity {
                let prev = scene.components.locals.get(eid).copied();
                let scale = prev.map(|t| t.scale).unwrap_or(DVec3::ONE);
                let next = Transform3D {
                    position: b.position,
                    rotation: b.rotation,
                    scale,
                };
                let moved = prev.is_none_or(|p| {
                    (p.position - next.position).length_sq() > 1e-12
                        || (1.0 - p.rotation.dot(next.rotation).abs()) > 1e-12
                });
                if moved {
                    scene.set_local_transform(eid, next);
                }
            }
        }
        scene.time_sec = self.stats.sim_time;
    }
}
