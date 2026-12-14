//! Minimal client for the OpenSubtitles REST API (v1): search and download.
//!
//! <https://opensubtitles.stoplight.io/docs/opensubtitles-api>
//!
//! Only the API key is sent (no user login): searches are free, downloads are
//! limited to 5 per IP per 24 hours for unauthenticated use. Requests carry the
//! search text and the API key; nothing about the user.

use rust_i18n::t;
use std::time::Duration;

use serde::Deserialize;

const BASE: &str = "https://api.opensubtitles.com/api/v1";
/// Environment variable that overrides `[opensubtitles] api_key` at run
/// time; set when compiling, it builds the key into Bloom.
pub const API_KEY_ENV: &str = "BLOOM_OPENSUBTITLES_API_KEY";

/// One downloadable subtitle file from a search.
#[derive(Debug, Clone, PartialEq)]
pub struct SubtitleResult {
    pub file_id: u64,
    pub file_name: String,
    /// Release name the subtitle was made for (e.g. a Blu-ray rip name).
    pub release: String,
    /// Language code as returned (e.g. "en", "pt-BR").
    pub language: String,
    pub download_count: u64,
    pub hearing_impaired: bool,
    pub title: Option<String>,
    pub year: Option<u32>,
}

/// A downloaded subtitle file (always UTF-8 per the API).
#[derive(Debug, Clone)]
pub struct Download {
    pub file_name: String,
    pub bytes: Vec<u8>,
    /// Downloads left today, if the API reported it.
    pub remaining: Option<i64>,
}

#[derive(Clone)]
pub struct Client {
    api_key: String,
    agent: ureq::Agent,
}

impl std::fmt::Debug for Client {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Client").finish_non_exhaustive() // never print the key
    }
}

impl Client {
    pub fn new(api_key: impl Into<String>) -> Self {
        let agent = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(20)))
            // Read error bodies too: the API explains failures in JSON.
            .http_status_as_error(false)
            .build()
            .new_agent();
        Self {
            api_key: api_key.into(),
            agent,
        }
    }

    fn user_agent() -> String {
        // Required format: "<app name> v<version>".
        format!("Bloom v{}", env!("CARGO_PKG_VERSION"))
    }

    /// Search by text (e.g. the disc title), optionally limited to ISO 639-1
    /// language codes. Most-downloaded first.
    pub fn search(&self, query: &str, languages: &[&str]) -> Result<Vec<SubtitleResult>, String> {
        let mut langs: Vec<String> = languages.iter().map(|l| l.to_ascii_lowercase()).collect();
        langs.sort(); // the API wants them alphabetical
        let mut req = self
            .agent
            .get(format!("{BASE}/subtitles"))
            .header("Api-Key", &self.api_key)
            .header("User-Agent", Self::user_agent())
            .query("query", query.trim())
            .query("order_by", "download_count")
            .query("order_direction", "desc");
        if !langs.is_empty() {
            req = req.query("languages", langs.join(","));
        }
        let mut resp = req.call().map_err(network_error)?;
        let status = resp.status().as_u16();
        let body = resp.body_mut().read_to_string().map_err(network_error)?;
        if status != 200 {
            return Err(api_error(status, &body));
        }
        let mut results = parse_search(&body)?;
        rank(query, &mut results);
        Ok(results)
    }

    /// Fetch a subtitle file chosen from search results. Counts against the
    /// daily download quota.
    pub fn download(&self, file_id: u64) -> Result<Download, String> {
        let mut resp = self
            .agent
            .post(format!("{BASE}/download"))
            .header("Api-Key", &self.api_key)
            .header("User-Agent", Self::user_agent())
            .header("Accept", "application/json")
            .send_json(serde_json::json!({ "file_id": file_id }))
            .map_err(network_error)?;
        let status = resp.status().as_u16();
        let body = resp.body_mut().read_to_string().map_err(network_error)?;
        if status != 200 {
            return Err(api_error(status, &body));
        }
        let info: DownloadInfo = serde_json::from_str(&body)
            .map_err(|e| t!("opensubtitles.err.download_response", error = e).into_owned())?;

        // The link is temporary and pre-authorised: no API headers needed.
        let mut file = self
            .agent
            .get(&info.link)
            .header("User-Agent", Self::user_agent())
            .call()
            .map_err(network_error)?;
        if file.status().as_u16() != 200 {
            return Err(t!(
                "opensubtitles.err.download_failed",
                status = file.status().as_u16()
            )
            .into_owned());
        }
        let bytes = file.body_mut().read_to_vec().map_err(network_error)?;
        Ok(Download {
            file_name: info.file_name,
            bytes,
            remaining: info.remaining,
        })
    }
}

fn network_error(e: ureq::Error) -> String {
    t!("opensubtitles.err.unreachable", error = e).into_owned()
}

/// Turn an error response into a short message (the API puts one in JSON).
fn api_error(status: u16, body: &str) -> String {
    #[derive(Deserialize)]
    struct ApiError {
        message: Option<String>,
        errors: Option<Vec<String>>,
    }
    let detail = serde_json::from_str::<ApiError>(body)
        .ok()
        .and_then(|e| e.message.or_else(|| e.errors.map(|v| v.join("; "))));
    match (status, detail) {
        (401 | 403, _) => t!("opensubtitles.err.rejected_key").into_owned(),
        (406, Some(m)) | (429, Some(m)) => m, // e.g. download quota reached
        (429, None) => t!("opensubtitles.err.too_many").into_owned(),
        (_, Some(m)) => t!(
            "opensubtitles.err.http_message",
            status = status,
            message = m
        )
        .into_owned(),
        (_, None) => t!("opensubtitles.err.http", status = status).into_owned(),
    }
}

#[derive(Deserialize)]
struct SearchResponse {
    #[serde(default)]
    data: Vec<SearchItem>,
}

#[derive(Deserialize)]
struct SearchItem {
    attributes: Attributes,
}

#[derive(Deserialize)]
struct Attributes {
    #[serde(default)]
    language: Option<String>,
    #[serde(default)]
    download_count: Option<u64>,
    #[serde(default)]
    hearing_impaired: Option<bool>,
    #[serde(default)]
    release: Option<String>,
    #[serde(default)]
    files: Vec<FileEntry>,
    #[serde(default)]
    feature_details: Option<Feature>,
}

#[derive(Deserialize)]
struct FileEntry {
    file_id: u64,
    #[serde(default)]
    file_name: Option<String>,
}

#[derive(Deserialize)]
struct Feature {
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    year: Option<u32>,
}

#[derive(Deserialize)]
struct DownloadInfo {
    link: String,
    file_name: String,
    #[serde(default)]
    remaining: Option<i64>,
}

fn parse_search(body: &str) -> Result<Vec<SubtitleResult>, String> {
    let resp: SearchResponse = serde_json::from_str(body)
        .map_err(|e| t!("opensubtitles.err.search_response", error = e).into_owned())?;
    Ok(resp
        .data
        .into_iter()
        .filter_map(|item| {
            let a = item.attributes;
            // Multi-CD subtitles (several files) can't be applied to one disc
            // playlist; take single-file entries only.
            let [file] = <[FileEntry; 1]>::try_from(a.files).ok()?;
            Some(SubtitleResult {
                file_id: file.file_id,
                file_name: file
                    .file_name
                    .unwrap_or_else(|| format!("{}.srt", file.file_id)),
                release: a.release.unwrap_or_default(),
                language: a.language.unwrap_or_default(),
                download_count: a.download_count.unwrap_or(0),
                hearing_impaired: a.hearing_impaired.unwrap_or(false),
                title: a.feature_details.as_ref().and_then(|f| f.title.clone()),
                year: a.feature_details.and_then(|f| f.year),
            })
        })
        .collect())
}

/// Best matches first: results whose title is exactly the query (the API's
/// own order puts e.g. "The Science of Interstellar" above "Interstellar"),
/// then the most downloaded.
fn rank(query: &str, results: &mut [SubtitleResult]) {
    let q = query.trim().to_lowercase();
    results.sort_by_key(|r| {
        let exact = r.title.as_deref().is_some_and(|t| t.to_lowercase() == q);
        (
            std::cmp::Reverse(exact),
            std::cmp::Reverse(r.download_count),
        )
    });
}

/// ISO 639-1 code for an ISO 639-2/3 one ("eng" → "en"), for the API.
pub fn search_language(code: &str) -> Option<&'static str> {
    isolang::Language::from_639_3(&code.trim().to_ascii_lowercase())?.to_639_1()
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"{
      "total_pages": 1, "total_count": 3, "per_page": 60, "page": 1,
      "data": [
        {"id": "1", "type": "subtitle", "attributes": {
          "language": "en", "download_count": 5120, "hearing_impaired": false,
          "release": "Interstellar.2014.1080p.BluRay.x264",
          "feature_details": {"title": "Interstellar", "year": 2014},
          "files": [{"file_id": 111, "cd_number": 1, "file_name": "Interstellar.2014.1080p.BluRay.x264.srt"}]}},
        {"id": "2", "type": "subtitle", "attributes": {
          "language": "en", "download_count": 9, "hearing_impaired": true,
          "release": "two cds",
          "files": [{"file_id": 1}, {"file_id": 2}]}},
        {"id": "3", "type": "subtitle", "attributes": {
          "language": "fr", "files": [{"file_id": 333}]}}
      ]}"#;

    #[test]
    fn parses_search_results() {
        let r = parse_search(SAMPLE).unwrap();
        assert_eq!(r.len(), 2, "multi-file entries are skipped");
        assert_eq!(r[0].file_id, 111);
        assert_eq!(r[0].title.as_deref(), Some("Interstellar"));
        assert_eq!(r[0].year, Some(2014));
        assert_eq!(r[0].download_count, 5120);
        assert_eq!(r[1].file_name, "333.srt");
        assert!(parse_search("not json").is_err());
    }

    #[test]
    fn ranks_exact_titles_first() {
        let mut r = parse_search(SAMPLE).unwrap();
        r[1].title = Some("The Science of Interstellar".into());
        r[1].download_count = 1_000_000;
        rank("interstellar", &mut r);
        assert_eq!(r[0].title.as_deref(), Some("Interstellar"));
    }

    #[test]
    fn error_messages() {
        assert_eq!(api_error(401, ""), "OpenSubtitles rejected the API key.");
        assert_eq!(
            api_error(
                406,
                r#"{"message":"You have downloaded your allowed 5 subtitles for 24h"}"#
            ),
            "You have downloaded your allowed 5 subtitles for 24h"
        );
        assert!(api_error(500, "oops").contains("HTTP 500"));
    }

    #[test]
    fn language_codes() {
        assert_eq!(search_language("eng"), Some("en"));
        assert_eq!(search_language("FRA"), Some("fr"));
        assert_eq!(search_language("zzz"), None);
    }

    /// Uses one of the day's downloads:
    /// `BLOOM_OPENSUBTITLES_API_KEY=… cargo test -- --ignored live_download`
    #[test]
    #[ignore]
    fn live_download() {
        let key = std::env::var(API_KEY_ENV).expect("set BLOOM_OPENSUBTITLES_API_KEY");
        let client = Client::new(key);
        let best = client.search("Interstellar", &["en"]).unwrap().remove(0);
        let file = client.download(best.file_id).unwrap();
        eprintln!(
            "{} ({} bytes), {:?} downloads left",
            file.file_name,
            file.bytes.len(),
            file.remaining
        );
        let subs =
            crate::subtitles::ExternalSubtitles::from_bytes(file.file_name, &file.bytes, None)
                .unwrap();
        eprintln!(
            "first line at 10 min: {:?}",
            subs.text_at(std::time::Duration::from_secs(600))
        );
    }

    /// Hits the real API: `BLOOM_OPENSUBTITLES_API_KEY=… cargo test -- --ignored live`
    #[test]
    #[ignore]
    fn live_search() {
        let key = std::env::var(API_KEY_ENV).expect("set BLOOM_OPENSUBTITLES_API_KEY");
        let results = Client::new(key).search("Interstellar", &["en"]).unwrap();
        assert!(!results.is_empty());
        for r in results.iter().take(5) {
            eprintln!(
                "{} | {} | {} downloads | {:?}",
                r.file_id, r.release, r.download_count, r.title
            );
        }
    }
}
