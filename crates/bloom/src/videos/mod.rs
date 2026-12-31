//! The Videos page's library: the films and TV episodes in the folders
//! chosen in Settings → Library → Videos, with what TheTVDB says about
//! them (posters, titles, episode names) when that's turned on.

pub mod info;
pub mod names;
pub mod overrides;
pub mod ratings;
pub mod tvdb;

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use names::{Parsed, squash};

use self::info::{InfoCache, Pin};
use self::overrides::Overrides;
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
    /// From TheTVDB ("Drama", "Science Fiction").
    pub genres: Vec<String>,
    /// When it was put in the folder (its modification time, seconds
    /// since 1970).
    pub added: i64,
    /// Tells it from others of the same title ("Bonus Disc", "Disc 2"), or
    /// your own ("Director's Cut").
    pub edition: Option<String>,
}

#[derive(Debug, Clone)]
pub struct Show {
    /// Tells shows apart (its name squashed, and year).
    pub key: String,
    /// What your corrections to it are kept under: its key as its files'
    /// names give it, before any correction.
    pub override_key: String,
    pub name: String,
    pub year: Option<u32>,
    pub overview: Option<String>,
    pub poster: Option<PathBuf>,
    /// From TheTVDB ("Drama", "Comedy").
    pub genres: Vec<String>,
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
            return Some(match &film.edition {
                Some(edition) => format!("{} · {edition}", film.title),
                None => film.title.clone(),
            });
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
    /// What corrections to it are kept under: a film's path, an episode's
    /// show's key (as the names give them).
    override_key: String,
    /// A Blu-ray folder's own title, from its disc library metadata.
    disc_name: Option<String>,
}

/// A show's key: its name squashed, and year.
fn show_key(name: &str, year: Option<u32>) -> String {
    match year {
        Some(y) => format!("{}-{y}", squash(name)),
        None => squash(name),
    }
}

/// What corrections to `path`, named as `parsed` says, are kept under.
fn override_key(path: &Path, parsed: &Parsed) -> String {
    match parsed {
        Parsed::Film { .. } => path.to_string_lossy().into_owned(),
        Parsed::Episode { show, year, .. } => show_key(show, *year),
    }
}

/// A Blu-ray folder's title from its disc library metadata
/// (`BDMV/META/DL/bdmt_eng.xml`, else another language's).
fn disc_name(dir: &Path) -> Option<String> {
    let meta = dir.join("BDMV").join("META").join("DL");
    let english = meta.join("bdmt_eng.xml");
    let file = if english.is_file() {
        english
    } else {
        std::fs::read_dir(&meta)
            .ok()?
            .flatten()
            .map(|e| e.path())
            .find(|p| {
                p.file_name()
                    .is_some_and(|n| n.to_string_lossy().starts_with("bdmt_"))
            })?
    };
    title_in_bdmt(&std::fs::read_to_string(file).ok()?)
}

/// The `<di:title><di:name>` of a disc library metadata file.
fn title_in_bdmt(xml: &str) -> Option<String> {
    let title = &xml[xml.find("<di:title>")?..];
    let start = title.find("<di:name>")? + "<di:name>".len();
    let end = title[start..].find("</di:name>")? + start;
    let name = title[start..end]
        .replace("&amp;", "&")
        .replace("&apos;", "'")
        .replace("&quot;", "\"")
        .replace("&lt;", "<")
        .replace("&gt;", ">");
    let name = name.trim();
    (!name.is_empty()).then(|| name.to_string())
}

/// Apply your corrections to the names the files gave, and say which
/// shows and films you've pinned to TheTVDB entries.
fn apply_overrides(files: &mut [FoundFile], overrides: &Overrides) -> Vec<Pin> {
    let mut pins = Vec::new();
    for file in files {
        match &mut file.parsed {
            Parsed::Film { title, year } => {
                let Some(o) = overrides.film(&file.path) else {
                    continue;
                };
                if let Some(t) = o.title.clone().filter(|t| !t.trim().is_empty()) {
                    *title = t;
                }
                if o.year.is_some() {
                    *year = o.year;
                }
                if let Some(id) = o.tvdb_id {
                    pins.push(Pin {
                        kind: Kind::Movie,
                        name: title.clone(),
                        year: *year,
                        id,
                    });
                }
            }
            Parsed::Episode { show, year, .. } => {
                let Some(o) = overrides.show(&file.override_key) else {
                    continue;
                };
                if let Some(t) = o.title.clone().filter(|t| !t.trim().is_empty()) {
                    *show = t;
                }
                if o.year.is_some() {
                    *year = o.year;
                }
                if let Some(id) = o.tvdb_id {
                    let pin = Pin {
                        kind: Kind::Series,
                        name: show.clone(),
                        year: *year,
                        id,
                    };
                    if !pins.contains(&pin) {
                        pins.push(pin);
                    }
                }
            }
        }
    }
    pins
}

/// Tell films of the same title (and year) apart: by what a disc's own
/// title adds ("Interstellar Bonus Disc"), else a disc number, else the
/// file's name. Your own edition is always shown.
fn label_editions(films: &mut [Film], files: &[FoundFile], overrides: &Overrides) {
    let mut groups: HashMap<(String, Option<u32>), Vec<usize>> = HashMap::new();
    for (i, film) in films.iter().enumerate() {
        groups
            .entry((squash(&film.title), film.year))
            .or_default()
            .push(i);
    }
    for group in groups.into_values().filter(|g| g.len() > 1) {
        let mut labels: Vec<Option<String>> = group
            .iter()
            .map(|&i| {
                let film = &films[i];
                let file = files.iter().find(|f| f.path == film.path);
                auto_edition(film, file.and_then(|f| f.disc_name.as_deref()))
            })
            .collect();
        // Still alike: their names, then.
        for (k, &i) in group.iter().enumerate() {
            let alike = labels
                .iter()
                .enumerate()
                .any(|(j, l)| j != k && *l == labels[k]);
            if labels[k].is_none() || alike {
                labels[k] = Some(file_label(&films[i].path));
            }
        }
        for (&i, label) in group.iter().zip(labels) {
            films[i].edition = label;
        }
    }
    for film in films.iter_mut() {
        if let Some(edition) = overrides
            .film(&film.path)
            .and_then(|o| o.edition.clone())
            .filter(|e| !e.trim().is_empty())
        {
            film.edition = Some(edition);
        }
    }
}

/// What tells `film` from others of its title, if anything does: what
/// its disc's title (`disc_name`) adds to it, else its disc number.
fn auto_edition(film: &Film, disc_name: Option<&str>) -> Option<String> {
    if let Some(name) = disc_name.filter(|n| squash(n) != squash(&film.title)) {
        // "Interstellar Bonus Disc" → "Bonus Disc".
        let rest = name
            .get(..film.title.len())
            .filter(|start| start.eq_ignore_ascii_case(&film.title))
            .map(|_| {
                name[film.title.len()..].trim_start_matches([' ', ':', '-', '–', '—', '·', ','])
            })
            .filter(|rest| !rest.trim().is_empty());
        return Some(rest.unwrap_or(name).trim().to_string());
    }
    let name = film.path.file_name()?.to_string_lossy().into_owned();
    names::disc_number(&name).map(|n| rust_i18n::t!("videos.disc_n", n = n).into_owned())
}

/// A file's or folder's name, to tell it by.
fn file_label(path: &Path) -> String {
    let name = if path.is_dir() {
        path.file_name()
    } else {
        path.file_stem()
    };
    name.map_or_else(
        || path.display().to_string(),
        |n| n.to_string_lossy().into_owned(),
    )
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
        // Added one by one: a file, or a Blu-ray folder, named as if in
        // the folder it's in.
        let parent = root.parent().unwrap_or(root);
        if root.is_file() {
            if let Some(ext) = crate::video_files::video_extension(root)
                && !hidden.contains(&ext)
            {
                add_file(parent, root.clone(), &mut found);
            }
        } else if bloom_disc::is_disc_root(root) {
            walk(parent, root, 0, hidden, &mut found);
        } else {
            walk(root, root, 0, hidden, &mut found);
        }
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
            override_key: override_key(dir, &parsed),
            path: dir.to_path_buf(),
            parsed,
            show_folder: None,
            added: modified(dir),
            disc_name: disc_name(dir),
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
        add_file(root, path, found);
    }
}

/// The video file at `path`, in the library folder `root`.
fn add_file(root: &Path, path: PathBuf, found: &mut Vec<FoundFile>) {
    let parsed = names::parse(&path, root);
    let show_folder = matches!(parsed, Parsed::Episode { .. })
        .then(|| show_folder(&path, root))
        .flatten();
    let added = modified(&path);
    found.push(FoundFile {
        override_key: override_key(&path, &parsed),
        path,
        parsed,
        show_folder,
        added,
        disc_name: None,
    });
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

/// `path` is a picture that can be a poster (by its type).
pub fn is_poster_image(path: &Path) -> bool {
    path.is_file()
        && path
            .extension()
            .is_some_and(|e| IMAGE_EXTENSIONS.iter().any(|x| e.eq_ignore_ascii_case(x)))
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
fn build(files: &[FoundFile], cache: Option<&InfoCache>, overrides: &Overrides) -> Library {
    let mut library = Library::default();
    // Shows by key, with their episodes as found.
    let mut shows: BTreeMap<String, (Show, Vec<(u32, Episode)>)> = BTreeMap::new();
    for file in files {
        match &file.parsed {
            Parsed::Film { title, year } => {
                let info = cache.and_then(|c| c.movie(title, *year));
                library.from_tvdb |= info.is_some();
                let poster = overrides
                    .film(&file.path)
                    .and_then(overrides::Override::poster)
                    .or_else(|| film_poster(&file.path, title))
                    .or_else(|| {
                        let url = info.as_ref()?.image.as_deref()?;
                        cache?.art(url)
                    });
                // Your title and year win over TheTVDB's.
                let mine = overrides.film(&file.path);
                let title = match mine.and_then(|o| o.title.as_ref()) {
                    Some(_) => title.clone(),
                    None => info
                        .as_ref()
                        .map_or_else(|| title.clone(), |i| i.name.clone()),
                };
                let year = match mine.and_then(|o| o.year) {
                    Some(y) => Some(y),
                    None => info.as_ref().and_then(|i| i.year).or(*year),
                };
                library.films.push(Film {
                    path: file.path.clone(),
                    title,
                    year,
                    genres: info
                        .as_ref()
                        .and_then(|i| i.genres.clone())
                        .unwrap_or_default(),
                    overview: info.and_then(|i| i.overview),
                    poster,
                    added: file.added,
                    edition: None,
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
                let key = show_key(show, *year);
                let (show_entry, episodes) = shows.entry(key.clone()).or_insert_with(|| {
                    let poster = overrides
                        .show(&file.override_key)
                        .and_then(overrides::Override::poster)
                        .or_else(|| {
                            let folder = file.show_folder.as_deref()?;
                            POSTER_NAMES.iter().find_map(|n| image_named(folder, n))
                        });
                    let show = Show {
                        key,
                        override_key: file.override_key.clone(),
                        name: show.clone(),
                        year: *year,
                        overview: None,
                        poster,
                        genres: Vec::new(),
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
            // Your name for it wins over TheTVDB's.
            let mine = overrides.show(&show.override_key);
            if mine.and_then(|o| o.title.as_ref()).is_none() {
                show.name = info.name.clone();
            }
            show.year = show.year.or(info.year);
            show.overview = info.overview.clone();
            show.genres = info.genres.clone().unwrap_or_default();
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

    label_editions(&mut library.films, files, overrides);
    let sort_name = |name: &str| crate::theaudiodb::normalise(name);
    library
        .films
        .sort_by_cached_key(|f| (sort_name(&f.title), f.year, f.path.clone()));
    library
        .shows
        .sort_by_cached_key(|s| (sort_name(&s.name), s.year));
    library
}

/// Scan `folders` on a thread of its own, leaving out the `hidden` file
/// types and `hidden_files`. The receiver gets the library
/// as soon as it's found, with what's already known; then, with `client`
/// (downloading information is on), again as TheTVDB fills in what isn't.
/// Dropping the receiver stops it.
pub fn start(
    folders: Vec<PathBuf>,
    hidden: Vec<String>,
    hidden_files: Vec<PathBuf>,
    client: Option<Client>,
    overrides: Overrides,
) -> async_channel::Receiver<Arc<Library>> {
    let (tx, rx) = async_channel::bounded(1);
    let spawned = std::thread::Builder::new()
        .name("video-library".into())
        .spawn(move || {
            let mut files = scan(&folders, &hidden);
            files.retain(|f| !hidden_files.contains(&f.path));
            let pins = apply_overrides(&mut files, &overrides);
            let mut cache = InfoCache::open();
            if let Some(cache) = cache.as_mut() {
                cache.set_pins(&pins);
            }
            if tx
                .send_blocking(Arc::new(build(&files, cache.as_ref(), &overrides)))
                .is_err()
            {
                return;
            }
            if let (Some(client), Some(cache)) = (client, cache.as_mut()) {
                fill_in(&files, cache, &client, &tx, &overrides);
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
    overrides: &Overrides,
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
        tx.send_blocking(Arc::new(build(files, Some(cache), overrides)))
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
        let library = build(&files, None, &Overrides::default());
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

    #[test]
    fn files_and_discs_added_one_by_one_are_found() {
        let dir = std::env::temp_dir().join(format!("bloom-added-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("Downloads")).unwrap();
        std::fs::create_dir_all(dir.join("Heat (1995)/BDMV")).unwrap();
        std::fs::write(dir.join("Heat (1995)/BDMV/index.bdmv"), b"").unwrap();
        std::fs::write(dir.join("Downloads/Ronin (1998).mkv"), b"").unwrap();
        std::fs::write(dir.join("Downloads/Other.mkv"), b"").unwrap();
        let found = scan(
            &[
                dir.join("Downloads/Ronin (1998).mkv"),
                dir.join("Heat (1995)"),
            ],
            &[],
        );
        let paths: Vec<&Path> = found.iter().map(|f| f.path.as_path()).collect();
        assert_eq!(
            paths,
            [
                dir.join("Downloads/Ronin (1998).mkv").as_path(),
                dir.join("Heat (1995)").as_path()
            ],
            "only what was added, not the rest of its folder"
        );
        let names: Vec<_> = found
            .iter()
            .map(|f| match &f.parsed {
                Parsed::Film { title, year } => (title.clone(), *year),
                other => panic!("not a film: {other:?}"),
            })
            .collect();
        assert_eq!(
            names,
            [
                ("Ronin".to_string(), Some(1998)),
                ("Heat".to_string(), Some(1995))
            ]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn same_titles_are_told_apart() {
        let dir = std::env::temp_dir().join(format!("bloom-videos-same-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let disc = |name: &str, title: Option<&str>| {
            let meta = dir.join("SET").join(name).join("BDMV/META/DL");
            std::fs::create_dir_all(&meta).unwrap();
            std::fs::write(
                meta.parent().unwrap().parent().unwrap().join("index.bdmv"),
                b"",
            )
            .unwrap();
            if let Some(t) = title {
                let xml = format!(
                    "<disclib><di:discinfo><di:title><di:name>{t}</di:name></di:title>\
                     <di:name>Blu-ray</di:name></di:discinfo></disclib>"
                );
                std::fs::write(meta.join("bdmt_eng.xml"), xml).unwrap();
            }
        };
        disc("INTERSTELLAR_DISC_1_HDCLUB", Some("Interstellar"));
        disc(
            "INTERSTELLAR_DISC_2_BONUS_HDCLUB",
            Some("Interstellar Bonus Disc"),
        );
        disc("ALIEN_DISC_1", None);
        disc("ALIEN_DISC_2", None);
        for f in ["Heat (1995).mkv", "Heat (1995) Remastered.mkv"] {
            std::fs::write(dir.join(f), b"").unwrap();
        }
        let files = scan(std::slice::from_ref(&dir), &[]);
        let library = build(&files, None, &Overrides::default());
        let films: Vec<_> = library
            .films
            .iter()
            .map(|f| (f.title.as_str(), f.edition.as_deref()))
            .collect();
        assert_eq!(
            films,
            [
                ("ALIEN", Some("Disc 1")),
                ("ALIEN", Some("Disc 2")),
                ("Heat", Some("Heat (1995) Remastered")),
                ("Heat", Some("Heat (1995)")),
                ("INTERSTELLAR", Some("Disc 1")),
                ("INTERSTELLAR", Some("Bonus Disc")),
            ]
        );
        assert_eq!(
            library
                .title_of(&dir.join("SET/INTERSTELLAR_DISC_2_BONUS_HDCLUB"))
                .as_deref(),
            Some("INTERSTELLAR · Bonus Disc")
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn your_corrections_win() {
        let dir = std::env::temp_dir().join(format!("bloom-videos-mine-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("Buffy")).unwrap();
        for f in [
            "Brasil.1985.mkv",
            "Buffy/Buffy S01E01.mkv",
            "Buffy/Buffy S01E02.mkv",
        ] {
            std::fs::write(dir.join(f), b"").unwrap();
        }
        let mut files = scan(std::slice::from_ref(&dir), &[]);
        let mut overrides = Overrides::default();
        overrides.set_film(
            &dir.join("Brasil.1985.mkv"),
            overrides::Override {
                title: Some("Brazil".into()),
                edition: Some("Director's Cut".into()),
                tvdb_id: Some(42),
                ..Default::default()
            },
        );
        overrides.set_show(
            "buffy",
            overrides::Override {
                title: Some("Buffy the Vampire Slayer".into()),
                year: Some(1997),
                tvdb_id: Some(70327),
                ..Default::default()
            },
        );
        let pins = apply_overrides(&mut files, &overrides);
        assert_eq!(
            pins,
            [
                Pin {
                    kind: Kind::Movie,
                    name: "Brazil".into(),
                    year: Some(1985),
                    id: 42
                },
                Pin {
                    kind: Kind::Series,
                    name: "Buffy the Vampire Slayer".into(),
                    year: Some(1997),
                    id: 70327
                },
            ],
            "pinned under the corrected names, each show once"
        );
        let library = build(&files, None, &overrides);
        let film = &library.films[0];
        assert_eq!(
            (film.title.as_str(), film.year, film.edition.as_deref()),
            ("Brazil", Some(1985), Some("Director's Cut"))
        );
        let show = &library.shows[0];
        assert_eq!(
            (show.name.as_str(), show.year, show.override_key.as_str()),
            ("Buffy the Vampire Slayer", Some(1997), "buffy"),
            "still kept under the name its files give"
        );
        assert_eq!(show.episode_count(), 2);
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
        let updates = start(
            vec![dir.clone()],
            Vec::new(),
            Vec::new(),
            Some(Client::new(key)),
            Overrides::default(),
        );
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
