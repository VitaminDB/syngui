use crate::engine3d::geometry::{Mesh3D, Vertex3D};
use crate::engine3d::math::{DVec3, Vec2, Vec3};

pub struct ShallowWaterSim {
    pub nx: usize,
    pub nz: usize,
    pub min_x: f64,
    pub max_x: f64,
    pub min_z: f64,
    pub max_z: f64,
    pub y_bottom: f64,
    pub rest_height: f64,
    pub dx: f64,
    pub dz: f64,
    pub h: Vec<f64>,
    pub v: Vec<f64>,
    pub damping: f64,
    pub meniscus: f64,
    pub time: f64,
}

impl ShallowWaterSim {
    pub fn new(
        nx: usize,
        nz: usize,
        min_x: f64,
        max_x: f64,
        min_z: f64,
        max_z: f64,
        y_bottom: f64,
        rest_height: f64,
    ) -> Self {
        let nx = nx.max(8);
        let nz = nz.max(8);
        let dx = (max_x - min_x) / (nx - 1) as f64;
        let dz = (max_z - min_z) / (nz - 1) as f64;
        let n = nx * nz;
        Self {
            nx,
            nz,
            min_x,
            max_x,
            min_z,
            max_z,
            y_bottom,
            rest_height,
            dx,
            dz,
            h: vec![0.0; n],
            v: vec![0.0; n],
            damping: 0.32,
            meniscus: 0.008,
            time: 0.0,
        }
    }

    #[inline]
    fn idx(&self, ix: usize, iz: usize) -> usize {
        iz * self.nx + ix
    }

    pub fn add_splash(&mut self, wx: f64, wz: f64, radius: f64, impulse: f64) {
        let r2 = (radius * radius).max(1e-5);
        for iz in 0..self.nz {
            let z = self.min_z + iz as f64 * self.dz;
            let dz = z - wz;
            if dz * dz > r2 * 6.0 {
                continue;
            }
            for ix in 0..self.nx {
                let x = self.min_x + ix as f64 * self.dx;
                let dx = x - wx;
                let d2 = dx * dx + dz * dz;
                if d2 < r2 * 6.0 {
                    let w = (-d2 / (2.0 * r2)).exp();
                    let id = self.idx(ix, iz);
                    self.v[id] += impulse * w;
                }
            }
        }
    }

    pub fn interact_sphere(&mut self, pos: DVec3, vel: DVec3, radius: f64, dt: f64) {
        let surf_y = self.sample_height(pos.x, pos.z);
        let dist = (pos.y - surf_y).abs();
        if dist > radius * 1.25 {
            return;
        }
        let subm = (1.0 - dist / (radius * 1.25)).clamp(0.0, 1.0);
        let impulse = (vel.y * 0.22 - vel.length() * 0.04) * subm * (dt * 30.0).clamp(0.1, 1.0);
        self.add_splash(pos.x, pos.z, radius * 0.95, impulse.clamp(-0.32, 0.32));
    }

    pub fn sample_height(&self, wx: f64, wz: f64) -> f64 {
        let fx = ((wx - self.min_x) / self.dx).clamp(0.0, (self.nx - 1) as f64);
        let fz = ((wz - self.min_z) / self.dz).clamp(0.0, (self.nz - 1) as f64);
        let ix = (fx.floor() as usize).min(self.nx - 2);
        let iz = (fz.floor() as usize).min(self.nz - 2);
        let tx = fx - ix as f64;
        let tz = fz - iz as f64;
        let h00 = self.h[self.idx(ix, iz)];
        let h10 = self.h[self.idx(ix + 1, iz)];
        let h01 = self.h[self.idx(ix, iz + 1)];
        let h11 = self.h[self.idx(ix + 1, iz + 1)];
        let hx0 = h00 + (h10 - h00) * tx;
        let hx1 = h01 + (h11 - h01) * tx;
        self.y_bottom + self.rest_height + hx0 + (hx1 - hx0) * tz
    }

    pub fn step(&mut self, dt: f64, gravity: f64, substeps: usize) {
        let sub = substeps.max(1);
        let sdt = (dt / sub as f64).min(0.006);
        let inv_dx2 = 1.0 / (self.dx * self.dx);
        let inv_dz2 = 1.0 / (self.dz * self.dz);
        let inv_h2 = inv_dx2 + inv_dz2;
        let c2_phys = (gravity.abs() * self.rest_height).min(1.6);
        let c_max = 0.34 / (sdt * inv_h2.sqrt()).max(1e-5);
        let c2 = c2_phys.min(c_max * c_max);
        let nu = (0.0022f64).min(0.10 / (sdt * inv_h2).max(1e-5));
        let damp = (-self.damping * sdt).exp();
        let n = self.nx * self.nz;
        let mut h_next = vec![0.0; n];
        let mut v_next = vec![0.0; n];

        for _ in 0..sub {
            self.time += sdt;
            let mut mean = 0.0;
            for iz in 0..self.nz {
                let zm = iz.saturating_sub(1);
                let zp = (iz + 1).min(self.nz - 1);
                for ix in 0..self.nx {
                    let xm = ix.saturating_sub(1);
                    let xp = (ix + 1).min(self.nx - 1);
                    let id = self.idx(ix, iz);
                    let hc = self.h[id];
                    let vc = self.v[id];
                    let lap_h = (self.h[self.idx(xm, iz)] + self.h[self.idx(xp, iz)] - 2.0 * hc)
                        * inv_dx2
                        + (self.h[self.idx(ix, zm)] + self.h[self.idx(ix, zp)] - 2.0 * hc)
                            * inv_dz2;
                    let lap_v = (self.v[self.idx(xm, iz)] + self.v[self.idx(xp, iz)] - 2.0 * vc)
                        * inv_dx2
                        + (self.v[self.idx(ix, zm)] + self.v[self.idx(ix, zp)] - 2.0 * vc)
                            * inv_dz2;
                    let accel = c2 * lap_h + nu * lap_v;
                    let vn = ((vc + accel * sdt) * damp).clamp(-0.55, 0.55);
                    v_next[id] = vn;
                    let hn = (hc + vn * sdt).clamp(-0.042, 0.042);
                    h_next[id] = hn;
                    mean += hn;
                }
            }
            mean /= n as f64;
            for i in 0..n {
                self.v[i] = v_next[i];
                self.h[i] = h_next[i] - mean * 0.12;
            }
        }
    }

    fn surface_y(&self, ix: usize, iz: usize) -> f32 {
        let x = self.min_x + ix as f64 * self.dx;
        let z = self.min_z + iz as f64 * self.dz;
        let d_edge = (x - self.min_x)
            .min(self.max_x - x)
            .min(z - self.min_z)
            .min(self.max_z - z);
        let men = self.meniscus * (-d_edge / 0.022).exp();
        (self.y_bottom + self.rest_height + self.h[self.idx(ix, iz)] + men) as f32
    }

    fn surface_normal(&self, ix: usize, iz: usize) -> Vec3 {
        let xm = ix.saturating_sub(1);
        let xp = (ix + 1).min(self.nx - 1);
        let zm = iz.saturating_sub(1);
        let zp = (iz + 1).min(self.nz - 1);
        let span_x = ((xp - xm) as f64 * self.dx) as f32;
        let span_z = ((zp - zm) as f64 * self.dz) as f32;
        let dhdx = (self.surface_y(xp, iz) - self.surface_y(xm, iz)) / span_x.max(1e-5);
        let dhdz = (self.surface_y(ix, zp) - self.surface_y(ix, zm)) / span_z.max(1e-5);
        Vec3::new(-dhdx, 1.0, -dhdz).normalize()
    }

    pub fn build_water_mesh(&self) -> Mesh3D {
        let top_count = self.nx * self.nz;
        let mut vertices = Vec::with_capacity(top_count + 4 * (self.nx + self.nz) + 4);
        let mut indices = Vec::with_capacity(
            (self.nx - 1) * (self.nz - 1) * 6 + ((self.nx - 1) + (self.nz - 1)) * 12 + 6,
        );

        for iz in 0..self.nz {
            let z = (self.min_z + iz as f64 * self.dz) as f32;
            let v = iz as f32 / (self.nz - 1) as f32;
            for ix in 0..self.nx {
                let x = (self.min_x + ix as f64 * self.dx) as f32;
                let u = ix as f32 / (self.nx - 1) as f32;
                let y = self.surface_y(ix, iz);
                let n = self.surface_normal(ix, iz);
                vertices.push(Vertex3D::new(Vec3::new(x, y, z), n, Vec2::new(u, v)));
            }
        }

        for iz in 0..(self.nz - 1) {
            for ix in 0..(self.nx - 1) {
                let i00 = (iz * self.nx + ix) as u32;
                let i10 = i00 + 1;
                let i01 = i00 + self.nx as u32;
                let i11 = i01 + 1;
                indices.extend_from_slice(&[i00, i01, i11, i00, i11, i10]);
            }
        }

        let yb = self.y_bottom as f32;
        let zmax = self.max_z as f32;
        let zmin = self.min_z as f32;
        let xmax = self.max_x as f32;
        let xmin = self.min_x as f32;

        let base_front = vertices.len() as u32;
        for ix in 0..self.nx {
            let x = (self.min_x + ix as f64 * self.dx) as f32;
            let u = ix as f32 / (self.nx - 1) as f32;
            let yt = self.surface_y(ix, self.nz - 1);
            vertices.push(Vertex3D::new(Vec3::new(x, yb, zmax), Vec3::Z, Vec2::new(u, 0.0)));
            vertices.push(Vertex3D::new(Vec3::new(x, yt, zmax), Vec3::Z, Vec2::new(u, 1.0)));
        }
        for ix in 0..(self.nx - 1) {
            let b0 = base_front + (ix * 2) as u32;
            let t0 = b0 + 1;
            let b1 = b0 + 2;
            let t1 = b0 + 3;
            indices.extend_from_slice(&[b0, b1, t1, b0, t1, t0]);
        }

        let base_back = vertices.len() as u32;
        for ix in 0..self.nx {
            let x = (self.min_x + ix as f64 * self.dx) as f32;
            let u = ix as f32 / (self.nx - 1) as f32;
            let yt = self.surface_y(ix, 0);
            vertices.push(Vertex3D::new(Vec3::new(x, yb, zmin), -Vec3::Z, Vec2::new(u, 0.0)));
            vertices.push(Vertex3D::new(Vec3::new(x, yt, zmin), -Vec3::Z, Vec2::new(u, 1.0)));
        }
        for ix in 0..(self.nx - 1) {
            let b0 = base_back + (ix * 2) as u32;
            let t0 = b0 + 1;
            let b1 = b0 + 2;
            let t1 = b0 + 3;
            indices.extend_from_slice(&[b0, t1, b1, b0, t0, t1]);
        }

        let base_right = vertices.len() as u32;
        for iz in 0..self.nz {
            let z = (self.min_z + iz as f64 * self.dz) as f32;
            let u = iz as f32 / (self.nz - 1) as f32;
            let yt = self.surface_y(self.nx - 1, iz);
            vertices.push(Vertex3D::new(Vec3::new(xmax, yb, z), Vec3::X, Vec2::new(u, 0.0)));
            vertices.push(Vertex3D::new(Vec3::new(xmax, yt, z), Vec3::X, Vec2::new(u, 1.0)));
        }
        for iz in 0..(self.nz - 1) {
            let b0 = base_right + (iz * 2) as u32;
            let t0 = b0 + 1;
            let b1 = b0 + 2;
            let t1 = b0 + 3;
            indices.extend_from_slice(&[b0, t1, b1, b0, t0, t1]);
        }

        let base_left = vertices.len() as u32;
        for iz in 0..self.nz {
            let z = (self.min_z + iz as f64 * self.dz) as f32;
            let u = iz as f32 / (self.nz - 1) as f32;
            let yt = self.surface_y(0, iz);
            vertices.push(Vertex3D::new(Vec3::new(xmin, yb, z), -Vec3::X, Vec2::new(u, 0.0)));
            vertices.push(Vertex3D::new(Vec3::new(xmin, yt, z), -Vec3::X, Vec2::new(u, 1.0)));
        }
        for iz in 0..(self.nz - 1) {
            let b0 = base_left + (iz * 2) as u32;
            let t0 = b0 + 1;
            let b1 = b0 + 2;
            let t1 = b0 + 3;
            indices.extend_from_slice(&[b0, b1, t1, b0, t1, t0]);
        }

        let bb = vertices.len() as u32;
        let neg_y = -Vec3::Y;
        vertices.push(Vertex3D::new(Vec3::new(xmin, yb, zmin), neg_y, Vec2::new(0.0, 0.0)));
        vertices.push(Vertex3D::new(Vec3::new(xmax, yb, zmin), neg_y, Vec2::new(1.0, 0.0)));
        vertices.push(Vertex3D::new(Vec3::new(xmax, yb, zmax), neg_y, Vec2::new(1.0, 1.0)));
        vertices.push(Vertex3D::new(Vec3::new(xmin, yb, zmax), neg_y, Vec2::new(0.0, 1.0)));
        indices.extend_from_slice(&[bb, bb + 1, bb + 2, bb, bb + 2, bb + 3]);

        let mut mesh = Mesh3D::from_raw(vertices, indices);
        mesh.recompute_tangents();
        mesh
    }

    pub fn update_water_mesh(&self, mesh: &mut Mesh3D) {
        let top_count = self.nx * self.nz;
        let expected = top_count + 4 * (self.nx + self.nz) + 4;
        if mesh.vertices.len() != expected {
            let rev = mesh.revision.wrapping_add(1);
            *mesh = self.build_water_mesh();
            mesh.revision = rev;
            return;
        }

        for iz in 0..self.nz {
            for ix in 0..self.nx {
                let i = iz * self.nx + ix;
                mesh.vertices[i].position[1] = self.surface_y(ix, iz);
                mesh.vertices[i].normal = self.surface_normal(ix, iz).to_array();
            }
        }

        let base_front = top_count;
        for ix in 0..self.nx {
            mesh.vertices[base_front + ix * 2 + 1].position[1] = self.surface_y(ix, self.nz - 1);
        }
        let base_back = base_front + self.nx * 2;
        for ix in 0..self.nx {
            mesh.vertices[base_back + ix * 2 + 1].position[1] = self.surface_y(ix, 0);
        }
        let base_right = base_back + self.nx * 2;
        for iz in 0..self.nz {
            mesh.vertices[base_right + iz * 2 + 1].position[1] = self.surface_y(self.nx - 1, iz);
        }
        let base_left = base_right + self.nz * 2;
        for iz in 0..self.nz {
            mesh.vertices[base_left + iz * 2 + 1].position[1] = self.surface_y(0, iz);
        }

        mesh.revision = mesh.revision.wrapping_add(1);
    }
}
