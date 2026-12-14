//! Demux thread: FFmpeg reads the chunk stream segment by segment and routes
//! packets to the video and audio decoder threads (ffplay-style), so that a
//! busy video decoder never starves audio of data.

use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::mpsc::SyncSender;
use std::sync::{Arc, Mutex};

use ffmpeg::codec::{self, decoder, threading};
use ffmpeg::format::context::{Input, StreamIo};
use ffmpeg::{Dictionary, Packet, Rational, media};
use ffmpeg_next as ffmpeg;

use crate::control::VideoControl;
use crate::dovi;
use crate::file::{self, Files};
use crate::hw::{self, HwDevice};
use crate::input::{Generation, Inbox, SegmentReader};

/// [`Msg::Start`]'s `from` when nothing is to be discarded.
pub(crate) const NO_SKIP: i64 = i64::MIN;

/// FFmpeg I/O buffer size (multiple of the 6144-byte aligned unit).
const IO_BUFFER: usize = 6144 * 16;

/// Message to a decoder thread.
pub(crate) enum Msg<D> {
    /// Decode subsequent packets of `generation` with this decoder.
    Start {
        generation: u64,
        decoder: D,
        time_base: Rational,
        /// Discard what decodes before this (90 kHz): a file seek lands
        /// on the key frame before where it was asked to go.
        from: i64,
        /// Playing backwards: this is one stretch of it, and what decodes
        /// from here (90 kHz) on is the next stretch's, already shown.
        until: Option<i64>,
    },
    /// Playing backwards: decode the next stretch back with the same
    /// decoder (and its frames on the GPU), dropping what it holds.
    Restart {
        generation: u64,
        from: i64,
        until: Option<i64>,
    },
    /// No stream of this kind until the next `Start`.
    Stop,
    Packet {
        generation: u64,
        packet: Packet,
    },
    /// The segment's data has ended: output whatever is still decoding.
    End {
        generation: u64,
    },
}

pub(crate) struct Outputs {
    pub(crate) video: SyncSender<Msg<decoder::Video>>,
    pub(crate) audio: SyncSender<Msg<decoder::Audio>>,
}

/// Which primary audio stream to decode; set from the engine thread.
pub(crate) struct AudioSelection(AtomicI32);

impl AudioSelection {
    const AUTO: i32 = -2;
    const NONE: i32 = -1;

    pub(crate) fn set(&self, pid: Option<u16>) {
        self.0
            .store(pid.map_or(Self::NONE, i32::from), Ordering::Release);
    }
    pub(crate) fn get(&self) -> i32 {
        self.0.load(Ordering::Acquire)
    }
}

impl Default for AudioSelection {
    /// Until libbluray tells us otherwise, play FFmpeg's best audio stream.
    fn default() -> Self {
        Self(AtomicI32::new(Self::AUTO))
    }
}

pub(crate) fn run(
    inbox: Arc<Mutex<Inbox>>,
    latest: Arc<Generation>,
    selection: Arc<AudioSelection>,
    out: Outputs,
    control: Arc<VideoControl>,
    files: Arc<Files>,
) {
    let hw = || {
        control
            .hardware_decoding()
            .then(|| control.vaapi())
            .flatten()
    };
    loop {
        // A file to play (or the same one, sought).
        if let Some((request, generation)) = files.take(&latest) {
            if !file::demux(
                request,
                generation,
                &latest,
                &selection,
                &out,
                hw(),
                &files,
                control.output_size(),
            ) {
                return;
            }
            continue;
        }
        let generation = {
            let inbox = inbox.lock().unwrap_or_else(|e| e.into_inner());
            if inbox.is_closed() {
                return;
            }
            inbox.generation()
        };
        let reader = SegmentReader {
            inbox: inbox.clone(),
            latest: latest.clone(),
            ended: false,
        };
        match open(reader) {
            Ok(input) => {
                if !demux_segment(input, generation, &latest, &selection, &out, hw()) {
                    return; // decoder threads gone: shutting down
                }
            }
            // Usually just a segment that ended (flush/stop) before probing finished.
            Err(e) => tracing::debug!(error = %e, "could not open segment"),
        }
    }
}

fn open(reader: SegmentReader) -> Result<Input, ffmpeg::Error> {
    let io = StreamIo::from_read_with_capacity(reader, IO_BUFFER)?;
    let mut opts = Dictionary::new();
    // Keep start-up latency low: libbluray hands us one clip at a time and
    // stream types are known from the PMT anyway.
    opts.set("probesize", "1000000");
    opts.set("analyzeduration", "500000");
    ffmpeg::format::input_from_stream(io, Some("bluray.m2ts"), Some(opts))
}

pub(crate) struct AudioStream {
    index: usize,
    pid: i32,
    time_base: Rational,
    parameters: codec::Parameters,
}

/// Blu-ray's primary video PID. UHD discs with Dolby Vision also carry the
/// enhancement layer (0x1015, 1080p HEVC that can't be decoded alone), and
/// FFmpeg's "best" stream is sometimes that one.
const PRIMARY_VIDEO_PID: i32 = 0x1011;

/// The primary video stream: PID 0x1011, else FFmpeg's best guess.
pub(crate) fn primary_video(input: &Input) -> Option<ffmpeg::format::stream::Stream<'_>> {
    input
        .streams()
        .find(|s| s.id() == PRIMARY_VIDEO_PID && s.parameters().medium() == media::Type::Video)
        .or_else(|| input.streams().best(media::Type::Video))
}

/// Returns `false` if the decoder threads have shut down.
fn demux_segment(
    mut input: Input,
    generation: u64,
    latest: &Generation,
    selection: &AudioSelection,
    out: &Outputs,
    hw: Option<&HwDevice>,
) -> bool {
    // Video.
    let mut video_index = None;
    if let Some(stream) = primary_video(&input) {
        match start_video(&stream, generation, &out.video, hw, NO_SKIP, None) {
            Some(index) => video_index = index,
            None => return false,
        }
    }
    if video_index.is_none() && out.video.send(Msg::Stop).is_err() {
        return false;
    }

    // Audio: all candidate streams, so the selection can change mid-segment.
    let mut audio: Vec<AudioStream> = input
        .streams()
        .filter(|s| s.parameters().medium() == media::Type::Audio)
        .map(|s| AudioStream::of(&s))
        .collect();
    let best_audio = input.streams().best(media::Type::Audio).map(|s| s.index());
    let mut selected = None; // (selection value, stream index)
    // Dolby Vision metadata from the enhancement layer, into the video.
    let mut dovi = dovi::Merger::default();
    let mut ready = Vec::new();

    for (stream, packet) in input.packets() {
        if latest.get() != generation {
            return true; // flushed: abandon the rest of this segment
        }

        let wanted = selection.get();
        if selected.map(|(w, _)| w) != Some(wanted) {
            let index = start_audio(&audio, wanted, best_audio, generation, &out.audio, NO_SKIP);
            let Some(index) = index else { return false };
            selected = Some((wanted, index));
        }

        // A stream that wasn't there when the segment opened: libbluray
        // ran one clip straight into the next (e.g. a silent menu clip into
        // the film), and FFmpeg adds the new clip's streams as they appear.
        let index = stream.index();
        if Some(index) != video_index && !audio.iter().any(|a| a.index == index) {
            let medium = stream.parameters().medium();
            if medium == media::Type::Audio {
                tracing::debug!(
                    pid = stream.id(),
                    index,
                    "audio stream appeared mid-segment"
                );
                audio.push(AudioStream::of(&stream));
                if selected.is_some_and(|(_, i)| i.is_none()) {
                    selected = None; // look for the wanted stream again
                }
            } else if medium == media::Type::Video
                && video_index.is_none()
                && stream.id() == PRIMARY_VIDEO_PID
            {
                match start_video(&stream, generation, &out.video, hw, NO_SKIP, None) {
                    Some(i) => video_index = i,
                    None => return false,
                }
            }
        }

        // A failed send means the decoder threads have shut down.
        if Some(index) == video_index {
            dovi.base(packet, &mut ready);
        } else if video_index.is_some() && stream.id() == dovi::ENHANCEMENT_LAYER_PID {
            dovi.enhancement(&packet, &mut ready);
        } else if selected.is_some_and(|(_, a)| a == Some(index))
            && out.audio.send(Msg::Packet { generation, packet }).is_err()
        {
            return false;
        }
        for packet in ready.drain(..) {
            if out.video.send(Msg::Packet { generation, packet }).is_err() {
                return false;
            }
        }
    }
    dovi.finish(&mut ready);
    for packet in ready {
        if out.video.send(Msg::Packet { generation, packet }).is_err() {
            return false;
        }
    }
    video_index.is_none() || out.video.send(Msg::End { generation }).is_ok()
}

impl AudioStream {
    fn of(s: &ffmpeg::format::stream::Stream<'_>) -> Self {
        Self {
            index: s.index(),
            pid: s.id(),
            time_base: s.time_base(),
            parameters: s.parameters(),
        }
    }

    /// A file's stream, chosen by its index rather than a PID.
    pub(crate) fn by_index(s: &ffmpeg::format::stream::Stream<'_>) -> Self {
        Self {
            pid: s.index() as i32,
            ..Self::of(s)
        }
    }
}

/// Start decoding `stream`. Returns `None` if the video thread is gone,
/// else the stream index (if it can be decoded).
pub(crate) fn start_video(
    stream: &ffmpeg::format::stream::Stream<'_>,
    generation: u64,
    tx: &SyncSender<Msg<decoder::Video>>,
    hw: Option<&HwDevice>,
    from: i64,
    until: Option<i64>,
) -> Option<Option<usize>> {
    match open_video(&stream.parameters(), hw) {
        Ok(decoder) => {
            tracing::debug!(codec = ?decoder.id(), pid = stream.id(), "video decoder opened");
            let msg = Msg::Start {
                generation,
                decoder,
                time_base: stream.time_base(),
                from,
                until,
            };
            tx.send(msg).ok().map(|()| Some(stream.index()))
        }
        Err(e) => {
            tracing::warn!(error = %e, "cannot decode video stream");
            Some(None)
        }
    }
}

/// Start decoding the wanted audio stream. Returns `None` if the audio thread
/// is gone, else the chosen stream index (if any).
pub(crate) fn start_audio(
    streams: &[AudioStream],
    wanted: i32,
    best: Option<usize>,
    generation: u64,
    tx: &SyncSender<Msg<decoder::Audio>>,
    from: i64,
) -> Option<Option<usize>> {
    let stream = match wanted {
        AudioSelection::NONE => None,
        AudioSelection::AUTO => streams.iter().find(|s| Some(s.index) == best),
        pid => streams.iter().find(|s| s.pid == pid),
    };
    let Some(stream) = stream else {
        if wanted >= 0 {
            tracing::warn!(pid = wanted, "selected audio stream not found in segment");
        }
        return tx.send(Msg::Stop).ok().map(|()| None);
    };
    match open_audio(&stream.parameters) {
        Ok(decoder) => {
            tracing::debug!(codec = ?decoder.id(), pid = stream.pid, "audio decoder opened");
            let msg = Msg::Start {
                generation,
                decoder,
                time_base: stream.time_base,
                from,
                until: None,
            };
            tx.send(msg).ok().map(|()| Some(stream.index))
        }
        Err(e) => {
            tracing::warn!(error = %e, pid = stream.pid, "cannot decode audio stream");
            tx.send(Msg::Stop).ok().map(|()| None)
        }
    }
}

/// A decoder for the video stream, on the GPU (`hw`) where it can.
fn open_video(
    parameters: &codec::Parameters,
    hw: Option<&HwDevice>,
) -> Result<decoder::Video, ffmpeg::Error> {
    let mut ctx = codec::Context::from_parameters(parameters.clone())?;
    if let Some(device) = hw {
        // SAFETY: a valid context, not opened yet.
        unsafe { hw::use_vaapi(ctx.as_mut_ptr(), device, crate::control::RECENT_FRAMES + 2) };
    }
    // SAFETY: `as_ptr` points at the parameters' live AVCodecParameters.
    let width = unsafe { (*parameters.as_ptr()).width };
    ctx.set_threading(threading::Config {
        kind: threading::Type::Frame,
        count: decoder_threads(width),
    });
    ctx.decoder().video()
}

/// Most threads used for HD and smaller video. Each frame thread keeps its
/// own frames in flight, so FFmpeg's default (one per core, plus one) costs
/// memory without being needed to keep up with 1080p. UHD (or an unknown
/// size) keeps the default: 0 lets FFmpeg choose.
const HD_THREADS: usize = 6;

fn decoder_threads(width: i32) -> usize {
    if width > 0 && width <= 1920 {
        std::thread::available_parallelism().map_or(HD_THREADS, |n| n.get().min(HD_THREADS))
    } else {
        0
    }
}

fn open_audio(parameters: &codec::Parameters) -> Result<decoder::Audio, ffmpeg::Error> {
    codec::Context::from_parameters(parameters.clone())?
        .decoder()
        .audio()
}

/// Rescale a timestamp to 90 kHz.
pub(crate) fn to_90k(pts: i64, tb: Rational) -> i64 {
    let (num, den) = (
        i128::from(tb.numerator()),
        i128::from(tb.denominator()).max(1),
    );
    (i128::from(pts) * num * 90_000 / den) as i64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timestamp_rescale() {
        assert_eq!(to_90k(90_000, Rational::new(1, 90_000)), 90_000);
        assert_eq!(to_90k(1_000, Rational::new(1, 1_000)), 90_000);
    }
}
