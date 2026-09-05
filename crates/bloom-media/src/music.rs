//! Music: one audio file (FLAC, MP3, AAC, Opus, …) played on its own,
//! through the same output (and clock) as films.
//!
//! ```text
//!  file ──FFmpeg demux + decode──▶ resample ──PCM──▶ device queue (cpal)
//!        (one thread, a little ahead of the device)       └─▶ clock = position
//! ```
//!
//! Seeking bumps a generation: queued audio of the old position is
//! dropped, and decoding carries on from the new one.

use std::cell::Cell;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use ffmpeg::format::context::Input;
use ffmpeg::{Rescale, media, rescale};
use ffmpeg_next as ffmpeg;

use crate::audio::{AudioOutput, AudioQueue, OutputFormat};
use crate::audio_decode::Resampler;
use crate::decode::to_90k;

/// Decode at most this far ahead of what the device is playing.
const AHEAD: Duration = Duration::from_millis(500);
/// How long the decoder waits for a command while it has nothing to do.
const IDLE: Duration = Duration::from_millis(10);
/// No PTS seen yet.
const UNSET: i64 = i64::MIN;

enum Command {
    Seek(Duration),
}

/// Shared between the player and its decoder thread.
#[derive(Default)]
struct Shared {
    /// Decoding has reached the end of the file (since the last seek).
    ended: AtomicBool,
    /// PTS (90 kHz) of the file's first sample: position 0.
    start: AtomicI64,
}

/// A playing audio file. Dropping it stops playback.
pub struct MusicPlayer {
    output: AudioOutput,
    queue: Arc<AudioQueue>,
    shared: Arc<Shared>,
    commands: Option<Sender<Command>>,
    thread: Option<JoinHandle<()>>,
    duration: Option<Duration>,
    paused: bool,
    /// Last known position: shown while the clock isn't running (just
    /// started, seeking, at the end).
    last: Cell<Duration>,
}

impl MusicPlayer {
    /// Start playing `path` through `device` (an
    /// [`AudioDevice::id`](crate::AudioDevice); `None`, or a device that's
    /// gone: the system default) at `gain` (0..=1).
    pub fn open(path: &Path, device: Option<&str>, gain: f32) -> Result<Self, String> {
        ffmpeg::init().map_err(|e| e.to_string())?;
        // Timestamp warnings on ordinary MP3s are noise.
        ffmpeg::util::log::set_level(ffmpeg::util::log::Level::Error);
        let input = ffmpeg::format::input(path).map_err(|e| e.to_string())?;
        let stream = input
            .streams()
            .best(media::Type::Audio)
            .ok_or("no audio in this file")?;
        let duration = file_duration(&input, &stream);
        let output = AudioOutput::open(device)?;
        let queue = output.queue();
        queue.set_gain(gain);
        queue.set_paused(false);
        let shared = Arc::new(Shared {
            ended: AtomicBool::new(false),
            start: AtomicI64::new(UNSET),
        });
        let (commands, inbox) = mpsc::channel();
        let thread = {
            let (queue, shared) = (queue.clone(), shared.clone());
            let name = path.display().to_string();
            std::thread::Builder::new()
                .name("bloom-music".into())
                .spawn(move || {
                    if let Err(e) = decode(input, &queue, &shared, &inbox) {
                        tracing::warn!(error = %e, file = %name, "music stopped");
                    }
                    // Whatever happened, there's nothing more to come.
                    shared.ended.store(true, Ordering::Release);
                })
                .map_err(|e| e.to_string())?
        };
        Ok(Self {
            output,
            queue,
            shared,
            commands: Some(commands),
            thread: Some(thread),
            duration,
            paused: false,
            last: Cell::new(Duration::ZERO),
        })
    }

    /// The file's length, if it says.
    pub fn duration(&self) -> Option<Duration> {
        self.duration
    }

    /// Where playback is (what's audible now).
    pub fn position(&self) -> Duration {
        let start = self.shared.start.load(Ordering::Acquire);
        if start != UNSET
            && let Some(pts) = self.queue.clock(Instant::now())
        {
            let at = Duration::from_micros((pts - start).max(0) as u64 * 1_000_000 / 90_000);
            let at = self.duration.map_or(at, |d| at.min(d));
            self.last.set(at);
        }
        self.last.get()
    }

    pub fn paused(&self) -> bool {
        self.paused
    }

    pub fn set_paused(&mut self, paused: bool) {
        self.paused = paused;
        self.queue.set_paused(paused);
    }

    /// Output gain, 0..=1.
    pub fn set_volume(&self, gain: f32) {
        self.queue.set_gain(gain);
    }

    /// Jump to `to` (clamped to the file).
    pub fn seek(&mut self, to: Duration) {
        let to = self.duration.map_or(to, |d| to.min(d));
        self.last.set(to);
        if let Some(commands) = &self.commands {
            let _ = commands.send(Command::Seek(to));
        }
    }

    /// Play on another device, carrying on from the same place.
    pub fn set_device(&mut self, device: Option<&str>) {
        if let Err(e) = self.output.switch(device) {
            tracing::warn!(error = %e, ?device, "cannot switch audio device");
        }
    }

    /// The whole file has been played.
    pub fn finished(&self) -> bool {
        self.shared.ended.load(Ordering::Acquire) && self.queue.buffered().is_zero()
    }
}

impl Drop for MusicPlayer {
    fn drop(&mut self) {
        // Closing the channel stops the decoder.
        self.commands = None;
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// The file's length: the container's, else the audio stream's.
fn file_duration(input: &Input, stream: &ffmpeg::Stream) -> Option<Duration> {
    let micros = if input.duration() > 0 {
        input.duration().rescale(rescale::TIME_BASE, (1, 1_000_000))
    } else if stream.duration() > 0 {
        stream
            .duration()
            .rescale(stream.time_base(), (1, 1_000_000))
    } else {
        return None;
    };
    Some(Duration::from_micros(micros.max(0) as u64))
}

/// The decoder thread: keeps the device queue [`AHEAD`] full until the end
/// of the file, following seeks, until the player is dropped.
fn decode(
    mut input: Input,
    queue: &AudioQueue,
    shared: &Shared,
    commands: &Receiver<Command>,
) -> Result<(), String> {
    let stream = input
        .streams()
        .best(media::Type::Audio)
        .ok_or("no audio stream")?;
    let index = stream.index();
    let time_base = stream.time_base();
    let mut decoder = ffmpeg::codec::Context::from_parameters(stream.parameters())
        .and_then(|c| c.decoder().audio())
        .map_err(|e| e.to_string())?;
    let rate = i64::from(queue.format().rate.max(1));
    let channels = usize::from(queue.format().channels).max(1);
    let mut resampler = Resampler::default();
    let mut frame = ffmpeg::frame::Audio::empty();
    let mut generation = 0;
    queue.clear(generation);
    // PTS (90 kHz) of the next sample, for frames without timestamps.
    let mut next: Option<i64> = None;
    let mut at_end = false;

    loop {
        // Wait while there's nothing to do; act on commands either way.
        let busy = !at_end && queue.buffered() < AHEAD;
        let command = if busy {
            match commands.try_recv() {
                Ok(c) => Some(c),
                Err(mpsc::TryRecvError::Empty) => None,
                Err(mpsc::TryRecvError::Disconnected) => return Ok(()),
            }
        } else {
            match commands.recv_timeout(IDLE) {
                Ok(c) => Some(c),
                Err(RecvTimeoutError::Timeout) => continue,
                Err(RecvTimeoutError::Disconnected) => return Ok(()),
            }
        };
        if let Some(Command::Seek(to)) = command {
            let ts = (to.as_micros() as i64).rescale((1, 1_000_000), rescale::TIME_BASE);
            input.seek(ts, ..ts).map_err(|e| format!("seek: {e}"))?;
            decoder.flush();
            resampler = Resampler::default();
            generation += 1;
            queue.clear(generation);
            next = None;
            at_end = false;
            shared.ended.store(false, Ordering::Release);
            continue;
        }

        let Some((packet_stream, packet)) = input.packets().next() else {
            // Out of packets: drain what the decoder holds.
            let _ = decoder.send_eof();
            push_frames(
                &mut decoder,
                &mut frame,
                &mut resampler,
                queue,
                shared,
                (generation, time_base, rate, channels),
                &mut next,
            );
            at_end = true;
            shared.ended.store(true, Ordering::Release);
            continue;
        };
        if packet_stream.index() != index {
            continue;
        }
        if let Err(e) = decoder.send_packet(&packet) {
            tracing::trace!(error = %e, "music send_packet");
            continue;
        }
        push_frames(
            &mut decoder,
            &mut frame,
            &mut resampler,
            queue,
            shared,
            (generation, time_base, rate, channels),
            &mut next,
        );
    }
}

/// Queue every frame the decoder has ready.
fn push_frames(
    decoder: &mut ffmpeg::decoder::Audio,
    frame: &mut ffmpeg::frame::Audio,
    resampler: &mut Resampler,
    queue: &AudioQueue,
    shared: &Shared,
    (generation, time_base, rate, channels): (u64, ffmpeg::Rational, i64, usize),
    next: &mut Option<i64>,
) {
    while decoder.receive_frame(frame).is_ok() {
        let pts = frame
            .timestamp()
            .or(frame.pts())
            .map(|t| to_90k(t, time_base))
            .or(*next)
            .unwrap_or(0);
        // The first sample of the file is position 0.
        let _ = shared
            .start
            .compare_exchange(UNSET, pts, Ordering::AcqRel, Ordering::Acquire);
        let samples = match resampler.run(frame, queue.format()) {
            Ok(s) if !s.is_empty() => s,
            Ok(_) => continue,
            Err(e) => {
                tracing::warn!(error = %e, "music resample failed");
                continue;
            }
        };
        *next = Some(pts + (samples.len() / channels) as i64 * 90_000 / rate);
        queue.push(generation, pts, samples);
    }
}

/// Rate the waveform is measured at: plenty for its shape, and quick.
const WAVEFORM_RATE: u32 = 8_000;
/// Samples summed into each measurement before slicing.
const WAVEFORM_BLOCK: usize = 64;

/// The shape of `path`'s audio for a seek bar: its loudness (RMS) in
/// `slices` equal slices, 0..=1 with the loudest slice at 1. Decodes the
/// whole file, so run it off the UI thread (a few hundred milliseconds
/// for a song).
pub fn waveform(path: &Path, slices: usize) -> Result<Vec<f32>, String> {
    ffmpeg::init().map_err(|e| e.to_string())?;
    let mut input = ffmpeg::format::input(path).map_err(|e| e.to_string())?;
    let stream = input
        .streams()
        .best(media::Type::Audio)
        .ok_or("no audio in this file")?;
    let index = stream.index();
    let mut decoder = ffmpeg::codec::Context::from_parameters(stream.parameters())
        .and_then(|c| c.decoder().audio())
        .map_err(|e| e.to_string())?;
    let mono = OutputFormat {
        rate: WAVEFORM_RATE,
        channels: 1,
    };
    let mut resampler = Resampler::default();
    let mut frame = ffmpeg::frame::Audio::empty();
    // Sum of squares per block of samples, and the part-filled block.
    let mut blocks: Vec<f32> = Vec::new();
    let (mut sum, mut count) = (0f32, 0usize);
    let mut take = |samples: &[f32]| {
        for v in samples {
            sum += v * v;
            count += 1;
            if count == WAVEFORM_BLOCK {
                blocks.push(sum);
                (sum, count) = (0.0, 0);
            }
        }
    };
    let mut drain = |decoder: &mut ffmpeg::decoder::Audio| {
        while decoder.receive_frame(&mut frame).is_ok() {
            if let Ok(samples) = resampler.run(&frame, mono) {
                take(&samples);
            }
        }
    };
    for (packet_stream, packet) in input.packets() {
        if packet_stream.index() == index && decoder.send_packet(&packet).is_ok() {
            drain(&mut decoder);
        }
    }
    let _ = decoder.send_eof();
    drain(&mut decoder);
    Ok(slice_levels(&blocks, slices))
}

/// RMS of each of `slices` equal runs of `blocks` (sums of squares of
/// [`WAVEFORM_BLOCK`] samples), stretched to 0..=1 between the quiet
/// parts (the 10th percentile: a fade or a silence doesn't set the
/// scale) and the loudest, so loud, compressed records still show their
/// shape. At least the top [`WAVEFORM_RANGE`] of the loudness is kept, so
/// a steady track isn't blown up into noise.
fn slice_levels(blocks: &[f32], slices: usize) -> Vec<f32> {
    if blocks.is_empty() || slices == 0 {
        return Vec::new();
    }
    let slices = slices.min(blocks.len());
    let mut levels: Vec<f32> = (0..slices)
        .map(|i| {
            let run = &blocks[i * blocks.len() / slices..(i + 1) * blocks.len() / slices];
            let samples = (run.len() * WAVEFORM_BLOCK).max(1) as f32;
            (run.iter().sum::<f32>() / samples).sqrt()
        })
        .collect();
    let loudest = levels.iter().copied().fold(0.0, f32::max);
    if loudest <= 0.0 {
        return levels;
    }
    let mut sorted = levels.clone();
    sorted.sort_by(f32::total_cmp);
    let quiet = sorted[sorted.len() / 10];
    let floor = quiet.min(loudest * (1.0 - WAVEFORM_RANGE));
    for level in &mut levels {
        *level = ((*level - floor) / (loudest - floor)).max(0.0);
    }
    levels
}

/// The least share of the loudness range a waveform spans (see
/// [`slice_levels`]).
const WAVEFORM_RANGE: f32 = 0.4;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn levels_are_scaled_to_the_loudest_slice() {
        let n = WAVEFORM_BLOCK as f32;
        // Four blocks: silent, quiet (RMS 0.25), loud (RMS 0.5) twice.
        let blocks = [0.0, 0.0625 * n, 0.25 * n, 0.25 * n];
        assert_eq!(slice_levels(&blocks, 4), [0.0, 0.5, 1.0, 1.0]);
        // A loud, steady track: RMS 0.8 to 1.0 spans the top 40%.
        let steady = [0.64 * n, 0.81 * n, 1.0 * n];
        let shape = slice_levels(&steady, 3);
        assert!((shape[0] - 0.5).abs() < 1e-5, "{shape:?}");
        assert!((shape[1] - 0.75).abs() < 1e-5, "{shape:?}");
        assert_eq!(shape[2], 1.0);
        // More slices than there's audio for: one per block.
        assert_eq!(slice_levels(&blocks, 100).len(), 4);
        assert!(slice_levels(&[], 10).is_empty());
    }

    /// A real file's waveform, and how long it takes:
    /// `BLOOM_MUSIC=/path/song.flac cargo test -p bloom-media waveform_of_a_file -- --ignored --nocapture`.
    #[test]
    #[ignore = "needs a file"]
    fn waveform_of_a_file() {
        let Some(path) = std::env::var_os("BLOOM_MUSIC") else {
            return;
        };
        let started = Instant::now();
        let levels = waveform(Path::new(&path), 400).expect("reads");
        println!("{} slices in {:?}", levels.len(), started.elapsed());
        assert_eq!(levels.len(), 400);
        assert!(levels.contains(&1.0));
    }

    /// Plays a real file through the default device:
    /// `BLOOM_MUSIC=/path/song.flac cargo test -p bloom-media plays_a_file -- --ignored --nocapture`.
    #[test]
    #[ignore = "needs a sound card and a file"]
    fn plays_a_file() {
        let Some(path) = std::env::var_os("BLOOM_MUSIC") else {
            return;
        };
        let mut player = MusicPlayer::open(Path::new(&path), None, 0.0).expect("opens");
        let duration = player.duration().expect("a length");
        std::thread::sleep(Duration::from_millis(1500));
        let at = player.position();
        println!("{duration:?}, at {at:?}");
        assert!(at > Duration::from_millis(800), "plays: {at:?}");
        player.seek(duration.saturating_sub(Duration::from_secs(1)));
        std::thread::sleep(Duration::from_millis(2500));
        assert!(player.finished(), "reaches the end");
    }
}
