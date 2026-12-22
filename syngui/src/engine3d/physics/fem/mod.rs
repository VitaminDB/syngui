use crate::engine3d::geometry::{Mesh3D, TetMesh};
use crate::engine3d::materials::PhysicalMaterial;
use crate::engine3d::math::{svd_3x3, DMat3, DVec3};

pub const FEM_NEO_HOOKEAN_WGSL: &str = r#"
struct TetData {
    indices: vec4<u32>,
    dm_inv_c0: vec4<f32>,
    dm_inv_c1: vec4<f32>,
    dm_inv_c2: vec4<f32>,
};

struct FemParams {
    mu: f32,
    lambda: f32,
    dt: f32,
    damping: f32,
    gravity: vec4<f32>,
    counts: vec4<u32>,
};

@group(0) @binding(0) var<uniform> u_fem: FemParams;
@group(0) @binding(1) var<storage, read_write> pos: array<vec4<f32>>;
@group(0) @binding(2) var<storage, read_write> vel: array<vec4<f32>>;
@group(0) @binding(3) var<storage, read> tets: array<TetData>;
@group(0) @binding(4) var<storage, read_write> forces: array<vec4<f32>>;

@compute @workgroup_size(64, 1, 1)
fn cs_fem_integrate(@builtin(global_invocation_id) gid: vec3<u32>) {
    let i = gid.x;
    if i >= u_fem.counts.x {
        return;
    }
    let inv_m = pos[i].w;
    if inv_m <= 0.0 {
        return;
    }
    var v = vel[i].xyz + (forces[i].xyz * inv_m + u_fem.gravity.xyz) * u_fem.dt;
    v *= max(0.0, 1.0 - u_fem.damping * u_fem.dt);
    var p = pos[i].xyz + v * u_fem.dt;
    if p.y < 0.0 {
        p.y = 0.0;
        if v.y < 0.0 {
            v.y = -v.y * 0.25;
            v.x *= 0.85;
            v.z *= 0.85;
        }
    }
    pos[i] = vec4<f32>(p, inv_m);
    vel[i] = vec4<f32>(v, 0.0);
    forces[i] = vec4<f32>(0.0);
}
"#;

#[derive(Clone, Debug)]
struct TetElement {
    indices: [usize; 4],
    dm_inv: DMat3,
    rest_volume: f64,
    plastic_f: DMat3,
    broken: bool,
}

#[derive(Clone, Debug)]
pub struct FemSoftBody {
    pub positions: Vec<DVec3>,
    pub velocities: Vec<DVec3>,
    pub inv_masses: Vec<f64>,
    pub surface_tris: Vec<[u32; 3]>,
    pub material: PhysicalMaterial,
    pub max_von_mises_stress: f64,
    pub fractured_elements: usize,
    elements: Vec<TetElement>,
}

impl FemSoftBody {
    pub fn from_tet_mesh(tet_mesh: &TetMesh, offset: DVec3, material: PhysicalMaterial) -> Self {
        let n = tet_mesh.positions.len();
        let positions: Vec<DVec3> = tet_mesh
            .positions
            .iter()
            .map(|p| p.as_dvec3() + offset)
            .collect();
        let mut masses = vec![0.0f64; n];
        let mut elements = Vec::with_capacity(tet_mesh.tets.len());

        for &[i0, i1, i2, i3] in &tet_mesh.tets {
            let (a, b, c, d) = (i0 as usize, i1 as usize, i2 as usize, i3 as usize);
            let p0 = positions[a];
            let dm = DMat3::from_cols(positions[b] - p0, positions[c] - p0, positions[d] - p0);
            let det = dm.determinant();
            let vol = det.abs() / 6.0;
            if vol < 1e-12 {
                continue;
            }
            let (idxs, dm_pos) = if det >= 0.0 {
                ([a, b, c, d], dm)
            } else {
                (
                    [a, c, b, d],
                    DMat3::from_cols(positions[c] - p0, positions[b] - p0, positions[d] - p0),
                )
            };
            let Some(dm_inv) = dm_pos.inverse() else {
                continue;
            };
            let m_share = vol * material.density * 0.25;
            for &idx in &idxs {
                masses[idx] += m_share;
            }
            elements.push(TetElement {
                indices: idxs,
                dm_inv,
                rest_volume: vol,
                plastic_f: DMat3::IDENTITY,
                broken: false,
            });
        }

        let inv_masses = masses
            .into_iter()
            .map(|m| if m > 1e-12 { 1.0 / m } else { 0.0 })
            .collect();

        Self {
            positions,
            velocities: vec![DVec3::ZERO; n],
            inv_masses,
            surface_tris: tet_mesh.surface_tris.clone(),
            material,
            max_von_mises_stress: 0.0,
            fractured_elements: 0,
            elements,
        }
    }

    pub fn pin_vertex(&mut self, index: usize) {
        if let Some(m) = self.inv_masses.get_mut(index) {
            *m = 0.0;
            self.velocities[index] = DVec3::ZERO;
        }
    }

    pub fn step(&mut self, dt: f64, gravity: DVec3, ground_y: f64, substeps: u32) {
        let sub = substeps.max(1);
        let sub_dt = dt / sub as f64;
        let mu = self.material.lame_mu();
        let lam = self.material.lame_lambda();
        let alpha = 1.0 + mu / lam.max(1.0);
        let yield_s = self.material.yield_stress;
        let frac_s = self.material.fracture_stress;

        let mut forces = vec![DVec3::ZERO; self.positions.len()];
        self.max_von_mises_stress = 0.0;

        for _ in 0..sub {
            forces.fill(DVec3::ZERO);
            for el in &mut self.elements {
                if el.broken {
                    continue;
                }
                let [i0, i1, i2, i3] = el.indices;
                let p0 = self.positions[i0];
                let ds = DMat3::from_cols(
                    self.positions[i1] - p0,
                    self.positions[i2] - p0,
                    self.positions[i3] - p0,
                );
                let f_total = ds * el.dm_inv;
                let f_e = f_total * el.plastic_f.inverse().unwrap_or(DMat3::IDENTITY);
                let j = f_e.determinant();

                let c0 = f_e.col(0);
                let c1 = f_e.col(1);
                let c2 = f_e.col(2);
                let dj_df = DMat3::from_cols(c1.cross(c2), c2.cross(c0), c0.cross(c1));

                let pk1 = f_e * mu + dj_df * (lam * (j - alpha));

                let cauchy = (pk1 * f_e.transpose()) * (1.0 / j.abs().max(0.1));
                let mean_s = cauchy.trace() / 3.0;
                let dev = cauchy - DMat3::from_diagonal(DVec3::splat(mean_s));
                let dev_norm2 = dev.col(0).length_sq() + dev.col(1).length_sq() + dev.col(2).length_sq();
                let von_mises = (1.5 * dev_norm2).sqrt();
                if von_mises > self.max_von_mises_stress {
                    self.max_von_mises_stress = von_mises;
                }

                if frac_s > 0.0 && von_mises > frac_s {
                    el.broken = true;
                    self.fractured_elements += 1;
                    continue;
                }

                if yield_s > 0.0 && von_mises > yield_s {
                    let svd = svd_3x3(f_e);
                    let clamp_lo = 0.85;
                    let clamp_hi = 1.15;
                    let s_clamped = DVec3::new(
                        svd.sigma.x.clamp(clamp_lo, clamp_hi),
                        svd.sigma.y.clamp(clamp_lo, clamp_hi),
                        svd.sigma.z.clamp(clamp_lo, clamp_hi),
                    );
                    let f_e_new = svd.u * DMat3::from_diagonal(s_clamped) * svd.v.transpose();
                    if let Some(inv_fe) = f_e_new.inverse() {
                        el.plastic_f = inv_fe * f_total;
                    }
                }

                let h = pk1 * el.dm_inv.transpose() * (-el.rest_volume);
                let f1 = h.col(0);
                let f2 = h.col(1);
                let f3 = h.col(2);
                let f0 = -(f1 + f2 + f3);
                forces[i0] += f0;
                forces[i1] += f1;
                forces[i2] += f2;
                forces[i3] += f3;
            }

            let damp = (1.0 - (self.material.linear_damping * 8.0 + 0.02) * sub_dt).clamp(0.0, 1.0);
            for i in 0..self.positions.len() {
                let im = self.inv_masses[i];
                if im <= 0.0 {
                    continue;
                }
                self.velocities[i] += (forces[i] * im + gravity) * sub_dt;
                self.velocities[i] *= damp;
                self.positions[i] += self.velocities[i] * sub_dt;

                if self.positions[i].y < ground_y {
                    self.positions[i].y = ground_y;
                    if self.velocities[i].y < 0.0 {
                        self.velocities[i].y = -self.velocities[i].y * self.material.restitution;
                        let fric = (1.0 - self.material.kinetic_friction * 0.25).clamp(0.0, 1.0);
                        self.velocities[i].x *= fric;
                        self.velocities[i].z *= fric;
                    }
                }
            }
        }
    }

    pub fn update_mesh(&self, mesh: &mut Mesh3D) {
        for (i, &p) in self.positions.iter().enumerate() {
            if let Some(v) = mesh.vertices.get_mut(i) {
                v.position = p.as_vec3().to_array();
            }
        }
        mesh.recompute_bounds();
        mesh.recompute_normals();
    }
}
