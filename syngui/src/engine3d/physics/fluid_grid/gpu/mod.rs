use crate::engine3d::math::Vec3;
use crate::engine3d::render::GpuVolumeHeader;
use wgpu::util::DeviceExt;

const GPU_FLUID_WGSL: &str = r#"
struct FluidUniform {
    dims: vec4<u32>,
    bounds_min: vec4<f32>,
    bounds_max: vec4<f32>,
    emitter_pos_r: vec4<f32>,
    emitter_vel_temp: vec4<f32>,
    params: vec4<f32>,
};

@group(0) @binding(0) var<uniform> u_f: FluidUniform;
@group(0) @binding(1) var<storage, read> vel_in: array<vec4<f32>>;
@group(0) @binding(2) var<storage, read_write> vel_out: array<vec4<f32>>;
@group(0) @binding(3) var<storage, read> dt_in: array<vec2<f32>>;
@group(0) @binding(4) var<storage, read_write> dt_out: array<vec2<f32>>;
@group(0) @binding(5) var<storage, read> p_in: array<f32>;
@group(0) @binding(6) var<storage, read_write> p_out: array<f32>;
@group(0) @binding(7) var<storage, read_write> div_buf: array<f32>;

fn idx3(x: u32, y: u32, z: u32, d: vec3<u32>) -> u32 {
    return (z * d.y + y) * d.x + x;
}

fn clamp_i(v: i32, hi: u32) -> u32 {
    return u32(clamp(v, 0, i32(hi) - 1));
}

fn sample_vel(p: vec3<f32>, d: vec3<u32>) -> vec3<f32> {
    let c = clamp(p, vec3<f32>(0.0), vec3<f32>(d) - vec3<f32>(1.001));
    let i0 = vec3<u32>(floor(c));
    let i1 = min(i0 + vec3<u32>(1u), d - vec3<u32>(1u));
    let f = fract(c);
    let c000 = vel_in[idx3(i0.x, i0.y, i0.z, d)].xyz;
    let c100 = vel_in[idx3(i1.x, i0.y, i0.z, d)].xyz;
    let c010 = vel_in[idx3(i0.x, i1.y, i0.z, d)].xyz;
    let c110 = vel_in[idx3(i1.x, i1.y, i0.z, d)].xyz;
    let c001 = vel_in[idx3(i0.x, i0.y, i1.z, d)].xyz;
    let c101 = vel_in[idx3(i1.x, i0.y, i1.z, d)].xyz;
    let c011 = vel_in[idx3(i0.x, i1.y, i1.z, d)].xyz;
    let c111 = vel_in[idx3(i1.x, i1.y, i1.z, d)].xyz;
    let y0 = mix(mix(c000, c100, f.x), mix(c010, c110, f.x), f.y);
    let y1 = mix(mix(c001, c101, f.x), mix(c011, c111, f.x), f.y);
    return mix(y0, y1, f.z);
}

fn sample_dt(p: vec3<f32>, d: vec3<u32>) -> vec2<f32> {
    let c = clamp(p, vec3<f32>(0.0), vec3<f32>(d) - vec3<f32>(1.001));
    let i0 = vec3<u32>(floor(c));
    let i1 = min(i0 + vec3<u32>(1u), d - vec3<u32>(1u));
    let f = fract(c);
    let c000 = dt_in[idx3(i0.x, i0.y, i0.z, d)];
    let c100 = dt_in[idx3(i1.x, i0.y, i0.z, d)];
    let c010 = dt_in[idx3(i0.x, i1.y, i0.z, d)];
    let c110 = dt_in[idx3(i1.x, i1.y, i0.z, d)];
    let c001 = dt_in[idx3(i0.x, i0.y, i1.z, d)];
    let c101 = dt_in[idx3(i1.x, i0.y, i1.z, d)];
    let c011 = dt_in[idx3(i0.x, i1.y, i1.z, d)];
    let c111 = dt_in[idx3(i1.x, i1.y, i1.z, d)];
    let y0 = mix(mix(c000, c100, f.x), mix(c010, c110, f.x), f.y);
    let y1 = mix(mix(c001, c101, f.x), mix(c011, c111, f.x), f.y);
    return mix(y0, y1, f.z);
}

@compute @workgroup_size(4, 4, 4)
fn cs_inject_buoyancy(@builtin(global_invocation_id) gid: vec3<u32>) {
    let d = u_f.dims.xyz;
    if any(gid >= d) { return; }
    let i = idx3(gid.x, gid.y, gid.z, d);
    let dt = u_f.params.x;
    let buoy = u_f.params.y;
    let add_dens = u_f.params.w;

    let ext = u_f.bounds_max.xyz - u_f.bounds_min.xyz;
    let wp = u_f.bounds_min.xyz + ((vec3<f32>(gid) + vec3<f32>(0.5)) / vec3<f32>(d)) * ext;
    var v = vel_in[i].xyz;
    var st = dt_in[i];

    let dist = length(wp - u_f.emitter_pos_r.xyz);
    let rad = max(u_f.emitter_pos_r.w, 1e-4);
    if dist < rad {
        let f = 1.0 - dist / rad;
        let t_now = u_f.bounds_min.w;
        let swirl = vec3<f32>(
            sin(wp.y * 7.5 + t_now * 5.3) * 1.4 + cos(wp.z * 6.0 - t_now * 3.7) * 0.8,
            0.0,
            cos(wp.y * 8.1 + t_now * 4.6) * 1.4 + sin(wp.x * 6.5 + t_now * 4.1) * 0.8,
        );
        st.x = min(st.x + add_dens * f * 0.65, 5.5);
        st.y = max(st.y, u_f.emitter_vel_temp.w * f + 300.0 * (1.0 - f));
        v += (u_f.emitter_vel_temp.xyz + swirl) * f;
    }

    let fy = buoy * max(st.y - 300.0, 0.0) - 0.12 * st.x;
    v.y += fy * dt;
    vel_out[i] = vec4<f32>(v, 0.0);
    dt_out[i] = st;
}

@compute @workgroup_size(4, 4, 4)
fn cs_divergence(@builtin(global_invocation_id) gid: vec3<u32>) {
    let d = u_f.dims.xyz;
    if any(gid >= d) { return; }
    let i = idx3(gid.x, gid.y, gid.z, d);
    let xm = clamp_i(i32(gid.x) - 1, d.x);
    let xp = clamp_i(i32(gid.x) + 1, d.x);
    let ym = clamp_i(i32(gid.y) - 1, d.y);
    let yp = clamp_i(i32(gid.y) + 1, d.y);
    let zm = clamp_i(i32(gid.z) - 1, d.z);
    let zp = clamp_i(i32(gid.z) + 1, d.z);
    let div = 0.5 * (
        (vel_in[idx3(xp, gid.y, gid.z, d)].x - vel_in[idx3(xm, gid.y, gid.z, d)].x) +
        (vel_in[idx3(gid.x, yp, gid.z, d)].y - vel_in[idx3(gid.x, ym, gid.z, d)].y) +
        (vel_in[idx3(gid.x, gid.y, zp, d)].z - vel_in[idx3(gid.x, gid.y, zm, d)].z)
    );
    div_buf[i] = -div;
    p_out[i] = 0.0;
}

@compute @workgroup_size(4, 4, 4)
fn cs_jacobi(@builtin(global_invocation_id) gid: vec3<u32>) {
    let d = u_f.dims.xyz;
    if any(gid >= d) { return; }
    let i = idx3(gid.x, gid.y, gid.z, d);
    let xm = clamp_i(i32(gid.x) - 1, d.x);
    let xp = clamp_i(i32(gid.x) + 1, d.x);
    let ym = clamp_i(i32(gid.y) - 1, d.y);
    let yp = clamp_i(i32(gid.y) + 1, d.y);
    let zm = clamp_i(i32(gid.z) - 1, d.z);
    let zp = clamp_i(i32(gid.z) + 1, d.z);
    let sum = p_in[idx3(xm, gid.y, gid.z, d)] + p_in[idx3(xp, gid.y, gid.z, d)]
            + p_in[idx3(gid.x, ym, gid.z, d)] + p_in[idx3(gid.x, yp, gid.z, d)]
            + p_in[idx3(gid.x, gid.y, zm, d)] + p_in[idx3(gid.x, gid.y, zp, d)];
    p_out[i] = (div_buf[i] + sum) * (1.0 / 6.0);
}

@compute @workgroup_size(4, 4, 4)
fn cs_project_advect(@builtin(global_invocation_id) gid: vec3<u32>) {
    let d = u_f.dims.xyz;
    if any(gid >= d) { return; }
    let i = idx3(gid.x, gid.y, gid.z, d);
    let xm = clamp_i(i32(gid.x) - 1, d.x);
    let xp = clamp_i(i32(gid.x) + 1, d.x);
    let ym = clamp_i(i32(gid.y) - 1, d.y);
    let yp = clamp_i(i32(gid.y) + 1, d.y);
    let zm = clamp_i(i32(gid.z) - 1, d.z);
    let zp = clamp_i(i32(gid.z) + 1, d.z);

    let grad = vec3<f32>(
        0.5 * (p_in[idx3(xp, gid.y, gid.z, d)] - p_in[idx3(xm, gid.y, gid.z, d)]),
        0.5 * (p_in[idx3(gid.x, yp, gid.z, d)] - p_in[idx3(gid.x, ym, gid.z, d)]),
        0.5 * (p_in[idx3(gid.x, gid.y, zp, d)] - p_in[idx3(gid.x, gid.y, zm, d)]),
    );
    let v_proj = vel_in[i].xyz - grad;

    let dt = u_f.params.x;
    let cool = u_f.params.z;
    let cell = (u_f.bounds_max.xyz - u_f.bounds_min.xyz) / vec3<f32>(d);
    let back = vec3<f32>(gid) - (v_proj / max(cell, vec3<f32>(1e-4))) * dt;

    let adv_v = sample_vel(back, d) * max(0.0, 1.0 - 0.04 * dt);
    let adv_st = sample_dt(back, d);
    let next_d = adv_st.x * exp(-0.24 * dt);
    let next_t = 300.0 + max(adv_st.y - 300.0, 0.0) * exp(-cool * dt);

    vel_out[i] = vec4<f32>(adv_v, 0.0);
    dt_out[i] = vec2<f32>(next_d, next_t);
}
"#;

#[derive(Clone, Copy, Debug)]
pub struct GpuFluidConfig {
    pub enabled: bool,
    pub dims: [u32; 3],
    pub bounds_min: Vec3,
    pub bounds_max: Vec3,
    pub emitter_pos: Vec3,
    pub emitter_radius: f32,
    pub emitter_vel: Vec3,
    pub emitter_temp_k: f32,
    pub emitter_density: f32,
    pub buoyancy: f32,
    pub cooling: f32,
    pub pressure_iters: u32,
}

impl Default for GpuFluidConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            dims: [28, 40, 28],
            bounds_min: Vec3::new(-1.0, 0.0, -3.0),
            bounds_max: Vec3::new(1.0, 2.8, -1.0),
            emitter_pos: Vec3::new(0.0, 0.32, -2.0),
            emitter_radius: 0.34,
            emitter_vel: Vec3::new(0.0, 2.1, 0.0),
            emitter_temp_k: 2900.0,
            emitter_density: 3.6,
            buoyancy: 0.0085,
            cooling: 1.35,
            pressure_iters: 10,
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Default, bytemuck::Pod, bytemuck::Zeroable)]
struct FluidUniform {
    dims: [u32; 4],
    bounds_min: [f32; 4],
    bounds_max: [f32; 4],
    emitter_pos_r: [f32; 4],
    emitter_vel_temp: [f32; 4],
    params: [f32; 4],
}

pub struct GpuFluidSolver {
    dims: [u32; 3],
    u_buf: wgpu::Buffer,
    _vel_a: wgpu::Buffer,
    _vel_b: wgpu::Buffer,
    dt_a: wgpu::Buffer,
    _dt_b: wgpu::Buffer,
    _p_a: wgpu::Buffer,
    _p_b: wgpu::Buffer,
    _div: wgpu::Buffer,
    bg_a_to_b: wgpu::BindGroup,
    bg_b_to_a: wgpu::BindGroup,
    bg_jacobi_a_to_b: wgpu::BindGroup,
    bg_jacobi_b_to_a: wgpu::BindGroup,
    pipe_inject: wgpu::ComputePipeline,
    pipe_div: wgpu::ComputePipeline,
    pipe_jacobi: wgpu::ComputePipeline,
    pipe_advect: wgpu::ComputePipeline,
    sim_time: f32,
}

impl GpuFluidSolver {
    pub fn new(device: &wgpu::Device, dims: [u32; 3]) -> Self {
        let count = (dims[0] * dims[1] * dims[2]).max(1) as usize;
        let zeros_v4 = vec![[0.0f32; 4]; count];
        let init_dt = vec![[0.0f32, 300.0f32]; count];
        let zeros_f = vec![0.0f32; count];

        let mk_s = |label: &str, bytes: &[u8]| {
            device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some(label),
                contents: bytes,
                usage: wgpu::BufferUsages::STORAGE
                    | wgpu::BufferUsages::COPY_SRC
                    | wgpu::BufferUsages::COPY_DST,
            })
        };

        let u_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("e3d_fl_u"),
            contents: bytemuck::bytes_of(&FluidUniform::default()),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });
        let vel_a = mk_s("e3d_fl_va", bytemuck::cast_slice(&zeros_v4));
        let vel_b = mk_s("e3d_fl_vb", bytemuck::cast_slice(&zeros_v4));
        let dt_a = mk_s("e3d_fl_dta", bytemuck::cast_slice(&init_dt));
        let dt_b = mk_s("e3d_fl_dtb", bytemuck::cast_slice(&init_dt));
        let p_a = mk_s("e3d_fl_pa", bytemuck::cast_slice(&zeros_f));
        let p_b = mk_s("e3d_fl_pb", bytemuck::cast_slice(&zeros_f));
        let div = mk_s("e3d_fl_div", bytemuck::cast_slice(&zeros_f));

        let ro = |b: u32| wgpu::BindGroupLayoutEntry {
            binding: b,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Storage { read_only: true },
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        };
        let rw = |b: u32| wgpu::BindGroupLayoutEntry {
            binding: b,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Storage { read_only: false },
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        };
        let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("e3d_fl_bgl"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                ro(1),
                rw(2),
                ro(3),
                rw(4),
                ro(5),
                rw(6),
                rw(7),
            ],
        });

        let mk_bg = |vi: &wgpu::Buffer,
                     vo: &wgpu::Buffer,
                     di: &wgpu::Buffer,
                     do_: &wgpu::Buffer,
                     pi: &wgpu::Buffer,
                     po: &wgpu::Buffer| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("e3d_fl_bg"),
                layout: &bgl,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: u_buf.as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 1, resource: vi.as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 2, resource: vo.as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 3, resource: di.as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 4, resource: do_.as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 5, resource: pi.as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 6, resource: po.as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 7, resource: div.as_entire_binding() },
                ],
            })
        };

        let bg_a_to_b = mk_bg(&vel_a, &vel_b, &dt_a, &dt_b, &p_a, &p_b);
        let bg_b_to_a = mk_bg(&vel_b, &vel_a, &dt_b, &dt_a, &p_b, &p_a);
        let bg_jacobi_a_to_b = mk_bg(&vel_b, &vel_a, &dt_b, &dt_a, &p_a, &p_b);
        let bg_jacobi_b_to_a = mk_bg(&vel_b, &vel_a, &dt_b, &dt_a, &p_b, &p_a);

        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("e3d_fl_wgsl"),
            source: wgpu::ShaderSource::Wgsl(GPU_FLUID_WGSL.into()),
        });
        let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("e3d_fl_pl"),
            bind_group_layouts: &[&bgl],
            immediate_size: 0,
        });
        let mk_pipe = |entry: &str| {
            device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some(entry),
                layout: Some(&pl),
                module: &shader,
                entry_point: Some(entry),
                compilation_options: Default::default(),
                cache: None,
            })
        };

        Self {
            dims,
            u_buf,
            _vel_a: vel_a,
            _vel_b: vel_b,
            dt_a,
            _dt_b: dt_b,
            _p_a: p_a,
            _p_b: p_b,
            _div: div,
            bg_a_to_b,
            bg_b_to_a,
            bg_jacobi_a_to_b,
            bg_jacobi_b_to_a,
            pipe_inject: mk_pipe("cs_inject_buoyancy"),
            pipe_div: mk_pipe("cs_divergence"),
            pipe_jacobi: mk_pipe("cs_jacobi"),
            pipe_advect: mk_pipe("cs_project_advect"),
            sim_time: 0.0,
        }
    }

    pub fn dims(&self) -> [u32; 3] {
        self.dims
    }

    pub fn voxel_count(&self) -> usize {
        (self.dims[0] * self.dims[1] * self.dims[2]) as usize
    }

    pub fn step_and_copy(
        &mut self,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        cfg: &GpuFluidConfig,
        dt: f32,
        dst_vol_buf: &wgpu::Buffer,
    ) -> GpuVolumeHeader {
        self.sim_time += dt;
        let u = FluidUniform {
            dims: [self.dims[0], self.dims[1], self.dims[2], 0],
            bounds_min: [cfg.bounds_min.x, cfg.bounds_min.y, cfg.bounds_min.z, self.sim_time],
            bounds_max: [cfg.bounds_max.x, cfg.bounds_max.y, cfg.bounds_max.z, 0.0],
            emitter_pos_r: [
                cfg.emitter_pos.x,
                cfg.emitter_pos.y,
                cfg.emitter_pos.z,
                cfg.emitter_radius,
            ],
            emitter_vel_temp: [
                cfg.emitter_vel.x,
                cfg.emitter_vel.y,
                cfg.emitter_vel.z,
                cfg.emitter_temp_k,
            ],
            params: [dt, cfg.buoyancy, cfg.cooling, cfg.emitter_density],
        };
        queue.write_buffer(&self.u_buf, 0, bytemuck::bytes_of(&u));

        let wx = self.dims[0].div_ceil(4);
        let wy = self.dims[1].div_ceil(4);
        let wz = self.dims[2].div_ceil(4);

        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("e3d_fl_inject"),
                timestamp_writes: None,
            });
            pass.set_pipeline(&self.pipe_inject);
            pass.set_bind_group(0, &self.bg_a_to_b, &[]);
            pass.dispatch_workgroups(wx, wy, wz);
        }
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("e3d_fl_div"),
                timestamp_writes: None,
            });
            pass.set_pipeline(&self.pipe_div);
            pass.set_bind_group(0, &self.bg_b_to_a, &[]);
            pass.dispatch_workgroups(wx, wy, wz);
        }

        let iters = (cfg.pressure_iters.max(2) / 2) * 2;
        for i in 0..iters {
            let bg = if i % 2 == 0 {
                &self.bg_jacobi_a_to_b
            } else {
                &self.bg_jacobi_b_to_a
            };
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("e3d_fl_jacobi"),
                timestamp_writes: None,
            });
            pass.set_pipeline(&self.pipe_jacobi);
            pass.set_bind_group(0, bg, &[]);
            pass.dispatch_workgroups(wx, wy, wz);
        }

        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("e3d_fl_advect"),
                timestamp_writes: None,
            });
            pass.set_pipeline(&self.pipe_advect);
            pass.set_bind_group(0, &self.bg_b_to_a, &[]);
            pass.dispatch_workgroups(wx, wy, wz);
        }

        let byte_len = (self.voxel_count() * 8) as u64;
        encoder.copy_buffer_to_buffer(&self.dt_a, 0, dst_vol_buf, 0, byte_len);

        GpuVolumeHeader {
            bounds_min: cfg.bounds_min.to_array(),
            bounds_max: cfg.bounds_max.to_array(),
            dims: self.dims,
            majorant: 4.5,
            enabled: true,
        }
    }
}
