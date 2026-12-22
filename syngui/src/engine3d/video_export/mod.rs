use crate::engine3d::geometry::MeshLibrary;
use crate::engine3d::render::{Engine3dRenderer, RenderMode, RenderQuality};
use crate::engine3d::scene::Scene3D;
use crate::gpu::GpuShared;

#[derive(Clone, Debug)]
pub struct VideoExportConfig {
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub total_frames: u32,
    pub samples_per_frame: u32,
    pub dispatches_per_frame: u32,
    pub max_bounces: u32,
    pub shutter_angle_deg: f32,
}

impl Default for VideoExportConfig {
    fn default() -> Self {
        Self {
            width: 1920,
            height: 1080,
            fps: 60,
            total_frames: 120,
            samples_per_frame: 4,
            dispatches_per_frame: 8,
            max_bounces: 8,
            shutter_angle_deg: 180.0,
        }
    }
}

pub struct CinemaExporter {
    pub config: VideoExportConfig,
    pub renderer: Engine3dRenderer,
}

impl CinemaExporter {
    pub fn new(device: &wgpu::Device, config: VideoExportConfig, mut quality: RenderQuality) -> Self {
        quality.mode = RenderMode::CinemaProgressive;
        quality.spp_per_frame = config.samples_per_frame.max(1);
        quality.max_bounces = config.max_bounces.max(1);
        Self {
            config,
            renderer: Engine3dRenderer::new(device, quality),
        }
    }

    pub fn render_sequence<F, S>(
        &mut self,
        gpu: &GpuShared,
        scene: &mut Scene3D,
        meshes: &mut MeshLibrary,
        mut step_fn: F,
        mut on_frame: S,
    ) -> Result<(), String>
    where
        F: FnMut(&mut Scene3D, &mut MeshLibrary, u32, f64),
        S: FnMut(u32, u32, u32, &[u8]) -> Result<(), String>,
    {
        let dt = 1.0 / self.config.fps.max(1) as f64;
        scene.camera.shutter_angle_deg = self.config.shutter_angle_deg;
        scene.camera.motion_blur_enabled = true;

        for frame in 0..self.config.total_frames {
            scene.snapshot_previous_transforms();
            scene.camera.snapshot_previous();
            step_fn(scene, meshes, frame, dt);
            scene.update_world_transforms();
            self.renderer.reset_accumulation();

            for _ in 0..self.config.dispatches_per_frame.max(1) {
                let mut enc = gpu
                    .device
                    .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                        label: Some("e3d_export_frame"),
                    });
                let _ = self.renderer.render_frame(
                    gpu,
                    &mut enc,
                    scene,
                    meshes,
                    self.config.width,
                    self.config.height,
                );
                gpu.queue.submit(std::iter::once(enc.finish()));
            }

            let (w, h, rgba) = self
                .renderer
                .readback_rgba8(gpu)
                .ok_or_else(|| "failed to read back cinema frame".to_string())?;
            on_frame(frame, w, h, &rgba)?;
        }
        Ok(())
    }
}
