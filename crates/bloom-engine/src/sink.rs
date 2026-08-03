//! Destination for the BDAV transport stream produced by libbluray.

use std::time::{Duration, Instant};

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

    /// Freeze on the current frame (still) or resume.
    fn set_still(&mut self, _still: bool) {}

    /// Current presentation timestamp (90 kHz), used by libbluray for menu
    /// timing and resume. `None` if unknown.
    fn pts(&self) -> Option<i64> {
        None
    }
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
