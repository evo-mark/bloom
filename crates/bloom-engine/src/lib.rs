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
mod sink;

pub use engine::{Command, Engine, EngineConfig, EngineEvent, StartMode};
pub use sink::{NullSink, StreamSink};

pub use bloom_disc as disc;
