use crate::engine3d::math::{DMat3, DVec3};
use crate::engine3d::physics::rigid::{ColliderShape, RigidBody};

#[derive(Clone, Copy, Debug)]
pub struct ContactPoint {
    pub world_a: DVec3,
    pub world_b: DVec3,
    pub normal: DVec3,
    pub penetration: f64,
    pub normal_impulse: f64,
    pub tangent_impulse: [f64; 2],
}

#[derive(Clone, Debug)]
pub struct ContactManifold {
    pub body_a: usize,
    pub body_b: usize,
    pub points: Vec<ContactPoint>,
    pub static_friction: f64,
    pub kinetic_friction: f64,
    pub restitution: f64,
}

pub fn broadphase_pairs(bodies: &[RigidBody], dt: f64, margin: f64) -> Vec<(usize, usize)> {
    let aabbs: Vec<_> = bodies
        .iter()
        .map(|b| {
            let cur = b.shape.world_aabb(b.position, b.rotation);
            let next = b
                .shape
                .world_aabb(b.position + b.linear_velocity * dt, b.rotation);
            cur.union(&next).expand(margin)
        })
        .collect();
    let mut order: Vec<usize> = (0..bodies.len()).collect();
    order.sort_by(|&a, &b| aabbs[a].min.x.total_cmp(&aabbs[b].min.x));

    let mut pairs = Vec::new();
    for i in 0..order.len() {
        let ai = order[i];
        let a_max_x = aabbs[ai].max.x;
        for j in (i + 1)..order.len() {
            let bi = order[j];
            if aabbs[bi].min.x > a_max_x {
                break;
            }
            if bodies[ai].inv_mass == 0.0 && bodies[bi].inv_mass == 0.0 {
                continue;
            }
            if bodies[ai].sleeping && bodies[bi].sleeping {
                continue;
            }
            if aabbs[ai].overlaps(&aabbs[bi]) {
                pairs.push((ai.min(bi), ai.max(bi)));
            }
        }
    }
    pairs
}

pub fn collide_bodies(a: &RigidBody, b: &RigidBody, idx_a: usize, idx_b: usize) -> Option<ContactManifold> {
    let pts = match (&a.shape, &b.shape) {
        (ColliderShape::Plane { normal, offset }, _) => {
            collide_plane_vs_shape(*normal, *offset, b, true)
        }
        (_, ColliderShape::Plane { normal, offset }) => {
            collide_plane_vs_shape(*normal, *offset, a, false)
        }
        (ColliderShape::Sphere { radius: ra }, ColliderShape::Sphere { radius: rb }) => {
            collide_sphere_sphere(a.position, *ra, b.position, *rb)
        }
        (ColliderShape::Sphere { radius: ra }, ColliderShape::Box { half_extents: hb }) => {
            collide_sphere_box(a.position, *ra, b.position, b.rotation, *hb, false)
        }
        (ColliderShape::Box { half_extents: ha }, ColliderShape::Sphere { radius: rb }) => {
            collide_sphere_box(b.position, *rb, a.position, a.rotation, *ha, true)
        }
        (ColliderShape::Box { half_extents: ha }, ColliderShape::Box { half_extents: hb }) => {
            collide_box_box(a.position, a.rotation, *ha, b.position, b.rotation, *hb)
        }
        _ => collide_gjk_epa(a, b),
    };

    if pts.is_empty() {
        return None;
    }

    Some(ContactManifold {
        body_a: idx_a,
        body_b: idx_b,
        points: pts,
        static_friction: (a.material.static_friction * b.material.static_friction).sqrt(),
        kinetic_friction: (a.material.kinetic_friction * b.material.kinetic_friction).sqrt(),
        restitution: a.material.restitution.max(b.material.restitution),
    })
}

fn collide_plane_vs_shape(
    plane_n: DVec3,
    plane_off: f64,
    body: &RigidBody,
    plane_is_a: bool,
) -> Vec<ContactPoint> {
    let n_plane = plane_n.normalize_or(DVec3::Y);
    let mut out = Vec::new();
    let push_pt = |out: &mut Vec<ContactPoint>, world_pt: DVec3, dist: f64| {
        if dist < 0.0 {
            let pen = -dist;
            let on_plane = world_pt + n_plane * pen;
            if plane_is_a {
                out.push(ContactPoint {
                    world_a: on_plane,
                    world_b: world_pt,
                    normal: n_plane,
                    penetration: pen,
                    normal_impulse: 0.0,
                    tangent_impulse: [0.0, 0.0],
                });
            } else {
                out.push(ContactPoint {
                    world_a: world_pt,
                    world_b: on_plane,
                    normal: -n_plane,
                    penetration: pen,
                    normal_impulse: 0.0,
                    tangent_impulse: [0.0, 0.0],
                });
            }
        }
    };

    match &body.shape {
        ColliderShape::Sphere { radius: r } => {
            let bottom = body.position - n_plane * *r;
            let dist = bottom.dot(n_plane) - plane_off;
            push_pt(&mut out, bottom, dist);
        }
        ColliderShape::Box { half_extents: h } => {
            let signs = [-1.0, 1.0];
            for &sx in &signs {
                for &sy in &signs {
                    for &sz in &signs {
                        let local = DVec3::new(sx * h.x, sy * h.y, sz * h.z);
                        let wp = body.position + body.rotation.rotate_vec3(local);
                        let dist = wp.dot(n_plane) - plane_off;
                        push_pt(&mut out, wp, dist);
                    }
                }
            }
        }
        ColliderShape::Capsule {
            radius: r,
            half_height: hh,
        } => {
            let axis = body.rotation.rotate_vec3(DVec3::new(0.0, *hh, 0.0));
            for end in [body.position + axis, body.position - axis] {
                let bottom = end - n_plane * *r;
                let dist = bottom.dot(n_plane) - plane_off;
                push_pt(&mut out, bottom, dist);
            }
        }
        ColliderShape::Cylinder {
            radius: r,
            half_height: hh,
        } => {
            for sy in [-1.0, 1.0] {
                for k in 0..8 {
                    let ang = (k as f64 / 8.0) * std::f64::consts::TAU;
                    let local = DVec3::new(ang.cos() * *r, sy * *hh, ang.sin() * *r);
                    let wp = body.position + body.rotation.rotate_vec3(local);
                    let dist = wp.dot(n_plane) - plane_off;
                    push_pt(&mut out, wp, dist);
                }
            }
        }
        ColliderShape::ConvexHull(hull) => {
            for &v in &hull.vertices {
                let wp = body.position + body.rotation.rotate_vec3(v);
                let dist = wp.dot(n_plane) - plane_off;
                push_pt(&mut out, wp, dist);
            }
            if out.len() > 8 {
                out.sort_by(|x, y| y.penetration.total_cmp(&x.penetration));
                out.truncate(8);
            }
        }
        ColliderShape::Plane { .. } => {}
    }
    out
}

fn collide_sphere_sphere(pa: DVec3, ra: f64, pb: DVec3, rb: f64) -> Vec<ContactPoint> {
    let delta = pb - pa;
    let dist_sq = delta.length_sq();
    let r_sum = ra + rb;
    if dist_sq >= r_sum * r_sum {
        return Vec::new();
    }
    let dist = dist_sq.sqrt();
    let n = if dist > 1e-12 { delta / dist } else { DVec3::Y };
    vec![ContactPoint {
        world_a: pa + n * ra,
        world_b: pb - n * rb,
        normal: n,
        penetration: r_sum - dist,
        normal_impulse: 0.0,
        tangent_impulse: [0.0, 0.0],
    }]
}

fn collide_sphere_box(
    ps: DVec3,
    rs: f64,
    pb: DVec3,
    rb: crate::engine3d::math::DQuat,
    hb: DVec3,
    flip: bool,
) -> Vec<ContactPoint> {
    let rel = rb.conjugate().rotate_vec3(ps - pb);
    let closest = DVec3::new(
        rel.x.clamp(-hb.x, hb.x),
        rel.y.clamp(-hb.y, hb.y),
        rel.z.clamp(-hb.z, hb.z),
    );
    let diff = rel - closest;
    let d2 = diff.length_sq();
    if d2 >= rs * rs {
        return Vec::new();
    }
    let (local_n, pen, local_box_pt) = if d2 > 1e-14 {
        let d = d2.sqrt();
        (diff / d, rs - d, closest)
    } else {
        let dx = hb.x - rel.x.abs();
        let dy = hb.y - rel.y.abs();
        let dz = hb.z - rel.z.abs();
        if dx <= dy && dx <= dz {
            let s = if rel.x >= 0.0 { 1.0 } else { -1.0 };
            (DVec3::new(s, 0.0, 0.0), rs + dx, DVec3::new(s * hb.x, rel.y, rel.z))
        } else if dy <= dz {
            let s = if rel.y >= 0.0 { 1.0 } else { -1.0 };
            (DVec3::new(0.0, s, 0.0), rs + dy, DVec3::new(rel.x, s * hb.y, rel.z))
        } else {
            let s = if rel.z >= 0.0 { 1.0 } else { -1.0 };
            (DVec3::new(0.0, 0.0, s), rs + dz, DVec3::new(rel.x, rel.y, s * hb.z))
        }
    };
    let n_box_to_sphere = rb.rotate_vec3(local_n).normalize();
    let world_box = pb + rb.rotate_vec3(local_box_pt);
    let world_sph = ps - n_box_to_sphere * rs;
    if flip {
        vec![ContactPoint {
            world_a: world_box,
            world_b: world_sph,
            normal: n_box_to_sphere,
            penetration: pen,
            normal_impulse: 0.0,
            tangent_impulse: [0.0, 0.0],
        }]
    } else {
        vec![ContactPoint {
            world_a: world_sph,
            world_b: world_box,
            normal: -n_box_to_sphere,
            penetration: pen,
            normal_impulse: 0.0,
            tangent_impulse: [0.0, 0.0],
        }]
    }
}

fn collide_box_box(
    pa: DVec3,
    qa: crate::engine3d::math::DQuat,
    ha: DVec3,
    pb: DVec3,
    qb: crate::engine3d::math::DQuat,
    hb: DVec3,
) -> Vec<ContactPoint> {
    let ra = DMat3::from_quat(qa);
    let rb = DMat3::from_quat(qb);
    let axes_a = [ra.col(0), ra.col(1), ra.col(2)];
    let axes_b = [rb.col(0), rb.col(1), rb.col(2)];
    let t = pb - pa;

    let mut min_pen = f64::INFINITY;
    let mut best_axis = DVec3::Y;
    let mut best_is_a = true;

    let project_box = |axes: &[DVec3; 3], h: DVec3, axis: DVec3| -> f64 {
        axes[0].dot(axis).abs() * h.x
            + axes[1].dot(axis).abs() * h.y
            + axes[2].dot(axis).abs() * h.z
    };

    for i in 0..3 {
        let axis = axes_a[i];
        let proj = project_box(&axes_a, ha, axis) + project_box(&axes_b, hb, axis);
        let dist = t.dot(axis).abs();
        let pen = proj - dist;
        if pen <= 0.0 {
            return Vec::new();
        }
        if pen < min_pen {
            min_pen = pen;
            best_axis = if t.dot(axis) >= 0.0 { axis } else { -axis };
            best_is_a = true;
        }
    }

    for i in 0..3 {
        let axis = axes_b[i];
        let proj = project_box(&axes_a, ha, axis) + project_box(&axes_b, hb, axis);
        let dist = t.dot(axis).abs();
        let pen = proj - dist;
        if pen <= 0.0 {
            return Vec::new();
        }
        if pen < min_pen {
            min_pen = pen;
            best_axis = if t.dot(axis) >= 0.0 { axis } else { -axis };
            best_is_a = false;
        }
    }

    for i in 0..3 {
        for j in 0..3 {
            let cross = axes_a[i].cross(axes_b[j]);
            let len = cross.length();
            if len < 1e-6 {
                continue;
            }
            let axis = cross / len;
            let proj = project_box(&axes_a, ha, axis) + project_box(&axes_b, hb, axis);
            let dist = t.dot(axis).abs();
            let pen = proj - dist;
            if pen <= 0.0 {
                return Vec::new();
            }
            if pen < min_pen * 0.98 {
                min_pen = pen;
                best_axis = if t.dot(axis) >= 0.0 { axis } else { -axis };
                best_is_a = true;
            }
        }
    }

    let mut contacts = Vec::new();
    let collect_corners = |pos: DVec3,
                           rot: crate::engine3d::math::DQuat,
                           h: DVec3,
                           other_pos: DVec3,
                           other_rot: crate::engine3d::math::DQuat,
                           other_h: DVec3,
                           normal_a_to_b: DVec3,
                           from_b: bool,
                           out: &mut Vec<ContactPoint>| {
        for sx in [-1.0, 1.0] {
            for sy in [-1.0, 1.0] {
                for sz in [-1.0, 1.0] {
                    let wp = pos + rot.rotate_vec3(DVec3::new(sx * h.x, sy * h.y, sz * h.z));
                    let in_other = other_rot.conjugate().rotate_vec3(wp - other_pos);
                    let margin = 1e-3;
                    if in_other.x.abs() <= other_h.x + margin
                        && in_other.y.abs() <= other_h.y + margin
                        && in_other.z.abs() <= other_h.z + margin
                    {
                        let pen = (other_h.x - in_other.x.abs())
                            .min(other_h.y - in_other.y.abs())
                            .min(other_h.z - in_other.z.abs())
                            .max(0.0);
                        if pen > 1e-6 {
                            let (wa, wb) = if from_b {
                                (wp + normal_a_to_b * pen, wp)
                            } else {
                                (wp, wp - normal_a_to_b * pen)
                            };
                            out.push(ContactPoint {
                                world_a: wa,
                                world_b: wb,
                                normal: normal_a_to_b,
                                penetration: pen.min(min_pen),
                                normal_impulse: 0.0,
                                tangent_impulse: [0.0, 0.0],
                            });
                        }
                    }
                }
            }
        }
    };

    if best_is_a {
        collect_corners(pb, qb, hb, pa, qa, ha, best_axis, true, &mut contacts);
    }
    if contacts.is_empty() {
        collect_corners(pa, qa, ha, pb, qb, hb, best_axis, false, &mut contacts);
    }
    if contacts.is_empty() {
        let sa = pa + qa.rotate_vec3(ColliderShape::Box { half_extents: ha }.support_local(qa.conjugate().rotate_vec3(best_axis)));
        let sb = pb + qb.rotate_vec3(ColliderShape::Box { half_extents: hb }.support_local(qb.conjugate().rotate_vec3(-best_axis)));
        let mid = (sa + sb) * 0.5;
        contacts.push(ContactPoint {
            world_a: mid + best_axis * (min_pen * 0.5),
            world_b: mid - best_axis * (min_pen * 0.5),
            normal: best_axis,
            penetration: min_pen,
            normal_impulse: 0.0,
            tangent_impulse: [0.0, 0.0],
        });
    }
    if contacts.len() > 4 {
        contacts.sort_by(|x, y| y.penetration.total_cmp(&x.penetration));
        contacts.truncate(4);
    }
    contacts
}

#[derive(Clone, Copy)]
struct SupPt {
    p: DVec3,
    a: DVec3,
    b: DVec3,
}

fn minkowski_support(a: &RigidBody, b: &RigidBody, dir: DVec3) -> SupPt {
    let d = dir.normalize_or(DVec3::X);
    let sa = a.position + a.rotation.rotate_vec3(a.shape.support_local(a.rotation.conjugate().rotate_vec3(d)));
    let sb = b.position + b.rotation.rotate_vec3(b.shape.support_local(b.rotation.conjugate().rotate_vec3(-d)));
    SupPt { p: sa - sb, a: sa, b: sb }
}

fn collide_gjk_epa(a: &RigidBody, b: &RigidBody) -> Vec<ContactPoint> {
    let mut dir = (b.position - a.position).normalize_or(DVec3::X);
    let s0 = minkowski_support(a, b, dir);
    let mut simplex = vec![s0];
    dir = -s0.p;

    let mut hit = false;
    for _ in 0..40 {
        if dir.length_sq() < 1e-18 {
            hit = true;
            break;
        }
        let s = minkowski_support(a, b, dir);
        if s.p.dot(dir) <= 0.0 {
            return Vec::new();
        }
        simplex.push(s);
        if update_simplex(&mut simplex, &mut dir) {
            hit = true;
            break;
        }
    }
    if !hit {
        return Vec::new();
    }
    epa_contact(a, b, simplex)
}

fn update_simplex(s: &mut Vec<SupPt>, dir: &mut DVec3) -> bool {
    match s.len() {
        2 => {
            let a = s[1].p;
            let b = s[0].p;
            let ab = b - a;
            let ao = -a;
            *dir = ab.cross(ao).cross(ab);
            false
        }
        3 => {
            let a = s[2].p;
            let b = s[1].p;
            let c = s[0].p;
            let ab = b - a;
            let ac = c - a;
            let ao = -a;
            let abc = ab.cross(ac);
            if abc.cross(ac).dot(ao) > 0.0 {
                s.remove(1);
                *dir = ac.cross(ao).cross(ac);
            } else if ab.cross(abc).dot(ao) > 0.0 {
                s.remove(0);
                *dir = ab.cross(ao).cross(ab);
            } else if abc.dot(ao) > 0.0 {
                *dir = abc;
            } else {
                s.swap(0, 1);
                *dir = -abc;
            }
            false
        }
        4 => {
            let a = s[3].p;
            let b = s[2].p;
            let c = s[1].p;
            let d = s[0].p;
            let ab = b - a;
            let ac = c - a;
            let ad = d - a;
            let ao = -a;
            let abc = ab.cross(ac);
            let acd = ac.cross(ad);
            let adb = ad.cross(ab);
            if abc.dot(ao) > 0.0 {
                s.remove(0);
                *dir = abc;
                false
            } else if acd.dot(ao) > 0.0 {
                s.remove(2);
                *dir = acd;
                false
            } else if adb.dot(ao) > 0.0 {
                s.remove(1);
                *dir = adb;
                false
            } else {
                true
            }
        }
        _ => false,
    }
}

fn epa_contact(a: &RigidBody, b: &RigidBody, mut verts: Vec<SupPt>) -> Vec<ContactPoint> {
    let dirs = [DVec3::X, DVec3::Y, DVec3::Z, -DVec3::X, -DVec3::Y, -DVec3::Z];
    let mut k = 0;
    while verts.len() < 4 && k < dirs.len() {
        verts.push(minkowski_support(a, b, dirs[k]));
        k += 1;
    }
    if verts.len() < 4 {
        return Vec::new();
    }

    let mut faces: Vec<[usize; 3]> = vec![[0, 1, 2], [0, 3, 1], [0, 2, 3], [1, 3, 2]];
    let center = (verts[0].p + verts[1].p + verts[2].p + verts[3].p) * 0.25;
    for f in &mut faces {
        let n = (verts[f[1]].p - verts[f[0]].p).cross(verts[f[2]].p - verts[f[0]].p);
        if (verts[f[0]].p - center).dot(n) < 0.0 {
            f.swap(1, 2);
        }
    }

    let mut best_n = DVec3::Y;
    let mut best_dist = f64::INFINITY;
    let mut best_face = [0usize; 3];

    for _ in 0..24 {
        best_dist = f64::INFINITY;
        for &f in &faces {
            let n = (verts[f[1]].p - verts[f[0]].p)
                .cross(verts[f[2]].p - verts[f[0]].p)
                .normalize_or(DVec3::Y);
            let d = n.dot(verts[f[0]].p).abs();
            if d < best_dist {
                best_dist = d;
                best_n = if n.dot(verts[f[0]].p) >= 0.0 { n } else { -n };
                best_face = f;
            }
        }
        let sup = minkowski_support(a, b, best_n);
        let sup_d = sup.p.dot(best_n);
        if sup_d - best_dist < 1e-5 {
            break;
        }
        let new_idx = verts.len();
        verts.push(sup);
        let mut horizon = Vec::new();
        let mut keep = Vec::new();
        for f in faces {
            let n = (verts[f[1]].p - verts[f[0]].p).cross(verts[f[2]].p - verts[f[0]].p);
            if (sup.p - verts[f[0]].p).dot(n) > 0.0 {
                for e in 0..3 {
                    let edge = (f[e], f[(e + 1) % 3]);
                    if let Some(pos) = horizon.iter().position(|&(u, v)| u == edge.1 && v == edge.0) {
                        horizon.swap_remove(pos);
                    } else {
                        horizon.push(edge);
                    }
                }
            } else {
                keep.push(f);
            }
        }
        for (u, v) in horizon {
            keep.push([u, v, new_idx]);
        }
        faces = keep;
        if faces.is_empty() {
            break;
        }
    }

    let wa = (verts[best_face[0]].a + verts[best_face[1]].a + verts[best_face[2]].a) / 3.0;
    let wb = (verts[best_face[0]].b + verts[best_face[1]].b + verts[best_face[2]].b) / 3.0;
    let n = if (b.position - a.position).dot(best_n) >= 0.0 {
        best_n
    } else {
        -best_n
    };
    vec![ContactPoint {
        world_a: wa,
        world_b: wb,
        normal: n,
        penetration: best_dist.max(1e-5),
        normal_impulse: 0.0,
        tangent_impulse: [0.0, 0.0],
    }]
}

pub fn compute_ccd_toi(body: &RigidBody, other: &RigidBody, dt: f64) -> Option<f64> {
    if !body.ccd_enabled || body.inv_mass <= 0.0 {
        return None;
    }
    let rel_v = body.linear_velocity - other.linear_velocity;
    let speed = rel_v.length();
    if speed * dt < 0.02 {
        return None;
    }
    let steps = 16;
    let mut lo = 0.0f64;
    let mut hi = 1.0f64;
    let mut hit = false;
    let mut probe_a = body.clone();
    let mut probe_b = other.clone();
    for s in 1..=steps {
        let frac = s as f64 / steps as f64;
        probe_a.position = body.position + body.linear_velocity * (dt * frac);
        probe_b.position = other.position + other.linear_velocity * (dt * frac);
        if collide_bodies(&probe_a, &probe_b, 0, 1).is_some() {
            hi = frac;
            lo = (s - 1) as f64 / steps as f64;
            hit = true;
            break;
        }
    }
    if !hit {
        return None;
    }
    for _ in 0..8 {
        let mid = 0.5 * (lo + hi);
        probe_a.position = body.position + body.linear_velocity * (dt * mid);
        probe_b.position = other.position + other.linear_velocity * (dt * mid);
        if collide_bodies(&probe_a, &probe_b, 0, 1).is_some() {
            hi = mid;
        } else {
            lo = mid;
        }
    }
    Some(hi)
}
