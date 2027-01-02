//! Media pipeline: turns the BDAV MPEG-TS stream from libbluray into
//! audio output and presentable video frames, kept in sync.
//!
//! ```text
//!  engine     ──chunks──▶ demux ──video packets──▶ video decode ──frames──▶ presenter ──▶ on_frame
//!  (push blocks           (FFmpeg)                                           ▲ waits for audio clock
//!   when full)                  └──audio packets──▶ audio decode ──PCM──▶ device (cpal)
//! ```
//!
//! The audio device's playback position is the master clock; without audio
//! the wall clock is used. Backpressure at every stage paces disc reading.
//!
//! A flush (seek / playlist change) bumps a generation counter: queued stale
//! data and frames are discarded, the FFmpeg input sees EOF, and decoding
//! restarts with a fresh demuxer for the new segment.

pub mod accuraterip;
mod audio;
mod audio_decode;
pub mod cd;
mod clock;
mod control;
mod decode;
mod deint;
mod dovi;
mod equaliser;
mod file;
mod frame;
mod hdr;
mod hw;
mod input;
pub mod intro;
mod music;
mod rate;
mod secondary;
mod sink;
mod subtitle;
mod thumbnail;
mod video;

pub use audio::{AudioDevice, audio_devices};
pub use control::{MAX_AUDIO_DELAY_MS, Upscaling, VideoControl};
pub use equaliser::{EQ_BANDS, EQ_MAX_GAIN, EqGains, set_equaliser};
pub use frame::VideoFrame;
pub use hdr::{GamutMapping, HdrProcessing, ToneMapper, ToneMapping};
pub use music::{MusicPlayer, SongId, waveform};
pub use rate::{MAX_SPEED, MIN_SPEED};
pub use sink::FfmpegSink;
pub use subtitle::{CueContent, SubtitleBitmap, SubtitleCue, SubtitleEvent};
pub use thumbnail::{FileThumbnails, thumbnail};

/// Versions of the FFmpeg libraries loaded at runtime: `(library, version)`.
pub fn ffmpeg_versions() -> Vec<(&'static str, String)> {
    use ffmpeg_next as ffmpeg;
    let v = |n: u32| format!("{}.{}.{}", n >> 16, (n >> 8) & 0xff, n & 0xff);
    vec![
        ("libavcodec", v(ffmpeg::codec::version())),
        ("libavformat", v(ffmpeg::format::version())),
        ("libavutil", v(ffmpeg::util::version())),
        ("libswscale", v(ffmpeg::software::scaling::version())),
        ("libswresample", v(ffmpeg::software::resampling::version())),
        ("libavdevice", v(ffmpeg::device::version())),
    ]
}

#[cfg(test)]
mod device_tests {
    /// Lists this machine's outputs: `cargo test -p bloom-media lists_devices -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn lists_devices() {
        for d in crate::audio_devices() {
            println!("{:?}", d);
        }
    }
}
