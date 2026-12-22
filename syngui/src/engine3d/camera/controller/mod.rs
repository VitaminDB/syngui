use super::Camera3D;
use crate::engine3d::math::DVec3;

#[derive(Clone, Copy, Debug)]
pub struct OrbitController {
    pub yaw: f64,
    pub pitch: f64,
    pub distance: f64,
    pub target: DVec3,
    pub sensitivity: f64,
    pub zoom_speed: f64,
    pub pan_speed: f64,
    pub min_distance: f64,
    pub max_distance: f64,
}

impl Default for OrbitController {
    fn default() -> Self {
        Self {
            yaw: 0.35,
            pitch: 0.32,
            distance: 6.5,
            target: DVec3::new(0.0, 0.8, 0.0),
            sensitivity: 0.0055,
            zoom_speed: 0.12,
            pan_speed: 0.0025,
            min_distance: 0.1,
            max_distance: 50_000.0,
        }
    }
}

impl OrbitController {
    pub fn from_camera(cam: &Camera3D) -> Self {
        let offset = cam.position - cam.target;
        let dist = offset.length().max(0.05);
        let pitch = (offset.y / dist).clamp(-1.0, 1.0).asin();
        let yaw = offset.x.atan2(offset.z);
        Self {
            yaw,
            pitch,
            distance: dist,
            target: cam.target,
            ..Self::default()
        }
    }

    pub fn orbit(&mut self, dx: f64, dy: f64) {
        self.yaw -= dx * self.sensitivity;
        self.pitch = (self.pitch + dy * self.sensitivity).clamp(-1.52, 1.52);
    }

    pub fn pan(&mut self, dx: f64, dy: f64) {
        let right = DVec3::new(self.yaw.cos(), 0.0, -self.yaw.sin());
        let forward = DVec3::new(
            -self.yaw.sin() * self.pitch.cos(),
            -self.pitch.sin(),
            -self.yaw.cos() * self.pitch.cos(),
        );
        let up = right.cross(forward).normalize();
        let scale = self.distance * self.pan_speed;
        self.target -= right * (dx * scale);
        self.target += up * (dy * scale);
    }

    pub fn zoom(&mut self, scroll_delta: f64) {
        let factor = (-scroll_delta * self.zoom_speed).exp();
        self.distance = (self.distance * factor).clamp(self.min_distance, self.max_distance);
    }

    pub fn move_local(&mut self, forward_in: f64, right_in: f64, up_in: f64, dt: f64) {
        let horiz_fwd = DVec3::new(-self.yaw.sin(), 0.0, -self.yaw.cos());
        let right = DVec3::new(self.yaw.cos(), 0.0, -self.yaw.sin());
        let speed = (self.distance * 0.65).clamp(8.0, 6000.0);
        self.target += (horiz_fwd * forward_in + right * right_in + DVec3::Y * up_in) * (speed * dt);
    }

    pub fn apply(&self, cam: &mut Camera3D) {
        let cp = self.pitch.cos();
        let offset = DVec3::new(
            self.distance * cp * self.yaw.sin(),
            self.distance * self.pitch.sin(),
            self.distance * cp * self.yaw.cos(),
        );
        cam.target = self.target;
        cam.position = self.target + offset;
        cam.focus_distance_m = self.distance as f32;
    }
}

#[derive(Clone, Copy, Debug)]
pub struct FlyController {
    pub yaw: f64,
    pub pitch: f64,
    pub speed: f64,
    pub sensitivity: f64,
}

impl Default for FlyController {
    fn default() -> Self {
        Self {
            yaw: 0.0,
            pitch: 0.0,
            speed: 5.0,
            sensitivity: 0.004,
        }
    }
}

impl FlyController {
    pub fn look(&mut self, dx: f64, dy: f64) {
        self.yaw -= dx * self.sensitivity;
        self.pitch = (self.pitch - dy * self.sensitivity).clamp(-1.52, 1.52);
    }

    pub fn step(&self, cam: &mut Camera3D, forward_in: f64, right_in: f64, up_in: f64, dt: f64) {
        let cp = self.pitch.cos();
        let fwd = DVec3::new(-self.yaw.sin() * cp, self.pitch.sin(), -self.yaw.cos() * cp).normalize();
        let right = fwd.cross(DVec3::Y).normalize_or(DVec3::X);
        let move_vec = fwd * forward_in + right * right_in + DVec3::Y * up_in;
        cam.position += move_vec * (self.speed * dt);
        cam.target = cam.position + fwd;
    }
}

#[derive(Clone, Debug, Default)]
pub struct SplineTrack {
    pub points: Vec<(f64, DVec3, DVec3)>,
}

impl SplineTrack {
    pub fn add_key(&mut self, time: f64, position: DVec3, target: DVec3) {
        self.points.push((time, position, target));
        self.points.sort_by(|a, b| a.0.total_cmp(&b.0));
    }

    pub fn sample(&self, time: f64) -> Option<(DVec3, DVec3)> {
        if self.points.is_empty() {
            return None;
        }
        if self.points.len() == 1 || time <= self.points[0].0 {
            return Some((self.points[0].1, self.points[0].2));
        }
        let last = self.points.len() - 1;
        if time >= self.points[last].0 {
            return Some((self.points[last].1, self.points[last].2));
        }
        let mut i = 0;
        while i + 1 < self.points.len() && self.points[i + 1].0 < time {
            i += 1;
        }
        let t0 = self.points[i].0;
        let t1 = self.points[i + 1].0;
        let u = ((time - t0) / (t1 - t0).max(1e-9)).clamp(0.0, 1.0);
        let i0 = i.saturating_sub(1);
        let i1 = i;
        let i2 = (i + 1).min(last);
        let i3 = (i + 2).min(last);
        let pos = catmull_rom(self.points[i0].1, self.points[i1].1, self.points[i2].1, self.points[i3].1, u);
        let tgt = catmull_rom(self.points[i0].2, self.points[i1].2, self.points[i2].2, self.points[i3].2, u);
        Some((pos, tgt))
    }
}

fn catmull_rom(p0: DVec3, p1: DVec3, p2: DVec3, p3: DVec3, t: f64) -> DVec3 {
    let t2 = t * t;
    let t3 = t2 * t;
    let a = p1 * 2.0;
    let b = (p2 - p0) * t;
    let c = (p0 * 2.0 - p1 * 5.0 + p2 * 4.0 - p3) * t2;
    let d = (-p0 + p1 * 3.0 - p2 * 3.0 + p3) * t3;
    (a + b + c + d) * 0.5
}
