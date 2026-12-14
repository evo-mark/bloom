//! Audio output (cpal → PipeWire / ALSA) and the audio master clock.
//!
//! Decoded, resampled audio is queued as PTS-stamped blocks of interleaved
//! `f32` samples in the device's format. The device callback drains the
//! queue and records which PTS will be audible when, which is the clock the
//! video presenter and libbluray follow.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SampleFormat, SizedSample};

use crate::equaliser::Equaliser;
use crate::secondary::SecondaryShared;

/// The clock is considered stopped if the device hasn't consumed queued
/// audio for this long (underrun, pause, still).
const CLOCK_STALE: Duration = Duration::from_millis(250);

/// Format the device was opened with; decoded audio is converted to it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct OutputFormat {
    pub(crate) rate: u32,
    pub(crate) channels: u16,
}

struct Block {
    /// PTS (90 kHz) of the first sample frame in `data`.
    pts: i64,
    /// Interleaved samples.
    data: Vec<f32>,
    /// Next sample (not frame) to play.
    pos: usize,
    /// How fast it was stretched to play: each sample covers this many of
    /// the stream's.
    speed: f32,
}

#[derive(Clone, Copy)]
struct ClockPoint {
    /// PTS of the first sample written in the last callback…
    pts: i64,
    /// …which becomes audible at this instant.
    audible_at: Instant,
    /// When the callback ran.
    updated: Instant,
    /// How fast the stream's time passes, against the wall clock.
    speed: f32,
}

#[derive(Default)]
struct State {
    blocks: VecDeque<Block>,
    /// Queued sample frames.
    buffered_frames: usize,
    generation: u64,
    clock: Option<ClockPoint>,
    /// While paused: the PTS the clock is frozen at (if it was running).
    paused: Option<Option<i64>>,
    /// Mixing buffer (reused to avoid allocating in the device callback).
    scratch: Vec<f32>,
    /// A secondary track mixed over the main audio.
    secondary: Option<Arc<SecondaryShared>>,
    /// Ticks to add to a stream PTS to get film (playlist) time.
    timeline: Option<i64>,
    /// Settings → Audio → "Equaliser", over everything played.
    equaliser: Equaliser,
}

/// State shared between the decoder thread and the device callback.
pub(crate) struct AudioQueue {
    format: OutputFormat,
    state: Mutex<State>,
    /// Linear output gain, as `f32` bits (lock-free for the device callback).
    gain: AtomicU32,
}

impl AudioQueue {
    pub(crate) fn new(format: OutputFormat) -> Self {
        Self {
            format,
            state: Mutex::default(),
            gain: AtomicU32::new(1.0f32.to_bits()),
        }
    }

    pub(crate) fn format(&self) -> OutputFormat {
        self.format
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Queue samples decoded for `generation` (stretched to play at `speed`);
    /// dropped if a flush happened since.
    pub(crate) fn push(&self, generation: u64, pts: i64, data: Vec<f32>, speed: f32) {
        let channels = usize::from(self.format.channels);
        if data.is_empty() || channels == 0 {
            return;
        }
        let mut s = self.lock();
        if s.generation != generation {
            return;
        }
        s.buffered_frames += data.len() / channels;
        s.blocks.push_back(Block {
            pts,
            data,
            pos: 0,
            speed,
        });
    }

    /// Discard queued audio and the clock; only data for `generation` is
    /// accepted afterwards.
    pub(crate) fn clear(&self, generation: u64) {
        let mut s = self.lock();
        s.blocks.clear();
        s.buffered_frames = 0;
        s.clock = None;
        s.generation = generation;
    }

    /// Pause: the device plays silence, queued audio is kept, and the clock
    /// holds its current value. Resume continues where it stopped.
    pub(crate) fn set_paused(&self, paused: bool) {
        let frozen = paused.then(|| self.clock(Instant::now()));
        let mut s = self.lock();
        match (paused, s.paused.is_some()) {
            (true, false) => s.paused = frozen,
            (false, true) => {
                s.paused = None;
                // Re-established by the next callback.
                s.clock = None;
            }
            _ => {}
        }
    }

    /// Linear gain applied to every sample (0 = silent, 1 = unchanged).
    pub(crate) fn set_gain(&self, gain: f32) {
        self.gain
            .store(gain.clamp(0.0, 1.0).to_bits(), Ordering::Relaxed);
    }

    pub(crate) fn set_secondary(&self, secondary: Option<Arc<SecondaryShared>>) {
        self.lock().secondary = secondary;
    }

    /// Mapping from stream PTS to film time, for secondary audio.
    pub(crate) fn set_timeline(&self, offset: Option<i64>) {
        self.lock().timeline = offset;
    }

    pub(crate) fn buffered(&self) -> Duration {
        let frames = self.lock().buffered_frames as u64;
        Duration::from_micros(frames * 1_000_000 / u64::from(self.format.rate.max(1)))
    }

    /// PTS (90 kHz) audible right now, if audio is playing.
    pub(crate) fn clock(&self, now: Instant) -> Option<i64> {
        let s = self.lock();
        if let Some(frozen) = s.paused {
            return frozen;
        }
        let cp = s.clock?;
        drop(s);
        if now.saturating_duration_since(cp.updated) > CLOCK_STALE {
            return None;
        }
        let offset = if now >= cp.audible_at {
            ticks(now - cp.audible_at)
        } else {
            -ticks(cp.audible_at - now)
        };
        Some(cp.pts + (offset as f64 * f64::from(cp.speed)) as i64)
    }

    /// Device callback: fill `out` and update the clock.
    pub(crate) fn fill<T: SizedSample + FromSample<f32>>(&self, out: &mut [T], latency: Duration) {
        let now = Instant::now();
        let channels = usize::from(self.format.channels).max(1);
        let rate = i64::from(self.format.rate.max(1));
        let gain = f32::from_bits(self.gain.load(Ordering::Relaxed));
        let mut s = self.lock();
        if s.paused.is_some() {
            out.fill(T::EQUILIBRIUM);
            return;
        }
        let mut first_pts = None;
        let mut speed = 1.0;
        let mut written = 0;
        // Mix in f32, then convert once.
        let mut mix = std::mem::take(&mut s.scratch);
        mix.clear();
        mix.resize(out.len(), 0.0);

        while written < out.len() {
            let Some(block) = s.blocks.front_mut() else {
                break;
            };
            if first_pts.is_none() {
                let played = (block.pos / channels) as f64 * 90_000.0 / rate as f64;
                first_pts = Some(block.pts + (played * f64::from(block.speed)) as i64);
                speed = block.speed;
            }
            let n = (out.len() - written).min(block.data.len() - block.pos);
            for (o, &v) in mix[written..written + n]
                .iter_mut()
                .zip(&block.data[block.pos..])
            {
                *o = v * gain;
            }
            block.pos += n;
            written += n;
            if block.pos >= block.data.len() {
                s.blocks.pop_front();
            }
        }
        s.buffered_frames = s.buffered_frames.saturating_sub(written / channels);
        // Secondary audio follows the film: only while the main audio plays,
        // at its own speed.
        if let (Some(sec), Some(pts), Some(offset), true) = (
            &s.secondary,
            first_pts,
            s.timeline,
            crate::rate::is_normal(speed),
        ) {
            sec.mix_into(&mut mix[..written], pts + offset);
        }
        s.equaliser
            .process(&mut mix[..written], self.format.rate, channels);
        // Underrun leaves silence (zeros) in the rest.
        for (o, &v) in out.iter_mut().zip(&mix) {
            *o = T::from_sample(v.clamp(-1.0, 1.0));
        }
        s.scratch = mix;
        if let Some(pts) = first_pts {
            s.clock = Some(ClockPoint {
                pts,
                audible_at: now + latency,
                updated: now,
                speed,
            });
        }
    }
}

fn ticks(d: Duration) -> i64 {
    (d.as_micros() * 90_000 / 1_000_000) as i64
}

/// An open output device. The cpal stream lives on its own thread (it is
/// not `Send` on every backend) until this is dropped or switched.
pub(crate) struct AudioOutput {
    queue: Arc<AudioQueue>,
    stream: StreamThread,
}

struct StreamThread {
    stop: Option<std::sync::mpsc::Sender<()>>,
    thread: Option<JoinHandle<()>>,
}

impl Drop for StreamThread {
    fn drop(&mut self) {
        self.stop = None; // wakes the thread, which drops the stream
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// Open `device` (an [`AudioDevice::id`]; `None` = system default) on its
/// own thread. With `queue`, play that queue in its existing format.
fn spawn_stream(
    device: Option<String>,
    queue: Option<Arc<AudioQueue>>,
) -> Result<(Arc<AudioQueue>, StreamThread), String> {
    let (ready_tx, ready_rx) = std::sync::mpsc::channel();
    let (stop_tx, stop_rx) = std::sync::mpsc::channel::<()>();
    let thread = std::thread::Builder::new()
        .name("bloom-audio".into())
        .spawn(move || match start_stream(device.as_deref(), queue) {
            Ok((stream, queue)) => {
                let _ = ready_tx.send(Ok(queue));
                let _ = stop_rx.recv(); // until stopped
                drop(stream);
            }
            Err(e) => {
                let _ = ready_tx.send(Err(e));
            }
        })
        .map_err(|e| e.to_string())?;
    let stream = StreamThread {
        stop: Some(stop_tx),
        thread: Some(thread),
    };
    let queue = ready_rx.recv().map_err(|e| e.to_string())??;
    Ok((queue, stream))
}

impl AudioOutput {
    pub(crate) fn open(device: Option<&str>) -> Result<Self, String> {
        let (queue, stream) = spawn_stream(device.map(str::to_owned), None)?;
        Ok(Self { queue, stream })
    }

    /// Move playback to another device, keeping the queued audio and clock.
    /// On failure the current device keeps playing.
    pub(crate) fn switch(&mut self, device: Option<&str>) -> Result<(), String> {
        let (_, stream) = spawn_stream(device.map(str::to_owned), Some(self.queue.clone()))?;
        // Replacing drops (and stops) the old stream after the new one runs.
        self.stream = stream;
        Ok(())
    }

    pub(crate) fn queue(&self) -> Arc<AudioQueue> {
        self.queue.clone()
    }
}

/// An audio output the user can pick.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioDevice {
    /// Stable identifier (the PipeWire node name), saved in settings.
    pub id: String,
    /// Human-readable name, e.g. "Built-in Audio Analog Stereo".
    pub name: String,
}

fn host() -> cpal::Host {
    // Prefer native PipeWire; fall back to the platform default (ALSA).
    cpal::host_from_id(cpal::HostId::PipeWire).unwrap_or_else(|_| cpal::default_host())
}

fn device_id(device: &cpal::Device) -> Option<String> {
    device.id().ok().map(|id| id.id().to_string())
}

/// PipeWire placeholders for "whatever the system default is".
const DEFAULT_IDS: [&str; 2] = ["sink_default", "output_default"];

/// Output devices currently available (speakers, HDMI, headphones, ...).
/// The system default isn't listed: it's the "no choice" option.
pub fn audio_devices() -> Vec<AudioDevice> {
    let Ok(devices) = host().output_devices() else {
        return Vec::new();
    };
    devices
        // Sound cards and sinks also have a monitor (input) side; other
        // programs' playback streams are output-only.
        .filter(|d| d.supports_input())
        .filter_map(|d| {
            let id = device_id(&d).filter(|id| !DEFAULT_IDS.contains(&id.as_str()))?;
            let name = d
                .description()
                .map(|x| x.name().to_string())
                .unwrap_or_else(|_| id.clone());
            Some(AudioDevice { id, name })
        })
        .collect()
}

fn start_stream(
    device: Option<&str>,
    queue: Option<Arc<AudioQueue>>,
) -> Result<(cpal::Stream, Arc<AudioQueue>), String> {
    let host = host();
    let chosen = device.and_then(|id| {
        let found = host
            .output_devices()
            .ok()?
            .find(|d| device_id(d).as_deref() == Some(id));
        if found.is_none() {
            tracing::warn!(device = id, "audio device not found; using the default");
        }
        found
    });
    let device = match chosen {
        Some(d) => d,
        None => host
            .default_output_device()
            .ok_or("no audio output device")?,
    };

    let (queue, config, sample_format) = match queue {
        // Keep the existing format (PipeWire converts as needed), so the
        // decoder's output and the clock carry on unchanged.
        Some(queue) => {
            let format = queue.format();
            let config = cpal::StreamConfig {
                channels: format.channels,
                sample_rate: format.rate,
                buffer_size: cpal::BufferSize::Default,
            };
            (queue, config, SampleFormat::F32)
        }
        None => {
            let supported = device.default_output_config().map_err(|e| e.to_string())?;
            let sample_format = supported.sample_format();
            let config: cpal::StreamConfig = supported.into();
            let format = OutputFormat {
                rate: config.sample_rate,
                channels: config.channels,
            };
            (Arc::new(AudioQueue::new(format)), config, sample_format)
        }
    };
    tracing::info!(
        host = ?host.id(),
        device = device_id(&device).as_deref().unwrap_or("?"),
        format = ?queue.format(),
        ?sample_format,
        "audio output"
    );

    let stream = match sample_format {
        SampleFormat::F32 => build::<f32>(&device, &config, queue.clone()),
        SampleFormat::I16 => build::<i16>(&device, &config, queue.clone()),
        SampleFormat::I32 => build::<i32>(&device, &config, queue.clone()),
        SampleFormat::U16 => build::<u16>(&device, &config, queue.clone()),
        other => return Err(format!("unsupported device sample format {other}")),
    }?;
    stream.play().map_err(|e| e.to_string())?;
    Ok((stream, queue))
}

fn build<T: SizedSample + FromSample<f32>>(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    queue: Arc<AudioQueue>,
) -> Result<cpal::Stream, String> {
    device
        .build_output_stream(
            *config,
            move |out: &mut [T], info: &cpal::OutputCallbackInfo| {
                let ts = info.timestamp();
                queue.fill(out, ts.playback.duration_since(ts.callback));
            },
            |e| tracing::warn!(error = %e, "audio stream error"),
            None,
        )
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn queue() -> AudioQueue {
        AudioQueue::new(OutputFormat {
            rate: 48_000,
            channels: 2,
        })
    }

    #[test]
    fn fill_drains_blocks_and_sets_clock() {
        let q = queue();
        q.push(0, 90_000, vec![0.5; 960], 1.0); // 480 frames = 10 ms
        q.push(0, 90_900, vec![0.25; 960], 1.0);
        assert_eq!(q.buffered(), Duration::from_millis(20));

        let mut out = vec![0f32; 1440]; // 720 frames
        q.fill(&mut out, Duration::ZERO);
        assert_eq!(out[0], 0.5);
        assert_eq!(out[960], 0.25);
        assert_eq!(q.buffered(), Duration::from_millis(5));

        // Clock now reads the first block's PTS (just written, zero latency).
        let c = q.clock(Instant::now()).unwrap();
        assert!((90_000..90_000 + 90).contains(&c), "{c}");

        // Next callback starts mid-block: PTS advances by 240 frames = 450 ticks.
        q.fill(&mut out, Duration::ZERO);
        let c = q.clock(Instant::now()).unwrap();
        assert!((91_350..91_350 + 90).contains(&c), "{c}");
        // Underrun was padded with silence.
        assert_eq!(*out.last().unwrap(), 0.0);
    }

    #[test]
    fn pause_freezes_clock_and_keeps_audio() {
        let q = queue();
        q.push(0, 0, vec![0.5; 9600], 1.0); // 100 ms
        let mut out = vec![0f32; 960];
        q.fill(&mut out, Duration::ZERO);
        let before = q.buffered();
        q.set_paused(true);
        let frozen = q.clock(Instant::now());
        assert!(frozen.is_some());

        q.fill(&mut out, Duration::ZERO);
        assert!(out.iter().all(|&v| v == 0.0), "silence while paused");
        assert_eq!(q.buffered(), before, "nothing consumed while paused");
        assert_eq!(q.clock(Instant::now() + Duration::from_secs(5)), frozen);

        q.set_paused(false);
        q.fill(&mut out, Duration::ZERO);
        assert_eq!(out[0], 0.5, "resumes with the queued audio");
    }

    #[test]
    fn gain_scales_samples() {
        let q = queue();
        q.set_gain(0.25);
        q.push(0, 0, vec![0.8; 4], 1.0);
        let mut out = vec![0f32; 4];
        q.fill(&mut out, Duration::ZERO);
        assert!((out[0] - 0.2).abs() < 1e-6);
        q.set_gain(7.0); // clamped
        q.push(0, 0, vec![0.5; 4], 1.0);
        q.fill(&mut out, Duration::ZERO);
        assert_eq!(out[0], 0.5);
    }

    #[test]
    fn stale_generation_is_dropped() {
        let q = queue();
        q.clear(3);
        q.push(2, 0, vec![1.0; 10], 1.0);
        assert_eq!(q.buffered(), Duration::ZERO);
        q.push(3, 0, vec![1.0; 10], 1.0);
        assert!(q.buffered() > Duration::ZERO);
    }
}
