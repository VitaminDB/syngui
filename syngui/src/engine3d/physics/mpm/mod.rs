use crate::engine3d::geometry::{marching_cubes_extract, Mesh3D};
use crate::engine3d::math::{svd_3x3, DMat3, DVec3};

pub const MPM_WGSL: &str = r#"
struct MpmParticleGpu {
    pos_mass: vec4<f32>,
    vel_vol: vec4<f32>,
    c0: vec4<f32>,
    c1: vec4<f32>,
    c2: vec4<f32>,
};

struct MpmUniform {
    grid_dims: vec4<u32>,
    origin_dx: vec4<f32>,
    gravity_dt: vec4<f32>,
    counts: vec4<u32>,
};

@group(0) @binding(0) var<uniform> u_mpm: MpmUniform;
@group(0) @binding(1) var<storage, read_write> particles: array<MpmParticleGpu>;
@group(0) @binding(2) var<storage, read_write> grid_mv: array<vec4<f32>>;

@compute @workgroup_size(64, 1, 1)
fn cs_mpm_grid_step(@builtin(global_invocation_id) gid: vec3<u32>) {
    let idx = gid.x;
    let total = u_mpm.grid_dims.x * u_mpm.grid_dims.y * u_mpm.grid_dims.z;
    if idx >= total {
        return;
    }
    let cell = grid_mv[idx];
    if cell.w <= 1e-8 {
        grid_mv[idx] = vec4<f32>(0.0);
        return;
    }
    var v = cell.xyz / cell.w + u_mpm.gravity_dt.xyz * u_mpm.gravity_dt.w;
    let nx = u_mpm.grid_dims.x;
    let ny = u_mpm.grid_dims.y;
    let nz = u_mpm.grid_dims.z;
    let iz = idx / (nx * ny);
    let rem = idx - iz * nx * ny;
    let iy = rem / nx;
    let ix = rem - iy * nx;
    if ix < 2u && v.x < 0.0 { v.x = 0.0; }
    if ix + 2u >= nx && v.x > 0.0 { v.x = 0.0; }
    if iy < 2u && v.y < 0.0 { v.y = 0.0; }
    if iy + 2u >= ny && v.y > 0.0 { v.y = 0.0; }
    if iz < 2u && v.z < 0.0 { v.z = 0.0; }
    if iz + 2u >= nz && v.z > 0.0 { v.z = 0.0; }
    grid_mv[idx] = vec4<f32>(v, cell.w);
}
"#;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MpmMaterialKind {
    Water,
    Snow,
    Sand,
    Elastic,
}

#[derive(Clone, Copy, Debug)]
pub struct MpmParticle {
    pub pos: DVec3,
    pub vel: DVec3,
    pub c: DMat3,
    pub f: DMat3,
    pub jp: f64,
    pub mass: f64,
    pub vol0: f64,
    pub kind: MpmMaterialKind,
    pub mu: f64,
    pub lambda: f64,
}

pub struct MpmSim {
    pub dims: [usize; 3],
    pub origin: DVec3,
    pub dx: f64,
    pub particles: Vec<MpmParticle>,
    pub sphere_obstacles: Vec<(DVec3, f64)>,
    grid_mass: Vec<f64>,
    grid_mom: Vec<DVec3>,
}

impl MpmSim {
    pub fn new(dims: [usize; 3], origin: DVec3, dx: f64) -> Self {
        let total = dims[0] * dims[1] * dims[2];
        Self {
            dims,
            origin,
            dx,
            particles: Vec::new(),
            sphere_obstacles: Vec::new(),
            grid_mass: vec![0.0; total],
            grid_mom: vec![DVec3::ZERO; total],
        }
    }

    pub fn spawn_block(
        &mut self,
        min_corner: DVec3,
        max_corner: DVec3,
        spacing: f64,
        kind: MpmMaterialKind,
        density: f64,
        youngs_modulus: f64,
        poissons_ratio: f64,
    ) {
        let vol0 = spacing * spacing * spacing;
        let mass = vol0 * density;
        let mu = youngs_modulus / (2.0 * (1.0 + poissons_ratio));
        let lambda =
            (youngs_modulus * poissons_ratio) / ((1.0 + poissons_ratio) * (1.0 - 2.0 * poissons_ratio));
        let mut z = min_corner.z;
        while z <= max_corner.z {
            let mut y = min_corner.y;
            while y <= max_corner.y {
                let mut x = min_corner.x;
                while x <= max_corner.x {
                    self.particles.push(MpmParticle {
                        pos: DVec3::new(x, y, z),
                        vel: DVec3::ZERO,
                        c: DMat3::ZERO,
                        f: DMat3::IDENTITY,
                        jp: 1.0,
                        mass,
                        vol0,
                        kind,
                        mu,
                        lambda,
                    });
                    x += spacing;
                }
                y += spacing;
            }
            z += spacing;
        }
    }

    #[inline]
    fn grid_idx(&self, x: usize, y: usize, z: usize) -> usize {
        (z * self.dims[1] + y) * self.dims[0] + x
    }

    pub fn step(&mut self, dt: f64, gravity: DVec3, substeps: u32) {
        let sub = substeps.max(1);
        let sub_dt = dt / sub as f64;
        let inv_dx = 1.0 / self.dx;
        let d_inv = 4.0 * inv_dx * inv_dx;
        let [nx, ny, nz] = self.dims;

        for _ in 0..sub {
            self.grid_mass.fill(0.0);
            self.grid_mom.fill(DVec3::ZERO);

            for p in &mut self.particles {
                let rel = (p.pos - self.origin) * inv_dx;
                let base_x = (rel.x - 0.5).floor() as isize;
                let base_y = (rel.y - 0.5).floor() as isize;
                let base_z = (rel.z - 0.5).floor() as isize;
                let fx = DVec3::new(
                    rel.x - base_x as f64,
                    rel.y - base_y as f64,
                    rel.z - base_z as f64,
                );
                let w = [
                    DVec3::new(
                        0.5 * (1.5 - fx.x).powi(2),
                        0.5 * (1.5 - fx.y).powi(2),
                        0.5 * (1.5 - fx.z).powi(2),
                    ),
                    DVec3::new(
                        0.75 - (fx.x - 1.0).powi(2),
                        0.75 - (fx.y - 1.0).powi(2),
                        0.75 - (fx.z - 1.0).powi(2),
                    ),
                    DVec3::new(
                        0.5 * (fx.x - 0.5).powi(2),
                        0.5 * (fx.y - 0.5).powi(2),
                        0.5 * (fx.z - 0.5).powi(2),
                    ),
                ];

                let stress = match p.kind {
                    MpmMaterialKind::Water => {
                        let j = p.jp.clamp(0.4, 2.0);
                        let pressure = (p.lambda * 0.08 * (j.powf(-7.0) - 1.0)).max(0.0);
                        let visc = (p.c + p.c.transpose()) * (p.mu * 0.002);
                        DMat3::from_diagonal(DVec3::splat(-pressure)) + visc
                    }
                    MpmMaterialKind::Snow => {
                        let h = (10.0 * (1.0 - p.jp)).exp().clamp(0.1, 20.0);
                        let mu_h = p.mu * h;
                        let lam_h = p.lambda * h;
                        let svd = svd_3x3(p.f);
                        let r = svd.u * svd.v.transpose();
                        let j = p.f.determinant().clamp(0.2, 5.0);
                        let pk1 = (p.f - r) * (2.0 * mu_h)
                            + p.f.inverse().unwrap_or(DMat3::IDENTITY).transpose()
                                * (lam_h * (j - 1.0) * j);
                        pk1 * p.f.transpose()
                    }
                    MpmMaterialKind::Sand => {
                        let svd = svd_3x3(p.f);
                        let eps = DVec3::new(
                            svd.sigma.x.max(1e-3).ln(),
                            svd.sigma.y.max(1e-3).ln(),
                            svd.sigma.z.max(1e-3).ln(),
                        );
                        let tr = eps.x + eps.y + eps.z;
                        let stress_diag = eps * (2.0 * p.mu) + DVec3::splat(p.lambda * tr);
                        svd.u * DMat3::from_diagonal(stress_diag) * svd.u.transpose()
                    }
                    MpmMaterialKind::Elastic => {
                        let svd = svd_3x3(p.f);
                        let r = svd.u * svd.v.transpose();
                        let j = p.f.determinant().clamp(0.2, 5.0);
                        let pk1 = (p.f - r) * (2.0 * p.mu)
                            + p.f.inverse().unwrap_or(DMat3::IDENTITY).transpose()
                                * (p.lambda * (j - 1.0) * j);
                        pk1 * p.f.transpose()
                    }
                };

                let affine = stress * (-sub_dt * p.vol0 * d_inv) + p.c * p.mass;

                for kz in 0..3 {
                    let gz = base_z + kz as isize;
                    if gz < 0 || gz >= nz as isize {
                        continue;
                    }
                    for ky in 0..3 {
                        let gy = base_y + ky as isize;
                        if gy < 0 || gy >= ny as isize {
                            continue;
                        }
                        for kx in 0..3 {
                            let gx = base_x + kx as isize;
                            if gx < 0 || gx >= nx as isize {
                                continue;
                            }
                            let wt = w[kx].x * w[ky].y * w[kz].z;
                            let dpos = DVec3::new(
                                (kx as f64 - fx.x) * self.dx,
                                (ky as f64 - fx.y) * self.dx,
                                (kz as f64 - fx.z) * self.dx,
                            );
                            let idx = (gz as usize * ny + gy as usize) * nx + gx as usize;
                            self.grid_mass[idx] += wt * p.mass;
                            self.grid_mom[idx] += (p.vel * p.mass + affine * dpos) * wt;
                        }
                    }
                }
            }

            for iz in 0..nz {
                for iy in 0..ny {
                    for ix in 0..nx {
                        let idx = (iz * ny + iy) * nx + ix;
                        let m = self.grid_mass[idx];
                        if m <= 1e-12 {
                            self.grid_mom[idx] = DVec3::ZERO;
                            continue;
                        }
                        let mut v = self.grid_mom[idx] / m + gravity * sub_dt;
                        if ix < 2 && v.x < 0.0 {
                            v.x = 0.0;
                        }
                        if ix + 2 >= nx && v.x > 0.0 {
                            v.x = 0.0;
                        }
                        if iy < 2 && v.y < 0.0 {
                            v.y = 0.0;
                        }
                        if iy + 2 >= ny && v.y > 0.0 {
                            v.y = 0.0;
                        }
                        if iz < 2 && v.z < 0.0 {
                            v.z = 0.0;
                        }
                        if iz + 2 >= nz && v.z > 0.0 {
                            v.z = 0.0;
                        }
                        self.grid_mom[idx] = v;
                    }
                }
            }

            let grid_mom = &self.grid_mom;
            let dx = self.dx;
            let origin = self.origin;
            let obstacles = &self.sphere_obstacles;
            for p in &mut self.particles {
                let rel = (p.pos - origin) * inv_dx;
                let base_x = (rel.x - 0.5).floor() as isize;
                let base_y = (rel.y - 0.5).floor() as isize;
                let base_z = (rel.z - 0.5).floor() as isize;
                let fx = DVec3::new(
                    rel.x - base_x as f64,
                    rel.y - base_y as f64,
                    rel.z - base_z as f64,
                );
                let w = [
                    DVec3::new(
                        0.5 * (1.5 - fx.x).powi(2),
                        0.5 * (1.5 - fx.y).powi(2),
                        0.5 * (1.5 - fx.z).powi(2),
                    ),
                    DVec3::new(
                        0.75 - (fx.x - 1.0).powi(2),
                        0.75 - (fx.y - 1.0).powi(2),
                        0.75 - (fx.z - 1.0).powi(2),
                    ),
                    DVec3::new(
                        0.5 * (fx.x - 0.5).powi(2),
                        0.5 * (fx.y - 0.5).powi(2),
                        0.5 * (fx.z - 0.5).powi(2),
                    ),
                ];

                let mut new_v = DVec3::ZERO;
                let mut new_c = DMat3::ZERO;
                for kz in 0..3 {
                    let gz = base_z + kz as isize;
                    if gz < 0 || gz >= nz as isize {
                        continue;
                    }
                    for ky in 0..3 {
                        let gy = base_y + ky as isize;
                        if gy < 0 || gy >= ny as isize {
                            continue;
                        }
                        for kx in 0..3 {
                            let gx = base_x + kx as isize;
                            if gx < 0 || gx >= nx as isize {
                                continue;
                            }
                            let wt = w[kx].x * w[ky].y * w[kz].z;
                            let dpos = DVec3::new(
                                (kx as f64 - fx.x) * dx,
                                (ky as f64 - fx.y) * dx,
                                (kz as f64 - fx.z) * dx,
                            );
                            let idx = (gz as usize * ny + gy as usize) * nx + gx as usize;
                            let gv = grid_mom[idx];
                            new_v += gv * wt;
                            new_c = new_c + DMat3::from_outer_product(gv, dpos) * (wt * d_inv);
                        }
                    }
                }

                p.vel = new_v;
                p.c = new_c;
                p.pos += new_v * sub_dt;

                for &(sc, sr) in obstacles {
                    let d = p.pos - sc;
                    let dist = d.length();
                    let min_r = sr + dx * 0.4;
                    if dist < min_r && dist > 1e-9 {
                        let n = d / dist;
                        p.pos = sc + n * min_r;
                        let vn = p.vel.dot(n);
                        if vn < 0.0 {
                            p.vel -= n * (vn * 1.15);
                        }
                    }
                }

                let lo = origin + DVec3::splat(dx * 2.0);
                let hi = origin
                    + DVec3::new(
                        (nx - 2) as f64 * dx,
                        (ny - 2) as f64 * dx,
                        (nz - 2) as f64 * dx,
                    );
                p.pos = p.pos.max(lo).min(hi);

                match p.kind {
                    MpmMaterialKind::Water => {
                        p.jp = (p.jp * (1.0 + sub_dt * p.c.trace())).clamp(0.45, 2.0);
                    }
                    MpmMaterialKind::Snow => {
                        let f_new = (DMat3::IDENTITY + p.c * sub_dt) * p.f;
                        let svd = svd_3x3(f_new);
                        let sc = DVec3::new(
                            svd.sigma.x.clamp(1.0 - 2.5e-2, 1.0 + 7.5e-3),
                            svd.sigma.y.clamp(1.0 - 2.5e-2, 1.0 + 7.5e-3),
                            svd.sigma.z.clamp(1.0 - 2.5e-2, 1.0 + 7.5e-3),
                        );
                        let old_j = (svd.sigma.x * svd.sigma.y * svd.sigma.z).max(1e-4);
                        let new_j = (sc.x * sc.y * sc.z).max(1e-4);
                        p.jp = (p.jp * (old_j / new_j)).clamp(0.1, 10.0);
                        p.f = svd.u * DMat3::from_diagonal(sc) * svd.v.transpose();
                    }
                    MpmMaterialKind::Sand => {
                        let f_new = (DMat3::IDENTITY + p.c * sub_dt) * p.f;
                        let svd = svd_3x3(f_new);
                        let eps = DVec3::new(
                            svd.sigma.x.max(1e-3).ln(),
                            svd.sigma.y.max(1e-3).ln(),
                            svd.sigma.z.max(1e-3).ln(),
                        );
                        let tr = eps.x + eps.y + eps.z;
                        let new_eps = if tr >= 0.0 {
                            DVec3::ZERO
                        } else {
                            let dev = eps - DVec3::splat(tr / 3.0);
                            let dev_norm = dev.length();
                            let alpha_dp = 0.28;
                            let dg = dev_norm + (3.0 * p.lambda + 2.0 * p.mu) / (2.0 * p.mu) * tr * alpha_dp;
                            if dg <= 0.0 || dev_norm < 1e-8 {
                                eps
                            } else {
                                eps - dev * (dg / dev_norm)
                            }
                        };
                        let sc = DVec3::new(new_eps.x.exp(), new_eps.y.exp(), new_eps.z.exp());
                        p.f = svd.u * DMat3::from_diagonal(sc) * svd.v.transpose();
                    }
                    MpmMaterialKind::Elastic => {
                        p.f = (DMat3::IDENTITY + p.c * sub_dt) * p.f;
                    }
                }
            }
        }
    }

    pub fn extract_surface_mesh(&self, iso_density: f32) -> Mesh3D {
        let [nx, ny, nz] = self.dims;
        let mut field = vec![0.0f32; nx * ny * nz];
        let inv_dx = 1.0 / self.dx;
        for p in &self.particles {
            let rel = (p.pos - self.origin) * inv_dx;
            let cx = rel.x.round() as isize;
            let cy = rel.y.round() as isize;
            let cz = rel.z.round() as isize;
            for dz in -1..=1 {
                let gz = cz + dz;
                if gz < 0 || gz >= nz as isize {
                    continue;
                }
                for dy in -1..=1 {
                    let gy = cy + dy;
                    if gy < 0 || gy >= ny as isize {
                        continue;
                    }
                    for dx_i in -1..=1 {
                        let gx = cx + dx_i;
                        if gx < 0 || gx >= nx as isize {
                            continue;
                        }
                        let d2 = (gx as f64 - rel.x).powi(2)
                            + (gy as f64 - rel.y).powi(2)
                            + (gz as f64 - rel.z).powi(2);
                        let w = (-d2 * 1.35).exp() as f32;
                        field[self.grid_idx(gx as usize, gy as usize, gz as usize)] += w;
                    }
                }
            }
        }
        marching_cubes_extract(
            &field,
            self.dims,
            self.origin.as_vec3(),
            self.dx as f32,
            iso_density,
        )
    }
}
