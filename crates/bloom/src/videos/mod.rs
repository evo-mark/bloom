//! The Videos page's library: the films and TV episodes in the folders
//! chosen in Settings → Library → Videos, with what TheTVDB says about
//! them (posters, titles, episode names) when that's turned on.

pub mod info;
pub mod names;
pub mod tvdb;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use names::{Parsed, squash};

use self::info::InfoCache;
use self::tvdb::{Client, Kind};

/// How deep into a folder's subfolders to look.
const MAX_DEPTH: usize = 8;
/// Stop after this many files.
const MAX_FILES: usize = 20_000;
/// Posters looked for beside a film or in a show's folder.
const POSTER_NAMES: &[&str] = &["poster", "folder", "cover"];
const IMAGE_EXTENSIONS: &[&str] = &["jpg", "jpeg", "png", "webp"];

/// Everything on the Videos page.
#[derive(Debug, Clone, Default)]
pub struct Library {
    /// By title.
    pub films: Vec<Film>,
    /// By name.
    pub shows: Vec<Show>,
    /// Something shown came from TheTVDB (so it's credited).
    pub from_tvdb: bool,
}

#[derive(Debug, Clone)]
pub struct Film {
    /// The file, or a Blu-ray folder.
    pub path: PathBuf,
    pub title: String,
    pub year: Option<u32>,
    pub overview: Option<String>,
    pub poster: Option<PathBuf>,
    /// When it was put in the folder (its modification time, seconds
    /// since 1970).
    pub added: i64,
}

#[derive(Debug, Clone)]
pub struct Show {
    /// Tells shows apart (its name squashed, and year).
    pub key: String,
    pub name: String,
    pub year: Option<u32>,
    pub overview: Option<String>,
    pub poster: Option<PathBuf>,
    /// When its newest episode was put in the folder (seconds since 1970).
    pub added: i64,
    /// By number; specials (0) last.
    pub seasons: Vec<Season>,
}

impl Show {
    pub fn episode_count(&self) -> usize {
        self.seasons.iter().map(|s| s.episodes.len()).sum()
    }
}

#[derive(Debug, Clone)]
pub struct Season {
    pub number: u32,
    /// By number.
    pub episodes: Vec<Episode>,
}

#[derive(Debug, Clone)]
pub struct Episode {
    pub path: PathBuf,
    pub number: Option<u32>,
    /// The last of a double episode.
    pub last: Option<u32>,
    pub title: Option<String>,
    pub overview: Option<String>,
    /// `YYYY-MM-DD`.
    pub aired: Option<String>,
    pub still: Option<PathBuf>,
}

impl Library {
    /// What to call the film or episode at `path`, if it's in the library
    /// ("Buffy the Vampire Slayer · S1 E5 · Never Kill a Boy…").
    pub fn title_of(&self, path: &Path) -> Option<String> {
        if let Some(film) = self.films.iter().find(|f| f.path == path) {
            return Some(film.title.clone());
        }
        self.shows.iter().find_map(|show| {
            show.seasons.iter().find_map(|season| {
                let e = season.episodes.iter().find(|e| e.path == path)?;
                let mut parts = vec![show.name.clone()];
                match (season.number, e.number) {
                    (0, Some(n)) => parts.push(rust_i18n::t!("videos.special_n", n = n).into()),
                    (s, Some(n)) => {
                        parts.push(rust_i18n::t!("videos.episode_code", season = s, n = n).into())
                    }
                    _ => {}
                }
                parts.extend(e.title.clone());
                Some(parts.join(" · "))
            })
        })
    }
}

/// A video file found, and what its name says it is.
#[derive(Debug, Clone)]
struct FoundFile {
    path: PathBuf,
    parsed: Parsed,
    /// A show's own folder (for its poster), if it has one.
    show_folder: Option<PathBuf>,
    /// Its modification time (seconds since 1970).
    added: i64,
}

/// When `path` was last changed (seconds since 1970), else 0.
fn modified(path: &Path) -> i64 {
    std::fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(0))
}

/// The video files and Blu-ray folders in `folders`, leaving out the types
/// in `hidden`, extras and samples. Blocks: call it off the UI thread.
fn scan(folders: &[PathBuf], hidden: &[String]) -> Vec<FoundFile> {
    let mut found = Vec::new();
    for root in folders {
        walk(root, root, 0, hidden, &mut found);
    }
    found.sort_by(|a, b| a.path.cmp(&b.path));
    found.dedup_by(|a, b| a.path == b.path);
    found
}

fn walk(root: &Path, dir: &Path, depth: usize, hidden: &[String], found: &mut Vec<FoundFile>) {
    if depth > MAX_DEPTH || found.len() >= MAX_FILES {
        return;
    }
    if dir != root && bloom_disc::is_disc_root(dir) {
        // A Blu-ray folder: a film, as a whole.
        let name = dir.file_name().map(|n| n.to_string_lossy().into_owned());
        let parsed = names::parse(&dir.join(name.unwrap_or_default()), dir);
        found.push(FoundFile {
            path: dir.to_path_buf(),
            parsed,
            show_folder: None,
            added: modified(dir),
        });
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') || name == "BDMV" || name == "VIDEO_TS" {
            continue;
        }
        let path = entry.path();
        if path.is_dir() {
            walk(root, &path, depth + 1, hidden, found);
            continue;
        }
        let Some(ext) = crate::video_files::video_extension(&path) else {
            continue;
        };
        if hidden.contains(&ext) || names::is_extra(&path) || found.len() >= MAX_FILES {
            continue;
        }
        let parsed = names::parse(&path, root);
        let show_folder = matches!(parsed, Parsed::Episode { .. })
            .then(|| show_folder(&path, root))
            .flatten();
        let added = modified(&path);
        found.push(FoundFile {
            path,
            parsed,
            show_folder,
            added,
        });
    }
}

/// The folder of the show an episode's in: its season folder's parent, or
/// its own folder (not the library folder itself).
fn show_folder(episode: &Path, root: &Path) -> Option<PathBuf> {
    let parent = episode.parent()?;
    let name = parent.file_name()?.to_string_lossy().to_lowercase();
    let in_season = name.starts_with("season")
        || name.starts_with("series")
        || name.starts_with("special")
        || (name.len() <= 4
            && name.starts_with('s')
            && name[1..].chars().all(|c| c.is_ascii_digit()));
    let folder = if in_season { parent.parent()? } else { parent };
    (folder != root && folder.starts_with(root)).then(|| folder.to_path_buf())
}

/// A poster image named `stem` (any image type) in `dir`.
fn image_named(dir: &Path, stem: &str) -> Option<PathBuf> {
    IMAGE_EXTENSIONS
        .iter()
        .map(|ext| dir.join(format!("{stem}.{ext}")))
        .find(|p| p.is_file())
}

/// A film's own poster: `<file>-poster.jpg` or `<file>.jpg` beside it, or
/// `poster.jpg` (or `folder.jpg`…) in a folder of its own.
fn film_poster(path: &Path, title: &str) -> Option<PathBuf> {
    let dir = if path.is_dir() { path } else { path.parent()? };
    if !path.is_dir() {
        let stem = path.file_stem()?.to_string_lossy();
        if let Some(p) =
            image_named(dir, &format!("{stem}-poster")).or_else(|| image_named(dir, &stem))
        {
            return Some(p);
        }
    }
    // Only a folder named after the film is its own.
    let folder = dir.file_name()?.to_string_lossy();
    if !squash(&folder).starts_with(&squash(title)) {
        return None;
    }
    POSTER_NAMES.iter().find_map(|n| image_named(dir, n))
}

/// Put the files together as films and shows, with what's known of them.
fn build(files: &[FoundFile], cache: Option<&InfoCache>) -> Library {
    let mut library = Library::default();
    // Shows by key, with their episodes as found.
    let mut shows: BTreeMap<String, (Show, Vec<(u32, Episode)>)> = BTreeMap::new();
    for file in files {
        match &file.parsed {
            Parsed::Film { title, year } => {
                let info = cache.and_then(|c| c.movie(title, *year));
                library.from_tvdb |= info.is_some();
                let poster = film_poster(&file.path, title).or_else(|| {
                    let url = info.as_ref()?.image.as_deref()?;
                    cache?.art(url)
                });
                library.films.push(Film {
                    path: file.path.clone(),
                    title: info
                        .as_ref()
                        .map_or_else(|| title.clone(), |i| i.name.clone()),
                    year: info.as_ref().and_then(|i| i.year).or(*year),
                    overview: info.and_then(|i| i.overview),
                    poster,
                    added: file.added,
                });
            }
            Parsed::Episode {
                show,
                year,
                season,
                episode,
                last,
                title,
            } => {
                let key = match year {
                    Some(y) => format!("{}-{y}", squash(show)),
                    None => squash(show),
                };
                let (show_entry, episodes) = shows.entry(key.clone()).or_insert_with(|| {
                    let poster = file
                        .show_folder
                        .as_deref()
                        .and_then(|f| POSTER_NAMES.iter().find_map(|n| image_named(f, n)));
                    let show = Show {
                        key,
                        name: show.clone(),
                        year: *year,
                        overview: None,
                        poster,
                        added: 0,
                        seasons: Vec::new(),
                    };
                    (show, Vec::new())
                });
                show_entry.added = show_entry.added.max(file.added);
                episodes.push((
                    *season,
                    Episode {
                        path: file.path.clone(),
                        number: *episode,
                        last: *last,
                        title: title.clone(),
                        overview: None,
                        aired: None,
                        still: None,
                    },
                ));
            }
        }
    }

    for (_, (mut show, episodes)) in shows {
        let info = cache.and_then(|c| c.series(&show.name, show.year));
        let mut seasons: BTreeMap<u32, Vec<Episode>> = BTreeMap::new();
        for (season, mut episode) in episodes {
            if let (Some(info), Some(n)) = (&info, episode.number) {
                if let Some(e) = info
                    .episodes
                    .iter()
                    .find(|e| e.season == season && e.number == n)
                {
                    if e.name.is_some() {
                        episode.title = e.name.clone();
                    }
                    episode.overview = e.overview.clone();
                    episode.aired = e.aired.clone();
                    episode.still = e
                        .image
                        .as_deref()
                        .and_then(|url| cache.and_then(|c| c.art(url)));
                }
            }
            seasons.entry(season).or_default().push(episode);
        }
        if let Some(info) = &info {
            library.from_tvdb = true;
            show.name = info.name.clone();
            show.year = show.year.or(info.year);
            show.overview = info.overview.clone();
            if show.poster.is_none() {
                show.poster = info
                    .image
                    .as_deref()
                    .and_then(|url| cache.and_then(|c| c.art(url)));
            }
        }
        show.seasons = seasons
            .into_iter()
            .map(|(number, mut episodes)| {
                episodes.sort_by(|a, b| {
                    (a.number.is_none(), a.number, &a.path).cmp(&(
                        b.number.is_none(),
                        b.number,
                        &b.path,
                    ))
                });
                Season { number, episodes }
            })
            .collect();
        // Specials after the seasons.
        show.seasons.sort_by_key(|s| (s.number == 0, s.number));
        library.shows.push(show);
    }

    let sort_name = |name: &str| crate::theaudiodb::normalise(name);
    library
        .films
        .sort_by_cached_key(|f| (sort_name(&f.title), f.year, f.path.clone()));
    library
        .shows
        .sort_by_cached_key(|s| (sort_name(&s.name), s.year));
    library
}

/// Scan `folders` on a thread of its own. The receiver gets the library
/// as soon as it's found, with what's already known; then, with `client`
/// (downloading information is on), again as TheTVDB fills in what isn't.
/// Dropping the receiver stops it.
pub fn start(
    folders: Vec<PathBuf>,
    hidden: Vec<String>,
    client: Option<Client>,
) -> async_channel::Receiver<Arc<Library>> {
    let (tx, rx) = async_channel::bounded(1);
    let spawned = std::thread::Builder::new()
        .name("video-library".into())
        .spawn(move || {
            let files = scan(&folders, &hidden);
            let mut cache = InfoCache::open();
            if tx
                .send_blocking(Arc::new(build(&files, cache.as_ref())))
                .is_err()
            {
                return;
            }
            if let (Some(client), Some(cache)) = (client, cache.as_mut()) {
                fill_in(&files, cache, &client, &tx);
            }
        });
    if let Err(e) = spawned {
        tracing::warn!(error = %e, "can't scan the video folders");
    }
    rx
}

/// A show or film's name, and year if known.
type NameAndYear = (String, Option<u32>);

/// Ask TheTVDB about what isn't known yet, sending the library again as
/// each show or film is filled in.
fn fill_in(
    files: &[FoundFile],
    cache: &mut InfoCache,
    client: &Client,
    tx: &async_channel::Sender<Arc<Library>>,
) {
    // Each show and film once, with the episodes there are files of.
    let mut shows: BTreeMap<NameAndYear, Vec<(u32, u32)>> = BTreeMap::new();
    let mut films: Vec<NameAndYear> = Vec::new();
    for file in files {
        match &file.parsed {
            Parsed::Film { title, year } => films.push((title.clone(), *year)),
            Parsed::Episode {
                show,
                year,
                season,
                episode,
                ..
            } => {
                let episodes = shows.entry((show.clone(), *year)).or_default();
                if let Some(e) = episode {
                    episodes.push((*season, *e));
                }
            }
        }
    }
    films.sort();
    films.dedup();

    let send = |cache: &InfoCache| {
        tx.send_blocking(Arc::new(build(files, Some(cache))))
            .is_ok()
    };
    for ((name, year), episodes) in shows {
        if !cache.wants(Kind::Series, &name, year) {
            continue;
        }
        let series = match cache.fetch_series(client, &name, year) {
            Ok(s) => s,
            Err(tvdb::Error::Unauthorised) => {
                tracing::warn!("TheTVDB refused the API key: not looking anything up");
                return;
            }
            Err(e) => {
                tracing::debug!(error = %e, show = name, "can't look up show");
                continue;
            }
        };
        let Some(series) = series else {
            tracing::debug!(show = name, "show not found on TheTVDB");
            continue;
        };
        if let Some(url) = &series.image {
            cache.download_art(client, url, false);
        }
        if !send(cache) {
            return;
        }
        // Stills for the episodes there are files of.
        for info in series
            .episodes
            .iter()
            .filter(|e| episodes.contains(&(e.season, e.number)))
        {
            if let Some(url) = &info.image {
                cache.download_art(client, url, true);
            }
        }
        if !send(cache) {
            return;
        }
    }
    for (title, year) in films {
        if !cache.wants(Kind::Movie, &title, year) {
            continue;
        }
        match cache.fetch_movie(client, &title, year) {
            Ok(Some(found)) => {
                if let Some(url) = &found.image {
                    cache.download_art(client, url, false);
                }
                if !send(cache) {
                    return;
                }
            }
            Ok(None) => tracing::debug!(film = title, "film not found on TheTVDB"),
            Err(tvdb::Error::Unauthorised) => return,
            Err(e) => tracing::debug!(error = %e, film = title, "can't look up film"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn groups_shows_by_season() {
        let dir = std::env::temp_dir().join(format!("bloom-videos-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for f in [
            "Buffy the Vampire Slayer/Season 2/02 - Some Assembly Required.mkv",
            "Buffy the Vampire Slayer/Season 2/01 - When She Was Bad.mkv",
            "Buffy the Vampire Slayer/Season 1/Buffy.S01E01.mkv",
            "Buffy the Vampire Slayer/Specials/E01.mkv",
            "Buffy the Vampire Slayer/poster.jpg",
            "Alien (1979)/Alien.mkv",
            "Alien (1979)/poster.jpg",
            "Alien (1979)/Extras/Interview.mkv",
            "Arrival.2016.1080p.mp4",
            "Hidden.webm",
        ] {
            let path = dir.join(f);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, b"").unwrap();
        }
        std::fs::create_dir_all(dir.join("Heat (1995)/BDMV")).unwrap();
        std::fs::write(dir.join("Heat (1995)/BDMV/index.bdmv"), b"").unwrap();

        let files = scan(std::slice::from_ref(&dir), &["webm".to_string()]);
        let library = build(&files, None);
        let films: Vec<_> = library
            .films
            .iter()
            .map(|f| (f.title.as_str(), f.year, f.poster.is_some()))
            .collect();
        assert_eq!(
            films,
            [
                ("Alien", Some(1979), true),
                ("Arrival", Some(2016), false),
                ("Heat", Some(1995), false),
            ]
        );
        assert_eq!(library.shows.len(), 1);
        let buffy = &library.shows[0];
        assert!(buffy.poster.is_some());
        let seasons: Vec<_> = buffy
            .seasons
            .iter()
            .map(|s| {
                (
                    s.number,
                    s.episodes.iter().map(|e| e.number).collect::<Vec<_>>(),
                )
            })
            .collect();
        assert_eq!(
            seasons,
            [
                (1, vec![Some(1)]),
                (2, vec![Some(1), Some(2)]),
                (0, vec![Some(1)])
            ]
        );
        assert_eq!(
            buffy.seasons[1].episodes[0].title.as_deref(),
            Some("When She Was Bad")
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Scans and asks the real API (and uses the real cache):
    /// `BLOOM_THETVDB_API_KEY=… cargo test -- --ignored fills_in_from_thetvdb`
    #[test]
    #[ignore]
    fn fills_in_from_thetvdb() {
        let key = std::env::var(tvdb::API_KEY_ENV).expect("set BLOOM_THETVDB_API_KEY");
        let dir = std::env::temp_dir().join(format!("bloom-tvdb-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for f in [
            "Buffy the Vampire Slayer/Season 1/Buffy.S01E05.mkv",
            "Project.Hail.Mary.2026.2160p.mkv",
        ] {
            let path = dir.join(f);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, b"").unwrap();
        }
        let updates = start(vec![dir.clone()], Vec::new(), Some(Client::new(key)));
        let mut last = None;
        while let Ok(library) = updates.recv_blocking() {
            last = Some(library);
        }
        let library = last.unwrap();
        assert!(library.from_tvdb);
        let buffy = &library.shows[0];
        let episode = &buffy.seasons[0].episodes[0];
        assert_eq!(
            episode.title.as_deref(),
            Some("Never Kill a Boy on the First Date")
        );
        assert!(buffy.poster.is_some() && episode.still.is_some());
        assert!(library.films[0].poster.is_some());
        assert_eq!(library.films[0].title, "Project Hail Mary");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
