use crate::engine3d::math::{DVec3, Mat4, Quat, Vec3};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum DecalKind {
    BulletHole = 0,
    ConcreteChip = 1,
    ScorchMark = 2,
    PaintSplatter = 3,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Decal3D {
    pub position: Vec3,
    pub normal: Vec3,
    pub tangent: Vec3,
    pub half_extents: Vec3,
    pub color: Vec3,
    pub opacity: f32,
    pub roughness: f32,
    pub metallic: f32,
    pub normal_strength: f32,
    pub kind: DecalKind,
}

impl Decal3D {
    pub fn bullet_hole(position: Vec3, normal: Vec3, radius: f32) -> Self {
        let n = normal.normalize_or(Vec3::Y);
        let (t, _) = n.orthonormal_basis();
        Self {
            position,
            normal: n,
            tangent: t,
            half_extents: Vec3::new(radius, radius, radius * 0.65),
            color: Vec3::new(0.05, 0.045, 0.04),
            opacity: 0.94,
            roughness: 0.88,
            metallic: 0.0,
            normal_strength: 0.75,
            kind: DecalKind::BulletHole,
        }
    }

    pub fn scorch_mark(position: Vec3, normal: Vec3, radius: f32) -> Self {
        let n = normal.normalize_or(Vec3::Y);
        let (t, _) = n.orthonormal_basis();
        Self {
            position,
            normal: n,
            tangent: t,
            half_extents: Vec3::new(radius, radius, radius * 0.45),
            color: Vec3::new(0.03, 0.028, 0.025),
            opacity: 0.85,
            roughness: 0.94,
            metallic: 0.0,
            normal_strength: 0.35,
            kind: DecalKind::ScorchMark,
        }
    }

    pub fn concrete_chip(position: Vec3, normal: Vec3, radius: f32) -> Self {
        let n = normal.normalize_or(Vec3::Y);
        let (t, _) = n.orthonormal_basis();
        Self {
            position,
            normal: n,
            tangent: t,
            half_extents: Vec3::new(radius, radius, radius * 0.6),
            color: Vec3::new(0.32, 0.30, 0.28),
            opacity: 0.90,
            roughness: 0.92,
            metallic: 0.0,
            normal_strength: 0.85,
            kind: DecalKind::ConcreteChip,
        }
    }

    pub fn to_gpu(&self) -> GpuDecal {
        let n = self.normal.normalize_or(Vec3::Y);
        let t = (self.tangent - n * n.dot(self.tangent)).normalize_or(n.any_orthogonal());
        let b = n.cross(t).normalize_or(Vec3::Z);
        let sx = self.half_extents.x.max(1e-4);
        let sy = self.half_extents.y.max(1e-4);
        let sz = self.half_extents.z.max(1e-4);
        let model = Mat4 {
            cols: [
                [t.x * sx, t.y * sx, t.z * sx, 0.0],
                [b.x * sy, b.y * sy, b.z * sy, 0.0],
                [n.x * sz, n.y * sz, n.z * sz, 0.0],
                [self.position.x, self.position.y, self.position.z, 1.0],
            ],
        };
        let inv_model = model.inverse().unwrap_or(Mat4::IDENTITY);
        let _ = (DVec3::ZERO, Quat::IDENTITY);
        let max_r = sx.max(sy).max(sz);
        let bound_r2 = max_r * max_r * 3.05;
        GpuDecal {
            inv_model: inv_model.cols,
            pos_radius: [self.position.x, self.position.y, self.position.z, bound_r2],
            normal_opacity: [n.x, n.y, n.z, self.opacity.clamp(0.0, 1.0)],
            color_kind: [
                self.color.x,
                self.color.y,
                self.color.z,
                self.kind as u32 as f32,
            ],
            pbr_params: [
                self.roughness.clamp(0.02, 1.0),
                self.metallic.clamp(0.0, 1.0),
                self.normal_strength.clamp(0.0, 2.0),
                0.0,
            ],
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, bytemuck::Pod, bytemuck::Zeroable)]
pub struct GpuDecal {
    pub inv_model: [[f32; 4]; 4],
    pub pos_radius: [f32; 4],
    pub normal_opacity: [f32; 4],
    pub color_kind: [f32; 4],
    pub pbr_params: [f32; 4],
}
