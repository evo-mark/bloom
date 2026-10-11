//! Subtitles inside the playing media file: the cues decoded so far (a
//! little ahead of playback), and which is showing when.

use std::sync::Arc;
use std::time::Duration;

use bloom_media::{CueContent, SubtitleCue};
use gpui::RenderImage;
use image::RgbaImage;

use crate::subtitles::clean;

/// Cues further behind the newest than this are let go.
const KEEP: Duration = Duration::from_secs(60);
/// At most this many cues at once.
const MOST: usize = 300;
/// A cue without an end (until the next one) shows for no longer than
/// this, in case its end was never read (e.g. just after a seek).
const LONGEST: Duration = Duration::from_secs(20);

/// One picture of a picture subtitle, ready to draw.
pub(super) struct Picture {
    pub image: Arc<RenderImage>,
    /// On the subtitle's canvas, in pixels.
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

enum Shown {
    Text(String),
    Pictures {
        canvas: (f32, f32),
        parts: Vec<Picture>,
    },
    Clear,
}

struct Cue {
    stream: usize,
    start: Duration,
    end: Option<Duration>,
    shown: Shown,
}

/// What a subtitle stream shows at some moment.
#[derive(Default)]
pub(super) struct Showing<'a> {
    pub text: Option<String>,
    /// The canvas (pixels) and the pictures on it.
    pub pictures: Option<((f32, f32), &'a [Picture])>,
}

#[derive(Default)]
pub(super) struct FileSubtitles {
    /// By start time.
    cues: Vec<Cue>,
}

impl FileSubtitles {
    /// Forget every cue. Returns their images, for the caller to free.
    pub(super) fn clear(&mut self) -> Vec<Arc<RenderImage>> {
        self.cues.drain(..).flat_map(images).collect()
    }

    /// A cue's been decoded. Returns images let go, for the caller to free.
    pub(super) fn add(&mut self, cue: SubtitleCue) -> Vec<Arc<RenderImage>> {
        let shown = match cue.content {
            CueContent::Text(text) => {
                let text = clean(&text);
                if text.is_empty() {
                    return Vec::new();
                }
                Shown::Text(text)
            }
            CueContent::Bitmap { canvas, parts } => Shown::Pictures {
                canvas: (canvas.0 as f32, canvas.1 as f32),
                parts: parts
                    .into_iter()
                    .filter_map(|p| {
                        let buffer = RgbaImage::from_raw(p.width, p.height, p.bgra)?;
                        Some(Picture {
                            image: Arc::new(RenderImage::new(vec![image::Frame::new(buffer)])),
                            x: p.x as f32,
                            y: p.y as f32,
                            w: p.width as f32,
                            h: p.height as f32,
                        })
                    })
                    .collect(),
            },
            CueContent::Clear => Shown::Clear,
        };
        let new = Cue {
            stream: cue.stream,
            start: cue.start,
            end: cue.end,
            shown,
        };
        let mut gone = Vec::new();
        // Read again (after a seek back): the newer copy replaces it.
        if let Some(i) = self
            .cues
            .iter()
            .position(|c| c.stream == new.stream && c.start == new.start)
        {
            gone.extend(images(self.cues.remove(i)));
        }
        let at = self.cues.partition_point(|c| c.start <= new.start);
        self.cues.insert(at, new);
        // Let go of the oldest.
        let newest = self.cues.last().map_or(Duration::ZERO, |c| c.start);
        let old = self
            .cues
            .partition_point(|c| c.start + KEEP < newest)
            .max(self.cues.len().saturating_sub(MOST));
        gone.extend(self.cues.drain(..old).flat_map(images));
        gone
    }

    /// What `stream` shows at `t`.
    pub(super) fn at(&self, stream: usize, t: Duration) -> Showing<'_> {
        let upto = self.cues.partition_point(|c| c.start <= t);
        let mine = || {
            self.cues
                .iter()
                .enumerate()
                .filter(|(_, c)| c.stream == stream)
        };
        // When a cue without an end of its own gives way: at the stream's
        // next cue.
        let end_of = |i: usize, cue: &Cue| {
            cue.end.unwrap_or_else(|| {
                let next = self.cues[i + 1..]
                    .iter()
                    .find(|c| c.stream == stream)
                    .map(|c| c.start);
                next.unwrap_or(Duration::MAX).min(cue.start + LONGEST)
            })
        };
        let lines: Vec<&str> = mine()
            .take_while(|(i, _)| *i < upto)
            .filter(|(i, c)| t < end_of(*i, c))
            .filter_map(|(_, c)| match &c.shown {
                Shown::Text(text) => Some(text.as_str()),
                _ => None,
            })
            .collect();
        // Pictures replace each other: the latest started is the one.
        let pictures = mine()
            .take_while(|(i, _)| *i < upto)
            .filter(|(_, c)| !matches!(c.shown, Shown::Text(_)))
            .last()
            .filter(|(i, c)| t < end_of(*i, c))
            .and_then(|(_, c)| match &c.shown {
                Shown::Pictures { canvas, parts } if !parts.is_empty() => {
                    Some((*canvas, parts.as_slice()))
                }
                _ => None,
            });
        Showing {
            text: (!lines.is_empty()).then(|| lines.join("\n")),
            pictures,
        }
    }
}

fn images(cue: Cue) -> Vec<Arc<RenderImage>> {
    match cue.shown {
        Shown::Pictures { parts, .. } => parts.into_iter().map(|p| p.image).collect(),
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bloom_media::SubtitleBitmap;

    fn secs(s: f32) -> Duration {
        Duration::from_secs_f32(s)
    }

    fn cue(stream: usize, start: f32, end: Option<f32>, content: CueContent) -> SubtitleCue {
        SubtitleCue {
            stream,
            start: secs(start),
            end: end.map(secs),
            content,
        }
    }

    fn picture() -> CueContent {
        CueContent::Bitmap {
            canvas: (1920, 1080),
            parts: vec![SubtitleBitmap {
                x: 10,
                y: 900,
                width: 2,
                height: 1,
                bgra: vec![255; 8],
            }],
        }
    }

    #[test]
    fn text_cues_show_in_their_time_and_stack() {
        let mut subs = FileSubtitles::default();
        subs.add(cue(
            2,
            1.0,
            Some(3.0),
            CueContent::Text("{\\i1}Hello{\\i0}".into()),
        ));
        subs.add(cue(2, 2.0, Some(4.0), CueContent::Text("there".into())));
        subs.add(cue(3, 1.0, Some(9.0), CueContent::Text("Bonjour".into())));
        let text = |t| subs.at(2, secs(t)).text;
        assert_eq!(text(0.5), None);
        assert_eq!(text(1.5).as_deref(), Some("Hello"));
        assert_eq!(text(2.5).as_deref(), Some("Hello\nthere"));
        assert_eq!(text(4.5), None);
        assert_eq!(subs.at(3, secs(5.0)).text.as_deref(), Some("Bonjour"));
    }

    #[test]
    fn pictures_last_until_cleared() {
        let mut subs = FileSubtitles::default();
        subs.add(cue(4, 10.0, None, picture()));
        subs.add(cue(4, 13.0, None, CueContent::Clear));
        subs.add(cue(4, 20.0, None, picture()));
        let shows = |t| subs.at(4, secs(t)).pictures.is_some();
        assert!(!shows(9.0));
        assert!(shows(10.0));
        assert!(shows(12.9));
        assert!(!shows(13.0), "cleared");
        assert!(shows(25.0));
        assert!(!shows(41.0), "nothing goes on for ever");
    }

    #[test]
    fn reading_again_replaces_and_old_cues_go() {
        let mut subs = FileSubtitles::default();
        subs.add(cue(4, 10.0, None, picture()));
        let gone = subs.add(cue(4, 10.0, None, picture()));
        assert_eq!(gone.len(), 1, "the first copy's image is let go");
        assert_eq!(subs.cues.len(), 1);
        subs.add(cue(2, 100.0, Some(101.0), CueContent::Text("Later".into())));
        assert_eq!(subs.cues.len(), 1, "a minute behind the newest is let go");
        assert_eq!(subs.clear().len(), 0);
    }
}
