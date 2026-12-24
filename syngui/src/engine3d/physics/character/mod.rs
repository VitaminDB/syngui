use crate::engine3d::math::{Aabb, Vec3};

#[derive(Clone, Copy, Debug)]
pub struct CharacterConfig {
    pub radius: f32,
    pub stand_height: f32,
    pub crouch_height: f32,
    pub stand_eye_height: f32,
    pub crouch_eye_height: f32,
    pub step_height: f32,
    pub max_slope_cos: f32,
}

impl Default for CharacterConfig {
    fn default() -> Self {
        Self {
            radius: 0.40,
            stand_height: 1.82,
            crouch_height: 1.18,
            stand_eye_height: 1.62,
            crouch_eye_height: 1.02,
            step_height: 0.78,
            max_slope_cos: 0.70,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct CharacterCapsule {
    pub feet_pos: Vec3,
    pub velocity: Vec3,
    pub height: f32,
    pub grounded: bool,
    pub crouching: bool,
    pub config: CharacterConfig,
}

#[derive(Clone, Copy, Debug)]
pub struct StaticColliderBox {
    pub aabb: Aabb,
    pub penetration_resistance: f32,
    pub surface_kind: u8,
}

impl CharacterCapsule {
    pub fn new(feet_pos: Vec3, config: CharacterConfig) -> Self {
        Self {
            feet_pos,
            velocity: Vec3::ZERO,
            height: config.stand_height,
            grounded: false,
            crouching: false,
            config,
        }
    }

    pub fn eye_position(&self) -> Vec3 {
        let t = ((self.height - self.config.crouch_height)
            / (self.config.stand_height - self.config.crouch_height).max(1e-4))
        .clamp(0.0, 1.0);
        let eye_h = self.config.crouch_eye_height
            + (self.config.stand_eye_height - self.config.crouch_eye_height) * t;
        Vec3::new(self.feet_pos.x, self.feet_pos.y + eye_h, self.feet_pos.z)
    }

    pub fn bounds(&self) -> Aabb {
        let r = self.config.radius;
        Aabb::new(
            Vec3::new(self.feet_pos.x - r, self.feet_pos.y, self.feet_pos.z - r),
            Vec3::new(
                self.feet_pos.x + r,
                self.feet_pos.y + self.height,
                self.feet_pos.z + r,
            ),
        )
    }

    pub fn can_stand(&self, world_boxes: &[StaticColliderBox]) -> bool {
        let r = self.config.radius * 0.96;
        let test = Aabb::new(
            Vec3::new(self.feet_pos.x - r, self.feet_pos.y + 0.05, self.feet_pos.z - r),
            Vec3::new(
                self.feet_pos.x + r,
                self.feet_pos.y + self.config.stand_height,
                self.feet_pos.z + r,
            ),
        );
        !world_boxes.iter().any(|b| aabb_overlaps(test, b.aabb))
    }

    pub fn set_crouch(&mut self, want_crouch: bool, dt: f32, world_boxes: &[StaticColliderBox]) {
        let target_crouch = if want_crouch {
            true
        } else {
            !self.can_stand(world_boxes)
        };
        self.crouching = target_crouch;
        let target_h = if target_crouch {
            self.config.crouch_height
        } else {
            self.config.stand_height
        };
        let blend = (dt * 12.0).clamp(0.0, 1.0);
        self.height += (target_h - self.height) * blend;
    }

    pub fn move_and_slide(&mut self, dt: f32, world_boxes: &[StaticColliderBox]) {
        let prev_grounded = self.grounded;
        let pos = self.feet_pos;
        let orig_vel = self.velocity;
        let mut vel = orig_vel;

        let disp_xz = Vec3::new(orig_vel.x * dt, 0.0, orig_vel.z * dt);
        let mut horiz_pos = Vec3::new(pos.x + disp_xz.x, pos.y, pos.z + disp_xz.z);
        let mut hit_wall = false;
        resolve_horizontal(&mut horiz_pos, &mut vel, self.config.radius, self.height, world_boxes, &mut hit_wall);

        let can_step = prev_grounded
            || (orig_vel.y <= 0.5
                && find_floor_below(pos, self.config.radius, 0.08, world_boxes).is_some());

        if hit_wall && can_step && self.config.step_height > 0.01 {
            let disp_len = (disp_xz.x * disp_xz.x + disp_xz.z * disp_xz.z).sqrt();
            let probe_min = 0.06f32;
            let probe_disp = if disp_len > 1e-5 && disp_len < probe_min {
                let s = probe_min / disp_len;
                Vec3::new(disp_xz.x * s, 0.0, disp_xz.z * s)
            } else {
                disp_xz
            };

            let probe_aabb = Aabb::new(
                Vec3::new(
                    pos.x + probe_disp.x - self.config.radius,
                    pos.y + 0.02,
                    pos.z + probe_disp.z - self.config.radius,
                ),
                Vec3::new(
                    pos.x + probe_disp.x + self.config.radius,
                    pos.y + self.config.step_height + 0.02,
                    pos.z + probe_disp.z + self.config.radius,
                ),
            );
            let mut max_step_top: Option<f32> = None;
            for b in world_boxes {
                if aabb_overlaps(probe_aabb, b.aabb)
                    && b.aabb.max.y > pos.y + 0.01
                    && b.aabb.max.y <= pos.y + self.config.step_height + 0.02
                {
                    max_step_top = Some(match max_step_top {
                        Some(cur) => cur.max(b.aabb.max.y),
                        None => b.aabb.max.y,
                    });
                }
            }
            let try_lift_y = match max_step_top {
                Some(top) => top + 0.02,
                None => pos.y + self.config.step_height + 0.01,
            };

            let mut stepped = Vec3::new(pos.x + probe_disp.x, try_lift_y, pos.z + probe_disp.z);
            let mut step_vel = orig_vel;
            let mut step_hit = false;
            resolve_horizontal(
                &mut stepped,
                &mut step_vel,
                self.config.radius,
                self.height,
                world_boxes,
                &mut step_hit,
            );
            let step_dist2 = (stepped.x - pos.x).powi(2) + (stepped.z - pos.z).powi(2);
            let base_dist2 = (horiz_pos.x - pos.x).powi(2) + (horiz_pos.z - pos.z).powi(2);
            let headroom_ok = !world_boxes.iter().any(|b| {
                aabb_overlaps(
                    capsule_aabb(stepped, self.config.radius * 0.96, self.height),
                    b.aabb,
                )
            });
            if step_dist2 > base_dist2 + 1e-8 && headroom_ok {
                let floor_y = find_floor_below(
                    stepped,
                    self.config.radius * 1.05,
                    (try_lift_y - pos.y) + 0.08,
                    world_boxes,
                );
                if let Some(fy) = floor_y {
                    if fy > pos.y + 0.005 && fy <= pos.y + self.config.step_height + 0.02 {
                        let actual_x = if disp_len > 1e-5 && disp_len < probe_min {
                            pos.x + (stepped.x - pos.x) * (disp_len / probe_min).clamp(0.40, 1.0)
                        } else {
                            stepped.x
                        };
                        let actual_z = if disp_len > 1e-5 && disp_len < probe_min {
                            pos.z + (stepped.z - pos.z) * (disp_len / probe_min).clamp(0.40, 1.0)
                        } else {
                            stepped.z
                        };
                        let landed = Vec3::new(actual_x, fy, actual_z);
                        let land_clear = !world_boxes.iter().any(|b| {
                            aabb_overlaps(
                                Aabb::new(
                                    Vec3::new(
                                        landed.x - self.config.radius * 0.96,
                                        landed.y + 0.04,
                                        landed.z - self.config.radius * 0.96,
                                    ),
                                    Vec3::new(
                                        landed.x + self.config.radius * 0.96,
                                        landed.y + self.height - 0.02,
                                        landed.z + self.config.radius * 0.96,
                                    ),
                                ),
                                b.aabb,
                            )
                        });
                        if land_clear {
                            horiz_pos = landed;
                            vel = step_vel;
                        }
                    }
                }
            }
        }

        let landing_ref_y = self.feet_pos.y.max(horiz_pos.y);
        let mut pos = horiz_pos;
        pos.y += vel.y * dt;
        let mut grounded = false;

        let cap = capsule_aabb(pos, self.config.radius, self.height);
        for b in world_boxes {
            if !aabb_overlaps(cap, b.aabb) {
                continue;
            }
            if vel.y <= 0.0 && landing_ref_y >= b.aabb.max.y - 0.35 {
                pos.y = pos.y.max(b.aabb.max.y);
                vel.y = 0.0;
                grounded = true;
            } else if vel.y > 0.0 && self.feet_pos.y + self.height <= b.aabb.min.y + 0.25 {
                pos.y = b.aabb.min.y - self.height;
                vel.y = 0.0;
            }
        }

        if !grounded && vel.y <= 0.0 {
            if let Some(fy) = find_floor_below(pos, self.config.radius * 1.02, 0.06, world_boxes) {
                if (pos.y - fy).abs() <= 0.06 {
                    pos.y = fy;
                    vel.y = 0.0;
                    grounded = true;
                }
            }
        }

        self.feet_pos = pos;
        self.velocity = vel;
        self.grounded = grounded;
    }
}

fn capsule_aabb(feet: Vec3, radius: f32, height: f32) -> Aabb {
    Aabb::new(
        Vec3::new(feet.x - radius, feet.y, feet.z - radius),
        Vec3::new(feet.x + radius, feet.y + height, feet.z + radius),
    )
}

fn aabb_overlaps(a: Aabb, b: Aabb) -> bool {
    a.min.x < b.max.x
        && a.max.x > b.min.x
        && a.min.y < b.max.y
        && a.max.y > b.min.y
        && a.min.z < b.max.z
        && a.max.z > b.min.z
}

fn resolve_horizontal(
    pos: &mut Vec3,
    vel: &mut Vec3,
    radius: f32,
    height: f32,
    boxes: &[StaticColliderBox],
    hit_wall: &mut bool,
) {
    for _ in 0..4 {
        let mut moved = false;
        let cap = Aabb::new(
            Vec3::new(pos.x - radius, pos.y + 0.04, pos.z - radius),
            Vec3::new(pos.x + radius, pos.y + height - 0.02, pos.z + radius),
        );
        for b in boxes {
            if !aabb_overlaps(cap, b.aabb) {
                continue;
            }
            let cx = pos.x.clamp(b.aabb.min.x, b.aabb.max.x);
            let cz = pos.z.clamp(b.aabb.min.z, b.aabb.max.z);
            let dx = pos.x - cx;
            let dz = pos.z - cz;
            let dist2 = dx * dx + dz * dz;
            if dist2 >= radius * radius {
                continue;
            }
            *hit_wall = true;
            if dist2 > 1e-8 {
                let d = dist2.sqrt();
                let nx = dx / d;
                let nz = dz / d;
                let push = radius - d + 1e-4;
                pos.x += nx * push;
                pos.z += nz * push;
                let vn = vel.x * nx + vel.z * nz;
                if vn < 0.0 {
                    vel.x -= nx * vn;
                    vel.z -= nz * vn;
                }
            } else {
                let ox_l = (pos.x + radius) - b.aabb.min.x;
                let ox_r = b.aabb.max.x - (pos.x - radius);
                let oz_l = (pos.z + radius) - b.aabb.min.z;
                let oz_r = b.aabb.max.z - (pos.z - radius);
                let min_o = ox_l.min(ox_r).min(oz_l).min(oz_r);
                if (min_o - ox_l).abs() < 1e-5 {
                    pos.x -= ox_l + 1e-4;
                    vel.x = vel.x.min(0.0);
                } else if (min_o - ox_r).abs() < 1e-5 {
                    pos.x += ox_r + 1e-4;
                    vel.x = vel.x.max(0.0);
                } else if (min_o - oz_l).abs() < 1e-5 {
                    pos.z -= oz_l + 1e-4;
                    vel.z = vel.z.min(0.0);
                } else {
                    pos.z += oz_r + 1e-4;
                    vel.z = vel.z.max(0.0);
                }
            }
            moved = true;
        }
        if !moved {
            break;
        }
    }
}

fn find_floor_below(
    pos: Vec3,
    radius: f32,
    max_drop: f32,
    boxes: &[StaticColliderBox],
) -> Option<f32> {
    let r = radius * 0.92;
    let probe = Aabb::new(
        Vec3::new(pos.x - r, pos.y - max_drop, pos.z - r),
        Vec3::new(pos.x + r, pos.y + 0.05, pos.z + r),
    );
    let mut best: Option<f32> = None;
    for b in boxes {
        if aabb_overlaps(probe, b.aabb) && b.aabb.max.y <= pos.y + 0.06 {
            best = Some(match best {
                Some(cur) => cur.max(b.aabb.max.y),
                None => b.aabb.max.y,
            });
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capsule_climbs_stairs_smoothly_at_high_fps() {
        let mut boxes = vec![StaticColliderBox {
            aabb: Aabb::new(Vec3::new(-10.0, -0.5, -10.0), Vec3::new(10.0, 0.0, 10.0)),
            penetration_resistance: 1.0,
            surface_kind: 0,
        }];
        for s in 0..4 {
            let y1 = (s + 1) as f32 * 0.30;
            let za = 1.0 + s as f32 * 0.50;
            let zb = 1.0 + (s + 1) as f32 * 0.50 + 0.04;
            boxes.push(StaticColliderBox {
                aabb: Aabb::new(Vec3::new(-3.0, 0.0, za), Vec3::new(3.0, y1, zb)),
                penetration_resistance: 1.0,
                surface_kind: 0,
            });
        }
        boxes.push(StaticColliderBox {
            aabb: Aabb::new(Vec3::new(-3.0, 0.0, 3.0), Vec3::new(3.0, 1.2, 8.0)),
            penetration_resistance: 1.0,
            surface_kind: 0,
        });

        let mut cap = CharacterCapsule::new(Vec3::new(0.0, 0.0, 0.0), CharacterConfig::default());
        cap.grounded = true;
        let dt = 1.0 / 240.0;
        for _ in 0..360 {
            cap.velocity.z = 3.5;
            cap.velocity.y -= 18.5 * dt;
            cap.move_and_slide(dt, &boxes);
        }
        assert!(
            cap.feet_pos.z > 3.5 && (cap.feet_pos.y - 1.2).abs() < 0.03,
            "failed to climb stairs: pos={:?} grounded={}",
            cap.feet_pos,
            cap.grounded
        );
    }

    #[test]
    fn capsule_climbs_tall_step_automatically() {
        let boxes = vec![
            StaticColliderBox {
                aabb: Aabb::new(Vec3::new(-10.0, -0.5, -10.0), Vec3::new(10.0, 0.0, 10.0)),
                penetration_resistance: 1.0,
                surface_kind: 0,
            },
            StaticColliderBox {
                aabb: Aabb::new(Vec3::new(-3.0, 0.0, 1.0), Vec3::new(3.0, 0.70, 5.0)),
                penetration_resistance: 1.0,
                surface_kind: 0,
            },
        ];
        let mut cap = CharacterCapsule::new(Vec3::new(0.0, 0.0, 0.0), CharacterConfig::default());
        cap.grounded = true;
        let dt = 1.0 / 240.0;
        for _ in 0..240 {
            cap.velocity.z = 3.2;
            cap.velocity.y -= 18.5 * dt;
            cap.move_and_slide(dt, &boxes);
        }
        assert!(
            cap.feet_pos.z > 2.0 && (cap.feet_pos.y - 0.70).abs() < 0.03,
            "failed to climb 0.70m step: pos={:?} grounded={}",
            cap.feet_pos,
            cap.grounded
        );
    }
}
