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

mod decrypt;
mod disc;
mod error;
mod event;
pub mod java;
mod key;
mod locate;
mod log;
pub mod overlay;
mod settings;
mod uo;

pub use decrypt::{fallback_enabled, prepare as prepare_decryption, set_fallback as set_decryption_fallback};
pub use disc::{
    AudioTrack, ClipTiming, Disc, DiscInfo, DiscMeta, EncryptionStatus, MetaThumbnail,
    PlaylistInfo, ReadOutcome, SubtitleTrack, TitleFilter, TitleInfo, VideoTrack,
};
pub use error::{Error, Result};
pub use event::Event;
pub use key::Key;
pub use locate::{find_discs, is_disc_root};
pub use log::decrypt_failures;
pub use settings::{PlayerSettings, Region};
pub use uo::{PlaylistUo, Uo, UoMask};

/// libbluray reads (and expects reads to be) in multiples of one "aligned
/// unit": 32 TS packets of 192 bytes.
pub const ALIGNED_UNIT_SIZE: usize = 6144;

/// 90 kHz clock used by libbluray for durations and timestamps.
pub const CLOCK_HZ: u64 = 90_000;

/// Version of the libbluray library loaded at runtime, as `major.minor.micro`.
pub fn libbluray_version() -> String {
    let (mut major, mut minor, mut micro) = (0, 0, 0);
    // SAFETY: plain out-params.
    unsafe { libbluray_sys::bd_get_version(&mut major, &mut minor, &mut micro) };
    format!("{major}.{minor}.{micro}")
}
