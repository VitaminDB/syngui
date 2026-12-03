//! Запись видео слинкованным ffmpeg: кадры RGBA → H.264 (libx264, иначе
//! аппаратный/встроенный H.264, иначе MPEG-4) в контейнер по расширению файла
//! (`.mkv`, `.mp4`, `.mov`). Без внешней утилиты `ffmpeg`.
//!
//! ```ignore
//! let mut enc = VideoEncoder::create("out.mkv", 960, 540, 15.0, &EncodeOptions::default())?;
//! for f in frames { enc.push_rgba(&f)?; }
//! enc.finish()?;
//! ```

use ffmpeg_next as ff;
use ff::format::Pixel;

use super::VideoError;

/// Настройки кодирования.
#[derive(Clone, Debug)]
pub struct EncodeOptions {
    /// Качество x264 (CRF): меньше — лучше; 18 — визуально без потерь.
    pub crf: u8,
    /// Скорость/сжатие x264: ultrafast … veryslow.
    pub preset: String,
}

impl Default for EncodeOptions {
    fn default() -> Self {
        Self { crf: 18, preset: "medium".into() }
    }
}

/// Кодировщик видеофайла из кадров RGBA одного размера.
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
    /// Имя выбранного кодека (для журнала и проверок).
    pub codec_name: String,
}

fn err(what: &str, e: impl std::fmt::Display) -> VideoError {
    VideoError::DecoderInit(format!("кодирование: {what}: {e}"))
}

impl VideoEncoder {
    /// Создать файл `path` (`w×h`, чётные размеры; частота `fps`).
    pub fn create(path: &str, width: u32, height: u32, fps: f64, opts: &EncodeOptions) -> Result<Self, VideoError> {
        ff::init().map_err(|e| err("init", e))?;
        let (w, h) = (width & !1, height & !1);
        if w < 2 || h < 2 {
            return Err(err("размер", format!("{width}×{height}")));
        }
        let mut octx = ff::format::output(&path).map_err(|e| err(path, e))?;
        let global_header = octx.format().flags().contains(ff::format::Flags::GLOBAL_HEADER);
        let codec = ["libx264", "h264_mediacodec", "h264_vaapi", "h264_nvenc"]
            .iter()
            .find_map(|n| ff::encoder::find_by_name(n))
            .or_else(|| ff::encoder::find(ff::codec::Id::H264))
            .or_else(|| ff::encoder::find(ff::codec::Id::MPEG4))
            .ok_or_else(|| err("кодек", "нет кодировщика H.264/MPEG-4 в сборке ffmpeg"))?;
        let codec_name = codec.name().to_string();
        let mut ost = octx.add_stream(codec).map_err(|e| err("поток", e))?;
        let mut enc = ff::codec::context::Context::new_with_codec(codec).encoder().video().map_err(|e| err("кодировщик", e))?;
        let fr = ff::Rational::new((fps.max(1.0) * 1000.0).round() as i32, 1000);
        let tb = fr.invert();
        enc.set_width(w);
        enc.set_height(h);
        enc.set_format(Pixel::YUV420P);
        enc.set_frame_rate(Some(fr));
        enc.set_time_base(tb);
        if global_header {
            enc.set_flags(ff::codec::Flags::GLOBAL_HEADER);
        }
        let mut dict = ff::Dictionary::new();
        if codec_name == "libx264" {
            dict.set("crf", &opts.crf.to_string());
            dict.set("preset", &opts.preset);
        }
        let enc = enc.open_with(dict).map_err(|e| err(&codec_name, e))?;
        ost.set_parameters(&enc);
        ost.set_time_base(tb);
        // точная частота в заголовке (mkv DefaultDuration, mp4) — иначе её угадывают по меткам
        ost.set_rate(fr);
        ost.set_avg_frame_rate(fr);
        octx.write_header().map_err(|e| err("заголовок", e))?;
        let ost_tb = octx.stream(0).map(|s| s.time_base()).unwrap_or(tb);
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
            codec_name,
        })
    }

    /// Размер кадра файла (чётный).
    pub fn size(&self) -> (u32, u32) {
        (self.width, self.height)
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
}
