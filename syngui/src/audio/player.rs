// Очередь вывода нужна только cpal-пути: на Android звук идёт через oboe.
#[cfg(not(target_os = "android"))]
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU16, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};

use super::recorder::AudioError;

const INIT_TIMEOUT: Duration = Duration::from_secs(10);

/// Насколько часы воспроизведения разрешено вести по системному времени
/// без нового якоря. Колбэк вывода приходит раз в 10–45 мс; больше этого —
/// вывод встал (устройство отключили, поток замер), и часы лучше
/// остановить, чем уводить видео вперёд звука.
const CLOCK_EXTRAPOLATION_LIMIT: Duration = Duration::from_millis(120);

/// Монотонное время процесса в наносекундах — общая шкала для якоря часов
/// (колбэк вывода ставит, видео читает).
pub(super) fn monotonic_nanos() -> u64 {
    static BASE: OnceLock<Instant> = OnceLock::new();
    BASE.get_or_init(Instant::now).elapsed().as_nanos() as u64
}

pub(super) struct PlayerState {
    cursor: AtomicUsize,
    total: AtomicUsize,
    done: AtomicBool,
    ready: AtomicBool,
    paused: AtomicBool,
    error_msg: Mutex<Option<String>>,
    sample_rate: AtomicU32,
    audio_channels: AtomicU16,
    volume_bits: AtomicU32,
    streaming: AtomicBool,
    /// Сколько сэмплов из отданных ещё не прозвучало: буферы устройства и
    /// тракта. Ноль там, где вывод задержку не сообщает (cpal); Android
    /// заполняет её из oboe, иначе мастер-часы видео опережают звук.
    latency_samples: AtomicUsize,
    /// Якорь часов воспроизведения: в момент `anchor_at_nanos` будет слышно
    /// ровно `anchor_samples` сэмплов. Ставится в колбэке вывода, между
    /// колбэками часы идут по системному времени — см.
    /// [`AudioPlayer::playback_clock_sec`].
    anchor_samples: AtomicUsize,
    anchor_at_nanos: AtomicU64,
    anchor_valid: AtomicBool,
}

impl PlayerState {
    pub(super) fn new_pending() -> Self {
        Self {
            cursor: AtomicUsize::new(0),
            total: AtomicUsize::new(0),
            done: AtomicBool::new(false),
            ready: AtomicBool::new(false),
            paused: AtomicBool::new(false),
            error_msg: Mutex::new(None),
            sample_rate: AtomicU32::new(0),
            audio_channels: AtomicU16::new(1),
            volume_bits: AtomicU32::new(1.0_f32.to_bits()),
            streaming: AtomicBool::new(false),
            latency_samples: AtomicUsize::new(0),
            anchor_samples: AtomicUsize::new(0),
            anchor_at_nanos: AtomicU64::new(0),
            anchor_valid: AtomicBool::new(false),
        }
    }

    pub(super) fn is_paused(&self) -> bool {
        self.paused.load(Ordering::Acquire)
    }

    fn total(&self) -> usize {
        self.total.load(Ordering::Acquire)
    }

    fn audio_channels(&self) -> u16 {
        self.audio_channels.load(Ordering::Relaxed)
    }

    pub(super) fn volume(&self) -> f32 {
        f32::from_bits(self.volume_bits.load(Ordering::Relaxed))
    }

    #[cfg(target_os = "android")]
    pub(super) fn set_audio_channels(&self, ch: u16) {
        self.audio_channels.store(ch, Ordering::Release);
    }

    #[cfg(target_os = "android")]
    pub(super) fn set_sample_rate(&self, sr: u32) {
        self.sample_rate.store(sr, Ordering::Release);
    }

    #[cfg(target_os = "android")]
    pub(super) fn set_ready(&self) {
        self.ready.store(true, Ordering::Release);
    }

    #[cfg(target_os = "android")]
    pub(super) fn set_streaming(&self) {
        self.streaming.store(true, Ordering::Release);
    }

    #[cfg(target_os = "android")]
    pub(super) fn set_cursor(&self, v: usize) {
        self.cursor.store(v, Ordering::Release);
    }

    #[cfg(target_os = "android")]
    pub(super) fn set_latency_samples(&self, v: usize) {
        self.latency_samples.store(v, Ordering::Relaxed);
    }

    #[cfg(target_os = "android")]
    pub(super) fn latency_samples(&self) -> usize {
        self.latency_samples.load(Ordering::Relaxed)
    }

    #[cfg(target_os = "android")]
    pub(super) fn is_done(&self) -> bool {
        self.done.load(Ordering::Acquire)
    }

    #[cfg(target_os = "android")]
    pub(super) fn mark_done(&self) {
        self.done.store(true, Ordering::Release);
    }

    /// Отметить: в момент `at_nanos` (см. [`monotonic_nanos`]) слышно ровно
    /// `audible_samples` сэмплов. Вызывается из колбэка вывода — и когда
    /// сэмплов не нашлось (буферизация): тогда якорь не двигается, и часы
    /// стоят вместе со звуком.
    pub(super) fn set_clock_anchor(&self, audible_samples: usize, at_nanos: u64) {
        self.anchor_samples
            .store(audible_samples, Ordering::Relaxed);
        self.anchor_at_nanos.store(at_nanos, Ordering::Relaxed);
        self.anchor_valid.store(true, Ordering::Release);
    }

    fn set_error(&self, e: &AudioError) {
        let msg = format!("{e}");
        if let Ok(mut g) = self.error_msg.lock() {
            *g = Some(msg);
        }
        self.done.store(true, Ordering::Release);
    }
}

pub struct AudioPlayer {
    state: Arc<PlayerState>,
    stop_tx: Option<Sender<()>>,
    join: Option<JoinHandle<()>>,
}

impl AudioPlayer {
    #[cfg(target_os = "android")]
    pub(super) fn from_parts(
        state: Arc<PlayerState>,
        stop_tx: Sender<()>,
        join: JoinHandle<()>,
    ) -> Self {
        Self {
            state,
            stop_tx: Some(stop_tx),
            join: Some(join),
        }
    }

    pub fn start(pcm: Arc<[f32]>, sample_rate: u32) -> Result<Self, AudioError> {
        if pcm.is_empty() {
            return Err(AudioError::NoFrames);
        }
        #[cfg(target_os = "android")]
        {
            let (tx, rx) = mpsc::sync_channel::<Vec<f32>>(8);
            thread::Builder::new()
                .name("syngui-audio-feed-mono".into())
                .spawn(move || {
                    for chunk in pcm.chunks(4096) {
                        if tx.send(chunk.to_vec()).is_err() {
                            break;
                        }
                    }
                })
                .map_err(|e| AudioError::Cpal(format!("spawn feed thread: {e}")))?;
            return super::android_out::start_streaming(rx, sample_rate);
        }
        #[cfg(not(target_os = "android"))]
        {
            let state = Arc::new(PlayerState::new_pending());
            let (stop_tx, stop_rx) = mpsc::channel::<()>();
            let state_thread = state.clone();
            let join = thread::Builder::new()
                .name("syngui-audio-prep-mono".into())
                .spawn(move || run_mono_prep_and_play(state_thread, pcm, sample_rate, stop_rx))
                .map_err(|e| AudioError::Cpal(format!("spawn prep thread: {e}")))?;
            Ok(Self {
                state,
                stop_tx: Some(stop_tx),
                join: Some(join),
            })
        }
    }

    pub fn start_stereo(interleaved: Arc<[f32]>, sample_rate: u32) -> Result<Self, AudioError> {
        if interleaved.is_empty() {
            return Err(AudioError::NoFrames);
        }
        if interleaved.len() % 2 != 0 {
            return Err(AudioError::Cpal(format!(
                "stereo PCM длина {} не делится на 2",
                interleaved.len()
            )));
        }
        #[cfg(target_os = "android")]
        {
            let (tx, rx) = mpsc::sync_channel::<Vec<f32>>(8);
            thread::Builder::new()
                .name("syngui-audio-feed-stereo".into())
                .spawn(move || {
                    for chunk in interleaved.chunks(4096 * 2) {
                        if tx.send(chunk.to_vec()).is_err() {
                            break;
                        }
                    }
                })
                .map_err(|e| AudioError::Cpal(format!("spawn feed thread: {e}")))?;
            return Self::start_streaming_channels(rx, sample_rate, 2);
        }
        #[cfg(not(target_os = "android"))]
        {
            let state = Arc::new(PlayerState::new_pending());
            let (stop_tx, stop_rx) = mpsc::channel::<()>();
            let state_thread = state.clone();
            let join = thread::Builder::new()
                .name("syngui-audio-prep-stereo".into())
                .spawn(move || {
                    run_stereo_prep_and_play(state_thread, interleaved, sample_rate, stop_rx)
                })
                .map_err(|e| AudioError::Cpal(format!("spawn prep thread: {e}")))?;
            Ok(Self {
                state,
                stop_tx: Some(stop_tx),
                join: Some(join),
            })
        }
    }

    pub fn position(&self) -> f32 {
        if !self.state.ready.load(Ordering::Acquire) {
            return 0.0;
        }
        let total = self.state.total();
        if total == 0 {
            return 1.0;
        }
        let cur = self.state.cursor.load(Ordering::Relaxed);
        (cur.min(total) as f32) / (total as f32)
    }

    pub fn is_done(&self) -> bool {
        self.state.done.load(Ordering::Acquire)
    }

    pub fn is_ready(&self) -> bool {
        self.state.ready.load(Ordering::Acquire)
    }

    pub fn error(&self) -> Option<String> {
        self.state.error_msg.lock().ok().and_then(|g| g.clone())
    }

    pub fn sample_rate(&self) -> u32 {
        self.state.sample_rate.load(Ordering::Acquire)
    }

    /// Сколько сэмплов уже слышно (не «отдано в буфер»): курсор минус то,
    /// что висит в тракте вывода. По этому счётчику идут мастер-часы
    /// видео — с задержкой в буфере картинка ушла бы вперёд звука.
    pub fn samples_played(&self) -> u64 {
        let cur = self.state.cursor.load(Ordering::Relaxed) as u64;
        let lat = self.state.latency_samples.load(Ordering::Relaxed) as u64;
        cur.saturating_sub(lat)
    }

    /// Часы воспроизведения в секундах: сколько звука уже слышно. Между
    /// колбэками вывода значение продолжается по системному времени, а не
    /// стоит ступенькой размером с буфер устройства (42 мс при 2048
    /// сэмплах) — по такой ступеньке видео показывало бы кадры пачками.
    /// `None` — вывод ещё не начался (нет ни одного колбэка).
    pub fn playback_clock_sec(&self) -> Option<f64> {
        let sr = self.state.sample_rate.load(Ordering::Acquire) as f64;
        if sr <= 0.0 || !self.state.anchor_valid.load(Ordering::Acquire) {
            return None;
        }
        let anchor_sec = self.state.anchor_samples.load(Ordering::Relaxed) as f64 / sr;
        if self.state.is_paused() {
            return Some(anchor_sec);
        }
        let at = self.state.anchor_at_nanos.load(Ordering::Relaxed);
        let elapsed = monotonic_nanos().saturating_sub(at) as f64 / 1e9;
        Some(anchor_sec + elapsed.min(CLOCK_EXTRAPOLATION_LIMIT.as_secs_f64()))
    }

    /// Задержка вывода в секундах, как её сообщает бэкенд (0, если он не
    /// умеет).
    pub fn output_latency_sec(&self) -> f64 {
        let sr = self.state.sample_rate.load(Ordering::Acquire) as f64;
        if sr <= 0.0 {
            return 0.0;
        }
        self.state.latency_samples.load(Ordering::Relaxed) as f64 / sr
    }

    pub fn stop(mut self) {
        self.stop_inner();
    }

    pub fn pause(&self) {
        self.state.paused.store(true, Ordering::Release);
    }

    pub fn resume(&self) {
        self.state.paused.store(false, Ordering::Release);
    }

    pub fn is_paused(&self) -> bool {
        self.state.is_paused()
    }

    pub fn seek_seconds(&self, t: f64) -> Result<(), AudioError> {
        if self.state.streaming.load(Ordering::Acquire) {
            return Err(AudioError::SeekNotSupported);
        }
        if !self.state.ready.load(Ordering::Acquire) {
            return Err(AudioError::SeekNotSupported);
        }
        let sr = self.state.sample_rate.load(Ordering::Acquire) as f64;
        let ch = self.state.audio_channels() as usize;
        let total = self.state.total();
        if sr <= 0.0 || ch == 0 || total == 0 {
            return Err(AudioError::SeekNotSupported);
        }
        let target_frames = (t.max(0.0) * sr).round() as usize;
        let target = (target_frames * ch).min(total);
        self.state.cursor.store(target, Ordering::Release);
        if target < total {
            self.state.done.store(false, Ordering::Release);
        }
        Ok(())
    }

    pub fn duration_seconds(&self) -> f64 {
        let sr = self.state.sample_rate.load(Ordering::Acquire) as f64;
        let ch = self.state.audio_channels() as usize;
        let total = self.state.total();
        if sr <= 0.0 || ch == 0 || total == 0 {
            return 0.0;
        }
        let frames = total / ch;
        frames as f64 / sr
    }

    pub fn position_seconds(&self) -> f64 {
        let sr = self.state.sample_rate.load(Ordering::Acquire) as f64;
        let ch = self.state.audio_channels() as usize;
        if sr <= 0.0 || ch == 0 {
            return 0.0;
        }
        let cur = self.state.cursor.load(Ordering::Relaxed);
        let frames = cur / ch;
        frames as f64 / sr
    }

    pub fn set_volume(&self, volume: f32) {
        let v = volume.max(0.0).min(8.0);
        self.state.volume_bits.store(v.to_bits(), Ordering::Relaxed);
    }

    pub fn volume(&self) -> f32 {
        self.state.volume()
    }

    /// Потоковый вывод: моно-чанки f32 частоты `sample_rate` из канала.
    ///
    /// На Android идёт мимо cpal (`super::android_out`): там нужен не
    /// только звук, но и задержка тракта — по ней мастер-часы видео узнают,
    /// что уже слышно (см. `samples_played`).
    pub fn start_streaming(rx: Receiver<Vec<f32>>, sample_rate: u32) -> Result<Self, AudioError> {
        Self::start_streaming_channels(rx, sample_rate, 1)
    }

    /// Потоковый вывод с числом каналов источника `src_channels` (1 — моно, 2 — interleaved-стерео L,R):
    /// стерео раскладывается по каналам устройства (на моно-устройстве — сводится). Позиция, `samples_played`
    /// и т. п. считаются в кадрах, как для моно.
    #[cfg(target_os = "android")]
    pub fn start_streaming_channels(
        rx: Receiver<Vec<f32>>,
        sample_rate: u32,
        src_channels: u16,
    ) -> Result<Self, AudioError> {
        if src_channels <= 1 {
            return super::android_out::start_streaming(rx, sample_rate);
        }
        // вывод Android — моно: сводим каналы
        let (tx, mono_rx) = mpsc::sync_channel::<Vec<f32>>(8);
        let ch = src_channels as usize;
        thread::Builder::new()
            .name("syngui-audio-downmix".into())
            .spawn(move || {
                while let Ok(chunk) = rx.recv() {
                    let m: Vec<f32> = chunk
                        .chunks(ch)
                        .map(|f| f.iter().sum::<f32>() / ch as f32)
                        .collect();
                    if tx.send(m).is_err() {
                        break;
                    }
                }
            })
            .map_err(|e| AudioError::Cpal(format!("spawn downmix: {e}")))?;
        super::android_out::start_streaming(mono_rx, sample_rate)
    }

    #[cfg(not(target_os = "android"))]
    pub fn start_streaming_channels(
        rx: Receiver<Vec<f32>>,
        sample_rate: u32,
        src_channels: u16,
    ) -> Result<Self, AudioError> {
        let src_ch = src_channels.clamp(1, 2) as usize;
        /// Предел очереди вывода (~10 с при 48 кГц моно).
        const MAX_QUEUED_SAMPLES: usize = 48_000 * 10;
        let host = cpal::default_host();
        let (device, supported) = pick_output_device(&host)?;
        let native_sr = supported.sample_rate().0;
        let channels = supported.channels();
        let sample_format = supported.sample_format();
        let config: cpal::StreamConfig = supported.into();
        let needs_resample = native_sr != sample_rate;

        let queue: Arc<Mutex<VecDeque<f32>>> = Arc::new(Mutex::new(VecDeque::new()));
        let total_written = Arc::new(AtomicUsize::new(0));
        let total_played = Arc::new(AtomicUsize::new(0));
        // Источник закрыт (отправитель `rx` уронен): только после этого пустая
        // очередь означает конец потока. Временное опустошение очереди (сеть,
        // медленный декодер, инициализация hw-кодека) — буферизация, а не конец.
        let input_done = Arc::new(AtomicBool::new(false));

        let q_drainer = queue.clone();
        let written_drainer = total_written.clone();
        let input_done_drainer = input_done.clone();
        let _drainer = thread::Builder::new()
            .name("syngui-audio-player-drainer".into())
            .spawn(move || {
                struct DoneGuard(Arc<AtomicBool>);
                impl Drop for DoneGuard {
                    fn drop(&mut self) {
                        self.0.store(true, Ordering::Release);
                    }
                }
                let _guard = DoneGuard(input_done_drainer);
                // Обратное давление: если вывод остановился (поток
                // отключён в фоне), очередь не растёт без предела — ждём,
                // пока её разберут, а декодер упирается в свой канал.
                let wait_for_room = |q: &Arc<Mutex<VecDeque<f32>>>| {
                    while q.lock().map(|g| g.len() > MAX_QUEUED_SAMPLES).unwrap_or(false) {
                        thread::sleep(Duration::from_millis(10));
                    }
                };
                if !needs_resample {
                    while let Ok(chunk) = rx.recv() {
                        wait_for_room(&q_drainer);
                        written_drainer.fetch_add(chunk.len() / src_ch, Ordering::AcqRel);
                        if let Ok(mut q) = q_drainer.lock() {
                            q.extend(chunk.into_iter());
                        }
                    }
                    return;
                }
                use rubato::{
                    Resampler as _, SincFixedIn, SincInterpolationParameters,
                    SincInterpolationType, WindowFunction,
                };
                let params = SincInterpolationParameters {
                    sinc_len: 256,
                    f_cutoff: 0.95,
                    oversampling_factor: 256,
                    interpolation: SincInterpolationType::Linear,
                    window: WindowFunction::BlackmanHarris2,
                };
                let in_chunk: usize = 1024;
                let ratio = native_sr as f64 / sample_rate as f64;
                let mut resampler = match SincFixedIn::<f32>::new(ratio, 2.0, params, in_chunk, src_ch) {
                    Ok(r) => r,
                    Err(e) => {
                        eprintln!(
                            "[AudioPlayer streaming] rubato init failed ({sample_rate}→{native_sr}): {e}"
                        );
                        return;
                    }
                };
                let mut accum: Vec<f32> = Vec::with_capacity(in_chunk * src_ch * 4);
                // каналы rubato (раздельные) ↔ interleaved очереди
                let split = |block: &[f32]| -> Vec<Vec<f32>> {
                    (0..src_ch).map(|c| block.iter().skip(c).step_by(src_ch).copied().collect()).collect()
                };
                let push_resampled = |q: &Arc<Mutex<VecDeque<f32>>>,
                                      written: &Arc<AtomicUsize>,
                                      out: &[Vec<f32>],
                                      frames: usize| {
                    written.fetch_add(frames, Ordering::AcqRel);
                    if let Ok(mut g) = q.lock() {
                        for i in 0..frames {
                            for ch in out.iter() {
                                g.push_back(ch[i]);
                            }
                        }
                    }
                };
                // Хвост источника — неполный блок накопителя и задержка фильтра
                // (`output_delay`) — дописать тишиной: иначе он сидит в
                // ресэмплере до следующего куска. У синтеза речи по фразам это
                // обрывало конец фразы на время синтеза следующей, а обрывок
                // звучал потом перед ней.
                let flush_tail = |resampler: &mut SincFixedIn<f32>, accum: &mut Vec<f32>| {
                    let remaining = accum.len() / src_ch;
                    accum.resize(in_chunk * src_ch, 0.0);
                    if let Ok(out) = resampler.process(&split(accum), None) {
                        let out_chunk = out[0].len();
                        let take = ((out_chunk as f64) * (remaining as f64) / (in_chunk as f64)).round() as usize
                            + resampler.output_delay();
                        push_resampled(&q_drainer, &written_drainer, &out, take.min(out_chunk));
                    }
                    accum.clear();
                };
                // Очередь почти пуста (< 50 мс) — вывод вот-вот упрётся в тишину.
                let starving = || q_drainer.lock().map(|g| g.len() / src_ch < native_sr as usize / 20).unwrap_or(false);
                let mut pending_tail = false;
                loop {
                    let chunk = match rx.recv_timeout(Duration::from_millis(10)) {
                        Ok(c) => c,
                        Err(mpsc::RecvTimeoutError::Timeout) => {
                            // Новых данных нет, а очередь кончается: источник
                            // ждёт (синтез следующей фразы) — вытолкнуть хвост.
                            if pending_tail && starving() {
                                flush_tail(&mut resampler, &mut accum);
                                pending_tail = false;
                            }
                            continue;
                        }
                        Err(mpsc::RecvTimeoutError::Disconnected) => break,
                    };
                    wait_for_room(&q_drainer);
                    accum.extend_from_slice(&chunk);
                    pending_tail = true;
                    while accum.len() >= in_chunk * src_ch {
                        let block: Vec<f32> = accum.drain(..in_chunk * src_ch).collect();
                        match resampler.process(&split(&block), None) {
                            Ok(out) => {
                                let n = out[0].len();
                                push_resampled(&q_drainer, &written_drainer, &out, n)
                            }
                            Err(e) => {
                                eprintln!("[AudioPlayer streaming] rubato process: {e}");
                                return;
                            }
                        }
                    }
                }
                if pending_tail {
                    flush_tail(&mut resampler, &mut accum);
                }
            })
            .map_err(|e| AudioError::Cpal(format!("spawn drainer: {e}")))?;

        let state = Arc::new(PlayerState::new_pending());
        state.audio_channels.store(1, Ordering::Release);
        state.sample_rate.store(native_sr, Ordering::Release);
        state.ready.store(true, Ordering::Release);
        state.streaming.store(true, Ordering::Release);

        let (stop_tx, stop_rx) = mpsc::channel::<()>();
        let (init_tx, init_rx) = mpsc::sync_channel::<Result<(), AudioError>>(1);

        let state_thread = state.clone();
        let queue_cb = queue.clone();
        let written_cb = total_written.clone();
        let played_cb = total_played.clone();
        let input_done_cb = input_done.clone();
        let join = thread::Builder::new()
            .name("syngui-audio-player-streaming".into())
            .spawn(move || {
                let _ = run_player_thread_streaming(
                    state_thread,
                    queue_cb,
                    written_cb,
                    played_cb,
                    input_done_cb,
                    init_tx,
                    stop_rx,
                    device,
                    &config,
                    sample_format,
                    channels,
                    src_ch,
                );
            })
            .map_err(|e| AudioError::Cpal(format!("spawn thread: {e}")))?;

        match init_rx.recv_timeout(INIT_TIMEOUT) {
            Ok(Ok(())) => Ok(Self {
                state,
                stop_tx: Some(stop_tx),
                join: Some(join),
            }),
            Ok(Err(e)) => {
                state.done.store(true, Ordering::Release);
                let _ = stop_tx.send(());
                Err(e)
            }
            Err(_) => {
                state.done.store(true, Ordering::Release);
                let _ = stop_tx.send(());
                Err(AudioError::Cpal(
                    "timeout инициализации streaming output stream".into(),
                ))
            }
        }
    }

    /// Прогрессивное воспроизведение с перемоткой: PCM дописывается в растущий
    /// буфер по мере декодирования, а курсор свободно перемещается в пределах
    /// уже записанного (`seek_seconds` работает сразу, в отличие от
    /// `start_streaming`). Возвращает плеер и писателя: писатель принимает
    /// interleaved-СТЕРЕО чанки исходной частоты `src_sample_rate` (`push`) и
    /// завершает трек `finish()` — до этого достижение конца буфера означает
    /// буферизацию (тишина без done), а не конец трека.
    ///
    /// `reserve_seconds` — предварительный резерв буфера (например, длительность
    /// трека из метаданных + запас): исключает реаллокации в аудио-пути.
    pub fn start_stereo_growing(
        src_sample_rate: u32,
        reserve_seconds: f32,
    ) -> Result<(Self, GrowingWriter), AudioError> {
        if src_sample_rate == 0 {
            return Err(AudioError::Cpal("нулевой sample rate".into()));
        }
        let host = cpal::default_host();
        let (device, supported) = pick_output_device(&host)?;
        let native_sr = supported.sample_rate().0;
        let device_channels = supported.channels();
        let sample_format = supported.sample_format();
        let config: cpal::StreamConfig = supported.into();
        let target_channels: u16 = if device_channels >= 2 { 2 } else { 1 };

        let reserve = (native_sr as f64
            * target_channels as f64
            * reserve_seconds.clamp(1.0, 3600.0) as f64) as usize;
        let buf = Arc::new(GrowingPcm {
            data: Mutex::new(Vec::with_capacity(reserve)),
            complete: AtomicBool::new(false),
        });

        let state = Arc::new(PlayerState::new_pending());
        state
            .audio_channels
            .store(target_channels, Ordering::Release);
        state.sample_rate.store(native_sr, Ordering::Release);

        let (stop_tx, stop_rx) = mpsc::channel::<()>();
        let (init_tx, init_rx) = mpsc::sync_channel::<Result<(), AudioError>>(1);

        let state_thread = state.clone();
        let buf_thread = buf.clone();
        let join = thread::Builder::new()
            .name("syngui-audio-player-growing".into())
            .spawn(move || {
                let _ = run_player_thread_growing(
                    state_thread,
                    buf_thread,
                    init_tx,
                    stop_rx,
                    device,
                    &config,
                    sample_format,
                    device_channels,
                );
            })
            .map_err(|e| AudioError::Cpal(format!("spawn thread: {e}")))?;

        match init_rx.recv_timeout(INIT_TIMEOUT) {
            Ok(Ok(())) => {
                let writer = GrowingWriter {
                    state: state.clone(),
                    buf,
                    src_rate: src_sample_rate,
                    native_rate: native_sr,
                    target_channels,
                    phase: 0.0,
                    prev: None,
                };
                Ok((
                    Self {
                        state,
                        stop_tx: Some(stop_tx),
                        join: Some(join),
                    },
                    writer,
                ))
            }
            Ok(Err(e)) => {
                state.done.store(true, Ordering::Release);
                let _ = stop_tx.send(());
                Err(e)
            }
            Err(_) => {
                state.done.store(true, Ordering::Release);
                let _ = stop_tx.send(());
                Err(AudioError::Cpal(
                    "timeout инициализации growing output stream".into(),
                ))
            }
        }
    }

    fn stop_inner(&mut self) {
        if let Some(tx) = self.stop_tx.take() {
            let _ = tx.send(());
        }
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
        self.state.done.store(true, Ordering::Release);
    }
}

impl Drop for AudioPlayer {
    fn drop(&mut self) {
        self.stop_inner();
    }
}

/// Растущий PCM-буфер growing-плеера: уже в native SR и каналах устройства.
struct GrowingPcm {
    data: Mutex<Vec<f32>>,
    /// Писатель закончил: конец буфера теперь означает конец трека, а не буферизацию.
    complete: AtomicBool,
}

/// Писатель growing-плеера (см. [`AudioPlayer::start_stereo_growing`]):
/// конвертирует исходные стерео-чанки в формат устройства (линейный ресемплинг
/// с непрерывной между чанками фазой) и дописывает их в общий буфер.
pub struct GrowingWriter {
    state: Arc<PlayerState>,
    buf: Arc<GrowingPcm>,
    src_rate: u32,
    native_rate: u32,
    target_channels: u16,
    /// Дробная позиция чтения в «виртуальном ряду» фреймов ([prev] + чанк).
    phase: f64,
    /// Последний исходный фрейм предыдущего чанка — опора интерполяции на стыке.
    prev: Option<(f32, f32)>,
}

impl GrowingWriter {
    /// Дописать interleaved-стерео чанк исходной частоты (нечётный хвост
    /// отбрасывается, пустой чанк — no-op).
    pub fn push(&mut self, interleaved: &[f32]) {
        let frames = interleaved.len() / 2;
        if frames == 0 {
            return;
        }
        let out = self.convert(interleaved, frames);
        if out.is_empty() {
            return;
        }
        if let Ok(mut data) = self.buf.data.lock() {
            data.extend_from_slice(&out);
            self.state.total.store(data.len(), Ordering::Release);
        }
    }

    /// Ресемплинг + маппинг каналов одного чанка.
    fn convert(&mut self, src: &[f32], frames: usize) -> Vec<f32> {
        let ch = self.target_channels.max(1) as usize;
        if self.src_rate == self.native_rate {
            let mut out = Vec::with_capacity(frames * ch);
            for f in 0..frames {
                let (l, r) = (src[f * 2], src[f * 2 + 1]);
                if ch == 2 {
                    out.push(l);
                    out.push(r);
                } else {
                    out.push(0.5 * (l + r));
                }
            }
            self.prev = Some((src[(frames - 1) * 2], src[(frames - 1) * 2 + 1]));
            return out;
        }

        // Линейная интерполяция по виртуальному ряду фреймов [prev?] + чанк;
        // phase переносит дробный остаток на следующий вызов — стыки без щелчков.
        let step = self.src_rate as f64 / self.native_rate as f64;
        let prev = self.prev;
        let has_prev = prev.is_some() as usize;
        let ext_len = frames + has_prev;
        let frame_at = move |i: usize| -> (f32, f32) {
            if has_prev == 1 && i == 0 {
                prev.unwrap()
            } else {
                let s = i - has_prev;
                (src[s * 2], src[s * 2 + 1])
            }
        };

        let mut out = Vec::with_capacity((frames as f64 / step) as usize * ch + ch);
        let mut p = self.phase;
        while (p.floor() as usize) + 1 < ext_len {
            let i = p.floor() as usize;
            let t = (p - i as f64) as f32;
            let (l0, r0) = frame_at(i);
            let (l1, r1) = frame_at(i + 1);
            let l = l0 + (l1 - l0) * t;
            let r = r0 + (r1 - r0) * t;
            if ch == 2 {
                out.push(l);
                out.push(r);
            } else {
                out.push(0.5 * (l + r));
            }
            p += step;
        }
        self.phase = p - (ext_len as f64 - 1.0);
        self.prev = Some(frame_at(ext_len - 1));
        out
    }

    /// Данных больше не будет: с этого момента конец буфера — конец трека.
    pub fn finish(&self) {
        self.buf.complete.store(true, Ordering::Release);
    }

    /// Сколько всего записано, в секундах (после [`Self::finish`] — длительность трека).
    pub fn written_seconds(&self) -> f64 {
        let ch = self.target_channels.max(1) as usize;
        (self.state.total() / ch) as f64 / self.native_rate as f64
    }
}

pub(super) fn pick_output_device(
    host: &cpal::Host,
) -> Result<(cpal::Device, cpal::SupportedStreamConfig), AudioError> {
    let mut errors: Vec<String> = Vec::new();

    if let Some(device) = host.default_output_device() {
        match device.default_output_config() {
            Ok(cfg) => return Ok((device, cfg)),
            Err(e) => {
                let name = device.name().unwrap_or_else(|_| "default".into());
                errors.push(format!("default[{name}]: {e}"));
            }
        }
    }

    let mut outputs: Vec<(u8, String, cpal::Device)> = host
        .output_devices()
        .map_err(|e| AudioError::Cpal(format!("output_devices: {e}")))?
        .filter_map(|device| {
            let name = device.name().unwrap_or_else(|_| "<unnamed>".into());
            let low = name.to_ascii_lowercase();
            if matches!(
                low.as_str(),
                "null" | "discard" | "oss" | "lavrate" | "samplerate" | "speexrate" | "speex" | "upmix" | "vdownmix"
            ) {
                return None;
            }
            let prio = if low == "pipewire" || low == "default" {
                0
            } else if low == "pulse" || low.contains("pipewire") || low.contains("pulse") {
                1
            } else if low.starts_with("sysdefault") {
                2
            } else {
                3
            };
            Some((prio, name, device))
        })
        .collect();
    outputs.sort_by_key(|(prio, _, _)| *prio);
    for (_, name, device) in outputs {
        match device.default_output_config() {
            Ok(cfg) => {
                eprintln!("[syngui/audio/player] fallback на устройство '{name}'");
                return Ok((device, cfg));
            }
            Err(e1) => {
                errors.push(format!("{name} default_config: {e1}"));
                if let Ok(mut configs) = device.supported_output_configs() {
                    if let Some(range) = configs.next() {
                        let cfg = range.with_max_sample_rate();
                        eprintln!(
                            "[syngui/audio/player] fallback на '{name}' через supported_output_configs"
                        );
                        return Ok((device, cfg));
                    }
                }
            }
        }
    }

    Err(AudioError::Cpal(format!(
        "не удалось подобрать output-устройство ({} попыток): {}",
        errors.len(),
        errors.join("; ")
    )))
}

#[cfg(not(target_os = "android"))]
fn run_player_thread_streaming(
    state: Arc<PlayerState>,
    queue: Arc<Mutex<VecDeque<f32>>>,
    total_written: Arc<AtomicUsize>,
    total_played: Arc<AtomicUsize>,
    input_done: Arc<AtomicBool>,
    init_tx: mpsc::SyncSender<Result<(), AudioError>>,
    stop_rx: mpsc::Receiver<()>,
    device: cpal::Device,
    config: &cpal::StreamConfig,
    sample_format: cpal::SampleFormat,
    channels: u16,
    src_ch: usize,
) -> Result<(), AudioError> {
    let err_fn = |e| eprintln!("[syngui/audio/player streaming] stream error: {e}");

    let stream = match sample_format {
        cpal::SampleFormat::F32 => {
            let q = queue.clone();
            let played = total_played.clone();
            let st = state.clone();
            device.build_output_stream(
                config,
                move |data: &mut [f32], info: &cpal::OutputCallbackInfo| {
                    write_streaming_f32(&q, &played, data, channels, src_ch, &st, info);
                },
                err_fn,
                None,
            )
        }
        cpal::SampleFormat::I16 => {
            let q = queue.clone();
            let played = total_played.clone();
            let st = state.clone();
            device.build_output_stream(
                config,
                move |data: &mut [i16], info: &cpal::OutputCallbackInfo| {
                    write_streaming_i16(&q, &played, data, channels, src_ch, &st, info);
                },
                err_fn,
                None,
            )
        }
        cpal::SampleFormat::U16 => {
            let q = queue.clone();
            let played = total_played.clone();
            let st = state.clone();
            device.build_output_stream(
                config,
                move |data: &mut [u16], info: &cpal::OutputCallbackInfo| {
                    write_streaming_u16(&q, &played, data, channels, src_ch, &st, info);
                },
                err_fn,
                None,
            )
        }
        other => {
            let err = AudioError::Cpal(format!(
                "streaming: неподдерживаемый sample format: {other:?}"
            ));
            let _ = init_tx.send(Err(err.clone()));
            return Err(err);
        }
    };
    drop(device);
    let stream = match stream {
        Ok(s) => s,
        Err(e) => {
            let err = AudioError::Cpal(format!("streaming build_output_stream: {e}"));
            let _ = init_tx.send(Err(err.clone()));
            return Err(err);
        }
    };
    if state.done.load(Ordering::Acquire) {
        drop(stream);
        return Ok(());
    }
    if let Err(e) = stream.play() {
        let err = AudioError::Cpal(format!("streaming stream.play: {e}"));
        let _ = init_tx.send(Err(err.clone()));
        return Err(err);
    }
    let _ = init_tx.send(Ok(()));

    loop {
        if state.done.load(Ordering::Acquire) {
            break;
        }
        // Конец — только когда источник закрыт и всё записанное проиграно.
        // Пустая очередь при живом источнике — буферизация: callback пишет
        // тишину, `played` не растёт, и мастер-часы видео стоят на месте.
        let played = total_played.load(Ordering::Acquire);
        if input_done.load(Ordering::Acquire) {
            let written = total_written.load(Ordering::Acquire);
            let q_len = queue.lock().map(|q| q.len()).unwrap_or(0);
            if q_len == 0 && played >= written {
                state.done.store(true, Ordering::Release);
                break;
            }
        }
        state.cursor.store(played, Ordering::Release);
        match stop_rx.recv_timeout(Duration::from_millis(20)) {
            Ok(()) => {
                state.done.store(true, Ordering::Release);
                break;
            }
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
    drop(stream);
    Ok(())
}

/// Якорь часов из колбэка cpal: сэмплы, отданные до этого буфера, будут
/// слышны в момент, когда устройство начнёт его играть (`playback` в
/// timestamp колбэка). Без поправки на эту задержку картинка уходит вперёд
/// звука на размер буферов тракта.
#[cfg(not(target_os = "android"))]
fn anchor_from_cpal(state: &PlayerState, played_before: usize, info: &cpal::OutputCallbackInfo) {
    let ts = info.timestamp();
    let delay = ts
        .playback
        .duration_since(&ts.callback)
        .unwrap_or_default()
        .min(Duration::from_millis(500));
    state.set_clock_anchor(played_before, monotonic_nanos() + delay.as_nanos() as u64);
    // Та же задержка в сэмплах — для `samples_played`/`output_latency_sec`
    // (на Android её сообщает oboe, здесь берём из timestamp колбэка).
    let sr = state.sample_rate.load(Ordering::Acquire) as f64;
    if sr > 0.0 {
        state
            .latency_samples
            .store((delay.as_secs_f64() * sr) as usize, Ordering::Relaxed);
    }
}

/// Колбэк потокового вывода: кадры источника (`src_ch` = 1 или 2 канала, interleaved) → каналы устройства.
/// Моно — во все каналы; стерео — L/R в первые два, в остальные (и на моно-устройстве) — среднее.
#[cfg(not(target_os = "android"))]
#[allow(clippy::too_many_arguments)]
fn fill_streaming<T: Copy>(
    queue: &Mutex<VecDeque<f32>>,
    played: &AtomicUsize,
    data: &mut [T],
    channels: u16,
    src_ch: usize,
    state: &PlayerState,
    info: &cpal::OutputCallbackInfo,
    silence: T,
    conv: impl Fn(f32) -> T,
) {
    let volume = state.volume();
    anchor_from_cpal(state, played.load(Ordering::Acquire), info);
    let ch = channels.max(1) as usize;
    let src_ch = src_ch.max(1);
    if state.is_paused() {
        data.fill(silence);
        return;
    }
    let frames = data.len() / ch;
    let Ok(mut q) = queue.lock() else {
        data.fill(silence);
        return;
    };
    let take = frames.min(q.len() / src_ch);
    for i in 0..frames {
        let (l, r) = if i >= take {
            (0.0, 0.0)
        } else if src_ch >= 2 {
            let l = q.pop_front().unwrap_or(0.0);
            let r = q.pop_front().unwrap_or(0.0);
            for _ in 2..src_ch {
                q.pop_front();
            }
            (l, r)
        } else {
            let s = q.pop_front().unwrap_or(0.0);
            (s, s)
        };
        let (l, r) = (super::apply_gain(l, volume), super::apply_gain(r, volume));
        let out = &mut data[i * ch..(i + 1) * ch];
        if ch == 1 {
            out[0] = conv((l + r) * 0.5);
        } else {
            out[0] = conv(l);
            out[1] = conv(r);
            for v in &mut out[2..] {
                *v = conv((l + r) * 0.5);
            }
        }
    }
    played.fetch_add(take, Ordering::AcqRel);
}

#[cfg(not(target_os = "android"))]
fn write_streaming_f32(
    queue: &Mutex<VecDeque<f32>>,
    played: &AtomicUsize,
    data: &mut [f32],
    channels: u16,
    src_ch: usize,
    state: &PlayerState,
    info: &cpal::OutputCallbackInfo,
) {
    fill_streaming(
        queue,
        played,
        data,
        channels,
        src_ch,
        state,
        info,
        0.0,
        |s| s,
    );
}

#[cfg(not(target_os = "android"))]
fn write_streaming_i16(
    queue: &Mutex<VecDeque<f32>>,
    played: &AtomicUsize,
    data: &mut [i16],
    channels: u16,
    src_ch: usize,
    state: &PlayerState,
    info: &cpal::OutputCallbackInfo,
) {
    fill_streaming(queue, played, data, channels, src_ch, state, info, 0, |s| {
        (s.clamp(-1.0, 1.0) * i16::MAX as f32) as i16
    });
}

#[cfg(not(target_os = "android"))]
fn write_streaming_u16(
    queue: &Mutex<VecDeque<f32>>,
    played: &AtomicUsize,
    data: &mut [u16],
    channels: u16,
    src_ch: usize,
    state: &PlayerState,
    info: &cpal::OutputCallbackInfo,
) {
    let mid = (u16::MAX / 2) as f32;
    fill_streaming(
        queue,
        played,
        data,
        channels,
        src_ch,
        state,
        info,
        u16::MAX / 2,
        |s| ((s.clamp(-1.0, 1.0) * mid) + mid) as u16,
    );
}

fn run_mono_prep_and_play(
    state: Arc<PlayerState>,
    pcm: Arc<[f32]>,
    sample_rate: u32,
    stop_rx: mpsc::Receiver<()>,
) {
    let host = cpal::default_host();
    let (device, supported) = match pick_output_device(&host) {
        Ok(v) => v,
        Err(e) => {
            state.set_error(&e);
            return;
        }
    };
    let native_sr = supported.sample_rate().0;
    let channels = supported.channels();
    let sample_format = supported.sample_format();
    let config: cpal::StreamConfig = supported.into();

    let pcm_native: Arc<[f32]> = if sample_rate == native_sr {
        pcm
    } else {
        match resample_mono_f32(&pcm, sample_rate, native_sr) {
            Ok(v) => Arc::from(v.into_boxed_slice()),
            Err(e) => {
                state.set_error(&e);
                return;
            }
        }
    };

    state.audio_channels.store(1, Ordering::Release);
    state.sample_rate.store(native_sr, Ordering::Release);
    state.total.store(pcm_native.len(), Ordering::Release);

    if let Err(e) = build_and_run_stream(
        &state,
        pcm_native,
        &device,
        &config,
        sample_format,
        channels,
        stop_rx,
    ) {
        state.set_error(&e);
    }
}

fn run_stereo_prep_and_play(
    state: Arc<PlayerState>,
    interleaved: Arc<[f32]>,
    sample_rate: u32,
    stop_rx: mpsc::Receiver<()>,
) {
    let host = cpal::default_host();
    let (device, supported) = match pick_output_device(&host) {
        Ok(v) => v,
        Err(e) => {
            state.set_error(&e);
            return;
        }
    };
    let native_sr = supported.sample_rate().0;
    let device_channels = supported.channels();
    let sample_format = supported.sample_format();
    let config: cpal::StreamConfig = supported.into();
    let target_audio_channels: u16 = if device_channels >= 2 { 2 } else { 1 };

    let frames = interleaved.len() / 2;
    let mut left = Vec::with_capacity(frames);
    let mut right = Vec::with_capacity(frames);
    for i in 0..frames {
        left.push(interleaved[i * 2]);
        right.push(interleaved[i * 2 + 1]);
    }
    drop(interleaved);

    let (left_native, right_native) = if sample_rate == native_sr {
        (left, right)
    } else {
        let l = match resample_mono_f32(&left, sample_rate, native_sr) {
            Ok(v) => v,
            Err(e) => {
                state.set_error(&e);
                return;
            }
        };
        let r = match resample_mono_f32(&right, sample_rate, native_sr) {
            Ok(v) => v,
            Err(e) => {
                state.set_error(&e);
                return;
            }
        };
        (l, r)
    };

    let pcm_native: Arc<[f32]> = if target_audio_channels == 2 {
        let mut out = Vec::with_capacity(left_native.len() * 2);
        for i in 0..left_native.len() {
            out.push(left_native[i]);
            out.push(right_native[i]);
        }
        Arc::from(out.into_boxed_slice())
    } else {
        let mut out = Vec::with_capacity(left_native.len());
        for i in 0..left_native.len() {
            out.push(0.5 * (left_native[i] + right_native[i]));
        }
        Arc::from(out.into_boxed_slice())
    };

    state
        .audio_channels
        .store(target_audio_channels, Ordering::Release);
    state.sample_rate.store(native_sr, Ordering::Release);
    state.total.store(pcm_native.len(), Ordering::Release);

    if let Err(e) = build_and_run_stream(
        &state,
        pcm_native,
        &device,
        &config,
        sample_format,
        device_channels,
        stop_rx,
    ) {
        state.set_error(&e);
    }
}

fn build_and_run_stream(
    state: &Arc<PlayerState>,
    pcm: Arc<[f32]>,
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    sample_format: cpal::SampleFormat,
    channels: u16,
    stop_rx: mpsc::Receiver<()>,
) -> Result<(), AudioError> {
    let err_fn = |e| eprintln!("[syngui/audio/player] stream error: {e}");

    let stream = match sample_format {
        cpal::SampleFormat::F32 => {
            let st = state.clone();
            let pcm_cb = pcm.clone();
            device.build_output_stream(
                config,
                move |data: &mut [f32], _: &cpal::OutputCallbackInfo| {
                    write_callback_f32(&st, &pcm_cb, data, channels);
                },
                err_fn,
                None,
            )
        }
        cpal::SampleFormat::I16 => {
            let st = state.clone();
            let pcm_cb = pcm.clone();
            device.build_output_stream(
                config,
                move |data: &mut [i16], _: &cpal::OutputCallbackInfo| {
                    write_callback_i16(&st, &pcm_cb, data, channels);
                },
                err_fn,
                None,
            )
        }
        cpal::SampleFormat::U16 => {
            let st = state.clone();
            let pcm_cb = pcm.clone();
            device.build_output_stream(
                config,
                move |data: &mut [u16], _: &cpal::OutputCallbackInfo| {
                    write_callback_u16(&st, &pcm_cb, data, channels);
                },
                err_fn,
                None,
            )
        }
        other => {
            return Err(AudioError::Cpal(format!(
                "неподдерживаемый sample format: {other:?}"
            )));
        }
    };
    let stream = stream.map_err(|e| AudioError::Cpal(format!("build_output_stream: {e}")))?;
    stream
        .play()
        .map_err(|e| AudioError::Cpal(format!("stream.play: {e}")))?;
    state.ready.store(true, Ordering::Release);

    loop {
        if state.done.load(Ordering::Acquire) {
            break;
        }
        if state.cursor.load(Ordering::Relaxed) >= state.total() {
            state.done.store(true, Ordering::Release);
            break;
        }
        match stop_rx.recv_timeout(Duration::from_millis(20)) {
            Ok(()) => {
                state.done.store(true, Ordering::Release);
                break;
            }
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
    drop(stream);
    drop(pcm);
    Ok(())
}

fn write_callback_f32(state: &PlayerState, pcm: &[f32], data: &mut [f32], channels: u16) {
    let dev_ch = channels.max(1) as usize;
    let frames = data.len() / dev_ch;
    let chunk = next_chunk_frames(state, pcm, frames);
    let gain = state.volume();
    fill_device_frames_f32(state.audio_channels() as usize, dev_ch, gain, &chunk, data);
}

fn write_callback_i16(state: &PlayerState, pcm: &[f32], data: &mut [i16], channels: u16) {
    let dev_ch = channels.max(1) as usize;
    let frames = data.len() / dev_ch;
    let chunk = next_chunk_frames(state, pcm, frames);
    fill_device_frames_i16(
        state.audio_channels() as usize,
        dev_ch,
        state.volume(),
        &chunk,
        data,
    );
}

fn write_callback_u16(state: &PlayerState, pcm: &[f32], data: &mut [u16], channels: u16) {
    let dev_ch = channels.max(1) as usize;
    let frames = data.len() / dev_ch;
    let chunk = next_chunk_frames(state, pcm, frames);
    fill_device_frames_u16(
        state.audio_channels() as usize,
        dev_ch,
        state.volume(),
        &chunk,
        data,
    );
}

fn fill_device_frames_i16(
    audio_ch: usize,
    dev_ch: usize,
    vol: f32,
    chunk: &[f32],
    data: &mut [i16],
) {
    let frames = data.len() / dev_ch;
    for f in 0..frames {
        for c in 0..dev_ch {
            let sample = if c < audio_ch.min(2) {
                chunk[f * audio_ch + c]
            } else if audio_ch == 1 {
                chunk[f]
            } else {
                0.0
            };
            data[f * dev_ch + c] =
                (super::apply_gain(sample, vol).clamp(-1.0, 1.0) * i16::MAX as f32) as i16;
        }
    }
}

fn fill_device_frames_u16(
    audio_ch: usize,
    dev_ch: usize,
    vol: f32,
    chunk: &[f32],
    data: &mut [u16],
) {
    let frames = data.len() / dev_ch;
    let mid = (u16::MAX / 2) as f32;
    for f in 0..frames {
        for c in 0..dev_ch {
            let sample = if c < audio_ch.min(2) {
                chunk[f * audio_ch + c]
            } else if audio_ch == 1 {
                chunk[f]
            } else {
                0.0
            };
            data[f * dev_ch + c] =
                ((super::apply_gain(sample, vol).clamp(-1.0, 1.0) * mid) + mid) as u16;
        }
    }
}

// ── Growing-плеер ────────────────────────────────────────────────────────

fn run_player_thread_growing(
    state: Arc<PlayerState>,
    buf: Arc<GrowingPcm>,
    init_tx: mpsc::SyncSender<Result<(), AudioError>>,
    stop_rx: mpsc::Receiver<()>,
    device: cpal::Device,
    config: &cpal::StreamConfig,
    sample_format: cpal::SampleFormat,
    channels: u16,
) -> Result<(), AudioError> {
    let err_fn = |e| eprintln!("[syngui/audio/player growing] stream error: {e}");

    let stream = match sample_format {
        cpal::SampleFormat::F32 => {
            let st = state.clone();
            let b = buf.clone();
            device.build_output_stream(
                config,
                move |data: &mut [f32], _: &cpal::OutputCallbackInfo| {
                    let dev_ch = channels.max(1) as usize;
                    let chunk = next_chunk_growing(&st, &b, data.len() / dev_ch);
                    fill_device_frames_f32(
                        st.audio_channels() as usize,
                        dev_ch,
                        st.volume(),
                        &chunk,
                        data,
                    );
                },
                err_fn,
                None,
            )
        }
        cpal::SampleFormat::I16 => {
            let st = state.clone();
            let b = buf.clone();
            device.build_output_stream(
                config,
                move |data: &mut [i16], _: &cpal::OutputCallbackInfo| {
                    let dev_ch = channels.max(1) as usize;
                    let chunk = next_chunk_growing(&st, &b, data.len() / dev_ch);
                    fill_device_frames_i16(
                        st.audio_channels() as usize,
                        dev_ch,
                        st.volume(),
                        &chunk,
                        data,
                    );
                },
                err_fn,
                None,
            )
        }
        cpal::SampleFormat::U16 => {
            let st = state.clone();
            let b = buf.clone();
            device.build_output_stream(
                config,
                move |data: &mut [u16], _: &cpal::OutputCallbackInfo| {
                    let dev_ch = channels.max(1) as usize;
                    let chunk = next_chunk_growing(&st, &b, data.len() / dev_ch);
                    fill_device_frames_u16(
                        st.audio_channels() as usize,
                        dev_ch,
                        st.volume(),
                        &chunk,
                        data,
                    );
                },
                err_fn,
                None,
            )
        }
        other => {
            let err = AudioError::Cpal(format!(
                "growing: неподдерживаемый sample format: {other:?}"
            ));
            let _ = init_tx.send(Err(err.clone()));
            return Err(err);
        }
    };
    drop(device);
    let stream = match stream {
        Ok(s) => s,
        Err(e) => {
            let err = AudioError::Cpal(format!("growing build_output_stream: {e}"));
            let _ = init_tx.send(Err(err.clone()));
            return Err(err);
        }
    };
    if state.done.load(Ordering::Acquire) {
        drop(stream);
        return Ok(());
    }
    if let Err(e) = stream.play() {
        let err = AudioError::Cpal(format!("growing stream.play: {e}"));
        let _ = init_tx.send(Err(err.clone()));
        return Err(err);
    }
    state.ready.store(true, Ordering::Release);
    let _ = init_tx.send(Ok(()));

    loop {
        if state.done.load(Ordering::Acquire) {
            break;
        }
        // Конец трека — только когда писатель закончил И буфер дочитан;
        // до finish() конец буфера означает буферизацию (тишина в колбэке).
        if buf.complete.load(Ordering::Acquire)
            && state.cursor.load(Ordering::Acquire) >= state.total()
        {
            state.done.store(true, Ordering::Release);
            break;
        }
        match stop_rx.recv_timeout(Duration::from_millis(20)) {
            Ok(()) => {
                state.done.store(true, Ordering::Release);
                break;
            }
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
    drop(stream);
    Ok(())
}

/// Очередной чанк growing-буфера. В аудио-колбэке блокироваться нельзя:
/// при конфликте локов отдаём тишину цикла (писатель держит лок только на
/// memcpy). Курсор двигается через CAS — параллельный `seek_seconds` важнее.
fn next_chunk_growing(state: &PlayerState, buf: &GrowingPcm, frames: usize) -> Vec<f32> {
    let ach = state.audio_channels().max(1) as usize;
    let needed = frames * ach;
    if state.is_paused() {
        return vec![0.0; needed];
    }
    let Ok(data) = buf.data.try_lock() else {
        return vec![0.0; needed];
    };
    let total = data.len();
    let start = state.cursor.load(Ordering::Acquire);
    if start >= total {
        return vec![0.0; needed]; // буферизация или конец (решает управляющий цикл)
    }
    let end = (start + needed).min(total);
    let mut out = data[start..end].to_vec();
    out.resize(needed, 0.0);
    let _ = state
        .cursor
        .compare_exchange(start, end, Ordering::AcqRel, Ordering::Relaxed);
    out
}

fn fill_device_frames_f32(
    audio_ch: usize,
    dev_ch: usize,
    gain: f32,
    chunk: &[f32],
    out: &mut [f32],
) {
    let frames = out.len() / dev_ch;
    if audio_ch == 1 {
        for f in 0..frames {
            let s = super::apply_gain(chunk.get(f).copied().unwrap_or(0.0), gain);
            for c in 0..dev_ch {
                out[f * dev_ch + c] = s;
            }
        }
    } else {
        for f in 0..frames {
            let l = super::apply_gain(chunk.get(f * 2).copied().unwrap_or(0.0), gain);
            let r = super::apply_gain(chunk.get(f * 2 + 1).copied().unwrap_or(0.0), gain);
            for c in 0..dev_ch {
                out[f * dev_ch + c] = match c {
                    0 => l,
                    1 => r,
                    _ => 0.0,
                };
            }
        }
    }
}

fn next_chunk_frames(state: &PlayerState, pcm: &[f32], frames: usize) -> Vec<f32> {
    let ach = state.audio_channels().max(1) as usize;
    let needed = frames * ach;
    if state.is_paused() {
        return vec![0.0; needed];
    }
    let total = state.total();
    let start = state.cursor.fetch_add(needed, Ordering::AcqRel);
    if start >= total {
        let _ = state.cursor.fetch_sub(needed, Ordering::AcqRel);
        return vec![0.0; needed];
    }
    let end = (start + needed).min(total);
    let mut out: Vec<f32> = pcm[start..end].to_vec();
    if out.len() < needed {
        out.resize(needed, 0.0);
    }
    out
}

fn resample_mono_f32(pcm: &[f32], sr_in: u32, sr_out: u32) -> Result<Vec<f32>, AudioError> {
    use rubato::{
        Resampler as _, SincFixedIn, SincInterpolationParameters, SincInterpolationType,
        WindowFunction,
    };

    if sr_in == sr_out {
        return Ok(pcm.to_vec());
    }

    let params = SincInterpolationParameters {
        sinc_len: 256,
        f_cutoff: 0.95,
        oversampling_factor: 256,
        interpolation: SincInterpolationType::Linear,
        window: WindowFunction::BlackmanHarris2,
    };
    let in_chunk: usize = 1024;
    let ratio = sr_out as f64 / sr_in as f64;
    let mut resampler = SincFixedIn::<f32>::new(ratio, 2.0, params, in_chunk, 1)
        .map_err(|e| AudioError::Cpal(format!("rubato create: {e}")))?;

    let mut out: Vec<f32> = Vec::with_capacity((pcm.len() as f64 * ratio) as usize + in_chunk);

    let mut pos = 0;
    while pos + in_chunk <= pcm.len() {
        let chunk = vec![pcm[pos..pos + in_chunk].to_vec()];
        let processed = resampler
            .process(&chunk, None)
            .map_err(|e| AudioError::Cpal(format!("rubato process: {e}")))?;
        out.extend_from_slice(&processed[0]);
        pos += in_chunk;
    }
    if pos < pcm.len() {
        let remaining_in = pcm.len() - pos;
        let mut remaining = pcm[pos..].to_vec();
        remaining.resize(in_chunk, 0.0);
        let chunk = vec![remaining];
        let processed = resampler
            .process(&chunk, None)
            .map_err(|e| AudioError::Cpal(format!("rubato tail: {e}")))?;
        let take = ((remaining_in as f64) * ratio).round() as usize;
        out.extend_from_slice(&processed[0][..take.min(processed[0].len())]);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_state(audio_channels: u16, total: usize) -> PlayerState {
        let s = PlayerState::new_pending();
        s.audio_channels.store(audio_channels, Ordering::Release);
        s.total.store(total, Ordering::Release);
        s
    }

    #[test]
    fn next_chunk_zeros_after_end() {
        let pcm: Vec<f32> = vec![1.0_f32, 2.0, 3.0, 4.0];
        let state = make_state(1, pcm.len());
        let chunk = next_chunk_frames(&state, &pcm, 6);
        assert_eq!(chunk, vec![1.0, 2.0, 3.0, 4.0, 0.0, 0.0]);
    }

    #[test]
    fn next_chunk_paused_returns_silence_without_advancing_cursor() {
        let pcm: Vec<f32> = vec![0.5_f32; 16];
        let state = make_state(1, pcm.len());
        let _ = next_chunk_frames(&state, &pcm, 4);
        let cursor_before_pause = state.cursor.load(Ordering::Acquire);
        assert_eq!(cursor_before_pause, 4);
        state.paused.store(true, Ordering::Release);
        let chunk = next_chunk_frames(&state, &pcm, 4);
        assert_eq!(chunk, vec![0.0, 0.0, 0.0, 0.0]);
        assert_eq!(state.cursor.load(Ordering::Acquire), cursor_before_pause);
        state.paused.store(false, Ordering::Release);
        let chunk = next_chunk_frames(&state, &pcm, 2);
        assert_eq!(chunk, vec![0.5, 0.5]);
        assert_eq!(state.cursor.load(Ordering::Acquire), 6);
    }

    #[test]
    fn seek_via_cursor_store_clamps_to_total() {
        let pcm: Vec<f32> = (0..16).map(|i| i as f32).collect();
        let state = make_state(1, pcm.len());
        state.cursor.store(10, Ordering::Release);
        let chunk = next_chunk_frames(&state, &pcm, 4);
        assert_eq!(chunk, vec![10.0, 11.0, 12.0, 13.0]);
        assert_eq!(state.cursor.load(Ordering::Acquire), 14);
    }

    #[test]
    fn next_chunk_stereo_interleaved() {
        let pcm: Vec<f32> = vec![0.1_f32, -0.1, 0.2, -0.2, 0.3, -0.3];
        let state = make_state(2, pcm.len());
        let chunk = next_chunk_frames(&state, &pcm, 5);
        assert_eq!(
            chunk,
            vec![0.1, -0.1, 0.2, -0.2, 0.3, -0.3, 0.0, 0.0, 0.0, 0.0]
        );
    }

    #[test]
    fn fill_device_frames_stereo_to_stereo() {
        let chunk = vec![0.5_f32, -0.5, 0.25, -0.25];
        let mut out = vec![0.0_f32; 4];
        fill_device_frames_f32(2, 2, 1.0, &chunk, &mut out);
        assert_eq!(out, vec![0.5, -0.5, 0.25, -0.25]);
    }

    #[test]
    fn fill_device_frames_stereo_to_mono_takes_left_only() {
        let chunk = vec![0.5_f32, -0.5, 0.25, -0.25];
        let mut out = vec![0.0_f32; 2];
        fill_device_frames_f32(2, 1, 1.0, &chunk, &mut out);
        assert_eq!(out, vec![0.5, 0.25]);
    }

    #[test]
    fn fill_device_frames_applies_gain_per_sample() {
        let chunk = vec![0.5_f32, -0.5, 1.0, -1.0];
        let mut out = vec![0.0_f32; 4];
        fill_device_frames_f32(2, 2, 0.5, &chunk, &mut out);
        assert_eq!(out, vec![0.25, -0.25, 0.5, -0.5]);
    }

    #[test]
    fn resample_passthrough_same_rate() {
        let pcm: Vec<f32> = vec![0.1, 0.2, 0.3];
        let out = resample_mono_f32(&pcm, 48000, 48000)
            .expect("same-rate resample must succeed (passthrough)");
        assert_eq!(out, pcm);
    }

    #[test]
    fn resample_24k_to_44k_does_not_panic() {
        let pcm: Vec<f32> = (0..4800).map(|i| (i as f32 * 0.01).sin()).collect();
        let out = resample_mono_f32(&pcm, 24_000, 44_100)
            .expect("24k→44.1k resample должен работать без паник");
        let expected = (pcm.len() as f64 * 44_100.0 / 24_000.0) as usize;
        let tol = 1024;
        assert!(
            (out.len() as i64 - expected as i64).unsigned_abs() <= tol as u64,
            "выход {} сильно отличается от ожидаемого {}",
            out.len(),
            expected,
        );
    }

    // ── Growing-плеер ────────────────────────────────────────────────────

    fn growing_writer(src: u32, native: u32, ch: u16) -> (GrowingWriter, Arc<PlayerState>) {
        let state = Arc::new(PlayerState::new_pending());
        state.audio_channels.store(ch, Ordering::Release);
        state.sample_rate.store(native, Ordering::Release);
        let buf = Arc::new(GrowingPcm {
            data: Mutex::new(Vec::new()),
            complete: AtomicBool::new(false),
        });
        let w = GrowingWriter {
            state: state.clone(),
            buf,
            src_rate: src,
            native_rate: native,
            target_channels: ch,
            phase: 0.0,
            prev: None,
        };
        (w, state)
    }

    #[test]
    fn growing_same_rate_passthrough_stereo() {
        let (mut w, state) = growing_writer(48_000, 48_000, 2);
        w.push(&[0.1, -0.1, 0.2, -0.2]);
        assert_eq!(state.total(), 4);
        let data = w.buf.data.lock().unwrap();
        assert_eq!(*data, vec![0.1, -0.1, 0.2, -0.2]);
    }

    #[test]
    fn growing_same_rate_downmix_mono() {
        let (mut w, state) = growing_writer(48_000, 48_000, 1);
        w.push(&[1.0, 0.0, 0.0, 1.0]);
        assert_eq!(state.total(), 2);
        let data = w.buf.data.lock().unwrap();
        assert_eq!(*data, vec![0.5, 0.5]);
    }

    #[test]
    fn growing_resample_ratio_holds_across_chunks() {
        // 44.1k → 48k, много мелких чанков: суммарный выход ≈ вход×ratio,
        // независимо от нарезки (непрерывная фаза на стыках).
        let (mut w, state) = growing_writer(44_100, 48_000, 2);
        let mut src_frames = 0usize;
        for n in [7usize, 100, 3, 512, 1, 64] {
            let chunk: Vec<f32> = (0..n * 2).map(|i| (i as f32 * 0.05).sin()).collect();
            src_frames += n;
            w.push(&chunk);
        }
        let out_frames = state.total() / 2;
        let expected = (src_frames as f64 * 48_000.0 / 44_100.0) as usize;
        assert!(
            (out_frames as i64 - expected as i64).abs() <= 3,
            "выход {out_frames} фреймов, ожидалось ≈{expected}"
        );
    }

    #[test]
    fn growing_resample_is_continuous_on_chunk_borders() {
        // Линейно растущий сигнал: после ресемплинга он обязан остаться
        // монотонным — щелчок на стыке чанков дал бы скачок назад.
        let (mut w, _state) = growing_writer(44_100, 48_000, 1);
        let total = 1000usize;
        let src: Vec<f32> = (0..total * 2)
            .map(|i| (i / 2) as f32 / total as f32)
            .collect();
        for chunk in src.chunks(2 * 37) {
            w.push(chunk);
        }
        let data = w.buf.data.lock().unwrap();
        for pair in data.windows(2) {
            assert!(
                pair[1] >= pair[0] - 1e-4,
                "немонотонность на ресемпле: {} → {}",
                pair[0],
                pair[1]
            );
        }
    }

    #[test]
    fn growing_chunk_buffers_at_end_until_finish() {
        let (mut w, state) = growing_writer(48_000, 48_000, 1);
        w.push(&[0.5, 0.5, 0.5, 0.5]); // 2 моно-сэмпла
                                       // Читаем больше, чем есть: доступное + тишина, курсор — на конец буфера.
        let chunk = next_chunk_growing(&state, &w.buf, 4);
        assert_eq!(chunk, vec![0.5, 0.5, 0.0, 0.0]);
        assert_eq!(state.cursor.load(Ordering::Acquire), 2);
        // Буфер дочитан, finish не вызван → тишина, курсор стоит (буферизация).
        let chunk = next_chunk_growing(&state, &w.buf, 4);
        assert_eq!(chunk, vec![0.0; 4]);
        assert_eq!(state.cursor.load(Ordering::Acquire), 2);
        // Дописали — чтение продолжается с того же места.
        w.push(&[0.25, 0.25]);
        let chunk = next_chunk_growing(&state, &w.buf, 1);
        assert_eq!(chunk, vec![0.25]);
    }

    #[test]
    fn growing_seek_within_written_data() {
        let (mut w, state) = growing_writer(48_000, 48_000, 2);
        let chunk: Vec<f32> = vec![0.1; 48_000 * 2]; // 1 секунда стерео
        w.push(&chunk);
        state.ready.store(true, Ordering::Release);
        // seek внутри записанного — работает (в отличие от start_streaming).
        let player_like = state.clone();
        let sr = player_like.sample_rate.load(Ordering::Acquire) as f64;
        let target_frames = (0.5 * sr).round() as usize;
        // повторяем формулу seek_seconds
        let target = (target_frames * 2).min(player_like.total());
        player_like.cursor.store(target, Ordering::Release);
        assert_eq!(state.cursor.load(Ordering::Acquire), 48_000);
    }
}
