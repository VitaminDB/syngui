//! Проигрыватель аудиофайлов на ffmpeg: любой формат, который знает libavformat/libavcodec (MP3, FLAC, Ogg
//! Vorbis/Opus, AAC/M4A, WAV, WMA, APE, …), потоком — без загрузки трека в память, в стерео.
//!
//! Декодер работает в своём потоке: демуксер → кодек → swresample (f32 interleaved, стерео, 48 кГц) → канал →
//! [`AudioPlayer::start_streaming_channels`]. Перемотка перезапускает поток декодера с нужной позиции (старый
//! вывод останавливается сразу, без хвоста буфера). Пауза и громкость — на выводе.
//!
//! [`probe_audio`] читает теги (название, исполнитель, альбом), длительность и обложку (вложенная картинка —
//! байты JPEG/PNG как есть) без воспроизведения.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::Arc;
use std::thread;

use ffmpeg_next::ffi;
use ffmpeg_next::format::sample::{Sample, Type};
use ffmpeg_next::media::Type as MediaType;
use ffmpeg_next::software::resampling::Context as ResampleCtx;
use ffmpeg_next::{frame, ChannelLayout};

use super::error::VideoError;
use crate::audio::AudioPlayer;

const OUT_RATE: u32 = 48_000;
const AV_TIME_BASE: f64 = 1_000_000.0;

/// Сведения о треке.
#[derive(Clone, Debug, Default)]
pub struct AudioTrackMeta {
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album: Option<String>,
    /// Номер дорожки на альбоме («3» или «3/12» — как в теге).
    pub track: Option<String>,
    pub duration_sec: f64,
    /// Обложка — содержимое вложенной картинки (обычно JPEG или PNG).
    pub cover: Option<Vec<u8>>,
}

fn tag(ictx: &ffmpeg_next::format::context::Input, keys: &[&str]) -> Option<String> {
    let find = |d: ffmpeg_next::DictionaryRef| {
        for (k, v) in d.iter() {
            if keys.iter().any(|w| k.eq_ignore_ascii_case(w)) && !v.trim().is_empty() {
                return Some(v.trim().to_string());
            }
        }
        None
    };
    // теги контейнера, иначе — аудиопотока (Ogg/Opus хранят их в потоке)
    find(ictx.metadata()).or_else(|| {
        ictx.streams()
            .best(MediaType::Audio)
            .and_then(|s| find(s.metadata()))
    })
}

fn read_meta(ictx: &ffmpeg_next::format::context::Input) -> AudioTrackMeta {
    let duration_sec = if ictx.duration() > 0 {
        ictx.duration() as f64 / AV_TIME_BASE
    } else {
        0.0
    };
    let mut cover = None;
    for s in ictx.streams() {
        // SAFETY: поток жив вместе с ictx; attached_pic — пакет внутри AVStream
        unsafe {
            let st = s.as_ptr();
            if (*st).disposition & ffi::AV_DISPOSITION_ATTACHED_PIC as i32 != 0 {
                let pkt = &(*st).attached_pic;
                if !pkt.data.is_null() && pkt.size > 0 {
                    cover = Some(std::slice::from_raw_parts(pkt.data, pkt.size as usize).to_vec());
                    break;
                }
            }
        }
    }
    AudioTrackMeta {
        title: tag(ictx, &["title"]),
        artist: tag(ictx, &["artist", "album_artist", "performer"]),
        album: tag(ictx, &["album"]),
        track: tag(ictx, &["track", "tracknumber"]),
        duration_sec,
        cover,
    }
}

pub fn probe_audio(path: &str) -> Result<AudioTrackMeta, VideoError> {
    ffmpeg_next::init().ok();
    let ictx = ffmpeg_next::format::input(&path.to_string())
        .map_err(|e| VideoError::Open(format!("{path}: {e}")))?;
    if ictx.streams().best(MediaType::Audio).is_none() {
        return Err(VideoError::Other(format!("{path}: нет аудиопотока")));
    }
    Ok(read_meta(&ictx))
}

pub fn decode_audio_segment(
    path: &str,
    start_sec: f64,
    duration_sec: f64,
    sample_rate: u32,
) -> Result<Vec<f32>, VideoError> {
    decode_audio(path, start_sec, Some(duration_sec), sample_rate, 2)
}

/// Звук файла: f32 с чередованием `channels` каналов (1 — моно, 2 — стерео) на
/// частоте `sample_rate`, с `start_sec`; `duration_sec = None` — до конца файла.
pub fn decode_audio(
    path: &str,
    start_sec: f64,
    duration_sec: Option<f64>,
    sample_rate: u32,
    channels: u16,
) -> Result<Vec<f32>, VideoError> {
    ffmpeg_next::init().ok();
    let ch = channels.clamp(1, 2) as usize;
    let out_layout = if ch == 1 { ChannelLayout::MONO } else { ChannelLayout::STEREO };
    let target_frames = match duration_sec {
        Some(d) => ((d.max(0.0)) * sample_rate as f64).round() as usize,
        None => usize::MAX / 4,
    };
    if target_frames == 0 || sample_rate == 0 {
        return Ok(Vec::new());
    }
    let mut ictx = ffmpeg_next::format::input(&path.to_string())
        .map_err(|e| VideoError::Open(format!("{path}: {e}")))?;
    let stream = ictx
        .streams()
        .best(MediaType::Audio)
        .ok_or_else(|| VideoError::Other(format!("{path}: нет аудиопотока")))?;
    let idx = stream.index();
    let tb = stream.time_base();
    let tb_sec = tb.numerator() as f64 / tb.denominator().max(1) as f64;
    let mut dec = ffmpeg_next::codec::context::Context::from_parameters(stream.parameters())
        .map_err(|e| VideoError::DecoderInit(format!("audio params: {e}")))?
        .decoder()
        .audio()
        .map_err(|e| VideoError::DecoderInit(format!("audio decoder: {e}")))?;
    if start_sec > 0.0 {
        let ts = (start_sec * AV_TIME_BASE) as i64;
        let _ = ictx.seek(ts, ..ts);
    }
    let mut swr: Option<ResampleCtx> = None;
    let mut decoded = frame::Audio::empty();
    let mut skip_until = if start_sec > 0.0 {
        Some(start_sec)
    } else {
        None
    };
    let mut pcm: Vec<f32> = Vec::with_capacity(if duration_sec.is_some() { target_frames * ch } else { 0 });
    let max_samples = target_frames * ch;
    let mut push_frame = |swr: &mut Option<ResampleCtx>,
                          f: &mut frame::Audio,
                          skip: &mut Option<f64>|
     -> bool {
        if f.channel_layout().is_empty() {
            f.set_channel_layout(ChannelLayout::default(f.channels() as i32));
        }
        let f = &*f;
        if swr.is_none() {
            match ResampleCtx::get(
                f.format(),
                f.channel_layout(),
                f.rate(),
                Sample::F32(Type::Packed),
                out_layout,
                sample_rate,
            ) {
                Ok(c) => *swr = Some(c),
                Err(_) => return false,
            }
        }
        let ctx = swr.as_mut().unwrap();
        let cap = unsafe { ffi::swr_get_out_samples(ctx.as_mut_ptr(), f.samples() as i32) }
            .max(f.samples() as i32)
            .max(1);
        let mut out = frame::Audio::new(
            Sample::F32(Type::Packed),
            cap as usize,
            out_layout,
        );
        if ctx.run(f, &mut out).is_err() || out.samples() == 0 {
            return true;
        }
        let n = out.samples() * ch;
        let mut data: &[f32] =
            unsafe { std::slice::from_raw_parts(out.data(0).as_ptr() as *const f32, n) };
        if let Some(target) = *skip {
            let pts = f.pts().map(|p| p as f64 * tb_sec);
            match pts {
                Some(t) if t + f.samples() as f64 / f.rate().max(1) as f64 <= target => {
                    return true;
                }
                Some(t) if t < target => {
                    let drop_frames =
                        (((target - t) * sample_rate as f64) as usize).min(n / ch);
                    data = &data[drop_frames * ch..];
                }
                _ => {}
            }
            *skip = None;
        }
        let rem = max_samples.saturating_sub(pcm.len());
        if rem == 0 {
            return false;
        }
        let take = data.len().min(rem);
        pcm.extend_from_slice(&data[..take]);
        pcm.len() < max_samples
    };
    let mut packet = ffmpeg_next::Packet::empty();
    loop {
        match packet.read(&mut ictx) {
            Ok(()) => {
                if packet.stream() != idx {
                    continue;
                }
                if dec.send_packet(&packet).is_err() {
                    continue;
                }
                while dec.receive_frame(&mut decoded).is_ok() {
                    if !push_frame(&mut swr, &mut decoded, &mut skip_until) {
                        return Ok(pcm);
                    }
                }
            }
            Err(ffmpeg_next::Error::Eof) => break,
            Err(ffmpeg_next::Error::Other { errno }) if errno == 11 => continue,
            Err(_) => break,
        }
    }
    let _ = dec.send_eof();
    while dec.receive_frame(&mut decoded).is_ok() {
        if !push_frame(&mut swr, &mut decoded, &mut skip_until) {
            break;
        }
    }
    Ok(pcm)
}

/// Поток декодера: файл с позиции `start_sec` → стерео-чанки в `tx`, пока жив приёмник и не поднят `stop`.
fn decode_thread(
    path: String,
    start_sec: f64,
    tx: mpsc::SyncSender<Vec<f32>>,
    stop: Arc<AtomicBool>,
) -> Result<(), VideoError> {
    let mut ictx =
        ffmpeg_next::format::input(&path).map_err(|e| VideoError::Open(format!("{path}: {e}")))?;
    let stream = ictx
        .streams()
        .best(MediaType::Audio)
        .ok_or_else(|| VideoError::Other("нет аудиопотока".into()))?;
    let idx = stream.index();
    let tb = stream.time_base();
    let tb_sec = tb.numerator() as f64 / tb.denominator().max(1) as f64;
    let mut dec = ffmpeg_next::codec::context::Context::from_parameters(stream.parameters())
        .map_err(|e| VideoError::DecoderInit(format!("audio params: {e}")))?
        .decoder()
        .audio()
        .map_err(|e| VideoError::DecoderInit(format!("audio decoder: {e}")))?;
    if start_sec > 0.0 {
        let ts = (start_sec * AV_TIME_BASE) as i64;
        ictx.seek(ts, ..ts)
            .map_err(|e| VideoError::Seek(format!("{start_sec:.2} с: {e}")))?;
    }
    let mut swr: Option<ResampleCtx> = None;
    let mut decoded = frame::Audio::empty();
    // после перемотки на ключевой пакет — отбросить сэмплы раньше цели (точная позиция)
    let mut skip_until = if start_sec > 0.0 {
        Some(start_sec)
    } else {
        None
    };
    let send =
        |swr: &mut Option<ResampleCtx>, f: &mut frame::Audio, skip: &mut Option<f64>| -> bool {
            if f.channel_layout().is_empty() {
                f.set_channel_layout(ChannelLayout::default(f.channels() as i32));
            }
            let f = &*f;
            if swr.is_none() {
                match ResampleCtx::get(
                    f.format(),
                    f.channel_layout(),
                    f.rate(),
                    Sample::F32(Type::Packed),
                    ChannelLayout::STEREO,
                    OUT_RATE,
                ) {
                    Ok(c) => *swr = Some(c),
                    Err(e) => {
                        log::warn!("audio: swr init: {e}");
                        return false;
                    }
                }
            }
            let ctx = swr.as_mut().unwrap();
            // SAFETY: контекст инициализирован, функция только считает
            let cap = unsafe { ffi::swr_get_out_samples(ctx.as_mut_ptr(), f.samples() as i32) }
                .max(f.samples() as i32)
                .max(1);
            let mut out = frame::Audio::new(
                Sample::F32(Type::Packed),
                cap as usize,
                ChannelLayout::STEREO,
            );
            if ctx.run(f, &mut out).is_err() || out.samples() == 0 {
                return true;
            }
            let n = out.samples() * 2;
            // SAFETY: packed f32 стерео — плоскость 0 длиной samples*2
            let data: &[f32] =
                unsafe { std::slice::from_raw_parts(out.data(0).as_ptr() as *const f32, n) };
            let mut data = data;
            if let Some(target) = *skip {
                let pts = f.pts().map(|p| p as f64 * tb_sec);
                match pts {
                    Some(t) if t + f.samples() as f64 / f.rate().max(1) as f64 <= target => {
                        return true
                    }
                    Some(t) if t < target => {
                        let drop_frames = (((target - t) * OUT_RATE as f64) as usize).min(n / 2);
                        data = &data[drop_frames * 2..];
                    }
                    _ => {}
                }
                *skip = None;
            }
            !data.is_empty() && tx.send(data.to_vec()).is_ok() || data.is_empty()
        };
    let mut packet = ffmpeg_next::Packet::empty();
    loop {
        if stop.load(Ordering::Acquire) {
            return Ok(());
        }
        match packet.read(&mut ictx) {
            Ok(()) => {
                if packet.stream() != idx {
                    continue;
                }
                if dec.send_packet(&packet).is_err() {
                    continue;
                }
                while dec.receive_frame(&mut decoded).is_ok() {
                    if !send(&mut swr, &mut decoded, &mut skip_until) {
                        return Ok(());
                    }
                }
            }
            Err(ffmpeg_next::Error::Eof) => break,
            Err(ffmpeg_next::Error::Other { errno: libc_eagain }) if libc_eagain == 11 => continue,
            Err(e) => {
                log::warn!("audio: read: {e}");
                break;
            }
        }
    }
    let _ = dec.send_eof();
    while dec.receive_frame(&mut decoded).is_ok() {
        if !send(&mut swr, &mut decoded, &mut skip_until) {
            return Ok(());
        }
    }
    Ok(())
}

/// Проигрыватель аудиофайла: пауза, перемотка, громкость, позиция, конец трека.
pub struct AudioFilePlayer {
    path: String,
    meta: AudioTrackMeta,
    audio: Option<AudioPlayer>,
    stop: Arc<AtomicBool>,
    /// Позиция начала текущего запуска декодера (после перемотки).
    offset_sec: f64,
    paused: bool,
    volume: f32,
}

impl AudioFilePlayer {
    /// Открыть и сразу начать играть.
    pub fn open(path: &str) -> Result<Self, VideoError> {
        let meta = probe_audio(path)?;
        let mut p = Self {
            path: path.to_string(),
            meta,
            audio: None,
            stop: Arc::new(AtomicBool::new(false)),
            offset_sec: 0.0,
            paused: false,
            volume: 1.0,
        };
        p.start(0.0)?;
        Ok(p)
    }

    fn start(&mut self, at: f64) -> Result<(), VideoError> {
        self.stop.store(true, Ordering::Release);
        if let Some(a) = self.audio.take() {
            a.stop();
        }
        let stop = Arc::new(AtomicBool::new(false));
        self.stop = stop.clone();
        let (tx, rx) = mpsc::sync_channel::<Vec<f32>>(16);
        let path = self.path.clone();
        thread::Builder::new()
            .name("syngui-audio-file".into())
            .spawn(move || {
                if let Err(e) = decode_thread(path, at, tx, stop) {
                    log::warn!("audio: {e}");
                }
            })
            .map_err(|e| VideoError::Other(format!("spawn decoder: {e}")))?;
        let a = AudioPlayer::start_streaming_channels(rx, OUT_RATE, 2)?;
        a.set_volume(self.volume);
        if self.paused {
            a.pause();
        }
        self.audio = Some(a);
        self.offset_sec = at;
        Ok(())
    }

    pub fn path(&self) -> &str {
        &self.path
    }

    pub fn meta(&self) -> &AudioTrackMeta {
        &self.meta
    }

    pub fn duration_sec(&self) -> f64 {
        self.meta.duration_sec
    }

    pub fn position_sec(&self) -> f64 {
        let p = self.offset_sec
            + self
                .audio
                .as_ref()
                .map(|a| a.position_seconds())
                .unwrap_or(0.0);
        if self.meta.duration_sec > 0.0 {
            p.min(self.meta.duration_sec)
        } else {
            p
        }
    }

    pub fn is_paused(&self) -> bool {
        self.paused
    }

    pub fn play(&mut self) {
        self.paused = false;
        if let Some(a) = &self.audio {
            a.resume();
        }
    }

    pub fn pause(&mut self) {
        self.paused = true;
        if let Some(a) = &self.audio {
            a.pause();
        }
    }

    /// Перемотка: декодер перезапускается с позиции `sec`.
    pub fn seek(&mut self, sec: f64) -> Result<(), VideoError> {
        let max = if self.meta.duration_sec > 0.0 {
            self.meta.duration_sec
        } else {
            f64::MAX
        };
        self.start(sec.clamp(0.0, max))
    }

    pub fn set_volume(&mut self, v: f32) {
        self.volume = v.clamp(0.0, 2.0);
        if let Some(a) = &self.audio {
            a.set_volume(self.volume);
        }
    }

    pub fn volume(&self) -> f32 {
        self.volume
    }

    /// Трек доигран (источник закрыт и всё отдано устройству).
    pub fn is_ended(&self) -> bool {
        self.audio.as_ref().is_none_or(|a| a.is_done())
    }

    /// Ошибка устройства вывода, если была.
    pub fn error(&self) -> Option<String> {
        self.audio.as_ref().and_then(|a| a.error())
    }
}

impl Drop for AudioFilePlayer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(a) = self.audio.take() {
            a.stop();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decoded_seconds(path: &str, start: f64) -> Result<f64, VideoError> {
        let (tx, rx) = mpsc::sync_channel::<Vec<f32>>(16);
        let p = path.to_string();
        let h =
            thread::spawn(move || decode_thread(p, start, tx, Arc::new(AtomicBool::new(false))));
        let n: usize = rx.iter().map(|c| c.len()).sum();
        h.join().unwrap()?;
        Ok(n as f64 / 2.0 / OUT_RATE as f64)
    }

    #[test]
    fn decodes_common_formats() {
        if std::process::Command::new("ffmpeg")
            .arg("-version")
            .output()
            .is_err()
        {
            return;
        }
        ffmpeg_next::init().ok();
        let dir = std::env::temp_dir().join(format!("syngui-audio-fmt-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let cases: &[(&str, &[&str])] = &[
            ("s16.wav", &["-ac", "2", "-ar", "44100"]),
            ("mono22.wav", &["-ac", "1", "-ar", "22050"]),
            ("u8.wav", &["-ac", "1", "-ar", "8000", "-c:a", "pcm_u8"]),
            (
                "s24.wav",
                &["-ac", "2", "-ar", "96000", "-c:a", "pcm_s24le"],
            ),
            (
                "s32.wav",
                &["-ac", "2", "-ar", "48000", "-c:a", "pcm_s32le"],
            ),
            (
                "f32.wav",
                &["-ac", "2", "-ar", "48000", "-c:a", "pcm_f32le"],
            ),
            (
                "f64.wav",
                &["-ac", "2", "-ar", "48000", "-c:a", "pcm_f64le"],
            ),
            ("c51.wav", &["-ac", "6", "-ar", "48000"]),
            ("alaw.wav", &["-ac", "1", "-ar", "8000", "-c:a", "pcm_alaw"]),
            (
                "adpcm.wav",
                &["-ac", "2", "-ar", "44100", "-c:a", "adpcm_ms"],
            ),
            ("t.flac", &["-ac", "2", "-ar", "44100"]),
            ("t.mp3", &["-ac", "2", "-ar", "44100"]),
            ("t.ogg", &["-ac", "2", "-ar", "44100"]),
            ("t.opus", &["-ac", "2", "-ar", "48000"]),
            ("t.m4a", &["-ac", "2", "-ar", "44100"]),
            ("t.aiff", &["-ac", "2", "-ar", "44100"]),
            ("t.wma", &["-ac", "2", "-ar", "44100"]),
            ("t.mka", &["-ac", "2", "-ar", "44100"]),
        ];
        let mut bad = Vec::new();
        for (name, args) in cases {
            let path = dir.join(name);
            let ok = std::process::Command::new("ffmpeg")
                .args([
                    "-loglevel",
                    "error",
                    "-y",
                    "-f",
                    "lavfi",
                    "-i",
                    "sine=frequency=440:duration=3",
                ])
                .args(*args)
                .arg(&path)
                .status()
                .is_ok_and(|s| s.success());
            if !ok {
                continue;
            }
            let p = path.to_string_lossy().into_owned();
            match decoded_seconds(&p, 0.0) {
                Ok(s) if (s - 3.0).abs() < 0.15 => {}
                other => bad.push(format!("{name}: {other:?}")),
            }
            match decoded_seconds(&p, 1.0) {
                Ok(s) if (s - 2.0).abs() < 0.15 => {}
                other => bad.push(format!("{name} с 1 с: {other:?}")),
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
        assert!(bad.is_empty(), "{bad:#?}");
    }
}
