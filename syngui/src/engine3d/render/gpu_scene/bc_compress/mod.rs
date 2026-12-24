mod shader;
#[cfg(test)]
mod tests;

use crate::engine3d::materials::TextureFormat3D;
use shader::WGSL_BC_COMPRESS;

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct DownsampleParams {
    src_w: u32,
    src_h: u32,
    dst_w: u32,
    dst_h: u32,
    is_normal: u32,
    _pad0: u32,
    _pad1: u32,
    _pad2: u32,
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct BcEncodeParams {
    width: u32,
    height: u32,
    blocks_x: u32,
    blocks_y: u32,
}

pub fn bc_mip_level_bytes(width: u32, height: u32) -> usize {
    let bx = width.div_ceil(4).max(1) as usize;
    let by = height.div_ceil(4).max(1) as usize;
    bx * by * 16
}

pub fn bc_mipchain_bytes(width: u32, height: u32, mip_count: u32) -> usize {
    let mut cw = width.max(1);
    let mut ch = height.max(1);
    let mut total = 0usize;
    for _ in 0..mip_count.max(1) {
        total += bc_mip_level_bytes(cw, ch);
        cw = (cw >> 1).max(1);
        ch = (ch >> 1).max(1);
    }
    total
}

pub fn max_mip_count(width: u32, height: u32) -> u32 {
    let m = width.max(height).max(1);
    (32 - m.leading_zeros()).min(14)
}

pub struct GpuBcCompressor {
    device: wgpu::Device,
    queue: wgpu::Queue,
    bgl: wgpu::BindGroupLayout,
    downsample_pipe: wgpu::ComputePipeline,
    bc5_pipe: wgpu::ComputePipeline,
    bc7_pipe: wgpu::ComputePipeline,
}

impl GpuBcCompressor {
    pub fn from_device(device: wgpu::Device, queue: wgpu::Queue) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("e3d_bc_compress_wgsl"),
            source: wgpu::ShaderSource::Wgsl(WGSL_BC_COMPRESS.into()),
        });
        let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("e3d_bc_compress_bgl"),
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
                        ty: wgpu::BufferBindingType::Storage { read_only: false },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("e3d_bc_compress_pl"),
            bind_group_layouts: &[&bgl],
            immediate_size: 0,
        });
        let mk = |entry: &str| {
            device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some(entry),
                layout: Some(&layout),
                module: &module,
                entry_point: Some(entry),
                compilation_options: Default::default(),
                cache: None,
            })
        };
        let downsample_pipe = mk("downsample_mip");
        let bc5_pipe = mk("encode_bc5");
        let bc7_pipe = mk("encode_bc7");
        Self {
            device,
            queue,
            bgl,
            downsample_pipe,
            bc5_pipe,
            bc7_pipe,
        }
    }

    pub fn new_headless() -> Result<Self, String> {
        let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor {
            backends: wgpu::Backends::PRIMARY,
            ..Default::default()
        });
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface: None,
            force_fallback_adapter: false,
        }))
        .map_err(|e| format!("bc adapter: {e}"))?;
        let want = wgpu::Features::TEXTURE_COMPRESSION_BC;
        let features = adapter.features() & want;
        let limits = adapter.limits();
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("e3d_bc_headless"),
            required_features: features,
            required_limits: limits,
            memory_hints: wgpu::MemoryHints::Performance,
            trace: wgpu::Trace::Off,
            experimental_features: wgpu::ExperimentalFeatures::disabled(),
        }))
        .map_err(|e| format!("bc device: {e}"))?;
        Ok(Self::from_device(device, queue))
    }

    pub fn device(&self) -> &wgpu::Device {
        &self.device
    }

    pub fn queue(&self) -> &wgpu::Queue {
        &self.queue
    }

    pub fn compress_mipchain(
        &self,
        width: u32,
        height: u32,
        rgba: &[u8],
        format: TextureFormat3D,
    ) -> Result<(Vec<u8>, u32), String> {
        if width == 0 || height == 0 || (width % 4) != 0 || (height % 4) != 0 {
            return Err(format!("BC dimensions must be non-zero multiples of 4, got {width}x{height}"));
        }
        let expected_rgba = (width as usize) * (height as usize) * 4;
        if rgba.len() != expected_rgba {
            return Err(format!("RGBA byte mismatch: {} != {}", rgba.len(), expected_rgba));
        }
        let pipe = match format {
            TextureFormat3D::Bc7RgbaUnorm => &self.bc7_pipe,
            TextureFormat3D::Bc5RgUnorm => &self.bc5_pipe,
            TextureFormat3D::Rgba8Unorm => return Err("compress_mipchain requires BC format".into()),
        };
        let is_normal = u32::from(format == TextureFormat3D::Bc5RgUnorm);
        let mip_count = max_mip_count(width, height);
        let total_out_bytes = bc_mipchain_bytes(width, height, mip_count);

        let mut mip_dims: Vec<(u32, u32)> = Vec::with_capacity(mip_count as usize);
        let mut cw = width;
        let mut ch = height;
        for _ in 0..mip_count {
            mip_dims.push((cw, ch));
            cw = (cw >> 1).max(1);
            ch = (ch >> 1).max(1);
        }

        let mut mip_rgba_bufs: Vec<wgpu::Buffer> = Vec::with_capacity(mip_count as usize);
        let mip0_buf = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("e3d_bc_mip0"),
            size: expected_rgba as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        self.queue.write_buffer(&mip0_buf, 0, rgba);
        mip_rgba_bufs.push(mip0_buf);

        for &(mw, mh) in mip_dims.iter().skip(1) {
            let sz = ((mw as u64) * (mh as u64) * 4).max(16);
            mip_rgba_bufs.push(self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("e3d_bc_mip_n"),
                size: sz,
                usage: wgpu::BufferUsages::STORAGE,
                mapped_at_creation: false,
            }));
        }

        let readback = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("e3d_bc_readback"),
            size: total_out_bytes.max(16) as u64,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let mut encoder = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("e3d_bc_encode_cmd"),
        });

        let mut tmp_uniforms: Vec<wgpu::Buffer> = Vec::new();
        let mut tmp_bgs: Vec<wgpu::BindGroup> = Vec::new();
        let mut tmp_mip_outs: Vec<(wgpu::Buffer, u64, u64)> = Vec::new();

        for m in 1..(mip_count as usize) {
            let (sw, sh) = mip_dims[m - 1];
            let (dw, dh) = mip_dims[m];
            let up = DownsampleParams {
                src_w: sw,
                src_h: sh,
                dst_w: dw,
                dst_h: dh,
                is_normal,
                _pad0: 0,
                _pad1: 0,
                _pad2: 0,
            };
            let ubuf = self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("e3d_bc_ds_u"),
                size: std::mem::size_of::<DownsampleParams>() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            self.queue.write_buffer(&ubuf, 0, bytemuck::bytes_of(&up));
            let bg = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("e3d_bc_ds_bg"),
                layout: &self.bgl,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: ubuf.as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 1, resource: mip_rgba_bufs[m - 1].as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 2, resource: mip_rgba_bufs[m].as_entire_binding() },
                ],
            });
            tmp_uniforms.push(ubuf);
            tmp_bgs.push(bg);
        }

        let ds_bg_count = tmp_bgs.len();
        let mut out_offset = 0u64;
        for m in 0..(mip_count as usize) {
            let (mw, mh) = mip_dims[m];
            let bx = mw.div_ceil(4).max(1);
            let by = mh.div_ceil(4).max(1);
            let mip_bytes = (bx as u64) * (by as u64) * 16;
            let ep = BcEncodeParams {
                width: mw,
                height: mh,
                blocks_x: bx,
                blocks_y: by,
            };
            let ubuf = self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("e3d_bc_enc_u"),
                size: std::mem::size_of::<BcEncodeParams>() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            self.queue.write_buffer(&ubuf, 0, bytemuck::bytes_of(&ep));
            let mip_out = self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("e3d_bc_mip_out"),
                size: mip_bytes,
                usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
                mapped_at_creation: false,
            });
            let bg = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("e3d_bc_enc_bg"),
                layout: &self.bgl,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: ubuf.as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 1, resource: mip_rgba_bufs[m].as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 2, resource: mip_out.as_entire_binding() },
                ],
            });
            tmp_uniforms.push(ubuf);
            tmp_bgs.push(bg);
            tmp_mip_outs.push((mip_out, out_offset, mip_bytes));
            out_offset += mip_bytes;
        }

        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("e3d_bc_mip_ds"),
                timestamp_writes: None,
            });
            pass.set_pipeline(&self.downsample_pipe);
            for m in 1..(mip_count as usize) {
                let (dw, dh) = mip_dims[m];
                pass.set_bind_group(0, &tmp_bgs[m - 1], &[]);
                pass.dispatch_workgroups(dw.div_ceil(8), dh.div_ceil(8), 1);
            }
        }
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("e3d_bc_encode"),
                timestamp_writes: None,
            });
            pass.set_pipeline(pipe);
            for m in 0..(mip_count as usize) {
                let (mw, mh) = mip_dims[m];
                let bx = mw.div_ceil(4).max(1);
                let by = mh.div_ceil(4).max(1);
                pass.set_bind_group(0, &tmp_bgs[ds_bg_count + m], &[]);
                pass.dispatch_workgroups(bx.div_ceil(8), by.div_ceil(8), 1);
            }
        }
        for (mip_out, off, sz) in &tmp_mip_outs {
            encoder.copy_buffer_to_buffer(mip_out, 0, &readback, *off, *sz);
        }
        self.queue.submit(std::iter::once(encoder.finish()));

        let slice = readback.slice(..total_out_bytes as u64);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |r| {
            let _ = tx.send(r);
        });
        let _ = self.device.poll(wgpu::PollType::wait_indefinitely());
        rx.recv()
            .map_err(|e| format!("bc map recv: {e}"))?
            .map_err(|e| format!("bc map err: {e:?}"))?;
        let data = slice.get_mapped_range().to_vec();
        readback.unmap();
        drop(tmp_uniforms);
        Ok((data, mip_count))
    }
}
