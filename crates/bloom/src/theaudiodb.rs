//! Minimal client for TheAudioDB's free (v1) API: album search and
//! lookups, and downloading the artwork they point to.
//!
//! <https://www.theaudiodb.com/free_music_api>
//!
//! Uses the public free key, which allows 30 requests a minute. Requests
//! carry the album or artist being looked up and nothing about the user.
//! TheAudioDB's artwork is made by its users: wherever Bloom shows it,
//! TheAudioDB must be credited as the source.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde_json::Value;

/// v1 base URL, with the free key as its last segment.
const BASE: &str = "https://www.theaudiodb.com/api/v1/json/123";
/// The free key allows 30 requests a minute: keep under that across every
/// client in the app.
const MIN_GAP: Duration = Duration::from_secs(2);
/// Largest image accepted.
const MAX_IMAGE: u64 = 20 * 1024 * 1024;

static LAST_REQUEST: Mutex<Option<Instant>> = Mutex::new(None);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// Over the per-minute limit: try again in a minute.
    RateLimited,
    /// Any other HTTP status.
    Status(u16),
    /// No connection, timeout, …
    Network(String),
    /// The answer wasn't what was expected.
    Unreadable(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::RateLimited => write!(f, "too many TheAudioDB requests; wait a minute"),
            Error::Status(s) => write!(f, "TheAudioDB answered HTTP {s}"),
            Error::Network(e) => write!(f, "couldn't reach TheAudioDB: {e}"),
            Error::Unreadable(e) => write!(f, "unexpected answer from TheAudioDB: {e}"),
        }
    }
}

impl std::error::Error for Error {}

/// An album as TheAudioDB describes it (the fields Bloom uses).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Album {
    pub id: String,
    pub name: String,
    pub artist: String,
    pub year: Option<String>,
    pub musicbrainz_id: Option<String>,
    /// Front cover.
    pub thumb: Option<String>,
    /// Front cover, high resolution.
    pub thumb_hq: Option<String>,
}

impl Album {
    /// The best front cover there is.
    pub fn cover(&self) -> Option<&str> {
        self.thumb_hq.as_deref().or(self.thumb.as_deref())
    }

    fn from_json(v: &Value) -> Option<Self> {
        let text = |key: &str| {
            v.get(key)
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
        };
        Some(Self {
            id: text("idAlbum")?,
            name: text("strAlbum")?,
            artist: text("strArtist").unwrap_or_default(),
            year: text("intYearReleased"),
            musicbrainz_id: text("strMusicBrainzID"),
            thumb: text("strAlbumThumb"),
            thumb_hq: text("strAlbumThumbHQ"),
        })
    }
}

#[derive(Debug, Clone)]
pub struct Client {
    agent: ureq::Agent,
}

impl Default for Client {
    fn default() -> Self {
        Self::new()
    }
}

impl Client {
    pub fn new() -> Self {
        let agent = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(20)))
            // Read error bodies too, to tell "not found" from failures.
            .http_status_as_error(false)
            .build()
            .new_agent();
        Self { agent }
    }

    fn user_agent() -> String {
        format!("Bloom/{}", env!("CARGO_PKG_VERSION"))
    }

    /// Albums by `artist` whose name matches `album`.
    pub fn search_album(&self, artist: &str, album: &str) -> Result<Vec<Album>, Error> {
        self.get("searchalbum.php", &[("s", artist), ("a", album)])
            .map(|v| albums(&v))
    }

    /// The album `album` by `artist`, if TheAudioDB has it (checked
    /// against the artist, so a same-named album by someone else is never
    /// taken).
    pub fn find_album(&self, artist: &str, album: &str) -> Result<Option<Album>, Error> {
        let found = self.search_album(artist, album)?;
        Ok(best_match(found, artist, album))
    }

    /// The address of a picture of `artist`, if TheAudioDB has one.
    pub fn find_artist_picture(&self, artist: &str) -> Result<Option<String>, Error> {
        let answer = self.get("search.php", &[("s", artist)])?;
        Ok(artist_picture(&answer, artist))
    }

    /// Download an image the API pointed to (e.g. [`Album::cover`]).
    pub fn download(&self, url: &str) -> Result<Vec<u8>, Error> {
        if !url.starts_with("https://") {
            return Err(Error::Unreadable(format!("not an https image: {url}")));
        }
        pace();
        let mut resp = self
            .agent
            .get(url)
            .header("User-Agent", Self::user_agent())
            .call()
            .map_err(|e| Error::Network(e.to_string()))?;
        match resp.status().as_u16() {
            200 => resp
                .body_mut()
                .with_config()
                .limit(MAX_IMAGE)
                .read_to_vec()
                .map_err(|e| Error::Network(e.to_string())),
            429 => Err(Error::RateLimited),
            s => Err(Error::Status(s)),
        }
    }

    /// GET `BASE/endpoint?query`.
    fn get(&self, endpoint: &str, query: &[(&str, &str)]) -> Result<Value, Error> {
        pace();
        let mut req = self
            .agent
            .get(format!("{BASE}/{endpoint}"))
            .header("User-Agent", Self::user_agent())
            .header("Accept", "application/json");
        for (name, value) in query {
            req = req.query(*name, *value);
        }
        let mut resp = req.call().map_err(|e| Error::Network(e.to_string()))?;
        match resp.status().as_u16() {
            200 => resp
                .body_mut()
                .read_json()
                .map_err(|e| Error::Unreadable(e.to_string())),
            429 => Err(Error::RateLimited),
            s => Err(Error::Status(s)),
        }
    }
}

/// The picture of the artist in a search answer (`{"artists": [...]}`)
/// whose name is `artist`.
fn artist_picture(answer: &Value, artist: &str) -> Option<String> {
    let wanted = normalise(artist);
    answer
        .get("artists")?
        .as_array()?
        .iter()
        .filter(|a| {
            a.get("strArtist")
                .and_then(Value::as_str)
                .is_some_and(|n| normalise(n) == wanted)
        })
        .find_map(|a| {
            a.get("strArtistThumb")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
        })
}

/// Wait so requests are at least [`MIN_GAP`] apart.
fn pace() {
    let mut last = LAST_REQUEST.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(at) = *last {
        let since = at.elapsed();
        if since < MIN_GAP {
            std::thread::sleep(MIN_GAP - since);
        }
    }
    *last = Some(Instant::now());
}

/// Every album in an answer (`{"album": [...]}`; `{"album": null}` when
/// there are none).
fn albums(answer: &Value) -> Vec<Album> {
    answer
        .get("album")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Album::from_json)
        .collect()
}

/// The album in `found` by `artist` called `album`, if any: exact names
/// first, then the artist alone.
fn best_match(found: Vec<Album>, artist: &str, album: &str) -> Option<Album> {
    let (artist, album) = (normalise(artist), normalise(album));
    let by_artist: Vec<Album> = found
        .into_iter()
        .filter(|a| normalise(&a.artist) == artist)
        .collect();
    let exact = by_artist.iter().position(|a| normalise(&a.name) == album);
    match exact {
        Some(i) => by_artist.into_iter().nth(i),
        None => by_artist.into_iter().next(),
    }
}

/// For comparing names: lowercase letters and digits only, without a
/// leading "the" ("The Beatles" = "Beatles, The" = "beatles").
pub fn normalise(name: &str) -> String {
    let mut s: String = name
        .to_lowercase()
        .chars()
        .filter(|c| c.is_alphanumeric() || c.is_whitespace())
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if let Some(rest) = s.strip_prefix("the ") {
        s = rest.to_string();
    }
    if let Some(rest) = s.strip_suffix(" the") {
        s = rest.to_string();
    }
    s.replace(' ', "")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn album(id: &str, name: &str, artist: &str) -> Value {
        serde_json::json!({
            "idAlbum": id, "strAlbum": name, "strArtist": artist,
            "strAlbumThumb": format!("https://r2.theaudiodb.com/{id}.jpg"),
            "strAlbumThumbHQ": null,
        })
    }

    #[test]
    fn reads_albums() {
        let found = albums(&serde_json::json!({ "album": [album("1", "Parachutes", "Coldplay")] }));
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].name, "Parachutes");
        assert_eq!(
            found[0].cover(),
            Some("https://r2.theaudiodb.com/1.jpg"),
            "falls back from the missing HQ cover"
        );
        assert!(albums(&serde_json::json!({ "album": null })).is_empty());
        assert!(albums(&serde_json::json!({ "Message": "Not found" })).is_empty());
    }

    #[test]
    fn matches_the_artist_never_just_the_name() {
        let found = || {
            albums(&serde_json::json!({ "album": [
                album("1", "Greatest Hits", "Queen"),
                album("2", "Greatest Hits", "The Beatles"),
                album("3", "Greatest Hits (Remastered)", "Beatles"),
            ]}))
        };
        assert_eq!(
            best_match(found(), "Beatles, The", "Greatest Hits").map(|a| a.id),
            Some("2".into())
        );
        assert_eq!(best_match(found(), "ABBA", "Greatest Hits"), None);
    }

    #[test]
    fn finds_the_artists_picture() {
        let answer = serde_json::json!({ "artists": [
            { "strArtist": "Hives Tribute", "strArtistThumb": "https://x/1.jpg" },
            { "strArtist": "The Hives", "strArtistThumb": "https://x/2.jpg" },
        ]});
        assert_eq!(
            artist_picture(&answer, "Hives, The").as_deref(),
            Some("https://x/2.jpg")
        );
        assert_eq!(
            artist_picture(&serde_json::json!({ "artists": null }), "x"),
            None
        );
    }

    /// Talks to theaudiodb.com: `cargo test -p bloom -- --ignored theaudiodb`.
    #[test]
    #[ignore = "uses the network"]
    fn theaudiodb_live() {
        let client = Client::new();
        let album = client
            .find_album("Coldplay", "Parachutes")
            .expect("search")
            .expect("Parachutes found");
        let cover = client
            .download(album.cover().expect("a cover"))
            .expect("download");
        assert!(cover.starts_with(&[0xFF, 0xD8]), "a JPEG");
        assert_eq!(
            client.find_album("Nobody At All", "Nothing Whatsoever"),
            Ok(None)
        );
    }
}
