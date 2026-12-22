use crate::signal::{use_signal, RwSignal};

#[derive(Clone, Copy)]
pub struct SignalBridge3D {
    pub frame_index: RwSignal<u64>,
    pub spp_accumulated: RwSignal<u32>,
    pub physics_time_sec: RwSignal<f64>,
    pub fps: RwSignal<f32>,
    pub paused: RwSignal<bool>,
}

impl SignalBridge3D {
    pub fn new() -> Self {
        Self {
            frame_index: use_signal(0),
            spp_accumulated: use_signal(0),
            physics_time_sec: use_signal(0.0),
            fps: use_signal(0.0),
            paused: use_signal(false),
        }
    }
}

impl Default for SignalBridge3D {
    fn default() -> Self {
        Self::new()
    }
}
