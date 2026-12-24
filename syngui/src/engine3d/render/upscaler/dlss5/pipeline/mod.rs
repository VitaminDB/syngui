use super::shm::ShmTransport;
use crate::engine3d::render::upscaler::Dlss5Config;
use bytemuck::{Pod, Zeroable};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use wgpu::util::DeviceExt;

const WGSL_DLSS5_ENCODE: &str = r#"
struct EncodeUniform {
    src_dims: vec2<u32>,
    dst_dims: vec2<u32>,
};

@group(0) @binding(0) var<uniform> u_enc: EncodeUniform;
@group(0) @binding(1) var src_tex: texture_2d<f32>;
@group(0) @binding(2) var dst_tex: texture_storage_2d<rgba8unorm, write>;
@group(0) @binding(3) var lin_sampler: sampler;

fn lin_to_srgb(c: vec3<f32>) -> vec3<f32> {
    let v = clamp(c, vec3<f32>(0.0), vec3<f32>(1.0));
    let lo = v * 12.92;
    let hi = 1.055 * pow(max(v, vec3<f32>(1e-6)), vec3<f32>(1.0 / 2.4)) - vec3<f32>(0.055);
    return select(hi, lo, v <= vec3<f32>(0.0031308));
}

@compute @workgroup_size(8, 8, 1)
fn cs_dlss5_encode(@builtin(global_invocation_id) gid: vec3<u32>) {
    let dw = u_enc.dst_dims.x;
    let dh = u_enc.dst_dims.y;
    if gid.x >= dw || gid.y >= dh {
        return;
    }
    let uv = (vec2<f32>(gid.xy) + vec2<f32>(0.5)) / vec2<f32>(f32(dw), f32(dh));
    let c = textureSampleLevel(src_tex, lin_sampler, uv, 0.0).rgb;
    textureStore(dst_tex, vec2<i32>(gid.xy), vec4<f32>(lin_to_srgb(c), 1.0));
}
"#;

const WGSL_DLSS5_COMPOSE: &str = r#"
struct ComposeUniform {
    dims: vec2<u32>,
    intensity: f32,
    direct_replace: u32,
};

@group(0) @binding(0) var<uniform> u_cmp: ComposeUniform;
@group(0) @binding(1) var orig_tex: texture_2d<f32>;
@group(0) @binding(2) var ref_tex: texture_2d<f32>;
@group(0) @binding(3) var ans_tex: texture_2d<f32>;
@group(0) @binding(4) var out_tex: texture_storage_2d<rgba16float, write>;
@group(0) @binding(5) var lin_sampler: sampler;

fn lin_to_srgb(c: vec3<f32>) -> vec3<f32> {
    let v = clamp(c, vec3<f32>(0.0), vec3<f32>(1.0));
    let lo = v * 12.92;
    let hi = 1.055 * pow(max(v, vec3<f32>(1e-6)), vec3<f32>(1.0 / 2.4)) - vec3<f32>(0.055);
    return select(hi, lo, v <= vec3<f32>(0.0031308));
}

fn srgb_to_lin(c: vec3<f32>) -> vec3<f32> {
    let v = clamp(c, vec3<f32>(0.0), vec3<f32>(1.0));
    let lo = v / 12.92;
    let hi = pow((v + vec3<f32>(0.055)) / 1.055, vec3<f32>(2.4));
    return select(hi, lo, v <= vec3<f32>(0.04045));
}

@compute @workgroup_size(8, 8, 1)
fn cs_dlss5_compose(@builtin(global_invocation_id) gid: vec3<u32>) {
    let w = u_cmp.dims.x;
    let h = u_cmp.dims.y;
    if gid.x >= w || gid.y >= h {
        return;
    }
    let p = vec2<i32>(gid.xy);
    let orig_lin = max(textureLoad(orig_tex, p, 0).rgb, vec3<f32>(0.0));
    let orig_srgb = lin_to_srgb(orig_lin);

    let uv = (vec2<f32>(gid.xy) + vec2<f32>(0.5)) / vec2<f32>(f32(w), f32(h));
    let ref_srgb = textureSampleLevel(ref_tex, lin_sampler, uv, 0.0).rgb;
    let ans_srgb = textureSampleLevel(ans_tex, lin_sampler, uv, 0.0).rgb;

    let inv = vec2<f32>(1.0 / f32(w), 1.0 / f32(h));
    let o_l = lin_to_srgb(max(textureLoad(orig_tex, clamp(p + vec2<i32>(-2, 0), vec2<i32>(0), vec2<i32>(i32(w) - 1, i32(h) - 1)), 0).rgb, vec3<f32>(0.0)));
    let o_r = lin_to_srgb(max(textureLoad(orig_tex, clamp(p + vec2<i32>(2, 0), vec2<i32>(0), vec2<i32>(i32(w) - 1, i32(h) - 1)), 0).rgb, vec3<f32>(0.0)));
    let o_u = lin_to_srgb(max(textureLoad(orig_tex, clamp(p + vec2<i32>(0, -2), vec2<i32>(0), vec2<i32>(i32(w) - 1, i32(h) - 1)), 0).rgb, vec3<f32>(0.0)));
    let o_d = lin_to_srgb(max(textureLoad(orig_tex, clamp(p + vec2<i32>(0, 2), vec2<i32>(0), vec2<i32>(i32(w) - 1, i32(h) - 1)), 0).rgb, vec3<f32>(0.0)));
    let r_l = textureSampleLevel(ref_tex, lin_sampler, uv + vec2<f32>(-2.0 * inv.x, 0.0), 0.0).rgb;
    let r_r = textureSampleLevel(ref_tex, lin_sampler, uv + vec2<f32>(2.0 * inv.x, 0.0), 0.0).rgb;
    let r_u = textureSampleLevel(ref_tex, lin_sampler, uv + vec2<f32>(0.0, -2.0 * inv.y), 0.0).rgb;
    let r_d = textureSampleLevel(ref_tex, lin_sampler, uv + vec2<f32>(0.0, 2.0 * inv.y), 0.0).rgb;

    var composed_srgb: vec3<f32>;
    if u_cmp.direct_replace != 0u {
        composed_srgb = ans_srgb;
    } else {
        let luma_w = vec3<f32>(0.2126, 0.7152, 0.0722);
        let l_ref = dot(ref_srgb, luma_w);
        let l_ans = dot(ans_srgb, luma_w);
        let ratio = clamp((l_ans + 0.05) / (l_ref + 0.05), 0.55, 1.75);
        let scaled = orig_srgb * ratio;
        let chroma_edit = (ans_srgb - ref_srgb * ratio) * 0.72;
        composed_srgb = clamp(scaled + chroma_edit, vec3<f32>(0.0), vec3<f32>(1.0));
    }

    let d0 = length(orig_srgb - ref_srgb);
    let d1 = max(max(length(o_l - r_l), length(o_r - r_r)), max(length(o_u - r_u), length(o_d - r_d)));
    let disoccl = max(d0, d1 * 0.85);
    let valid_w = 1.0 - smoothstep(0.035, 0.14, disoccl);
    let blended = mix(orig_srgb, composed_srgb, clamp(u_cmp.intensity, 0.0, 1.0) * valid_w);
    textureStore(out_tex, p, vec4<f32>(srgb_to_lin(blended), 1.0));
}
"#;

#[repr(C)]
#[derive(Clone, Copy, Default, Pod, Zeroable)]
struct EncodeUniform {
    src_dims: [u32; 2],
    dst_dims: [u32; 2],
}

#[repr(C)]
#[derive(Clone, Copy, Default, Pod, Zeroable)]
struct ComposeUniform {
    dims: [u32; 2],
    intensity: f32,
    direct_replace: u32,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum StagingState {
    Idle,
    CopyEncoded,
    Mapping,
}

struct StagingSlot {
    buf: wgpu::Buffer,
    state: StagingState,
    ready: Arc<AtomicBool>,
}

struct Dlss5Targets {
    proxy_dims: (u32, u32),
    display_dims: (u32, u32),
    padded_row: u32,
    proxy_tex: wgpu::Texture,
    proxy_view: wgpu::TextureView,
    ref_tex: wgpu::Texture,
    ref_view: wgpu::TextureView,
    ans_tex: wgpu::Texture,
    ans_view: wgpu::TextureView,
    final_tex: wgpu::Texture,
    final_view: wgpu::TextureView,
    staging: [StagingSlot; 3],
    pending_ref_bytes: Vec<u8>,
    has_answer: bool,
    generation: u64,
}

pub struct Dlss5Pipeline {
    transport: ShmTransport,
    enc_buf: wgpu::Buffer,
    cmp_buf: wgpu::Buffer,
    enc_bgl: wgpu::BindGroupLayout,
    cmp_bgl: wgpu::BindGroupLayout,
    enc_pipe: wgpu::ComputePipeline,
    cmp_pipe: wgpu::ComputePipeline,
    sampler: wgpu::Sampler,
    targets: Option<Dlss5Targets>,
    next_gen: u64,
    active_passes: u32,
}

impl Dlss5Pipeline {
    pub fn new(device: &wgpu::Device) -> Self {
        let enc_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("e3d_dlss5_enc_u"),
            contents: bytemuck::bytes_of(&EncodeUniform::default()),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });
        let cmp_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("e3d_dlss5_cmp_u"),
            contents: bytemuck::bytes_of(&ComposeUniform::default()),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });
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
        let tex_wo = |binding: u32, format: wgpu::TextureFormat| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty: wgpu::BindingType::StorageTexture {
                access: wgpu::StorageTextureAccess::WriteOnly,
                format,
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

        let enc_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("e3d_dlss5_enc_bgl"),
            entries: &[
                u_entry(0),
                tex_ro(1),
                tex_wo(2, wgpu::TextureFormat::Rgba8Unorm),
                samp_entry(3),
            ],
        });
        let cmp_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("e3d_dlss5_cmp_bgl"),
            entries: &[
                u_entry(0),
                tex_ro(1),
                tex_ro(2),
                tex_ro(3),
                tex_wo(4, wgpu::TextureFormat::Rgba16Float),
                samp_entry(5),
            ],
        });

        let enc_mod = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("e3d_dlss5_enc_shader"),
            source: wgpu::ShaderSource::Wgsl(WGSL_DLSS5_ENCODE.into()),
        });
        let enc_pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("e3d_dlss5_enc_pl"),
            bind_group_layouts: &[&enc_bgl],
            immediate_size: 0,
        });
        let enc_pipe = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("e3d_dlss5_enc_pipe"),
            layout: Some(&enc_pl),
            module: &enc_mod,
            entry_point: Some("cs_dlss5_encode"),
            compilation_options: Default::default(),
            cache: None,
        });

        let cmp_mod = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("e3d_dlss5_cmp_shader"),
            source: wgpu::ShaderSource::Wgsl(WGSL_DLSS5_COMPOSE.into()),
        });
        let cmp_pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("e3d_dlss5_cmp_pl"),
            bind_group_layouts: &[&cmp_bgl],
            immediate_size: 0,
        });
        let cmp_pipe = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("e3d_dlss5_cmp_pipe"),
            layout: Some(&cmp_pl),
            module: &cmp_mod,
            entry_point: Some("cs_dlss5_compose"),
            compilation_options: Default::default(),
            cache: None,
        });

        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("e3d_dlss5_sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });

        Self {
            transport: ShmTransport::new(),
            enc_buf,
            cmp_buf,
            enc_bgl,
            cmp_bgl,
            enc_pipe,
            cmp_pipe,
            sampler,
            targets: None,
            next_gen: 100_000,
            active_passes: 0,
        }
    }

    pub fn active_passes(&self) -> u32 {
        self.active_passes
    }

    pub fn clear_active(&mut self) {
        self.active_passes = 0;
    }

    pub fn final_texture(&self) -> Option<&wgpu::Texture> {
        self.targets
            .as_ref()
            .filter(|t| t.has_answer && self.active_passes > 0)
            .map(|t| &t.final_tex)
    }

    fn compute_proxy_dims(display_dims: (u32, u32), working_scale: f32) -> (u32, u32) {
        let sc = working_scale.clamp(0.40, 1.0);
        let mut pw = ((display_dims.0 as f32) * sc).round() as u32;
        let mut ph = ((display_dims.1 as f32) * sc).round() as u32;
        if pw > 1920 {
            let k = 1920.0 / (pw as f32);
            pw = 1920;
            ph = ((ph as f32) * k).round() as u32;
        }
        pw = ((pw.max(320) + 7) & !7).min(display_dims.0.max(320));
        ph = ((ph.max(180) + 7) & !7).min(display_dims.1.max(180));
        (pw, ph)
    }

    fn ensure_targets(
        &mut self,
        device: &wgpu::Device,
        proxy_dims: (u32, u32),
        display_dims: (u32, u32),
    ) {
        let same = self
            .targets
            .as_ref()
            .is_some_and(|t| t.proxy_dims == proxy_dims && t.display_dims == display_dims);
        if same {
            return;
        }
        let (pw, ph) = proxy_dims;
        let (dw, dh) = display_dims;
        let mk_rgba8 = |label: &str, usage: wgpu::TextureUsages| {
            let tex = device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d {
                    width: pw,
                    height: ph,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage,
                view_formats: &[],
            });
            let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
            (tex, view)
        };
        let (proxy_tex, proxy_view) = mk_rgba8(
            "e3d_dlss5_proxy",
            wgpu::TextureUsages::STORAGE_BINDING
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_SRC,
        );
        let (ref_tex, ref_view) = mk_rgba8(
            "e3d_dlss5_ref",
            wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        );
        let (ans_tex, ans_view) = mk_rgba8(
            "e3d_dlss5_ans",
            wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        );
        let final_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("e3d_dlss5_final"),
            size: wgpu::Extent3d {
                width: dw,
                height: dh,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba16Float,
            usage: wgpu::TextureUsages::STORAGE_BINDING
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let final_view = final_tex.create_view(&wgpu::TextureViewDescriptor::default());

        let padded_row = (pw * 4).div_ceil(256) * 256;
        let buf_bytes = (padded_row as u64) * (ph as u64);
        let mk_slot = |label: &str| StagingSlot {
            buf: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: buf_bytes,
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            }),
            state: StagingState::Idle,
            ready: Arc::new(AtomicBool::new(false)),
        };
        let generation = self.next_gen;
        self.next_gen += 1;
        self.targets = Some(Dlss5Targets {
            proxy_dims,
            display_dims,
            padded_row,
            proxy_tex,
            proxy_view,
            ref_tex,
            ref_view,
            ans_tex,
            ans_view,
            final_tex,
            final_view,
            staging: [
                mk_slot("e3d_dlss5_stg0"),
                mk_slot("e3d_dlss5_stg1"),
                mk_slot("e3d_dlss5_stg2"),
            ],
            pending_ref_bytes: Vec::with_capacity((pw as usize) * (ph as usize) * 4),
            has_answer: false,
            generation,
        });
    }

    pub fn process(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        cfg: Dlss5Config,
        src_view: &wgpu::TextureView,
        display_dims: (u32, u32),
    ) -> Option<(&wgpu::TextureView, u64)> {
        if cfg.passes == 0 || display_dims.0 < 64 || display_dims.1 < 64 {
            self.active_passes = 0;
            return None;
        }
        let proxy_dims = Self::compute_proxy_dims(display_dims, cfg.working_scale);
        let need_bytes = (proxy_dims.0 as usize) * (proxy_dims.1 as usize) * 4;
        if !self.transport.ensure_connected(need_bytes) {
            self.active_passes = 0;
            return None;
        }
        self.transport.sync_config(cfg, proxy_dims.0, proxy_dims.1);
        self.ensure_targets(device, proxy_dims, display_dims);

        let _ = device.poll(wgpu::PollType::Poll);

        let t = self.targets.as_mut().unwrap();
        let (pw, ph) = t.proxy_dims;
        let (dw, dh) = t.display_dims;

        if let Some((aw, ah, answer_bytes)) = self.transport.try_collect_answer() {
            let need = (pw as usize) * (ph as usize) * 4;
            if aw == pw && ah == ph && t.pending_ref_bytes.len() == need {
                queue.write_texture(
                    wgpu::TexelCopyTextureInfo {
                        texture: &t.ans_tex,
                        mip_level: 0,
                        origin: wgpu::Origin3d::ZERO,
                        aspect: wgpu::TextureAspect::All,
                    },
                    answer_bytes,
                    wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(pw * 4),
                        rows_per_image: Some(ph),
                    },
                    wgpu::Extent3d {
                        width: pw,
                        height: ph,
                        depth_or_array_layers: 1,
                    },
                );
                queue.write_texture(
                    wgpu::TexelCopyTextureInfo {
                        texture: &t.ref_tex,
                        mip_level: 0,
                        origin: wgpu::Origin3d::ZERO,
                        aspect: wgpu::TextureAspect::All,
                    },
                    &t.pending_ref_bytes,
                    wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(pw * 4),
                        rows_per_image: Some(ph),
                    },
                    wgpu::Extent3d {
                        width: pw,
                        height: ph,
                        depth_or_array_layers: 1,
                    },
                );
                t.has_answer = true;
            }
        }

        for slot in &mut t.staging {
            if slot.state == StagingState::CopyEncoded {
                slot.state = StagingState::Mapping;
                slot.ready.store(false, Ordering::Release);
                let flag = Arc::clone(&slot.ready);
                slot.buf.slice(..).map_async(wgpu::MapMode::Read, move |res| {
                    if res.is_ok() {
                        flag.store(true, Ordering::Release);
                    }
                });
            }
        }
        let _ = device.poll(wgpu::PollType::Poll);

        if !self.transport.is_busy() {
            for slot in &mut t.staging {
                if slot.state == StagingState::Mapping && slot.ready.load(Ordering::Acquire) {
                    let slice = slot.buf.slice(..);
                    let data = slice.get_mapped_range();
                    let sent = self.transport.submit_proxy_rows(
                        pw,
                        ph,
                        &data,
                        t.padded_row as usize,
                    );
                    if sent {
                        let row_bytes = (pw as usize) * 4;
                        let padded = t.padded_row as usize;
                        t.pending_ref_bytes.resize(row_bytes * (ph as usize), 0);
                        if padded == row_bytes {
                            t.pending_ref_bytes.copy_from_slice(&data[..row_bytes * (ph as usize)]);
                        } else {
                            for y in 0..ph as usize {
                                let src = &data[y * padded..y * padded + row_bytes];
                                let dst = &mut t.pending_ref_bytes[y * row_bytes..(y + 1) * row_bytes];
                                dst.copy_from_slice(src);
                            }
                        }
                    }
                    drop(data);
                    slot.buf.unmap();
                    slot.state = StagingState::Idle;
                    slot.ready.store(false, Ordering::Release);
                    if sent {
                        break;
                    }
                }
            }
        }

        let idle_idx = t
            .staging
            .iter()
            .position(|s| s.state == StagingState::Idle);
        if let Some(pick) = idle_idx {
            let enc_u = EncodeUniform {
                src_dims: [dw, dh],
                dst_dims: [pw, ph],
            };
            queue.write_buffer(&self.enc_buf, 0, bytemuck::bytes_of(&enc_u));
            let enc_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("e3d_dlss5_enc_bg"),
                layout: &self.enc_bgl,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: self.enc_buf.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(src_view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::TextureView(&t.proxy_view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 3,
                        resource: wgpu::BindingResource::Sampler(&self.sampler),
                    },
                ],
            });
            {
                let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                    label: Some("e3d_dlss5_encode"),
                    timestamp_writes: None,
                });
                pass.set_pipeline(&self.enc_pipe);
                pass.set_bind_group(0, &enc_bg, &[]);
                pass.dispatch_workgroups(pw.div_ceil(8), ph.div_ceil(8), 1);
            }
            encoder.copy_texture_to_buffer(
                wgpu::TexelCopyTextureInfo {
                    texture: &t.proxy_tex,
                    mip_level: 0,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                wgpu::TexelCopyBufferInfo {
                    buffer: &t.staging[pick].buf,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(t.padded_row),
                        rows_per_image: Some(ph),
                    },
                },
                wgpu::Extent3d {
                    width: pw,
                    height: ph,
                    depth_or_array_layers: 1,
                },
            );
            t.staging[pick].state = StagingState::CopyEncoded;
        }

        if !t.has_answer {
            self.active_passes = if self.transport.model_active() {
                cfg.passes
            } else {
                0
            };
            return None;
        }

        self.active_passes = cfg.passes.clamp(1, 8);
        let cmp_u = ComposeUniform {
            dims: [dw, dh],
            intensity: cfg.intensity.clamp(0.0, 1.0),
            direct_replace: if pw == dw && ph == dh { 1 } else { 0 },
        };
        queue.write_buffer(&self.cmp_buf, 0, bytemuck::bytes_of(&cmp_u));
        let cmp_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("e3d_dlss5_cmp_bg"),
            layout: &self.cmp_bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: self.cmp_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(src_view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(&t.ref_view),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(&t.ans_view),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: wgpu::BindingResource::TextureView(&t.final_view),
                },
                wgpu::BindGroupEntry {
                    binding: 5,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
            ],
        });
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("e3d_dlss5_compose"),
                timestamp_writes: None,
            });
            pass.set_pipeline(&self.cmp_pipe);
            pass.set_bind_group(0, &cmp_bg, &[]);
            pass.dispatch_workgroups(dw.div_ceil(8), dh.div_ceil(8), 1);
        }
        Some((&t.final_view, t.generation))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_dlss5_shm_roundtrip_if_helper_running() {
        let mut tr = ShmTransport::new();
        let w = 640u32;
        let h = 360u32;
        if !tr.ensure_connected((w * h * 4) as usize) {
            return;
        }
        let cfg = Dlss5Config {
            passes: 2,
            style: 0,
            intensity: 1.0,
            local_tone: 1.0,
            local_structure: 1.0,
            sharpness: 0.0,
            working_scale: 1.0,
        };
        tr.sync_config(cfg, w, h);
        let mut img = vec![0u8; (w * h * 4) as usize];
        for y in 0..h {
            for x in 0..w {
                let i = ((y * w + x) * 4) as usize;
                let chk = (((x / 24) + (y / 24)) & 1) as u8;
                img[i] = ((x * 255 / w) as u8).saturating_add(chk * 40);
                img[i + 1] = ((y * 255 / h) as u8).saturating_add(chk * 25);
                img[i + 2] = 90u8.saturating_add(chk * 55);
                img[i + 3] = 255;
            }
        }
        assert!(tr.submit_proxy_rows(w, h, &img, (w * 4) as usize));
        let start = std::time::Instant::now();
        let mut got = None;
        while start.elapsed() < std::time::Duration::from_secs(12) {
            if let Some((aw, ah, bytes)) = tr.try_collect_answer() {
                got = Some((aw, ah, bytes.to_vec()));
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let (aw, ah, out) = got.expect("dlss5 helper answer");
        assert_eq!((aw, ah), (w, h));
        let mut diff_sum = 0u64;
        for (a, b) in img.iter().zip(out.iter()) {
            diff_sum += (*a as i32 - *b as i32).unsigned_abs() as u64;
        }
        let mean_diff = diff_sum as f64 / (w as f64 * h as f64 * 4.0);
        eprintln!(
            "dlss5 live test: {}x{} passes=2 mean_diff={mean_diff:.2}/255 eval_ms={:.1} features={}",
            aw,
            ah,
            tr.eval_ms(),
            tr.active_features()
        );
        assert!(mean_diff > 0.2, "expected real DLSS 5 neural edit, got {mean_diff:.3}");
    }
}
