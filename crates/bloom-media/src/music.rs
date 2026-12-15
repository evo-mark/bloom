//! Music: audio files (FLAC, MP3, AAC, Opus, …) played one after another,
//! through the same output (and clock) as films.
//!
//! ```text
//!  file ──FFmpeg demux + decode──▶ [loudnorm] ──▶ resample ──PCM──▶ device queue (cpal)
//!        (one thread, a little ahead of the device)              └─▶ clock = position
//!  next file ──opened and started on its own thread, ready to follow on──┘
//! ```
//!
//! Songs play gaplessly: the song to follow is opened and its first couple
//! of seconds decoded on another thread while this one plays, and when this
//! one's last sample is queued, the next one's first follows straight after
//! it, on the same output, with no break. The player records where in the
//! output each song starts, so it can say which is audible and how far in.
//!
//! With volume normalising on, every song is brought to the same loudness
//! (EBU R128) by FFmpeg's `loudnorm` filter before it's resampled.
//!
//! Seeking bumps a generation: queued audio of the old position is
//! dropped, and decoding carries on from the new one.

use std::cell::Cell;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use ffmpeg::format::context::Input;
use ffmpeg::{Rescale, media, rescale};
use ffmpeg_next as ffmpeg;

use crate::audio::{AudioOutput, AudioQueue, OutputFormat};
use crate::audio_decode::Resampler;
use crate::cd;
use crate::decode::to_90k;

/// Decode at most this far ahead of what the device is playing.
const AHEAD: Duration = Duration::from_millis(500);
/// From a CD: further, to ride out the drive seeking (to get the next
/// track ready) or spinning up again.
const CD_AHEAD: Duration = Duration::from_secs(3);
/// How much of the next song is decoded before it's needed.
const PREPARED: Duration = Duration::from_secs(2);
/// The shortest the decoder waits for a command while it has nothing to
/// do (while the next song's being got ready, it looks this often).
const IDLE: Duration = Duration::from_millis(10);
/// The longest it waits: paused, or with nothing left to decode.
const MOST_IDLE: Duration = Duration::from_millis(250);
/// With its buffer full, it waits until this much has played out, then
/// decodes it again in one go (rather than a little every few
/// milliseconds; paused, it never plays out, so it waits [`MOST_IDLE`]).
const REFILL: Duration = Duration::from_millis(150);

/// Identifies one song within a player: the first is 0, each one asked to
/// follow gets the next number.
pub type SongId = u64;

enum Command {
    /// Jump to a point in a song (the one audible, which decoding may
    /// already have moved on from).
    Seek(SongId, Duration),
    /// Normalise the volume (or stop), carrying on from this point.
    Normalise(bool, SongId, Duration),
    /// Play this after the current song (or nothing).
    Next(Option<(SongId, PathBuf)>),
}

/// Loudness every song is brought to with normalising on (LUFS: what Apple
/// Music aims for), its highest peak (dBTP, leaving room so nothing clips)
/// and loudness range (LU).
const NORMALISE: &str = "loudnorm=I=-16:TP=-1.5:LRA=11";

/// Where a song starts in the output.
#[derive(Debug, Clone, Copy)]
struct Start {
    id: SongId,
    /// PTS (90 kHz) of its first sample.
    pts: i64,
    duration: Option<Duration>,
}

/// Shared between the player and its decoder thread.
#[derive(Default)]
struct Shared {
    /// Decoding has reached the end of the last song (since the last seek)
    /// and there's nothing to follow it.
    ended: AtomicBool,
    /// Where each song still to be heard (or being heard) starts.
    starts: Mutex<Vec<Start>>,
}

impl Shared {
    fn starts(&self) -> std::sync::MutexGuard<'_, Vec<Start>> {
        self.starts.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// Playing audio files, one after another. Dropping it stops playback.
pub struct MusicPlayer {
    output: AudioOutput,
    queue: Arc<AudioQueue>,
    shared: Arc<Shared>,
    commands: Option<Sender<Command>>,
    thread: Option<JoinHandle<()>>,
    paused: bool,
    /// The song audible, its length and the position in it, as last known:
    /// shown while the clock isn't running (just started, seeking, at the
    /// end).
    current: Cell<(SongId, Option<Duration>)>,
    last: Cell<Duration>,
    /// The song asked to follow, and the last number given out.
    next: Option<(SongId, PathBuf)>,
    ids: SongId,
}

impl MusicPlayer {
    /// Start playing `path` (song 0) through `device` (an
    /// [`AudioDevice::id`](crate::AudioDevice); `None`, or a device that's
    /// gone: the system default) at `gain` (0..=1).
    /// `normalise`: bring it to the same loudness as every other song.
    /// `paused`: ready to play, but silent until unpaused.
    pub fn open(
        path: &Path,
        device: Option<&str>,
        gain: f32,
        normalise: bool,
        paused: bool,
    ) -> Result<Self, String> {
        ffmpeg::init().map_err(|e| e.to_string())?;
        // Timestamp warnings on ordinary MP3s are noise.
        ffmpeg::util::log::set_level(ffmpeg::util::log::Level::Error);
        let source = Source::open(path, 0)?;
        let duration = source.duration;
        let output = AudioOutput::open(device)?;
        let queue = output.queue();
        queue.set_gain(gain);
        queue.set_paused(paused);
        let shared = Arc::new(Shared::default());
        shared.starts().push(Start {
            id: 0,
            pts: 0,
            duration,
        });
        let (commands, inbox) = mpsc::channel();
        let thread = {
            let (queue, shared) = (queue.clone(), shared.clone());
            std::thread::Builder::new()
                .name("bloom-music".into())
                .spawn(move || {
                    let name = source.path.display().to_string();
                    if let Err(e) = Decoder::new(source, &queue, &shared, normalise).run(&inbox) {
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
            paused,
            current: Cell::new((0, duration)),
            last: Cell::new(Duration::ZERO),
            next: None,
            ids: 0,
        })
    }

    /// Bring the song audible, and the position in it, up to date.
    fn update(&self) {
        let Some(pts) = self.queue.clock(Instant::now()) else {
            return;
        };
        let starts = self.shared.starts();
        let Some(start) = starts
            .iter()
            .rev()
            .find(|s| s.pts <= pts)
            .or(starts.first())
        else {
            return;
        };
        let at = Duration::from_micros((pts - start.pts).max(0) as u64 * 1_000_000 / 90_000);
        let at = start.duration.map_or(at, |d| at.min(d));
        self.current.set((start.id, start.duration));
        self.last.set(at);
    }

    /// The song audible now: 0 for the one opened, then the numbers
    /// [`Self::set_next`] gave out.
    pub fn song(&self) -> SongId {
        self.update();
        self.current.get().0
    }

    /// The audible song's length, if it says.
    pub fn duration(&self) -> Option<Duration> {
        self.update();
        self.current.get().1
    }

    /// Where playback is in the audible song.
    pub fn position(&self) -> Duration {
        self.update();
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

    /// Jump to `to` (clamped to the song) in the audible song.
    pub fn seek(&mut self, to: Duration) {
        let (song, duration) = (self.song(), self.current.get().1);
        let to = duration.map_or(to, |d| to.min(d));
        self.last.set(to);
        self.send(Command::Seek(song, to));
    }

    /// Normalise the volume (or stop), carrying on from the same place.
    pub fn set_normalise(&mut self, on: bool) {
        let (song, at) = (self.song(), self.position());
        self.send(Command::Normalise(on, song, at));
    }

    /// Play `path` straight after the song playing (or nothing more, for
    /// `None`), without a break: it's made ready in the background. The
    /// number it'll be known by, once it's audible.
    pub fn set_next(&mut self, path: Option<&Path>) -> Option<SongId> {
        // The one asked for last time is playing now: this is another.
        let audible = self.song();
        if self.next.as_ref().is_some_and(|(id, _)| *id <= audible) {
            self.next = None;
        }
        if self.next.as_ref().map(|(_, p)| p.as_path()) == path {
            return self.next.as_ref().map(|(id, _)| *id);
        }
        self.next = path.map(|p| {
            self.ids += 1;
            (self.ids, p.to_path_buf())
        });
        self.send(Command::Next(self.next.clone()));
        self.next.as_ref().map(|(id, _)| *id)
    }

    fn send(&self, command: Command) {
        if let Some(commands) = &self.commands {
            let _ = commands.send(command);
        }
    }

    /// Play on another device, carrying on from the same place.
    pub fn set_device(&mut self, device: Option<&str>) {
        if let Err(e) = self.output.switch(device) {
            tracing::warn!(error = %e, ?device, "cannot switch audio device");
        }
    }

    /// Every song has been played, with nothing to follow.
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

/// Sector `sector`, as a timestamp in `time_base`.
fn sector_pts(sector: u32, time_base: ffmpeg::Rational) -> i64 {
    i64::from(sector).rescale((1, cd::SECTORS_PER_SEC as i32), time_base)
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

/// A song's file, open and decoding.
struct Source {
    id: SongId,
    path: PathBuf,
    input: Input,
    decoder: ffmpeg::decoder::Audio,
    index: usize,
    time_base: ffmpeg::Rational,
    /// PTS (90 kHz) the file starts at: its position 0.
    first: i64,
    duration: Option<Duration>,
    /// Audio decoded ahead (while getting it ready to follow another song).
    ready: VecDeque<ffmpeg::frame::Audio>,
    /// Out of packets, and everything the decoder held is in `ready`.
    drained: bool,
    /// A track of a CD, read from the drive's audio for the whole disc.
    cd: Option<CdReading>,
}

/// Where a CD track's audio is being read (in sectors).
struct CdReading {
    start: u32,
    /// The sector the next packet holds.
    next: u32,
    /// The sector after the track's last.
    end: u32,
}

impl Source {
    fn open(path: &Path, id: SongId) -> Result<Self, String> {
        let (input, cd_track) = match cd::parse_track_path(path) {
            Some((device, number)) => {
                let track = cd::read_toc(&device)?
                    .audio_tracks()
                    .into_iter()
                    .find(|t| t.number == number)
                    .ok_or("no such track on the CD")?;
                let mut input = cd::open_input(&device, false)?;
                cd::seek(&mut input, track.start)?;
                (input, Some(track))
            }
            None => (
                ffmpeg::format::input(path).map_err(|e| e.to_string())?,
                None,
            ),
        };
        let stream = input
            .streams()
            .best(media::Type::Audio)
            .ok_or("no audio in this file")?;
        let index = stream.index();
        let time_base = stream.time_base();
        let (first, duration) = match cd_track {
            Some(track) => (
                to_90k(sector_pts(track.start, time_base), time_base),
                Some(track.duration()),
            ),
            None => (
                match stream.start_time() {
                    ffmpeg::ffi::AV_NOPTS_VALUE => 0,
                    t => to_90k(t, time_base),
                },
                file_duration(&input, &stream),
            ),
        };
        let decoder = ffmpeg::codec::Context::from_parameters(stream.parameters())
            .and_then(|c| c.decoder().audio())
            .map_err(|e| e.to_string())?;
        Ok(Self {
            id,
            path: path.to_path_buf(),
            input,
            decoder,
            index,
            time_base,
            first,
            duration,
            ready: VecDeque::new(),
            drained: false,
            cd: cd_track.map(|t| CdReading {
                start: t.start,
                next: t.start,
                end: t.start + t.sectors,
            }),
        })
    }

    /// The next packet (and its stream's index); `None` at the end (of a
    /// CD track: its last sector).
    fn read(&mut self) -> Option<(usize, ffmpeg::Packet)> {
        if self.cd.as_ref().is_some_and(|cd| cd.next >= cd.end) {
            return None;
        }
        let (stream, mut packet) = self.input.packets().next()?;
        let index = stream.index();
        if let Some(cd) = self.cd.as_mut().filter(|_| index == self.index) {
            // The CD input doesn't time its packets: they're sectors, in
            // order from where it was moved to.
            let pts = sector_pts(cd.next, self.time_base);
            packet.set_pts(Some(pts));
            packet.set_dts(Some(pts));
            cd.next += (packet.size() / cd::SECTOR_BYTES).max(1) as u32;
        }
        Some((index, packet))
    }

    /// Move to `to` into the song.
    fn seek(&mut self, to: Duration) -> Result<(), String> {
        if let Some(cd) = &mut self.cd {
            let into = to.as_millis() * u128::from(cd::SECTORS_PER_SEC) / 1000;
            let sector = (cd.start + u32::try_from(into).unwrap_or(u32::MAX)).min(cd.end);
            cd::seek(&mut self.input, sector)?;
            cd.next = sector;
            return Ok(());
        }
        let ts = (to.as_micros() as i64).rescale((1, 1_000_000), rescale::TIME_BASE);
        self.input.seek(ts, ..ts).map_err(|e| format!("seek: {e}"))
    }

    /// Open `path` and decode its first [`PREPARED`] (on its own thread),
    /// so it can follow another song without a break.
    fn prepare(path: PathBuf, id: SongId) -> Receiver<Result<Source, String>> {
        let (tx, rx) = mpsc::channel();
        let spawned = std::thread::Builder::new()
            .name("bloom-music-next".into())
            .spawn(move || {
                let prepared = Source::open(&path, id).map(|mut source| {
                    source.decode_ahead(PREPARED);
                    source
                });
                let _ = tx.send(prepared);
            });
        if let Err(e) = spawned {
            tracing::warn!(error = %e, "can't get the next song ready");
        }
        rx
    }

    /// Decode at least `amount` into `ready` (less if the file's shorter).
    fn decode_ahead(&mut self, amount: Duration) {
        let mut have = Duration::ZERO;
        let mut frame = ffmpeg::frame::Audio::empty();
        while have < amount && !self.drained {
            let mut got = |source: &mut Self, frame: &mut ffmpeg::frame::Audio| {
                while source.decoder.receive_frame(frame).is_ok() {
                    let rate = frame.rate().max(1);
                    have += Duration::from_secs_f64(frame.samples() as f64 / f64::from(rate));
                    source
                        .ready
                        .push_back(std::mem::replace(frame, ffmpeg::frame::Audio::empty()));
                }
            };
            match self.read() {
                Some((stream, packet)) => {
                    if stream == self.index && self.decoder.send_packet(&packet).is_ok() {
                        got(self, &mut frame);
                    }
                }
                None => {
                    let _ = self.decoder.send_eof();
                    got(self, &mut frame);
                    self.drained = true;
                }
            }
        }
    }
}

/// The decoder thread's state: the song decoding, and the one to follow.
struct Decoder<'a> {
    source: Source,
    queue: &'a AudioQueue,
    shared: &'a Shared,
    resampler: Resampler,
    normalise: bool,
    normaliser: Option<Normaliser>,
    frame: ffmpeg::frame::Audio,
    generation: u64,
    /// PTS (90 kHz) in the output where the song decoding starts.
    offset: i64,
    /// PTS (90 kHz) of the next sample.
    next_pts: Option<i64>,
    /// The song decoding has been decoded to its end.
    at_end: bool,
    /// The song asked to follow, and it being got ready.
    next: Option<(SongId, PathBuf)>,
    preparing: Option<Receiver<Result<Source, String>>>,
    prepared: Option<Source>,
    /// The song before this one, while it may still be heard (to seek back
    /// in it).
    previous: Option<(SongId, PathBuf, i64)>,
}

impl<'a> Decoder<'a> {
    fn new(source: Source, queue: &'a AudioQueue, shared: &'a Shared, normalise: bool) -> Self {
        queue.clear(0);
        Self {
            source,
            queue,
            shared,
            resampler: Resampler::default(),
            normalise,
            normaliser: None,
            frame: ffmpeg::frame::Audio::empty(),
            generation: 0,
            offset: 0,
            next_pts: None,
            at_end: false,
            next: None,
            preparing: None,
            prepared: None,
            previous: None,
        }
    }

    /// Keep the device queue [`AHEAD`] full until the end of the last
    /// song, following commands, until the player is dropped.
    fn run(mut self, commands: &Receiver<Command>) -> Result<(), String> {
        loop {
            self.collect_prepared();
            // Wait while there's nothing to do; act on commands either way.
            let busy = !self.at_end && self.queue.buffered() < self.ahead();
            let command = if busy {
                match commands.try_recv() {
                    Ok(c) => Some(c),
                    Err(mpsc::TryRecvError::Empty) => None,
                    Err(mpsc::TryRecvError::Disconnected) => return Ok(()),
                }
            } else {
                match commands.recv_timeout(self.idle_wait()) {
                    Ok(c) => Some(c),
                    Err(RecvTimeoutError::Timeout) => None,
                    Err(RecvTimeoutError::Disconnected) => return Ok(()),
                }
            };
            match command {
                Some(Command::Seek(song, to)) => self.seek(song, to)?,
                Some(Command::Normalise(on, song, at)) => {
                    self.normalise = on;
                    self.seek(song, at)?;
                }
                Some(Command::Next(next)) => self.set_next(next),
                None => {}
            }
            if self.at_end {
                // On to the next song as soon as it's ready.
                if self.prepared.is_some() {
                    self.follow_on();
                }
                continue;
            }
            if self.queue.buffered() < self.ahead() {
                self.decode_some();
            }
        }
    }

    /// How far ahead of the device to decode.
    fn ahead(&self) -> Duration {
        if self.source.cd.is_some() {
            CD_AHEAD
        } else {
            AHEAD
        }
    }

    /// How long to wait for a command with nothing to decode.
    fn idle_wait(&self) -> Duration {
        if self.preparing.is_some() {
            IDLE
        } else if self.at_end {
            MOST_IDLE
        } else {
            self.queue
                .buffered()
                .saturating_sub(self.ahead() - REFILL)
                .clamp(IDLE, MOST_IDLE)
        }
    }

    /// A song asked to follow: get it ready (dropping any other).
    fn set_next(&mut self, next: Option<(SongId, PathBuf)>) {
        self.prepared = None;
        self.preparing = next
            .as_ref()
            .map(|(id, path)| Source::prepare(path.clone(), *id));
        self.next = next;
        if self.next.is_none() && self.at_end {
            self.shared.ended.store(true, Ordering::Release);
        } else if self.next.is_some() {
            self.shared.ended.store(false, Ordering::Release);
        }
    }

    /// Take the next song once it's ready (or give up on it if it can't be
    /// played).
    fn collect_prepared(&mut self) {
        let Some(preparing) = &self.preparing else {
            return;
        };
        let result = match preparing.try_recv() {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Empty) => return,
            Err(mpsc::TryRecvError::Disconnected) => Err("not ready".into()),
        };
        self.preparing = None;
        match result {
            Ok(source) if self.next.as_ref().is_some_and(|(id, _)| *id == source.id) => {
                self.prepared = Some(source);
            }
            Ok(_) => {}
            Err(e) => {
                tracing::warn!(error = %e, "can't play the next song");
                self.next = None;
                if self.at_end {
                    self.shared.ended.store(true, Ordering::Release);
                }
            }
        }
    }

    /// The song decoding is done: the prepared one carries on straight
    /// after its last sample.
    fn follow_on(&mut self) {
        let Some(source) = self.prepared.take() else {
            return;
        };
        let done = std::mem::replace(&mut self.source, source);
        self.previous = Some((done.id, done.path, self.offset));
        self.next = None;
        self.offset = self.next_pts.unwrap_or(self.offset);
        // Each song is normalised on its own.
        self.normaliser = None;
        self.at_end = false;
        let mut starts = self.shared.starts();
        // Songs before the previous one can't be heard any more.
        let keep = starts.len().saturating_sub(1);
        starts.drain(..keep);
        starts.push(Start {
            id: self.source.id,
            pts: self.offset,
            duration: self.source.duration,
        });
        tracing::debug!(song = self.source.id, file = %self.source.path.display(), "next song follows on");
    }

    /// Jump to `to` in `song`: the one decoding, or the one before it if
    /// that's still the one audible.
    fn seek(&mut self, song: SongId, to: Duration) -> Result<(), String> {
        if song != self.source.id {
            let Some((id, path, offset)) = self.previous.take().filter(|(id, ..)| *id == song)
            else {
                return Ok(());
            };
            // Back to the song before: the one that followed it is got
            // ready to follow again.
            let following = (self.source.id, self.source.path.clone());
            self.source = Source::open(&path, id)?;
            self.offset = offset;
            self.set_next(Some(following));
        }
        self.source.seek(to)?;
        self.source.decoder.flush();
        self.source.ready.clear();
        self.source.drained = false;
        self.resampler = Resampler::default();
        self.normaliser = None;
        self.generation += 1;
        self.queue.clear(self.generation);
        self.next_pts = None;
        self.at_end = false;
        *self.shared.starts() = vec![Start {
            id: self.source.id,
            pts: self.offset,
            duration: self.source.duration,
        }];
        self.shared.ended.store(false, Ordering::Release);
        Ok(())
    }

    /// Decode a little more of the song and queue it.
    fn decode_some(&mut self) {
        // What was decoded ahead goes first.
        if let Some(mut frame) = self.source.ready.pop_front() {
            self.output().decoded(&mut frame);
            return;
        }
        if self.source.drained {
            self.song_ended();
            return;
        }
        let Some((stream, packet)) = self.source.read() else {
            // Out of packets: out with what the decoder holds.
            let _ = self.source.decoder.send_eof();
            self.receive();
            self.song_ended();
            return;
        };
        if stream != self.source.index {
            return;
        }
        if let Err(e) = self.source.decoder.send_packet(&packet) {
            tracing::trace!(error = %e, "music send_packet");
            return;
        }
        self.receive();
    }

    /// Queue every frame the decoder has ready.
    fn receive(&mut self) {
        let mut frame = std::mem::replace(&mut self.frame, ffmpeg::frame::Audio::empty());
        while self.source.decoder.receive_frame(&mut frame).is_ok() {
            self.output().decoded(&mut frame);
        }
        self.frame = frame;
    }

    /// The song's all decoded: out with what the normaliser holds back, and
    /// on to the next song if there is one.
    fn song_ended(&mut self) {
        self.output().finish();
        self.at_end = true;
        if self.next.is_none() {
            self.shared.ended.store(true, Ordering::Release);
        } else if self.prepared.is_some() {
            self.follow_on();
        }
    }

    fn output(&mut self) -> Output<'_> {
        Output {
            resampler: &mut self.resampler,
            normalise: &mut self.normalise,
            normaliser: &mut self.normaliser,
            queue: self.queue,
            generation: self.generation,
            time_base: self.source.time_base,
            first: self.source.first,
            offset: self.offset,
            rate: i64::from(self.queue.format().rate.max(1)),
            channels: usize::from(self.queue.format().channels).max(1),
            next: &mut self.next_pts,
        }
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
    generation: u64,
    time_base: ffmpeg::Rational,
    /// PTS (90 kHz) the song's file starts at, and where in the output it
    /// starts: a file's timestamps are moved to follow on from the song
    /// before.
    first: i64,
    offset: i64,
    rate: i64,
    channels: usize,
    /// PTS (90 kHz) of the next sample, for frames without timestamps.
    next: &'a mut Option<i64>,
}

impl Output<'_> {
    /// Queue a decoded frame.
    fn decoded(&mut self, frame: &mut ffmpeg::frame::Audio) {
        {
            let pts = frame
                .timestamp()
                .or(frame.pts())
                .map(|t| self.offset + to_90k(t, self.time_base) - self.first)
                .or(*self.next)
                .unwrap_or(self.offset);
            if !*self.normalise {
                self.play(frame, pts);
                return;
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
                        return;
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
            self.play(&mut out, pts);
        }
    }

    /// Resample `frame` (which starts at `pts`) and queue it.
    fn play(&mut self, frame: &mut ffmpeg::frame::Audio, pts: i64) {
        let samples = match self.resampler.run(frame, self.queue.format()) {
            Ok(s) if !s.is_empty() => s,
            Ok(_) => return,
            Err(e) => {
                tracing::warn!(error = %e, "music resample failed");
                return;
            }
        };
        *self.next = Some(pts + (samples.len() / self.channels) as i64 * 90_000 / self.rate);
        self.queue.push(self.generation, pts, samples, 1.0);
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
    // Not read twice over from a CD while it plays: CD tracks are
    // measured beforehand ([`cd::waveforms`]).
    if cd::parse_track_path(path).is_some() {
        return Err("no waveform for a CD".into());
    }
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
    let mut levels = Levels::default();
    let mut drain = |decoder: &mut ffmpeg::decoder::Audio| {
        while decoder.receive_frame(&mut frame).is_ok() {
            if let Ok(samples) = resampler.run(&mut frame, mono) {
                levels.take(&samples);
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
    Ok(levels.finish(slices))
}

/// A waveform being measured: the sum of squares of each block of
/// [`WAVEFORM_BLOCK`] mono samples, and the part-filled block.
#[derive(Default)]
pub(crate) struct Levels {
    blocks: Vec<f32>,
    sum: f32,
    count: usize,
}

impl Levels {
    pub(crate) fn take(&mut self, samples: &[f32]) {
        for v in samples {
            self.sum += v * v;
            self.count += 1;
            if self.count == WAVEFORM_BLOCK {
                self.blocks.push(self.sum);
                (self.sum, self.count) = (0.0, 0);
            }
        }
    }

    /// The waveform, in `slices` slices (see [`slice_levels`]).
    pub(crate) fn finish(self, slices: usize) -> Vec<f32> {
        slice_levels(&self.blocks, slices)
    }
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

    /// A 48 kHz stereo 16-bit WAV of `frames` samples, all at `level`.
    fn wav(path: &Path, frames: u32, level: i16) {
        let data = frames * 4;
        let mut bytes = Vec::new();
        bytes.extend(b"RIFF");
        bytes.extend((36 + data).to_le_bytes());
        bytes.extend(b"WAVEfmt ");
        bytes.extend(16u32.to_le_bytes());
        bytes.extend(1u16.to_le_bytes()); // PCM
        bytes.extend(2u16.to_le_bytes());
        bytes.extend(48_000u32.to_le_bytes());
        bytes.extend((48_000u32 * 4).to_le_bytes());
        bytes.extend(4u16.to_le_bytes());
        bytes.extend(16u16.to_le_bytes());
        bytes.extend(b"data");
        bytes.extend(data.to_le_bytes());
        for _ in 0..frames * 2 {
            bytes.extend(level.to_le_bytes());
        }
        std::fs::write(path, bytes).unwrap();
    }

    #[test]
    fn songs_follow_on_without_a_gap() {
        ffmpeg::init().unwrap();
        let dir = std::env::temp_dir().join(format!("bloom-gapless-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (first, second) = (dir.join("1.wav"), dir.join("2.wav"));
        // Lengths that don't line up with any decoder's frames.
        let (n1, n2) = (35_017u32, 20_011u32);
        wav(&first, n1, 16_384); // 0.5
        wav(&second, n2, 8_192); // 0.25

        let queue = AudioQueue::new(OutputFormat {
            rate: 48_000,
            channels: 2,
        });
        let shared = Shared::default();
        let (commands, inbox) = mpsc::channel();
        let mut heard: Vec<f32> = Vec::new();
        std::thread::scope(|scope| {
            let source = Source::open(&first, 0).unwrap();
            let (queue, shared) = (&queue, &shared);
            scope.spawn(move || Decoder::new(source, queue, shared, false).run(&inbox));
            commands
                .send(Command::Next(Some((1, second.clone()))))
                .unwrap();
            // Play it out as the device would, never running dry (that
            // would be silence the decoder didn't cause).
            let deadline = Instant::now() + Duration::from_secs(10);
            loop {
                let frames = (queue.buffered().as_secs_f64() * 48_000.0).round() as usize;
                if frames > 0 {
                    let mut out = vec![0f32; frames.min(1024) * 2];
                    queue.fill(&mut out, Duration::ZERO);
                    heard.extend(out);
                } else if shared.ended.load(Ordering::Acquire) {
                    break;
                } else {
                    assert!(Instant::now() < deadline, "playback stalled");
                    std::thread::sleep(Duration::from_millis(1));
                }
            }
            drop(commands);
        });
        let _ = std::fs::remove_dir_all(&dir);

        // Every sample of both, in order, and nothing in between.
        assert_eq!(heard.len(), (n1 + n2) as usize * 2);
        let split = n1 as usize * 2;
        assert!(heard[..split].iter().all(|&v| v == 0.5), "the first song");
        assert!(heard[split..].iter().all(|&v| v == 0.25), "then the second");
        // And the player knows where the second song starts.
        let starts = shared.starts();
        let second_start = starts.iter().find(|s| s.id == 1).unwrap();
        assert_eq!(second_start.pts, i64::from(n1) * 90_000 / 48_000);
    }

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
                heard.extend(resampler.run(&mut out, out_format).unwrap());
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
        let mut player =
            MusicPlayer::open(Path::new(&path), None, 0.0, false, false).expect("opens");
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
