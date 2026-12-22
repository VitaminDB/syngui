use crate::engine3d::math::{DMat4, DQuat, DVec3, Mat4};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Transform3D {
    pub position: DVec3,
    pub rotation: DQuat,
    pub scale: DVec3,
}

impl Default for Transform3D {
    fn default() -> Self {
        Self::IDENTITY
    }
}

impl Transform3D {
    pub const IDENTITY: Self = Self {
        position: DVec3::ZERO,
        rotation: DQuat::IDENTITY,
        scale: DVec3::ONE,
    };

    #[inline]
    pub fn from_position(position: DVec3) -> Self {
        Self {
            position,
            ..Self::IDENTITY
        }
    }

    #[inline]
    pub fn from_position_rotation(position: DVec3, rotation: DQuat) -> Self {
        Self {
            position,
            rotation,
            scale: DVec3::ONE,
        }
    }

    #[inline]
    pub fn with_scale(mut self, scale: DVec3) -> Self {
        self.scale = scale;
        self
    }

    #[inline]
    pub fn to_dmat4(&self) -> DMat4 {
        DMat4::from_scale_rotation_translation(self.scale, self.rotation, self.position)
    }

    #[inline]
    pub fn to_camera_relative_mat4(&self, camera_origin: DVec3) -> Mat4 {
        self.to_dmat4().to_camera_relative_mat4(camera_origin)
    }

    #[inline]
    pub fn mul_transform(&self, child: &Self) -> Self {
        let scaled = DVec3::new(
            child.position.x * self.scale.x,
            child.position.y * self.scale.y,
            child.position.z * self.scale.z,
        );
        Self {
            position: self.position + self.rotation.rotate_vec3(scaled),
            rotation: (self.rotation * child.rotation).normalize(),
            scale: DVec3::new(
                self.scale.x * child.scale.x,
                self.scale.y * child.scale.y,
                self.scale.z * child.scale.z,
            ),
        }
    }

    #[inline]
    pub fn lerp(&self, other: &Self, t: f64) -> Self {
        Self {
            position: self.position.lerp(other.position, t),
            rotation: self.rotation.slerp(other.rotation, t),
            scale: self.scale.lerp(other.scale, t),
        }
    }
}
