//! Telling films from TV episodes by their file and folder names, as
//! they're usually kept:
//!
//! - `Show Name S01E02 Episode Title.mkv` (also `s1e2`, `S01E02E03`,
//!   `S01E02-E03`, `1x02`), in any folder;
//! - `Show Name/Season 1/02 - Episode Title.mkv` (also `Series 1`, `S01`,
//!   `Specials`, and `Episode 2`, `E02` or `Ep 2` file names);
//! - `Film Title (2021).mkv`, or `Film.Title.2021.1080p.BluRay.x264.mkv`,
//!   or any of those as the folder the film is in.

use std::path::Path;
use std::sync::LazyLock;

use regex::Regex;

/// What a video file is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Parsed {
    Film {
        title: String,
        year: Option<u32>,
    },
    Episode {
        show: String,
        /// The show's year, if its name gave one (`Doctor Who (2005)`).
        year: Option<u32>,
        season: u32,
        /// `None`: in a season's folder, but no number to be found.
        episode: Option<u32>,
        /// The last of a double episode (`S01E01E02`).
        last: Option<u32>,
        /// What the file name says it's called, if anything.
        title: Option<String>,
    },
}

static SXXEXX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(?:^|[^a-z0-9])s(\d{1,3}) ?e(\d{1,4})(?: ?-? ?e?(\d{1,4}))?(?:[^a-z0-9]|$)")
        .unwrap()
});
static NXNN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)(?:^|[^a-z0-9])(\d{1,2})x(\d{2,3})(?:[^a-z0-9]|$)").unwrap());
static SEASON_FOLDER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^(?:season|series|staffel|saison|temporada|s) ?(\d{1,3})(?:\D.*)?$").unwrap()
});
/// `Disc 1`, `DISC_2` and the like, in a disc's folder name.
static DISC_MARK: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)(?:^|[^a-z0-9])dis[ck] ?(\d{1,2})(?:[^0-9]|$)").unwrap());

/// The disc number in a name (`INTERSTELLAR_DISC_2_BONUS`), if it has one.
pub fn disc_number(name: &str) -> Option<u32> {
    let spaced = name.replace(['_', '.'], " ");
    DISC_MARK.captures(&spaced)?.get(1)?.as_str().parse().ok()
}

/// `text` up to a disc number (`INTERSTELLAR DISC 1 HDCLUB`), if that
/// leaves anything.
fn before_disc_number(text: &str) -> String {
    match DISC_MARK.find(text) {
        Some(m) if m.start() > 0 => text[..m.start()].to_string(),
        _ => text.to_string(),
    }
}

/// A season named within a longer name (`Show S01 1080p`, `Show Season 2`).
static SEASON_MARK: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(?:^|[^a-z0-9])(?:s\d{1,3}|season ?\d{1,3}|series ?\d{1,3})(?:[^a-z0-9]|$)")
        .unwrap()
});
static SPECIALS_FOLDER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^(?:specials?|season 0+)$").unwrap());
/// `02 - Title`, `E02 Title`, `Episode 2`, `Ep. 2 - Title`.
static LEADING_EPISODE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^(?:(?:episode|ep|e) ?)?(\d{1,4})(?:[^0-9a-z]+(.*))?$").unwrap()
});
static DIGITS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\d+").unwrap());
/// `[group]` and `{tags}`.
static BRACKETS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\[[^\]]*\]|\{[^}]*\}").unwrap());

/// Words that start the release details after a title (`1080p BluRay x264`).
const RELEASE_WORDS: &[&str] = &[
    "480p",
    "576p",
    "720p",
    "1080p",
    "1080i",
    "2160p",
    "4k",
    "uhd",
    "bluray",
    "blu-ray",
    "bdrip",
    "brrip",
    "bdremux",
    "remux",
    "webrip",
    "web-dl",
    "webdl",
    "web",
    "hdtv",
    "dvdrip",
    "dvd",
    "hdrip",
    "x264",
    "x265",
    "h264",
    "h265",
    "h 264",
    "h 265",
    "hevc",
    "avc",
    "xvid",
    "divx",
    "10bit",
    "hdr",
    "hdr10",
    "dv",
    "proper",
    "repack",
    "internal",
    "limited",
    "extended",
    "unrated",
    "remastered",
    "dts",
    "ac3",
    "aac",
    "truehd",
    "atmos",
    "multi",
    "subbed",
];

/// Folders of extras, trailers and the like, not part of a library.
const EXTRAS_FOLDERS: &[&str] = &[
    "extras",
    "featurettes",
    "behind the scenes",
    "deleted scenes",
    "interviews",
    "scenes",
    "shorts",
    "trailers",
    "other",
    "samples",
    "sample",
];

/// A file to leave out: a sample, a trailer, or in a folder of extras.
pub fn is_extra(path: &Path) -> bool {
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    if stem == "sample" || stem.ends_with("-sample") || stem.ends_with("-trailer") {
        return true;
    }
    path.parent()
        .and_then(Path::file_name)
        .is_some_and(|f| EXTRAS_FOLDERS.contains(&f.to_string_lossy().to_lowercase().as_str()))
}

/// What `path` is. `root` is the library folder it was found in: folder
/// names above it aren't looked at.
pub fn parse(path: &Path, root: &Path) -> Parsed {
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    // Folders between the root and the file, nearest first.
    let folders: Vec<String> = path
        .parent()
        .into_iter()
        .flat_map(Path::ancestors)
        .take_while(|p| p.starts_with(root) && *p != root)
        .filter_map(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
        .collect();

    if let Some(episode) = marked_episode(&stem, &folders) {
        return episode;
    }
    if let Some(episode) = episode_in_season_folder(&stem, &folders) {
        return episode;
    }
    film(&stem, &folders)
}

/// `S01E02` or `1x02` in the file name.
fn marked_episode(stem: &str, folders: &[String]) -> Option<Parsed> {
    let text = unbracket(stem);
    let text = spaced(&text);
    let caps = SXXEXX.captures(&text).or_else(|| NXNN.captures(&text))?;
    let whole = caps.get(0)?;
    let number = |i: usize| caps.get(i).and_then(|m| m.as_str().parse::<u32>().ok());
    let season = number(1)?;
    let episode = number(2)?;
    let last = number(3).filter(|&l| l > episode);
    let (name, year) = title_and_year(&text[..whole.start()]);
    // The show's folder, unless it's a release's (`Show.S01E02.1080p/`).
    let folder =
        show_from_folders(folders).filter(|(f, _)| !SXXEXX.is_match(f) && !NXNN.is_match(f));
    let (show, year) = match folder {
        None if name.is_empty() => return None,
        Some(folder) if name.is_empty() => folder,
        // A short name in the file (`Buffy.S01E01`) in the show's folder
        // (`Buffy the Vampire Slayer/`): the folder's is the full one.
        Some((f, folder_year)) if squash(&f).starts_with(&squash(&name)) => {
            (f, folder_year.or(year))
        }
        _ => (name, year),
    };
    Some(Parsed::Episode {
        show,
        year,
        season,
        episode: Some(episode),
        last,
        title: episode_title(&text[whole.end()..]),
    })
}

/// A file in `Show/Season 2/`.
fn episode_in_season_folder(stem: &str, folders: &[String]) -> Option<Parsed> {
    let season = season_of(folders.first()?)?;
    let (show, year) = show_from_folders(folders)?;
    let text = spaced(&unbracket(stem));
    let (episode, title) = match LEADING_EPISODE.captures(&text) {
        Some(caps) => (
            caps.get(1).and_then(|m| m.as_str().parse().ok()),
            caps.get(2).and_then(|m| episode_title(m.as_str())),
        ),
        None => (None, episode_title(&text)),
    };
    Some(Parsed::Episode {
        show,
        year,
        season,
        episode,
        last: None,
        title,
    })
}

/// The season a folder's for (`Season 2`, `S02`, `Specials` = 0).
fn season_of(folder: &str) -> Option<u32> {
    if SPECIALS_FOLDER.is_match(folder) {
        return Some(0);
    }
    SEASON_FOLDER
        .captures(folder)?
        .get(1)?
        .as_str()
        .parse()
        .ok()
}

/// The show's name from the folders: the nearest that isn't a season's.
fn show_from_folders(folders: &[String]) -> Option<(String, Option<u32>)> {
    folders
        .iter()
        .find(|f| season_of(f).is_none())
        .map(|f| {
            let text = spaced(&unbracket(f));
            // A season pack's folder (`Show.S01.1080p…`, `Show Season 2`):
            // the show's name is what comes before.
            let end = SEASON_MARK.find(&text).map_or(text.len(), |m| m.start());
            title_and_year(&text[..end])
        })
        .filter(|(name, _)| !name.is_empty())
}

fn film(stem: &str, folders: &[String]) -> Parsed {
    let (title, year) = title_and_year(&before_disc_number(&spaced(&unbracket(stem))));
    // A film named only in its folder (`Film (2021)/movie.mkv`), or a
    // year only there.
    let folder = folders
        .first()
        .map(|f| title_and_year(&spaced(&unbracket(f))))
        .filter(|(name, _)| !name.is_empty());
    match folder {
        Some((name, Some(folder_year))) if year.is_none() => {
            let generic = title.is_empty()
                || matches!(
                    title.to_lowercase().as_str(),
                    "movie" | "film" | "main" | "feature"
                )
                || squash(&name).starts_with(&squash(&title));
            if generic {
                return Parsed::Film {
                    title: name,
                    year: Some(folder_year),
                };
            }
            Parsed::Film { title, year }
        }
        Some((name, folder_year)) if title.is_empty() => Parsed::Film {
            title: name,
            year: folder_year,
        },
        _ => Parsed::Film {
            title: if title.is_empty() {
                stem.to_string()
            } else {
                title
            },
            year,
        },
    }
}

/// A title and its year from `Title (2021) 1080p…` or `Title 2021 …`.
fn title_and_year(text: &str) -> (String, Option<u32>) {
    // The last year that isn't the start of the title (`1917 (2019)`,
    // `2001 A Space Odyssey 1968`).
    let year = years(text).into_iter().rev().find(|&(at, _)| at > 0);
    match year {
        Some((at, year)) => {
            let mut title = tidy(before_release_words(&text[..at]));
            // The year twice (`Resident.Evil.2026.2026`): once is the year.
            if let Some(rest) = title.strip_suffix(&year.to_string()) {
                let rest = tidy(rest);
                if !rest.is_empty() {
                    title = rest;
                }
            }
            (title, Some(year))
        }
        None => (tidy(before_release_words(text)), None),
    }
}

/// Where each year-like number (1900–2099, on its own, maybe bracketed)
/// starts in `text`, and the year.
fn years(text: &str) -> Vec<(usize, u32)> {
    DIGITS
        .find_iter(text)
        .filter(|m| m.len() == 4 && (m.as_str().starts_with("19") || m.as_str().starts_with("20")))
        .filter_map(|m| {
            let before = text[..m.start()].chars().next_back();
            let after = text[m.end()..].chars().next();
            if before.is_some_and(char::is_alphanumeric) || after.is_some_and(char::is_alphanumeric)
            {
                return None;
            }
            let at = match before {
                Some('(' | '[') => m.start() - 1,
                _ => m.start(),
            };
            Some((at, m.as_str().parse().ok()?))
        })
        .collect()
}

/// An episode's title from what follows its number, if anything's left.
fn episode_title(text: &str) -> Option<String> {
    let title = tidy(before_release_words(text));
    (!title.is_empty()).then_some(title)
}

/// `text` up to the first release detail (`1080p`, `BluRay`…).
fn before_release_words(text: &str) -> &str {
    let lower = text.to_lowercase();
    let mut cut = text.len();
    for word in RELEASE_WORDS {
        let mut from = 0;
        while let Some(i) = lower[from..].find(word) {
            let start = from + i;
            let end = start + word.len();
            let bounded = |c: Option<char>| c.is_none_or(|c| !c.is_alphanumeric());
            if bounded(lower[..start].chars().next_back()) && bounded(lower[end..].chars().next()) {
                cut = cut.min(start);
                break;
            }
            from = end;
        }
    }
    &text[..cut]
}

/// Dots and underscores between words as spaces (`Film.Title.2021`), but
/// not in initials (`S.H.I.E.L.D.`) — those keep theirs.
fn spaced(text: &str) -> String {
    let dotted = text.matches('.').count() >= 2 && !text.contains(' ');
    let mut out = String::with_capacity(text.len());
    let chars: Vec<char> = text.chars().collect();
    // A lone capital at `j`: nothing alphanumeric either side of it.
    let lone_capital = |j: usize| {
        chars.get(j).is_some_and(|c| c.is_uppercase())
            && (j == 0 || !chars[j - 1].is_alphanumeric())
            && chars.get(j + 1).is_none_or(|c| !c.is_alphanumeric())
    };
    for (i, &c) in chars.iter().enumerate() {
        // The dot after an initial in a run of them (`S.H.I.E.L.D.`), not
        // after a word that happens to be one letter (`U.Are`, `A.Knives`).
        let initial = c == '.'
            && i >= 1
            && lone_capital(i - 1)
            && ((lone_capital(i + 1) && chars.get(i + 2) == Some(&'.'))
                || (i >= 3 && chars[i - 2] == '.' && lone_capital(i - 3)));
        match c {
            '_' => out.push(' '),
            '.' if dotted && !initial => out.push(' '),
            _ => out.push(c),
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// `text` without `[group]`/`{tags}`, but keeping a bracketed year
/// (`[1995]`).
fn unbracket(text: &str) -> String {
    BRACKETS
        .replace_all(text, |c: &regex::Captures<'_>| {
            let inner = c[0].trim_matches(|c| matches!(c, '[' | ']' | '{' | '}'));
            if years(inner).first().is_some_and(|&(at, _)| at == 0) && inner.len() == 4 {
                format!("({inner})")
            } else {
                " ".to_string()
            }
        })
        .into_owned()
}

/// Trim separators and brackets left at either end.
fn tidy(text: &str) -> String {
    let trimmed = text.trim_matches(|c: char| {
        c.is_whitespace() || matches!(c, '-' | '–' | '.' | ',' | '(' | ')' | '[' | ']' | ':')
    });
    trimmed.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Letters and digits only, lowercase: for comparing names.
pub fn squash(text: &str) -> String {
    text.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_in(path: &str) -> Parsed {
        parse(Path::new(&format!("/lib/{path}")), Path::new("/lib"))
    }

    fn film(title: &str, year: Option<u32>) -> Parsed {
        Parsed::Film {
            title: title.into(),
            year,
        }
    }

    fn episode(show: &str, season: u32, episode: u32, title: Option<&str>) -> Parsed {
        Parsed::Episode {
            show: show.into(),
            year: None,
            season,
            episode: Some(episode),
            last: None,
            title: title.map(String::from),
        }
    }

    #[test]
    fn films() {
        assert_eq!(
            parse_in("Project Hail Mary (2026).mkv"),
            film("Project Hail Mary", Some(2026))
        );
        assert_eq!(
            parse_in("Blade.Runner.2049.2017.2160p.UHD.BluRay.x265-GROUP.mkv"),
            film("Blade Runner 2049", Some(2017))
        );
        assert_eq!(parse_in("1917 (2019).mp4"), film("1917", Some(2019)));
        assert_eq!(
            parse_in("INTERSTELLAR_COLLECTORS_HDCLUB/INTERSTELLAR_DISC_1_HDCLUB.iso"),
            film("INTERSTELLAR", None)
        );
        assert_eq!(
            parse_in("Resident.Evil.2026.2026.1080p.AMZN.WEB-DL.mkv"),
            film("Resident Evil", Some(2026))
        );
        assert_eq!(
            parse_in("U.Are.the.Universe.2024.1080p.WEB-DL.mkv"),
            film("U Are the Universe", Some(2024))
        );
        assert_eq!(
            parse_in("Wake.Up.Dead.Man.A.Knives.Out.Mystery.2025.1080p.NF.WEB-DL.mkv"),
            film("Wake Up Dead Man A Knives Out Mystery", Some(2025))
        );
        assert_eq!(
            parse_in("Heat [1995] [1080p].mkv"),
            film("Heat", Some(1995))
        );
        assert_eq!(parse_in("Home_Movies.avi"), film("Home Movies", None));
        assert_eq!(
            parse_in("Alien (1979)/movie.mkv"),
            film("Alien", Some(1979))
        );
        assert_eq!(
            parse_in("Alien (1979)/Alien.1080p.mkv"),
            film("Alien", Some(1979))
        );
        assert_eq!(
            parse_in("Films/Arrival (2016)/Arrival.2016.mkv"),
            film("Arrival", Some(2016))
        );
    }

    #[test]
    fn marked_episodes() {
        assert_eq!(
            parse_in("Buffy.the.Vampire.Slayer.S02E03.School.Hard.720p.mkv"),
            episode("Buffy the Vampire Slayer", 2, 3, Some("School Hard"))
        );
        assert_eq!(
            parse_in("TV/Buffy/buffy - 1x05 - Never Kill a Boy on the First Date.avi"),
            episode("Buffy", 1, 5, Some("Never Kill a Boy on the First Date"))
        );
        assert_eq!(
            parse_in("Buffy the Vampire Slayer/Season 1/Buffy.S01E01.mkv"),
            episode("Buffy the Vampire Slayer", 1, 1, None)
        );
        // A season pack's folder names the show, without its season.
        assert_eq!(
            parse_in(
                "Cunk.on.Cinema.S01.1080p.iP.WEB-DL.AAC2.0.H.264-RAWR/\
                 Cunk.on.Cinema.S01E02.1080p.iP.WEB-DL.AAC2.0.H.264-RAWR.mkv"
            ),
            episode("Cunk on Cinema", 1, 2, None)
        );
        assert_eq!(
            parse_in("Cunk on Cinema Season 1/S01E03.mkv"),
            episode("Cunk on Cinema", 1, 3, None)
        );
        // A release's folder isn't the show's.
        assert_eq!(
            parse_in("Downloads/Some.Show.S01E02.720p/Some.Show.S01E02.720p.mkv"),
            episode("Some Show", 1, 2, None)
        );
        // No show name in the file: the folder's.
        assert_eq!(
            parse_in("Firefly/Season 1/S01E01.mkv"),
            episode("Firefly", 1, 1, None)
        );
        assert_eq!(
            parse_in("Doctor Who (2005) - S01E01 - Rose.mkv"),
            Parsed::Episode {
                show: "Doctor Who".into(),
                year: Some(2005),
                season: 1,
                episode: Some(1),
                last: None,
                title: Some("Rose".into()),
            }
        );
        assert_eq!(
            parse_in("Show S01E01E02.mkv"),
            Parsed::Episode {
                show: "Show".into(),
                year: None,
                season: 1,
                episode: Some(1),
                last: Some(2),
                title: None,
            }
        );
        // A resolution isn't an episode.
        assert!(matches!(
            parse_in("Holiday 1920x1080.mkv"),
            Parsed::Film { .. }
        ));
    }

    #[test]
    fn episodes_in_season_folders() {
        assert_eq!(
            parse_in("Buffy the Vampire Slayer/Season 2/03 - School Hard.mkv"),
            episode("Buffy the Vampire Slayer", 2, 3, Some("School Hard"))
        );
        assert_eq!(
            parse_in("Angel (1999)/Series 01/Episode 4.mkv"),
            Parsed::Episode {
                show: "Angel".into(),
                year: Some(1999),
                season: 1,
                episode: Some(4),
                last: None,
                title: None,
            }
        );
        assert_eq!(
            parse_in("Angel/Specials/E01 - Making Of.mkv"),
            episode("Angel", 0, 1, Some("Making Of"))
        );
        assert_eq!(
            parse_in("Angel/S03/Unnumbered.mkv"),
            Parsed::Episode {
                show: "Angel".into(),
                year: None,
                season: 3,
                episode: None,
                last: None,
                title: Some("Unnumbered".into()),
            }
        );
    }

    #[test]
    fn extras_are_left_out() {
        assert!(is_extra(Path::new(
            "/lib/Alien (1979)/Extras/Interview.mkv"
        )));
        assert!(is_extra(Path::new("/lib/Alien (1979)/alien-trailer.mkv")));
        assert!(is_extra(Path::new("/lib/Alien (1979)/sample.mkv")));
        assert!(!is_extra(Path::new("/lib/Alien (1979)/Alien.mkv")));
    }

    #[test]
    fn initials_keep_their_dots() {
        assert_eq!(
            parse_in("Agents.of.S.H.I.E.L.D.S01E01.Pilot.mkv"),
            episode("Agents of S.H.I.E.L.D", 1, 1, Some("Pilot"))
        );
    }
}
