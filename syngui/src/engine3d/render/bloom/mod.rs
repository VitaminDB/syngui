use bytemuck::{Pod, Zeroable};
use wgpu::util::DeviceExt;

const MIP_LEVELS: usize = 5;

const WGSL_BLOOM: &str = r#"
struct BloomUniform {
    src_dims: vec2<u32>,
    dst_dims: vec2<u32>,
    params: vec4<f32>,
};

@group(0) @binding(0) var<uniform> u_b: BloomUniform;
@group(0) @binding(1) var src_tex: texture_2d<f32>;
@group(0) @binding(2) var dst_tex: texture_storage_2d<rgba16float, write>;
@group(0) @binding(3) var lin_samp: sampler;

fn luma(c: vec3<f32>) -> f32 {
    return dot(c, vec3<f32>(0.2126, 0.7152, 0.0722));
}

fn soft_threshold(c_in: vec3<f32>, thr: f32, knee: f32) -> vec3<f32> {
    let c = clamp(max(c_in, vec3<f32>(0.0)), vec3<f32>(0.0), vec3<f32>(16.0));
    let br = max(c.r, max(c.g, c.b));
    let rq = clamp(br - (thr - knee), 0.0, 2.0 * knee);
    let soft = (rq * rq) / max(4.0 * knee, 1e-5);
    let contrib = max(soft, br - thr) / max(br, 1e-5);
    return c * clamp(contrib, 0.0, 1.0);
}

fn karis_avg(a: vec3<f32>, b: vec3<f32>, c: vec3<f32>, d: vec3<f32>) -> vec3<f32> {
    let m = (a + b + c + d) * 0.25;
    return m / (1.0 + luma(m));
}

fn sample_tex(uv: vec2<f32>) -> vec3<f32> {
    return max(textureSampleLevel(src_tex, lin_samp, uv, 0.0).rgb, vec3<f32>(0.0));
}

@compute @workgroup_size(8, 8, 1)
fn cs_bloom_prefilter_tex(@builtin(global_invocation_id) gid: vec3<u32>) {
    let dw = u_b.dst_dims.x;
    let dh = u_b.dst_dims.y;
    if gid.x >= dw || gid.y >= dh {
        return;
    }
    let uv = (vec2<f32>(gid.xy) + vec2<f32>(0.5)) / vec2<f32>(f32(dw), f32(dh));
    let tx = 1.0 / vec2<f32>(f32(u_b.src_dims.x), f32(u_b.src_dims.y));
    let thr = u_b.params.x;
    let knee = u_b.params.y;

    let a = soft_threshold(sample_tex(uv + tx * vec2<f32>(-2.0, -2.0)), thr, knee);
    let b = soft_threshold(sample_tex(uv + tx * vec2<f32>(0.0, -2.0)), thr, knee);
    let c = soft_threshold(sample_tex(uv + tx * vec2<f32>(2.0, -2.0)), thr, knee);
    let d = soft_threshold(sample_tex(uv + tx * vec2<f32>(-1.0, -1.0)), thr, knee);
    let e = soft_threshold(sample_tex(uv + tx * vec2<f32>(1.0, -1.0)), thr, knee);
    let f = soft_threshold(sample_tex(uv + tx * vec2<f32>(-2.0, 0.0)), thr, knee);
    let g = soft_threshold(sample_tex(uv), thr, knee);
    let h = soft_threshold(sample_tex(uv + tx * vec2<f32>(2.0, 0.0)), thr, knee);
    let i = soft_threshold(sample_tex(uv + tx * vec2<f32>(-1.0, 1.0)), thr, knee);
    let j = soft_threshold(sample_tex(uv + tx * vec2<f32>(1.0, 1.0)), thr, knee);
    let k = soft_threshold(sample_tex(uv + tx * vec2<f32>(-2.0, 2.0)), thr, knee);
    let l = soft_threshold(sample_tex(uv + tx * vec2<f32>(0.0, 2.0)), thr, knee);
    let m = soft_threshold(sample_tex(uv + tx * vec2<f32>(2.0, 2.0)), thr, knee);

    let g0 = karis_avg(d, e, i, j) * 0.5;
    let g1 = karis_avg(a, b, f, g) * 0.125;
    let g2 = karis_avg(b, c, g, h) * 0.125;
    let g3 = karis_avg(f, g, k, l) * 0.125;
    let g4 = karis_avg(g, h, l, m) * 0.125;
    textureStore(dst_tex, vec2<i32>(gid.xy), vec4<f32>(g0 + g1 + g2 + g3 + g4, 1.0));
}

@compute @workgroup_size(8, 8, 1)
fn cs_bloom_down(@builtin(global_invocation_id) gid: vec3<u32>) {
    let dw = u_b.dst_dims.x;
    let dh = u_b.dst_dims.y;
    if gid.x >= dw || gid.y >= dh {
        return;
    }
    let uv = (vec2<f32>(gid.xy) + vec2<f32>(0.5)) / vec2<f32>(f32(dw), f32(dh));
    let tx = 1.0 / vec2<f32>(f32(u_b.src_dims.x), f32(u_b.src_dims.y));

    let a = sample_tex(uv + tx * vec2<f32>(-2.0, -2.0));
    let b = sample_tex(uv + tx * vec2<f32>(0.0, -2.0));
    let c = sample_tex(uv + tx * vec2<f32>(2.0, -2.0));
    let d = sample_tex(uv + tx * vec2<f32>(-1.0, -1.0));
    let e = sample_tex(uv + tx * vec2<f32>(1.0, -1.0));
    let f = sample_tex(uv + tx * vec2<f32>(-2.0, 0.0));
    let g = sample_tex(uv);
    let h = sample_tex(uv + tx * vec2<f32>(2.0, 0.0));
    let i = sample_tex(uv + tx * vec2<f32>(-1.0, 1.0));
    let j = sample_tex(uv + tx * vec2<f32>(1.0, 1.0));
    let k = sample_tex(uv + tx * vec2<f32>(-2.0, 2.0));
    let l = sample_tex(uv + tx * vec2<f32>(0.0, 2.0));
    let m = sample_tex(uv + tx * vec2<f32>(2.0, 2.0));

    let out_c = (d + e + i + j) * 0.125
        + (a + b + f + g) * 0.03125
        + (b + c + g + h) * 0.03125
        + (f + g + k + l) * 0.03125
        + (g + h + l + m) * 0.03125;
    textureStore(dst_tex, vec2<i32>(gid.xy), vec4<f32>(out_c, 1.0));
}
"#;

const WGSL_BLOOM_BUF: &str = r#"
struct BloomUniform {
    src_dims: vec2<u32>,
    dst_dims: vec2<u32>,
    params: vec4<f32>,
};

@group(0) @binding(0) var<uniform> u_b: BloomUniform;
@group(0) @binding(1) var<storage, read> src_buf: array<vec2<u32>>;
@group(0) @binding(2) var dst_tex: texture_storage_2d<rgba16float, write>;

fn luma(c: vec3<f32>) -> f32 {
    return dot(c, vec3<f32>(0.2126, 0.7152, 0.0722));
}

fn load_buf(ix: i32, iy: i32) -> vec3<f32> {
    let w = i32(u_b.src_dims.x);
    let h = i32(u_b.src_dims.y);
    let cx = u32(clamp(ix, 0, w - 1));
    let cy = u32(clamp(iy, 0, h - 1));
    let p = src_buf[cy * u_b.src_dims.x + cx];
    let c = vec3<f32>(unpack2x16float(p.x), unpack2x16float(p.y).x);
    let thr = u_b.params.x;
    let knee = u_b.params.y;
    let sc = clamp(max(c, vec3<f32>(0.0)), vec3<f32>(0.0), vec3<f32>(16.0));
    let br = max(sc.r, max(sc.g, sc.b));
    let rq = clamp(br - (thr - knee), 0.0, 2.0 * knee);
    let soft = (rq * rq) / max(4.0 * knee, 1e-5);
    let contrib = max(soft, br - thr) / max(br, 1e-5);
    return sc * clamp(contrib, 0.0, 1.0);
}

@compute @workgroup_size(8, 8, 1)
fn cs_bloom_prefilter_buf(@builtin(global_invocation_id) gid: vec3<u32>) {
    let dw = u_b.dst_dims.x;
    let dh = u_b.dst_dims.y;
    if gid.x >= dw || gid.y >= dh {
        return;
    }
    let sx = i32(gid.x * 2u);
    let sy = i32(gid.y * 2u);
    let c00 = load_buf(sx, sy);
    let c10 = load_buf(sx + 1, sy);
    let c01 = load_buf(sx, sy + 1);
    let c11 = load_buf(sx + 1, sy + 1);
    let m = (c00 + c10 + c01 + c11) * 0.25;
    let k = m / (1.0 + luma(m));
    textureStore(dst_tex, vec2<i32>(gid.xy), vec4<f32>(k, 1.0));
}
"#;

const WGSL_BLOOM_UP: &str = r#"
struct BloomUniform {
    src_dims: vec2<u32>,
    dst_dims: vec2<u32>,
    params: vec4<f32>,
};

@group(0) @binding(0) var<uniform> u_b: BloomUniform;
@group(0) @binding(1) var lo_tex: texture_2d<f32>;
@group(0) @binding(2) var hi_tex: texture_2d<f32>;
@group(0) @binding(3) var dst_tex: texture_storage_2d<rgba16float, write>;
@group(0) @binding(4) var lin_samp: sampler;

fn s_lo(uv: vec2<f32>) -> vec3<f32> {
    return max(textureSampleLevel(lo_tex, lin_samp, uv, 0.0).rgb, vec3<f32>(0.0));
}

@compute @workgroup_size(8, 8, 1)
fn cs_bloom_up(@builtin(global_invocation_id) gid: vec3<u32>) {
    let dw = u_b.dst_dims.x;
    let dh = u_b.dst_dims.y;
    if gid.x >= dw || gid.y >= dh {
        return;
    }
    let uv = (vec2<f32>(gid.xy) + vec2<f32>(0.5)) / vec2<f32>(f32(dw), f32(dh));
    let tx = 1.0 / vec2<f32>(f32(u_b.src_dims.x), f32(u_b.src_dims.y));

    let tent = (
        s_lo(uv + tx * vec2<f32>(-1.0, -1.0))
        + s_lo(uv + tx * vec2<f32>(1.0, -1.0))
        + s_lo(uv + tx * vec2<f32>(-1.0, 1.0))
        + s_lo(uv + tx * vec2<f32>(1.0, 1.0))
        + (s_lo(uv + tx * vec2<f32>(0.0, -1.0))
            + s_lo(uv + tx * vec2<f32>(-1.0, 0.0))
            + s_lo(uv + tx * vec2<f32>(1.0, 0.0))
            + s_lo(uv + tx * vec2<f32>(0.0, 1.0))) * 2.0
        + s_lo(uv) * 4.0
    ) * (1.0 / 16.0);

    let hi = max(textureLoad(hi_tex, vec2<i32>(gid.xy), 0).rgb, vec3<f32>(0.0));
    let w_lo = u_b.params.z;
    let out_c = hi * (1.0 - w_lo) + tent * w_lo;
    textureStore(dst_tex, vec2<i32>(gid.xy), vec4<f32>(out_c, 1.0));
}
"#;

#[repr(C)]
#[derive(Clone, Copy, Default, Pod, Zeroable)]
struct BloomUniform {
    src_dims: [u32; 2],
    dst_dims: [u32; 2],
    params: [f32; 4],
}

struct BloomTargets {
    src_dims: (u32, u32),
    mip_dims: [(u32, u32); MIP_LEVELS],
    _down_tex: Vec<wgpu::Texture>,
    down_views: Vec<wgpu::TextureView>,
    _up_tex: Vec<wgpu::Texture>,
    up_views: Vec<wgpu::TextureView>,
    down_bgs: Vec<wgpu::BindGroup>,
    up_bgs: Vec<wgpu::BindGroup>,
}

pub enum BloomSource<'a> {
    Texture(&'a wgpu::TextureView),
    Buffer(&'a wgpu::Buffer),
}

pub struct BloomPipeline {
    prefilter_tex_bgl: wgpu::BindGroupLayout,
    prefilter_buf_bgl: wgpu::BindGroupLayout,
    up_bgl: wgpu::BindGroupLayout,
    prefilter_tex_pipe: wgpu::ComputePipeline,
    prefilter_buf_pipe: wgpu::ComputePipeline,
    down_pipe: wgpu::ComputePipeline,
    up_pipe: wgpu::ComputePipeline,
    u_prefilter: wgpu::Buffer,
    u_down: Vec<wgpu::Buffer>,
    u_up: Vec<wgpu::Buffer>,
    sampler: wgpu::Sampler,
    _black_tex: wgpu::Texture,
    black_view: wgpu::TextureView,
    targets: Option<BloomTargets>,
}

fn mk_bloom_tex(device: &wgpu::Device, label: &str, w: u32, h: u32) -> (wgpu::Texture, wgpu::TextureView) {
    let tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width: w.max(1),
            height: h.max(1),
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba16Float,
        usage: wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    });
    let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
    (tex, view)
}

impl BloomPipeline {
    pub fn new(device: &wgpu::Device) -> Self {
        let mk_u = |label: &str| {
            device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some(label),
                contents: bytemuck::bytes_of(&BloomUniform::default()),
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            })
        };
        let u_prefilter = mk_u("e3d_bloom_u_pre");
        let u_down = (0..MIP_LEVELS - 1)
            .map(|i| mk_u(&format!("e3d_bloom_u_d{i}")))
            .collect();
        let u_up = (0..MIP_LEVELS - 1)
            .map(|i| mk_u(&format!("e3d_bloom_u_u{i}")))
            .collect();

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
        let tex_ro = |binding: u32| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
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
        let samp_entry = |binding: u32| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
            count: None,
        };

        let prefilter_tex_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("e3d_bloom_tex_bgl"),
            entries: &[u_entry(0), tex_ro(1), tex_wo(2), samp_entry(3)],
        });
        let prefilter_buf_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("e3d_bloom_buf_bgl"),
            entries: &[
                u_entry(0),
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
                tex_wo(2),
            ],
        });
        let up_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("e3d_bloom_up_bgl"),
            entries: &[u_entry(0), tex_ro(1), tex_ro(2), tex_wo(3), samp_entry(4)],
        });

        let mod_tex = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("e3d_bloom_tex_sh"),
            source: wgpu::ShaderSource::Wgsl(WGSL_BLOOM.into()),
        });
        let mod_buf = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("e3d_bloom_buf_sh"),
            source: wgpu::ShaderSource::Wgsl(WGSL_BLOOM_BUF.into()),
        });
        let mod_up = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("e3d_bloom_up_sh"),
            source: wgpu::ShaderSource::Wgsl(WGSL_BLOOM_UP.into()),
        });

        let tex_pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("e3d_bloom_tex_pl"),
            bind_group_layouts: &[&prefilter_tex_bgl],
            immediate_size: 0,
        });
        let buf_pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("e3d_bloom_buf_pl"),
            bind_group_layouts: &[&prefilter_buf_bgl],
            immediate_size: 0,
        });
        let up_pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("e3d_bloom_up_pl"),
            bind_group_layouts: &[&up_bgl],
            immediate_size: 0,
        });

        let mk_pipe = |label: &str, pl: &wgpu::PipelineLayout, m: &wgpu::ShaderModule, ep: &str| {
            device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some(label),
                layout: Some(pl),
                module: m,
                entry_point: Some(ep),
                compilation_options: Default::default(),
                cache: None,
            })
        };

        let prefilter_tex_pipe =
            mk_pipe("e3d_bloom_pre_tex", &tex_pl, &mod_tex, "cs_bloom_prefilter_tex");
        let down_pipe = mk_pipe("e3d_bloom_down", &tex_pl, &mod_tex, "cs_bloom_down");
        let prefilter_buf_pipe =
            mk_pipe("e3d_bloom_pre_buf", &buf_pl, &mod_buf, "cs_bloom_prefilter_buf");
        let up_pipe = mk_pipe("e3d_bloom_up", &up_pl, &mod_up, "cs_bloom_up");

        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("e3d_bloom_samp"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });

        let (black_tex, black_view) = mk_bloom_tex(device, "e3d_bloom_black", 1, 1);

        Self {
            prefilter_tex_bgl,
            prefilter_buf_bgl,
            up_bgl,
            prefilter_tex_pipe,
            prefilter_buf_pipe,
            down_pipe,
            up_pipe,
            u_prefilter,
            u_down,
            u_up,
            sampler,
            _black_tex: black_tex,
            black_view,
            targets: None,
        }
    }

    fn ensure_targets(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, src_dims: (u32, u32)) {
        if self.targets.as_ref().is_some_and(|t| t.src_dims == src_dims) {
            return;
        }
        let mut mip_dims = [(1u32, 1u32); MIP_LEVELS];
        let mut w = (src_dims.0 / 2).max(1);
        let mut h = (src_dims.1 / 2).max(1);
        for d in &mut mip_dims {
            *d = (w, h);
            w = (w / 2).max(1);
            h = (h / 2).max(1);
        }

        let mut down_tex = Vec::with_capacity(MIP_LEVELS);
        let mut down_views = Vec::with_capacity(MIP_LEVELS);
        for (i, &(mw, mh)) in mip_dims.iter().enumerate() {
            let (tex, view) = mk_bloom_tex(device, &format!("e3d_bloom_d{i}"), mw, mh);
            down_tex.push(tex);
            down_views.push(view);
        }
        let mut up_tex = Vec::with_capacity(MIP_LEVELS - 1);
        let mut up_views = Vec::with_capacity(MIP_LEVELS - 1);
        for (i, &(mw, mh)) in mip_dims.iter().take(MIP_LEVELS - 1).enumerate() {
            let (tex, view) = mk_bloom_tex(device, &format!("e3d_bloom_u{i}"), mw, mh);
            up_tex.push(tex);
            up_views.push(view);
        }

        let mut down_bgs = Vec::with_capacity(MIP_LEVELS - 1);
        for i in 0..MIP_LEVELS - 1 {
            let u = BloomUniform {
                src_dims: [mip_dims[i].0, mip_dims[i].1],
                dst_dims: [mip_dims[i + 1].0, mip_dims[i + 1].1],
                params: [0.0; 4],
            };
            queue.write_buffer(&self.u_down[i], 0, bytemuck::bytes_of(&u));
            down_bgs.push(device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("e3d_bloom_down_bg"),
                layout: &self.prefilter_tex_bgl,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: self.u_down[i].as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(&down_views[i]),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::TextureView(&down_views[i + 1]),
                    },
                    wgpu::BindGroupEntry {
                        binding: 3,
                        resource: wgpu::BindingResource::Sampler(&self.sampler),
                    },
                ],
            }));
        }

        let mut up_bgs = Vec::with_capacity(MIP_LEVELS - 1);
        for i in (0..MIP_LEVELS - 1).rev() {
            let lo_view = if i == MIP_LEVELS - 2 {
                &down_views[MIP_LEVELS - 1]
            } else {
                &up_views[i + 1]
            };
            let u = BloomUniform {
                src_dims: [mip_dims[i + 1].0, mip_dims[i + 1].1],
                dst_dims: [mip_dims[i].0, mip_dims[i].1],
                params: [0.0, 0.0, 0.56, 0.0],
            };
            queue.write_buffer(&self.u_up[i], 0, bytemuck::bytes_of(&u));
            up_bgs.push(device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("e3d_bloom_up_bg"),
                layout: &self.up_bgl,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: self.u_up[i].as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(lo_view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::TextureView(&down_views[i]),
                    },
                    wgpu::BindGroupEntry {
                        binding: 3,
                        resource: wgpu::BindingResource::TextureView(&up_views[i]),
                    },
                    wgpu::BindGroupEntry {
                        binding: 4,
                        resource: wgpu::BindingResource::Sampler(&self.sampler),
                    },
                ],
            }));
        }

        self.targets = Some(BloomTargets {
            src_dims,
            mip_dims,
            _down_tex: down_tex,
            down_views,
            _up_tex: up_tex,
            up_views,
            down_bgs,
            up_bgs,
        });
    }

    fn dispatch_pyramid(&self, encoder: &mut wgpu::CommandEncoder) -> &wgpu::TextureView {
        let t = self.targets.as_ref().unwrap();
        for (i, bg) in t.down_bgs.iter().enumerate() {
            let (dw, dh) = t.mip_dims[i + 1];
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("e3d_bloom_down_pass"),
                timestamp_writes: None,
            });
            pass.set_pipeline(&self.down_pipe);
            pass.set_bind_group(0, bg, &[]);
            pass.dispatch_workgroups(dw.div_ceil(8), dh.div_ceil(8), 1);
        }
        for (step, bg) in t.up_bgs.iter().enumerate() {
            let target_lvl = (MIP_LEVELS - 2) - step;
            let (dw, dh) = t.mip_dims[target_lvl];
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("e3d_bloom_up_pass"),
                timestamp_writes: None,
            });
            pass.set_pipeline(&self.up_pipe);
            pass.set_bind_group(0, bg, &[]);
            pass.dispatch_workgroups(dw.div_ceil(8), dh.div_ceil(8), 1);
        }
        &t.up_views[0]
    }

    pub fn run(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        src: BloomSource<'_>,
        src_dims: (u32, u32),
        enabled: bool,
    ) -> (&wgpu::TextureView, &wgpu::Sampler) {
        if !enabled || src_dims.0 < 8 || src_dims.1 < 8 {
            return (&self.black_view, &self.sampler);
        }
        self.ensure_targets(device, queue, src_dims);
        let t = self.targets.as_ref().unwrap();
        let (dw, dh) = t.mip_dims[0];
        let u = BloomUniform {
            src_dims: [src_dims.0, src_dims.1],
            dst_dims: [dw, dh],
            params: [1.05, 0.45, 0.0, 0.0],
        };
        queue.write_buffer(&self.u_prefilter, 0, bytemuck::bytes_of(&u));
        let (pipe, bg) = match src {
            BloomSource::Texture(src_view) => (
                &self.prefilter_tex_pipe,
                device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("e3d_bloom_pre_tex_bg"),
                    layout: &self.prefilter_tex_bgl,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: self.u_prefilter.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: wgpu::BindingResource::TextureView(src_view),
                        },
                        wgpu::BindGroupEntry {
                            binding: 2,
                            resource: wgpu::BindingResource::TextureView(&t.down_views[0]),
                        },
                        wgpu::BindGroupEntry {
                            binding: 3,
                            resource: wgpu::BindingResource::Sampler(&self.sampler),
                        },
                    ],
                }),
            ),
            BloomSource::Buffer(src_buf) => (
                &self.prefilter_buf_pipe,
                device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("e3d_bloom_pre_buf_bg"),
                    layout: &self.prefilter_buf_bgl,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: self.u_prefilter.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: src_buf.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 2,
                            resource: wgpu::BindingResource::TextureView(&t.down_views[0]),
                        },
                    ],
                }),
            ),
        };
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("e3d_bloom_pre_pass"),
                timestamp_writes: None,
            });
            pass.set_pipeline(pipe);
            pass.set_bind_group(0, &bg, &[]);
            pass.dispatch_workgroups(dw.div_ceil(8), dh.div_ceil(8), 1);
        }
        (self.dispatch_pyramid(encoder), &self.sampler)
    }
}
