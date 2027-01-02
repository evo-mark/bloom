//! Media files (MKV, MP4…) read by the demux thread itself, rather than a
//! disc's stream pushed to it: seekable, so a seek reopens the file at the
//! new place instead of flushing a stream.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

use bloom_engine::{AudioTrack, FileInfo, SubtitleTrack};
use ffmpeg::format::context::Input;
use ffmpeg::{Rational, media};
use ffmpeg_next as ffmpeg;

use crate::decode::{AudioSelection, Msg, Outputs, start_audio, start_video, to_90k};
use crate::hw::HwDevice;
use crate::input::Generation;
use crate::subtitle::{SubtitleDecoder, SubtitleEvent};

/// Where a file's subtitles go.
pub(crate) type OnSubtitle = Box<dyn Fn(SubtitleEvent) + Send>;

/// Where to play a file from.
pub(crate) struct Request {
    pub(crate) path: PathBuf,
    pub(crate) start: Duration,
    /// Play backwards from `start` (the picture only).
    pub(crate) reverse: bool,
}

/// Hands file requests from the sink to the demux thread.
pub(crate) struct Files {
    request: Mutex<Option<Request>>,
    /// The generation whose file has been read to its end.
    ended: AtomicU64,
    on_subtitle: Mutex<Option<OnSubtitle>>,
}

impl Default for Files {
    fn default() -> Self {
        Self {
            request: Mutex::new(None),
            ended: AtomicU64::new(u64::MAX),
            on_subtitle: Mutex::new(None),
        }
    }
}

impl Files {
    fn lock(&self) -> MutexGuard<'_, Option<Request>> {
        self.request.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Ask for `request`, under a new generation (returned), so whatever's
    /// playing stops. The generation's bumped with the request in place, so
    /// the demux thread can't see the one without the other.
    pub(crate) fn ask(&self, request: Request, latest: &Generation) -> u64 {
        let mut slot = self.lock();
        *slot = Some(request);
        latest.bump()
    }

    /// The request waiting, and the generation it's for.
    pub(crate) fn take(&self, latest: &Generation) -> Option<(Request, u64)> {
        let mut slot = self.lock();
        let request = slot.take()?;
        Some((request, latest.get()))
    }

    pub(crate) fn has_ended(&self, latest: &Generation) -> bool {
        self.ended.load(Ordering::Acquire) == latest.get()
    }

    fn end(&self, generation: u64) {
        self.ended.store(generation, Ordering::Release);
    }

    pub(crate) fn set_on_subtitle(&self, on_subtitle: OnSubtitle) {
        *self.on_subtitle.lock().unwrap_or_else(|e| e.into_inner()) = Some(on_subtitle);
    }

    fn subtitle(&self, event: SubtitleEvent) {
        if let Some(f) = &*self.on_subtitle.lock().unwrap_or_else(|e| e.into_inner()) {
            f(event);
        }
    }
}

/// What's in the file at `path`.
pub(crate) fn probe(path: &Path) -> Result<FileInfo, String> {
    let input = ffmpeg::format::input(path).map_err(|e| e.to_string())?;
    let start_pts = start_pts(&input);
    let duration = Duration::from_micros(u64::try_from(input.duration()).unwrap_or(0));
    let mut chapters: Vec<Duration> = input
        .chapters()
        .map(|c| ticks(to_90k(c.start(), c.time_base()) - start_pts))
        .collect();
    chapters.sort();
    chapters.dedup();
    let title = input
        .metadata()
        .get("title")
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .map(String::from);
    let audio = input
        .streams()
        .filter(|s| s.parameters().medium() == media::Type::Audio)
        .zip(1..)
        .map(|(s, number)| audio_track(&s, number))
        .collect();
    let subtitles = input
        .streams()
        .filter(|s| s.parameters().medium() == media::Type::Subtitle)
        .zip(1..)
        .map(|(s, number)| subtitle_track(&s, number))
        .collect();
    let forced_subtitles = input
        .streams()
        .filter(|s| s.parameters().medium() == media::Type::Subtitle)
        .zip(1..)
        .filter(|(s, _)| {
            s.disposition()
                .contains(ffmpeg::format::stream::Disposition::FORCED)
        })
        .map(|(_, number)| number)
        .collect();
    Ok(FileInfo {
        title,
        duration,
        chapters,
        audio,
        subtitles,
        forced_subtitles,
        start_pts,
    })
}

/// A file's subtitle stream as a track; its `pid` is the stream's index.
fn subtitle_track(stream: &ffmpeg::format::stream::Stream<'_>, number: u32) -> SubtitleTrack {
    use ffmpeg::codec::Id;
    let metadata = stream.metadata();
    let language = metadata
        .get("language")
        .filter(|l| *l != "und")
        .unwrap_or_default()
        .to_string();
    let title = metadata
        .get("title")
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .map(String::from);
    let pictures = matches!(
        stream.parameters().id(),
        Id::HDMV_PGS_SUBTITLE | Id::DVD_SUBTITLE | Id::DVB_SUBTITLE | Id::XSUB
    );
    SubtitleTrack {
        number,
        pid: u16::try_from(stream.index()).unwrap_or(u16::MAX),
        language,
        text: !pictures,
        title,
    }
}

/// The video's size, in pixels.
fn video_size(stream: &ffmpeg::format::stream::Stream<'_>) -> (u32, u32) {
    // SAFETY: `as_ptr` points at the stream's live AVCodecParameters.
    let (w, h) = unsafe {
        let p = stream.parameters().as_ptr();
        ((*p).width, (*p).height)
    };
    (
        u32::try_from(w).unwrap_or(1920),
        u32::try_from(h).unwrap_or(1080),
    )
}

/// The stream time (90 kHz) of the file's start. A little before 0 (an
/// audio codec's priming samples) counts as 0; transport streams start
/// anywhere.
pub(crate) fn start_pts(input: &Input) -> i64 {
    // SAFETY: a valid, open format context.
    let start = unsafe { (*input.as_ptr()).start_time };
    if start == ffmpeg::ffi::AV_NOPTS_VALUE {
        0
    } else {
        to_90k(start, Rational::new(1, ffmpeg::ffi::AV_TIME_BASE)).max(0)
    }
}

pub(crate) fn ticks(t: i64) -> Duration {
    Duration::from_micros(u64::try_from(t).unwrap_or(0) * 1_000 / 90)
}

/// A file's audio stream as a track; its `pid` is the stream's index.
fn audio_track(stream: &ffmpeg::format::stream::Stream<'_>, number: u32) -> AudioTrack {
    let parameters = stream.parameters();
    // SAFETY: `as_ptr` points at the stream's live AVCodecParameters.
    let channels = unsafe { (*parameters.as_ptr()).ch_layout.nb_channels };
    let language = stream
        .metadata()
        .get("language")
        .filter(|l| *l != "und")
        .unwrap_or_default()
        .to_string();
    AudioTrack {
        number,
        pid: u16::try_from(stream.index()).unwrap_or(u16::MAX),
        language,
        coding_type: coding_type(parameters.id()),
        format: match channels {
            1 => 1,
            2 => 3,
            n if n > 2 => 6,
            _ => 0,
        },
    }
}

/// The MPEG-TS stream type of an audio codec, as Blu-ray tracks give it.
fn coding_type(codec: ffmpeg::codec::Id) -> u8 {
    use ffmpeg::codec::Id;
    match codec {
        Id::PCM_S16LE | Id::PCM_S16BE | Id::PCM_S24LE | Id::PCM_S24BE | Id::PCM_BLURAY => 0x80,
        Id::AC3 => 0x81,
        Id::DTS => 0x82,
        Id::TRUEHD => 0x83,
        Id::EAC3 => 0x84,
        Id::MP2 | Id::MP3 => 0x03,
        Id::AAC => 0x0f,
        _ => 0,
    }
}

/// Play `request` from the demux thread until the file ends or a seek or
/// stop changes the generation. Returns `false` if the decoder threads
/// have shut down.
#[allow(clippy::too_many_arguments)]
pub(crate) fn demux(
    request: Request,
    generation: u64,
    latest: &Generation,
    selection: &AudioSelection,
    out: &Outputs,
    hw: Option<&HwDevice>,
    files: &Files,
    // The most pixels frames are shown at (they're made smaller to fit).
    shown: Option<(u32, u32)>,
) -> bool {
    let mut input = match ffmpeg::format::input(&request.path) {
        Ok(input) => input,
        Err(e) => {
            tracing::warn!(error = %e, file = %request.path.display(), "can't open file");
            files.end(generation);
            return true;
        }
    };
    let start_pts = start_pts(&input);
    if request.reverse {
        return demux_backwards(
            input, &request, start_pts, generation, latest, out, hw, shown,
        );
    }
    let mut from = crate::decode::NO_SKIP;
    if !request.start.is_zero() {
        let start_us = i64::try_from(request.start.as_micros()).unwrap_or(i64::MAX);
        let ts = start_pts * 100 / 9 + start_us;
        // The key frame at or before `ts`; what's before `ts` is decoded
        // but not shown.
        if let Err(e) = input.seek(ts, ..ts + 1) {
            tracing::warn!(error = %e, "seek failed; playing from the start");
        } else {
            from = start_pts + to_90k(start_us, Rational::new(1, 1_000_000));
        }
    }

    // Every subtitle stream's decoded as it comes, so switching between
    // them shows the next cue straight away.
    files.subtitle(SubtitleEvent::Reset);
    let video_size = input
        .streams()
        .best(media::Type::Video)
        .map_or((1920, 1080), |s| video_size(&s));
    let mut subtitles: Vec<SubtitleDecoder> = input
        .streams()
        .filter_map(|s| SubtitleDecoder::new(&s, video_size))
        .collect();

    let mut video_index = None;
    if let Some(stream) = input.streams().best(media::Type::Video) {
        match start_video(&stream, generation, &out.video, hw, from, None) {
            Some(index) => video_index = index,
            None => return false,
        }
    }
    if video_index.is_none() && out.video.send(Msg::Stop).is_err() {
        return false;
    }
    // A file's streams are chosen by index.
    let audio: Vec<_> = input
        .streams()
        .filter(|s| s.parameters().medium() == media::Type::Audio)
        .map(|s| crate::decode::AudioStream::by_index(&s))
        .collect();
    let best_audio = input.streams().best(media::Type::Audio).map(|s| s.index());
    let mut selected = None; // (selection value, stream index)

    for (stream, packet) in input.packets() {
        if latest.get() != generation {
            return true; // sought or stopped
        }
        let wanted = selection.get();
        if selected.map(|(w, _)| w) != Some(wanted) {
            let index = start_audio(&audio, wanted, best_audio, generation, &out.audio, from);
            let Some(index) = index else { return false };
            selected = Some((wanted, index));
            // A track change mid-file only matters from here on.
            from = crate::decode::NO_SKIP;
        }
        let index = stream.index();
        let gone = if Some(index) == video_index {
            out.video.send(Msg::Packet { generation, packet }).is_err()
        } else if selected.is_some_and(|(_, a)| a == Some(index)) {
            out.audio.send(Msg::Packet { generation, packet }).is_err()
        } else {
            if let Some(decoder) = subtitles.iter_mut().find(|d| d.stream() == index)
                && let Some(cue) = decoder.decode(&packet, start_pts)
            {
                files.subtitle(SubtitleEvent::Cue(cue));
            }
            false
        };
        if gone {
            return false;
        }
    }
    files.end(generation);
    video_index.is_none() || out.video.send(Msg::End { generation }).is_ok()
}

/// The most memory a stretch played backwards holds (its frames are kept
/// until it's all decoded, as it's shown last first; the presenter holds
/// one while the next is decoded).
const BACKWARDS_BUDGET: u64 = 256 * 1024 * 1024;
/// The fewest and most frames a stretch has.
const BACKWARDS_FRAMES: std::ops::RangeInclusive<u64> = 8..=48;

/// How long each stretch played backwards is (90 kHz), for frames of
/// `size` at `fps`: as long as memory allows, within reason.
fn backwards_stretch(size: (u32, u32), fps: f64) -> i64 {
    let frame_bytes = u64::from(size.0) * u64::from(size.1) * 4;
    let frames = (BACKWARDS_BUDGET / frame_bytes.max(1))
        .clamp(*BACKWARDS_FRAMES.start(), *BACKWARDS_FRAMES.end());
    (frames as f64 / fps.max(1.0) * 90_000.0) as i64
}

/// Play the picture backwards from `request.start`: a stretch at a time,
/// each decoded from the key frame before it and shown last frame first,
/// stepping back until the start of the file (where the first frame
/// stays). No sound or subtitles. Returns `false` if the decoder threads
/// have shut down.
#[allow(clippy::too_many_arguments)]
fn demux_backwards(
    mut input: Input,
    request: &Request,
    start_pts: i64,
    generation: u64,
    latest: &Generation,
    out: &Outputs,
    hw: Option<&HwDevice>,
    shown: Option<(u32, u32)>,
) -> bool {
    if out.audio.send(Msg::Stop).is_err() {
        return false;
    }
    let Some((index, time_base, stretch)) = input.streams().best(media::Type::Video).map(|s| {
        let rate = s.avg_frame_rate();
        let fps = if rate.numerator() > 0 && rate.denominator() > 0 {
            f64::from(rate)
        } else {
            24.0
        };
        (
            s.index(),
            s.time_base(),
            // Held at the size they're shown at.
            backwards_stretch(crate::video::fit(video_size(&s), shown), fps),
        )
    }) else {
        return out.video.send(Msg::Stop).is_ok();
    };
    let start_us = i64::try_from(request.start.as_micros()).unwrap_or(i64::MAX);
    let mut until = start_pts + to_90k(start_us, Rational::new(1, 1_000_000));
    tracing::debug!(stretch, "playing backwards");
    let mut started = false;

    while until > start_pts {
        if latest.get() != generation {
            return true;
        }
        let from = (until - stretch).max(start_pts);
        let ts = from * 100 / 9; // microseconds
        if let Err(e) = input.seek(ts, ..ts + 1) {
            tracing::warn!(error = %e, "seek failed playing backwards");
            return true;
        }
        // One decoder throughout, started again for each stretch.
        if started {
            let restart = Msg::Restart {
                generation,
                from,
                until: Some(until),
            };
            if out.video.send(restart).is_err() {
                return false;
            }
        } else {
            let Some(stream) = input.stream(index) else {
                return true;
            };
            match start_video(&stream, generation, &out.video, hw, from, Some(until)) {
                Some(Some(_)) => started = true,
                Some(None) => return true, // can't decode it
                None => return false,
            }
        }
        for (stream, packet) in input.packets() {
            if latest.get() != generation {
                return true;
            }
            if stream.index() != index {
                continue;
            }
            // Packets come in decoding order, and a picture's shown no
            // sooner than it's decoded: from here on, all are later.
            let decoded_at = packet.dts().or(packet.pts()).map(|t| to_90k(t, time_base));
            if decoded_at.is_some_and(|t| t >= until) {
                break;
            }
            if out.video.send(Msg::Packet { generation, packet }).is_err() {
                return false;
            }
        }
        if out.video.send(Msg::End { generation }).is_err() {
            return false;
        }
        until = from;
    }
    // At the start: the first frame stays, until told otherwise.
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backwards_stretches_fit_memory() {
        // SD: the most frames; 1080p: as many as fit.
        assert_eq!(backwards_stretch((720, 576), 25.0), 48 * 90_000 / 25);
        assert_eq!(backwards_stretch((1920, 1080), 24.0), 32 * 90_000 / 24);
        // 4K: fewer, but never too few.
        let uhd = backwards_stretch((3840, 2160), 24.0);
        assert!((8 * 90_000 / 24..48 * 90_000 / 24).contains(&uhd), "{uhd}");
        assert_eq!(backwards_stretch((7680, 4320), 60.0), 8 * 90_000 / 60);
    }
}
