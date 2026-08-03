//! Safe Rust layer over [libbluray](https://www.videolan.org/developers/libbluray.html).
//!
//! libbluray does the heavy lifting for Blu-ray / UHD Blu-ray playback:
//! filesystem access (physical drive, ISO or BDMV folder), HDMV and BD-J
//! menu navigation, and AACS / BD+ decryption via the *user-installed*
//! `libaacs` / `libbdplus` libraries. Bloom never ships or embeds keys: a
//! `KEYDB.cfg` path may be passed to [`Disc::open`], otherwise libaacs uses its
//! normal search path (e.g. `~/.config/aacs/KEYDB.cfg`).
//!
//! The output of navigation-mode playback is a raw BDAV MPEG-2 transport
//! stream (192-byte packets) plus a stream of [`Event`]s and menu
//! [`overlay`] updates. Demuxing / decoding lives elsewhere (`bloom-engine`).

mod disc;
mod error;
mod event;
mod key;
pub mod overlay;
mod settings;

pub use disc::{Disc, DiscInfo, EncryptionStatus, ReadOutcome, TitleFilter, TitleInfo};
pub use error::{Error, Result};
pub use event::Event;
pub use key::Key;
pub use settings::{PlayerSettings, Region};

/// libbluray reads (and expects reads to be) in multiples of one "aligned
/// unit": 32 TS packets of 192 bytes.
pub const ALIGNED_UNIT_SIZE: usize = 6144;

/// 90 kHz clock used by libbluray for durations and timestamps.
pub const CLOCK_HZ: u64 = 90_000;
