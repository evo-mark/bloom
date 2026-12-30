//! Audio CDs: what's on one (from its table of contents, and from
//! MusicBrainz by its disc ID, with the cover from the Cover Art Archive),
//! and importing it to the music library (as FLAC or MP3).
//!
//! MusicBrainz's answer and the cover are kept at
//! `$XDG_CACHE_HOME/bloom/cds/`, so a disc put in again isn't looked up
//! again. Only the disc ID and its table of contents are sent.

use std::ops::Range;
use std::path::{Path, PathBuf};
use std::time::Duration;

use bloom_media::accuraterip::{self, Pressing};
use bloom_media::cd::{CdTrack, Rip, Toc};
use serde_json::Value;

use crate::config::CdSilentTracks;

const MUSICBRAINZ: &str = "https://musicbrainz.org/ws/2/discid";
const MUSICBRAINZ_RELEASE: &str = "https://musicbrainz.org/ws/2/release";
const COVER_ART: &str = "https://coverartarchive.org/release";
/// Covers bigger than this aren't downloaded.
const MAX_COVER: u64 = 16 << 20;

/// A disc in a drive, and what's known about it.
#[derive(Debug, Clone)]
pub struct AudioCd {
    pub device: PathBuf,
    pub disc_id: String,
    pub toc: Toc,
    pub tracks: Vec<CdTrack>,
    /// What MusicBrainz knows about it, once it's been asked.
    pub release: Option<Release>,
    pub cover: Option<PathBuf>,
    /// Still asking MusicBrainz.
    pub looking_up: bool,
    /// MusicBrainz couldn't be asked (busy, or offline).
    pub lookup_failed: bool,
    /// How each track's import checked out against AccurateRip, once it's
    /// been imported (by index).
    pub checks: Vec<Option<TrackCheck>>,
}

/// How an imported track compares with other people's rips (AccurateRip).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrackCheck {
    /// The same as this many others'.
    Accurate(u32),
    /// Different from every rip AccurateRip knows of (read badly, or a
    /// pressing it hasn't seen).
    Mismatch,
    /// Nothing to check it against (AccurateRip doesn't know the disc, or
    /// couldn't be reached).
    Unchecked,
}

/// Why MusicBrainz couldn't be asked.
#[derive(Debug)]
pub enum LookupError {
    /// It's busy: ask again after this long.
    Busy(Duration),
    /// It couldn't be reached, or answered with an error.
    Failed(String),
}

impl std::fmt::Display for LookupError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Busy(after) => write!(f, "MusicBrainz is busy (try again in {after:?})"),
            Self::Failed(e) => f.write_str(e),
        }
    }
}

/// A release (album) on MusicBrainz, as far as this disc goes.
#[derive(Debug, Clone, PartialEq)]
pub struct Release {
    /// Its MusicBrainz ID (`None`: it's from GnuDB).
    pub id: Option<String>,
    pub title: String,
    pub artist: String,
    pub artist_id: Option<String>,
    pub date: Option<String>,
    pub release_group: Option<String>,
    /// Which of its discs this is, and how many it has.
    pub disc: u32,
    pub discs: u32,
    /// This disc's tracks, in order.
    pub tracks: Vec<ReleaseTrack>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ReleaseTrack {
    pub title: String,
    pub artist: String,
    pub artist_id: Option<String>,
    pub recording_id: Option<String>,
    pub track_id: Option<String>,
}

impl AudioCd {
    /// Read the disc in `device` (quick: its table of contents only).
    pub fn read(device: &Path) -> Result<Self, String> {
        let toc = bloom_media::cd::read_toc(device)?;
        let tracks = toc.audio_tracks();
        if tracks.is_empty() {
            return Err("no audio tracks".into());
        }
        Ok(Self {
            device: device.to_path_buf(),
            disc_id: toc.musicbrainz_id(),
            toc,
            tracks,
            release: None,
            cover: None,
            looking_up: true,
            lookup_failed: false,
            checks: Vec::new(),
        })
    }

    /// Track `i`'s title, if MusicBrainz knows it.
    pub fn title(&self, i: usize) -> Option<&str> {
        let track = self.release.as_ref()?.tracks.get(i)?;
        Some(track.title.as_str()).filter(|t| !t.is_empty())
    }

    /// Track `i`'s artist, if it's not the album's.
    pub fn guest_artist(&self, i: usize) -> Option<&str> {
        let release = self.release.as_ref()?;
        let track = release.tracks.get(i)?;
        (!track.artist.is_empty() && track.artist != release.artist).then_some(&track.artist)
    }

    /// The whole disc's length.
    pub fn duration(&self) -> Duration {
        self.tracks.iter().map(CdTrack::duration).sum()
    }

    /// The year it came out, if known.
    pub fn year(&self) -> Option<&str> {
        let date = self.release.as_ref()?.date.as_deref()?;
        date.get(..4)
            .filter(|y| y.chars().all(|c| c.is_ascii_digit()))
    }
}

fn cache_dir() -> Option<PathBuf> {
    crate::config::project_dirs().map(|d| d.cache_dir().join("cds"))
}

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(20)))
        .http_status_as_error(false)
        .build()
        .new_agent()
}

fn user_agent() -> String {
    format!("Bloom/{}", env!("CARGO_PKG_VERSION"))
}

/// AccurateRip's checksums for the disc (none if it doesn't know it).
/// Asked afresh each time: it learns from every rip. Slow: not on the UI
/// thread.
pub fn accuraterip(toc: &Toc) -> Result<Vec<Pressing>, String> {
    let mut resp = agent()
        .get(accuraterip::url(toc))
        .header("User-Agent", user_agent())
        .call()
        .map_err(|e| format!("AccurateRip: {e}"))?;
    match resp.status().as_u16() {
        200 => {
            let record = resp
                .body_mut()
                .with_config()
                .limit(1 << 20)
                .read_to_vec()
                .map_err(|e| format!("AccurateRip: {e}"))?;
            Ok(accuraterip::parse(&record, toc))
        }
        404 => Ok(Vec::new()),
        s => Err(format!("AccurateRip answered HTTP {s}")),
    }
}

/// What MusicBrainz knows about the disc with `disc_id` (`None`: nothing),
/// asked once and then kept. Slow: not on the UI thread.
pub fn look_up(disc_id: &str, toc: &Toc) -> Result<Option<Release>, LookupError> {
    let kept = cache_dir().map(|d| d.join(format!("{disc_id}.json")));
    if let Some(text) = kept.as_ref().and_then(|p| std::fs::read_to_string(p).ok())
        && let Ok(answer) = serde_json::from_str::<Value>(&text)
    {
        return Ok(release(&answer, disc_id, toc.audio_tracks().len()));
    }
    let text = ask(disc_id, toc)?;
    let answer: Value =
        serde_json::from_str(&text).map_err(|e| LookupError::Failed(e.to_string()))?;
    if let Some(path) = &kept {
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(path, &text);
    }
    Ok(release(&answer, disc_id, toc.audio_tracks().len()))
}

/// MusicBrainz's answer about the disc (`{}` if it doesn't know it).
fn ask(disc_id: &str, toc: &Toc) -> Result<String, LookupError> {
    let resp = agent()
        .get(format!("{MUSICBRAINZ}/{disc_id}"))
        .header("User-Agent", user_agent())
        .header("Accept", "application/json")
        .query("inc", "artist-credits recordings release-groups")
        // A disc MusicBrainz hasn't seen is matched by its tracks' lengths.
        .query("toc", toc_query(toc))
        .query("cdstubs", "no")
        .query("fmt", "json")
        .call()
        .map_err(|e| LookupError::Failed(e.to_string()))?;
    answer_text(resp)
}

/// A MusicBrainz release by its ID (`{}` if it doesn't know it).
fn ask_release(release_id: &str) -> Result<String, LookupError> {
    let resp = agent()
        .get(format!("{MUSICBRAINZ_RELEASE}/{release_id}"))
        .header("User-Agent", user_agent())
        .header("Accept", "application/json")
        .query("inc", "artist-credits recordings release-groups discids")
        .query("fmt", "json")
        .call()
        .map_err(|e| LookupError::Failed(e.to_string()))?;
    answer_text(resp)
}

/// What MusicBrainz answered: its text, `{}` for not known.
fn answer_text(mut resp: ureq::http::Response<ureq::Body>) -> Result<String, LookupError> {
    let text = match resp.status().as_u16() {
        200 => resp
            .body_mut()
            .read_to_string()
            .map_err(|e| LookupError::Failed(e.to_string()))?,
        // Not known: remember that too.
        404 => "{}".to_string(),
        // Busy (it often is, for a moment), or asked too often.
        429 | 503 => {
            let after = resp
                .headers()
                .get("Retry-After")
                .and_then(|v| v.to_str().ok())
                .and_then(|v| v.trim().parse::<u64>().ok())
                .unwrap_or(1)
                .clamp(1, 30);
            return Err(LookupError::Busy(Duration::from_secs(after)));
        }
        s => return Err(LookupError::Failed(format!("MusicBrainz answered {s}"))),
    };
    Ok(text)
}

/// The table of contents as MusicBrainz takes it: first and last track,
/// the lead-out, then each track's start (all counting the two-second
/// pregap).
fn toc_query(toc: &Toc) -> String {
    let tracks = toc.audio_tracks();
    let (Some(first), Some(last)) = (tracks.first(), tracks.last()) else {
        return String::new();
    };
    let lead_out = last.start + last.sectors + 150;
    let mut parts = vec![
        first.number.to_string(),
        last.number.to_string(),
        lead_out.to_string(),
    ];
    parts.extend(tracks.iter().map(|t| (t.start + 150).to_string()));
    parts.join(" ")
}

/// The release in `answer` (a disc ID lookup) for this disc: one with a
/// disc of this ID, else one with a disc of as many tracks.
fn release(answer: &Value, disc_id: &str, track_count: usize) -> Option<Release> {
    let releases = answer.get("releases")?.as_array()?;
    let has_disc = |medium: &Value| {
        medium["discs"]
            .as_array()
            .is_some_and(|discs| discs.iter().any(|d| d["id"] == disc_id))
    };
    let fits = |medium: &Value| medium["tracks"].as_array().map(Vec::len) == Some(track_count);
    let (release, medium) = releases
        .iter()
        .find_map(|r| Some((r, r["media"].as_array()?.iter().find(|m| has_disc(m))?)))
        .or_else(|| {
            releases
                .iter()
                .find_map(|r| Some((r, r["media"].as_array()?.iter().find(|m| fits(m))?)))
        })?;
    let text = |v: &Value| v.as_str().map(str::to_string);
    let tracks = medium["tracks"]
        .as_array()?
        .iter()
        .map(|t| ReleaseTrack {
            title: text(&t["title"]).unwrap_or_default(),
            artist: credit(&t["artist-credit"]).unwrap_or_default(),
            artist_id: first_artist_id(&t["artist-credit"]),
            recording_id: text(&t["recording"]["id"]),
            track_id: text(&t["id"]),
        })
        .collect();
    Some(Release {
        id: Some(text(&release["id"])?),
        title: text(&release["title"]).unwrap_or_default(),
        artist: credit(&release["artist-credit"]).unwrap_or_default(),
        artist_id: first_artist_id(&release["artist-credit"]),
        date: text(&release["date"]).filter(|d| !d.is_empty()),
        release_group: text(&release["release-group"]["id"]),
        disc: medium["position"].as_u64().unwrap_or(1) as u32,
        discs: release["media"].as_array().map_or(1, Vec::len) as u32,
        tracks,
    })
}

/// "A feat. B": each credited name and what joins it to the next.
fn credit(credits: &Value) -> Option<String> {
    let credits = credits.as_array()?;
    let joined: String = credits
        .iter()
        .map(|c| {
            format!(
                "{}{}",
                c["name"].as_str().unwrap_or_default(),
                c["joinphrase"].as_str().unwrap_or_default()
            )
        })
        .collect();
    Some(joined).filter(|j| !j.is_empty())
}

fn first_artist_id(credits: &Value) -> Option<String> {
    credits.as_array()?.first()?["artist"]["id"]
        .as_str()
        .map(str::to_string)
}

/// What GnuDB knows about the disc (`None`: nothing), for when MusicBrainz
/// doesn't know it or can't be reached; asked once and then kept (by its
/// MusicBrainz disc ID). Where the entry names the MusicBrainz release it
/// matches, that release instead: its artists, dates and IDs, and the Cover
/// Art Archive's cover. Slow: not on the UI thread.
pub fn look_up_gnudb(disc_id: &str, toc: &Toc) -> Result<Option<Release>, String> {
    let tracks = toc.audio_tracks().len();
    let entry = gnudb_entry(disc_id).map_or_else(
        || {
            let entry = crate::gnudb::fetch(toc)?;
            if let Some(path) = gnudb_path(disc_id) {
                if let Some(dir) = path.parent() {
                    let _ = std::fs::create_dir_all(dir);
                }
                let _ = std::fs::write(path, &entry);
            }
            Ok::<_, String>(entry)
        },
        Ok,
    )?;
    let from_gnudb = crate::gnudb::release(&entry, tracks);
    if from_gnudb.is_some()
        && let Some(id) = crate::gnudb::musicbrainz_release(&entry)
    {
        match release_by_id(&id, disc_id, tracks) {
            Ok(Some(release)) => {
                tracing::info!(release = %id, "GnuDB names the MusicBrainz release: using it");
                return Ok(Some(release));
            }
            Ok(None) => {
                tracing::debug!(release = %id, "the MusicBrainz release GnuDB names doesn't fit the disc")
            }
            Err(e) => {
                tracing::debug!(release = %id, error = %e, "couldn't get the MusicBrainz release GnuDB names")
            }
        }
    }
    Ok(from_gnudb)
}

/// Where GnuDB's entry for a disc is kept.
fn gnudb_path(disc_id: &str) -> Option<PathBuf> {
    cache_dir().map(|d| d.join(format!("{disc_id}.gnudb")))
}

/// GnuDB's entry for a disc, if it's been asked for.
fn gnudb_entry(disc_id: &str) -> Option<String> {
    std::fs::read_to_string(gnudb_path(disc_id)?).ok()
}

/// A MusicBrainz release by its ID, as far as this disc goes (the disc
/// with its ID, else one with as many tracks; `None` if neither): asked
/// once and then kept. Waits once if MusicBrainz is busy, as it often is
/// just after the disc's own lookup.
fn release_by_id(
    release_id: &str,
    disc_id: &str,
    track_count: usize,
) -> Result<Option<Release>, LookupError> {
    let kept = cache_dir().map(|d| d.join(format!("release-{release_id}.json")));
    let text = match kept.as_ref().and_then(|p| std::fs::read_to_string(p).ok()) {
        Some(text) => text,
        None => {
            let text = match ask_release(release_id) {
                Err(LookupError::Busy(after)) => {
                    std::thread::sleep(after);
                    ask_release(release_id)?
                }
                result => result?,
            };
            if let Some(path) = &kept {
                if let Some(dir) = path.parent() {
                    let _ = std::fs::create_dir_all(dir);
                }
                let _ = std::fs::write(path, &text);
            }
            text
        }
    };
    let answer: Value =
        serde_json::from_str(&text).map_err(|e| LookupError::Failed(e.to_string()))?;
    if answer.get("id").is_none() {
        return Ok(None); // not known
    }
    // As a disc ID lookup answers, to choose the disc the same way.
    let answer = serde_json::json!({ "releases": [answer] });
    Ok(release(&answer, disc_id, track_count))
}

/// The disc's front cover (kept once downloaded): the Cover Art Archive's
/// for a MusicBrainz release, else (if `theaudiodb`: Download missing
/// artwork is on) TheAudioDB's for the album by name. Slow: not on the UI
/// thread.
pub fn cover(disc_id: &str, release: &Release, theaudiodb: bool) -> Option<PathBuf> {
    if let Some(id) = &release.id
        && let Some(path) = cover_art_archive(id)
    {
        return Some(path);
    }
    let path = cache_dir()?.join(format!("{disc_id}.jpg"));
    if path.is_file() {
        return Some(path);
    }
    // The cover GnuDB's entry links to (on the Cover Art Archive).
    if let Some(url) = gnudb_entry(disc_id).and_then(|e| crate::gnudb::cover_url(&e))
        && let Some(path) = download_cover(&url, &path)
    {
        return Some(path);
    }
    if !theaudiodb {
        return None;
    }
    let client = crate::theaudiodb::Client::new();
    let album = client
        .find_album(&release.artist, &release.title)
        .inspect_err(|e| tracing::debug!(error = %e, "no CD cover from TheAudioDB"))
        .ok()??;
    let bytes = client.download(album.cover()?).ok()?;
    keep(&path, &bytes)
}

/// A MusicBrainz release's front cover, from the Cover Art Archive.
fn cover_art_archive(release_id: &str) -> Option<PathBuf> {
    let path = cache_dir()?.join(format!("{release_id}.jpg"));
    if path.is_file() {
        return Some(path);
    }
    download_cover(&format!("{COVER_ART}/{release_id}/front-500"), &path)
}

/// Download a cover from `url` and keep it at `path`.
fn download_cover(url: &str, path: &Path) -> Option<PathBuf> {
    let mut resp = agent()
        .get(url)
        .header("User-Agent", user_agent())
        .call()
        .inspect_err(|e| tracing::debug!(error = %e, "no CD cover"))
        .ok()?;
    if resp.status().as_u16() != 200 {
        return None;
    }
    let bytes = resp
        .body_mut()
        .with_config()
        .limit(MAX_COVER)
        .read_to_vec()
        .ok()?;
    keep(path, &bytes)
}

/// Keep a downloaded picture at `path`: written beside it and moved in, so
/// half a picture is never kept.
fn keep(path: &Path, bytes: &[u8]) -> Option<PathBuf> {
    std::fs::create_dir_all(path.parent()?).ok()?;
    let part = path.with_extension("part");
    std::fs::write(&part, bytes).ok()?;
    std::fs::rename(&part, path).ok()?;
    Some(path.to_path_buf())
}

/// Importing a disc: each track's file and tags.
#[derive(Debug, Clone)]
pub struct Import {
    pub rips: Vec<Rip>,
    pub tags: Vec<Tags>,
    /// The album's folder.
    pub folder: PathBuf,
    pub cover: Option<PathBuf>,
}

/// What's written in an imported track's tags.
#[derive(Debug, Clone, Default)]
pub struct Tags {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub album_artist: String,
    pub track: u32,
    pub tracks: u32,
    pub disc: u32,
    pub discs: u32,
    pub date: Option<String>,
    pub disc_id: String,
    pub release_id: Option<String>,
    pub release_group_id: Option<String>,
    pub artist_id: Option<String>,
    pub album_artist_id: Option<String>,
    pub recording_id: Option<String>,
    pub track_id: Option<String>,
}

impl Import {
    /// Importing `cd` into the library folder `root`: to
    /// `root/Artist/Album/01 Title.flac` (the album's discs told apart by
    /// their number, "2-01 Title.flac"; `extension` the format's).
    /// `unknown`: names for what's not known (artist, album, track `n`).
    pub fn plan(
        cd: &AudioCd,
        root: &Path,
        extension: &str,
        unknown_artist: &str,
        unknown_album: &str,
        track_name: impl Fn(u8) -> String,
    ) -> Self {
        let release = cd.release.as_ref();
        let artist = release
            .map(|r| r.artist.clone())
            .filter(|a| !a.is_empty())
            .unwrap_or_else(|| unknown_artist.to_string());
        let album = release
            .map(|r| r.title.clone())
            .filter(|a| !a.is_empty())
            .unwrap_or_else(|| unknown_album.to_string());
        let (disc, discs) = release.map_or((1, 1), |r| (r.disc, r.discs.max(1)));
        let folder = root.join(file_name(&artist)).join(file_name(&album));
        let count = cd.tracks.len() as u32;
        let (rips, tags) = cd
            .tracks
            .iter()
            .enumerate()
            .map(|(i, track)| {
                let known = release.and_then(|r| r.tracks.get(i));
                let title = cd
                    .title(i)
                    .map(str::to_string)
                    .unwrap_or_else(|| track_name(track.number));
                let n = i as u32 + 1;
                let name = track_file(disc, discs, n, &title, extension);
                let tags = Tags {
                    artist: known
                        .map(|k| k.artist.clone())
                        .filter(|a| !a.is_empty())
                        .unwrap_or_else(|| artist.clone()),
                    title,
                    album: album.clone(),
                    album_artist: artist.clone(),
                    track: n,
                    tracks: count,
                    disc,
                    discs,
                    date: release.and_then(|r| r.date.clone()),
                    disc_id: cd.disc_id.clone(),
                    release_id: release.and_then(|r| r.id.clone()),
                    release_group_id: release.and_then(|r| r.release_group.clone()),
                    artist_id: known.and_then(|k| k.artist_id.clone()),
                    album_artist_id: release.and_then(|r| r.artist_id.clone()),
                    recording_id: known.and_then(|k| k.recording_id.clone()),
                    track_id: known.and_then(|k| k.track_id.clone()),
                };
                let rip = Rip {
                    track: *track,
                    out: folder.join(name),
                    first: i == 0,
                    last: i + 1 == cd.tracks.len(),
                };
                (rip, tags)
            })
            .unzip();
        Self {
            rips,
            tags,
            folder,
            cover: cd.cover.clone(),
        }
    }

    /// Rip tracks `run` (indexes, one after another) as one file, track
    /// `run.start`'s: the run of silent tracks before a hidden one. It
    /// takes `title` unless it has one from MusicBrainz, and no
    /// MusicBrainz track or recording, as it's several.
    pub fn combine(&mut self, run: Range<usize>, title: &str) {
        let (first, last) = (run.start, run.end.saturating_sub(1));
        if last <= first || last >= self.rips.len() {
            return;
        }
        let end = self.rips[last].track.start + self.rips[last].track.sectors;
        let last_on_disc = self.rips[last].last;
        let tags = &mut self.tags[first];
        if tags.track_id.is_none() {
            tags.title = title.to_string();
        }
        tags.track_id = None;
        tags.recording_id = None;
        let rip = &mut self.rips[first];
        rip.track.sectors = end - rip.track.start;
        rip.last = last_on_disc;
        self.rename(first);
    }

    /// Number the tracks as the disc's `pieces` (see [`pieces`], over every
    /// track): each run's first track takes its place among them, and
    /// they're the album's track count. The rest keep their numbers.
    pub fn renumber(&mut self, pieces: &[Range<usize>]) {
        let total = pieces.len() as u32;
        for (n, run) in pieces.iter().enumerate() {
            let Some(tags) = self.tags.get_mut(run.start) else {
                continue;
            };
            tags.track = n as u32 + 1;
            tags.tracks = total;
            self.rename(run.start);
        }
    }

    /// Name track `i`'s file for its number and title.
    fn rename(&mut self, i: usize) {
        let (Some(rip), Some(tags)) = (self.rips.get_mut(i), self.tags.get(i)) else {
            return;
        };
        let extension = rip
            .out
            .extension()
            .map(|e| e.to_string_lossy().into_owned())
            .unwrap_or_default();
        let name = track_file(tags.disc, tags.discs, tags.track, &tags.title, &extension);
        rip.out.set_file_name(name);
    }

    /// Write track `i`'s tags (and the cover) into its file, once it's
    /// ripped.
    pub fn tag(&self, i: usize) -> Result<(), String> {
        let (Some(rip), Some(tags)) = (self.rips.get(i), self.tags.get(i)) else {
            return Ok(());
        };
        let cover = self.cover.as_ref().and_then(|c| std::fs::read(c).ok());
        crate::tags::write_cd_tags(&rip.out, tags, cover)
    }

    /// Put the cover beside the files (as `cover.jpg`), for players that
    /// look there.
    pub fn place_cover(&self) {
        let Some(cover) = &self.cover else { return };
        let to = self.folder.join("cover.jpg");
        if !to.exists()
            && let Err(e) = std::fs::copy(cover, &to)
        {
            tracing::warn!(error = %e, "can't put the cover beside the imported files");
        }
    }
}

/// Track `n`'s file name: "01 Title.flac", or "2-01 Title.flac" when the
/// album has more than one disc.
fn track_file(disc: u32, discs: u32, n: u32, title: &str, extension: &str) -> String {
    if discs > 1 {
        format!("{disc}-{n:02} {}.{extension}", file_name(title))
    } else {
        format!("{n:02} {}.{extension}", file_name(title))
    }
}

/// What's ripped of `tracks` (indexes, in order; `silent[i]` whether track
/// `i` is silent all through), as runs of tracks each ripped to one file:
/// silent tracks left out, each run of them combined, or kept. If every
/// track's silent, they're kept: they were asked for.
pub fn pieces(tracks: &[usize], silent: &[bool], mode: CdSilentTracks) -> Vec<Range<usize>> {
    let is_silent = |i: usize| silent.get(i).copied().unwrap_or(false);
    let single = |&i: &usize| i..i + 1;
    match mode {
        _ if tracks.iter().all(|&i| is_silent(i)) => tracks.iter().map(single).collect(),
        CdSilentTracks::Keep => tracks.iter().map(single).collect(),
        CdSilentTracks::Remove => tracks
            .iter()
            .filter(|&&i| !is_silent(i))
            .map(single)
            .collect(),
        CdSilentTracks::Combine => {
            let mut pieces: Vec<Range<usize>> = Vec::new();
            for &i in tracks {
                match pieces.last_mut() {
                    Some(run) if run.end == i && is_silent(run.start) && is_silent(i) => {
                        run.end = i + 1;
                    }
                    _ => pieces.push(i..i + 1),
                }
            }
            pieces
        }
    }
}

/// `name` as a file or folder name: no slashes or control characters, no
/// leading dots or trailing spaces and dots, and not too long.
fn file_name(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| if c == '/' || c.is_control() { '_' } else { c })
        .collect();
    let trimmed = cleaned
        .trim()
        .trim_start_matches('.')
        .trim_end_matches(['.', ' ']);
    let mut short: String = trimmed.chars().take(120).collect();
    if short.is_empty() {
        short.push('_');
    }
    short
}

#[cfg(test)]
mod tests {
    use super::*;
    use bloom_media::cd::TocEntry;

    fn toc() -> Toc {
        Toc {
            tracks: vec![
                TocEntry {
                    number: 1,
                    start: 0,
                    audio: true,
                },
                TocEntry {
                    number: 2,
                    start: 14_490,
                    audio: true,
                },
            ],
            lead_out: 29_822,
        }
    }

    fn answer() -> Value {
        serde_json::json!({
            "releases": [
                {
                    "id": "other",
                    "title": "Wrong",
                    "media": [{"position": 1, "discs": [{"id": "x"}], "tracks": [{"title": "a"}]}]
                },
                {
                    "id": "rel",
                    "title": "Album / Live",
                    "date": "1999-05-01",
                    "artist-credit": [
                        {"name": "A", "joinphrase": " & ", "artist": {"id": "a1"}},
                        {"name": "B", "joinphrase": "", "artist": {"id": "b1"}}
                    ],
                    "release-group": {"id": "rg"},
                    "media": [
                        {"position": 1, "discs": [], "tracks": []},
                        {
                            "position": 2,
                            "discs": [{"id": "DISC"}],
                            "tracks": [
                                {"id": "t1", "title": "One", "recording": {"id": "r1"},
                                 "artist-credit": [{"name": "A & B", "artist": {"id": "a1"}}]},
                                {"id": "t2", "title": "Two", "recording": {"id": "r2"},
                                 "artist-credit": [{"name": "C", "artist": {"id": "c1"}}]}
                            ]
                        }
                    ]
                }
            ]
        })
    }

    #[test]
    fn finds_the_release_with_this_disc() {
        let release = release(&answer(), "DISC", 2).unwrap();
        assert_eq!(release.id.as_deref(), Some("rel"));
        assert_eq!(release.artist, "A & B");
        assert_eq!((release.disc, release.discs), (2, 2));
        assert_eq!(release.tracks[1].title, "Two");
        assert_eq!(release.tracks[1].recording_id.as_deref(), Some("r2"));
        assert!(super::release(&serde_json::json!({}), "DISC", 2).is_none());
    }

    #[test]
    fn plans_files_and_tags() {
        let toc = toc();
        let mut cd = AudioCd {
            device: "/dev/sr0".into(),
            disc_id: "DISC".into(),
            tracks: toc.audio_tracks(),
            toc: toc.clone(),
            release: release(&answer(), "DISC", 2),
            cover: None,
            looking_up: false,
            lookup_failed: false,
            checks: Vec::new(),
        };
        let plan = Import::plan(&cd, Path::new("/music"), "flac", "?", "?", |n| {
            format!("Track {n}")
        });
        assert_eq!(plan.folder, PathBuf::from("/music/A & B/Album _ Live"));
        assert_eq!(
            plan.rips[1].out,
            PathBuf::from("/music/A & B/Album _ Live/2-02 Two.flac")
        );
        assert_eq!(plan.tags[1].artist, "C");
        assert_eq!(plan.tags[1].album_artist, "A & B");
        assert_eq!(cd.guest_artist(1), Some("C"));
        assert_eq!(cd.year(), Some("1999"));
        cd.release = None;
        let plan = Import::plan(&cd, Path::new("/music"), "mp3", "Unknown", "CD", |n| {
            format!("Track {n}")
        });
        assert_eq!(
            plan.rips[0].out,
            PathBuf::from("/music/Unknown/CD/01 Track 1.mp3")
        );
    }

    #[test]
    fn asks_by_table_of_contents() {
        assert_eq!(toc_query(&toc()), "1 2 29972 150 14640");
    }

    /// Asks MusicBrainz about the CD in /dev/sr0 (nothing's kept):
    /// `cargo test -p bloom musicbrainz_live -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn musicbrainz_live() {
        let cd = AudioCd::read(Path::new("/dev/sr0")).unwrap();
        let text = ask(&cd.disc_id, &cd.toc).unwrap();
        let release = release(
            &serde_json::from_str(&text).unwrap(),
            &cd.disc_id,
            cd.tracks.len(),
        );
        println!("{} → {release:#?}", cd.disc_id);
    }

    /// Checks the CD in /dev/sr0 against AccurateRip: finds the drive's
    /// offset, then rips its second track (to `BLOOM_TEST_OUT`) and
    /// compares. `BLOOM_TEST_OUT=/tmp/t2.flac cargo test -p bloom
    /// accuraterip_live -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn accuraterip_live() {
        use std::sync::atomic::AtomicBool;
        let out = PathBuf::from(std::env::var("BLOOM_TEST_OUT").expect("BLOOM_TEST_OUT"));
        let device = Path::new("/dev/sr0");
        let cd = AudioCd::read(device).unwrap();
        println!("{}", accuraterip::url(&cd.toc));
        let pressings = accuraterip(&cd.toc).unwrap();
        println!("{} pressings", pressings.len());
        let cancel = AtomicBool::new(false);
        let started = std::time::Instant::now();
        let offset = bloom_media::cd::find_drive_offset(device, &cd.toc, &pressings, &cancel)
            .unwrap()
            .expect("an offset");
        println!("offset {offset} in {:?}", started.elapsed());
        let rip = Rip {
            track: cd.tracks[1],
            out,
            first: false,
            last: false,
        };
        let mut found = None;
        bloom_media::cd::rip(
            device,
            bloom_media::cd::RipOptions {
                secure: false,
                offset,
                format: bloom_media::cd::AudioFormat::Flac,
            },
            &[rip],
            &mut |_, _| {},
            &mut |_, sums| found = Some(sums),
            &cancel,
        )
        .unwrap();
        let sums = found.unwrap();
        let confidence = accuraterip::confidence(&pressings, 1, sums);
        println!("{sums:x?} → {confidence:?} in {:?}", started.elapsed());
        assert!(confidence.is_some());
    }

    #[test]
    fn leaves_out_or_combines_silent_tracks() {
        // Two songs, three silent tracks, then a hidden one.
        let silent = [false, false, true, true, true, false];
        let all: Vec<usize> = (0..6).collect();
        assert_eq!(
            pieces(&all, &silent, CdSilentTracks::Remove),
            [0..1, 1..2, 5..6]
        );
        assert_eq!(
            pieces(&all, &silent, CdSilentTracks::Combine),
            [0..1, 1..2, 2..5, 5..6]
        );
        assert_eq!(pieces(&all, &silent, CdSilentTracks::Keep).len(), 6);
        // Tracks not chosen break a run; silence alone is kept.
        assert_eq!(
            pieces(&[2, 4], &silent, CdSilentTracks::Combine),
            [2..3, 4..5]
        );
        let alone = pieces(&[3], &silent, CdSilentTracks::Remove);
        assert_eq!(alone.as_slice(), &[Range { start: 3, end: 4 }]);
    }

    #[test]
    fn combines_a_run_into_one_file() {
        let toc = Toc {
            tracks: (0..4)
                .map(|i| TocEntry {
                    number: i as u8 + 1,
                    start: i * 1000,
                    audio: true,
                })
                .collect(),
            lead_out: 4000,
        };
        let cd = AudioCd {
            device: "/dev/sr0".into(),
            disc_id: "DISC".into(),
            tracks: toc.audio_tracks(),
            toc,
            release: None,
            cover: None,
            looking_up: false,
            lookup_failed: false,
            checks: Vec::new(),
        };
        let mut plan = Import::plan(&cd, Path::new("/music"), "flac", "A", "B", |n| {
            format!("Track {n}")
        });
        plan.combine(1..4, "[silence]");
        assert_eq!(plan.rips[1].track.start, 1000);
        assert_eq!(plan.rips[1].track.sectors, 3000);
        assert!(plan.rips[1].last);
        assert_eq!(plan.tags[1].title, "[silence]");
        assert_eq!(plan.tags[1].track, 2);
        assert_eq!(
            plan.rips[1].out,
            PathBuf::from("/music/A/B/02 [silence].flac")
        );
    }

    #[test]
    fn renumbers_after_silent_tracks() {
        let toc = Toc {
            tracks: (0..5)
                .map(|i| TocEntry {
                    number: i as u8 + 1,
                    start: i * 1000,
                    audio: true,
                })
                .collect(),
            lead_out: 5000,
        };
        let cd = AudioCd {
            device: "/dev/sr0".into(),
            disc_id: "DISC".into(),
            tracks: toc.audio_tracks(),
            toc,
            release: None,
            cover: None,
            looking_up: false,
            lookup_failed: false,
            checks: Vec::new(),
        };
        let silent = [false, true, true, true, false];
        let all: Vec<usize> = (0..5).collect();
        let mut plan = Import::plan(&cd, Path::new("/m"), "flac", "A", "B", |n| {
            format!("Track {n}")
        });
        plan.renumber(&pieces(&all, &silent, CdSilentTracks::Remove));
        assert_eq!((plan.tags[4].track, plan.tags[4].tracks), (2, 2));
        assert_eq!(plan.rips[4].out, PathBuf::from("/m/A/B/02 Track 5.flac"));
        let mut plan = Import::plan(&cd, Path::new("/m"), "flac", "A", "B", |n| {
            format!("Track {n}")
        });
        plan.renumber(&pieces(&all, &silent, CdSilentTracks::Combine));
        plan.combine(1..4, "[silence]");
        assert_eq!(plan.rips[1].out, PathBuf::from("/m/A/B/02 [silence].flac"));
        assert_eq!((plan.tags[4].track, plan.tags[4].tracks), (3, 3));
    }

    #[test]
    fn makes_safe_file_names() {
        assert_eq!(file_name("AC/DC"), "AC_DC");
        assert_eq!(file_name("..hidden. "), "hidden");
        assert_eq!(file_name("   "), "_");
    }

    /// The MusicBrainz release a GnuDB entry names (Geneva, *Further*: GnuDB's
    /// `data 900ac788`), fetched by its ID and fitted to the disc.
    #[test]
    #[ignore]
    fn musicbrainz_release_live() {
        let release = release_by_id(
            "121c53ab-e4c8-3f5f-b972-0863e0fed894",
            "USmcJqjs8zMV7JTGeMfIP9jJyOU-",
            12,
        )
        .expect("MusicBrainz answers")
        .expect("the release fits the disc");
        println!("{release:#?}");
        assert_eq!(
            release.id.as_deref(),
            Some("121c53ab-e4c8-3f5f-b972-0863e0fed894")
        );
        assert_eq!(release.title, "Further");
        assert_eq!(release.artist, "Geneva");
        assert_eq!(release.tracks.len(), 12);
        assert!(release.artist_id.is_some());
    }
}
