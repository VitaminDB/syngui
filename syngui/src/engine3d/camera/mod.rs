pub mod controller;

pub use controller::{FlyController, OrbitController, SplineTrack};

use crate::engine3d::math::{DQuat, DVec3, Mat4, Ray, Vec3};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Camera3D {
    pub position: DVec3,
    pub target: DVec3,
    pub up: DVec3,
    pub prev_position: DVec3,
    pub prev_target: DVec3,
    pub sensor_width_mm: f32,
    pub sensor_height_mm: f32,
    pub focal_length_mm: f32,
    pub f_stop: f32,
    pub aperture_blades: u32,
    pub focus_distance_m: f32,
    pub shutter_speed_sec: f32,
    pub shutter_angle_deg: f32,
    pub iso: f32,
    pub anamorphic_squeeze: f32,
    pub near: f32,
    pub far: f32,
    pub chromatic_aberration: f32,
    pub vignette_strength: f32,
    pub sensor_noise: f32,
    pub dof_enabled: bool,
    pub motion_blur_enabled: bool,
}

impl Default for Camera3D {
    fn default() -> Self {
        Self {
            position: DVec3::new(0.0, 2.2, 6.0),
            target: DVec3::new(0.0, 0.8, 0.0),
            up: DVec3::Y,
            prev_position: DVec3::new(0.0, 2.2, 6.0),
            prev_target: DVec3::new(0.0, 0.8, 0.0),
            sensor_width_mm: 36.0,
            sensor_height_mm: 24.0,
            focal_length_mm: 35.0,
            f_stop: 2.8,
            aperture_blades: 7,
            focus_distance_m: 6.0,
            shutter_speed_sec: 1.0 / 48.0,
            shutter_angle_deg: 180.0,
            iso: 100.0,
            anamorphic_squeeze: 1.0,
            near: 0.02,
            far: 2000.0,
            chromatic_aberration: 0.002,
            vignette_strength: 0.22,
            sensor_noise: 0.0,
            dof_enabled: true,
            motion_blur_enabled: true,
        }
    }
}

impl Camera3D {
    pub fn snapshot_previous(&mut self) {
        self.prev_position = self.position;
        self.prev_target = self.target;
    }

    pub fn fov_y_rad(&self) -> f32 {
        2.0 * (self.sensor_height_mm / (2.0 * self.focal_length_mm.max(1.0))).atan()
    }

    pub fn ev100(&self) -> f32 {
        let n = self.f_stop.max(0.5);
        let t = self.shutter_speed_sec.max(1e-6);
        let s = self.iso.max(1.0);
        ((n * n) / t * 100.0 / s).log2()
    }

    pub fn exposure_scale(&self) -> f32 {
        let l_max = 1.2 * 2.0f32.powf(self.ev100());
        1.0 / l_max.max(1e-6)
    }

    pub fn aperture_radius_m(&self) -> f32 {
        if !self.dof_enabled || self.f_stop > 64.0 {
            return 0.0;
        }
        (self.focal_length_mm * 0.001) / (2.0 * self.f_stop.max(0.7))
    }

    pub fn basis(&self) -> (Vec3, Vec3, Vec3) {
        let forward = (self.target - self.position)
            .normalize_or(-DVec3::Z)
            .as_vec3();
        let right = forward.cross(self.up.as_vec3()).normalize_or(Vec3::X);
        let up = right.cross(forward).normalize_or(Vec3::Y);
        (right, up, forward)
    }

    pub fn view_matrix_camera_relative(&self) -> Mat4 {
        let (_, _, f) = self.basis();
        Mat4::look_at_rh(Vec3::ZERO, f, self.up.as_vec3())
    }

    pub fn view_matrix_world(&self) -> Mat4 {
        Mat4::look_at_rh(
            self.position.as_vec3(),
            self.target.as_vec3(),
            self.up.as_vec3(),
        )
    }

    pub fn proj_matrix(&self, aspect: f32) -> Mat4 {
        Mat4::perspective_rh(self.fov_y_rad(), aspect.max(1e-4), self.near, self.far)
    }

    pub fn ray_for_ndc(&self, ndc_x: f32, ndc_y: f32, aspect: f32) -> Ray {
        let (right, up, forward) = self.basis();
        let half_h = (0.5 * self.fov_y_rad()).tan();
        let half_w = half_h * aspect * self.anamorphic_squeeze;
        let dir = (forward + right * (ndc_x * half_w) + up * (ndc_y * half_h)).normalize();
        Ray::new(self.position.as_vec3(), dir)
    }

    pub fn project_world_to_screen(
        &self,
        world_pos: Vec3,
        viewport_w: f32,
        viewport_h: f32,
    ) -> Option<(f32, f32, f32)> {
        if viewport_w <= 1.0 || viewport_h <= 1.0 {
            return None;
        }
        let (right, up, forward) = self.basis();
        let rel = world_pos - self.position.as_vec3();
        let depth = rel.dot(forward);
        if depth <= self.near.max(0.1) {
            return None;
        }
        let aspect = viewport_w / viewport_h;
        let half_h = (0.5 * self.fov_y_rad()).tan();
        let half_w = half_h * aspect * self.anamorphic_squeeze;
        let ndc_x = rel.dot(right) / (depth * half_w);
        let ndc_y = rel.dot(up) / (depth * half_h);
        if ndc_x.abs() > 1.15 || ndc_y.abs() > 1.15 {
            return None;
        }
        let sx = (ndc_x * 0.5 + 0.5) * viewport_w;
        let sy = (0.5 - ndc_y * 0.5) * viewport_h;
        Some((sx, sy, depth))
    }

    pub fn orientation(&self) -> DQuat {
        let forward = (self.target - self.position).normalize_or(-DVec3::Z);
        let right = forward.cross(self.up).normalize_or(DVec3::X);
        let up = right.cross(forward).normalize_or(DVec3::Y);
        let m = crate::engine3d::math::DMat3::from_cols(right, up, -forward);
        DQuat::from_mat3(&m)
    }
}
