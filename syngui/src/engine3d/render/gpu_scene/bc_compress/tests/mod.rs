use super::*;

fn sample_bc_texture_on_gpu(
    comp: &GpuBcCompressor,
    width: u32,
    height: u32,
    mip_count: u32,
    bc_bytes: &[u8],
    wgpu_fmt: wgpu::TextureFormat,
) -> Vec<f32> {
    let device = comp.device();
    let queue = comp.queue();
    let tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("test_bc_tex"),
        size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
        mip_level_count: mip_count,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu_fmt,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    let mut off = 0usize;
    let mut cw = width;
    let mut ch = height;
    for m in 0..mip_count {
        let bx = cw.div_ceil(4).max(1);
        let by = ch.div_ceil(4).max(1);
        let sz = (bx as usize) * (by as usize) * 16;
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &tex,
                mip_level: m,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &bc_bytes[off..off + sz],
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(bx * 16),
                rows_per_image: Some(by),
            },
            wgpu::Extent3d {
                width: bx * 4,
                height: by * 4,
                depth_or_array_layers: 1,
            },
        );
        off += sz;
        cw = (cw >> 1).max(1);
        ch = (ch >> 1).max(1);
    }
    let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
    let sampler = device.create_sampler(&wgpu::SamplerDescriptor::default());
    let out_floats = (width as usize) * (height as usize) * 4;
    let out_buf = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("test_bc_out"),
        size: (out_floats * 4) as u64,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
        mapped_at_creation: false,
    });
    let rb = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("test_bc_rb"),
        size: (out_floats * 4) as u64,
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let wgsl = format!(
        "@group(0) @binding(0) var t: texture_2d<f32>;
         @group(0) @binding(1) var s: sampler;
         @group(0) @binding(2) var<storage, read_write> out: array<vec4<f32>>;
         @compute @workgroup_size(8, 8, 1)
         fn main(@builtin(global_invocation_id) gid: vec3<u32>) {{
             if gid.x >= {width}u || gid.y >= {height}u {{ return; }}
             let uv = (vec2<f32>(gid.xy) + vec2<f32>(0.5)) / vec2<f32>({width}.0, {height}.0);
             out[gid.y * {width}u + gid.x] = textureSampleLevel(t, s, uv, 0.0);
         }}"
    );
    let sm = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("test_bc_sample"),
        source: wgpu::ShaderSource::Wgsl(wgsl.into()),
    });
    let pipe = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: Some("test_bc_pipe"),
        layout: None,
        module: &sm,
        entry_point: Some("main"),
        compilation_options: Default::default(),
        cache: None,
    });
    let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("test_bc_bg"),
        layout: &pipe.get_bind_group_layout(0),
        entries: &[
            wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&view) },
            wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&sampler) },
            wgpu::BindGroupEntry { binding: 2, resource: out_buf.as_entire_binding() },
        ],
    });
    let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
    {
        let mut pass = enc.begin_compute_pass(&wgpu::ComputePassDescriptor::default());
        pass.set_pipeline(&pipe);
        pass.set_bind_group(0, &bg, &[]);
        pass.dispatch_workgroups(width.div_ceil(8), height.div_ceil(8), 1);
    }
    enc.copy_buffer_to_buffer(&out_buf, 0, &rb, 0, (out_floats * 4) as u64);
    queue.submit(std::iter::once(enc.finish()));
    let sl = rb.slice(..);
    let (tx, rx) = std::sync::mpsc::channel();
    sl.map_async(wgpu::MapMode::Read, move |r| { let _ = tx.send(r); });
    let _ = device.poll(wgpu::PollType::wait_indefinitely());
    rx.recv().unwrap().unwrap();
    let vals: Vec<f32> = bytemuck::cast_slice(&sl.get_mapped_range()).to_vec();
    rb.unmap();
    vals
}

#[test]
fn gpu_bc7_and_bc5_hardware_roundtrip() {
    let comp = GpuBcCompressor::new_headless().expect("headless gpu");
    assert!(comp.device().features().contains(wgpu::Features::TEXTURE_COMPRESSION_BC));
    let (w, h) = (128u32, 128u32);
    let mut rgba = vec![0u8; (w * h * 4) as usize];
    for y in 0..h {
        for x in 0..w {
            let i = ((y * w + x) * 4) as usize;
            let fx = x as f32 / w as f32;
            let fy = y as f32 / h as f32;
            rgba[i] = ((fx * 200.0 + (fy * 12.0).sin() * 25.0 + 25.0).clamp(0.0, 255.0)) as u8;
            rgba[i + 1] = ((fy * 180.0 + (fx * 18.0).cos() * 30.0 + 35.0).clamp(0.0, 255.0)) as u8;
            rgba[i + 2] = (((1.0 - fx) * 160.0 + fy * 80.0).clamp(0.0, 255.0)) as u8;
            rgba[i + 3] = 255;
        }
    }
    let (bc7, mips7) = comp
        .compress_mipchain(w, h, &rgba, TextureFormat3D::Bc7RgbaUnorm)
        .expect("bc7 compress");
    let dec7 = sample_bc_texture_on_gpu(&comp, w, h, mips7, &bc7, wgpu::TextureFormat::Bc7RgbaUnorm);
    let mut mse7 = 0.0f64;
    for i in 0..(w * h) as usize {
        for c in 0..3 {
            let d = (rgba[i * 4 + c] as f64 / 255.0) - dec7[i * 4 + c] as f64;
            mse7 += d * d;
        }
    }
    mse7 /= (w * h * 3) as f64;
    let psnr7 = -10.0 * mse7.max(1e-12).log10();
    eprintln!("BC7 GPU roundtrip PSNR = {psnr7:.2} dB");
    assert!(psnr7 > 40.0, "BC7 PSNR too low: {psnr7:.2} dB");

    let mut norm_rgba = vec![0u8; (w * h * 4) as usize];
    for y in 0..h {
        for x in 0..w {
            let i = ((y * w + x) * 4) as usize;
            let nx = ((x as f32 / w as f32) * 2.0 - 1.0) * 0.7;
            let ny = ((y as f32 / h as f32) * 2.0 - 1.0) * 0.7;
            let nz = (1.0 - nx * nx - ny * ny).max(0.05).sqrt();
            norm_rgba[i] = ((nx * 0.5 + 0.5) * 255.0) as u8;
            norm_rgba[i + 1] = ((ny * 0.5 + 0.5) * 255.0) as u8;
            norm_rgba[i + 2] = ((nz * 0.5 + 0.5) * 255.0) as u8;
            norm_rgba[i + 3] = 255;
        }
    }
    let (bc5, mips5) = comp
        .compress_mipchain(w, h, &norm_rgba, TextureFormat3D::Bc5RgUnorm)
        .expect("bc5 compress");
    let dec5 = sample_bc_texture_on_gpu(&comp, w, h, mips5, &bc5, wgpu::TextureFormat::Bc5RgUnorm);
    let mut max_err = 0.0f32;
    for i in 0..(w * h) as usize {
        let ex = (norm_rgba[i * 4] as f32 / 255.0 - dec5[i * 4]).abs();
        let ey = (norm_rgba[i * 4 + 1] as f32 / 255.0 - dec5[i * 4 + 1]).abs();
        max_err = max_err.max(ex).max(ey);
    }
    eprintln!("BC5 GPU roundtrip max_err = {max_err:.5}");
    assert!(max_err < 0.02, "BC5 error too high: {max_err}");
}
