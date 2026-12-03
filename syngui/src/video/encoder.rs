//! Запись видео слинкованным ffmpeg: кадры RGBA → H.264 (libx264, иначе
//! аппаратный/встроенный H.264, иначе MPEG-4; для `.webm` — VP9) в контейнер
//! по расширению файла (`.mkv`, `.mp4`, `.mov`, `.webm`), по желанию со
//! звуковой дорожкой (AAC; в `.webm` — Opus/Vorbis). Без внешней утилиты `ffmpeg`.
//!
//! ```ignore
//! let mut enc = VideoEncoder::create("out.mkv", 960, 540, 15.0, &EncodeOptions::default())?;
//! for f in frames { enc.push_rgba(&f)?; }
//! enc.finish()?;
//! ```

use ffmpeg_next as ff;
use ff::format::Pixel;

use super::VideoError;

/// Звуковая дорожка файла.
#[derive(Clone, Debug)]
pub struct AudioOptions {
    pub sample_rate: u32,
    /// 1 — моно, 2 — стерео.
    pub channels: u16,
    /// Битрейт, бит/с.
    pub bitrate: usize,
}

impl Default for AudioOptions {
    fn default() -> Self {
        Self { sample_rate: 48000, channels: 2, bitrate: 192_000 }
    }
}

/// Настройки кодирования.
#[derive(Clone, Debug)]
pub struct EncodeOptions {
    /// Качество (CRF у x264/VP9, CQ у NVENC): меньше — лучше; 18 — визуально без потерь.
    pub crf: u8,
    /// Скорость/сжатие x264: ultrafast … veryslow.
    pub preset: String,
    /// Кодеки видео в порядке предпочтения (`h264_nvenc`, `libx264`…): берётся
    /// первый, который открылся. Пусто — по умолчанию для контейнера.
    pub codecs: Vec<String>,
    /// Звуковая дорожка (`push_audio`); `None` — без звука.
    pub audio: Option<AudioOptions>,
}

impl Default for EncodeOptions {
    fn default() -> Self {
        Self { crf: 18, preset: "medium".into(), codecs: Vec::new(), audio: None }
    }
}

struct AudioOut {
    enc: ff::encoder::Audio,
    tb: ff::Rational,
    ost_tb: ff::Rational,
    stream: usize,
    channels: usize,
    frame_size: usize,
    fmt: ff::format::Sample,
    layout: ff::ChannelLayout,
    rate: u32,
    pending: Vec<f32>,
    next_pts: i64,
}

/// Кодировщик видеофайла из кадров RGBA одного размера (и звука f32).
pub struct VideoEncoder {
    octx: ff::format::context::Output,
    enc: ff::encoder::Video,
    scaler: ff::software::scaling::Context,
    src: ff::frame::Video,
    dst: ff::frame::Video,
    enc_tb: ff::Rational,
    ost_tb: ff::Rational,
    width: u32,
    height: u32,
    next_pts: i64,
    audio: Option<AudioOut>,
    /// Имя выбранного кодека видео (для журнала и проверок).
    pub codec_name: String,
    /// Имя кодека звука (пусто — без звука).
    pub audio_codec_name: String,
}

fn err(what: &str, e: impl std::fmt::Display) -> VideoError {
    VideoError::DecoderInit(format!("кодирование: {what}: {e}"))
}

fn default_codecs(ext: &str) -> Vec<&'static str> {
    if ext == "webm" {
        vec!["libvpx-vp9", "libvpx"]
    } else {
        vec!["libx264", "h264_mediacodec", "h264_nvenc"]
    }
}

fn video_dict(name: &str, opts: &EncodeOptions) -> ff::Dictionary<'static> {
    let mut d = ff::Dictionary::new();
    let crf = opts.crf.to_string();
    match name {
        "libx264" => {
            d.set("crf", &crf);
            d.set("preset", &opts.preset);
        }
        "h264_nvenc" | "hevc_nvenc" => {
            d.set("preset", "p5");
            d.set("tune", "hq");
            d.set("rc", "vbr");
            d.set("cq", &crf);
        }
        "libvpx-vp9" | "libvpx" => {
            d.set("crf", &(opts.crf as u32 + 14).min(63).to_string());
            d.set("row-mt", "1");
            d.set("deadline", "good");
            d.set("cpu-used", "2");
        }
        _ => {}
    }
    d
}

impl VideoEncoder {
    /// Создать файл `path` (`w×h`, чётные размеры; частота `fps`).
    pub fn create(path: &str, width: u32, height: u32, fps: f64, opts: &EncodeOptions) -> Result<Self, VideoError> {
        ff::init().map_err(|e| err("init", e))?;
        let (w, h) = (width & !1, height & !1);
        if w < 2 || h < 2 {
            return Err(err("размер", format!("{width}×{height}")));
        }
        let ext = std::path::Path::new(path).extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
        let mut octx = ff::format::output(&path).map_err(|e| err(path, e))?;
        let global_header = octx.format().flags().contains(ff::format::Flags::GLOBAL_HEADER);
        let fr = ff::Rational::new((fps.max(1.0) * 1000.0).round() as i32, 1000);
        let tb = fr.invert();

        // кодек видео: первый из списка, который открылся (NVENC без видеопамяти — дальше)
        let mut names: Vec<String> = opts.codecs.clone();
        if names.is_empty() {
            names = default_codecs(&ext).into_iter().map(String::from).collect();
        }
        let mut tried = Vec::new();
        let mut cands: Vec<ff::Codec> = names.iter().filter_map(|n| ff::encoder::find_by_name(n)).collect();
        if ext == "webm" {
            cands.extend(ff::encoder::find(ff::codec::Id::VP9));
            cands.extend(ff::encoder::find(ff::codec::Id::VP8));
        } else {
            cands.extend(ff::encoder::find(ff::codec::Id::H264));
            cands.extend(ff::encoder::find(ff::codec::Id::MPEG4));
        }
        let mut opened = None;
        for codec in cands {
            let mut enc = ff::codec::context::Context::new_with_codec(codec).encoder().video().map_err(|e| err("кодировщик", e))?;
            enc.set_width(w);
            enc.set_height(h);
            enc.set_format(Pixel::YUV420P);
            enc.set_frame_rate(Some(fr));
            enc.set_time_base(tb);
            if global_header {
                enc.set_flags(ff::codec::Flags::GLOBAL_HEADER);
            }
            match enc.open_with(video_dict(codec.name(), opts)) {
                Ok(e) => {
                    opened = Some((codec, e));
                    break;
                }
                Err(e) => tried.push(format!("{}: {e}", codec.name())),
            }
        }
        let (codec, enc) = opened.ok_or_else(|| err("кодек", if tried.is_empty() { "нет кодировщика видео в сборке ffmpeg".into() } else { tried.join("; ") }))?;
        let codec_name = codec.name().to_string();
        let mut ost = octx.add_stream(codec).map_err(|e| err("поток", e))?;
        ost.set_parameters(&enc);
        ost.set_time_base(tb);
        // точная частота в заголовке (mkv DefaultDuration, mp4) — иначе её угадывают по меткам
        ost.set_rate(fr);
        ost.set_avg_frame_rate(fr);

        let mut audio = None;
        let mut audio_codec_name = String::new();
        if let Some(ao) = &opts.audio {
            let names: &[&str] = if ext == "webm" { &["libopus", "libvorbis", "opus", "vorbis"] } else { &["aac", "libfdk_aac"] };
            let codec = names
                .iter()
                .find_map(|n| ff::encoder::find_by_name(n))
                .or_else(|| ff::encoder::find(if ext == "webm" { ff::codec::Id::OPUS } else { ff::codec::Id::AAC }))
                .ok_or_else(|| err("звук", "нет кодировщика звука в сборке ffmpeg"))?;
            let a = codec.audio().map_err(|e| err("звук", e))?;
            let want = [ff::format::Sample::F32(ff::format::sample::Type::Planar), ff::format::Sample::F32(ff::format::sample::Type::Packed), ff::format::Sample::I16(ff::format::sample::Type::Packed), ff::format::Sample::I16(ff::format::sample::Type::Planar)];
            let fmts: Vec<ff::format::Sample> = a.formats().map(|f| f.collect()).unwrap_or_default();
            let fmt = want.into_iter().find(|f| fmts.is_empty() || fmts.contains(f)).ok_or_else(|| err("звук", "нет подходящего формата отсчётов"))?;
            // частота: нужная, если кодек её умеет, иначе ближайшая (Opus — 48000)
            let rates: Vec<i32> = a.rates().map(|r| r.collect()).unwrap_or_default();
            let rate = if rates.is_empty() || rates.contains(&(ao.sample_rate as i32)) { ao.sample_rate } else { *rates.iter().min_by_key(|r| (**r - ao.sample_rate as i32).abs()).unwrap() as u32 };
            let channels = ao.channels.clamp(1, 2) as usize;
            let layout = if channels == 1 { ff::ChannelLayout::MONO } else { ff::ChannelLayout::STEREO };
            let mut ae = ff::codec::context::Context::new_with_codec(codec).encoder().audio().map_err(|e| err("звук", e))?;
            let atb = ff::Rational::new(1, rate as i32);
            ae.set_rate(rate as i32);
            ae.set_channel_layout(layout);
            ae.set_format(fmt);
            ae.set_bit_rate(ao.bitrate);
            ae.set_time_base(atb);
            if global_header {
                ae.set_flags(ff::codec::Flags::GLOBAL_HEADER);
            }
            let ae = ae.open_as(codec).map_err(|e| err(codec.name(), e))?;
            let frame_size = if codec.capabilities().contains(ff::codec::Capabilities::VARIABLE_FRAME_SIZE) || ae.frame_size() == 0 { 1024 } else { ae.frame_size() as usize };
            let mut ast = octx.add_stream(codec).map_err(|e| err("поток звука", e))?;
            ast.set_parameters(&ae);
            ast.set_time_base(atb);
            audio_codec_name = codec.name().to_string();
            audio = Some(AudioOut { enc: ae, tb: atb, ost_tb: atb, stream: ast.index(), channels, frame_size, fmt, layout, rate, pending: Vec::new(), next_pts: 0 });
        }

        let mut hdr = ff::Dictionary::new();
        if matches!(ext.as_str(), "mp4" | "mov" | "m4v") {
            hdr.set("movflags", "+faststart");
        }
        octx.write_header_with(hdr).map_err(|e| err("заголовок", e))?;
        let ost_tb = octx.stream(0).map(|s| s.time_base()).unwrap_or(tb);
        if let Some(a) = audio.as_mut() {
            a.ost_tb = octx.stream(a.stream).map(|s| s.time_base()).unwrap_or(a.tb);
        }
        let scaler = ff::software::scaling::Context::get(Pixel::RGBA, w, h, Pixel::YUV420P, w, h, ff::software::scaling::Flags::BILINEAR)
            .map_err(|e| err("преобразование", e))?;
        Ok(Self {
            octx,
            enc,
            scaler,
            src: ff::frame::Video::new(Pixel::RGBA, w, h),
            dst: ff::frame::Video::new(Pixel::YUV420P, w, h),
            enc_tb: tb,
            ost_tb,
            width: w,
            height: h,
            next_pts: 0,
            audio,
            codec_name,
            audio_codec_name,
        })
    }

    /// Размер кадра файла (чётный).
    pub fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    /// Частота звуковой дорожки (кодек мог взять ближайшую поддерживаемую).
    pub fn audio_rate(&self) -> Option<u32> {
        self.audio.as_ref().map(|a| a.rate)
    }

    /// Добавить кадр RGBA `src_w×src_h` (строки подряд). Кадр другого размера
    /// обрезается/дополняется чёрным до размера файла.
    pub fn push_rgba_sized(&mut self, rgba: &[u8], src_w: u32, src_h: u32) -> Result<(), VideoError> {
        let stride = self.src.stride(0);
        let data = self.src.data_mut(0);
        let row = (self.width as usize * 4).min(src_w as usize * 4);
        for y in 0..self.height as usize {
            let d = &mut data[y * stride..y * stride + self.width as usize * 4];
            if y < src_h as usize {
                let s = &rgba[y * src_w as usize * 4..][..row];
                d[..row].copy_from_slice(s);
                d[row..].fill(0);
            } else {
                d.fill(0);
            }
        }
        self.scaler.run(&self.src, &mut self.dst).map_err(|e| err("преобразование", e))?;
        self.dst.set_pts(Some(self.next_pts));
        self.next_pts += 1;
        self.enc.send_frame(&self.dst).map_err(|e| err("кадр", e))?;
        self.drain()
    }

    /// Добавить кадр RGBA размера файла.
    pub fn push_rgba(&mut self, rgba: &[u8]) -> Result<(), VideoError> {
        let (w, h) = (self.width, self.height);
        self.push_rgba_sized(rgba, w, h)
    }

    /// Добавить звук: отсчёты f32 (−1…1) с чередованием каналов, с частотой
    /// [`audio_rate`](Self::audio_rate) и числом каналов из [`AudioOptions`].
    pub fn push_audio(&mut self, interleaved: &[f32]) -> Result<(), VideoError> {
        let Some(a) = self.audio.as_mut() else {
            return Err(err("звук", "файл создан без звуковой дорожки"));
        };
        a.pending.extend_from_slice(interleaved);
        self.flush_audio(false)
    }

    fn flush_audio(&mut self, last: bool) -> Result<(), VideoError> {
        let Some(a) = self.audio.as_mut() else { return Ok(()) };
        let ch = a.channels;
        loop {
            let have = a.pending.len() / ch;
            if have == 0 || (have < a.frame_size && !last) {
                break;
            }
            let n = have.min(a.frame_size);
            let mut fr = ff::frame::Audio::new(a.fmt, a.frame_size, a.layout);
            fr.set_rate(a.rate);
            let take: Vec<f32> = a.pending.drain(..n * ch).collect();
            // хвост короче кадра — тишиной (кодек с постоянным размером кадра)
            let total = a.frame_size;
            let sample = |i: usize, c: usize| if i < n { take[i * ch + c].clamp(-1.0, 1.0) } else { 0.0 };
            match a.fmt {
                ff::format::Sample::F32(ff::format::sample::Type::Planar) => {
                    for c in 0..ch {
                        let p = fr.plane_mut::<f32>(c);
                        for i in 0..total {
                            p[i] = sample(i, c);
                        }
                    }
                }
                ff::format::Sample::F32(_) => {
                    let d = fr.data_mut(0);
                    for i in 0..total {
                        for c in 0..ch {
                            let o = (i * ch + c) * 4;
                            d[o..o + 4].copy_from_slice(&sample(i, c).to_ne_bytes());
                        }
                    }
                }
                ff::format::Sample::I16(ff::format::sample::Type::Planar) => {
                    for c in 0..ch {
                        let p = fr.plane_mut::<i16>(c);
                        for i in 0..total {
                            p[i] = (sample(i, c) * 32767.0) as i16;
                        }
                    }
                }
                _ => {
                    let d = fr.data_mut(0);
                    for i in 0..total {
                        for c in 0..ch {
                            let o = (i * ch + c) * 2;
                            d[o..o + 2].copy_from_slice(&((sample(i, c) * 32767.0) as i16).to_ne_bytes());
                        }
                    }
                }
            }
            fr.set_pts(Some(a.next_pts));
            a.next_pts += total as i64;
            a.enc.send_frame(&fr).map_err(|e| err("кадр звука", e))?;
            let mut pkt = ff::Packet::empty();
            while a.enc.receive_packet(&mut pkt).is_ok() {
                pkt.set_stream(a.stream);
                pkt.rescale_ts(a.tb, a.ost_tb);
                pkt.write_interleaved(&mut self.octx).map_err(|e| err("запись звука", e))?;
            }
        }
        Ok(())
    }

    fn drain(&mut self) -> Result<(), VideoError> {
        let mut pkt = ff::Packet::empty();
        while self.enc.receive_packet(&mut pkt).is_ok() {
            pkt.set_stream(0);
            if pkt.duration() <= 0 {
                // кадр длится один такт: иначе контейнер теряет длительность последнего кадра
                pkt.set_duration(1);
            }
            pkt.rescale_ts(self.enc_tb, self.ost_tb);
            pkt.write_interleaved(&mut self.octx).map_err(|e| err("запись", e))?;
        }
        Ok(())
    }

    /// Дописать хвост кодировщика и закрыть файл.
    pub fn finish(mut self) -> Result<(), VideoError> {
        self.enc.send_eof().map_err(|e| err("конец", e))?;
        self.drain()?;
        if self.audio.is_some() {
            self.flush_audio(true)?;
            let a = self.audio.as_mut().unwrap();
            a.enc.send_eof().map_err(|e| err("конец звука", e))?;
            let mut pkt = ff::Packet::empty();
            while a.enc.receive_packet(&mut pkt).is_ok() {
                pkt.set_stream(a.stream);
                pkt.rescale_ts(a.tb, a.ost_tb);
                pkt.write_interleaved(&mut self.octx).map_err(|e| err("запись звука", e))?;
            }
        }
        self.octx.write_trailer().map_err(|e| err("хвост файла", e))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encode_and_read_back() {
        let dir = std::env::temp_dir().join(format!("syngui-enc-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for ext in ["mkv", "mp4"] {
        let p = dir.join(format!("t.{ext}"));
        let (w, h) = (64u32, 36u32);
        let mut enc = VideoEncoder::create(&p.display().to_string(), w, h, 15.0, &EncodeOptions::default()).unwrap();
        for i in 0..30u32 {
            let v = (i * 8) as u8;
            let frame: Vec<u8> = (0..w * h).flat_map(|_| [v, 255 - v, 128, 255]).collect();
            enc.push_rgba(&frame).unwrap();
        }
        enc.finish().unwrap();
        let m = crate::video::probe(&p.display().to_string()).unwrap();
        assert_eq!((m.width, m.height), (w, h));
        assert!((m.duration_sec - 2.0).abs() < 0.02, "{ext}: длительность {}", m.duration_sec);
        assert!((m.fps_estimate - 15.0).abs() < 0.05, "{ext}: частота {}", m.fps_estimate);
        let mut r = crate::video::FrameReader::open(&p.display().to_string(), w, h).unwrap();
        let f = r.frame_at(1.9).unwrap();
        // последний кадр: R≈232, G≈23
        assert!(f.rgba[0] > 200 && f.rgba[1] < 60, "{:?}", &f.rgba[..4]);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn encode_with_audio() {
        let dir = std::env::temp_dir().join(format!("syngui-enca-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for ext in ["mp4", "webm"] {
            let p = dir.join(format!("a.{ext}")).display().to_string();
            let opts = EncodeOptions { audio: Some(AudioOptions { sample_rate: 48000, channels: 2, bitrate: 128_000 }), ..Default::default() };
            let mut enc = VideoEncoder::create(&p, 64, 36, 25.0, &opts).unwrap();
            let rate = enc.audio_rate().unwrap() as usize;
            let frame = vec![128u8; 64 * 36 * 4];
            for i in 0..50 {
                enc.push_rgba(&frame).unwrap();
                let n = rate / 25;
                let pcm: Vec<f32> = (0..n).flat_map(|k| {
                    let t = (i * n + k) as f32 / rate as f32;
                    let v = (t * 440.0 * std::f32::consts::TAU).sin() * 0.5;
                    [v, v]
                }).collect();
                enc.push_audio(&pcm).unwrap();
            }
            enc.finish().unwrap();
            let m = crate::video::probe(&p).unwrap();
            assert!(m.has_audio, "{ext}: нет звука");
            assert!((m.duration_sec - 2.0).abs() < 0.1, "{ext}: {}", m.duration_sec);
            let pcm = crate::video::decode_audio_segment(&p, 0.5, 1.0, 48000).unwrap();
            let rms = (pcm.iter().map(|x| x * x).sum::<f32>() / pcm.len() as f32).sqrt();
            assert!((rms - 0.354).abs() < 0.05, "{ext}: громкость {rms}");
            let mono = crate::video::decode_audio(&p, 0.0, None, 16000, 1).unwrap();
            assert!((mono.len() as f64 / 16000.0 - 2.0).abs() < 0.1, "{ext}: моно до конца {}", mono.len());
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
