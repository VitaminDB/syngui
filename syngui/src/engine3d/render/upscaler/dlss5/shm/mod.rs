use crate::engine3d::render::upscaler::Dlss5Config;
use std::fs::OpenOptions;
use std::os::fd::AsRawFd;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{fence, AtomicU32, Ordering};
use std::time::{Duration, Instant};

const K_SHM_MAGIC: u32 = 0x3252_4E47;
const K_SHM_VERSION: u32 = 24;
const K_HEADER_BYTES: usize = 65536;
const K_MAX_W: usize = 7680;
const K_MAX_H: usize = 4320;
const K_MAX_FRAME: usize = K_MAX_W * K_MAX_H * 8;
const K_HELPER_RUNNING: u32 = 4;

const OFF_MAGIC: usize = 0;
const OFF_VERSION: usize = 4;
const OFF_SEQ_REQ: usize = 8;
const OFF_SEQ_RESP: usize = 12;
const OFF_WIDTH: usize = 16;
const OFF_HEIGHT: usize = 20;
const OFF_FORMAT: usize = 24;
const OFF_CONTROL_SEQ: usize = 36;
const OFF_TUNING_SEQ: usize = 40;
const OFF_ENABLED: usize = 44;
const OFF_PASSES: usize = 48;
const OFF_PRESET: usize = 56;
const OFF_STYLE: usize = 60;
const OFF_AUTO_MASK: usize = 64;
const OFF_INTENSITY_BITS: usize = 68;
const OFF_LOCAL_TONE_BITS: usize = 72;
const OFF_LOCAL_STRUCTURE_BITS: usize = 76;
const OFF_SKIN_STRUCTURE_BITS: usize = 80;
const OFF_SHARPNESS_BITS: usize = 84;
const OFF_HELPER_STATE: usize = 192;
const OFF_MODEL_UP: usize = 196;
const OFF_HELPER_EVAL_MS: usize = 208;
const OFF_HELPER_FEATURES: usize = 224;
const OFF_LAYER_PID: usize = 232;
const OFF_LAYER_FRAMES_LO: usize = 236;
const OFF_LAYER_FRAMES_HI: usize = 240;
const OFF_LAYER_WIDTH: usize = 244;
const OFF_LAYER_HEIGHT: usize = 248;
const OFF_LAYER_HEARTBEAT: usize = 268;
const OFF_GAME_NAME_SEQ: usize = 664;
const OFF_GAME_NAME: usize = 668;
const OFF_MVEC_ENABLED: usize = 1876;
const OFF_SEQ_OK: usize = 1888;
const OFF_COMPOSITION_BYPASS: usize = 1892;
const OFF_ANSWERED_W: usize = 1900;
const OFF_ANSWERED_H: usize = 1904;
const OFF_LAYER_PROXY_SEQ: usize = 1940;
const OFF_LAYER_ANSWER_SEQ: usize = 1944;
const OFF_HDR_MODE: usize = 1948;
const OFF_HDR_ACTIVE: usize = 1956;
const OFF_HDR_ENCODE: usize = 1964;
const OFF_SR_ENABLED: usize = 1988;
const OFF_SR_OUT_W: usize = 2004;
const OFF_SR_OUT_H: usize = 2008;

pub struct ShmTransport {
    fd: i32,
    hdr_ptr: *mut u8,
    in_ptr: *mut u8,
    out_ptr: *mut u8,
    mapped_frame_bytes: usize,
    last_spawn_try: Option<Instant>,
    last_tuning: Option<(u32, u32, u32, u32)>,
    pending_req: Option<(u32, u32, u32, Instant)>,
    frame_counter: u64,
    game_name_written: bool,
}

unsafe impl Send for ShmTransport {}

fn shm_path() -> PathBuf {
    let uid = unsafe { libc::getuid() };
    PathBuf::from(format!("/tmp/dlssnr-{uid}/shm.bin"))
}

impl ShmTransport {
    pub fn new() -> Self {
        Self {
            fd: -1,
            hdr_ptr: std::ptr::null_mut(),
            in_ptr: std::ptr::null_mut(),
            out_ptr: std::ptr::null_mut(),
            mapped_frame_bytes: 0,
            last_spawn_try: None,
            last_tuning: None,
            pending_req: None,
            frame_counter: 0,
            game_name_written: false,
        }
    }

    #[inline]
    fn atomic(&self, byte_off: usize) -> &AtomicU32 {
        unsafe { &*(self.hdr_ptr.add(byte_off) as *const AtomicU32) }
    }

    fn load_u32(&self, off: usize) -> u32 {
        self.atomic(off).load(Ordering::Acquire)
    }

    fn store_u32(&self, off: usize, val: u32) {
        self.atomic(off).store(val, Ordering::Release);
    }

    fn unmap_pixels(&mut self) {
        unsafe {
            if !self.in_ptr.is_null() {
                libc::munmap(self.in_ptr.cast(), self.mapped_frame_bytes);
                self.in_ptr = std::ptr::null_mut();
            }
            if !self.out_ptr.is_null() {
                libc::munmap(self.out_ptr.cast(), self.mapped_frame_bytes);
                self.out_ptr = std::ptr::null_mut();
            }
        }
        self.mapped_frame_bytes = 0;
    }

    fn close_all(&mut self) {
        self.unmap_pixels();
        unsafe {
            if !self.hdr_ptr.is_null() {
                libc::munmap(self.hdr_ptr.cast(), K_HEADER_BYTES);
                self.hdr_ptr = std::ptr::null_mut();
            }
            if self.fd >= 0 {
                libc::close(self.fd);
                self.fd = -1;
            }
        }
        self.pending_req = None;
        self.last_tuning = None;
        self.game_name_written = false;
    }

    fn maybe_spawn_helper(&mut self) {
        let now = Instant::now();
        if let Some(prev) = self.last_spawn_try {
            if now.duration_since(prev) < Duration::from_secs(6) {
                return;
            }
        }
        self.last_spawn_try = Some(now);
        let bin = "/usr/bin/dlssnr-helper";
        if !std::path::Path::new(bin).is_file() {
            return;
        }
        let _ = Command::new(bin)
            .arg("start")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
    }

    pub fn ensure_connected(&mut self, need_bytes: usize) -> bool {
        if self.hdr_ptr.is_null() {
            let path = shm_path();
            if let Ok(file) = OpenOptions::new().read(true).write(true).open(&path) {
                let raw_fd = unsafe { libc::dup(file.as_raw_fd()) };
                if raw_fd >= 0 {
                    let hdr = unsafe {
                        libc::mmap(
                            std::ptr::null_mut(),
                            K_HEADER_BYTES,
                            libc::PROT_READ | libc::PROT_WRITE,
                            libc::MAP_SHARED,
                            raw_fd,
                            0,
                        )
                    };
                    if hdr != libc::MAP_FAILED && !hdr.is_null() {
                        self.fd = raw_fd;
                        self.hdr_ptr = hdr.cast();
                        let magic = self.load_u32(OFF_MAGIC);
                        let ver = self.load_u32(OFF_VERSION);
                        if magic != K_SHM_MAGIC || ver != K_SHM_VERSION {
                            self.close_all();
                        }
                    } else {
                        unsafe { libc::close(raw_fd) };
                    }
                }
            }
        }

        if self.hdr_ptr.is_null() {
            self.maybe_spawn_helper();
            return false;
        }

        let state = self.load_u32(OFF_HELPER_STATE);
        if state != K_HELPER_RUNNING {
            if state != 0 {
                self.maybe_spawn_helper();
            }
            return false;
        }

        if need_bytes > self.mapped_frame_bytes {
            self.unmap_pixels();
            let want = need_bytes.max(1920 * 1080 * 4).min(K_MAX_FRAME);
            let in_m = unsafe {
                libc::mmap(
                    std::ptr::null_mut(),
                    want,
                    libc::PROT_READ | libc::PROT_WRITE,
                    libc::MAP_SHARED,
                    self.fd,
                    K_HEADER_BYTES as libc::off_t,
                )
            };
            if in_m == libc::MAP_FAILED || in_m.is_null() {
                return false;
            }
            let out_m = unsafe {
                libc::mmap(
                    std::ptr::null_mut(),
                    want,
                    libc::PROT_READ | libc::PROT_WRITE,
                    libc::MAP_SHARED,
                    self.fd,
                    (K_HEADER_BYTES + K_MAX_FRAME) as libc::off_t,
                )
            };
            if out_m == libc::MAP_FAILED || out_m.is_null() {
                unsafe { libc::munmap(in_m, want) };
                return false;
            }
            self.in_ptr = in_m.cast();
            self.out_ptr = out_m.cast();
            self.mapped_frame_bytes = want;
        }

        if !self.game_name_written {
            self.game_name_written = true;
            let name = b"Strike Game (syngui engine3d)\0";
            unsafe {
                let dst = self.hdr_ptr.add(OFF_GAME_NAME);
                std::ptr::write_bytes(dst, 0, 128);
                std::ptr::copy_nonoverlapping(name.as_ptr(), dst, name.len().min(127));
            }
            let seq = self.load_u32(OFF_GAME_NAME_SEQ);
            self.store_u32(OFF_GAME_NAME_SEQ, seq.wrapping_add(1));
        }

        self.store_u32(OFF_LAYER_PID, std::process::id());
        let hb = self.load_u32(OFF_LAYER_HEARTBEAT);
        self.store_u32(OFF_LAYER_HEARTBEAT, hb.wrapping_add(1));
        true
    }

    pub fn sync_config(&mut self, cfg: Dlss5Config, w: u32, h: u32) {
        if self.hdr_ptr.is_null() {
            return;
        }
        let passes = cfg.passes.clamp(1, 8);
        let style = cfg.style.min(2);
        let tone_bits = cfg.local_tone.clamp(0.0, 1.0).to_bits();
        let struct_bits = cfg.local_structure.clamp(0.0, 1.0).to_bits();
        let sharp_bits = cfg.sharpness.clamp(0.0, 1.0).to_bits();
        self.store_u32(OFF_LAYER_WIDTH, w);
        self.store_u32(OFF_LAYER_HEIGHT, h);
        self.store_u32(OFF_SHARPNESS_BITS, sharp_bits);

        let cur = (passes, style, tone_bits, struct_bits);
        if self.last_tuning != Some(cur) {
            self.last_tuning = Some(cur);
            self.store_u32(OFF_ENABLED, 1);
            self.store_u32(OFF_PASSES, passes);
            self.store_u32(OFF_STYLE, style);
            self.store_u32(OFF_PRESET, 0);
            self.store_u32(OFF_AUTO_MASK, 0);
            self.store_u32(OFF_INTENSITY_BITS, 1.0f32.to_bits());
            self.store_u32(OFF_LOCAL_TONE_BITS, tone_bits);
            self.store_u32(OFF_LOCAL_STRUCTURE_BITS, struct_bits);
            self.store_u32(OFF_SKIN_STRUCTURE_BITS, (-1.0f32).to_bits());
            self.store_u32(OFF_COMPOSITION_BYPASS, 1);
            self.store_u32(OFF_MVEC_ENABLED, 1);
            self.store_u32(OFF_HDR_MODE, 1);
            self.store_u32(OFF_HDR_ACTIVE, 0);
            self.store_u32(OFF_SR_ENABLED, 0);
            self.store_u32(OFF_SR_OUT_W, 0);
            self.store_u32(OFF_SR_OUT_H, 0);
            let cs = self.load_u32(OFF_CONTROL_SEQ);
            let ts = self.load_u32(OFF_TUNING_SEQ);
            self.store_u32(OFF_CONTROL_SEQ, cs.wrapping_add(1));
            self.store_u32(OFF_TUNING_SEQ, ts.wrapping_add(1));
        }
    }

    pub fn wait_collect_answer(&mut self, timeout: Duration) -> Option<(u32, u32, &[u8])> {
        let (req, _, _, _) = self.pending_req?;
        let start = Instant::now();
        while self.load_u32(OFF_SEQ_RESP) < req {
            if start.elapsed() >= timeout {
                return None;
            }
            std::thread::sleep(Duration::from_micros(250));
        }
        self.try_collect_answer()
    }

    pub fn try_collect_answer(&mut self) -> Option<(u32, u32, &[u8])> {
        let (req, w, h, sent_at) = self.pending_req?;
        let resp = self.load_u32(OFF_SEQ_RESP);
        if resp < req {
            if sent_at.elapsed() > Duration::from_secs(4) {
                self.pending_req = None;
            }
            return None;
        }
        self.pending_req = None;
        let ok = self.load_u32(OFF_SEQ_OK);
        let aw = self.load_u32(OFF_ANSWERED_W);
        let ah = self.load_u32(OFF_ANSWERED_H);
        let bytes = (w as usize) * (h as usize) * 4;
        if ok >= req && aw == w && ah == h && !self.out_ptr.is_null() && bytes <= self.mapped_frame_bytes
        {
            fence(Ordering::Acquire);
            let slice = unsafe { std::slice::from_raw_parts(self.out_ptr, bytes) };
            return Some((w, h, slice));
        }
        None
    }

    pub fn is_busy(&self) -> bool {
        self.pending_req.is_some()
    }

    pub fn submit_proxy_rows(
        &mut self,
        w: u32,
        h: u32,
        src_mapped: &[u8],
        padded_row_bytes: usize,
    ) -> bool {
        if self.pending_req.is_some() || self.in_ptr.is_null() {
            return false;
        }
        let row_bytes = (w as usize) * 4;
        let total_bytes = row_bytes * (h as usize);
        if total_bytes > self.mapped_frame_bytes || src_mapped.len() < padded_row_bytes * (h as usize) {
            return false;
        }
        unsafe {
            if padded_row_bytes == row_bytes {
                std::ptr::copy_nonoverlapping(src_mapped.as_ptr(), self.in_ptr, total_bytes);
            } else {
                for y in 0..h as usize {
                    let src = src_mapped.as_ptr().add(y * padded_row_bytes);
                    let dst = self.in_ptr.add(y * row_bytes);
                    std::ptr::copy_nonoverlapping(src, dst, row_bytes);
                }
            }
        }
        self.store_u32(OFF_WIDTH, w);
        self.store_u32(OFF_HEIGHT, h);
        self.store_u32(OFF_FORMAT, 1);
        self.store_u32(OFF_HDR_ENCODE, 0);
        self.store_u32(OFF_LAYER_PROXY_SEQ, 0);
        self.store_u32(OFF_LAYER_ANSWER_SEQ, 0);
        self.store_u32(OFF_SR_OUT_W, 0);
        self.store_u32(OFF_SR_OUT_H, 0);

        self.frame_counter = self.frame_counter.wrapping_add(1);
        self.store_u32(OFF_LAYER_FRAMES_HI, (self.frame_counter >> 32) as u32);
        self.store_u32(OFF_LAYER_FRAMES_LO, (self.frame_counter & 0xFFFF_FFFF) as u32);

        fence(Ordering::Release);
        let next_req = self.load_u32(OFF_SEQ_REQ).wrapping_add(1).max(1);
        self.store_u32(OFF_SEQ_REQ, next_req);
        self.pending_req = Some((next_req, w, h, Instant::now()));
        true
    }

    pub fn model_active(&self) -> bool {
        !self.hdr_ptr.is_null()
            && self.load_u32(OFF_HELPER_STATE) == K_HELPER_RUNNING
            && self.load_u32(OFF_MODEL_UP) != 0
    }

    pub fn eval_ms(&self) -> f32 {
        if self.hdr_ptr.is_null() {
            return 0.0;
        }
        f32::from_bits(self.load_u32(OFF_HELPER_EVAL_MS))
    }

    pub fn active_features(&self) -> u32 {
        if self.hdr_ptr.is_null() {
            return 0;
        }
        self.load_u32(OFF_HELPER_FEATURES)
    }
}

impl Drop for ShmTransport {
    fn drop(&mut self) {
        if !self.hdr_ptr.is_null() && self.load_u32(OFF_LAYER_PID) == std::process::id() {
            self.store_u32(OFF_LAYER_PID, 0);
        }
        self.close_all();
    }
}
