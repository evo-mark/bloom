//! How fast, and which way, playback goes: the speed (audio time-stretched
//! by FFmpeg's `atempo`, so voices keep their pitch, and the clocks running
//! that much faster or slower) and, for files, playing backwards.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use ffmpeg::Rescale;
use ffmpeg::format::Sample;
use ffmpeg_next as ffmpeg;

/// The slowest and fastest playback goes.
pub const MIN_SPEED: f32 = 0.25;
pub const MAX_SPEED: f32 = 2.0;

const TIME_BASE: ffmpeg::Rational = ffmpeg::Rational(1, 90_000);

/// Shared between the sink (which sets it) and the pipeline's threads.
#[derive(Debug)]
pub(crate) struct Rate {
    /// The speed, as `f32` bits.
    speed: AtomicU32,
    /// The file's playing backwards (set with each file request).
    reverse: AtomicBool,
}

impl Default for Rate {
    fn default() -> Self {
        Self {
            speed: AtomicU32::new(1.0f32.to_bits()),
            reverse: AtomicBool::new(false),
        }
    }
}

impl Rate {
    pub(crate) fn speed(&self) -> f32 {
        f32::from_bits(self.speed.load(Ordering::Acquire))
    }

    pub(crate) fn set_speed(&self, speed: f32) {
        let speed = if speed.is_finite() {
            speed.clamp(MIN_SPEED, MAX_SPEED)
        } else {
            1.0
        };
        self.speed.store(speed.to_bits(), Ordering::Release);
    }

    pub(crate) fn reverse(&self) -> bool {
        self.reverse.load(Ordering::Acquire)
    }

    pub(crate) fn set_reverse(&self, reverse: bool) {
        self.reverse.store(reverse, Ordering::Release);
    }
}

/// Normal speed, near enough (no stretching needed).
pub(crate) fn is_normal(speed: f32) -> bool {
    (speed - 1.0).abs() < 0.005
}

/// Time-stretches decoded audio to a speed, keeping its pitch.
#[derive(Default)]
pub(crate) struct Tempo {
    graph: Option<(ffmpeg::filter::Graph, Key)>,
    /// The stream time (90 kHz) of the first audio fed to the graph: what
    /// comes out is timed from it at the stretched rate.
    start: Option<i64>,
}

/// What a graph was made for: the audio's format, layout, rate, and speed.
#[derive(Clone, Copy, PartialEq)]
struct Key {
    format: Sample,
    layout: u64,
    channels: u16,
    rate: u32,
    speed: f32,
}

impl Tempo {
    /// Forget what's held (a seek, or a new stream).
    pub(crate) fn reset(&mut self) {
        self.graph = None;
        self.start = None;
    }

    /// Feed `frame` (its first sample at `pts`, 90 kHz) at `speed`; what
    /// comes out goes to `out`, each with the stream time (90 kHz) of its
    /// first sample.
    pub(crate) fn run(
        &mut self,
        frame: &mut ffmpeg::frame::Audio,
        pts: i64,
        speed: f32,
        out: &mut Vec<(i64, ffmpeg::frame::Audio)>,
    ) -> Result<(), ffmpeg::Error> {
        if frame.channel_layout().bits() == 0 {
            let channels = i32::from(frame.channels()).max(1);
            frame.set_channel_layout(ffmpeg::ChannelLayout::default(channels));
        }
        let key = Key {
            format: frame.format(),
            layout: frame.channel_layout().bits(),
            channels: frame.channels(),
            rate: frame.rate(),
            speed,
        };
        if self.graph.as_ref().map(|(_, k)| *k) != Some(key) {
            self.graph = Some((graph(key)?, key));
            self.start = None;
        }
        let (graph, _) = self.graph.as_mut().expect("made above");
        let start = *self.start.get_or_insert(pts);
        frame.set_pts(Some(pts));
        graph
            .get("in")
            .ok_or(ffmpeg::Error::Bug)?
            .source()
            .add(frame)?;
        let mut sink = graph.get("out").ok_or(ffmpeg::Error::Bug)?;
        // SAFETY: a configured buffersink in a validated graph.
        let time_base: ffmpeg::Rational =
            unsafe { ffmpeg::ffi::av_buffersink_get_time_base(sink.as_ptr()) }.into();
        loop {
            let mut stretched = ffmpeg::frame::Audio::empty();
            match sink.sink().frame(&mut stretched) {
                Ok(()) => {
                    let pts = stretched.pts().map_or(pts, |p| {
                        let played = p.rescale(time_base, TIME_BASE) - start;
                        start + (played as f64 * f64::from(speed)) as i64
                    });
                    out.push((pts, stretched));
                }
                Err(ffmpeg::Error::Other { errno }) if errno == ffmpeg::util::error::EAGAIN => {
                    return Ok(());
                }
                Err(ffmpeg::Error::Eof) => return Ok(()),
                Err(e) => return Err(e),
            }
        }
    }
}

/// `atempo` takes 0.5 to 100 at a time: slower than half speed is two.
fn tempo_filters(speed: f32) -> String {
    if speed < 0.5 {
        format!("atempo=0.5,atempo={:.4}", speed / 0.5)
    } else {
        format!("atempo={speed:.4}")
    }
}

fn graph(key: Key) -> Result<ffmpeg::filter::Graph, ffmpeg::Error> {
    let mut graph = ffmpeg::filter::Graph::new();
    let buffer = ffmpeg::filter::find("abuffer").ok_or(ffmpeg::Error::FilterNotFound)?;
    let sink = ffmpeg::filter::find("abuffersink").ok_or(ffmpeg::Error::FilterNotFound)?;
    // SAFETY: av_get_sample_fmt_name returns a static string (or null).
    let format = unsafe {
        let name = ffmpeg::ffi::av_get_sample_fmt_name(key.format.into());
        if name.is_null() {
            return Err(ffmpeg::Error::Bug);
        }
        std::ffi::CStr::from_ptr(name)
            .to_string_lossy()
            .into_owned()
    };
    graph.add(
        &buffer,
        "in",
        &format!(
            "time_base=1/90000:sample_rate={}:sample_fmt={format}:channel_layout=0x{:x}",
            key.rate, key.layout
        ),
    )?;
    graph.add(&sink, "out", "")?;
    graph
        .output("in", 0)?
        .input("out", 0)?
        .parse(&tempo_filters(key.speed))?;
    graph.validate()?;
    tracing::debug!(speed = key.speed, "audio time-stretched");
    Ok(graph)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn speed_is_kept_in_range() {
        let rate = Rate::default();
        assert_eq!(rate.speed(), 1.0);
        rate.set_speed(5.0);
        assert_eq!(rate.speed(), MAX_SPEED);
        rate.set_speed(0.1);
        assert_eq!(rate.speed(), MIN_SPEED);
        rate.set_speed(f32::NAN);
        assert_eq!(rate.speed(), 1.0);
    }

    #[test]
    fn slow_speeds_chain_two_filters() {
        assert_eq!(tempo_filters(1.5), "atempo=1.5000");
        assert_eq!(tempo_filters(0.25), "atempo=0.5,atempo=0.5000");
    }

    #[test]
    fn stretches_audio() {
        ffmpeg::init().unwrap();
        let mut tempo = Tempo::default();
        let layout = ffmpeg::ChannelLayout::STEREO;
        let mut out = Vec::new();
        // 2 s of 48 kHz stereo at double speed: about 1 s comes out.
        for i in 0..100 {
            let mut frame = ffmpeg::frame::Audio::new(
                Sample::F32(ffmpeg::format::sample::Type::Packed),
                960,
                layout,
            );
            frame.set_rate(48_000);
            tempo.run(&mut frame, i * 1_800, 2.0, &mut out).unwrap();
        }
        let samples: usize = out.iter().map(|(_, f)| f.samples()).sum();
        assert!((40_000..=50_000).contains(&samples), "{samples}");
        // Its times are the stream's: they run on twice as fast as the audio.
        let (first, _) = out[0];
        let (last, f) = out.last().unwrap();
        let span = last - first + (f.samples() as i64 * 90_000 / 48_000) * 2;
        assert!((150_000..=185_000).contains(&span), "{span}");
    }
}
