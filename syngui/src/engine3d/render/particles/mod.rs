use crate::engine3d::math::Vec3;
use crate::engine3d::render::gpu_scene::GpuCameraUniform;
use wgpu::util::DeviceExt;

pub const MAX_GPU_PARTICLES: u32 = 8192;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, bytemuck::Pod, bytemuck::Zeroable)]
pub struct GpuParticle {
    pub pos_size: [f32; 4],
    pub vel_age: [f32; 4],
    pub color_alpha: [f32; 4],
    pub params: [f32; 4],
}

#[derive(Clone, Copy, Debug)]
pub struct ParticleSpawn {
    pub position: Vec3,
    pub velocity: Vec3,
    pub color: Vec3,
    pub alpha: f32,
    pub size: f32,
    pub end_size: f32,
    pub lifetime: f32,
    pub gravity_scale: f32,
    pub drag: f32,
    pub emissive: f32,
}

impl ParticleSpawn {
    pub fn to_gpu(&self) -> GpuParticle {
        GpuParticle {
            pos_size: [self.position.x, self.position.y, self.position.z, self.size.max(0.002)],
            vel_age: [self.velocity.x, self.velocity.y, self.velocity.z, 0.0001],
            color_alpha: [self.color.x, self.color.y, self.color.z, self.alpha.clamp(0.0, 1.0)],
            params: [
                self.lifetime.max(0.01),
                self.gravity_scale,
                self.drag.clamp(0.0, 12.0),
                self.emissive.max(0.0) * 100.0 + self.end_size.clamp(0.0, 99.0),
            ],
        }
    }

    pub fn muzzle_flash(pos: Vec3, dir: Vec3) -> Self {
        Self {
            position: pos,
            velocity: dir * 2.5,
            color: Vec3::new(1.0, 0.72, 0.25),
            alpha: 0.95,
            size: 0.09,
            end_size: 0.16,
            lifetime: 0.055,
            gravity_scale: 0.0,
            drag: 4.0,
            emissive: 14.0,
        }
    }

    pub fn spark(pos: Vec3, vel: Vec3) -> Self {
        Self {
            position: pos,
            velocity: vel,
            color: Vec3::new(1.0, 0.78, 0.35),
            alpha: 1.0,
            size: 0.018,
            end_size: 0.005,
            lifetime: 0.28,
            gravity_scale: 1.0,
            drag: 1.4,
            emissive: 12.0,
        }
    }

    pub fn smoke(pos: Vec3, vel: Vec3, size: f32, lifetime: f32) -> Self {
        Self {
            position: pos,
            velocity: vel,
            color: Vec3::new(0.68, 0.70, 0.72),
            alpha: 0.42,
            size,
            end_size: size * 2.6,
            lifetime,
            gravity_scale: -0.06,
            drag: 2.2,
            emissive: 0.0,
        }
    }

    pub fn debris(pos: Vec3, vel: Vec3, color: Vec3) -> Self {
        Self {
            position: pos,
            velocity: vel,
            color,
            alpha: 1.0,
            size: 0.028,
            end_size: 0.022,
            lifetime: 0.65,
            gravity_scale: 1.35,
            drag: 0.6,
            emissive: 0.0,
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, bytemuck::Pod, bytemuck::Zeroable)]
struct ParticleSimUniform {
    dt_and_count: [f32; 4],
}

const WGSL_PARTICLE_SIM: &str = r#"
struct Particle {
    pos_size: vec4<f32>,
    vel_age: vec4<f32>,
    color_alpha: vec4<f32>,
    params: vec4<f32>,
};

struct SimUniform {
    dt_and_count: vec4<f32>,
};

@group(0) @binding(0) var<uniform> u_sim: SimUniform;
@group(0) @binding(1) var<storage, read_write> particles: array<Particle>;

@compute @workgroup_size(64, 1, 1)
fn cs_step_particles(@builtin(global_invocation_id) gid: vec3<u32>) {
    let idx = gid.x;
    let count = u32(u_sim.dt_and_count.y);
    if idx >= count {
        return;
    }
    var p = particles[idx];
    let age = p.vel_age.w;
    let life = p.params.x;
    if age <= 0.0 || life <= 0.0 {
        return;
    }
    let dt = u_sim.dt_and_count.x;
    let next_age = age + dt;
    if next_age >= life {
        p.vel_age.w = 0.0;
        particles[idx] = p;
        return;
    }
    let grav = vec3<f32>(0.0, -9.81 * p.params.y, 0.0);
    let drag = max(1.0 - p.params.z * dt, 0.0);
    var vel = (p.vel_age.xyz + grav * dt) * drag;
    var pos = p.pos_size.xyz + vel * dt;
    if pos.y < 0.02 && vel.y < 0.0 {
        pos.y = 0.02;
        vel.y = -vel.y * 0.35;
        vel.x *= 0.72;
        vel.z *= 0.72;
    }
    p.pos_size = vec4<f32>(pos, p.pos_size.w);
    p.vel_age = vec4<f32>(vel, next_age);
    particles[idx] = p;
}
"#;

const WGSL_PARTICLE_COMPOSITE: &str = r#"
struct CameraUniform {
    cam_pos: vec4<f32>,
    cam_right: vec4<f32>,
    cam_up: vec4<f32>,
    cam_forward: vec4<f32>,
    prev_cam_pos: vec4<f32>,
    prev_cam_right: vec4<f32>,
    prev_cam_up: vec4<f32>,
    prev_cam_forward: vec4<f32>,
    lens_params: vec4<f32>,
    shutter_params: vec4<f32>,
    sky_sun_dir: vec4<f32>,
    sky_params: vec4<f32>,
    sky_ground: vec4<f32>,
    ambient_color: vec4<f32>,
    render_dims: vec4<u32>,
    render_flags: vec4<u32>,
    vol_min: vec4<f32>,
    vol_max: vec4<f32>,
    vol_dims: vec4<u32>,
    scene_extra: vec4<u32>,
    sky_zenith: vec4<f32>,
    sky_horizon: vec4<f32>,
    sun_rad: vec4<f32>,
};

struct Particle {
    pos_size: vec4<f32>,
    vel_age: vec4<f32>,
    color_alpha: vec4<f32>,
    params: vec4<f32>,
};

@group(0) @binding(0) var<uniform> u_cam: CameraUniform;
@group(0) @binding(1) var<storage, read> particles: array<Particle>;
@group(0) @binding(2) var<storage, read> aov_normal_depth: array<vec4<f32>>;
@group(0) @binding(3) var<storage, read_write> hdr_buf: array<vec2<u32>>;

fn pack_f16x4(v: vec4<f32>) -> vec2<u32> {
    return vec2<u32>(pack2x16float(v.xy), pack2x16float(v.zw));
}

fn unpack_f16x4(p: vec2<u32>) -> vec4<f32> {
    return vec4<f32>(unpack2x16float(p.x), unpack2x16float(p.y));
}

@compute @workgroup_size(8, 8, 1)
fn cs_composite_particles(@builtin(global_invocation_id) gid: vec3<u32>) {
    let w = u_cam.render_dims.x;
    let h = u_cam.render_dims.y;
    let active_count = u_cam.scene_extra.y;
    if gid.x >= w || gid.y >= h || active_count == 0u {
        return;
    }
    let px = gid.y * w + gid.x;
    let scene_depth = aov_normal_depth[px].w;

    let aspect = f32(w) / max(f32(h), 1.0);
    let half_h = u_cam.lens_params.x;
    let half_w = half_h * aspect * u_cam.lens_params.w;
    let ndc_x = ((f32(gid.x) + 0.5) / f32(w)) * 2.0 - 1.0;
    let ndc_y = 1.0 - ((f32(gid.y) + 0.5) / f32(h)) * 2.0;
    let ro = u_cam.cam_pos.xyz;
    let rd = normalize(
        u_cam.cam_forward.xyz
            + u_cam.cam_right.xyz * (ndc_x * half_w)
            + u_cam.cam_up.xyz * (ndc_y * half_h)
    );

    var add_light = vec3<f32>(0.0);
    var transmittance = 1.0;

    let limit = min(active_count, 512u);
    for (var i = 0u; i < limit; i += 1u) {
        let p = particles[i];
        let age = p.vel_age.w;
        let life = p.params.x;
        if age <= 0.0 || life <= 0.0 || age >= life {
            continue;
        }
        let t_norm = clamp(age / life, 0.0, 1.0);
        let packed_em = p.params.w;
        let emissive = floor(packed_em * 0.01);
        let end_size = packed_em - emissive * 100.0;
        let radius = mix(p.pos_size.w, end_size, t_norm);
        if radius <= 1e-4 {
            continue;
        }

        let oc = p.pos_size.xyz - ro;
        let proj = dot(oc, rd);
        if proj <= 0.03 || proj >= scene_depth + radius {
            continue;
        }
        let perp = oc - rd * proj;
        let d2 = dot(perp, perp);
        let r2 = radius * radius;
        if d2 >= r2 {
            continue;
        }
        let falloff = 1.0 - d2 / r2;
        let soft = falloff * falloff;
        let fade = (1.0 - t_norm) * min(t_norm * 8.0, 1.0);
        let depth_soft = clamp((scene_depth - (proj - radius)) / max(radius * 1.5, 0.05), 0.0, 1.0);
        let alpha = clamp(p.color_alpha.w * soft * fade * depth_soft, 0.0, 0.95);
        if alpha <= 1e-4 {
            continue;
        }
        if emissive > 0.05 {
            add_light += p.color_alpha.xyz * emissive * alpha * transmittance;
        } else {
            let sun_lit = max(u_cam.sky_sun_dir.y, 0.12) * 0.85 + 0.2;
            let smoke_col = p.color_alpha.xyz * sun_lit;
            add_light += smoke_col * alpha * transmittance;
            transmittance *= (1.0 - alpha);
            if transmittance < 0.03 {
                break;
            }
        }
    }

    if transmittance < 0.999 || any(add_light > vec3<f32>(1e-5)) {
        let cur = unpack_f16x4(hdr_buf[px]);
        hdr_buf[px] = pack_f16x4(vec4<f32>(cur.xyz * transmittance + add_light, cur.w));
    }
}
"#;

pub struct GpuParticleSystem {
    pub particle_buf: wgpu::Buffer,
    sim_uniform_buf: wgpu::Buffer,
    sim_bg: wgpu::BindGroup,
    sim_pipeline: wgpu::ComputePipeline,
    comp_bgl: wgpu::BindGroupLayout,
    comp_pipeline: wgpu::ComputePipeline,
    write_cursor: u32,
    pub active_high_water: u32,
}

impl GpuParticleSystem {
    pub fn new(device: &wgpu::Device) -> Self {
        let zeros = vec![GpuParticle::default(); MAX_GPU_PARTICLES as usize];
        let particle_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("e3d_particles"),
            contents: bytemuck::cast_slice(&zeros),
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        });
        let sim_uniform_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("e3d_particle_sim_u"),
            contents: bytemuck::bytes_of(&ParticleSimUniform::default()),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });

        let sim_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("e3d_particle_sim_bgl"),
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
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: false },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });
        let sim_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("e3d_particle_sim_bg"),
            layout: &sim_bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: sim_uniform_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: particle_buf.as_entire_binding(),
                },
            ],
        });
        let sim_mod = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("e3d_particle_sim_mod"),
            source: wgpu::ShaderSource::Wgsl(WGSL_PARTICLE_SIM.into()),
        });
        let sim_pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("e3d_particle_sim_pl"),
            bind_group_layouts: &[&sim_bgl],
            immediate_size: 0,
        });
        let sim_pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("e3d_particle_sim_pipe"),
            layout: Some(&sim_pl),
            module: &sim_mod,
            entry_point: Some("cs_step_particles"),
            compilation_options: Default::default(),
            cache: None,
        });

        let comp_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("e3d_particle_comp_bgl"),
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
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: true },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: true },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: false },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });
        let comp_mod = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("e3d_particle_comp_mod"),
            source: wgpu::ShaderSource::Wgsl(WGSL_PARTICLE_COMPOSITE.into()),
        });
        let comp_pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("e3d_particle_comp_pl"),
            bind_group_layouts: &[&comp_bgl],
            immediate_size: 0,
        });
        let comp_pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("e3d_particle_comp_pipe"),
            layout: Some(&comp_pl),
            module: &comp_mod,
            entry_point: Some("cs_composite_particles"),
            compilation_options: Default::default(),
            cache: None,
        });

        let _ = GpuCameraUniform::default();

        Self {
            particle_buf,
            sim_uniform_buf,
            sim_bg,
            sim_pipeline,
            comp_bgl,
            comp_pipeline,
            write_cursor: 0,
            active_high_water: 0,
        }
    }

    pub fn upload_spawns(&mut self, queue: &wgpu::Queue, spawns: &[ParticleSpawn]) {
        if spawns.is_empty() {
            return;
        }
        let max_slots = 512u32;
        let mut batch = Vec::with_capacity(spawns.len());
        for s in spawns {
            batch.push(s.to_gpu());
        }
        let mut idx = 0usize;
        while idx < batch.len() {
            let slot = self.write_cursor % max_slots;
            let chunk_len = (batch.len() - idx).min((max_slots - slot) as usize);
            let offset_bytes = (slot as u64) * (std::mem::size_of::<GpuParticle>() as u64);
            queue.write_buffer(
                &self.particle_buf,
                offset_bytes,
                bytemuck::cast_slice(&batch[idx..idx + chunk_len]),
            );
            self.write_cursor = self.write_cursor.wrapping_add(chunk_len as u32);
            self.active_high_water = self.active_high_water.max((slot + chunk_len as u32).min(max_slots));
            idx += chunk_len;
        }
    }

    pub fn step(&self, queue: &wgpu::Queue, encoder: &mut wgpu::CommandEncoder, dt: f32) {
        if self.active_high_water == 0 {
            return;
        }
        let u = ParticleSimUniform {
            dt_and_count: [dt.clamp(0.0005, 0.05), self.active_high_water as f32, 0.0, 0.0],
        };
        queue.write_buffer(&self.sim_uniform_buf, 0, bytemuck::bytes_of(&u));
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("e3d_particle_sim_pass"),
            timestamp_writes: None,
        });
        pass.set_pipeline(&self.sim_pipeline);
        pass.set_bind_group(0, &self.sim_bg, &[]);
        pass.dispatch_workgroups(self.active_high_water.div_ceil(64), 1, 1);
    }

    pub fn create_composite_bg(
        &self,
        device: &wgpu::Device,
        cam_buf: &wgpu::Buffer,
        aov_normal_depth: &wgpu::Buffer,
        hdr_buf: &wgpu::Buffer,
    ) -> wgpu::BindGroup {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("e3d_particle_comp_bg"),
            layout: &self.comp_bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: cam_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: self.particle_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: aov_normal_depth.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: hdr_buf.as_entire_binding(),
                },
            ],
        })
    }

    pub fn composite(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        comp_bg: &wgpu::BindGroup,
        width: u32,
        height: u32,
    ) {
        if self.active_high_water == 0 {
            return;
        }
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("e3d_particle_comp_pass"),
            timestamp_writes: None,
        });
        pass.set_pipeline(&self.comp_pipeline);
        pass.set_bind_group(0, comp_bg, &[]);
        pass.dispatch_workgroups(width.div_ceil(8), height.div_ceil(8), 1);
    }
}
