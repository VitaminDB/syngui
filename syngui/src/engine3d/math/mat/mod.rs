use super::quat::{DQuat, Quat};
use super::vec::{DVec3, Vec3, Vec4};
use std::ops::{Add, Mul, Sub};

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub struct Mat3 {
    pub cols: [[f32; 3]; 3],
}

impl Mat3 {
    pub const IDENTITY: Self = Self {
        cols: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
    };
    pub const ZERO: Self = Self {
        cols: [[0.0; 3]; 3],
    };

    #[inline]
    pub fn from_cols(c0: Vec3, c1: Vec3, c2: Vec3) -> Self {
        Self {
            cols: [c0.to_array(), c1.to_array(), c2.to_array()],
        }
    }

    #[inline]
    pub fn from_diagonal(d: Vec3) -> Self {
        Self {
            cols: [[d.x, 0.0, 0.0], [0.0, d.y, 0.0], [0.0, 0.0, d.z]],
        }
    }

    #[inline]
    pub fn col(&self, i: usize) -> Vec3 {
        Vec3::from_array(self.cols[i])
    }

    #[inline]
    pub fn transpose(&self) -> Self {
        Self {
            cols: [
                [self.cols[0][0], self.cols[1][0], self.cols[2][0]],
                [self.cols[0][1], self.cols[1][1], self.cols[2][1]],
                [self.cols[0][2], self.cols[1][2], self.cols[2][2]],
            ],
        }
    }

    #[inline]
    pub fn determinant(&self) -> f32 {
        let c0 = self.col(0);
        let c1 = self.col(1);
        let c2 = self.col(2);
        c0.dot(c1.cross(c2))
    }

    #[inline]
    pub fn inverse(&self) -> Option<Self> {
        let c0 = self.col(0);
        let c1 = self.col(1);
        let c2 = self.col(2);
        let r0 = c1.cross(c2);
        let r1 = c2.cross(c0);
        let r2 = c0.cross(c1);
        let det = c0.dot(r0);
        if det.abs() < 1e-12 {
            return None;
        }
        let inv = 1.0 / det;
        Some(Self::from_cols(r0 * inv, r1 * inv, r2 * inv).transpose())
    }

    #[inline]
    pub fn from_quat(q: Quat) -> Self {
        let x2 = q.x + q.x;
        let y2 = q.y + q.y;
        let z2 = q.z + q.z;
        let xx = q.x * x2;
        let xy = q.x * y2;
        let xz = q.x * z2;
        let yy = q.y * y2;
        let yz = q.y * z2;
        let zz = q.z * z2;
        let wx = q.w * x2;
        let wy = q.w * y2;
        let wz = q.w * z2;
        Self {
            cols: [
                [1.0 - (yy + zz), xy + wz, xz - wy],
                [xy - wz, 1.0 - (xx + zz), yz + wx],
                [xz + wy, yz - wx, 1.0 - (xx + yy)],
            ],
        }
    }

    #[inline]
    pub fn mul_vec3(&self, v: Vec3) -> Vec3 {
        self.col(0) * v.x + self.col(1) * v.y + self.col(2) * v.z
    }
}

impl Mul<Mat3> for Mat3 {
    type Output = Self;
    #[inline]
    fn mul(self, r: Self) -> Self {
        Self::from_cols(
            self.mul_vec3(r.col(0)),
            self.mul_vec3(r.col(1)),
            self.mul_vec3(r.col(2)),
        )
    }
}
impl Mul<Vec3> for Mat3 {
    type Output = Vec3;
    #[inline]
    fn mul(self, v: Vec3) -> Vec3 {
        self.mul_vec3(v)
    }
}
impl Add for Mat3 {
    type Output = Self;
    #[inline]
    fn add(self, r: Self) -> Self {
        Self::from_cols(
            self.col(0) + r.col(0),
            self.col(1) + r.col(1),
            self.col(2) + r.col(2),
        )
    }
}
impl Sub for Mat3 {
    type Output = Self;
    #[inline]
    fn sub(self, r: Self) -> Self {
        Self::from_cols(
            self.col(0) - r.col(0),
            self.col(1) - r.col(1),
            self.col(2) - r.col(2),
        )
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub struct Mat4 {
    pub cols: [[f32; 4]; 4],
}

impl Mat4 {
    pub const IDENTITY: Self = Self {
        cols: [
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ],
    };

    #[inline]
    pub fn from_cols(c0: Vec4, c1: Vec4, c2: Vec4, c3: Vec4) -> Self {
        Self {
            cols: [c0.to_array(), c1.to_array(), c2.to_array(), c3.to_array()],
        }
    }

    #[inline]
    pub fn col(&self, i: usize) -> Vec4 {
        Vec4::from_array(self.cols[i])
    }

    #[inline]
    pub fn from_scale_rotation_translation(scale: Vec3, rot: Quat, translation: Vec3) -> Self {
        let r = Mat3::from_quat(rot);
        let c0 = r.col(0) * scale.x;
        let c1 = r.col(1) * scale.y;
        let c2 = r.col(2) * scale.z;
        Self::from_cols(
            c0.extend(0.0),
            c1.extend(0.0),
            c2.extend(0.0),
            translation.extend(1.0),
        )
    }

    #[inline]
    pub fn look_at_rh(eye: Vec3, target: Vec3, up: Vec3) -> Self {
        let f = (target - eye).normalize();
        let s = f.cross(up).normalize();
        let u = s.cross(f);
        Self {
            cols: [
                [s.x, u.x, -f.x, 0.0],
                [s.y, u.y, -f.y, 0.0],
                [s.z, u.z, -f.z, 0.0],
                [-s.dot(eye), -u.dot(eye), f.dot(eye), 1.0],
            ],
        }
    }

    #[inline]
    pub fn perspective_rh(fov_y_rad: f32, aspect: f32, near: f32, far: f32) -> Self {
        let f = 1.0 / (0.5 * fov_y_rad).tan();
        let nf = 1.0 / (near - far);
        Self {
            cols: [
                [f / aspect, 0.0, 0.0, 0.0],
                [0.0, f, 0.0, 0.0],
                [0.0, 0.0, far * nf, -1.0],
                [0.0, 0.0, near * far * nf, 0.0],
            ],
        }
    }

    #[inline]
    pub fn perspective_infinite_reverse_rh(fov_y_rad: f32, aspect: f32, near: f32) -> Self {
        let f = 1.0 / (0.5 * fov_y_rad).tan();
        Self {
            cols: [
                [f / aspect, 0.0, 0.0, 0.0],
                [0.0, f, 0.0, 0.0],
                [0.0, 0.0, 0.0, -1.0],
                [0.0, 0.0, near, 0.0],
            ],
        }
    }

    #[inline]
    pub fn transpose(&self) -> Self {
        let m = &self.cols;
        Self {
            cols: [
                [m[0][0], m[1][0], m[2][0], m[3][0]],
                [m[0][1], m[1][1], m[2][1], m[3][1]],
                [m[0][2], m[1][2], m[2][2], m[3][2]],
                [m[0][3], m[1][3], m[2][3], m[3][3]],
            ],
        }
    }

    #[inline]
    pub fn mul_vec4(&self, v: Vec4) -> Vec4 {
        self.col(0) * v.x + self.col(1) * v.y + self.col(2) * v.z + self.col(3) * v.w
    }

    #[inline]
    pub fn transform_point3(&self, p: Vec3) -> Vec3 {
        self.mul_vec4(p.extend(1.0)).xyz()
    }

    #[inline]
    pub fn transform_vector3(&self, v: Vec3) -> Vec3 {
        self.mul_vec4(v.extend(0.0)).xyz()
    }

    pub fn inverse(&self) -> Option<Self> {
        let c = self.cols;
        let s0 = c[0][0] * c[1][1] - c[1][0] * c[0][1];
        let s1 = c[0][0] * c[1][2] - c[1][0] * c[0][2];
        let s2 = c[0][0] * c[1][3] - c[1][0] * c[0][3];
        let s3 = c[0][1] * c[1][2] - c[1][1] * c[0][2];
        let s4 = c[0][1] * c[1][3] - c[1][1] * c[0][3];
        let s5 = c[0][2] * c[1][3] - c[1][2] * c[0][3];

        let c5 = c[2][2] * c[3][3] - c[3][2] * c[2][3];
        let c4 = c[2][1] * c[3][3] - c[3][1] * c[2][3];
        let c3 = c[2][1] * c[3][2] - c[3][1] * c[2][2];
        let c2 = c[2][0] * c[3][3] - c[3][0] * c[2][3];
        let c1 = c[2][0] * c[3][2] - c[3][0] * c[2][2];
        let c0 = c[2][0] * c[3][1] - c[3][0] * c[2][1];

        let det = s0 * c5 - s1 * c4 + s2 * c3 + s3 * c2 - s4 * c1 + s5 * c0;
        if det.abs() < 1e-14 {
            return None;
        }
        let inv = 1.0 / det;
        Some(Self {
            cols: [
                [
                    (c[1][1] * c5 - c[1][2] * c4 + c[1][3] * c3) * inv,
                    (-c[0][1] * c5 + c[0][2] * c4 - c[0][3] * c3) * inv,
                    (c[3][1] * s5 - c[3][2] * s4 + c[3][3] * s3) * inv,
                    (-c[2][1] * s5 + c[2][2] * s4 - c[2][3] * s3) * inv,
                ],
                [
                    (-c[1][0] * c5 + c[1][2] * c2 - c[1][3] * c1) * inv,
                    (c[0][0] * c5 - c[0][2] * c2 + c[0][3] * c1) * inv,
                    (-c[3][0] * s5 + c[3][2] * s2 - c[3][3] * s1) * inv,
                    (c[2][0] * s5 - c[2][2] * s2 + c[2][3] * s1) * inv,
                ],
                [
                    (c[1][0] * c4 - c[1][1] * c2 + c[1][3] * c0) * inv,
                    (-c[0][0] * c4 + c[0][1] * c2 - c[0][3] * c0) * inv,
                    (c[3][0] * s4 - c[3][1] * s2 + c[3][3] * s0) * inv,
                    (-c[2][0] * s4 + c[2][1] * s2 - c[2][3] * s0) * inv,
                ],
                [
                    (-c[1][0] * c3 + c[1][1] * c1 - c[1][2] * c0) * inv,
                    (c[0][0] * c3 - c[0][1] * c1 + c[0][2] * c0) * inv,
                    (-c[3][0] * s3 + c[3][1] * s1 - c[3][2] * s0) * inv,
                    (c[2][0] * s3 - c[2][1] * s1 + c[2][2] * s0) * inv,
                ],
            ],
        })
    }
}

impl Mul<Mat4> for Mat4 {
    type Output = Self;
    #[inline]
    fn mul(self, r: Self) -> Self {
        Self::from_cols(
            self.mul_vec4(r.col(0)),
            self.mul_vec4(r.col(1)),
            self.mul_vec4(r.col(2)),
            self.mul_vec4(r.col(3)),
        )
    }
}
impl Mul<Vec4> for Mat4 {
    type Output = Vec4;
    #[inline]
    fn mul(self, v: Vec4) -> Vec4 {
        self.mul_vec4(v)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DMat3 {
    pub cols: [[f64; 3]; 3],
}

impl DMat3 {
    pub const IDENTITY: Self = Self {
        cols: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
    };
    pub const ZERO: Self = Self {
        cols: [[0.0; 3]; 3],
    };

    #[inline]
    pub fn from_cols(c0: DVec3, c1: DVec3, c2: DVec3) -> Self {
        Self {
            cols: [c0.to_array(), c1.to_array(), c2.to_array()],
        }
    }

    #[inline]
    pub fn from_diagonal(d: DVec3) -> Self {
        Self {
            cols: [[d.x, 0.0, 0.0], [0.0, d.y, 0.0], [0.0, 0.0, d.z]],
        }
    }

    #[inline]
    pub fn from_outer_product(a: DVec3, b: DVec3) -> Self {
        Self::from_cols(a * b.x, a * b.y, a * b.z)
    }

    #[inline]
    pub fn skew_symmetric(v: DVec3) -> Self {
        Self {
            cols: [
                [0.0, v.z, -v.y],
                [-v.z, 0.0, v.x],
                [v.y, -v.x, 0.0],
            ],
        }
    }

    #[inline]
    pub fn col(&self, i: usize) -> DVec3 {
        DVec3::new(self.cols[i][0], self.cols[i][1], self.cols[i][2])
    }

    #[inline]
    pub fn transpose(&self) -> Self {
        Self {
            cols: [
                [self.cols[0][0], self.cols[1][0], self.cols[2][0]],
                [self.cols[0][1], self.cols[1][1], self.cols[2][1]],
                [self.cols[0][2], self.cols[1][2], self.cols[2][2]],
            ],
        }
    }

    #[inline]
    pub fn determinant(&self) -> f64 {
        self.col(0).dot(self.col(1).cross(self.col(2)))
    }

    #[inline]
    pub fn trace(&self) -> f64 {
        self.cols[0][0] + self.cols[1][1] + self.cols[2][2]
    }

    #[inline]
    pub fn inverse(&self) -> Option<Self> {
        let c0 = self.col(0);
        let c1 = self.col(1);
        let c2 = self.col(2);
        let r0 = c1.cross(c2);
        let r1 = c2.cross(c0);
        let r2 = c0.cross(c1);
        let det = c0.dot(r0);
        if det.abs() < 1e-18 {
            return None;
        }
        let inv = 1.0 / det;
        Some(Self::from_cols(r0 * inv, r1 * inv, r2 * inv).transpose())
    }

    #[inline]
    pub fn from_quat(q: DQuat) -> Self {
        let x2 = q.x + q.x;
        let y2 = q.y + q.y;
        let z2 = q.z + q.z;
        let xx = q.x * x2;
        let xy = q.x * y2;
        let xz = q.x * z2;
        let yy = q.y * y2;
        let yz = q.y * z2;
        let zz = q.z * z2;
        let wx = q.w * x2;
        let wy = q.w * y2;
        let wz = q.w * z2;
        Self {
            cols: [
                [1.0 - (yy + zz), xy + wz, xz - wy],
                [xy - wz, 1.0 - (xx + zz), yz + wx],
                [xz + wy, yz - wx, 1.0 - (xx + yy)],
            ],
        }
    }

    #[inline]
    pub fn mul_vec3(&self, v: DVec3) -> DVec3 {
        self.col(0) * v.x + self.col(1) * v.y + self.col(2) * v.z
    }

    #[inline]
    pub fn as_mat3(&self) -> Mat3 {
        Mat3::from_cols(
            self.col(0).as_vec3(),
            self.col(1).as_vec3(),
            self.col(2).as_vec3(),
        )
    }
}

impl Mul<DMat3> for DMat3 {
    type Output = Self;
    #[inline]
    fn mul(self, r: Self) -> Self {
        Self::from_cols(
            self.mul_vec3(r.col(0)),
            self.mul_vec3(r.col(1)),
            self.mul_vec3(r.col(2)),
        )
    }
}
impl Mul<DVec3> for DMat3 {
    type Output = DVec3;
    #[inline]
    fn mul(self, v: DVec3) -> DVec3 {
        self.mul_vec3(v)
    }
}
impl Mul<f64> for DMat3 {
    type Output = Self;
    #[inline]
    fn mul(self, s: f64) -> Self {
        Self::from_cols(self.col(0) * s, self.col(1) * s, self.col(2) * s)
    }
}
impl Add for DMat3 {
    type Output = Self;
    #[inline]
    fn add(self, r: Self) -> Self {
        Self::from_cols(
            self.col(0) + r.col(0),
            self.col(1) + r.col(1),
            self.col(2) + r.col(2),
        )
    }
}
impl Sub for DMat3 {
    type Output = Self;
    #[inline]
    fn sub(self, r: Self) -> Self {
        Self::from_cols(
            self.col(0) - r.col(0),
            self.col(1) - r.col(1),
            self.col(2) - r.col(2),
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DMat4 {
    pub cols: [[f64; 4]; 4],
}

impl DMat4 {
    pub const IDENTITY: Self = Self {
        cols: [
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ],
    };

    #[inline]
    pub fn from_scale_rotation_translation(scale: DVec3, rot: DQuat, translation: DVec3) -> Self {
        let r = DMat3::from_quat(rot);
        let c0 = r.col(0) * scale.x;
        let c1 = r.col(1) * scale.y;
        let c2 = r.col(2) * scale.z;
        Self {
            cols: [
                [c0.x, c0.y, c0.z, 0.0],
                [c1.x, c1.y, c1.z, 0.0],
                [c2.x, c2.y, c2.z, 0.0],
                [translation.x, translation.y, translation.z, 1.0],
            ],
        }
    }

    #[inline]
    pub fn transform_point3(&self, p: DVec3) -> DVec3 {
        DVec3::new(
            self.cols[0][0] * p.x + self.cols[1][0] * p.y + self.cols[2][0] * p.z + self.cols[3][0],
            self.cols[0][1] * p.x + self.cols[1][1] * p.y + self.cols[2][1] * p.z + self.cols[3][1],
            self.cols[0][2] * p.x + self.cols[1][2] * p.y + self.cols[2][2] * p.z + self.cols[3][2],
        )
    }

    #[inline]
    pub fn to_camera_relative_mat4(&self, camera_origin: DVec3) -> Mat4 {
        Mat4 {
            cols: [
                [
                    self.cols[0][0] as f32,
                    self.cols[0][1] as f32,
                    self.cols[0][2] as f32,
                    self.cols[0][3] as f32,
                ],
                [
                    self.cols[1][0] as f32,
                    self.cols[1][1] as f32,
                    self.cols[1][2] as f32,
                    self.cols[1][3] as f32,
                ],
                [
                    self.cols[2][0] as f32,
                    self.cols[2][1] as f32,
                    self.cols[2][2] as f32,
                    self.cols[2][3] as f32,
                ],
                [
                    (self.cols[3][0] - camera_origin.x) as f32,
                    (self.cols[3][1] - camera_origin.y) as f32,
                    (self.cols[3][2] - camera_origin.z) as f32,
                    self.cols[3][3] as f32,
                ],
            ],
        }
    }
}
