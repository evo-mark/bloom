//! Minimal client for TheTVDB's v4 API: finding a show or film by name,
//! a show's episodes, and downloading the artwork they point to.
//!
//! <https://thetvdb.github.io/v4-api/>
//!
//! Needs a project API key, kept out of the source tree: built in from
//! `BLOOM_THETVDB_API_KEY` at compile time, or given by the config file's
//! `[thetvdb] api_key` or that environment variable at run time. Requests carry the name (and year) of what's looked up and
//! nothing about the user. Wherever Bloom shows TheTVDB's information,
//! TheTVDB must be credited as its source.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::names::squash;

/// Environment variable that overrides `[thetvdb] api_key` at run time;
/// set when compiling, it builds the key into Bloom.
pub const API_KEY_ENV: &str = "BLOOM_THETVDB_API_KEY";
const BASE: &str = "https://api4.thetvdb.com/v4";
/// Where the API's relative artwork paths are.
const ARTWORK: &str = "https://artworks.thetvdb.com";
/// Space between requests, to be gentle on the API.
const MIN_GAP: Duration = Duration::from_millis(150);
/// Largest image accepted.
const MAX_IMAGE: u64 = 20 * 1024 * 1024;
/// Most pages of episodes read for one show (500 a page).
const MAX_PAGES: u32 = 10;

static LAST_REQUEST: Mutex<Option<Instant>> = Mutex::new(None);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// The API key was refused.
    Unauthorised,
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
            Error::Unauthorised => write!(f, "TheTVDB refused the API key"),
            Error::Status(s) => write!(f, "TheTVDB answered HTTP {s}"),
            Error::Network(e) => write!(f, "couldn't reach TheTVDB: {e}"),
            Error::Unreadable(e) => write!(f, "unexpected answer from TheTVDB: {e}"),
        }
    }
}

impl std::error::Error for Error {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Series,
    Movie,
}

/// A show or film found by searching.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Found {
    pub id: u64,
    pub name: String,
    pub year: Option<u32>,
    pub overview: Option<String>,
    /// Poster.
    pub image: Option<String>,
    /// Its genres ("Drama", "Science Fiction"). `None`: not asked for
    /// (kept from before Bloom asked).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub genres: Option<Vec<String>>,
}

/// A show and its episodes (in their aired order).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Series {
    pub id: u64,
    pub name: String,
    pub year: Option<u32>,
    pub overview: Option<String>,
    pub image: Option<String>,
    pub episodes: Vec<EpisodeInfo>,
    /// Its genres ("Drama", "Science Fiction"). `None`: not asked for
    /// (kept from before Bloom asked).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub genres: Option<Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EpisodeInfo {
    pub season: u32,
    pub number: u32,
    pub name: Option<String>,
    pub overview: Option<String>,
    /// `YYYY-MM-DD`.
    pub aired: Option<String>,
    /// Minutes.
    pub runtime: Option<u32>,
    /// A still from it.
    pub image: Option<String>,
}

pub struct Client {
    agent: ureq::Agent,
    key: String,
    /// The session token from logging in (lasts a month).
    token: Mutex<Option<String>>,
}

impl Client {
    pub fn new(key: impl Into<String>) -> Self {
        let agent = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(20)))
            .http_status_as_error(false)
            .build()
            .new_agent();
        Self {
            agent,
            key: key.into(),
            token: Mutex::new(None),
        }
    }

    fn user_agent() -> String {
        format!("Bloom/{}", env!("CARGO_PKG_VERSION"))
    }

    /// The show or film called `name` (from `year`, if known), if TheTVDB
    /// has it.
    pub fn find(&self, name: &str, year: Option<u32>, kind: Kind) -> Result<Option<Found>, Error> {
        let kind_name = match kind {
            Kind::Series => "series",
            Kind::Movie => "movie",
        };
        let mut query = vec![("query", name.to_string()), ("type", kind_name.into())];
        query.push(("limit", "10".into()));
        if let Some(year) = year {
            query.push(("year", year.to_string()));
        }
        let mut found = results(&self.get("search", &query)?);
        if found.is_empty() && year.is_some() {
            // The year may be the file's guess, or a year off.
            query.retain(|(k, _)| *k != "year");
            found = results(&self.get("search", &query)?);
        }
        if found.is_empty() {
            return self.find_by_later_words(name, year, kind_name);
        }
        Ok(best_match(found, name, year))
    }

    /// TheTVDB's search finds nothing for some names it has (anything
    /// starting "Spider-Man" and more words): search for the name without
    /// its first word or two, and take only a result with the whole name.
    fn find_by_later_words(
        &self,
        name: &str,
        year: Option<u32>,
        kind_name: &str,
    ) -> Result<Option<Found>, Error> {
        let words: Vec<&str> = name.split_whitespace().collect();
        let wanted = squash(name);
        for skip in 1..=2 {
            if words.len() < skip + 2 {
                break;
            }
            let query = [
                ("query", words[skip..].join(" ")),
                ("type", kind_name.to_string()),
                ("limit", "20".to_string()),
            ];
            let found = results(&self.get("search", &query)?);
            let whole = |f: &&Found| squash(&f.name) == wanted;
            let pick = found
                .iter()
                .find(|f| whole(f) && year.is_none_or(|y| f.year == Some(y)))
                .or_else(|| found.iter().find(whole));
            if let Some(f) = pick {
                return Ok(Some(f.clone()));
            }
        }
        Ok(None)
    }

    /// The show with this id, and all its episodes.
    pub fn series(&self, id: u64) -> Result<Series, Error> {
        let path = format!("series/{id}/episodes/default/eng");
        let mut series: Option<Series> = None;
        for page in 0..MAX_PAGES {
            let answer = self.get(&path, &[("page", page.to_string())])?;
            let data = answer
                .get("data")
                .ok_or_else(|| Error::Unreadable("no data".into()))?;
            let episodes = data
                .get("episodes")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(episode);
            match &mut series {
                Some(s) => s.episodes.extend(episodes),
                None => {
                    series = Some(Series {
                        id,
                        name: text(data, "name").unwrap_or_default(),
                        year: number(data, "year"),
                        overview: text(data, "overview"),
                        image: text(data, "image").map(|i| artwork(&i)),
                        episodes: episodes.collect(),
                        genres: None,
                    })
                }
            }
            let next = answer.pointer("/links/next");
            if next.is_none_or(Value::is_null) {
                break;
            }
        }
        let mut series = series.ok_or_else(|| Error::Unreadable("no series".into()))?;
        // Its genres are only in its full record (asked for apart: without
        // them, the rest still does).
        series.genres = self
            .get(
                &format!("series/{id}/extended"),
                &[("short", "true".into())],
            )
            .inspect_err(|e| tracing::debug!(error = %e, id, "no genres for the show"))
            .ok()
            .map(|answer| genre_names(answer.pointer("/data/genres")));
        Ok(series)
    }

    /// The film with this id (its English title and overview, when
    /// TheTVDB has them).
    pub fn movie(&self, id: u64) -> Result<Found, Error> {
        let answer = self.get(
            &format!("movies/{id}/extended"),
            &[("meta", "translations".into()), ("short", "true".into())],
        )?;
        let data = answer
            .get("data")
            .ok_or_else(|| Error::Unreadable("no data".into()))?;
        let english = |list: &str, field: &str| {
            data.pointer(&format!("/translations/{list}"))
                .and_then(Value::as_array)?
                .iter()
                .find(|t| t.get("language").and_then(Value::as_str) == Some("eng"))
                .and_then(|t| text(t, field))
        };
        Ok(Found {
            id,
            name: english("nameTranslations", "name")
                .or_else(|| text(data, "name"))
                .unwrap_or_default(),
            year: number(data, "year"),
            overview: english("overviewTranslations", "overview"),
            image: text(data, "image").map(|i| artwork(&i)),
            genres: Some(genre_names(data.get("genres"))),
        })
    }

    /// Download an image the API pointed to.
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
            s => Err(Error::Status(s)),
        }
    }

    fn token(&self) -> Result<String, Error> {
        let mut token = self.token.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(t) = token.as_ref() {
            return Ok(t.clone());
        }
        pace();
        let mut resp = self
            .agent
            .post(format!("{BASE}/login"))
            .header("User-Agent", Self::user_agent())
            .send_json(serde_json::json!({ "apikey": self.key }))
            .map_err(|e| Error::Network(e.to_string()))?;
        match resp.status().as_u16() {
            200 => {}
            401 => return Err(Error::Unauthorised),
            s => return Err(Error::Status(s)),
        }
        let answer: Value = resp
            .body_mut()
            .read_json()
            .map_err(|e| Error::Unreadable(e.to_string()))?;
        let t = answer
            .pointer("/data/token")
            .and_then(Value::as_str)
            .ok_or_else(|| Error::Unreadable("no token".into()))?
            .to_string();
        *token = Some(t.clone());
        Ok(t)
    }

    /// GET `BASE/path?query`, logging in first (and again if the token's
    /// expired).
    fn get(&self, path: &str, query: &[(&str, String)]) -> Result<Value, Error> {
        for attempt in 0..2 {
            let token = self.token()?;
            pace();
            let mut req = self
                .agent
                .get(format!("{BASE}/{path}"))
                .header("User-Agent", Self::user_agent())
                .header("Accept", "application/json")
                .header("Authorization", format!("Bearer {token}"));
            for (name, value) in query {
                req = req.query(*name, value);
            }
            let mut resp = req.call().map_err(|e| Error::Network(e.to_string()))?;
            match resp.status().as_u16() {
                200 => {
                    return resp
                        .body_mut()
                        .read_json()
                        .map_err(|e| Error::Unreadable(e.to_string()));
                }
                401 if attempt == 0 => {
                    *self.token.lock().unwrap_or_else(|e| e.into_inner()) = None;
                }
                401 => return Err(Error::Unauthorised),
                404 => return Ok(Value::Null),
                s => return Err(Error::Status(s)),
            }
        }
        Err(Error::Unauthorised)
    }
}

fn pace() {
    let mut last = LAST_REQUEST.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(wait) = last.and_then(|t| MIN_GAP.checked_sub(t.elapsed())) {
        std::thread::sleep(wait);
    }
    *last = Some(Instant::now());
}

fn text(v: &Value, key: &str) -> Option<String> {
    v.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

/// A number, as the API gives it (sometimes a string).
fn number(v: &Value, key: &str) -> Option<u32> {
    match v.get(key)? {
        Value::Number(n) => n.as_u64().and_then(|n| u32::try_from(n).ok()),
        Value::String(s) => s.trim().parse().ok(),
        _ => None,
    }
}

/// An artwork address: the API gives some as paths.
fn artwork(path: &str) -> String {
    if path.starts_with("https://") {
        path.to_string()
    } else {
        format!("{ARTWORK}/{}", path.trim_start_matches('/'))
    }
}

fn episode(v: &Value) -> Option<EpisodeInfo> {
    Some(EpisodeInfo {
        season: number(v, "seasonNumber")?,
        number: number(v, "number")?,
        name: text(v, "name"),
        overview: text(v, "overview"),
        aired: text(v, "aired"),
        runtime: number(v, "runtime"),
        image: text(v, "image").map(|i| artwork(&i)),
    })
}

/// Genres as TheTVDB lists them: names (in search results), or records
/// with a `name` (in a show's or film's own).
fn genre_names(list: Option<&Value>) -> Vec<String> {
    list.and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|g| match g {
            Value::String(name) => Some(name.trim().to_string()),
            record => text(record, "name"),
        })
        .filter(|name| !name.is_empty())
        .collect()
}

/// Search results (`{"data": [...]}`), in English where there's a
/// translation.
fn results(answer: &Value) -> Vec<Found> {
    let english = |v: &Value, key: &str| {
        v.get(key)
            .and_then(|t| t.get("eng"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    };
    answer
        .get("data")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|v| {
            Some(Found {
                id: number(v, "tvdb_id")?.into(),
                name: english(v, "translations").or_else(|| text(v, "name"))?,
                year: number(v, "year"),
                overview: english(v, "overviews").or_else(|| text(v, "overview")),
                image: text(v, "image_url").map(|i| artwork(&i)),
                genres: Some(genre_names(v.get("genres"))),
            })
        })
        .collect()
}

/// The result named `name` (from `year`, if known), else the first: the
/// API puts the best match first.
fn best_match(found: Vec<Found>, name: &str, year: Option<u32>) -> Option<Found> {
    let wanted = squash(name);
    let named = |f: &&Found| squash(&f.name) == wanted;
    let i = found
        .iter()
        .position(|f| named(&f) && year.is_none_or(|y| f.year == Some(y)))
        .or_else(|| found.iter().position(|f| named(&f)))
        .unwrap_or(0);
    found.into_iter().nth(i)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_search_results_in_english() {
        let answer = serde_json::json!({ "data": [
            {
                "tvdb_id": "70327", "name": "Buffy the Vampire Slayer", "year": "1997",
                "image_url": "https://artworks.thetvdb.com/banners/posters/70327-1.jpg",
                "overview": "In every generation…",
                "translations": { "eng": "Buffy the Vampire Slayer", "fra": "Buffy contre les vampires" },
                "genres": ["Horror", "Drama"],
            },
            { "tvdb_id": "1", "name": "Les Revenants", "translations": { "eng": "The Returned" } },
            { "name": "no id" },
        ]});
        let found = results(&answer);
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].id, 70327);
        assert_eq!(found[0].year, Some(1997));
        assert_eq!(found[1].name, "The Returned");
        assert_eq!(
            found[0].genres.as_deref(),
            Some(["Horror".to_string(), "Drama".to_string()].as_slice())
        );
        // A show's or film's own record lists them as records.
        let own = serde_json::json!([{ "id": 2, "name": "Science Fiction" }, { "id": 3 }]);
        assert_eq!(genre_names(Some(&own)), ["Science Fiction"]);
    }

    #[test]
    fn prefers_the_same_name_and_year() {
        let f = |id, name: &str, year| Found {
            id,
            name: name.into(),
            year: Some(year),
            overview: None,
            image: None,
            genres: None,
        };
        let found = vec![
            f(1, "Doctor Who Confidential", 2005),
            f(2, "Doctor Who", 1963),
            f(3, "Doctor Who", 2005),
        ];
        assert_eq!(
            best_match(found.clone(), "Doctor Who", Some(2005))
                .unwrap()
                .id,
            3
        );
        assert_eq!(best_match(found.clone(), "doctor who", None).unwrap().id, 2);
        assert_eq!(best_match(found, "Something Else", None).unwrap().id, 1);
    }

    #[test]
    fn reads_episodes() {
        let v = serde_json::json!({
            "seasonNumber": 1, "number": 5, "name": "Never Kill a Boy on the First Date",
            "aired": "1997-03-31", "runtime": 45, "image": "/banners/episodes/70327/6.jpg",
        });
        let e = episode(&v).unwrap();
        assert_eq!((e.season, e.number, e.runtime), (1, 5, Some(45)));
        assert_eq!(
            e.image.as_deref(),
            Some("https://artworks.thetvdb.com/banners/episodes/70327/6.jpg")
        );
    }

    /// Hits the real API: `BLOOM_THETVDB_API_KEY=… cargo test -- --ignored thetvdb_live`
    #[test]
    #[ignore]
    fn thetvdb_live() {
        let key = std::env::var(API_KEY_ENV).expect("set BLOOM_THETVDB_API_KEY");
        let client = Client::new(key);
        let show = client
            .find("Buffy the Vampire Slayer", None, Kind::Series)
            .unwrap()
            .unwrap();
        assert_eq!(show.id, 70327);
        let series = client.series(show.id).unwrap();
        assert!(series.episodes.len() > 140);
        assert!(
            series
                .genres
                .as_ref()
                .is_some_and(|g| g.iter().any(|g| g == "Horror")),
            "{:?}",
            series.genres
        );
        let film = client.movie(131079).unwrap();
        assert!(
            film.genres
                .as_ref()
                .is_some_and(|g| g.iter().any(|g| g == "Science Fiction")),
            "{:?}",
            film.genres
        );
        let film = client
            .find("Project Hail Mary", Some(2026), Kind::Movie)
            .unwrap()
            .unwrap();
        assert_eq!(film.id, 346729);
        // Found only by its later words.
        let film = client
            .find("Spider-Man Brand New Day", Some(2026), Kind::Movie)
            .unwrap()
            .unwrap();
        assert_eq!(film.id, 135896);
    }
}
