//! Secondary audio: an external audio file (e.g. a RiffTrax commentary) mixed
//! over the disc's audio, aligned to the *film's* timeline with a user offset.
//!
//! A decoder thread keeps a few seconds of the file decoded around the point
//! the mixer needs. The mixer (in the device callback) asks for samples by
//! position; if it asks for somewhere else (seek, offset change), the decoder
//! seeks there.

use std::collections::VecDeque;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use ffmpeg::format::context::Input;
use ffmpeg::{Rescale, media, rescale};
use ffmpeg_next as ffmpeg;

use crate::audio::OutputFormat;
use crate::audio_decode::Resampler;

/// Decode this far ahead of the mixer.
const AHEAD_SECS: i64 = 3;
/// Requests this far outside what's decoded trigger a seek.
const SEEK_SLACK_SECS: i64 = 2;

struct Chunk {
    /// Index (in sample frames) of the first frame.
    start: i64,
    /// Interleaved samples in the output format.
    data: Vec<f32>,
}

impl Chunk {
    fn end(&self, channels: usize) -> i64 {
        self.start + (self.data.len() / channels) as i64
    }
}

#[derive(Default)]
struct State {
    chunks: VecDeque<Chunk>,
    /// The frame index the mixer will need next (`None` until playing).
    wanted: Option<i64>,
}

/// Shared between the decoder thread and the mixer.
pub(crate) struct SecondaryShared {
    format: OutputFormat,
    state: Mutex<State>,
    /// Linear gain as `f32` bits.
    gain: AtomicU32,
    /// Film time at which the file starts, in milliseconds (may be negative).
    offset_ms: AtomicI64,
    stop: AtomicBool,
}

impl SecondaryShared {
    pub(crate) fn set_gain(&self, gain: f32) {
        self.gain
            .store(gain.clamp(0.0, 2.0).to_bits(), Ordering::Relaxed);
    }

    /// Film time at which the file's start plays (negative: the file
    /// starts before the film).
    pub(crate) fn set_offset_ms(&self, ms: i64) {
        self.offset_ms.store(ms, Ordering::Relaxed);
    }

    /// Add the file's samples for the film time starting at `film_ticks`
    /// (90 kHz) into `mix` (interleaved, output format).
    pub(crate) fn mix_into(&self, mix: &mut [f32], film_ticks: i64) {
        let channels = usize::from(self.format.channels).max(1);
        let rate = i64::from(self.format.rate.max(1));
        let gain = f32::from_bits(self.gain.load(Ordering::Relaxed));
        let offset_ms = self.offset_ms.load(Ordering::Relaxed);
        // Position in the file = film time - offset.
        let start = (film_ticks - offset_ms * 90) * rate / 90_000;
        let frames = (mix.len() / channels) as i64;

        let mut s = self.state.lock().unwrap_or_else(|e| e.into_inner());
        s.wanted = Some(start);
        // Forget what's already played.
        while s.chunks.front().is_some_and(|c| c.end(channels) <= start) {
            s.chunks.pop_front();
        }
        if gain <= 0.0 {
            return;
        }
        let mut i = 0i64;
        for chunk in &s.chunks {
            let lo = (chunk.start.max(start + i) - start).max(0);
            let hi = (chunk.end(channels) - start).min(frames);
            if lo >= hi {
                continue;
            }
            for f in lo..hi {
                let src = ((start + f - chunk.start) as usize) * channels;
                let dst = f as usize * channels;
                for c in 0..channels {
                    mix[dst + c] += chunk.data[src + c] * gain;
                }
            }
            i = hi;
            if i >= frames {
                break;
            }
        }
    }
}

/// A playing secondary audio file. Dropping it stops the decoder.
pub(crate) struct Secondary {
    shared: Arc<SecondaryShared>,
    thread: Option<JoinHandle<()>>,
    pub(crate) name: String,
}

impl Secondary {
    pub(crate) fn open(path: &Path, format: OutputFormat) -> Result<Self, String> {
        let name = path.file_name().map_or_else(
            || path.display().to_string(),
            |n| n.to_string_lossy().into_owned(),
        );
        // Open here so errors reach the caller; the thread takes over.
        let input = ffmpeg::format::input(path).map_err(|e| format!("{name}: {e}"))?;
        if input.streams().best(media::Type::Audio).is_none() {
            return Err(format!("{name}: no audio stream"));
        }
        let shared = Arc::new(SecondaryShared {
            format,
            state: Mutex::default(),
            gain: AtomicU32::new(1.0f32.to_bits()),
            offset_ms: AtomicI64::new(0),
            stop: AtomicBool::new(false),
        });
        let thread = {
            let shared = shared.clone();
            let path = path.to_path_buf();
            std::thread::Builder::new()
                .name("bloom-secondary".into())
                .spawn(move || {
                    if let Err(e) = decode_loop(input, &path, &shared) {
                        tracing::warn!(error = %e, "secondary audio stopped");
                    }
                })
                .map_err(|e| e.to_string())?
        };
        Ok(Self {
            shared,
            thread: Some(thread),
            name,
        })
    }

    pub(crate) fn shared(&self) -> Arc<SecondaryShared> {
        self.shared.clone()
    }
}

impl Drop for Secondary {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Release);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

fn decode_loop(mut input: Input, path: &Path, shared: &SecondaryShared) -> Result<(), String> {
    let channels = usize::from(shared.format.channels).max(1);
    let rate = i64::from(shared.format.rate.max(1));
    let stream = input
        .streams()
        .best(media::Type::Audio)
        .ok_or("no audio stream")?;
    let index = stream.index();
    let time_base = stream.time_base();
    let mut decoder = ffmpeg::codec::Context::from_parameters(stream.parameters())
        .and_then(|c| c.decoder().audio())
        .map_err(|e| e.to_string())?;
    let mut resampler = Resampler::default();
    let mut frame = ffmpeg::frame::Audio::empty();
    // Frame index of the next decoded sample when timestamps are missing.
    let mut next: i64 = 0;
    let mut at_end = false;
    tracing::info!(file = %path.display(), "secondary audio decoding");

    while !shared.stop.load(Ordering::Acquire) {
        let (wanted, have_start, have_end) = {
            let s = shared.state.lock().unwrap_or_else(|e| e.into_inner());
            let start = s.chunks.front().map_or(next, |c| c.start);
            let end = s.chunks.back().map_or(next, |c| c.end(channels));
            (s.wanted, start, end)
        };
        let Some(wanted) = wanted.map(|w| w.max(0)) else {
            std::thread::sleep(Duration::from_millis(20)); // nothing playing yet
            continue;
        };

        // Somewhere else entirely (seek / offset change): jump there.
        if wanted < have_start - rate / 10 || wanted > have_end + SEEK_SLACK_SECS * rate {
            let secs = wanted / rate;
            tracing::debug!(secs, "secondary audio seek");
            let ts = secs.rescale((1, 1), rescale::TIME_BASE);
            input.seek(ts, ..ts).map_err(|e| format!("seek: {e}"))?;
            decoder.flush();
            resampler = Resampler::default();
            shared
                .state
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .chunks
                .clear();
            next = secs * rate;
            at_end = false;
            continue;
        }
        if at_end || have_end - wanted > AHEAD_SECS * rate {
            std::thread::sleep(Duration::from_millis(10));
            continue;
        }

        // Decode one more packet.
        let Some((stream, packet)) = input.packets().next() else {
            at_end = true;
            continue;
        };
        if stream.index() != index || decoder.send_packet(&packet).is_err() {
            continue;
        }
        while decoder.receive_frame(&mut frame).is_ok() {
            let start = frame
                .timestamp()
                .map(|t| t.rescale(time_base, (1, rate as i32)))
                .unwrap_or(next);
            let data = match resampler.run(&mut frame, shared.format) {
                Ok(d) if !d.is_empty() => d,
                _ => continue,
            };
            next = start + (data.len() / channels) as i64;
            shared
                .state
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .chunks
                .push_back(Chunk { start, data });
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shared() -> SecondaryShared {
        SecondaryShared {
            format: OutputFormat {
                rate: 1000,
                channels: 1,
            },
            state: Mutex::default(),
            gain: AtomicU32::new(1.0f32.to_bits()),
            offset_ms: AtomicI64::new(0),
            stop: AtomicBool::new(false),
        }
    }

    fn approx(a: &[f32], b: &[f32]) -> bool {
        a.len() == b.len() && a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-6)
    }

    fn push(s: &SecondaryShared, start: i64, values: &[f32]) {
        s.state.lock().unwrap().chunks.push_back(Chunk {
            start,
            data: values.to_vec(),
        });
    }

    #[test]
    fn mixes_at_film_time_minus_offset() {
        let s = shared();
        push(&s, 0, &[0.1, 0.2, 0.3, 0.4]);
        push(&s, 4, &[0.5, 0.6]);

        // Film time 2 ms (180 ticks at 90 kHz) with 1 kHz output = frame 2.
        let mut mix = vec![1.0; 3];
        s.mix_into(&mut mix, 180);
        assert!(approx(&mix, &[1.3, 1.4, 1.5]), "{mix:?}");
        assert_eq!(s.state.lock().unwrap().wanted, Some(2));

        // +3 ms offset: the file starts 3 ms into the film, so film time
        // 2 ms is file frame -1: silence, then the file's first frames.
        s.set_offset_ms(3);
        s.set_gain(0.5);
        let mut mix = vec![0.0; 3];
        s.mix_into(&mut mix, 180);
        assert!(approx(&mix, &[0.0, 0.05, 0.1]), "{mix:?}");
    }

    #[test]
    fn missing_data_is_silent_and_requested() {
        let s = shared();
        let mut mix = vec![0.0; 2];
        s.mix_into(&mut mix, 90 * 5_000); // 5 s in
        assert_eq!(mix, [0.0, 0.0]);
        assert_eq!(
            s.state.lock().unwrap().wanted,
            Some(5_000),
            "decoder told where to go"
        );
    }
}
