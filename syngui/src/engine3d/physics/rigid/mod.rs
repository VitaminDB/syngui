use crate::engine3d::geometry::ConvexHull3D;
use crate::engine3d::materials::PhysicalMaterial;
use crate::engine3d::math::{mesh_mass_properties, DAabb, DMat3, DQuat, DVec3};
use crate::engine3d::scene::EntityId;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct BodyHandle(pub usize);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BodyType {
    Static,
    Kinematic,
    Dynamic,
}

#[derive(Clone, Debug)]
pub enum ColliderShape {
    Sphere { radius: f64 },
    Box { half_extents: DVec3 },
    Capsule { radius: f64, half_height: f64 },
    Cylinder { radius: f64, half_height: f64 },
    Plane { normal: DVec3, offset: f64 },
    ConvexHull(ConvexHull3D),
}

impl ColliderShape {
    pub fn volume(&self) -> f64 {
        use std::f64::consts::PI;
        match self {
            Self::Sphere { radius: r } => (4.0 / 3.0) * PI * r * r * r,
            Self::Box { half_extents: h } => 8.0 * h.x * h.y * h.z,
            Self::Capsule {
                radius: r,
                half_height: hh,
            } => PI * r * r * (2.0 * hh + (4.0 / 3.0) * r),
            Self::Cylinder {
                radius: r,
                half_height: hh,
            } => PI * r * r * 2.0 * hh,
            Self::Plane { .. } => 0.0,
            Self::ConvexHull(hull) => mesh_mass_properties(&hull.vertices, &hull.faces, 1.0).volume,
        }
    }

    pub fn cross_section_area(&self, dir_local: DVec3) -> f64 {
        use std::f64::consts::PI;
        let d = dir_local.abs();
        match self {
            Self::Sphere { radius: r } => PI * r * r,
            Self::Box { half_extents: h } => {
                4.0 * (d.x * h.y * h.z + d.y * h.x * h.z + d.z * h.x * h.y)
            }
            Self::Capsule {
                radius: r,
                half_height: hh,
            } => PI * r * r + 4.0 * r * hh * (1.0 - d.y * d.y).max(0.0).sqrt(),
            Self::Cylinder {
                radius: r,
                half_height: hh,
            } => PI * r * r * d.y + 4.0 * r * hh * (1.0 - d.y * d.y).max(0.0).sqrt(),
            Self::Plane { .. } => 0.0,
            Self::ConvexHull(hull) => {
                let mut b = DAabb::EMPTY;
                for &v in &hull.vertices {
                    b.grow_point(v);
                }
                let e = (b.max - b.min) * 0.5;
                4.0 * (d.x * e.y * e.z + d.y * e.x * e.z + d.z * e.x * e.y)
            }
        }
    }

    pub fn inertia_tensor(&self, mass: f64, density: f64) -> DMat3 {
        if mass <= 1e-12 {
            return DMat3::IDENTITY;
        }
        match self {
            Self::Sphere { radius: r } => {
                let i = 0.4 * mass * r * r;
                DMat3::from_diagonal(DVec3::splat(i))
            }
            Self::Box { half_extents: h } => {
                let wx = 2.0 * h.x;
                let wy = 2.0 * h.y;
                let wz = 2.0 * h.z;
                let ix = (mass / 12.0) * (wy * wy + wz * wz);
                let iy = (mass / 12.0) * (wx * wx + wz * wz);
                let iz = (mass / 12.0) * (wx * wx + wy * wy);
                DMat3::from_diagonal(DVec3::new(ix, iy, iz))
            }
            Self::Cylinder {
                radius: r,
                half_height: hh,
            } => {
                let h = 2.0 * hh;
                let iy = 0.5 * mass * r * r;
                let ixz = (mass / 12.0) * (3.0 * r * r + h * h);
                DMat3::from_diagonal(DVec3::new(ixz, iy, ixz))
            }
            Self::Capsule {
                radius: r,
                half_height: hh,
            } => {
                let h = 2.0 * hh;
                let v_cyl = std::f64::consts::PI * r * r * h;
                let v_sph = (4.0 / 3.0) * std::f64::consts::PI * r * r * r;
                let v_tot = (v_cyl + v_sph).max(1e-12);
                let m_cyl = mass * (v_cyl / v_tot);
                let m_sph = mass * (v_sph / v_tot);
                let iy = 0.5 * m_cyl * r * r + 0.4 * m_sph * r * r;
                let ixz = m_cyl * (h * h / 12.0 + r * r / 4.0)
                    + m_sph * (0.4 * r * r + hh * hh + 0.75 * r * hh);
                DMat3::from_diagonal(DVec3::new(ixz, iy, ixz))
            }
            Self::Plane { .. } => DMat3::IDENTITY,
            Self::ConvexHull(hull) => {
                mesh_mass_properties(&hull.vertices, &hull.faces, density).inertia_tensor
            }
        }
    }

    pub fn support_local(&self, dir: DVec3) -> DVec3 {
        let d = dir.normalize_or(DVec3::X);
        match self {
            Self::Sphere { radius: r } => d * *r,
            Self::Box { half_extents: h } => DVec3::new(
                if d.x >= 0.0 { h.x } else { -h.x },
                if d.y >= 0.0 { h.y } else { -h.y },
                if d.z >= 0.0 { h.z } else { -h.z },
            ),
            Self::Capsule {
                radius: r,
                half_height: hh,
            } => {
                let cy = if d.y >= 0.0 { *hh } else { -*hh };
                DVec3::new(0.0, cy, 0.0) + d * *r
            }
            Self::Cylinder {
                radius: r,
                half_height: hh,
            } => {
                let rad_len = (d.x * d.x + d.z * d.z).sqrt();
                let (rx, rz) = if rad_len > 1e-12 {
                    (d.x / rad_len * *r, d.z / rad_len * *r)
                } else {
                    (0.0, 0.0)
                };
                let cy = if d.y >= 0.0 { *hh } else { -*hh };
                DVec3::new(rx, cy, rz)
            }
            Self::Plane { .. } => DVec3::ZERO,
            Self::ConvexHull(hull) => hull.support(d),
        }
    }

    pub fn world_aabb(&self, pos: DVec3, rot: DQuat) -> DAabb {
        match self {
            Self::Sphere { radius: r } => {
                let ext = DVec3::splat(*r);
                DAabb::new(pos - ext, pos + ext)
            }
            Self::Box { half_extents: h } => {
                let r = DMat3::from_quat(rot);
                let ex = r.col(0).x.abs() * h.x + r.col(1).x.abs() * h.y + r.col(2).x.abs() * h.z;
                let ey = r.col(0).y.abs() * h.x + r.col(1).y.abs() * h.y + r.col(2).y.abs() * h.z;
                let ez = r.col(0).z.abs() * h.x + r.col(1).z.abs() * h.y + r.col(2).z.abs() * h.z;
                let ext = DVec3::new(ex, ey, ez);
                DAabb::new(pos - ext, pos + ext)
            }
            Self::Capsule {
                radius: r,
                half_height: hh,
            } => {
                let axis = rot.rotate_vec3(DVec3::new(0.0, *hh, 0.0));
                let a = pos + axis;
                let b = pos - axis;
                let ext = DVec3::splat(*r);
                DAabb::new(a.min(b) - ext, a.max(b) + ext)
            }
            Self::Cylinder {
                radius: r,
                half_height: hh,
            } => {
                let axis = rot.rotate_vec3(DVec3::Y);
                let ex = (1.0 - axis.x * axis.x).max(0.0).sqrt() * *r + axis.x.abs() * *hh;
                let ey = (1.0 - axis.y * axis.y).max(0.0).sqrt() * *r + axis.y.abs() * *hh;
                let ez = (1.0 - axis.z * axis.z).max(0.0).sqrt() * *r + axis.z.abs() * *hh;
                let ext = DVec3::new(ex, ey, ez);
                DAabb::new(pos - ext, pos + ext)
            }
            Self::Plane { .. } => DAabb::new(DVec3::splat(-1e6), DVec3::splat(1e6)),
            Self::ConvexHull(hull) => {
                let mut b = DAabb::EMPTY;
                for &v in &hull.vertices {
                    b.grow_point(pos + rot.rotate_vec3(v));
                }
                b
            }
        }
    }
}

#[derive(Clone, Debug)]
pub struct RigidBody {
    pub entity: Option<EntityId>,
    pub body_type: BodyType,
    pub shape: ColliderShape,
    pub material: PhysicalMaterial,
    pub position: DVec3,
    pub rotation: DQuat,
    pub linear_velocity: DVec3,
    pub angular_velocity: DVec3,
    pub force: DVec3,
    pub torque: DVec3,
    pub mass: f64,
    pub inv_mass: f64,
    pub local_inertia: DMat3,
    pub local_inv_inertia: DMat3,
    pub world_inv_inertia: DMat3,
    pub drag_coeff: f64,
    pub ccd_enabled: bool,
    pub sleeping: bool,
    pub sleep_timer: f64,
}

impl RigidBody {
    pub fn new(
        body_type: BodyType,
        shape: ColliderShape,
        material: PhysicalMaterial,
        position: DVec3,
        rotation: DQuat,
    ) -> Self {
        let vol = shape.volume();
        let (mass, inv_mass, local_inertia, local_inv_inertia) = match body_type {
            BodyType::Dynamic => {
                let m = (vol * material.density).max(1e-6);
                let inertia = shape.inertia_tensor(m, material.density);
                let inv_i = inertia.inverse().unwrap_or(DMat3::IDENTITY);
                (m, 1.0 / m, inertia, inv_i)
            }
            BodyType::Static | BodyType::Kinematic => (0.0, 0.0, DMat3::ZERO, DMat3::ZERO),
        };
        let mut body = Self {
            entity: None,
            body_type,
            shape,
            material,
            position,
            rotation: rotation.normalize(),
            linear_velocity: DVec3::ZERO,
            angular_velocity: DVec3::ZERO,
            force: DVec3::ZERO,
            torque: DVec3::ZERO,
            mass,
            inv_mass,
            local_inertia,
            local_inv_inertia,
            world_inv_inertia: DMat3::ZERO,
            drag_coeff: 0.47,
            ccd_enabled: true,
            sleeping: false,
            sleep_timer: 0.0,
        };
        body.update_world_inertia();
        body
    }

    pub fn set_mass_and_inertia(&mut self, mass: f64, local_inertia: DMat3) {
        if self.body_type != BodyType::Dynamic {
            return;
        }
        self.mass = mass.max(1e-9);
        self.inv_mass = 1.0 / self.mass;
        self.local_inertia = local_inertia;
        self.local_inv_inertia = local_inertia.inverse().unwrap_or(DMat3::IDENTITY);
        self.update_world_inertia();
    }

    #[inline]
    pub fn update_world_inertia(&mut self) {
        if self.inv_mass <= 0.0 {
            self.world_inv_inertia = DMat3::ZERO;
            return;
        }
        let r = DMat3::from_quat(self.rotation);
        self.world_inv_inertia = r * self.local_inv_inertia * r.transpose();
    }

    #[inline]
    pub fn world_inertia(&self) -> DMat3 {
        let r = DMat3::from_quat(self.rotation);
        r * self.local_inertia * r.transpose()
    }

    #[inline]
    pub fn apply_force(&mut self, f: DVec3) {
        if self.inv_mass > 0.0 {
            self.force += f;
            self.wake_up();
        }
    }

    #[inline]
    pub fn apply_force_at_point(&mut self, f: DVec3, world_point: DVec3) {
        if self.inv_mass > 0.0 {
            self.force += f;
            self.torque += (world_point - self.position).cross(f);
            self.wake_up();
        }
    }

    #[inline]
    pub fn apply_torque(&mut self, tau: DVec3) {
        if self.inv_mass > 0.0 {
            self.torque += tau;
            self.wake_up();
        }
    }

    #[inline]
    pub fn apply_impulse_at_point(&mut self, j: DVec3, r: DVec3) {
        if self.inv_mass > 0.0 {
            self.linear_velocity += j * self.inv_mass;
            self.angular_velocity += self.world_inv_inertia * r.cross(j);
        }
    }

    #[inline]
    pub fn velocity_at_offset(&self, r: DVec3) -> DVec3 {
        self.linear_velocity + self.angular_velocity.cross(r)
    }

    #[inline]
    pub fn wake_up(&mut self) {
        self.sleeping = false;
        self.sleep_timer = 0.0;
    }

    pub fn integrate_rotation_rk4(&mut self, dt: f64) {
        if self.inv_mass <= 0.0 || self.sleeping {
            return;
        }
        let ib = self.local_inertia;
        let ib_inv = self.local_inv_inertia;
        let q0 = self.rotation;
        let w0 = q0.conjugate().rotate_vec3(self.angular_velocity);
        let dw_fn = |w: DVec3| -> DVec3 { -(ib_inv * w.cross(ib * w)) };

        let k1 = dw_fn(w0);
        let k2 = dw_fn(w0 + k1 * (0.5 * dt));
        let k3 = dw_fn(w0 + k2 * (0.5 * dt));
        let k4 = dw_fn(w0 + k3 * dt);
        let w1 = w0 + (k1 + k2 * 2.0 + k3 * 2.0 + k4) * (dt / 6.0);

        let w_mid = (w0 + w1) * 0.5;
        let dq_local = DQuat::from_scaled_axis(w_mid * dt);
        self.rotation = (q0 * dq_local).normalize();
        self.angular_velocity = self.rotation.rotate_vec3(w1);
        self.update_world_inertia();
    }

    pub fn kinetic_energy(&self) -> f64 {
        if self.inv_mass <= 0.0 {
            return 0.0;
        }
        let lin = 0.5 * self.mass * self.linear_velocity.length_sq();
        let iw = self.world_inertia() * self.angular_velocity;
        let rot = 0.5 * self.angular_velocity.dot(iw);
        lin + rot
    }

    pub fn linear_momentum(&self) -> DVec3 {
        self.linear_velocity * self.mass
    }

    pub fn angular_momentum_about_origin(&self) -> DVec3 {
        if self.inv_mass <= 0.0 {
            return DVec3::ZERO;
        }
        self.position.cross(self.linear_momentum()) + self.world_inertia() * self.angular_velocity
    }
}
