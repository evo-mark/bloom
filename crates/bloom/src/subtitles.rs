//! External subtitle files (SRT, ASS/SSA, MicroDVD, …) shown over the video,
//! timed against the playlist clock.

use rust_i18n::t;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// The character encoding a subtitle file is in; `None` to guess.
pub type Encoding = Option<&'static encoding_rs::Encoding>;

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
    /// `encoding`: what the text is in; `None` to guess.
    pub fn load(path: &Path, encoding: Encoding) -> Result<Self, String> {
        let bytes = std::fs::read(path)
            .map_err(|e| t!("subfile.err.read", path = path.display(), error = e).into_owned())?;
        let name = path.file_name().map_or_else(
            || path.display().to_string(),
            |n| n.to_string_lossy().into_owned(),
        );
        let mut subs = Self::parse(name, path.extension(), &bytes, encoding)?;
        subs.path = Some(path.to_path_buf());
        Ok(subs)
    }

    /// Keep a downloaded subtitle file in the cache so a resumed session can
    /// reload it without downloading again; returns the parsed file.
    pub fn save_to_cache(name: &str, bytes: &[u8], encoding: Encoding) -> Result<Self, String> {
        let dir = cache_dir().ok_or_else(|| t!("subfile.err.no_cache").into_owned())?;
        std::fs::create_dir_all(&dir)
            .map_err(|e| t!("subfile.err.create", path = dir.display(), error = e).into_owned())?;
        // Only the file name: never let a server-supplied name escape the dir.
        let file = Path::new(name)
            .file_name()
            .ok_or_else(|| t!("subfile.err.bad_name").into_owned())?;
        let path = dir.join(file);
        // Parse first: only valid subtitles are cached.
        let mut subs = Self::from_bytes(name.to_string(), bytes, encoding)?;
        std::fs::write(&path, bytes)
            .map_err(|e| t!("subfile.err.save", path = path.display(), error = e).into_owned())?;
        subs.path = Some(path);
        Ok(subs)
    }

    /// Parse a file's contents; `name` (e.g. "film.srt") also hints the format.
    pub fn from_bytes(name: String, bytes: &[u8], encoding: Encoding) -> Result<Self, String> {
        let extension = Path::new(&name).extension().map(|e| e.to_os_string());
        Self::parse(name, extension.as_deref(), bytes, encoding)
    }

    fn parse(
        name: String,
        extension: Option<&std::ffi::OsStr>,
        bytes: &[u8],
        encoding: Encoding,
    ) -> Result<Self, String> {
        let unsupported = || t!("subfile.err.unsupported", name = name).into_owned();
        let format = subparse::get_subtitle_format(extension, bytes).ok_or_else(unsupported)?;
        // Encoding is guessed unless given; MicroDVD (frame-based) assumes
        // 23.976 fps.
        let file = subparse::parse_bytes(format, bytes, encoding, 24_000.0 / 1001.0)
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

/// Subtitle file types looked for beside a video.
const BESIDE_EXTENSIONS: [&str; 4] = ["srt", "ass", "ssa", "sub"];

/// A subtitle file found beside a video.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Beside {
    pub path: PathBuf,
    /// It's in one of the languages wanted, or doesn't say: fit to show.
    pub wanted: bool,
}

/// The subtitle file beside `video` that suits `languages` (most wanted
/// first) best: named after the video (`film.srt`, `film.en.srt`,
/// `film.French.srt`), in the most wanted language, else in none named,
/// else in another; full subtitles before forced ones.
pub fn find_beside(video: &Path, languages: &[String]) -> Option<Beside> {
    let stem = video.file_stem()?.to_str()?;
    let entries = std::fs::read_dir(video.parent()?).ok()?;
    let names: Vec<String> = entries
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .collect();
    best_beside(stem, &names, languages).map(|(name, wanted)| Beside {
        path: video.with_file_name(name),
        wanted,
    })
}

/// Of the file `names` in a folder, the subtitles for a video named
/// `stem`, and whether they're in a language wanted (or don't say).
fn best_beside(stem: &str, names: &[String], languages: &[String]) -> Option<(String, bool)> {
    let stem = stem.to_lowercase();
    names
        .iter()
        .filter_map(|name| {
            let lower = name.to_lowercase();
            let (base, extension) = lower.rsplit_once('.')?;
            if !BESIDE_EXTENSIONS.contains(&extension) {
                return None;
            }
            // `film` or `film.<tags>`.
            let tags = if base == stem {
                ""
            } else {
                base.strip_prefix(&stem)?.strip_prefix('.')?
            };
            let tags: Vec<&str> = tags.split(['.', '_']).filter(|t| !t.is_empty()).collect();
            let language = tags.iter().find_map(|t| tag_language(t));
            let forced = tags.contains(&"forced");
            // Wanted languages in order, then no language, then others.
            let rank = match language {
                Some(l) => {
                    bloom_engine::languages::rank(languages, l).unwrap_or(languages.len() + 1)
                }
                None => languages.len(),
            };
            Some((rank, forced, name, rank <= languages.len()))
        })
        .min_by(|a, b| (a.0, a.1, a.2).cmp(&(b.0, b.1, b.2)))
        .map(|(_, _, name, wanted)| (name.clone(), wanted))
}

/// The language a file name's tag names (`en`, `eng`, `english`), if any.
fn tag_language(tag: &str) -> Option<&'static str> {
    bloom_engine::languages::normalise(tag).or_else(|| {
        let mut chars = tag.chars();
        let titled: String = chars
            .next()?
            .to_uppercase()
            .chain(chars.flat_map(char::to_lowercase))
            .collect();
        isolang::Language::from_name(&titled).map(|l| l.to_639_3())
    })
}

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

/// Strip markup (`<i>`, `{\an8}`, …) and normalise line breaks.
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
        ExternalSubtitles::parse(
            "film.srt".into(),
            Some("srt".as_ref()),
            SRT.as_bytes(),
            None,
        )
        .unwrap()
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
    fn finds_subtitles_beside_a_video() {
        let names = |n: &[&str]| n.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let langs = names(&["fra", "eng"]);
        let best = |files: &[&str]| best_beside("Film (2020)", &names(files), &langs);
        let found = |name: &str, wanted| Some((name.to_string(), wanted));
        let folder = [
            "Film (2020).mkv",
            "Film (2020).en.srt",
            "Film (2020).French.forced.srt",
            "Film (2020).fr.srt",
            "Film (2020).srt",
            "Other.fr.srt",
            "Film (2020) extras.fr.srt",
        ];
        assert_eq!(best(&folder), found("Film (2020).fr.srt", true));
        // A forced file only after the language's full one.
        assert_eq!(
            best(&folder[..3]),
            found("Film (2020).French.forced.srt", true)
        );
        assert_eq!(best(&folder[..2]), found("Film (2020).en.srt", true));
        // No language named beats one not wanted.
        assert_eq!(
            best(&["Film (2020).de.srt", "film (2020).SRT"]),
            found("film (2020).SRT", true)
        );
        assert_eq!(
            best(&["Film (2020).de.srt"]),
            found("Film (2020).de.srt", false)
        );
        assert_eq!(best(&["Other.fr.srt", "Film (2020).mkv"]), None);
    }

    #[test]
    fn rejects_non_subtitles() {
        assert!(
            ExternalSubtitles::parse("x.srt".into(), Some("srt".as_ref()), b"garbage", None)
                .is_err()
        );
    }
}
