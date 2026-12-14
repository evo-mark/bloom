//! Bloom playback engine.
//!
//! ```text
//!   UI thread                    engine thread                      decoder (future)
//!  ───────────    Command    ─────────────────────   TS bytes   ─────────────────────
//!   gpui view  ───────────▶   libbluray nav loop  ───────────▶   StreamSink impl
//!              ◀───────────   (Disc::read)                       (demux/decode/AV out)
//!               EngineEvent        │ overlay callback
//!                                  └──────────────────▶ EngineEvent::Overlay
//! ```
//!
//! libbluray handles are single-threaded, so one thread owns the [`Disc`]
//! and everything else talks to it through channels.

mod dvd;
mod engine;
mod file;
pub mod languages;
mod overlay_schedule;
mod sink;

pub use bloom_disc::{AudioTrack, PlaylistInfo, SubtitleTrack, VideoTrack};
pub use dvd::dvd_streams;
pub use engine::{
    Command, DiscTitle, Engine, EngineConfig, EngineEvent, PlaybackPosition, SkipMenus, StartMode,
    Streams, SubtitlePreferences,
};
pub use file::is_media_file;
pub use sink::{FileInfo, NullSink, PtsClock, StreamSink};

pub use bloom_disc as disc;
