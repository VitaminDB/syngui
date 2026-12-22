use crate::engine3d::math::DVec3;
use crate::engine3d::physics::collision::ContactManifold;
use crate::engine3d::physics::joints::Joint3D;
use crate::engine3d::physics::rigid::RigidBody;

pub fn solve_velocities(
    bodies: &mut [RigidBody],
    manifolds: &mut [ContactManifold],
    joints: &mut [Joint3D],
    dt: f64,
    iterations: u32,
) {
    let restitution_slop = 0.35;
    let baumgarte = 0.20;
    let pen_slop = 0.0005;

    let mut target_bias: Vec<Vec<f64>> = Vec::with_capacity(manifolds.len());
    for m in manifolds.iter() {
        let (ia, ib) = (m.body_a, m.body_b);
        let rest = m.restitution;
        let mut biases = Vec::with_capacity(m.points.len());
        for cp in &m.points {
            let ra = cp.world_a - bodies[ia].position;
            let rb = cp.world_b - bodies[ib].position;
            let va = bodies[ia].velocity_at_offset(ra);
            let vb = bodies[ib].velocity_at_offset(rb);
            let vn0 = (vb - va).dot(cp.normal);
            let e_bias = if vn0 < -restitution_slop {
                -rest * vn0
            } else {
                0.0
            };
            let pos_bias = if e_bias > 0.0 {
                0.0
            } else {
                (baumgarte / dt.max(1e-6)) * (cp.penetration - pen_slop).max(0.0)
            };
            biases.push(e_bias.max(pos_bias));
        }
        target_bias.push(biases);
    }

    for _iter in 0..iterations {
        for joint in joints.iter_mut() {
            if !joint.broken {
                joint.solve_velocity(bodies, dt);
            }
        }

        for (mi, m) in manifolds.iter_mut().enumerate() {
            let (ia, ib) = (m.body_a, m.body_b);
            let mu_s = m.static_friction;
            let mu_k = m.kinetic_friction;

            for (ci, cp) in m.points.iter_mut().enumerate() {
                let ra = cp.world_a - bodies[ia].position;
                let rb = cp.world_b - bodies[ib].position;
                let n = cp.normal;

                let va = bodies[ia].velocity_at_offset(ra);
                let vb = bodies[ib].velocity_at_offset(rb);
                let rv = vb - va;
                let vn = rv.dot(n);

                let inv_ma = bodies[ia].inv_mass;
                let inv_mb = bodies[ib].inv_mass;
                let rn_a = ra.cross(n);
                let rn_b = rb.cross(n);
                let k_n = inv_ma
                    + inv_mb
                    + (bodies[ia].world_inv_inertia * rn_a).cross(ra).dot(n)
                    + (bodies[ib].world_inv_inertia * rn_b).cross(rb).dot(n);
                if k_n <= 1e-14 {
                    continue;
                }

                let bias = target_bias[mi][ci];
                let dj = (-vn + bias) / k_n;
                let old_j = cp.normal_impulse;
                cp.normal_impulse = (old_j + dj).max(0.0);
                let applied_n = cp.normal_impulse - old_j;
                let impulse_n = n * applied_n;

                bodies[ia].apply_impulse_at_point(-impulse_n, ra);
                bodies[ib].apply_impulse_at_point(impulse_n, rb);

                let (t1, t2) = n.orthonormal_basis();
                let va2 = bodies[ia].velocity_at_offset(ra);
                let vb2 = bodies[ib].velocity_at_offset(rb);
                let rv2 = vb2 - va2;

                let mut jt_cand = [0.0f64; 2];
                for (ti, t) in [t1, t2].into_iter().enumerate() {
                    let vt = rv2.dot(t);
                    let rt_a = ra.cross(t);
                    let rt_b = rb.cross(t);
                    let k_t = inv_ma
                        + inv_mb
                        + (bodies[ia].world_inv_inertia * rt_a).cross(ra).dot(t)
                        + (bodies[ib].world_inv_inertia * rt_b).cross(rb).dot(t);
                    if k_t > 1e-14 {
                        jt_cand[ti] = cp.tangent_impulse[ti] - vt / k_t;
                    }
                }

                let max_static = mu_s * cp.normal_impulse;
                let max_kinetic = mu_k * cp.normal_impulse;
                let mag = (jt_cand[0] * jt_cand[0] + jt_cand[1] * jt_cand[1]).sqrt();
                let clamped = if mag > max_static && mag > 1e-12 {
                    let s = max_kinetic / mag;
                    [jt_cand[0] * s, jt_cand[1] * s]
                } else {
                    jt_cand
                };

                let d_t0 = clamped[0] - cp.tangent_impulse[0];
                let d_t1 = clamped[1] - cp.tangent_impulse[1];
                cp.tangent_impulse = clamped;
                let impulse_t = t1 * d_t0 + t2 * d_t1;
                bodies[ia].apply_impulse_at_point(-impulse_t, ra);
                bodies[ib].apply_impulse_at_point(impulse_t, rb);
            }
        }
    }
}

pub fn solve_positions(
    bodies: &mut [RigidBody],
    manifolds: &[ContactManifold],
    joints: &[Joint3D],
    iterations: u32,
) {
    let slop = 0.0005;
    let percent = 0.6;
    for _ in 0..iterations {
        for joint in joints {
            if !joint.broken {
                joint.solve_position(bodies);
            }
        }
        for m in manifolds {
            let (ia, ib) = (m.body_a, m.body_b);
            let inv_ma = bodies[ia].inv_mass;
            let inv_mb = bodies[ib].inv_mass;
            let inv_sum = inv_ma + inv_mb;
            if inv_sum <= 1e-14 {
                continue;
            }
            for cp in &m.points {
                let corr = ((cp.penetration - slop).max(0.0) * percent) / inv_sum;
                if corr <= 0.0 {
                    continue;
                }
                let delta: DVec3 = cp.normal * corr;
                bodies[ia].position -= delta * inv_ma;
                bodies[ib].position += delta * inv_mb;
            }
        }
    }
}
