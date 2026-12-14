//! Destination for the BDAV transport stream produced by libbluray, or
//! the player of a plain media file (MKV, MP4…).

use std::path::Path;
use std::time::{Duration, Instant};

use bloom_disc::{AudioTrack, SubtitleTrack};

/// Reads the presentation clock: the 90 kHz PTS currently on screen/heard.
pub type PtsClock = std::sync::Arc<dyn Fn() -> Option<i64> + Send + Sync>;

/// Consumer of the decrypted BDAV MPEG-TS stream (192-byte packets).
///
/// Implementations are expected to demux, decode and present audio/video,
/// and to provide **backpressure**: `push` should block while the decoder
/// queues are full. That is what paces disc reading to real time.
pub trait StreamSink: Send + 'static {
    /// Feed stream bytes (a multiple of 192 bytes).
    fn push(&mut self, data: &[u8]);

    /// Drop all queued data (seek, playlist change, discontinuity).
    fn flush(&mut self);

    /// No more data is coming for now (a still, or a menu with nothing
    /// playing): finish probing and decoding what's been pushed, so its
    /// last pictures are shown instead of waiting for more.
    fn end_of_data(&mut self) {}

    /// Decode the primary audio stream on this MPEG-TS PID (`None` = no audio).
    fn select_audio(&mut self, _pid: Option<u16>) {}

    /// A clock other threads can read, for presenting overlays on time.
    /// `None`: overlays are shown as soon as libbluray draws them.
    fn clock(&self) -> Option<PtsClock> {
        None
    }

    /// Ticks to add to a stream PTS to get film (playlist) time, for the
    /// clip now playing; `None` when unknown.
    fn set_timeline(&mut self, _offset: Option<i64>) {}

    /// Mix an audio file over the main audio, aligned to film time; `None`
    /// removes it. Returns the file's display name.
    fn set_secondary_audio(
        &mut self,
        _path: Option<&std::path::Path>,
    ) -> Result<Option<String>, String> {
        Err("secondary audio is not supported by this output".into())
    }

    /// Secondary audio gain (linear) and offset (film time at which the
    /// file starts, in milliseconds).
    fn set_secondary_mix(&mut self, _gain: f32, _offset_ms: i64) {}

    /// Output volume, 0.0 (silent) ..= 1.0 (full), as a linear gain.
    fn set_volume(&mut self, _gain: f32) {}

    /// Play through another output device (`None`: the system default).
    fn set_audio_device(&mut self, _device: Option<String>) {}

    /// Pause or resume presentation (audio and video hold their position).
    fn set_paused(&mut self, _paused: bool) {}

    /// Play at `speed` (1.0: normal), from now on.
    fn set_speed(&mut self, _speed: f32) {}

    /// Play files backwards (the picture only), from the next
    /// [`seek_file`](Self::seek_file).
    fn set_reverse(&mut self, _reverse: bool) {}

    /// Freeze on the current frame (still) or resume.
    fn set_still(&mut self, _still: bool) {}

    /// Current presentation timestamp (90 kHz), used by libbluray for menu
    /// timing and resume. `None` if unknown.
    fn pts(&self) -> Option<i64> {
        None
    }

    /// Play a media file (not a disc), reading it itself, from `start`.
    /// Its audio streams are chosen with [`select_audio`](Self::select_audio)
    /// by [`AudioTrack::pid`] (for a file, the stream's index).
    fn open_file(&mut self, _path: &Path, _start: Duration) -> Result<FileInfo, String> {
        Err("this output can't play files".into())
    }

    /// Carry on playing the file from `to` (file time, from 0).
    fn seek_file(&mut self, _to: Duration) {}

    /// The file has been read to its end since it was opened or last
    /// sought (what's still queued may not have played yet).
    fn file_ended(&self) -> bool {
        true
    }
}

/// What's in a media file, from [`StreamSink::open_file`].
#[derive(Debug, Clone, Default)]
pub struct FileInfo {
    /// Its title tag, if it has one.
    pub title: Option<String>,
    pub duration: Duration,
    /// Chapter start times.
    pub chapters: Vec<Duration>,
    pub audio: Vec<AudioTrack>,
    /// Its subtitle streams; their `pid` is the stream's index.
    pub subtitles: Vec<SubtitleTrack>,
    /// The subtitle tracks marked "forced" (by number): the lines to read
    /// when the film's in your language (signs, other languages spoken).
    pub forced_subtitles: Vec<u32>,
    /// The stream timestamp (90 kHz) of file time 0.
    pub start_pts: i64,
}

/// Placeholder sink until a real decoder backend exists: discards data but
/// paces itself at a nominal bitrate so menu loops don't spin the disc at
/// full speed.
pub struct NullSink {
    bits_per_second: u64,
    started: Instant,
    bytes: u64,
}

impl NullSink {
    /// `bits_per_second` of 0 disables pacing.
    pub fn new(bits_per_second: u64) -> Self {
        Self {
            bits_per_second,
            started: Instant::now(),
            bytes: 0,
        }
    }
}

impl Default for NullSink {
    /// Paced at 48 Mbit/s, the Blu-ray maximum mux rate.
    fn default() -> Self {
        Self::new(48_000_000)
    }
}

impl StreamSink for NullSink {
    fn push(&mut self, data: &[u8]) {
        self.bytes += data.len() as u64;
        if self.bits_per_second == 0 {
            return;
        }
        let due = Duration::from_secs_f64(self.bytes as f64 * 8.0 / self.bits_per_second as f64);
        if let Some(wait) = due.checked_sub(self.started.elapsed()) {
            std::thread::sleep(wait);
        }
    }

    fn flush(&mut self) {
        self.started = Instant::now();
        self.bytes = 0;
    }
}
