//! Music: one audio file (FLAC, MP3, AAC, Opus, …) played on its own,
//! through the same output (and clock) as films.
//!
//! ```text
//!  file ──FFmpeg demux + decode──▶ [loudnorm] ──▶ resample ──PCM──▶ device queue (cpal)
//!        (one thread, a little ahead of the device)              └─▶ clock = position
//! ```
//!
//! With volume normalising on, every song is brought to the same loudness
//! (EBU R128) by FFmpeg's `loudnorm` filter before it's resampled.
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
    /// Normalise the volume (or stop), from this point.
    Normalise(bool, Duration),
}

/// Loudness every song is brought to with normalising on (LUFS: what Apple
/// Music aims for), its highest peak (dBTP, leaving room so nothing clips)
/// and loudness range (LU).
const NORMALISE: &str = "loudnorm=I=-16:TP=-1.5:LRA=11";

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
    /// `normalise`: bring it to the same loudness as every other song.
    pub fn open(
        path: &Path,
        device: Option<&str>,
        gain: f32,
        normalise: bool,
    ) -> Result<Self, String> {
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
                    if let Err(e) = decode(input, &queue, &shared, &inbox, normalise) {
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

    /// Normalise the volume (or stop), carrying on from the same place.
    pub fn set_normalise(&mut self, on: bool) {
        let at = self.position();
        if let Some(commands) = &self.commands {
            let _ = commands.send(Command::Normalise(on, at));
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
    mut normalise: bool,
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
    let mut normaliser: Option<Normaliser> = None;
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
        let seek = match command {
            Some(Command::Seek(to)) => Some(to),
            Some(Command::Normalise(on, at)) => {
                normalise = on;
                Some(at)
            }
            None => None,
        };
        if let Some(to) = seek {
            let ts = (to.as_micros() as i64).rescale((1, 1_000_000), rescale::TIME_BASE);
            input.seek(ts, ..ts).map_err(|e| format!("seek: {e}"))?;
            decoder.flush();
            resampler = Resampler::default();
            normaliser = None;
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
            let mut out = Output {
                resampler: &mut resampler,
                normalise: &mut normalise,
                normaliser: &mut normaliser,
                queue,
                shared,
                generation,
                time_base,
                rate,
                channels,
                next: &mut next,
            };
            out.decoded(&mut decoder, &mut frame);
            out.finish();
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
        Output {
            resampler: &mut resampler,
            normalise: &mut normalise,
            normaliser: &mut normaliser,
            queue,
            shared,
            generation,
            time_base,
            rate,
            channels,
            next: &mut next,
        }
        .decoded(&mut decoder, &mut frame);
    }
}

/// Where decoded audio goes: through the normaliser (if it's on) and the
/// resampler into the device queue.
struct Output<'a> {
    resampler: &'a mut Resampler,
    /// Normalising the volume (turned off if the filter can't be made).
    normalise: &'a mut bool,
    /// The filter, once a frame has shown what it takes.
    normaliser: &'a mut Option<Normaliser>,
    queue: &'a AudioQueue,
    shared: &'a Shared,
    generation: u64,
    time_base: ffmpeg::Rational,
    rate: i64,
    channels: usize,
    /// PTS (90 kHz) of the next sample, for frames without timestamps.
    next: &'a mut Option<i64>,
}

impl Output<'_> {
    /// Queue every frame the decoder has ready.
    fn decoded(&mut self, decoder: &mut ffmpeg::decoder::Audio, frame: &mut ffmpeg::frame::Audio) {
        while decoder.receive_frame(frame).is_ok() {
            let pts = frame
                .timestamp()
                .or(frame.pts())
                .map(|t| to_90k(t, self.time_base))
                .or(*self.next)
                .unwrap_or(0);
            // The first sample of the file is position 0.
            let _ =
                self.shared
                    .start
                    .compare_exchange(UNSET, pts, Ordering::AcqRel, Ordering::Acquire);
            if !*self.normalise {
                self.play(frame, pts);
                continue;
            }
            if !self.normaliser.as_ref().is_some_and(|n| n.fits(frame)) {
                // Anything held back by one for another format is lost.
                match Normaliser::new(frame, pts) {
                    Ok(n) => *self.normaliser = Some(n),
                    Err(e) => {
                        // Play it as it is rather than not at all.
                        tracing::warn!(error = %e, "can't normalise volume");
                        *self.normalise = false;
                        *self.normaliser = None;
                        self.play(frame, pts);
                        continue;
                    }
                }
            }
            let normaliser = self.normaliser.as_mut().expect("made above");
            if let Err(e) = normaliser.push(frame) {
                tracing::warn!(error = %e, "volume normalising failed");
            }
            self.drain();
        }
    }

    /// The end of the file: out with what the normaliser holds back.
    fn finish(&mut self) {
        if let Some(normaliser) = self.normaliser.as_mut().filter(|_| *self.normalise) {
            let _ = normaliser.flush();
            self.drain();
        }
    }

    /// Play whatever the normaliser has ready.
    fn drain(&mut self) {
        let mut out = ffmpeg::frame::Audio::empty();
        loop {
            let Some(normaliser) = self.normaliser.as_mut() else {
                return;
            };
            let Some(pts) = normaliser.pull(&mut out) else {
                return;
            };
            self.play(&out, pts);
        }
    }

    /// Resample `frame` (which starts at `pts`) and queue it.
    fn play(&mut self, frame: &ffmpeg::frame::Audio, pts: i64) {
        let samples = match self.resampler.run(frame, self.queue.format()) {
            Ok(s) if !s.is_empty() => s,
            Ok(_) => return,
            Err(e) => {
                tracing::warn!(error = %e, "music resample failed");
                return;
            }
        };
        *self.next = Some(pts + (samples.len() / self.channels) as i64 * 90_000 / self.rate);
        self.queue.push(self.generation, pts, samples);
    }
}

/// FFmpeg's `loudnorm` filter ([`NORMALISE`]), for audio of one format. It
/// holds a few seconds back to look ahead, so what comes out is timed by
/// counting samples from where the first went in.
struct Normaliser {
    graph: ffmpeg::filter::Graph,
    /// What it was made for: sample format, channels, rate.
    takes: (ffmpeg::format::Sample, i32, u32),
    /// PTS (90 kHz) of the first sample in.
    start: i64,
    /// Samples in and out so far.
    fed: i64,
    out: i64,
}

impl Normaliser {
    fn new(frame: &ffmpeg::frame::Audio, start: i64) -> Result<Self, ffmpeg::Error> {
        let layout = frame.channel_layout();
        let channels = if layout.channels() > 0 {
            layout.channels()
        } else {
            i32::from(frame.channels())
        };
        let layout = if layout.bits() != 0 {
            format!("channel_layout=0x{:x}", layout.bits())
        } else {
            format!("channels={channels}")
        };
        let rate = frame.rate().max(1);
        let args = format!(
            "time_base=1/{rate}:sample_rate={rate}:sample_fmt={}:{layout}",
            frame.format().name()
        );
        let mut graph = ffmpeg::filter::Graph::new();
        let source = ffmpeg::filter::find("abuffer").ok_or(ffmpeg::Error::FilterNotFound)?;
        let sink = ffmpeg::filter::find("abuffersink").ok_or(ffmpeg::Error::FilterNotFound)?;
        graph.add(&source, "in", &args)?;
        graph.add(&sink, "out", "")?;
        graph.output("in", 0)?.input("out", 0)?.parse(NORMALISE)?;
        graph.validate()?;
        Ok(Self {
            graph,
            takes: (frame.format(), channels, rate),
            start,
            fed: 0,
            out: 0,
        })
    }

    /// It takes audio like `frame`.
    fn fits(&self, frame: &ffmpeg::frame::Audio) -> bool {
        let channels = match frame.channel_layout().channels() {
            0 => i32::from(frame.channels()),
            n => n,
        };
        self.takes == (frame.format(), channels, frame.rate().max(1))
    }

    fn push(&mut self, frame: &mut ffmpeg::frame::Audio) -> Result<(), ffmpeg::Error> {
        // Its own clock: samples since it started.
        frame.set_pts(Some(self.fed));
        self.fed += frame.samples() as i64;
        let mut source = self.graph.get("in").ok_or(ffmpeg::Error::Bug)?;
        source.source().add(frame)
    }

    fn flush(&mut self) -> Result<(), ffmpeg::Error> {
        let mut source = self.graph.get("in").ok_or(ffmpeg::Error::Bug)?;
        source.source().flush()
    }

    /// The next normalised audio, and the PTS (90 kHz) it starts at.
    fn pull(&mut self, frame: &mut ffmpeg::frame::Audio) -> Option<i64> {
        let mut sink = self.graph.get("out")?;
        sink.sink().frame(frame).ok()?;
        let rate = i64::from(frame.rate().max(1));
        let pts = self.start + self.out * 90_000 / rate;
        self.out += frame.samples() as i64;
        Some(pts)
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

    /// RMS of 20 s of a 440 Hz tone at `level` after normalising (the last
    /// 10 s, once it's settled), at 48 kHz.
    fn normalised_rms(level: f32) -> f32 {
        ffmpeg::init().unwrap();
        use ffmpeg::format::{Sample, sample::Type};
        let rate = 48_000;
        let layout = ffmpeg::ChannelLayout::MONO;
        let mut normaliser = None::<Normaliser>;
        let mut resampler = Resampler::default();
        let out_format = OutputFormat { rate, channels: 1 };
        let mut heard = Vec::new();
        let mut take = |normaliser: &mut Normaliser, heard: &mut Vec<f32>| {
            let mut out = ffmpeg::frame::Audio::empty();
            while normaliser.pull(&mut out).is_some() {
                heard.extend(resampler.run(&out, out_format).unwrap());
            }
        };
        for block in 0..20 * rate / 1024 {
            let mut frame = ffmpeg::frame::Audio::new(Sample::F32(Type::Packed), 1024, layout);
            frame.set_rate(rate);
            for (i, x) in frame.plane_mut::<f32>(0).iter_mut().enumerate() {
                let t = (block * 1024 + i as u32) as f32 / rate as f32;
                *x = level * (t * 440.0 * std::f32::consts::TAU).sin();
            }
            let n = normaliser.get_or_insert_with(|| Normaliser::new(&frame, 0).unwrap());
            n.push(&mut frame).unwrap();
            take(n, &mut heard);
        }
        let n = normaliser.as_mut().unwrap();
        n.flush().unwrap();
        take(n, &mut heard);
        assert!(heard.len() > 19 * rate as usize, "all of it comes out");
        let tail = &heard[heard.len() - 10 * rate as usize..];
        (tail.iter().map(|x| x * x).sum::<f32>() / tail.len() as f32).sqrt()
    }

    #[test]
    fn normalising_evens_out_loudness() {
        // −30 dBFS and −6 dBFS: 24 dB apart (16 times) going in.
        let (quiet, loud) = (normalised_rms(0.0316), normalised_rms(0.5));
        let apart = 20.0 * (loud / quiet).log10();
        assert!(apart.abs() < 1.5, "{apart:.1} dB apart after normalising");
        assert!(loud < 0.5, "the loud one is turned down");
    }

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
        let mut player = MusicPlayer::open(Path::new(&path), None, 0.0, false).expect("opens");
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
