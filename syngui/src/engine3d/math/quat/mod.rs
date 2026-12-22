use super::mat::{DMat3, Mat3};
use super::vec::{DVec3, Vec3};
use std::ops::Mul;

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub struct Quat {
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub w: f32,
}

impl Default for Quat {
    fn default() -> Self {
        Self::IDENTITY
    }
}

impl Quat {
    pub const IDENTITY: Self = Self {
        x: 0.0,
        y: 0.0,
        z: 0.0,
        w: 1.0,
    };

    #[inline]
    pub const fn from_xyzw(x: f32, y: f32, z: f32, w: f32) -> Self {
        Self { x, y, z, w }
    }

    #[inline]
    pub fn from_axis_angle(axis: Vec3, angle: f32) -> Self {
        let (s, c) = (0.5 * angle).sin_cos();
        let a = axis.normalize();
        Self::from_xyzw(a.x * s, a.y * s, a.z * s, c)
    }

    #[inline]
    pub fn from_euler_yxz(yaw: f32, pitch: f32, roll: f32) -> Self {
        let qy = Self::from_axis_angle(Vec3::Y, yaw);
        let qx = Self::from_axis_angle(Vec3::X, pitch);
        let qz = Self::from_axis_angle(Vec3::Z, roll);
        qy * qx * qz
    }

    #[inline]
    pub fn from_mat3(m: &Mat3) -> Self {
        let c = m.cols;
        let trace = c[0][0] + c[1][1] + c[2][2];
        let q = if trace > 0.0 {
            let s = (trace + 1.0).sqrt() * 2.0;
            Self::from_xyzw(
                (c[1][2] - c[2][1]) / s,
                (c[2][0] - c[0][2]) / s,
                (c[0][1] - c[1][0]) / s,
                0.25 * s,
            )
        } else if c[0][0] > c[1][1] && c[0][0] > c[2][2] {
            let s = (1.0 + c[0][0] - c[1][1] - c[2][2]).sqrt() * 2.0;
            Self::from_xyzw(
                0.25 * s,
                (c[1][0] + c[0][1]) / s,
                (c[2][0] + c[0][2]) / s,
                (c[1][2] - c[2][1]) / s,
            )
        } else if c[1][1] > c[2][2] {
            let s = (1.0 + c[1][1] - c[0][0] - c[2][2]).sqrt() * 2.0;
            Self::from_xyzw(
                (c[1][0] + c[0][1]) / s,
                0.25 * s,
                (c[2][1] + c[1][2]) / s,
                (c[2][0] - c[0][2]) / s,
            )
        } else {
            let s = (1.0 + c[2][2] - c[0][0] - c[1][1]).sqrt() * 2.0;
            Self::from_xyzw(
                (c[2][0] + c[0][2]) / s,
                (c[2][1] + c[1][2]) / s,
                0.25 * s,
                (c[0][1] - c[1][0]) / s,
            )
        };
        q.normalize()
    }

    #[inline]
    pub fn dot(self, r: Self) -> f32 {
        self.x * r.x + self.y * r.y + self.z * r.z + self.w * r.w
    }

    #[inline]
    pub fn normalize(self) -> Self {
        let len = self.dot(self).sqrt();
        if len > 1e-12 {
            let inv = 1.0 / len;
            Self::from_xyzw(self.x * inv, self.y * inv, self.z * inv, self.w * inv)
        } else {
            Self::IDENTITY
        }
    }

    #[inline]
    pub fn conjugate(self) -> Self {
        Self::from_xyzw(-self.x, -self.y, -self.z, self.w)
    }

    #[inline]
    pub fn rotate_vec3(self, v: Vec3) -> Vec3 {
        let u = Vec3::new(self.x, self.y, self.z);
        let t = u.cross(v) * 2.0;
        v + t * self.w + u.cross(t)
    }

    #[inline]
    pub fn slerp(self, mut end: Self, t: f32) -> Self {
        let mut dot = self.dot(end);
        if dot < 0.0 {
            end = Self::from_xyzw(-end.x, -end.y, -end.z, -end.w);
            dot = -dot;
        }
        if dot > 0.9995 {
            return Self::from_xyzw(
                self.x + (end.x - self.x) * t,
                self.y + (end.y - self.y) * t,
                self.z + (end.z - self.z) * t,
                self.w + (end.w - self.w) * t,
            )
            .normalize();
        }
        let theta = dot.clamp(-1.0, 1.0).acos();
        let sin_theta = theta.sin();
        let s0 = ((1.0 - t) * theta).sin() / sin_theta;
        let s1 = (t * theta).sin() / sin_theta;
        Self::from_xyzw(
            self.x * s0 + end.x * s1,
            self.y * s0 + end.y * s1,
            self.z * s0 + end.z * s1,
            self.w * s0 + end.w * s1,
        )
    }

    #[inline]
    pub fn as_dquat(self) -> DQuat {
        DQuat::from_xyzw(self.x as f64, self.y as f64, self.z as f64, self.w as f64)
    }
}

impl Mul<Quat> for Quat {
    type Output = Self;
    #[inline]
    fn mul(self, r: Self) -> Self {
        Self::from_xyzw(
            self.w * r.x + self.x * r.w + self.y * r.z - self.z * r.y,
            self.w * r.y - self.x * r.z + self.y * r.w + self.z * r.x,
            self.w * r.z + self.x * r.y - self.y * r.x + self.z * r.w,
            self.w * r.w - self.x * r.x - self.y * r.y - self.z * r.z,
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DQuat {
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub w: f64,
}

impl Default for DQuat {
    fn default() -> Self {
        Self::IDENTITY
    }
}

impl DQuat {
    pub const IDENTITY: Self = Self {
        x: 0.0,
        y: 0.0,
        z: 0.0,
        w: 1.0,
    };

    #[inline]
    pub const fn from_xyzw(x: f64, y: f64, z: f64, w: f64) -> Self {
        Self { x, y, z, w }
    }

    #[inline]
    pub fn from_axis_angle(axis: DVec3, angle: f64) -> Self {
        let (s, c) = (0.5 * angle).sin_cos();
        let a = axis.normalize();
        Self::from_xyzw(a.x * s, a.y * s, a.z * s, c)
    }

    #[inline]
    pub fn from_scaled_axis(v: DVec3) -> Self {
        let angle = v.length();
        if angle < 1e-12 {
            let h = v * 0.5;
            Self::from_xyzw(h.x, h.y, h.z, 1.0).normalize()
        } else {
            Self::from_axis_angle(v / angle, angle)
        }
    }

    #[inline]
    pub fn from_mat3(m: &DMat3) -> Self {
        let c = m.cols;
        let trace = c[0][0] + c[1][1] + c[2][2];
        let q = if trace > 0.0 {
            let s = (trace + 1.0).sqrt() * 2.0;
            Self::from_xyzw(
                (c[1][2] - c[2][1]) / s,
                (c[2][0] - c[0][2]) / s,
                (c[0][1] - c[1][0]) / s,
                0.25 * s,
            )
        } else if c[0][0] > c[1][1] && c[0][0] > c[2][2] {
            let s = (1.0 + c[0][0] - c[1][1] - c[2][2]).sqrt() * 2.0;
            Self::from_xyzw(
                0.25 * s,
                (c[1][0] + c[0][1]) / s,
                (c[2][0] + c[0][2]) / s,
                (c[1][2] - c[2][1]) / s,
            )
        } else if c[1][1] > c[2][2] {
            let s = (1.0 + c[1][1] - c[0][0] - c[2][2]).sqrt() * 2.0;
            Self::from_xyzw(
                (c[1][0] + c[0][1]) / s,
                0.25 * s,
                (c[2][1] + c[1][2]) / s,
                (c[2][0] - c[0][2]) / s,
            )
        } else {
            let s = (1.0 + c[2][2] - c[0][0] - c[1][1]).sqrt() * 2.0;
            Self::from_xyzw(
                (c[2][0] + c[0][2]) / s,
                (c[2][1] + c[1][2]) / s,
                0.25 * s,
                (c[0][1] - c[1][0]) / s,
            )
        };
        q.normalize()
    }

    #[inline]
    pub fn dot(self, r: Self) -> f64 {
        self.x * r.x + self.y * r.y + self.z * r.z + self.w * r.w
    }

    #[inline]
    pub fn normalize(self) -> Self {
        let len = self.dot(self).sqrt();
        if len > 1e-15 {
            let inv = 1.0 / len;
            Self::from_xyzw(self.x * inv, self.y * inv, self.z * inv, self.w * inv)
        } else {
            Self::IDENTITY
        }
    }

    #[inline]
    pub fn conjugate(self) -> Self {
        Self::from_xyzw(-self.x, -self.y, -self.z, self.w)
    }

    #[inline]
    pub fn rotate_vec3(self, v: DVec3) -> DVec3 {
        let u = DVec3::new(self.x, self.y, self.z);
        let t = u.cross(v) * 2.0;
        v + t * self.w + u.cross(t)
    }

    #[inline]
    pub fn integrate_angular_velocity(self, omega: DVec3, dt: f64) -> Self {
        let dq = Self::from_scaled_axis(omega * dt);
        (dq * self).normalize()
    }

    #[inline]
    pub fn slerp(self, mut end: Self, t: f64) -> Self {
        let mut dot = self.dot(end);
        if dot < 0.0 {
            end = Self::from_xyzw(-end.x, -end.y, -end.z, -end.w);
            dot = -dot;
        }
        if dot > 0.999995 {
            return Self::from_xyzw(
                self.x + (end.x - self.x) * t,
                self.y + (end.y - self.y) * t,
                self.z + (end.z - self.z) * t,
                self.w + (end.w - self.w) * t,
            )
            .normalize();
        }
        let theta = dot.clamp(-1.0, 1.0).acos();
        let sin_theta = theta.sin();
        let s0 = ((1.0 - t) * theta).sin() / sin_theta;
        let s1 = (t * theta).sin() / sin_theta;
        Self::from_xyzw(
            self.x * s0 + end.x * s1,
            self.y * s0 + end.y * s1,
            self.z * s0 + end.z * s1,
            self.w * s0 + end.w * s1,
        )
    }

    #[inline]
    pub fn as_quat(self) -> Quat {
        Quat::from_xyzw(self.x as f32, self.y as f32, self.z as f32, self.w as f32)
    }
}

impl Mul<DQuat> for DQuat {
    type Output = Self;
    #[inline]
    fn mul(self, r: Self) -> Self {
        Self::from_xyzw(
            self.w * r.x + self.x * r.w + self.y * r.z - self.z * r.y,
            self.w * r.y - self.x * r.z + self.y * r.w + self.z * r.x,
            self.w * r.z + self.x * r.y - self.y * r.x + self.z * r.w,
            self.w * r.w - self.x * r.x - self.y * r.y - self.z * r.z,
        )
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub struct DualQuat {
    pub real: Quat,
    pub dual: Quat,
}

impl DualQuat {
    pub const IDENTITY: Self = Self {
        real: Quat::IDENTITY,
        dual: Quat::from_xyzw(0.0, 0.0, 0.0, 0.0),
    };

    #[inline]
    pub fn from_rotation_translation(rot: Quat, t: Vec3) -> Self {
        let r = rot.normalize();
        let tq = Quat::from_xyzw(t.x, t.y, t.z, 0.0);
        let prod = tq * r;
        let dual = Quat::from_xyzw(0.5 * prod.x, 0.5 * prod.y, 0.5 * prod.z, 0.5 * prod.w);
        Self { real: r, dual }
    }

    #[inline]
    pub fn transform_point(self, p: Vec3) -> Vec3 {
        let r = self.real;
        let d = self.dual;
        let trans = Vec3::new(
            2.0 * (-d.w * r.x + d.x * r.w - d.y * r.z + d.z * r.y),
            2.0 * (-d.w * r.y + d.x * r.z + d.y * r.w - d.z * r.x),
            2.0 * (-d.w * r.z - d.x * r.y + d.y * r.x + d.z * r.w),
        );
        r.rotate_vec3(p) + trans
    }
}
