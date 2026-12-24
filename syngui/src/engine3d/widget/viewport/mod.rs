use crate::core::{Color, Point, Rect, Size};
use crate::engine3d::camera::{Camera3D, OrbitController};
use crate::engine3d::geometry::MeshLibrary;
use crate::engine3d::render::{Engine3dRenderer, GpuVolumeHeader, RenderQuality, ShadingMode};
use crate::engine3d::scene::Scene3D;
use crate::engine3d::widget::picking::{pick_entity_cached, PickHit};
use crate::gpu::{GpuProducedFrame, GpuShared, GpuTextureProducer, ImageHandle, ImageStore};
use crate::input::{Event, EventResult, Key, MouseButton};
use crate::layout::Constraints;
use crate::mss::{ComputedStyle, MssFields};
use crate::render::{DisplayList, TextureId};
use crate::widget::{
    DirtyFlags, Element, ElementId, ElementTree, EventContext, UpdateContext, Widget,
};
use std::any::Any;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, Mutex};

struct OpaqueRenderer(Box<dyn Any + Send>);

impl OpaqueRenderer {
    fn new(r: Engine3dRenderer) -> Self {
        Self(Box::new(r))
    }

    fn as_ref(&self) -> &Engine3dRenderer {
        self.0.downcast_ref::<Engine3dRenderer>().unwrap()
    }

    fn as_mut(&mut self) -> &mut Engine3dRenderer {
        self.0.downcast_mut::<Engine3dRenderer>().unwrap()
    }
}

#[derive(Clone, Debug, Default)]
pub struct ViewportTelemetry {
    pub adapter_name: String,
    pub fps: f32,
    pub frame_ms: f32,
    pub spp_accumulated: u32,
    pub triangles: u32,
    pub instances: u32,
    pub resolution: (u32, u32),
    pub render_resolution: (u32, u32),
    pub upscaler_name: &'static str,
}

struct OpaqueGpu(Box<dyn Any + Send>);

impl OpaqueGpu {
    fn new(dev: wgpu::Device, queue: wgpu::Queue) -> Self {
        Self(Box::new((dev, queue)))
    }

    fn clone_pair(&self) -> (wgpu::Device, wgpu::Queue) {
        self.0
            .downcast_ref::<(wgpu::Device, wgpu::Queue)>()
            .unwrap()
            .clone()
    }
}

pub struct Viewport3DState {
    pub scene: Scene3D,
    pub meshes: MeshLibrary,
    pub quality: RenderQuality,
    pub shading: ShadingMode,
    pub hide_coplanar_wire: bool,
    pub split_screen_x: Option<f32>,
    pub orbit: OrbitController,
    pub interactive_camera: bool,
    pub on_tick: Option<Box<dyn FnMut(&mut Scene3D, &mut MeshLibrary, f64) + Send>>,
    pub on_click: Option<Box<dyn FnMut(f32, f32, u32, u32, MouseButton) + Send>>,
    pub on_mouse_button: Option<Box<dyn FnMut(MouseButton, bool) + Send>>,
    pub on_mouse_move: Option<Box<dyn FnMut(f32, f32) + Send>>,
    pub on_key: Option<Box<dyn FnMut(Key, bool) + Send>>,
    pub on_overlay: Option<Box<dyn Fn(&mut DisplayList, Rect, &Camera3D) + Send>>,
    pub pending_volume: Option<(GpuVolumeHeader, Vec<[f32; 2]>)>,
    pub gpu_fluid_paused: bool,
    pub pending_snapshot_path: Option<String>,
    pub telemetry: ViewportTelemetry,
    pub upscaler_code: Arc<AtomicU8>,
    pub dlss5_passes_active: Arc<AtomicU8>,
    renderer: Option<OpaqueRenderer>,
    gpu_device_queue: Option<OpaqueGpu>,
    viewport_px: (u32, u32),
    last_frame_instant: web_time::Instant,
}

impl Viewport3DState {
    pub fn new(scene: Scene3D, meshes: MeshLibrary, quality: RenderQuality) -> Self {
        let orbit = OrbitController::from_camera(&scene.camera);
        Self {
            scene,
            meshes,
            quality,
            shading: ShadingMode::Pbr,
            hide_coplanar_wire: false,
            split_screen_x: None,
            orbit,
            interactive_camera: true,
            on_tick: None,
            on_click: None,
            on_mouse_button: None,
            on_mouse_move: None,
            on_key: None,
            on_overlay: None,
            pending_volume: None,
            gpu_fluid_paused: false,
            pending_snapshot_path: None,
            telemetry: ViewportTelemetry::default(),
            upscaler_code: Arc::new(AtomicU8::new(0)),
            dlss5_passes_active: Arc::new(AtomicU8::new(0)),
            renderer: None,
            gpu_device_queue: None,
            viewport_px: (640, 360),
            last_frame_instant: web_time::Instant::now(),
        }
    }

    pub fn request_snapshot(&mut self, path: impl Into<String>) {
        self.pending_snapshot_path = Some(path.into());
    }

    pub fn replace_scene(&mut self, scene: Scene3D, meshes: MeshLibrary) {
        self.orbit = OrbitController::from_camera(&scene.camera);
        self.scene = scene;
        self.meshes = meshes;
        self.gpu_fluid_paused = false;
        if let Some(r) = self.renderer.as_mut() {
            r.as_mut().invalidate_scene();
        }
    }

    pub fn set_on_tick<F: FnMut(&mut Scene3D, &mut MeshLibrary, f64) + Send + 'static>(
        &mut self,
        f: F,
    ) {
        self.on_tick = Some(Box::new(f));
    }

    pub fn set_on_click<F: FnMut(f32, f32, u32, u32, MouseButton) + Send + 'static>(
        &mut self,
        f: F,
    ) {
        self.on_click = Some(Box::new(f));
    }

    pub fn set_on_mouse_button<F: FnMut(MouseButton, bool) + Send + 'static>(&mut self, f: F) {
        self.on_mouse_button = Some(Box::new(f));
    }

    pub fn set_on_mouse_move<F: FnMut(f32, f32) + Send + 'static>(&mut self, f: F) {
        self.on_mouse_move = Some(Box::new(f));
    }

    pub fn set_on_key<F: FnMut(Key, bool) + Send + 'static>(&mut self, f: F) {
        self.on_key = Some(Box::new(f));
    }

    pub fn set_on_overlay<F: Fn(&mut DisplayList, Rect, &Camera3D) + Send + 'static>(
        &mut self,
        f: F,
    ) {
        self.on_overlay = Some(Box::new(f));
    }

    pub fn pick_at(&self, local_x: f32, local_y: f32) -> Option<PickHit> {
        let (w, h) = self.viewport_px;
        let cache = self
            .renderer
            .as_ref()
            .map(|r| r.as_ref().scene_buffers.blas_cache.as_slice())
            .unwrap_or(&[]);
        pick_entity_cached(
            &self.scene,
            &self.meshes,
            cache,
            local_x,
            local_y,
            w as f32,
            h as f32,
        )
    }

    pub fn viewport_size(&self) -> (u32, u32) {
        self.viewport_px
    }

    pub fn set_volume(&mut self, header: GpuVolumeHeader, voxels: Vec<[f32; 2]>) {
        self.pending_volume = Some((header, voxels));
    }

    pub fn renderer_mut(&mut self) -> Option<&mut Engine3dRenderer> {
        self.renderer.as_mut().map(|r| r.as_mut())
    }

    pub fn gpu_device_queue(&self) -> Option<(wgpu::Device, wgpu::Queue)> {
        self.gpu_device_queue.as_ref().map(OpaqueGpu::clone_pair)
    }
}

struct ViewportProducer {
    state: Arc<Mutex<Viewport3DState>>,
}

impl GpuTextureProducer for ViewportProducer {
    fn render_gpu(
        &self,
        gpu: &GpuShared,
        encoder: &mut wgpu::CommandEncoder,
        scale: f32,
    ) -> Option<GpuProducedFrame> {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let (lw, lh) = st.viewport_px;
        let rs = st.quality.render_scale.clamp(0.35, 2.0);
        let use_upscaler = st.quality.mode == crate::engine3d::render::RenderMode::Realtime
            && st.quality.upscaler != crate::engine3d::render::UpscalerMode::Off
            && !st.shading.is_diagnostic();
        let (rw, rh, dw, dh) = if use_upscaler {
            let dw = ((lw as f32) * scale).round().max(1.0) as u32;
            let dh = ((lh as f32) * scale).round().max(1.0) as u32;
            let eff_rs = rs.min(1.0);
            let rw = ((dw as f32) * eff_rs).round().max(64.0).min(dw as f32) as u32;
            let rh = ((dh as f32) * eff_rs).round().max(64.0).min(dh as f32) as u32;
            (rw, rh, dw, dh)
        } else {
            let eff_scale = if st.quality.mode == crate::engine3d::render::RenderMode::Realtime {
                (scale * rs).min(1.0 * rs)
            } else {
                scale * rs
            };
            let pw = ((lw as f32) * eff_scale).round().max(1.0) as u32;
            let ph = ((lh as f32) * eff_scale).round().max(1.0) as u32;
            (pw, ph, pw, ph)
        };
        let now = web_time::Instant::now();
        let dt_sec = now.duration_since(st.last_frame_instant).as_secs_f32().clamp(0.0005, 0.2);
        st.last_frame_instant = now;
        if st.telemetry.adapter_name.is_empty() {
            let info = gpu.adapter.get_info();
            st.telemetry.adapter_name = format!("{} ({:?})", info.name, info.backend);
        }
        let inst_fps = 1.0 / dt_sec;
        st.telemetry.fps = if st.telemetry.fps <= 0.1 {
            inst_fps
        } else {
            st.telemetry.fps * 0.88 + inst_fps * 0.12
        };
        st.telemetry.frame_ms = dt_sec * 1000.0;
        st.telemetry.resolution = (dw, dh);
        st.telemetry.render_resolution = (rw, rh);

        if st.gpu_device_queue.is_none() {
            st.gpu_device_queue = Some(OpaqueGpu::new(gpu.device.clone(), gpu.queue.clone()));
        }
        let quality = st.quality;
        if st.renderer.is_none() {
            st.renderer = Some(OpaqueRenderer::new(Engine3dRenderer::new(
                &gpu.device,
                quality,
            )));
        }
        let pending_vol = st
            .scene
            .pending_volume
            .take()
            .or_else(|| st.pending_volume.take());
        let fluid_cfg = st.scene.gpu_fluid;
        let fluid_paused = st.gpu_fluid_paused;
        let snap_path = st.pending_snapshot_path.take();
        let Viewport3DState {
            scene,
            meshes,
            renderer,
            quality,
            shading,
            hide_coplanar_wire,
            split_screen_x,
            telemetry,
            upscaler_code,
            dlss5_passes_active,
            ..
        } = &mut *st;
        let r = renderer.as_mut()?.as_mut();
        r.quality = *quality;
        r.shading = *shading;
        r.hide_coplanar_wire = *hide_coplanar_wire;
        r.split_screen_x = *split_screen_x;
        if !scene.pending_particles.is_empty() {
            let spawns = std::mem::take(&mut scene.pending_particles);
            r.spawn_particles(&gpu.queue, &spawns);
        }
        r.step_particles(&gpu.queue, encoder, dt_sec.min(0.033));
        if let Some((header, voxels)) = pending_vol {
            r.update_volume(&gpu.device, &gpu.queue, header, &voxels);
        } else if fluid_cfg.enabled {
            if !fluid_paused {
                r.step_gpu_fluid(gpu, encoder, &fluid_cfg, dt_sec.min(0.033));
            }
        } else {
            r.scene_buffers.volume_header.enabled = false;
        }
        r.set_frame_delta_ms(dt_sec * 1000.0);
        let (view, generation) = r.render_frame_scaled(gpu, encoder, scene, meshes, rw, rh, dw, dh);
        let view_clone = view.clone();
        telemetry.spp_accumulated = r.accumulated_samples * r.quality.spp_per_frame;
        telemetry.triangles = r.scene_buffers.triangle_count;
        telemetry.instances = r.scene_buffers.instance_count;
        telemetry.upscaler_name = r.active_upscaler_name();
        let code = match telemetry.upscaler_name {
            "DLSS RR" => 3,
            "DLSS SR" => 2,
            "TAAU" => 1,
            _ => 0,
        };
        upscaler_code.store(code, Ordering::Relaxed);
        dlss5_passes_active.store(r.active_dlss5_passes().min(255) as u8, Ordering::Relaxed);
        #[cfg(feature = "image")]
        if let Some(path) = snap_path {
            let mut enc2 = gpu
                .device
                .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                    label: Some("e3d_snap_flush"),
                });
            let _ = r.render_frame_scaled(gpu, &mut enc2, scene, meshes, rw, rh, dw, dh);
            gpu.queue.submit(std::iter::once(enc2.finish()));
            if let Some((sw, sh, rgba)) = r.readback_rgba8(gpu) {
                let _ = image::save_buffer(&path, &rgba, sw, sh, image::ColorType::Rgba8);
            }
        }
        #[cfg(not(feature = "image"))]
        let _ = snap_path;
        Some(GpuProducedFrame {
            view: view_clone,
            width: dw,
            height: dh,
            generation,
        })
    }
}

pub struct Viewport3D {
    pub state: Arc<Mutex<Viewport3DState>>,
    pub width: Option<f32>,
    pub height: Option<f32>,
    pub continuous: bool,
    pub classes: Vec<String>,
}

impl Viewport3D {
    pub fn new(state: Arc<Mutex<Viewport3DState>>) -> Self {
        Self {
            state,
            width: None,
            height: None,
            continuous: true,
            classes: Vec::new(),
        }
    }

    pub fn class(mut self, cls: impl Into<String>) -> Self {
        self.classes.push(cls.into());
        self
    }

    pub fn size(mut self, w: f32, h: f32) -> Self {
        self.width = Some(w);
        self.height = Some(h);
        self
    }

    pub fn continuous(mut self, on: bool) -> Self {
        self.continuous = on;
        self
    }
}

impl Widget for Viewport3D {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(Viewport3DElement {
            id: ElementId::new(),
            state: Arc::clone(&self.state),
            width: self.width,
            height: self.height,
            continuous: self.continuous,
            bounds: Rect::zero(),
            handle: None,
            image_store: None,
            dragging_orbit: false,
            dragging_pan: false,
            has_last_pointer: false,
            last_pointer: Point::zero(),
            press_pointer: Point::zero(),
            press_button: None,
            drag_distance: 0.0,
            keys_held: [false; 7],
            classes: self.classes.clone(),
            dirty: DirtyFlags::LAYOUT | DirtyFlags::RENDER,
            mss: MssFields::new(),
        })
    }

    fn can_update(&self, other: &dyn Any) -> bool {
        other.is::<Viewport3D>()
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }

    fn mount(&self, tree: &mut ElementTree, element_id: ElementId) {
        let store = tree.image_store.clone();
        if let Some(el) = tree.get_mut(element_id) {
            let mut dummy = ElementTree::new();
            dummy.image_store = store;
            el.mount(&mut dummy);
        }
    }
}

pub struct Viewport3DElement {
    id: ElementId,
    state: Arc<Mutex<Viewport3DState>>,
    width: Option<f32>,
    height: Option<f32>,
    continuous: bool,
    bounds: Rect,
    handle: Option<ImageHandle>,
    image_store: Option<Arc<crate::core::sync::Mutex<ImageStore>>>,
    dragging_orbit: bool,
    dragging_pan: bool,
    has_last_pointer: bool,
    last_pointer: Point,
    press_pointer: Point,
    press_button: Option<MouseButton>,
    drag_distance: f32,
    keys_held: [bool; 7],
    classes: Vec<String>,
    dirty: DirtyFlags,
    mss: MssFields,
}

impl Drop for Viewport3DElement {
    fn drop(&mut self) {
        if let (Some(h), Some(store)) = (self.handle.take(), self.image_store.take()) {
            store
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .unregister_gpu_producer(h);
        }
    }
}

impl Element for Viewport3DElement {
    fn update(&mut self, widget: &dyn Widget, _ctx: &mut UpdateContext) {
        if let Some(v) = widget.as_any().downcast_ref::<Viewport3D>() {
            if self.width != v.width || self.height != v.height {
                self.dirty |= DirtyFlags::LAYOUT;
            }
            self.width = v.width;
            self.height = v.height;
            self.continuous = v.continuous;
            self.dirty |= DirtyFlags::RENDER;
        }
    }

    fn layout(&mut self, constraints: Constraints) -> Size {
        let w = self
            .width
            .unwrap_or_else(|| {
                if constraints.max_width.is_finite() {
                    constraints.max_width
                } else {
                    800.0
                }
            })
            .clamp(constraints.min_width, constraints.max_width);
        let h = self
            .height
            .unwrap_or_else(|| {
                if constraints.max_height.is_finite() {
                    constraints.max_height
                } else {
                    450.0
                }
            })
            .clamp(constraints.min_height, constraints.max_height);
        self.bounds.size = Size::new(w, h);
        if let Ok(mut st) = self.state.lock() {
            st.viewport_px = (w.round().max(1.0) as u32, h.round().max(1.0) as u32);
        }
        self.bounds.size
    }

    fn build_display_list(&self, list: &mut DisplayList, _clip: Rect) {
        if let Some(h) = self.handle {
            list.push_image(
                self.bounds,
                TextureId(h.0),
                Rect::new(Point::zero(), Size::new(1.0, 1.0)),
                Color::WHITE,
            );
        }
        if let Ok(st) = self.state.lock() {
            if let Some(ref overlay) = st.on_overlay {
                overlay(list, self.bounds, &st.scene.camera);
            }
        }
    }

    fn wants_animate_tick(&self) -> bool {
        self.continuous
    }

    fn animate(&mut self, dt: std::time::Duration) -> bool {
        let dt_sec = dt.as_secs_f64().min(0.1);
        let fwd = (self.keys_held[0] as i32 - self.keys_held[1] as i32) as f64;
        let right = (self.keys_held[3] as i32 - self.keys_held[2] as i32) as f64;
        let up = (self.keys_held[5] as i32 - self.keys_held[4] as i32) as f64;
        let boost = if self.keys_held[6] { 3.0 } else { 1.0 };
        if let Ok(mut st) = self.state.lock() {
            if st.interactive_camera && (fwd != 0.0 || right != 0.0 || up != 0.0) {
                st.scene.camera.snapshot_previous();
                st.orbit.move_local(fwd * boost, right * boost, up * boost, dt_sec);
                let orbit = st.orbit;
                orbit.apply(&mut st.scene.camera);
            }
            let mut cb = st.on_tick.take();
            if let Some(ref mut f) = cb {
                let Viewport3DState { scene, meshes, .. } = &mut *st;
                scene.snapshot_previous_transforms();
                scene.camera.snapshot_previous();
                f(scene, meshes, dt_sec);
                scene.update_world_transforms();
            }
            st.on_tick = cb;
        }
        self.dirty |= DirtyFlags::RENDER;
        self.continuous
    }

    fn handle_event(&mut self, event: &Event, _ctx: &mut EventContext) -> EventResult {
        match event {
            Event::KeyDown(key) => {
                let mut cb = self.state.lock().ok().and_then(|mut s| s.on_key.take());
                if let Some(ref mut f) = cb {
                    f(*key, true);
                }
                if let Ok(mut s) = self.state.lock() {
                    if s.on_key.is_none() {
                        s.on_key = cb;
                    }
                }
                if self.state.lock().map(|s| s.interactive_camera).unwrap_or(false) {
                    let idx = match key {
                        Key::W => Some(0),
                        Key::S => Some(1),
                        Key::A => Some(2),
                        Key::D => Some(3),
                        Key::Q => Some(4),
                        Key::E => Some(5),
                        Key::Shift => Some(6),
                        _ => None,
                    };
                    if let Some(i) = idx {
                        self.keys_held[i] = true;
                    }
                }
                return EventResult::Ignored;
            }
            Event::KeyUp(key) => {
                let mut cb = self.state.lock().ok().and_then(|mut s| s.on_key.take());
                if let Some(ref mut f) = cb {
                    f(*key, false);
                }
                if let Ok(mut s) = self.state.lock() {
                    if s.on_key.is_none() {
                        s.on_key = cb;
                    }
                }
                let idx = match key {
                    Key::W => Some(0),
                    Key::S => Some(1),
                    Key::A => Some(2),
                    Key::D => Some(3),
                    Key::Q => Some(4),
                    Key::E => Some(5),
                    Key::Shift => Some(6),
                    _ => None,
                };
                if let Some(i) = idx {
                    self.keys_held[i] = false;
                }
                return EventResult::Ignored;
            }
            _ => {}
        }
        let interactive = self
            .state
            .lock()
            .map(|s| s.interactive_camera)
            .unwrap_or(false);
        match event {
            Event::DoubleClick {
                position, button, ..
            } => {
                if !interactive && self.bounds.contains(*position) {
                    self.has_last_pointer = true;
                    self.last_pointer = *position;
                    self.press_pointer = *position;
                    self.press_button = Some(*button);
                    self.drag_distance = 0.0;
                    let mut cb = self.state.lock().ok().and_then(|mut s| s.on_mouse_button.take());
                    if let Some(ref mut f) = cb {
                        f(*button, true);
                    }
                    if let Ok(mut s) = self.state.lock() {
                        if s.on_mouse_button.is_none() {
                            s.on_mouse_button = cb;
                        }
                    }
                    return EventResult::Handled;
                }
            }
            Event::MouseDown {
                position, button, ..
            } => {
                if !self.bounds.contains(*position) {
                    return EventResult::Ignored;
                }
                self.has_last_pointer = true;
                self.last_pointer = *position;
                self.press_pointer = *position;
                self.press_button = Some(*button);
                self.drag_distance = 0.0;
                if !interactive {
                    let mut cb = self.state.lock().ok().and_then(|mut s| s.on_mouse_button.take());
                    if let Some(ref mut f) = cb {
                        f(*button, true);
                    }
                    if let Ok(mut s) = self.state.lock() {
                        if s.on_mouse_button.is_none() {
                            s.on_mouse_button = cb;
                        }
                    }
                    return EventResult::Handled;
                }
                match button {
                    MouseButton::Left => {
                        self.dragging_orbit = true;
                        return EventResult::Handled;
                    }
                    MouseButton::Middle | MouseButton::Right => {
                        self.dragging_pan = true;
                        return EventResult::Handled;
                    }
                    _ => {}
                }
            }
            Event::MouseUp { position, button, .. } => {
                if !interactive {
                    let mut cb = self.state.lock().ok().and_then(|mut s| s.on_mouse_button.take());
                    if let Some(ref mut f) = cb {
                        f(*button, false);
                    }
                    if let Ok(mut s) = self.state.lock() {
                        if s.on_mouse_button.is_none() {
                            s.on_mouse_button = cb;
                        }
                    }
                }
                if self.dragging_orbit || self.dragging_pan || (!interactive && self.press_button == Some(*button)) {
                    self.dragging_orbit = false;
                    self.dragging_pan = false;
                    let was_click = self.drag_distance < 5.0 && self.press_button == Some(*button);
                    self.press_button = None;
                    if was_click && self.bounds.contains(*position) {
                        let lx = position.x - self.bounds.origin.x;
                        let ly = position.y - self.bounds.origin.y;
                        let vw = self.bounds.size.width.round().max(1.0) as u32;
                        let vh = self.bounds.size.height.round().max(1.0) as u32;
                        let mut cb = self.state.lock().ok().and_then(|mut s| s.on_click.take());
                        if let Some(ref mut f) = cb {
                            f(lx, ly, vw, vh, *button);
                        }
                        if let Ok(mut s) = self.state.lock() {
                            if s.on_click.is_none() {
                                s.on_click = cb;
                            }
                        }
                    }
                    return EventResult::Handled;
                }
            }
            Event::MouseMove(position) => {
                if !interactive {
                    if self.has_last_pointer {
                        let dx = position.x - self.last_pointer.x;
                        let dy = position.y - self.last_pointer.y;
                        self.last_pointer = *position;
                        if dx.abs() < 400.0 && dy.abs() < 400.0 && (dx != 0.0 || dy != 0.0) {
                            let mut cb = self.state.lock().ok().and_then(|mut s| s.on_mouse_move.take());
                            if let Some(ref mut f) = cb {
                                f(dx, dy);
                            }
                            if let Ok(mut s) = self.state.lock() {
                                if s.on_mouse_move.is_none() {
                                    s.on_mouse_move = cb;
                                }
                            }
                        }
                    } else {
                        self.has_last_pointer = true;
                        self.last_pointer = *position;
                    }
                    return EventResult::Ignored;
                }
                if interactive && (self.dragging_orbit || self.dragging_pan) {
                    let dx = (position.x - self.last_pointer.x) as f64;
                    let dy = (position.y - self.last_pointer.y) as f64;
                    self.drag_distance += ((dx * dx + dy * dy).sqrt()) as f32;
                    self.last_pointer = *position;
                    if let Ok(mut st) = self.state.lock() {
                        st.scene.camera.snapshot_previous();
                        if self.dragging_orbit {
                            st.orbit.orbit(dx, dy);
                        } else {
                            st.orbit.pan(dx, dy);
                        }
                        let orbit = st.orbit;
                        orbit.apply(&mut st.scene.camera);
                    }
                    self.dirty |= DirtyFlags::RENDER;
                    return EventResult::Handled;
                }
            }
            Event::MouseWheel {
                delta, position, ..
            } => {
                if interactive && self.bounds.contains(*position) {
                    if let Ok(mut st) = self.state.lock() {
                        st.scene.camera.snapshot_previous();
                        st.orbit.zoom(*delta as f64 * 0.15);
                        let orbit = st.orbit;
                        orbit.apply(&mut st.scene.camera);
                    }
                    self.dirty |= DirtyFlags::RENDER;
                    return EventResult::Handled;
                }
            }
            _ => {}
        }
        EventResult::Ignored
    }

    fn children(&self) -> &[ElementId] {
        &[]
    }

    fn bounds(&self) -> Rect {
        self.bounds
    }

    fn set_position(&mut self, pos: Point) {
        self.bounds.origin = pos;
    }

    fn clip_content(&self) -> bool {
        true
    }

    fn mark_dirty(&mut self, flags: DirtyFlags) {
        self.dirty |= flags;
    }

    fn clear_dirty(&mut self, flags: DirtyFlags) {
        self.dirty &= !flags;
    }

    fn is_dirty(&self, flags: DirtyFlags) -> bool {
        self.dirty.intersects(flags)
    }

    fn id(&self) -> ElementId {
        self.id
    }

    fn set_id(&mut self, id: ElementId) {
        self.id = id;
    }

    fn mount(&mut self, tree: &mut ElementTree) {
        if self.handle.is_none() {
            if let Some(store) = tree.image_store.clone() {
                let producer = Arc::new(ViewportProducer {
                    state: Arc::clone(&self.state),
                });
                let h = store
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .register_gpu_producer(producer);
                self.handle = Some(h);
                self.image_store = Some(store);
            }
        }
    }

    fn set_classes(&mut self, classes: Vec<String>) {
        self.classes = classes;
    }

    fn get_classes(&self) -> &[String] {
        &self.classes
    }

    fn reset_mss_styles(&mut self) {
        self.mss = MssFields::new();
    }

    fn mss(&self) -> Option<&MssFields> {
        Some(&self.mss)
    }

    fn mss_mut(&mut self) -> Option<&mut MssFields> {
        Some(&mut self.mss)
    }

    fn apply_computed_style(&mut self, style: &ComputedStyle) {
        self.mss.apply(style);
        self.dirty |= DirtyFlags::LAYOUT | DirtyFlags::RENDER;
    }

    fn apply_transition_styles(
        &mut self,
        _base: &ComputedStyle,
        _hover: Option<&ComputedStyle>,
        _active: Option<&ComputedStyle>,
        _focus: Option<&ComputedStyle>,
        _selected: Option<&ComputedStyle>,
        _checked: Option<&ComputedStyle>,
    ) {
    }
}
