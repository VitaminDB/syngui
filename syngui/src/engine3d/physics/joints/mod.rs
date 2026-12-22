use crate::engine3d::math::DVec3;
use crate::engine3d::physics::rigid::{BodyHandle, RigidBody};

#[derive(Clone, Copy, Debug)]
pub enum JointKind {
    BallSocket,
    Distance {
        rest_length: f64,
        stiffness: f64,
        damping: f64,
    },
    Hinge {
        local_axis_a: DVec3,
        local_axis_b: DVec3,
        motor_speed: f64,
        max_motor_torque: f64,
    },
    Fixed,
}

#[derive(Clone, Copy, Debug)]
pub struct Joint3D {
    pub body_a: BodyHandle,
    pub body_b: BodyHandle,
    pub local_anchor_a: DVec3,
    pub local_anchor_b: DVec3,
    pub kind: JointKind,
    pub break_force: f64,
    pub broken: bool,
}

impl Joint3D {
    pub fn ball_socket(
        body_a: BodyHandle,
        body_b: BodyHandle,
        local_anchor_a: DVec3,
        local_anchor_b: DVec3,
    ) -> Self {
        Self {
            body_a,
            body_b,
            local_anchor_a,
            local_anchor_b,
            kind: JointKind::BallSocket,
            break_force: f64::INFINITY,
            broken: false,
        }
    }

    pub fn spring_damper(
        body_a: BodyHandle,
        body_b: BodyHandle,
        local_anchor_a: DVec3,
        local_anchor_b: DVec3,
        rest_length: f64,
        stiffness: f64,
        damping: f64,
    ) -> Self {
        Self {
            body_a,
            body_b,
            local_anchor_a,
            local_anchor_b,
            kind: JointKind::Distance {
                rest_length,
                stiffness,
                damping,
            },
            break_force: f64::INFINITY,
            broken: false,
        }
    }

    pub fn apply_forces(&mut self, bodies: &mut [RigidBody]) {
        if self.broken {
            return;
        }
        let (ia, ib) = (self.body_a.0, self.body_b.0);
        if ia >= bodies.len() || ib >= bodies.len() {
            return;
        }
        if let JointKind::Distance {
            rest_length,
            stiffness,
            damping,
        } = self.kind
        {
            let ra = bodies[ia].rotation.rotate_vec3(self.local_anchor_a);
            let rb = bodies[ib].rotation.rotate_vec3(self.local_anchor_b);
            let pa = bodies[ia].position + ra;
            let pb = bodies[ib].position + rb;
            let delta = pb - pa;
            let len = delta.length();
            if len < 1e-12 {
                return;
            }
            let dir = delta / len;
            let x = len - rest_length;
            let v_rel = (bodies[ib].velocity_at_offset(rb) - bodies[ia].velocity_at_offset(ra)).dot(dir);
            let f_mag = stiffness * x + damping * v_rel;
            if f_mag.abs() > self.break_force {
                self.broken = true;
                return;
            }
            let force = dir * f_mag;
            bodies[ia].apply_force_at_point(force, pa);
            bodies[ib].apply_force_at_point(-force, pb);
        }
    }

    pub fn solve_velocity(&mut self, bodies: &mut [RigidBody], dt: f64) {
        let (ia, ib) = (self.body_a.0, self.body_b.0);
        if ia >= bodies.len() || ib >= bodies.len() {
            return;
        }
        match self.kind {
            JointKind::BallSocket | JointKind::Fixed | JointKind::Hinge { .. } => {
                let ra = bodies[ia].rotation.rotate_vec3(self.local_anchor_a);
                let rb = bodies[ib].rotation.rotate_vec3(self.local_anchor_b);
                let pa = bodies[ia].position + ra;
                let pb = bodies[ib].position + rb;
                let va = bodies[ia].velocity_at_offset(ra);
                let vb = bodies[ib].velocity_at_offset(rb);
                let err = (pb - pa) * (0.25 / dt.max(1e-6));
                let rv = vb - va + err;

                let inv_ma = bodies[ia].inv_mass;
                let inv_mb = bodies[ib].inv_mass;
                let k = inv_ma + inv_mb;
                if k > 1e-14 {
                    let j = -rv / k;
                    if j.length() / dt.max(1e-6) > self.break_force {
                        self.broken = true;
                        return;
                    }
                    bodies[ia].apply_impulse_at_point(-j, ra);
                    bodies[ib].apply_impulse_at_point(j, rb);
                }

                if let JointKind::Hinge {
                    local_axis_a,
                    motor_speed,
                    max_motor_torque,
                    ..
                } = self.kind
                {
                    if max_motor_torque > 0.0 {
                        let axis = bodies[ia].rotation.rotate_vec3(local_axis_a).normalize();
                        let rel_w = (bodies[ib].angular_velocity - bodies[ia].angular_velocity).dot(axis);
                        let dw = motor_speed - rel_w;
                        let max_j = max_motor_torque * dt;
                        let inv_ia = (bodies[ia].world_inv_inertia * axis).dot(axis);
                        let inv_ib = (bodies[ib].world_inv_inertia * axis).dot(axis);
                        let inv_sum = inv_ia + inv_ib;
                        if inv_sum > 1e-14 {
                            let ang_j = (dw / inv_sum).clamp(-max_j, max_j);
                            let imp = axis * ang_j;
                            let w_inv_a = bodies[ia].world_inv_inertia;
                            let w_inv_b = bodies[ib].world_inv_inertia;
                            bodies[ia].angular_velocity -= w_inv_a * imp;
                            bodies[ib].angular_velocity += w_inv_b * imp;
                        }
                    }
                }
            }
            JointKind::Distance { .. } => {}
        }
    }

    pub fn solve_position(&self, bodies: &mut [RigidBody]) {
        if matches!(self.kind, JointKind::Distance { .. }) {
            return;
        }
        let (ia, ib) = (self.body_a.0, self.body_b.0);
        if ia >= bodies.len() || ib >= bodies.len() {
            return;
        }
        let ra = bodies[ia].rotation.rotate_vec3(self.local_anchor_a);
        let rb = bodies[ib].rotation.rotate_vec3(self.local_anchor_b);
        let err = (bodies[ib].position + rb) - (bodies[ia].position + ra);
        let inv_ma = bodies[ia].inv_mass;
        let inv_mb = bodies[ib].inv_mass;
        let inv_sum = inv_ma + inv_mb;
        if inv_sum <= 1e-14 {
            return;
        }
        let corr = err * (0.5 / inv_sum);
        bodies[ia].position += corr * inv_ma;
        bodies[ib].position -= corr * inv_mb;
    }
}
