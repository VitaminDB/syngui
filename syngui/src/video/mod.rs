#[cfg(target_os = "android")]
pub mod android;
pub mod audio_file;
pub mod decoder;
pub mod encoder;
pub mod error;
pub mod frame_reader;
pub mod hwaccel;
pub mod player;
pub mod resampler;
pub mod scaler;
pub mod stream;
pub mod subtitle;
pub mod thumbnail;
pub mod tonemap;
#[cfg(target_os = "linux")]
pub mod v4l2;

pub use audio_file::{decode_audio, decode_audio_segment, probe_audio, AudioFilePlayer, AudioTrackMeta};
pub use decoder::{
    codec_display_name, probe, AudioStreamInfo, DecodeInfo, FrameFilter, VideoDecoder, VideoFrame,
    VideoMeta,
};
pub use encoder::{AudioOptions, EncodeOptions, VideoEncoder};
pub use error::VideoError;
pub use frame_reader::{FrameReader, RgbaFrame};
pub use hwaccel::HwAccel;
pub use player::VideoPlayer;
pub use stream::VideoStream;
pub use subtitle::{SubtitleSource, SubtitleStore, SubtitleStyle, SubtitleTrackInfo};
pub use thumbnail::{thumbnail, Thumbnail};

/// Уровень подробности логов libav* (уходят в stderr / logcat как
/// `RustStdoutStderr`). По умолчанию FFmpeg пишет `Info`; для разбора
/// сетевых и TLS-проблем полезен `Verbose`/`Debug`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FfmpegLogLevel {
    Quiet,
    Error,
    Warning,
    Info,
    Verbose,
    Debug,
}

/// Задать уровень логов FFmpeg для всего процесса.
pub fn set_ffmpeg_log_level(level: FfmpegLogLevel) {
    use ffmpeg_next::log::{set_level, Level};
    set_level(match level {
        FfmpegLogLevel::Quiet => Level::Quiet,
        FfmpegLogLevel::Error => Level::Error,
        FfmpegLogLevel::Warning => Level::Warning,
        FfmpegLogLevel::Info => Level::Info,
        FfmpegLogLevel::Verbose => Level::Verbose,
        FfmpegLogLevel::Debug => Level::Debug,
    });
}
