use crate::engine3d::geometry::{Mesh3D, Vertex3D};
use crate::engine3d::math::{DVec3, Vec2, Vec3};

pub const CLOTH_XPBD_WGSL: &str = r#"
struct ClothParams {
    dt: f32,
    damping: f32,
    air_density: f32,
    count: u32,
    gravity: vec4<f32>,
    wind: vec4<f32>,
};

@group(0) @binding(0) var<uniform> u_cloth: ClothParams;
@group(0) @binding(1) var<storage, read_write> pos: array<vec4<f32>>;
@group(0) @binding(2) var<storage, read_write> prev_pos: array<vec4<f32>>;
@group(0) @binding(3) var<storage, read_write> vel: array<vec4<f32>>;

@compute @workgroup_size(64, 1, 1)
fn cs_cloth_predict(@builtin(global_invocation_id) gid: vec3<u32>) {
    let i = gid.x;
    if i >= u_cloth.count {
        return;
    }
    let inv_m = pos[i].w;
    if inv_m <= 0.0 {
        return;
    }
    let p = pos[i].xyz;
    prev_pos[i] = vec4<f32>(p, inv_m);
    var v = vel[i].xyz + u_cloth.gravity.xyz * u_cloth.dt;
    v *= max(0.0, 1.0 - u_cloth.damping * u_cloth.dt);
    pos[i] = vec4<f32>(p + v * u_cloth.dt, inv_m);
    vel[i] = vec4<f32>(v, 0.0);
}
"#;

#[derive(Clone, Copy, Debug)]
struct DistConstraint {
    a: usize,
    b: usize,
    rest_len: f64,
    compliance: f64,
}

#[derive(Clone, Debug)]
pub struct ClothSim {
    pub nx: usize,
    pub ny: usize,
    pub positions: Vec<DVec3>,
    pub prev_positions: Vec<DVec3>,
    pub velocities: Vec<DVec3>,
    pub inv_masses: Vec<f64>,
    pub triangles: Vec<[u32; 3]>,
    pub uvs: Vec<Vec2>,
    constraints: Vec<DistConstraint>,
    pub air_density: f64,
    pub drag_coeff: f64,
    pub lift_coeff: f64,
}

impl ClothSim {
    pub fn grid(
        nx: usize,
        ny: usize,
        width: f64,
        height: f64,
        origin: DVec3,
        area_density_kg_m2: f64,
        stretch_compliance: f64,
        bend_compliance: f64,
    ) -> Self {
        let nx = nx.max(2);
        let ny = ny.max(2);
        let count = nx * ny;
        let dx = width / (nx - 1) as f64;
        let dy = height / (ny - 1) as f64;
        let cell_mass = area_density_kg_m2 * dx * dy;
        let inv_m = 1.0 / cell_mass.max(1e-6);

        let mut positions = Vec::with_capacity(count);
        let mut uvs = Vec::with_capacity(count);
        for iy in 0..ny {
            for ix in 0..nx {
                let u = ix as f64 / (nx - 1) as f64;
                let v = iy as f64 / (ny - 1) as f64;
                positions.push(origin + DVec3::new((u - 0.5) * width, (1.0 - v) * height, 0.0));
                uvs.push(Vec2::new(u as f32, v as f32));
            }
        }

        let idx = |x: usize, y: usize| y * nx + x;
        let mut triangles = Vec::with_capacity((nx - 1) * (ny - 1) * 2);
        let mut constraints = Vec::new();

        for y in 0..ny {
            for x in 0..nx {
                let a = idx(x, y);
                if x + 1 < nx {
                    let b = idx(x + 1, y);
                    constraints.push(DistConstraint {
                        a,
                        b,
                        rest_len: positions[a].distance(positions[b]),
                        compliance: stretch_compliance,
                    });
                }
                if y + 1 < ny {
                    let b = idx(x, y + 1);
                    constraints.push(DistConstraint {
                        a,
                        b,
                        rest_len: positions[a].distance(positions[b]),
                        compliance: stretch_compliance,
                    });
                }
                if x + 1 < nx && y + 1 < ny {
                    let b = idx(x + 1, y);
                    let c = idx(x, y + 1);
                    let d = idx(x + 1, y + 1);
                    triangles.push([a as u32, c as u32, b as u32]);
                    triangles.push([b as u32, c as u32, d as u32]);
                    constraints.push(DistConstraint {
                        a,
                        b: d,
                        rest_len: positions[a].distance(positions[d]),
                        compliance: stretch_compliance * 2.0,
                    });
                    constraints.push(DistConstraint {
                        a: b,
                        b: c,
                        rest_len: positions[b].distance(positions[c]),
                        compliance: stretch_compliance * 2.0,
                    });
                }
                if x + 2 < nx {
                    let b = idx(x + 2, y);
                    constraints.push(DistConstraint {
                        a,
                        b,
                        rest_len: positions[a].distance(positions[b]),
                        compliance: bend_compliance,
                    });
                }
                if y + 2 < ny {
                    let b = idx(x, y + 2);
                    constraints.push(DistConstraint {
                        a,
                        b,
                        rest_len: positions[a].distance(positions[b]),
                        compliance: bend_compliance,
                    });
                }
            }
        }

        Self {
            nx,
            ny,
            prev_positions: positions.clone(),
            positions,
            velocities: vec![DVec3::ZERO; count],
            inv_masses: vec![inv_m; count],
            triangles,
            uvs,
            constraints,
            air_density: 1.225,
            drag_coeff: 1.15,
            lift_coeff: 0.45,
        }
    }

    pub fn pin(&mut self, x: usize, y: usize) {
        let i = y * self.nx + x;
        if i < self.inv_masses.len() {
            self.inv_masses[i] = 0.0;
            self.velocities[i] = DVec3::ZERO;
        }
    }

    pub fn step(
        &mut self,
        dt: f64,
        gravity: DVec3,
        wind: DVec3,
        ground_y: f64,
        sphere_colliders: &[(DVec3, f64)],
        substeps: u32,
    ) {
        let sub = substeps.max(1);
        let sub_dt = dt / sub as f64;
        let inv_dt2 = 1.0 / (sub_dt * sub_dt);
        let mut aero = vec![DVec3::ZERO; self.positions.len()];

        for _ in 0..sub {
            aero.fill(DVec3::ZERO);
            for &[ia, ib, ic] in &self.triangles {
                let (a, b, c) = (ia as usize, ib as usize, ic as usize);
                let pa = self.positions[a];
                let pb = self.positions[b];
                let pc = self.positions[c];
                let cross = (pb - pa).cross(pc - pa);
                let area = 0.5 * cross.length();
                if area < 1e-10 {
                    continue;
                }
                let n = cross / (2.0 * area);
                let v_tri = (self.velocities[a] + self.velocities[b] + self.velocities[c]) / 3.0;
                let v_rel = wind - v_tri;
                let speed = v_rel.length();
                if speed > 1e-5 {
                    let vn = v_rel.dot(n);
                    let f_drag = n * (0.5 * self.air_density * area * self.drag_coeff * vn * vn.abs());
                    let v_tan = v_rel - n * vn;
                    let f_lift = v_tan * (0.5 * self.air_density * area * self.lift_coeff * speed);
                    let share = (f_drag + f_lift) / 3.0;
                    aero[a] += share;
                    aero[b] += share;
                    aero[c] += share;
                }
            }

            for i in 0..self.positions.len() {
                let im = self.inv_masses[i];
                if im <= 0.0 {
                    continue;
                }
                self.prev_positions[i] = self.positions[i];
                self.velocities[i] += (gravity + aero[i] * im) * sub_dt;
                self.velocities[i] *= (1.0 - 0.15 * sub_dt).clamp(0.0, 1.0);
                self.positions[i] += self.velocities[i] * sub_dt;
            }

            for _ in 0..4 {
                for c in &self.constraints {
                    let wa = self.inv_masses[c.a];
                    let wb = self.inv_masses[c.b];
                    let w_sum = wa + wb;
                    if w_sum <= 1e-12 {
                        continue;
                    }
                    let d = self.positions[c.b] - self.positions[c.a];
                    let len = d.length();
                    if len < 1e-12 {
                        continue;
                    }
                    let err = len - c.rest_len;
                    let alpha = c.compliance * inv_dt2;
                    let dl = err / (w_sum + alpha);
                    let corr = (d / len) * dl;
                    self.positions[c.a] += corr * wa;
                    self.positions[c.b] -= corr * wb;
                }
            }

            for i in 0..self.positions.len() {
                if self.inv_masses[i] <= 0.0 {
                    continue;
                }
                if self.positions[i].y < ground_y {
                    self.positions[i].y = ground_y;
                }
                for &(sc, sr) in sphere_colliders {
                    let d = self.positions[i] - sc;
                    let dist = d.length();
                    let min_r = sr + 0.008;
                    if dist < min_r && dist > 1e-9 {
                        self.positions[i] = sc + (d / dist) * min_r;
                    }
                }
                self.velocities[i] = (self.positions[i] - self.prev_positions[i]) / sub_dt;
            }
        }
    }

    pub fn build_mesh(&self) -> Mesh3D {
        let vertices = self
            .positions
            .iter()
            .zip(self.uvs.iter())
            .map(|(p, &uv)| Vertex3D::new(p.as_vec3(), Vec3::Y, uv))
            .collect();
        let indices = self.triangles.iter().flat_map(|t| *t).collect();
        let mut m = Mesh3D::from_raw(vertices, indices);
        m.recompute_normals();
        m.recompute_tangents();
        m
    }

    pub fn update_mesh(&self, mesh: &mut Mesh3D) {
        for (i, p) in self.positions.iter().enumerate() {
            if let Some(v) = mesh.vertices.get_mut(i) {
                v.position = p.as_vec3().to_array();
            }
        }
        mesh.recompute_bounds();
        mesh.recompute_normals();
    }
}
