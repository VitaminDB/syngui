use super::mat::{DMat3, Mat4};
use super::vec::{DVec3, Vec3};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ray {
    pub origin: Vec3,
    pub direction: Vec3,
}

impl Ray {
    #[inline]
    pub fn new(origin: Vec3, direction: Vec3) -> Self {
        Self {
            origin,
            direction: direction.normalize(),
        }
    }

    #[inline]
    pub fn at(&self, t: f32) -> Vec3 {
        self.origin + self.direction * t
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Plane {
    pub normal: Vec3,
    pub d: f32,
}

impl Plane {
    #[inline]
    pub fn new(normal: Vec3, d: f32) -> Self {
        let len = normal.length();
        if len > 1e-12 {
            Self {
                normal: normal / len,
                d: d / len,
            }
        } else {
            Self {
                normal: Vec3::Y,
                d: 0.0,
            }
        }
    }

    #[inline]
    pub fn signed_distance(&self, p: Vec3) -> f32 {
        self.normal.dot(p) + self.d
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Frustum {
    pub planes: [Plane; 6],
}

impl Frustum {
    pub fn from_view_proj(vp: &Mat4) -> Self {
        let m = vp.transpose().cols;
        let row = |i: usize| Vec3::new(m[i][0], m[i][1], m[i][2]);
        let r0 = row(0);
        let r1 = row(1);
        let r2 = row(2);
        let r3 = row(3);
        Self {
            planes: [
                Plane::new(r3 + r0, m[3][3] + m[0][3]),
                Plane::new(r3 - r0, m[3][3] - m[0][3]),
                Plane::new(r3 + r1, m[3][3] + m[1][3]),
                Plane::new(r3 - r1, m[3][3] - m[1][3]),
                Plane::new(r2, m[2][3]),
                Plane::new(r3 - r2, m[3][3] - m[2][3]),
            ],
        }
    }

    pub fn intersects_aabb(&self, aabb: &Aabb) -> bool {
        for p in &self.planes {
            let px = if p.normal.x >= 0.0 { aabb.max.x } else { aabb.min.x };
            let py = if p.normal.y >= 0.0 { aabb.max.y } else { aabb.min.y };
            let pz = if p.normal.z >= 0.0 { aabb.max.z } else { aabb.min.z };
            if p.signed_distance(Vec3::new(px, py, pz)) < 0.0 {
                return false;
            }
        }
        true
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub struct Aabb {
    pub min: Vec3,
    pub _pad0: f32,
    pub max: Vec3,
    pub _pad1: f32,
}

impl Aabb {
    pub const EMPTY: Self = Self {
        min: Vec3::splat(f32::INFINITY),
        _pad0: 0.0,
        max: Vec3::splat(f32::NEG_INFINITY),
        _pad1: 0.0,
    };

    #[inline]
    pub const fn new(min: Vec3, max: Vec3) -> Self {
        Self {
            min,
            _pad0: 0.0,
            max,
            _pad1: 0.0,
        }
    }

    #[inline]
    pub fn grow_point(&mut self, p: Vec3) {
        self.min = self.min.min(p);
        self.max = self.max.max(p);
    }

    #[inline]
    pub fn union(self, other: Self) -> Self {
        Self::new(self.min.min(other.min), self.max.max(other.max))
    }

    #[inline]
    pub fn center(self) -> Vec3 {
        (self.min + self.max) * 0.5
    }

    #[inline]
    pub fn extent(self) -> Vec3 {
        self.max - self.min
    }

    #[inline]
    pub fn surface_area(self) -> f32 {
        let e = self.extent().max(Vec3::ZERO);
        2.0 * (e.x * e.y + e.y * e.z + e.z * e.x)
    }

    #[inline]
    pub fn intersect_ray(&self, origin: Vec3, inv_dir: Vec3, t_max: f32) -> Option<f32> {
        let t0 = (self.min - origin) * inv_dir;
        let t1 = (self.max - origin) * inv_dir;
        let tmin = t0.min(t1).max_element().max(0.0);
        let tmax = t0.max(t1).min_element().min(t_max);
        if tmax >= tmin {
            Some(tmin)
        } else {
            None
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DAabb {
    pub min: DVec3,
    pub max: DVec3,
}

impl DAabb {
    pub const EMPTY: Self = Self {
        min: DVec3::splat(f64::INFINITY),
        max: DVec3::splat(f64::NEG_INFINITY),
    };

    #[inline]
    pub const fn new(min: DVec3, max: DVec3) -> Self {
        Self { min, max }
    }

    #[inline]
    pub fn grow_point(&mut self, p: DVec3) {
        self.min = self.min.min(p);
        self.max = self.max.max(p);
    }

    #[inline]
    pub fn expand(self, margin: f64) -> Self {
        let m = DVec3::splat(margin);
        Self::new(self.min - m, self.max + m)
    }

    #[inline]
    pub fn overlaps(&self, other: &Self) -> bool {
        self.min.x <= other.max.x
            && self.max.x >= other.min.x
            && self.min.y <= other.max.y
            && self.max.y >= other.min.y
            && self.min.z <= other.max.z
            && self.max.z >= other.min.z
    }

    #[inline]
    pub fn center(&self) -> DVec3 {
        (self.min + self.max) * 0.5
    }

    #[inline]
    pub fn union(&self, other: &Self) -> Self {
        Self::new(self.min.min(other.min), self.max.max(other.max))
    }

    #[inline]
    pub fn surface_area(&self) -> f64 {
        let e = (self.max - self.min).max(DVec3::ZERO);
        2.0 * (e.x * e.y + e.y * e.z + e.z * e.x)
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Triangle {
    pub a: Vec3,
    pub b: Vec3,
    pub c: Vec3,
}

impl Triangle {
    #[inline]
    pub fn intersect_ray(&self, ray: &Ray, t_max: f32) -> Option<(f32, f32, f32)> {
        let e1 = self.b - self.a;
        let e2 = self.c - self.a;
        let p = ray.direction.cross(e2);
        let det = e1.dot(p);
        if det.abs() < 1e-12 {
            return None;
        }
        let inv_det = 1.0 / det;
        let tvec = ray.origin - self.a;
        let u = tvec.dot(p) * inv_det;
        if !(0.0..=1.0).contains(&u) {
            return None;
        }
        let q = tvec.cross(e1);
        let v = ray.direction.dot(q) * inv_det;
        if v < 0.0 || u + v > 1.0 {
            return None;
        }
        let t = e2.dot(q) * inv_det;
        if t > 1e-6 && t < t_max {
            Some((t, u, v))
        } else {
            None
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct MassProperties {
    pub volume: f64,
    pub mass: f64,
    pub center_of_mass: DVec3,
    pub inertia_tensor: DMat3,
}

pub fn mesh_mass_properties(vertices: &[DVec3], indices: &[[u32; 3]], density: f64) -> MassProperties {
    let mut vol_6 = 0.0f64;
    let mut com_24 = DVec3::ZERO;
    let mut diag_60 = DVec3::ZERO;
    let mut off_120 = DVec3::ZERO;

    for &[i0, i1, i2] in indices {
        let a = vertices[i0 as usize];
        let b = vertices[i1 as usize];
        let c = vertices[i2 as usize];
        let det = a.dot(b.cross(c));
        vol_6 += det;
        com_24 += (a + b + c) * det;

        let x_sq = a.x * a.x + b.x * b.x + c.x * c.x + a.x * b.x + b.x * c.x + c.x * a.x;
        let y_sq = a.y * a.y + b.y * b.y + c.y * c.y + a.y * b.y + b.y * c.y + c.y * a.y;
        let z_sq = a.z * a.z + b.z * b.z + c.z * c.z + a.z * b.z + b.z * c.z + c.z * a.z;
        diag_60 += DVec3::new(x_sq, y_sq, z_sq) * det;

        let xy = 2.0 * (a.x * a.y + b.x * b.y + c.x * c.y)
            + a.x * b.y + b.x * a.y
            + b.x * c.y + c.x * b.y
            + c.x * a.y + a.x * c.y;
        let yz = 2.0 * (a.y * a.z + b.y * b.z + c.y * c.z)
            + a.y * b.z + b.y * a.z
            + b.y * c.z + c.y * b.z
            + c.y * a.z + a.y * c.z;
        let zx = 2.0 * (a.z * a.x + b.z * b.x + c.z * c.x)
            + a.z * b.x + b.z * a.x
            + b.z * c.x + c.z * b.x
            + c.z * a.x + a.z * c.x;
        off_120 += DVec3::new(xy, yz, zx) * det;
    }

    let volume = (vol_6 / 6.0).abs();
    let sign = if vol_6 >= 0.0 { 1.0 } else { -1.0 };
    if volume < 1e-18 {
        return MassProperties {
            volume: 0.0,
            mass: 0.0,
            center_of_mass: DVec3::ZERO,
            inertia_tensor: DMat3::IDENTITY,
        };
    }

    let mass = volume * density;
    let com = (com_24 * sign) / (24.0 * volume);
    let cxx = (diag_60.x * sign) / 60.0;
    let cyy = (diag_60.y * sign) / 60.0;
    let czz = (diag_60.z * sign) / 60.0;
    let cxy = (off_120.x * sign) / 120.0;
    let cyz = (off_120.y * sign) / 120.0;
    let czx = (off_120.z * sign) / 120.0;

    let ixx = density * (cyy + czz) - mass * (com.y * com.y + com.z * com.z);
    let iyy = density * (czz + cxx) - mass * (com.z * com.z + com.x * com.x);
    let izz = density * (cxx + cyy) - mass * (com.x * com.x + com.y * com.y);
    let ixy = -(density * cxy - mass * com.x * com.y);
    let iyz = -(density * cyz - mass * com.y * com.z);
    let izx = -(density * czx - mass * com.z * com.x);

    MassProperties {
        volume,
        mass,
        center_of_mass: com,
        inertia_tensor: DMat3 {
            cols: [
                [ixx.max(1e-12), ixy, izx],
                [ixy, iyy.max(1e-12), iyz],
                [izx, iyz, izz.max(1e-12)],
            ],
        },
    }
}
