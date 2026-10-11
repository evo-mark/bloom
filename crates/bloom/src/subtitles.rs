//! External subtitle files (SRT, ASS/SSA, MicroDVD, …) shown over the video,
//! timed against the playlist clock.

use rust_i18n::t;
use std::path::{Path, PathBuf};
use std::time::Duration;

#[derive(Debug, Clone, PartialEq)]
struct Cue {
    start: Duration,
    end: Duration,
    text: String,
}

#[derive(Debug, Clone)]
pub struct ExternalSubtitles {
    /// File name, for the menu.
    pub name: String,
    /// Where it was loaded from (to restore it later).
    pub path: Option<std::path::PathBuf>,
    /// Sorted by start time.
    cues: Vec<Cue>,
}

impl ExternalSubtitles {
    pub fn load(path: &Path) -> Result<Self, String> {
        let bytes = std::fs::read(path)
            .map_err(|e| t!("subfile.err.read", path = path.display(), error = e).into_owned())?;
        let name = path.file_name().map_or_else(
            || path.display().to_string(),
            |n| n.to_string_lossy().into_owned(),
        );
        let mut subs = Self::parse(name, path.extension(), &bytes)?;
        subs.path = Some(path.to_path_buf());
        Ok(subs)
    }

    /// Keep a downloaded subtitle file in the cache so a resumed session can
    /// reload it without downloading again; returns the parsed file.
    pub fn save_to_cache(name: &str, bytes: &[u8]) -> Result<Self, String> {
        let dir = cache_dir().ok_or_else(|| t!("subfile.err.no_cache").into_owned())?;
        std::fs::create_dir_all(&dir)
            .map_err(|e| t!("subfile.err.create", path = dir.display(), error = e).into_owned())?;
        // Only the file name: never let a server-supplied name escape the dir.
        let file = Path::new(name)
            .file_name()
            .ok_or_else(|| t!("subfile.err.bad_name").into_owned())?;
        let path = dir.join(file);
        // Parse first: only valid subtitles are cached.
        let mut subs = Self::from_bytes(name.to_string(), bytes)?;
        std::fs::write(&path, bytes)
            .map_err(|e| t!("subfile.err.save", path = path.display(), error = e).into_owned())?;
        subs.path = Some(path);
        Ok(subs)
    }

    /// Parse a file's contents; `name` (e.g. "film.srt") also hints the format.
    pub fn from_bytes(name: String, bytes: &[u8]) -> Result<Self, String> {
        let extension = Path::new(&name).extension().map(|e| e.to_os_string());
        Self::parse(name, extension.as_deref(), bytes)
    }

    fn parse(
        name: String,
        extension: Option<&std::ffi::OsStr>,
        bytes: &[u8],
    ) -> Result<Self, String> {
        let unsupported = || t!("subfile.err.unsupported", name = name).into_owned();
        let format = subparse::get_subtitle_format(extension, bytes).ok_or_else(unsupported)?;
        // Encoding is auto-detected; MicroDVD (frame-based) assumes 23.976 fps.
        let file = subparse::parse_bytes(format, bytes, None, 24_000.0 / 1001.0)
            .map_err(|e| t!("subfile.err.parse", name = name, error = e).into_owned())?;
        let entries = file
            .get_subtitle_entries()
            .map_err(|e| t!("subfile.err.parse", name = name, error = e).into_owned())?;

        let mut cues: Vec<Cue> = entries
            .into_iter()
            .filter_map(|e| {
                let text = clean(&e.line?);
                let ms = |t: i64| Duration::from_millis(t.max(0) as u64);
                let (start, end) = (ms(e.timespan.start.msecs()), ms(e.timespan.end.msecs()));
                (!text.is_empty() && end > start).then_some(Cue { start, end, text })
            })
            .collect();
        if cues.is_empty() {
            return Err(t!("subfile.err.empty", name = name).into_owned());
        }
        cues.sort_by_key(|c| c.start);
        Ok(Self {
            name,
            path: None,
            cues,
        })
    }

    /// Text to show at `t` (overlapping cues are stacked), if any.
    pub fn text_at(&self, t: Duration) -> Option<String> {
        // Cues starting after `t` can't be showing.
        let upto = self.cues.partition_point(|c| c.start <= t);
        let lines: Vec<&str> = self.cues[..upto]
            .iter()
            .filter(|c| t < c.end)
            .map(|c| c.text.as_str())
            .collect();
        (!lines.is_empty()).then(|| lines.join("\n"))
    }
}

/// Strip markup (`<i>`, `{\an8}`, …) and normalise line breaks.
/// Where downloaded subtitles are kept.
fn cache_dir() -> Option<PathBuf> {
    crate::config::project_dirs().map(|d| d.cache_dir().join("subtitles"))
}

/// Delete every downloaded subtitle file (Settings → Privacy → "Clear
/// history now").
pub fn clear_cache() {
    let Some(dir) = cache_dir() else { return };
    match std::fs::remove_dir_all(&dir) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => tracing::warn!(error = %e, "could not clear subtitle cache"),
    }
}

pub(crate) fn clean(raw: &str) -> String {
    let raw = raw
        .replace("\\N", "\n")
        .replace("\\n", "\n")
        .replace("\r", "");
    let mut out = String::with_capacity(raw.len());
    let mut depth: Option<char> = None;
    for ch in raw.chars() {
        match (depth, ch) {
            (None, '<') => depth = Some('>'),
            (None, '{') => depth = Some('}'),
            (Some(close), c) if c == close => depth = None,
            (Some(_), _) => {}
            (None, c) => out.push(c),
        }
    }
    out.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    const SRT: &str = "1\n00:00:01,000 --> 00:00:02,500\n<i>Hello</i> there\n{\\an8}second line\n\n\
                       2\n00:00:02,000 --> 00:00:04,000\nOverlap\n\n\
                       3\n00:01:00,000 --> 00:01:01,000\n<b></b>\n";

    fn subs() -> ExternalSubtitles {
        ExternalSubtitles::parse("film.srt".into(), Some("srt".as_ref()), SRT.as_bytes()).unwrap()
    }

    #[test]
    fn cleans_markup() {
        assert_eq!(clean("<i>Hi</i> {\\an8}there\\Nyou"), "Hi there\nyou");
        assert_eq!(clean("  a \r\n\n b "), "a\nb");
    }

    #[test]
    fn finds_cues_by_time() {
        let s = subs();
        let at = |ms| s.text_at(Duration::from_millis(ms));
        assert_eq!(at(500), None);
        assert_eq!(at(1_000).as_deref(), Some("Hello there\nsecond line"));
        assert_eq!(
            at(2_200).as_deref(),
            Some("Hello there\nsecond line\nOverlap")
        );
        assert_eq!(at(3_000).as_deref(), Some("Overlap"));
        assert_eq!(at(60_500), None, "markup-only cue is dropped");
    }

    #[test]
    fn rejects_non_subtitles() {
        assert!(
            ExternalSubtitles::parse("x.srt".into(), Some("srt".as_ref()), b"garbage").is_err()
        );
    }
}
