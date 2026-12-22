pub mod gpu;
pub use gpu::{GpuFluidConfig, GpuFluidSolver};

use crate::engine3d::math::Vec3;
use crate::engine3d::render::GpuVolumeHeader;

pub const NAVIER_STOKES_WGSL: &str = r#"
struct FluidParams {
    dims: vec4<u32>,
    dt_buoy_vort_cool: vec4<f32>,
};

@group(0) @binding(0) var<uniform> u_fl: FluidParams;
@group(0) @binding(1) var<storage, read> vel_in: array<vec4<f32>>;
@group(0) @binding(2) var<storage, read_write> vel_out: array<vec4<f32>>;
@group(0) @binding(3) var<storage, read_write> dens_temp: array<vec2<f32>>;

@compute @workgroup_size(4, 4, 4)
fn cs_fluid_buoyancy(@builtin(global_invocation_id) gid: vec3<u32>) {
    let d = u_fl.dims.xyz;
    if gid.x >= d.x || gid.y >= d.y || gid.z >= d.z {
        return;
    }
    let idx = (gid.z * d.y + gid.y) * d.x + gid.x;
    let dt = u_fl.dt_buoy_vort_cool.x;
    let buoy = u_fl.dt_buoy_vort_cool.y;
    let cool = u_fl.dt_buoy_vort_cool.w;
    let st = dens_temp[idx];
    let density = st.x;
    let temp_k = st.y;
    let fy = buoy * max(temp_k - 300.0, 0.0) * 0.004 - 0.15 * density;
    var v = vel_in[idx].xyz;
    v.y += fy * dt;
    vel_out[idx] = vec4<f32>(v, 0.0);
    let next_t = 300.0 + max(temp_k - 300.0, 0.0) * exp(-cool * dt);
    dens_temp[idx] = vec2<f32>(density * exp(-0.18 * dt), next_t);
}
"#;

pub struct FluidGrid3D {
    pub dims: [usize; 3],
    pub bounds_min: Vec3,
    pub bounds_max: Vec3,
    pub vel: Vec<Vec3>,
    pub vel_tmp: Vec<Vec3>,
    pub density: Vec<f32>,
    pub density_tmp: Vec<f32>,
    pub temperature_k: Vec<f32>,
    pub temperature_tmp: Vec<f32>,
    pub divergence: Vec<f32>,
    pub pressure: Vec<f32>,
    pub ambient_temp_k: f32,
    pub buoyancy: f32,
    pub vorticity_strength: f32,
    pub cooling_rate: f32,
}

impl FluidGrid3D {
    pub fn new(dims: [usize; 3], bounds_min: Vec3, bounds_max: Vec3) -> Self {
        let n = dims[0] * dims[1] * dims[2];
        Self {
            dims,
            bounds_min,
            bounds_max,
            vel: vec![Vec3::ZERO; n],
            vel_tmp: vec![Vec3::ZERO; n],
            density: vec![0.0; n],
            density_tmp: vec![0.0; n],
            temperature_k: vec![300.0; n],
            temperature_tmp: vec![300.0; n],
            divergence: vec![0.0; n],
            pressure: vec![0.0; n],
            ambient_temp_k: 300.0,
            buoyancy: 0.0085,
            vorticity_strength: 1.8,
            cooling_rate: 1.4,
        }
    }

    #[inline]
    fn idx(&self, x: usize, y: usize, z: usize) -> usize {
        (z * self.dims[1] + y) * self.dims[0] + x
    }

    pub fn inject_sphere(
        &mut self,
        world_center: Vec3,
        radius: f32,
        add_density: f32,
        target_temp_k: f32,
        upward_vel: Vec3,
    ) {
        let [nx, ny, nz] = self.dims;
        let ext = self.bounds_max - self.bounds_min;
        let r2 = radius * radius;
        for iz in 0..nz {
            let wz = self.bounds_min.z + ((iz as f32 + 0.5) / nz as f32) * ext.z;
            for iy in 0..ny {
                let wy = self.bounds_min.y + ((iy as f32 + 0.5) / ny as f32) * ext.y;
                for ix in 0..nx {
                    let wx = self.bounds_min.x + ((ix as f32 + 0.5) / nx as f32) * ext.x;
                    let d2 = (Vec3::new(wx, wy, wz) - world_center).length_sq();
                    if d2 < r2 {
                        let f = 1.0 - (d2 / r2).sqrt();
                        let i = self.idx(ix, iy, iz);
                        self.density[i] = (self.density[i] + add_density * f).min(12.0);
                        self.temperature_k[i] = self.temperature_k[i].max(target_temp_k * f + self.ambient_temp_k * (1.0 - f));
                        self.vel[i] += upward_vel * f;
                    }
                }
            }
        }
    }

    fn sample_scalar(field: &[f32], dims: [usize; 3], p: Vec3) -> f32 {
        let [nx, ny, nz] = dims;
        let x = p.x.clamp(0.0, (nx - 1) as f32);
        let y = p.y.clamp(0.0, (ny - 1) as f32);
        let z = p.z.clamp(0.0, (nz - 1) as f32);
        let x0 = x.floor() as usize;
        let y0 = y.floor() as usize;
        let z0 = z.floor() as usize;
        let x1 = (x0 + 1).min(nx - 1);
        let y1 = (y0 + 1).min(ny - 1);
        let z1 = (z0 + 1).min(nz - 1);
        let fx = x - x0 as f32;
        let fy = y - y0 as f32;
        let fz = z - z0 as f32;
        let at = |a: usize, b: usize, c: usize| field[(c * ny + b) * nx + a];
        let c00 = at(x0, y0, z0) * (1.0 - fx) + at(x1, y0, z0) * fx;
        let c10 = at(x0, y1, z0) * (1.0 - fx) + at(x1, y1, z0) * fx;
        let c01 = at(x0, y0, z1) * (1.0 - fx) + at(x1, y0, z1) * fx;
        let c11 = at(x0, y1, z1) * (1.0 - fx) + at(x1, y1, z1) * fx;
        let c0 = c00 * (1.0 - fy) + c10 * fy;
        let c1 = c01 * (1.0 - fy) + c11 * fy;
        c0 * (1.0 - fz) + c1 * fz
    }

    fn sample_vec(field: &[Vec3], dims: [usize; 3], p: Vec3) -> Vec3 {
        let [nx, ny, nz] = dims;
        let x = p.x.clamp(0.0, (nx - 1) as f32);
        let y = p.y.clamp(0.0, (ny - 1) as f32);
        let z = p.z.clamp(0.0, (nz - 1) as f32);
        let x0 = x.floor() as usize;
        let y0 = y.floor() as usize;
        let z0 = z.floor() as usize;
        let x1 = (x0 + 1).min(nx - 1);
        let y1 = (y0 + 1).min(ny - 1);
        let z1 = (z0 + 1).min(nz - 1);
        let fx = x - x0 as f32;
        let fy = y - y0 as f32;
        let fz = z - z0 as f32;
        let at = |a: usize, b: usize, c: usize| field[(c * ny + b) * nx + a];
        let c00 = at(x0, y0, z0).lerp(at(x1, y0, z0), fx);
        let c10 = at(x0, y1, z0).lerp(at(x1, y1, z0), fx);
        let c01 = at(x0, y0, z1).lerp(at(x1, y0, z1), fx);
        let c11 = at(x0, y1, z1).lerp(at(x1, y1, z1), fx);
        c00.lerp(c10, fy).lerp(c01.lerp(c11, fy), fz)
    }

    pub fn step(&mut self, dt: f32, pressure_iters: u32) {
        let [nx, ny, nz] = self.dims;
        let cell_size = (self.bounds_max - self.bounds_min)
            / Vec3::new(nx as f32, ny as f32, nz as f32);
        let inv_cell = Vec3::new(1.0 / cell_size.x, 1.0 / cell_size.y, 1.0 / cell_size.z);

        for i in 0..self.vel.len() {
            let fy = self.buoyancy * (self.temperature_k[i] - self.ambient_temp_k)
                - 0.12 * self.density[i];
            self.vel[i].y += fy * dt;
        }

        let mut curl = vec![Vec3::ZERO; self.vel.len()];
        for z in 1..(nz - 1) {
            for y in 1..(ny - 1) {
                for x in 1..(nx - 1) {
                    let dw_dy = (self.vel[self.idx(x, y + 1, z)].z - self.vel[self.idx(x, y - 1, z)].z) * 0.5;
                    let dv_dz = (self.vel[self.idx(x, y, z + 1)].y - self.vel[self.idx(x, y, z - 1)].y) * 0.5;
                    let du_dz = (self.vel[self.idx(x, y, z + 1)].x - self.vel[self.idx(x, y, z - 1)].x) * 0.5;
                    let dw_dx = (self.vel[self.idx(x + 1, y, z)].z - self.vel[self.idx(x - 1, y, z)].z) * 0.5;
                    let dv_dx = (self.vel[self.idx(x + 1, y, z)].y - self.vel[self.idx(x - 1, y, z)].y) * 0.5;
                    let du_dy = (self.vel[self.idx(x, y + 1, z)].x - self.vel[self.idx(x, y - 1, z)].x) * 0.5;
                    curl[self.idx(x, y, z)] = Vec3::new(dw_dy - dv_dz, du_dz - dw_dx, dv_dx - du_dy);
                }
            }
        }
        for z in 1..(nz - 1) {
            for y in 1..(ny - 1) {
                for x in 1..(nx - 1) {
                    let gx = curl[self.idx(x + 1, y, z)].length() - curl[self.idx(x - 1, y, z)].length();
                    let gy = curl[self.idx(x, y + 1, z)].length() - curl[self.idx(x, y - 1, z)].length();
                    let gz = curl[self.idx(x, y, z + 1)].length() - curl[self.idx(x, y, z - 1)].length();
                    let n = Vec3::new(gx, gy, gz).normalize();
                    let i = self.idx(x, y, z);
                    self.vel[i] += n.cross(curl[i]) * (self.vorticity_strength * dt);
                }
            }
        }

        for z in 1..(nz - 1) {
            for y in 1..(ny - 1) {
                for x in 1..(nx - 1) {
                    let div = 0.5
                        * ((self.vel[self.idx(x + 1, y, z)].x - self.vel[self.idx(x - 1, y, z)].x)
                            + (self.vel[self.idx(x, y + 1, z)].y - self.vel[self.idx(x, y - 1, z)].y)
                            + (self.vel[self.idx(x, y, z + 1)].z - self.vel[self.idx(x, y, z - 1)].z));
                    let ci = self.idx(x, y, z);
                    self.divergence[ci] = -div;
                }
            }
        }
        self.pressure.fill(0.0);
        for _ in 0..pressure_iters {
            for z in 1..(nz - 1) {
                for y in 1..(ny - 1) {
                    for x in 1..(nx - 1) {
                        let i = self.idx(x, y, z);
                        let sum = self.pressure[self.idx(x - 1, y, z)]
                            + self.pressure[self.idx(x + 1, y, z)]
                            + self.pressure[self.idx(x, y - 1, z)]
                            + self.pressure[self.idx(x, y + 1, z)]
                            + self.pressure[self.idx(x, y, z - 1)]
                            + self.pressure[self.idx(x, y, z + 1)];
                        self.pressure[i] = (self.divergence[i] + sum) * (1.0 / 6.0);
                    }
                }
            }
        }
        for z in 1..(nz - 1) {
            for y in 1..(ny - 1) {
                for x in 1..(nx - 1) {
                    let i = self.idx(x, y, z);
                    let grad = Vec3::new(
                        0.5 * (self.pressure[self.idx(x + 1, y, z)] - self.pressure[self.idx(x - 1, y, z)]),
                        0.5 * (self.pressure[self.idx(x, y + 1, z)] - self.pressure[self.idx(x, y - 1, z)]),
                        0.5 * (self.pressure[self.idx(x, y, z + 1)] - self.pressure[self.idx(x, y, z - 1)]),
                    );
                    self.vel[i] -= grad;
                }
            }
        }

        let dims = self.dims;
        for z in 0..nz {
            for y in 0..ny {
                for x in 0..nx {
                    let i = (z * ny + y) * nx + x;
                    let back = Vec3::new(x as f32, y as f32, z as f32) - self.vel[i] * inv_cell * dt;
                    self.vel_tmp[i] = Self::sample_vec(&self.vel, dims, back) * (1.0 - 0.05 * dt).clamp(0.0, 1.0);
                    self.density_tmp[i] = Self::sample_scalar(&self.density, dims, back) * (-0.25 * dt).exp();
                    let adv_t = Self::sample_scalar(&self.temperature_k, dims, back);
                    self.temperature_tmp[i] = self.ambient_temp_k
                        + (adv_t - self.ambient_temp_k).max(0.0) * (-self.cooling_rate * dt).exp();
                }
            }
        }
        std::mem::swap(&mut self.vel, &mut self.vel_tmp);
        std::mem::swap(&mut self.density, &mut self.density_tmp);
        std::mem::swap(&mut self.temperature_k, &mut self.temperature_tmp);
    }

    pub fn export_volume(&self) -> (GpuVolumeHeader, Vec<[f32; 2]>) {
        let mut majorant = 0.5f32;
        let mut voxels = Vec::with_capacity(self.density.len());
        for (&d, &t) in self.density.iter().zip(self.temperature_k.iter()) {
            majorant = majorant.max(d);
            voxels.push([d, t]);
        }
        let header = GpuVolumeHeader {
            bounds_min: self.bounds_min.to_array(),
            bounds_max: self.bounds_max.to_array(),
            dims: [self.dims[0] as u32, self.dims[1] as u32, self.dims[2] as u32],
            majorant,
            enabled: true,
        };
        (header, voxels)
    }
}
