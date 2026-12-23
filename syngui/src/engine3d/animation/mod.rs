pub mod clip;
pub mod gpu_skin;

pub use clip::{AnimationClip, AnimationPlayer, BoneChannel, QuatKeyframe, VecKeyframe};
pub use gpu_skin::{
    GpuSkinBlasPipeline, GpuSkinVertexIn, GpuSkinnedMesh, GpuSkinningPipeline, GPU_SKINNING_WGSL,
};

use crate::engine3d::geometry::Mesh3D;
use crate::engine3d::math::{DQuat, DVec3, Mat4, Vec3};
use crate::engine3d::physics::{BodyHandle, PhysicsWorld};
use crate::engine3d::scene::Transform3D;

#[derive(Clone, Debug)]
pub struct Bone {
    pub name: String,
    pub parent: Option<usize>,
    pub local: Transform3D,
    pub inverse_bind: Mat4,
}

#[derive(Clone, Debug)]
pub struct Skeleton {
    pub bones: Vec<Bone>,
}

impl Skeleton {
    pub fn compute_skin_matrices(&self) -> Vec<Mat4> {
        let mut worlds = vec![Transform3D::IDENTITY; self.bones.len()];
        for (i, b) in self.bones.iter().enumerate() {
            worlds[i] = match b.parent {
                Some(p) if p < i => worlds[p].mul_transform(&b.local),
                _ => b.local,
            };
        }
        worlds
            .iter()
            .zip(self.bones.iter())
            .map(|(w, b)| w.to_camera_relative_mat4(DVec3::ZERO) * b.inverse_bind)
            .collect()
    }
}

#[derive(Clone, Copy, Debug)]
pub struct SkinWeight {
    pub joints: [u16; 4],
    pub weights: [f32; 4],
}

pub fn apply_skinning_to_mesh(
    bind_mesh: &Mesh3D,
    weights: &[SkinWeight],
    skin_matrices: &[Mat4],
    out_mesh: &mut Mesh3D,
) {
    let n = bind_mesh
        .vertices
        .len()
        .min(weights.len())
        .min(out_mesh.vertices.len());
    for i in 0..n {
        let v = bind_mesh.vertices[i];
        let w = weights[i];
        let p0 = v.pos();
        let n0 = v.norm();
        let t0 = Vec3::new(v.tangent[0], v.tangent[1], v.tangent[2]);
        let mut p_acc = Vec3::ZERO;
        let mut n_acc = Vec3::ZERO;
        let mut t_acc = Vec3::ZERO;
        for k in 0..4 {
            let wt = w.weights[k];
            if wt <= 1e-6 {
                continue;
            }
            let Some(m) = skin_matrices.get(w.joints[k] as usize) else {
                continue;
            };
            p_acc += m.transform_point3(p0) * wt;
            n_acc += m.transform_vector3(n0) * wt;
            t_acc += m.transform_vector3(t0) * wt;
        }
        let nf = n_acc.normalize_or(Vec3::Y);
        let tf = (t_acc - nf * nf.dot(t_acc)).normalize_or(nf.any_orthogonal());
        out_mesh.vertices[i].position = p_acc.to_array();
        out_mesh.vertices[i].normal = nf.to_array();
        out_mesh.vertices[i].tangent = [tf.x, tf.y, tf.z, v.tangent[3]];
    }
    out_mesh.recompute_bounds();
    out_mesh.revision = out_mesh.revision.wrapping_add(1);
}

pub fn solve_fabrik_ik(points: &mut [DVec3], target: DVec3, iterations: u32, tol: f64) {
    let n = points.len();
    if n < 2 {
        return;
    }
    let lengths: Vec<f64> = (0..n - 1).map(|i| points[i].distance(points[i + 1])).collect();
    let total_len: f64 = lengths.iter().sum();
    let root = points[0];
    let dist_to_target = root.distance(target);

    if dist_to_target >= total_len {
        let dir = (target - root).normalize_or(DVec3::X);
        for i in 0..n - 1 {
            points[i + 1] = points[i] + dir * lengths[i];
        }
        return;
    }

    for _ in 0..iterations {
        if points[n - 1].distance(target) <= tol {
            break;
        }
        points[n - 1] = target;
        for i in (0..n - 1).rev() {
            let dir = (points[i] - points[i + 1]).normalize_or(DVec3::Y);
            points[i] = points[i + 1] + dir * lengths[i];
        }
        points[0] = root;
        for i in 0..n - 1 {
            let dir = (points[i + 1] - points[i]).normalize_or(DVec3::Y);
            points[i + 1] = points[i] + dir * lengths[i];
        }
    }
}

#[derive(Clone, Debug)]
pub struct ActiveRagdollDrive {
    pub body: BodyHandle,
    pub target_rotation: DQuat,
    pub kp: f64,
    pub kd: f64,
    pub max_torque: f64,
}

impl ActiveRagdollDrive {
    pub fn apply(&self, world: &mut PhysicsWorld) {
        let b = world.body_mut(self.body);
        if b.inv_mass <= 0.0 {
            return;
        }
        let mut q_err = self.target_rotation * b.rotation.conjugate();
        if q_err.w < 0.0 {
            q_err = DQuat::from_xyzw(-q_err.x, -q_err.y, -q_err.z, -q_err.w);
        }
        let sin_half = (q_err.x * q_err.x + q_err.y * q_err.y + q_err.z * q_err.z).sqrt();
        let rot_err = if sin_half > 1e-8 {
            let angle = 2.0 * sin_half.atan2(q_err.w);
            DVec3::new(q_err.x, q_err.y, q_err.z) * (angle / sin_half)
        } else {
            DVec3::ZERO
        };
        let mut tau = rot_err * self.kp - b.angular_velocity * self.kd;
        let mag = tau.length();
        if mag > self.max_torque && mag > 1e-9 {
            tau *= self.max_torque / mag;
        }
        b.apply_torque(tau);
    }
}
