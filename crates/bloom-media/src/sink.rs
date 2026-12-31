use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::mpsc::{Receiver, SyncSender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use bloom_engine::{FileInfo, StreamSink};
use ffmpeg_next as ffmpeg;

use crate::VideoFrame;
use crate::audio::{AudioOutput, AudioQueue};
use crate::clock::Clock;
use crate::control::VideoControl;
use crate::decode::{self, AudioSelection, Outputs};
use crate::file::{self, Files, Request};
use crate::input::{self, Chunk, Generation};
use crate::rate::Rate;
use crate::secondary::Secondary;
use crate::video::Out;
use crate::{audio_decode, video};

/// Stream chunks buffered ahead of the demuxer (~32 × 192 KiB ≈ 6 MiB).
const CHUNK_QUEUE: usize = 32;
/// Compressed packets queued per decoder. Generous, because packets are
/// small and a deep queue keeps audio flowing while video decode is busy.
const VIDEO_PACKETS: usize = 96 + 60 * (crate::control::MAX_AUDIO_DELAY_MS as usize / 1000);
const AUDIO_PACKETS: usize = 512;
/// Decoded frames buffered ahead of presentation.
const FRAME_QUEUE: usize = 6;
/// Longest single sleep while waiting for a frame, so flushes are noticed.
const MAX_WAIT: Duration = Duration::from_millis(20);
/// Audio and video further apart than this are on different timelines
/// (e.g. right after a clip change): don't sync to audio.
const SYNC_RANGE: i64 = 5 * 90_000;
/// Frames later than this behind audio are dropped to catch up…
const DROP_LATE: i64 = 9_000; // 100 ms
/// …unless nothing has been shown for this long (never freeze entirely).
const MAX_FREEZE: Duration = Duration::from_millis(500);
/// When paced by audio, frames are handed over this far ahead of their
/// time, so the display can pick (and blend) frames for each screen refresh
/// against the clock itself.
const LEAD: i64 = 9_000; // 100 ms

/// [`StreamSink`] that demuxes and decodes with FFmpeg, plays audio, and
/// presents video frames in sync with it via a callback.
pub struct FfmpegSink {
    tx: Option<SyncSender<Chunk>>,
    latest: Arc<Generation>,
    selection: Arc<AudioSelection>,
    /// Last presented video PTS (fallback clock for libbluray).
    video_pts: Arc<AtomicI64>,
    audio: Option<Arc<AudioQueue>>,
    /// Holds the audio delay, which shifts the clock.
    control: Arc<VideoControl>,
    /// Secondary audio file being mixed in (decoder thread lives here).
    secondary: Option<Secondary>,
    paused: Arc<AtomicBool>,
    /// How fast, and which way, it plays.
    rate: Arc<Rate>,
    /// Files are to play backwards (from the next request).
    reverse: bool,
    /// File requests for the demux thread, and the file playing.
    files: Arc<Files>,
    file: Option<PathBuf>,
    threads: Vec<JoinHandle<()>>,
    /// Dropped last, after the threads feeding it have stopped.
    output: Option<AudioOutput>,
}

impl FfmpegSink {
    /// `on_frame` is called from the presenter thread when a frame is due
    /// (up to [`LEAD`] early when paced by audio: show it against [`StreamSink::clock`]).
    ///
    /// If no audio device can be opened, playback continues silently.
    /// `audio_device` is an [`AudioDevice::id`](crate::AudioDevice) to play
    /// through (`None`, or a device that's gone: the system default).
    /// `control` carries the video settings (HDR, hardware decoding, the
    /// size frames are shown at) and full-size frames for screenshots.
    pub fn new(
        audio_device: Option<&str>,
        control: Arc<VideoControl>,
        on_frame: impl Fn(VideoFrame) + Send + 'static,
    ) -> Result<Self, ffmpeg::Error> {
        ffmpeg::init()?;
        // Subtitle/IG streams are handled by libbluray; their probe warnings are noise.
        ffmpeg::util::log::set_level(ffmpeg::util::log::Level::Error);

        let output = AudioOutput::open(audio_device)
            .inspect_err(|e| tracing::warn!(error = %e, "no audio output; playing silently"))
            .ok();
        let audio = output.as_ref().map(AudioOutput::queue);

        let (tx, inbox) = input::channel(CHUNK_QUEUE);
        let inbox = Arc::new(Mutex::new(inbox));
        let latest = Arc::new(Generation::default());
        let selection = Arc::new(AudioSelection::default());
        let video_pts = Arc::new(AtomicI64::new(-1));
        let paused = Arc::new(AtomicBool::new(false));
        let rate = Arc::new(Rate::default());
        let files = Arc::new(Files::default());
        let (video_tx, video_rx) = std::sync::mpsc::sync_channel(VIDEO_PACKETS);
        let (audio_tx, audio_rx) = std::sync::mpsc::sync_channel(AUDIO_PACKETS);
        let (frame_tx, frame_rx) = std::sync::mpsc::sync_channel(FRAME_QUEUE);

        let spawn = |name: &str, f: Box<dyn FnOnce() + Send>| {
            std::thread::Builder::new()
                .name(name.into())
                .spawn(f)
                .map_err(|_| ffmpeg::Error::Bug)
        };
        let threads = vec![
            spawn("bloom-demux", {
                let (latest, selection, control, files) = (
                    latest.clone(),
                    selection.clone(),
                    control.clone(),
                    files.clone(),
                );
                let out = Outputs {
                    video: video_tx,
                    audio: audio_tx,
                };
                Box::new(move || decode::run(inbox, latest, selection, out, control, files))
            })?,
            spawn("bloom-video", {
                let latest = latest.clone();
                let control = control.clone();
                Box::new(move || video::run(video_rx, latest, frame_tx, control))
            })?,
            spawn("bloom-audiodec", {
                let (latest, audio, rate, control) = (
                    latest.clone(),
                    audio.clone(),
                    rate.clone(),
                    control.clone(),
                );
                Box::new(move || audio_decode::run(audio_rx, latest, audio, rate, control))
            })?,
            spawn("bloom-present", {
                let (latest, video_pts, audio, paused, rate, control) = (
                    latest.clone(),
                    video_pts.clone(),
                    audio.clone(),
                    paused.clone(),
                    rate.clone(),
                    control.clone(),
                );
                Box::new(move || {
                    present(
                        frame_rx,
                        &latest,
                        &video_pts,
                        &paused,
                        Heard {
                            audio: audio.as_deref(),
                            control: &control,
                            rate: &rate,
                        },
                        on_frame,
                    )
                })
            })?,
        ];

        Ok(Self {
            tx: Some(tx),
            latest,
            selection,
            video_pts,
            audio,
            control,
            secondary: None,
            paused,
            rate,
            reverse: false,
            files,
            file: None,
            threads,
            output,
        })
    }

    fn heard(&self) -> Heard<'_> {
        Heard {
            audio: self.audio.as_deref(),
            control: &self.control,
            rate: &self.rate,
        }
    }

    /// Where a media file's subtitles go, as they're decoded (a little
    /// ahead of playback). Called from the demux thread.
    pub fn on_subtitles(&self, f: impl Fn(crate::SubtitleEvent) + Send + 'static) {
        self.files.set_on_subtitle(Box::new(f));
    }

    /// Play the file at `path` from `start`, dropping what's queued.
    fn request_file(&mut self, path: PathBuf, start: Duration) {
        self.set_paused(false);
        // Set with the request, so the presenter sees it with its frames.
        self.rate.set_reverse(self.reverse);
        let reverse = self.reverse;
        let generation = self.files.ask(
            Request {
                path,
                start,
                reverse,
            },
            &self.latest,
        );
        self.video_pts.store(-1, Ordering::Release);
        if let Some(audio) = &self.audio {
            audio.clear(generation);
        }
        // Wakes the demux thread if it's waiting for data (the file had
        // ended); if the queue's full of these, one's already waiting.
        if let Some(tx) = &self.tx {
            let _ = tx.try_send(Chunk::Flush);
        }
    }
}

impl StreamSink for FfmpegSink {
    fn push(&mut self, data: &[u8]) {
        if let Some(tx) = &self.tx {
            // Blocks while the pipeline is full: this is what paces disc reads.
            let _ = tx.send(Chunk::Data(data.to_vec()));
        }
    }

    fn flush(&mut self) {
        self.set_paused(false);
        // A disc's stream only plays forwards.
        self.rate.set_reverse(false);
        let generation = self.latest.bump();
        self.video_pts.store(-1, Ordering::Release);
        if let Some(audio) = &self.audio {
            audio.clear(generation);
        }
        if let Some(tx) = &self.tx {
            let _ = tx.send(Chunk::Flush);
        }
    }

    fn end_of_data(&mut self) {
        if let Some(tx) = &self.tx {
            let _ = tx.send(Chunk::End);
        }
    }

    fn set_timeline(&mut self, offset: Option<i64>) {
        if let Some(audio) = &self.audio {
            audio.set_timeline(offset);
        }
    }

    fn set_secondary_audio(
        &mut self,
        path: Option<&std::path::Path>,
    ) -> Result<Option<String>, String> {
        let audio = self.audio.as_ref().ok_or("no audio output")?;
        audio.set_secondary(None);
        self.secondary = None; // stops the previous decoder
        let Some(path) = path else { return Ok(None) };
        let secondary = Secondary::open(path, audio.format())?;
        audio.set_secondary(Some(secondary.shared()));
        let name = secondary.name.clone();
        self.secondary = Some(secondary);
        Ok(Some(name))
    }

    fn set_secondary_mix(&mut self, gain: f32, offset_ms: i64) {
        if let Some(s) = &self.secondary {
            let shared = s.shared();
            shared.set_gain(gain);
            shared.set_offset_ms(offset_ms);
        }
    }

    fn set_audio_device(&mut self, device: Option<String>) {
        if let Some(output) = &mut self.output
            && let Err(e) = output.switch(device.as_deref())
        {
            tracing::warn!(error = %e, ?device, "cannot switch audio device");
        }
    }

    fn set_volume(&mut self, gain: f32) {
        if let Some(audio) = &self.audio {
            audio.set_gain(gain);
        }
    }

    fn set_paused(&mut self, paused: bool) {
        self.paused.store(paused, Ordering::Release);
        if let Some(audio) = &self.audio {
            audio.set_paused(paused);
        }
    }

    fn set_speed(&mut self, speed: f32) {
        self.rate.set_speed(speed);
    }

    fn set_reverse(&mut self, reverse: bool) {
        self.reverse = reverse;
    }

    fn select_audio(&mut self, pid: Option<u16>) {
        self.selection.set(pid);
    }

    fn pts(&self) -> Option<i64> {
        presentation_pts(self.heard(), &self.video_pts)
    }

    fn open_file(&mut self, path: &Path, start: Duration) -> Result<FileInfo, String> {
        let info = file::probe(path)?;
        self.file = Some(path.to_path_buf());
        self.request_file(path.to_path_buf(), start);
        Ok(info)
    }

    fn seek_file(&mut self, to: Duration) {
        if let Some(path) = self.file.clone() {
            self.request_file(path, to);
        }
    }

    fn file_ended(&self) -> bool {
        self.files.has_ended(&self.latest)
    }

    fn clock(&self) -> Option<bloom_engine::PtsClock> {
        let (audio, video_pts, control, rate) = (
            self.audio.clone(),
            self.video_pts.clone(),
            self.control.clone(),
            self.rate.clone(),
        );
        Some(Arc::new(move || {
            let heard = Heard {
                audio: audio.as_deref(),
                control: &control,
                rate: &rate,
            };
            presentation_pts(heard, &video_pts)
        }))
    }
}

/// The audio clock, and what turns it into the time to show.
#[derive(Clone, Copy)]
struct Heard<'a> {
    audio: Option<&'a AudioQueue>,
    control: &'a VideoControl,
    rate: &'a Rate,
}

impl Heard<'_> {
    /// The time whose picture belongs on screen at `now`: the time being
    /// heard, moved by the audio delay. `None` while no audio plays.
    fn picture_pts(self, now: Instant) -> Option<i64> {
        let heard = self.audio?.clock(now)?;
        Some(heard + self.control.audio_delay_ticks(self.rate.speed()))
    }
}

/// What's being presented: the audio clock, else the last shown video frame.
fn presentation_pts(heard: Heard<'_>, video_pts: &AtomicI64) -> Option<i64> {
    if let Some(pts) = heard.picture_pts(Instant::now()) {
        return Some(pts);
    }
    let p = video_pts.load(Ordering::Acquire);
    (p >= 0).then_some(p)
}

impl Drop for FfmpegSink {
    fn drop(&mut self) {
        // Closing the chunk channel ends the demuxer, which closes the packet
        // channels (ending both decoders), which closes the frame channel
        // (ending the presenter).
        self.latest.bump();
        self.tx = None;
        for t in self.threads.drain(..) {
            let _ = t.join();
        }
    }
}

fn present(
    frames: Receiver<(u64, Out)>,
    latest: &Generation,
    video_pts: &AtomicI64,
    paused: &AtomicBool,
    heard: Heard<'_>,
    on_frame: impl Fn(VideoFrame),
) {
    let rate = heard.rate;
    let mut clock = Clock::default();
    let mut feed = Feed::new(frames);
    let mut current = None;
    let mut last_shown = Instant::now();
    let mut stats = SyncStats::default();

    'frames: while let Some((generation, frame)) = feed.next(latest, rate) {
        if current != Some(generation) {
            clock.reset();
            current = Some(generation);
        }
        loop {
            // Hold the next frame while paused (the wall clock is rebased
            // afterwards by `Clock`'s lateness handling).
            while paused.load(Ordering::Acquire) {
                std::thread::sleep(MAX_WAIT);
                if generation != latest.get() {
                    continue 'frames;
                }
            }
            let now = Instant::now();
            let audio_pts = heard
                .picture_pts(now)
                .filter(|a| (frame.pts - a).abs() < SYNC_RANGE);
            let wait = match audio_pts {
                Some(a) => {
                    let ahead = frame.pts - a;
                    if ahead < -DROP_LATE && now - last_shown < MAX_FREEZE {
                        stats.dropped += 1;
                        continue 'frames; // late: drop to catch up with audio
                    }
                    // `LEAD` of the stream's time: less or more of the
                    // wall clock's, at other speeds.
                    let ahead = (ahead - LEAD) as f64 / f64::from(rate.speed());
                    Duration::from_micros(ahead.max(0.0) as u64 * 1_000 / 90)
                }
                None => clock.delay(frame.pts, now, rate.speed(), feed.backwards),
            };
            if wait.is_zero() {
                break;
            }
            std::thread::sleep(wait.min(MAX_WAIT));
            // Playing backwards: take in the next stretch meanwhile.
            feed.poll(latest);
            if generation != latest.get() {
                continue 'frames;
            }
        }
        video_pts.store(frame.pts, Ordering::Release);
        last_shown = Instant::now();
        // Audio-paced frames go out `LEAD` early; report when they're due.
        stats.shown(frame.pts - LEAD, heard.picture_pts(last_shown));
        on_frame(frame);
    }
}

/// The frames to present, in the order they're shown. Going forwards,
/// that's as they come; backwards, each stretch is gathered and shown last
/// frame first, while the next stretch (the one before it) comes in.
struct Feed {
    rx: Receiver<(u64, Out)>,
    /// The generation the frames held are for.
    generation: Option<u64>,
    /// It's playing backwards.
    backwards: bool,
    /// Being shown: the next one is the last.
    showing: Vec<VideoFrame>,
    /// The stretch coming in…
    incoming: Vec<VideoFrame>,
    /// …and one that's all in, to show after this one.
    complete: Option<Vec<VideoFrame>>,
}

impl Feed {
    fn new(rx: Receiver<(u64, Out)>) -> Self {
        Self {
            rx,
            generation: None,
            backwards: false,
            showing: Vec::new(),
            incoming: Vec::new(),
            complete: None,
        }
    }

    /// The next frame to show, and its generation; `None` when the video
    /// thread's gone (shutting down).
    fn next(&mut self, latest: &Generation, rate: &Rate) -> Option<(u64, VideoFrame)> {
        loop {
            if self.generation.is_some_and(|g| g != latest.get()) {
                self.forget();
            }
            if let (Some(generation), Some(frame)) = (self.generation, self.showing.pop()) {
                return Some((generation, frame));
            }
            if let Some(stretch) = self.complete.take() {
                self.showing = stretch;
                continue;
            }
            let (generation, out) = self.rx.recv().ok()?;
            self.take(generation, out, latest, rate);
        }
    }

    /// Take in what's come, without waiting (backwards, while a stretch is
    /// being shown and the next isn't all in).
    fn poll(&mut self, latest: &Generation) {
        while self.backwards && self.complete.is_none() {
            let Ok((generation, out)) = self.rx.try_recv() else {
                return;
            };
            if Some(generation) != self.generation || generation != latest.get() {
                continue; // stale
            }
            self.add(out);
        }
    }

    fn take(&mut self, generation: u64, out: Out, latest: &Generation, rate: &Rate) {
        if generation != latest.get() {
            return; // flushed while queued
        }
        if self.generation != Some(generation) {
            self.forget();
            self.generation = Some(generation);
            self.backwards = rate.reverse();
        }
        self.add(out);
    }

    fn add(&mut self, out: Out) {
        match out {
            Out::Frame(frame) if self.backwards => self.incoming.push(frame),
            Out::Frame(frame) => self.showing.push(frame),
            Out::StretchEnd if self.backwards => {
                self.complete = Some(std::mem::take(&mut self.incoming));
            }
            Out::StretchEnd => {}
        }
    }

    fn forget(&mut self) {
        self.generation = None;
        self.showing.clear();
        self.incoming.clear();
        self.complete = None;
    }
}

/// Periodic A/V sync diagnostics (`RUST_LOG=bloom_media=debug`).
struct SyncStats {
    since: Instant,
    shown: u32,
    dropped: u32,
}

impl Default for SyncStats {
    fn default() -> Self {
        Self {
            since: Instant::now(),
            shown: 0,
            dropped: 0,
        }
    }
}

impl SyncStats {
    fn shown(&mut self, video: i64, audio: Option<i64>) {
        self.shown += 1;
        if self.since.elapsed() >= Duration::from_secs(2) {
            let offset_ms = audio.map(|a| (video - a) / 90);
            tracing::debug!(
                fps = self.shown / 2,
                dropped = self.dropped,
                ?offset_ms,
                "a/v sync"
            );
            *self = Self::default();
        }
    }
}
