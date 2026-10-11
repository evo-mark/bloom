//! Subtitles inside media files (MKV, MP4…): decoded as the file is read,
//! a little ahead of playback, and handed to the player as cues timed
//! from the start of the file.
//!
//! Text subtitles (SRT, ASS/SSA, WebVTT, MP4 text) come as text; picture
//! subtitles (PGS from Blu-ray rips, DVD VobSub) as images placed on the
//! video's canvas. A picture subtitle usually has no end time of its own:
//! it lasts until the stream's next cue, which may be a [`CueContent::Clear`].

use std::time::Duration;

use ffmpeg::format::stream::Stream;
use ffmpeg::{Rational, media};
use ffmpeg_next as ffmpeg;

use crate::decode::to_90k;

/// What the file's subtitles have to say.
#[derive(Debug, Clone, PartialEq)]
pub enum SubtitleEvent {
    /// The file's being read from somewhere new (opened, or a seek):
    /// forget the cues so far, as they're decoded again from there.
    Reset,
    Cue(SubtitleCue),
}

#[derive(Debug, Clone, PartialEq)]
pub struct SubtitleCue {
    /// The file's stream index (a [`SubtitleTrack::pid`](bloom_disc::SubtitleTrack)).
    pub stream: usize,
    /// From the start of the file.
    pub start: Duration,
    /// `None`: until the stream's next cue.
    pub end: Option<Duration>,
    pub content: CueContent,
}

#[derive(Debug, Clone, PartialEq)]
pub enum CueContent {
    /// The text, markup and all (`{\i1}`, `<i>`, `\N`).
    Text(String),
    /// Pictures on a canvas the size of the video (`canvas`, in pixels).
    Bitmap {
        canvas: (u32, u32),
        parts: Vec<SubtitleBitmap>,
    },
    /// Nothing showing from here on.
    Clear,
}

/// One picture of a picture subtitle.
#[derive(Debug, Clone, PartialEq)]
pub struct SubtitleBitmap {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
    /// Straight (not premultiplied) BGRA, as gpui's images take.
    pub bgra: Vec<u8>,
}

/// Decodes one subtitle stream of a file.
pub(crate) struct SubtitleDecoder {
    stream: usize,
    decoder: ffmpeg::decoder::Subtitle,
    time_base: Rational,
    canvas: (u32, u32),
}

impl SubtitleDecoder {
    /// A decoder for `stream`, if it's a subtitle stream FFmpeg can decode.
    /// `video` is the video's size, for picture subtitles that don't say
    /// what canvas they're drawn on.
    pub(crate) fn new(stream: &Stream<'_>, video: (u32, u32)) -> Option<Self> {
        let parameters = stream.parameters();
        if parameters.medium() != media::Type::Subtitle {
            return None;
        }
        // SAFETY: `as_ptr` points at the stream's live AVCodecParameters.
        let (w, h) = unsafe {
            let p = parameters.as_ptr();
            ((*p).width, (*p).height)
        };
        let canvas = match (u32::try_from(w), u32::try_from(h)) {
            (Ok(w), Ok(h)) if w > 0 && h > 0 => (w, h),
            _ => video,
        };
        let mut decoder = ffmpeg::codec::Context::from_parameters(parameters)
            .ok()?
            .decoder();
        decoder.set_packet_time_base(stream.time_base());
        let decoder = decoder
            .subtitle()
            .inspect_err(
                |e| tracing::debug!(error = %e, index = stream.index(), "can't decode subtitles"),
            )
            .ok()?;
        Some(Self {
            stream: stream.index(),
            decoder,
            time_base: stream.time_base(),
            canvas,
        })
    }

    pub(crate) fn stream(&self) -> usize {
        self.stream
    }

    /// The cue in `packet`, if any. `start_pts` is the file's start (90 kHz).
    pub(crate) fn decode(
        &mut self,
        packet: &ffmpeg::Packet,
        start_pts: i64,
    ) -> Option<SubtitleCue> {
        let mut sub = Decoded(ffmpeg::Subtitle::new());
        if !self.decoder.decode(packet, &mut sub.0).ok()? {
            return None;
        }
        let sub = &sub.0;
        // The subtitle's time (in microseconds), else the packet's.
        let at = match sub.pts() {
            Some(us) => to_90k(us, Rational::new(1, ffmpeg::ffi::AV_TIME_BASE)),
            None => to_90k(packet.pts()?, self.time_base),
        };
        let ms = |ms: u32| i64::from(ms) * 90;
        let start = at + ms(sub.start());
        // No end (0 or "for ever"): the packet's length, else until the next cue.
        let end = match sub.end() {
            0 | u32::MAX => Some(packet.duration())
                .filter(|&d| d > 0)
                .map(|d| at + to_90k(d, self.time_base)),
            end => Some(at + ms(end)),
        }
        .filter(|&end| end > start);
        let content = self.content(sub)?;
        let from_start = |t: i64| ticks(t - start_pts);
        Some(SubtitleCue {
            stream: self.stream,
            start: from_start(start),
            end: end.map(from_start),
            content,
        })
    }

    fn content(&self, sub: &ffmpeg::Subtitle) -> Option<CueContent> {
        use ffmpeg::codec::subtitle::Rect;
        let mut lines = Vec::new();
        let mut parts = Vec::new();
        let mut bitmaps = false;
        for rect in sub.rects() {
            match rect {
                Rect::Text(t) => lines.push(t.get().to_string()),
                Rect::Ass(a) => lines.push(ass_text(a.get()).to_string()),
                Rect::Bitmap(b) => {
                    bitmaps = true;
                    // SAFETY: a bitmap rect of a decoded subtitle.
                    if let Some(part) = unsafe { bitmap(&*b.as_ptr()) } {
                        parts.push(part);
                    }
                }
                Rect::None(_) => {}
            }
        }
        if !parts.is_empty() {
            return Some(CueContent::Bitmap {
                canvas: self.canvas,
                parts,
            });
        }
        let text = lines.join("\n");
        if !text.trim().is_empty() {
            return Some(CueContent::Text(text));
        }
        // A picture stream's empty cue (or blank pictures) clears it.
        (bitmaps || self.is_pictures()).then_some(CueContent::Clear)
    }

    fn is_pictures(&self) -> bool {
        use ffmpeg::codec::Id;
        matches!(
            self.decoder.id(),
            Id::HDMV_PGS_SUBTITLE | Id::DVD_SUBTITLE | Id::DVB_SUBTITLE | Id::XSUB
        )
    }
}

/// Frees what FFmpeg allocated for a decoded subtitle.
struct Decoded(ffmpeg::Subtitle);

impl Drop for Decoded {
    fn drop(&mut self) {
        // SAFETY: zeroed or filled by avcodec_decode_subtitle2; freeing
        // either is fine.
        unsafe { ffmpeg::ffi::avsubtitle_free(self.0.as_mut_ptr()) };
    }
}

/// The text of an ASS event as FFmpeg gives it: "ReadOrder, Layer, Style,
/// Name, MarginL, MarginR, MarginV, Effect, Text" (text may hold commas).
fn ass_text(event: &str) -> &str {
    event.splitn(9, ',').nth(8).unwrap_or(event)
}

/// A palette picture as BGRA. `None` if it's empty or fully clear.
///
/// # Safety
/// `rect` must be a bitmap rect of a decoded subtitle: `data[0]` holds
/// `h` rows of `linesize[0]` palette indexes, `data[1]` the palette of
/// `nb_colors` 0xAARRGGBB words.
unsafe fn bitmap(rect: &ffmpeg::ffi::AVSubtitleRect) -> Option<SubtitleBitmap> {
    let (w, h) = (usize::try_from(rect.w).ok()?, usize::try_from(rect.h).ok()?);
    let stride = usize::try_from(rect.linesize[0]).ok()?;
    let colours = usize::try_from(rect.nb_colors).ok()?.min(256);
    if w == 0 || h == 0 || stride < w || rect.data[0].is_null() || rect.data[1].is_null() {
        return None;
    }
    // SAFETY: as the function's contract says.
    let (indexes, palette) = unsafe {
        (
            std::slice::from_raw_parts(rect.data[0], stride * h),
            std::slice::from_raw_parts(rect.data[1].cast::<u32>(), colours),
        )
    };
    let bgra = to_bgra(indexes, stride, w, h, palette);
    // Fully clear: nothing to show.
    if bgra.chunks_exact(4).all(|p| p[3] == 0) {
        return None;
    }
    Some(SubtitleBitmap {
        x: u32::try_from(rect.x).unwrap_or(0),
        y: u32::try_from(rect.y).unwrap_or(0),
        width: u32::try_from(w).ok()?,
        height: u32::try_from(h).ok()?,
        bgra,
    })
}

/// Palette indexes (`h` rows of `stride`, `w` used) as BGRA bytes: an
/// 0xAARRGGBB word's little-endian bytes are B, G, R, A.
fn to_bgra(indexes: &[u8], stride: usize, w: usize, h: usize, palette: &[u32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(w * h * 4);
    for row in indexes.chunks(stride).take(h) {
        for &i in &row[..w] {
            let argb = palette.get(usize::from(i)).copied().unwrap_or(0);
            out.extend_from_slice(&argb.to_le_bytes());
        }
    }
    out
}

/// 90 kHz ticks as a duration (0 for negative).
fn ticks(t: i64) -> Duration {
    Duration::from_micros(u64::try_from(t).unwrap_or(0) * 1_000 / 90)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ass_events_give_their_text() {
        assert_eq!(
            ass_text("3,0,Default,,0,0,0,,Hello, you\\Nthere"),
            "Hello, you\\Nthere"
        );
        assert_eq!(ass_text("plain"), "plain");
    }

    #[test]
    fn palette_pictures_become_bgra() {
        // 2×2 used of a 3-wide stride; colour 1 is opaque red.
        let indexes = [0, 1, 9, 1, 0, 9];
        let palette = [0x0000_0000, 0xffff_0000];
        let bgra = to_bgra(&indexes, 3, 2, 2, &palette);
        assert_eq!(
            bgra,
            [
                0, 0, 0, 0, 0, 0, 255, 255, //
                0, 0, 255, 255, 0, 0, 0, 0,
            ]
        );
    }
}
