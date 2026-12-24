use bytemuck::{Pod, Zeroable};
use wgpu::util::DeviceExt;

const WGSL_TAAU: &str = r#"
struct TaauUniform {
    render_dims: vec2<u32>,
    display_dims: vec2<u32>,
    jitter_px: vec2<f32>,
    reset: u32,
    sharpness: f32,
};

@group(0) @binding(0) var<uniform> u_taau: TaauUniform;
@group(0) @binding(1) var in_color: texture_2d<f32>;
@group(0) @binding(2) var in_depth: texture_2d<f32>;
@group(0) @binding(3) var in_mv: texture_2d<f32>;
@group(0) @binding(4) var hist_in: texture_2d<f32>;
@group(0) @binding(5) var hist_out: texture_storage_2d<rgba16float, write>;
@group(0) @binding(6) var out_hdr: texture_storage_2d<rgba16float, write>;
@group(0) @binding(7) var lin_sampler: sampler;

fn rgb_to_ycocg(c: vec3<f32>) -> vec3<f32> {
    let co = c.r - c.b;
    let tmp = c.b + co * 0.5;
    let cg = c.g - tmp;
    let y = tmp + cg * 0.5;
    return vec3<f32>(y, co, cg);
}

fn ycocg_to_rgb(c: vec3<f32>) -> vec3<f32> {
    let tmp = c.x - c.z * 0.5;
    let g = c.z + tmp;
    let b = tmp - c.y * 0.5;
    let r = b + c.y;
    return max(vec3<f32>(r, g, b), vec3<f32>(0.0));
}

fn tone_weight(c: vec3<f32>) -> vec3<f32> {
    let l = max(c.r, max(c.g, c.b));
    return c / (1.0 + l);
}

fn untone_weight(c: vec3<f32>) -> vec3<f32> {
    let l = max(c.r, max(c.g, c.b));
    return c / max(1.0 - l, 1e-4);
}

fn sample_catmull_rom(tex: texture_2d<f32>, uv: vec2<f32>, tex_size: vec2<f32>) -> vec4<f32> {
    let pos = uv * tex_size;
    let center = floor(pos - vec2<f32>(0.5)) + vec2<f32>(0.5);
    let f = pos - center;
    let f2 = f * f;
    let f3 = f2 * f;

    let w0 = f2 - 0.5 * (f3 + f);
    let w1 = 1.5 * f3 - 2.5 * f2 + vec2<f32>(1.0);
    let w3 = 0.5 * (f3 - f2);
    let w2 = vec2<f32>(1.0) - w0 - w1 - w3;

    let w12 = w1 + w2;
    let offset12 = w2 / max(w12, vec2<f32>(1e-4));

    let inv = vec2<f32>(1.0) / tex_size;
    let tc0 = (center - vec2<f32>(1.0)) * inv;
    let tc12 = (center + offset12) * inv;
    let tc3 = (center + vec2<f32>(2.0)) * inv;

    let s0 = textureSampleLevel(tex, lin_sampler, vec2<f32>(tc12.x, tc0.y), 0.0);
    let s1 = textureSampleLevel(tex, lin_sampler, vec2<f32>(tc0.x, tc12.y), 0.0);
    let s2 = textureSampleLevel(tex, lin_sampler, vec2<f32>(tc12.x, tc12.y), 0.0);
    let s3 = textureSampleLevel(tex, lin_sampler, vec2<f32>(tc3.x, tc12.y), 0.0);
    let s4 = textureSampleLevel(tex, lin_sampler, vec2<f32>(tc12.x, tc3.y), 0.0);

    let cw0 = w12.x * w0.y;
    let cw1 = w0.x * w12.y;
    let cw2 = w12.x * w12.y;
    let cw3 = w3.x * w12.y;
    let cw4 = w12.x * w3.y;
    let wsum = max(cw0 + cw1 + cw2 + cw3 + cw4, 1e-4);
    return max((s0 * cw0 + s1 * cw1 + s2 * cw2 + s3 * cw3 + s4 * cw4) / wsum, vec4<f32>(0.0));
}

@compute @workgroup_size(8, 8, 1)
fn cs_taau(@builtin(global_invocation_id) gid: vec3<u32>) {
    let dw = u_taau.display_dims.x;
    let dh = u_taau.display_dims.y;
    if gid.x >= dw || gid.y >= dh {
        return;
    }
    let rw = u_taau.render_dims.x;
    let rh = u_taau.render_dims.y;
    let dsize = vec2<f32>(f32(dw), f32(dh));
    let rsize = vec2<f32>(f32(rw), f32(rh));
    let out_uv = (vec2<f32>(gid.xy) + vec2<f32>(0.5)) / dsize;

    let src_pos = out_uv * rsize - vec2<f32>(0.5) - u_taau.jitter_px;
    let base_i = vec2<i32>(round(src_pos));
    let max_r = vec2<i32>(i32(rw) - 1, i32(rh) - 1);

    var best_depth = 2.0;
    var best_off = vec2<i32>(0, 0);
    var m1 = vec3<f32>(0.0);
    var m2 = vec3<f32>(0.0);
    var cur_num = vec3<f32>(0.0);
    var cur_den = 0.0;

    for (var dy = -1; dy <= 1; dy += 1) {
        for (var dx = -1; dx <= 1; dx += 1) {
            let sp = clamp(base_i + vec2<i32>(dx, dy), vec2<i32>(0), max_r);
            let c_raw = max(textureLoad(in_color, sp, 0).rgb, vec3<f32>(0.0));
            let c_y = rgb_to_ycocg(tone_weight(c_raw));
            m1 += c_y;
            m2 += c_y * c_y;

            let d = textureLoad(in_depth, sp, 0).r;
            if d < best_depth {
                best_depth = d;
                best_off = vec2<i32>(dx, dy);
            }

            let dist = vec2<f32>(sp) - src_pos;
            let r2 = dot(dist, dist);
            let w = exp(-2.2 * r2);
            cur_num += tone_weight(c_raw) * w;
            cur_den += w;
        }
    }

    let cur_tm = cur_num / max(cur_den, 1e-4);
    let mean = m1 * (1.0 / 9.0);
    let variance = max(m2 * (1.0 / 9.0) - mean * mean, vec3<f32>(0.0));
    let sigma = sqrt(variance);

    let mv_coord = clamp(base_i + best_off, vec2<i32>(0), max_r);
    let mv_px = textureLoad(in_mv, mv_coord, 0).xy;
    let prev_uv = out_uv + mv_px / rsize;

    var final_tm = cur_tm;
    var conf = 1.0;

    if u_taau.reset == 0u
        && prev_uv.x >= 0.0
        && prev_uv.x <= 1.0
        && prev_uv.y >= 0.0
        && prev_uv.y <= 1.0
    {
        let h_sample = sample_catmull_rom(hist_in, prev_uv, dsize);
        let h_tm = tone_weight(h_sample.rgb);
        let h_y = rgb_to_ycocg(h_tm);
        let mv_len = length(mv_px);
        let gamma = mix(1.35, 0.85, clamp(mv_len * 0.12, 0.0, 1.0));
        let box_min = mean - sigma * gamma;
        let box_max = mean + sigma * gamma;
        let clamped_y = clamp(h_y, box_min, box_max);
        let clamped_tm = ycocg_to_rgb(clamped_y);

        let scale_ratio = rsize.x / max(dsize.x, 1.0);
        let base_alpha = clamp(0.11 * scale_ratio * scale_ratio + 0.05, 0.06, 0.22);
        let motion_boost = clamp(mv_len * 0.035, 0.0, 0.35);
        let prev_conf = clamp(h_sample.a, 1.0, 32.0);
        conf = min(prev_conf + 1.0, 32.0);
        let alpha = max(max(base_alpha, motion_boost), 1.0 / conf);
        final_tm = mix(clamped_tm, cur_tm, alpha);
    }

    let final_hdr = untone_weight(clamp(final_tm, vec3<f32>(0.0), vec3<f32>(0.999)));
    textureStore(hist_out, vec2<i32>(gid.xy), vec4<f32>(final_hdr, conf));
    textureStore(out_hdr, vec2<i32>(gid.xy), vec4<f32>(final_hdr, 1.0));
}
"#;

const WGSL_RCAS: &str = r#"
struct RcasUniform {
    dims: vec2<u32>,
    sharpness: f32,
    _pad: f32,
};

@group(0) @binding(0) var<uniform> u_rcas: RcasUniform;
@group(0) @binding(1) var src_tex: texture_2d<f32>;
@group(0) @binding(2) var dst_tex: texture_storage_2d<rgba16float, write>;

@compute @workgroup_size(8, 8, 1)
fn cs_rcas(@builtin(global_invocation_id) gid: vec3<u32>) {
    let w = i32(u_rcas.dims.x);
    let h = i32(u_rcas.dims.y);
    if i32(gid.x) >= w || i32(gid.y) >= h {
        return;
    }
    let p = vec2<i32>(gid.xy);
    let c = textureLoad(src_tex, p, 0).rgb;
    let n = textureLoad(src_tex, clamp(p + vec2<i32>(0, -1), vec2<i32>(0), vec2<i32>(w - 1, h - 1)), 0).rgb;
    let s = textureLoad(src_tex, clamp(p + vec2<i32>(0, 1), vec2<i32>(0), vec2<i32>(w - 1, h - 1)), 0).rgb;
    let e = textureLoad(src_tex, clamp(p + vec2<i32>(1, 0), vec2<i32>(0), vec2<i32>(w - 1, h - 1)), 0).rgb;
    let wv = textureLoad(src_tex, clamp(p + vec2<i32>(-1, 0), vec2<i32>(0), vec2<i32>(w - 1, h - 1)), 0).rgb;

    let mn = min(min(n, s), min(e, wv));
    let mx = max(max(n, s), max(e, wv));
    let mn_c = min(mn, c);
    let mx_c = max(mx, c);

    let peak = mix(-0.125, -0.20, clamp(u_rcas.sharpness, 0.0, 1.0));
    let luma_w = vec3<f32>(0.2126, 0.7152, 0.0722);
    let l_min = dot(mn_c, luma_w);
    let l_max = dot(mx_c, luma_w);
    let contrast = clamp(min(l_min, 2.0 - l_max) / max(l_max, 1e-4), 0.0, 1.0);
    let w_tap = peak * sqrt(contrast) * clamp(u_rcas.sharpness, 0.0, 1.0);
    let out_c = clamp((c + (n + s + e + wv) * w_tap) / max(1.0 + 4.0 * w_tap, 1e-4), mn_c * 0.85, mx_c * 1.15);
    textureStore(dst_tex, p, vec4<f32>(max(out_c, vec3<f32>(0.0)), 1.0));
}
"#;

#[repr(C)]
#[derive(Clone, Copy, Default, Pod, Zeroable)]
struct TaauUniform {
    render_dims: [u32; 2],
    display_dims: [u32; 2],
    jitter_px: [f32; 2],
    reset: u32,
    sharpness: f32,
}

#[repr(C)]
#[derive(Clone, Copy, Default, Pod, Zeroable)]
struct RcasUniform {
    dims: [u32; 2],
    sharpness: f32,
    _pad: f32,
}

pub struct TaauBackend {
    taau_buf: wgpu::Buffer,
    rcas_buf: wgpu::Buffer,
    taau_bgl: wgpu::BindGroupLayout,
    rcas_bgl: wgpu::BindGroupLayout,
    taau_pipe: wgpu::ComputePipeline,
    rcas_pipe: wgpu::ComputePipeline,
    sampler: wgpu::Sampler,
    dims: (u32, u32),
    hist_tex: Option<[wgpu::Texture; 2]>,
    hist_view: Option<[wgpu::TextureView; 2]>,
    tmp_tex: Option<wgpu::Texture>,
    tmp_view: Option<wgpu::TextureView>,
    slot: usize,
}

impl TaauBackend {
    pub fn new(device: &wgpu::Device) -> Self {
        let taau_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("e3d_taau_u"),
            contents: bytemuck::bytes_of(&TaauUniform::default()),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });
        let rcas_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("e3d_rcas_u"),
            contents: bytemuck::bytes_of(&RcasUniform::default()),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });
        let tex_ro = |binding: u32, filterable: bool| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let tex_wo = |binding: u32| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty: wgpu::BindingType::StorageTexture {
                access: wgpu::StorageTextureAccess::WriteOnly,
                format: wgpu::TextureFormat::Rgba16Float,
                view_dimension: wgpu::TextureViewDimension::D2,
            },
            count: None,
        };
        let u_entry = |binding: u32| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        };
        let taau_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("e3d_taau_bgl"),
            entries: &[
                u_entry(0),
                tex_ro(1, true),
                tex_ro(2, false),
                tex_ro(3, true),
                tex_ro(4, true),
                tex_wo(5),
                tex_wo(6),
                wgpu::BindGroupLayoutEntry {
                    binding: 7,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let rcas_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("e3d_rcas_bgl"),
            entries: &[u_entry(0), tex_ro(1, true), tex_wo(2)],
        });
        let taau_mod = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("e3d_taau_shader"),
            source: wgpu::ShaderSource::Wgsl(WGSL_TAAU.into()),
        });
        let taau_pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("e3d_taau_pl"),
            bind_group_layouts: &[&taau_bgl],
            immediate_size: 0,
        });
        let taau_pipe = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("e3d_taau_pipe"),
            layout: Some(&taau_pl),
            module: &taau_mod,
            entry_point: Some("cs_taau"),
            compilation_options: Default::default(),
            cache: None,
        });
        let rcas_mod = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("e3d_rcas_shader"),
            source: wgpu::ShaderSource::Wgsl(WGSL_RCAS.into()),
        });
        let rcas_pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("e3d_rcas_pl"),
            bind_group_layouts: &[&rcas_bgl],
            immediate_size: 0,
        });
        let rcas_pipe = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("e3d_rcas_pipe"),
            layout: Some(&rcas_pl),
            module: &rcas_mod,
            entry_point: Some("cs_rcas"),
            compilation_options: Default::default(),
            cache: None,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("e3d_taau_sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        Self {
            taau_buf,
            rcas_buf,
            taau_bgl,
            rcas_bgl,
            taau_pipe,
            rcas_pipe,
            sampler,
            dims: (0, 0),
            hist_tex: None,
            hist_view: None,
            tmp_tex: None,
            tmp_view: None,
            slot: 0,
        }
    }

    fn ensure_history(&mut self, device: &wgpu::Device, dw: u32, dh: u32) -> bool {
        if self.dims == (dw, dh) && self.hist_tex.is_some() {
            return false;
        }
        let mk = |label: &str| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d {
                    width: dw.max(1),
                    height: dh.max(1),
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba16Float,
                usage: wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            })
        };
        let h0 = mk("e3d_taau_h0");
        let h1 = mk("e3d_taau_h1");
        let tmp = mk("e3d_taau_tmp");
        let v0 = h0.create_view(&wgpu::TextureViewDescriptor::default());
        let v1 = h1.create_view(&wgpu::TextureViewDescriptor::default());
        let vtmp = tmp.create_view(&wgpu::TextureViewDescriptor::default());
        self.hist_tex = Some([h0, h1]);
        self.hist_view = Some([v0, v1]);
        self.tmp_tex = Some(tmp);
        self.tmp_view = Some(vtmp);
        self.dims = (dw, dh);
        self.slot = 0;
        true
    }

    pub fn evaluate(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        in_color: &wgpu::TextureView,
        in_depth: &wgpu::TextureView,
        in_mv: &wgpu::TextureView,
        out_hdr: &wgpu::TextureView,
        render_dims: (u32, u32),
        display_dims: (u32, u32),
        jitter_px: [f32; 2],
        reset: bool,
    ) {
        let recreated = self.ensure_history(device, display_dims.0, display_dims.1);
        let prev_slot = self.slot;
        let next_slot = 1 - prev_slot;
        self.slot = next_slot;

        let u = TaauUniform {
            render_dims: [render_dims.0, render_dims.1],
            display_dims: [display_dims.0, display_dims.1],
            jitter_px,
            reset: if reset || recreated { 1 } else { 0 },
            sharpness: 0.45,
        };
        queue.write_buffer(&self.taau_buf, 0, bytemuck::bytes_of(&u));

        let hv = self.hist_view.as_ref().unwrap();
        let tmp_v = self.tmp_view.as_ref().unwrap();
        let taau_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("e3d_taau_bg"),
            layout: &self.taau_bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: self.taau_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(in_color),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(in_depth),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(in_mv),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: wgpu::BindingResource::TextureView(&hv[prev_slot]),
                },
                wgpu::BindGroupEntry {
                    binding: 5,
                    resource: wgpu::BindingResource::TextureView(&hv[next_slot]),
                },
                wgpu::BindGroupEntry {
                    binding: 6,
                    resource: wgpu::BindingResource::TextureView(tmp_v),
                },
                wgpu::BindGroupEntry {
                    binding: 7,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
            ],
        });

        let wg_x = display_dims.0.div_ceil(8);
        let wg_y = display_dims.1.div_ceil(8);
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("e3d_taau_pass"),
                timestamp_writes: None,
            });
            pass.set_pipeline(&self.taau_pipe);
            pass.set_bind_group(0, &taau_bg, &[]);
            pass.dispatch_workgroups(wg_x, wg_y, 1);
        }

        let rcas_u = RcasUniform {
            dims: [display_dims.0, display_dims.1],
            sharpness: 0.42,
            _pad: 0.0,
        };
        queue.write_buffer(&self.rcas_buf, 0, bytemuck::bytes_of(&rcas_u));
        let rcas_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("e3d_rcas_bg"),
            layout: &self.rcas_bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: self.rcas_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(tmp_v),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(out_hdr),
                },
            ],
        });
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("e3d_rcas_pass"),
                timestamp_writes: None,
            });
            pass.set_pipeline(&self.rcas_pipe);
            pass.set_bind_group(0, &rcas_bg, &[]);
            pass.dispatch_workgroups(wg_x, wg_y, 1);
        }
    }
}
