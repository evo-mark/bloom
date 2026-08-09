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

mod engine;
mod overlay_schedule;
mod sink;

pub use bloom_disc::{AudioTrack, PlaylistInfo, SubtitleTrack, VideoTrack};
pub use engine::{
    Command, Engine, EngineConfig, EngineEvent, PlaybackPosition, SkipMenus, StartMode, Streams,
};
pub use sink::{NullSink, PtsClock, StreamSink};

pub use bloom_disc as disc;
