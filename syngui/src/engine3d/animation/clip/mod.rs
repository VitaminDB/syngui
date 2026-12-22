use crate::engine3d::animation::Skeleton;
use crate::engine3d::math::{DQuat, DVec3};
use crate::engine3d::scene::Transform3D;

#[derive(Clone, Copy, Debug)]
pub struct VecKeyframe {
    pub time: f32,
    pub value: DVec3,
}

#[derive(Clone, Copy, Debug)]
pub struct QuatKeyframe {
    pub time: f32,
    pub value: DQuat,
}

#[derive(Clone, Debug, Default)]
pub struct BoneChannel {
    pub bone_index: usize,
    pub translations: Vec<VecKeyframe>,
    pub rotations: Vec<QuatKeyframe>,
    pub scales: Vec<VecKeyframe>,
}

impl BoneChannel {
    pub fn sample(&self, time: f32, bind: Transform3D) -> Transform3D {
        let position = sample_keys(
            &self.translations,
            time,
            |k| k.time,
            |k| k.value,
            |a, b, f| a.lerp(b, f),
        )
        .unwrap_or(bind.position);
        let rotation = sample_keys(
            &self.rotations,
            time,
            |k| k.time,
            |k| k.value,
            |a, b, f| a.slerp(b, f),
        )
        .unwrap_or(bind.rotation);
        let scale = sample_keys(
            &self.scales,
            time,
            |k| k.time,
            |k| k.value,
            |a, b, f| a.lerp(b, f),
        )
        .unwrap_or(bind.scale);
        Transform3D {
            position,
            rotation,
            scale,
        }
    }
}

#[derive(Clone, Debug)]
pub struct AnimationClip {
    pub name: String,
    pub duration: f32,
    pub looping: bool,
    pub channels: Vec<BoneChannel>,
}

impl AnimationClip {
    pub fn sample_pose(&self, time: f32, bind_skeleton: &Skeleton) -> Vec<Transform3D> {
        let t = if self.duration <= 1e-5 {
            0.0
        } else if self.looping {
            time.rem_euclid(self.duration)
        } else {
            time.clamp(0.0, self.duration)
        };
        let mut pose: Vec<Transform3D> = bind_skeleton.bones.iter().map(|b| b.local).collect();
        for ch in &self.channels {
            if let Some(slot) = pose.get_mut(ch.bone_index) {
                *slot = ch.sample(t, *slot);
            }
        }
        pose
    }
}

#[derive(Clone, Debug)]
pub struct AnimationPlayer {
    pub clips: Vec<AnimationClip>,
    pub current: usize,
    pub prev: Option<usize>,
    pub time: f32,
    pub prev_time: f32,
    pub blend_elapsed: f32,
    pub blend_duration: f32,
    pub speed: f32,
}

impl AnimationPlayer {
    pub fn new(clips: Vec<AnimationClip>) -> Self {
        Self {
            clips,
            current: 0,
            prev: None,
            time: 0.0,
            prev_time: 0.0,
            blend_elapsed: 0.0,
            blend_duration: 0.12,
            speed: 1.0,
        }
    }

    pub fn play(&mut self, clip_idx: usize, fade_sec: f32) {
        if clip_idx >= self.clips.len() || clip_idx == self.current {
            return;
        }
        self.prev = Some(self.current);
        self.prev_time = self.time;
        self.current = clip_idx;
        self.time = 0.0;
        self.blend_elapsed = 0.0;
        self.blend_duration = fade_sec.max(0.0);
    }

    pub fn update(&mut self, dt: f32, bind_skeleton: &Skeleton, out_skeleton: &mut Skeleton) {
        let step = dt * self.speed;
        self.time += step;
        if self.prev.is_some() {
            self.prev_time += step;
            self.blend_elapsed += dt;
            if self.blend_elapsed >= self.blend_duration {
                self.prev = None;
            }
        }
        let Some(cur_clip) = self.clips.get(self.current) else {
            return;
        };
        let mut pose = cur_clip.sample_pose(self.time, bind_skeleton);
        if let Some(prev_idx) = self.prev {
            if let Some(prev_clip) = self.clips.get(prev_idx) {
                let prev_pose = prev_clip.sample_pose(self.prev_time, bind_skeleton);
                let alpha = if self.blend_duration > 1e-5 {
                    (self.blend_elapsed / self.blend_duration).clamp(0.0, 1.0) as f64
                } else {
                    1.0
                };
                for (dst, src) in pose.iter_mut().zip(prev_pose.iter()) {
                    dst.position = src.position.lerp(dst.position, alpha);
                    dst.rotation = src.rotation.slerp(dst.rotation, alpha);
                    dst.scale = src.scale.lerp(dst.scale, alpha);
                }
            }
        }
        for (bone, tr) in out_skeleton.bones.iter_mut().zip(pose.into_iter()) {
            bone.local = tr;
        }
    }
}

fn sample_keys<K, V: Copy>(
    keys: &[K],
    t: f32,
    get_t: impl Fn(&K) -> f32,
    get_v: impl Fn(&K) -> V,
    blend: impl Fn(V, V, f64) -> V,
) -> Option<V> {
    if keys.is_empty() {
        return None;
    }
    if keys.len() == 1 || t <= get_t(&keys[0]) {
        return Some(get_v(&keys[0]));
    }
    let last = keys.len() - 1;
    if t >= get_t(&keys[last]) {
        return Some(get_v(&keys[last]));
    }
    let idx = keys.partition_point(|k| get_t(k) <= t).saturating_sub(1);
    let ta = get_t(&keys[idx]);
    let tb = get_t(&keys[idx + 1]);
    let dt = (tb - ta).max(1e-6);
    let f = ((t - ta) / dt).clamp(0.0, 1.0) as f64;
    Some(blend(get_v(&keys[idx]), get_v(&keys[idx + 1]), f))
}
