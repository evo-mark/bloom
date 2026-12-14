//! Scrobbling: sending what's played to ListenBrainz and Libre.fm.
//!
//! A thread of its own does the talking. Plays wait in a queue on disk
//! (`$XDG_STATE_HOME/bloom/scrobbles.json`) until each service takes them,
//! so none are lost while offline or when Bloom closes; a service that
//! can't be reached is tried again later, waiting longer each time.
//! "Now playing" is sent the once, and not kept.
//!
//! Libre.fm speaks Last.fm's API (signed calls, a session key per user,
//! got by the user allowing Bloom on Libre.fm's site); ListenBrainz takes
//! JSON with the user's token.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use md5::{Digest, Md5};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::config::{Config, project_dirs, write_atomic};

/// Bloom's Libre.fm API account (libre.fm/api-keys.php): its key and
/// secret. Every user signs in to their own Libre.fm account through it.
/// Kept out of the source and built in (see `build.rs`); a build without
/// them has no Libre.fm. The key expires on 13 December 2031.
const LIBREFM_ACCOUNT: Option<(&str, &str)> = match (
    option_env!("BLOOM_LIBREFM_API_KEY"),
    option_env!("BLOOM_LIBREFM_SECRET"),
) {
    (Some(key), Some(secret)) => Some((key, secret)),
    _ => None,
};

/// This build can scrobble to Libre.fm.
pub fn librefm_available() -> bool {
    LIBREFM_ACCOUNT.is_some()
}
const LIBREFM_API: &str = "https://libre.fm/2.0/";
/// Least time between calls to Libre.fm: any closer and it turns them
/// away for a while (HTTP 429).
const LIBREFM_GAP: Duration = Duration::from_secs(5);
/// Where the user allows Bloom to scrobble to their account.
const LIBREFM_AUTH: &str = "https://libre.fm/api/auth/";

const LISTENBRAINZ_API: &str = "https://api.listenbrainz.org/1/submit-listens";

/// Most plays sent in one go (Libre.fm takes 50, ListenBrainz 1000).
const LIBREFM_BATCH: usize = 50;
const LISTENBRAINZ_BATCH: usize = 100;
/// Most plays kept waiting for a service; the oldest go first.
const MOST_WAITING: usize = 10_000;
/// The first wait before trying a service again, doubled each failure…
const FIRST_RETRY: Duration = Duration::from_secs(60);
/// …up to this.
const LONGEST_RETRY: Duration = Duration::from_secs(60 * 60);

/// A song played (or playing).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Track {
    pub artist: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub album: String,
    /// Its album's artist, when it's not the song's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub album_artist: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub number: Option<u32>,
    /// Its length in seconds (0: unknown).
    #[serde(default)]
    pub duration: u64,
    /// When it started playing, in seconds since 1970.
    pub started: i64,
}

impl Track {
    /// Every service needs an artist and a title.
    pub fn is_complete(&self) -> bool {
        !self.artist.trim().is_empty() && !self.title.trim().is_empty()
    }
}

/// Seconds since 1970 at `at`.
pub fn unix_time(at: SystemTime) -> i64 {
    at.duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Service {
    ListenBrainz,
    LibreFm,
}

impl Service {
    const ALL: [Service; 2] = [Service::ListenBrainz, Service::LibreFm];
}

/// Who to scrobble as, on each service (`None`: not scrobbling there).
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Accounts {
    /// The ListenBrainz user token.
    listenbrainz: Option<String>,
    /// The Libre.fm session key.
    librefm: Option<String>,
}

impl Accounts {
    pub fn from_config(config: &Config) -> Self {
        let lb = &config.integrations.listenbrainz;
        let lfm = &config.integrations.librefm;
        Self {
            listenbrainz: lb.token.clone().filter(|_| lb.scrobble),
            librefm: lfm
                .session
                .clone()
                .filter(|_| lfm.scrobble && librefm_available()),
        }
    }

    fn credential(&self, service: Service) -> Option<&str> {
        match service {
            Service::ListenBrainz => self.listenbrainz.as_deref(),
            Service::LibreFm => self.librefm.as_deref(),
        }
    }
}

enum Message {
    Accounts(Accounts),
    NowPlaying(Track),
    Played(Track),
}

/// The scrobbling thread's handle.
pub struct Scrobbler {
    tx: mpsc::Sender<Message>,
    /// A service turned down the credential (token reset, Bloom's access
    /// taken away): it's not tried again until the credential changes.
    rejected: Arc<[AtomicBool; 2]>,
}

impl Scrobbler {
    /// Start the thread, with the plays left waiting last time.
    pub fn start(accounts: Accounts) -> Self {
        let (tx, rx) = mpsc::channel();
        let rejected: Arc<[AtomicBool; 2]> = Arc::new(Default::default());
        let mut worker = Worker {
            queue: Queue::load(),
            accounts,
            rejected: rejected.clone(),
            retry: BTreeMap::new(),
            agent: agent(),
        };
        let spawned = std::thread::Builder::new()
            .name("scrobbler".into())
            .spawn(move || worker.run(rx));
        if let Err(e) = spawned {
            tracing::warn!(error = %e, "no scrobbling");
        }
        Self { tx, rejected }
    }

    /// The settings changed: who to scrobble as now.
    pub fn set_accounts(&self, accounts: Accounts) {
        let _ = self.tx.send(Message::Accounts(accounts));
    }

    pub fn now_playing(&self, track: Track) {
        let _ = self.tx.send(Message::NowPlaying(track));
    }

    /// `track` has been heard long enough to count.
    pub fn played(&self, track: Track) {
        let _ = self.tx.send(Message::Played(track));
    }

    /// `service` turned down the credential it was given.
    pub fn rejected(&self, service: Service) -> bool {
        self.rejected[service as usize].load(Ordering::Relaxed)
    }
}

/// The plays each service hasn't taken yet.
#[derive(Default, Serialize, Deserialize)]
struct Queue {
    #[serde(default)]
    waiting: BTreeMap<Service, Vec<Track>>,
}

impl Queue {
    fn path() -> Option<PathBuf> {
        let dirs = project_dirs()?;
        let dir = dirs.state_dir().unwrap_or(dirs.data_local_dir());
        Some(dir.join("scrobbles.json"))
    }

    fn load() -> Self {
        let Some(text) = Self::path().and_then(|p| std::fs::read_to_string(p).ok()) else {
            return Self::default();
        };
        serde_json::from_str(&text)
            .inspect_err(|e| tracing::warn!(error = %e, "ignoring unreadable scrobble queue"))
            .unwrap_or_default()
    }

    fn save(&self) {
        let Some(path) = Self::path() else {
            return;
        };
        let text = serde_json::to_string(self).unwrap_or_default();
        if let Err(e) = write_atomic(&path, &text) {
            tracing::warn!(error = %e, "could not save the scrobble queue");
        }
    }

    fn push(&mut self, service: Service, track: Track) {
        let waiting = self.waiting.entry(service).or_default();
        waiting.push(track);
        if waiting.len() > MOST_WAITING {
            let over = waiting.len() - MOST_WAITING;
            waiting.drain(..over);
        }
    }
}

/// Why a service didn't take what was sent.
#[derive(Debug)]
enum Failure {
    /// Couldn't be reached, or busy: try again later.
    Later(String),
    /// The credential's no good.
    Rejected(String),
    /// It won't ever take these plays: they're dropped.
    Refused(String),
}

struct Worker {
    queue: Queue,
    accounts: Accounts,
    rejected: Arc<[AtomicBool; 2]>,
    /// When each service that failed is tried again, and the wait after
    /// that.
    retry: BTreeMap<Service, (Instant, Duration)>,
    agent: ureq::Agent,
}

impl Worker {
    fn run(&mut self, rx: mpsc::Receiver<Message>) {
        self.forget_unused();
        self.send_waiting();
        loop {
            let message = match self.retry.values().map(|(at, _)| *at).min() {
                Some(at) => match rx.recv_timeout(at.saturating_duration_since(Instant::now())) {
                    Ok(m) => Some(m),
                    Err(RecvTimeoutError::Timeout) => None,
                    Err(RecvTimeoutError::Disconnected) => return,
                },
                None => match rx.recv() {
                    Ok(m) => Some(m),
                    Err(_) => return,
                },
            };
            match message {
                Some(Message::Accounts(accounts)) => {
                    if accounts == self.accounts {
                        continue;
                    }
                    for service in Service::ALL {
                        if accounts.credential(service) != self.accounts.credential(service) {
                            self.rejected[service as usize].store(false, Ordering::Relaxed);
                            self.retry.remove(&service);
                        }
                    }
                    self.accounts = accounts;
                    self.forget_unused();
                }
                Some(Message::NowPlaying(track)) => {
                    self.now_playing(&track);
                    continue;
                }
                Some(Message::Played(track)) => {
                    for service in Service::ALL {
                        if self.accounts.credential(service).is_some() {
                            self.queue.push(service, track.clone());
                        }
                    }
                    self.queue.save();
                }
                None => {}
            }
            self.send_waiting();
        }
    }

    /// Plays waiting for a service no longer scrobbled to are dropped, so
    /// turning scrobbling back on doesn't send old ones.
    fn forget_unused(&mut self) {
        let before = self.queue.waiting.len();
        let accounts = &self.accounts;
        self.queue
            .waiting
            .retain(|s, w| accounts.credential(*s).is_some() && !w.is_empty());
        if self.queue.waiting.len() != before {
            self.queue.save();
        }
    }

    fn usable(&self, service: Service) -> Option<String> {
        if self.rejected[service as usize].load(Ordering::Relaxed) {
            return None;
        }
        self.accounts.credential(service).map(str::to_owned)
    }

    fn now_playing(&mut self, track: &Track) {
        for service in Service::ALL {
            let Some(credential) = self.usable(service) else {
                continue;
            };
            let sent = match service {
                Service::ListenBrainz => {
                    listenbrainz_submit(&self.agent, &credential, "playing_now", &[track])
                }
                Service::LibreFm => librefm_now_playing(&self.agent, &credential, track),
            };
            if let Err(failure) = sent {
                self.failed(service, failure, false);
            }
        }
    }

    /// Send each service the plays waiting for it, unless it's waiting to
    /// be tried again.
    fn send_waiting(&mut self) {
        let now = Instant::now();
        for service in Service::ALL {
            if self.retry.get(&service).is_some_and(|(at, _)| *at > now) {
                continue;
            }
            let Some(credential) = self.usable(service) else {
                continue;
            };
            loop {
                let batch = match service {
                    Service::ListenBrainz => LISTENBRAINZ_BATCH,
                    Service::LibreFm => LIBREFM_BATCH,
                };
                let Some(waiting) = self.queue.waiting.get(&service).filter(|w| !w.is_empty())
                else {
                    self.retry.remove(&service);
                    break;
                };
                let tracks: Vec<&Track> = waiting.iter().take(batch).collect();
                let count = tracks.len();
                let sent = match service {
                    Service::ListenBrainz => {
                        let kind = if count == 1 { "single" } else { "import" };
                        listenbrainz_submit(&self.agent, &credential, kind, &tracks)
                    }
                    Service::LibreFm => librefm_scrobble(&self.agent, &credential, &tracks),
                };
                match sent {
                    Ok(()) => {
                        tracing::debug!(?service, count, "scrobbled");
                        self.take(service, count);
                    }
                    Err(failure) => {
                        let refused = matches!(failure, Failure::Refused(_));
                        self.failed(service, failure, true);
                        if refused {
                            self.take(service, count);
                            continue;
                        }
                        break;
                    }
                }
            }
        }
    }

    /// The first `count` plays waiting for `service` are done with.
    fn take(&mut self, service: Service, count: usize) {
        if let Some(waiting) = self.queue.waiting.get_mut(&service) {
            waiting.drain(..count.min(waiting.len()));
            if waiting.is_empty() {
                self.queue.waiting.remove(&service);
            }
        }
        self.queue.save();
    }

    fn failed(&mut self, service: Service, failure: Failure, scrobbling: bool) {
        match failure {
            Failure::Later(e) => {
                tracing::info!(?service, error = %e, "can't scrobble for now");
                if scrobbling {
                    let wait = self
                        .retry
                        .get(&service)
                        .map_or(FIRST_RETRY, |(_, w)| (*w * 2).min(LONGEST_RETRY));
                    self.retry.insert(service, (Instant::now() + wait, wait));
                }
            }
            Failure::Rejected(e) => {
                tracing::warn!(?service, error = %e, "scrobbling credential turned down");
                self.rejected[service as usize].store(true, Ordering::Relaxed);
                self.retry.remove(&service);
            }
            Failure::Refused(e) => {
                tracing::warn!(?service, error = %e, "plays refused; dropping them");
            }
        }
    }
}

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(30)))
        .build()
        .new_agent()
}

fn user_agent() -> String {
    format!("Bloom/{}", env!("CARGO_PKG_VERSION"))
}

// ListenBrainz

/// One listen, as ListenBrainz takes it ("playing now" has no time).
fn listenbrainz_listen(track: &Track, playing_now: bool) -> Value {
    let mut info = serde_json::Map::new();
    info.insert("media_player".into(), "Bloom".into());
    info.insert("submission_client".into(), "Bloom".into());
    info.insert(
        "submission_client_version".into(),
        env!("CARGO_PKG_VERSION").into(),
    );
    if track.duration > 0 {
        info.insert("duration_ms".into(), (track.duration * 1000).into());
    }
    if let Some(n) = track.number {
        info.insert("tracknumber".into(), n.into());
    }
    if let Some(a) = &track.album_artist {
        info.insert("albumartist".into(), a.clone().into());
    }
    let mut metadata = json!({
        "artist_name": track.artist,
        "track_name": track.title,
        "additional_info": info,
    });
    if !track.album.is_empty() {
        metadata["release_name"] = track.album.clone().into();
    }
    let mut listen = json!({ "track_metadata": metadata });
    if !playing_now {
        listen["listened_at"] = track.started.into();
    }
    listen
}

fn listenbrainz_submit(
    agent: &ureq::Agent,
    token: &str,
    kind: &str,
    tracks: &[&Track],
) -> Result<(), Failure> {
    let playing_now = kind == "playing_now";
    let body = json!({
        "listen_type": kind,
        "payload": tracks
            .iter()
            .map(|t| listenbrainz_listen(t, playing_now))
            .collect::<Vec<_>>(),
    });
    match agent
        .post(LISTENBRAINZ_API)
        .header("Authorization", format!("Token {token}"))
        .header("User-Agent", user_agent())
        .send_json(&body)
    {
        Ok(_) => Ok(()),
        Err(ureq::Error::StatusCode(401)) => Err(Failure::Rejected("token not accepted".into())),
        Err(ureq::Error::StatusCode(code @ 400..=499)) if code != 408 && code != 429 => {
            Err(Failure::Refused(format!("HTTP {code}")))
        }
        Err(e) => Err(Failure::Later(e.to_string())),
    }
}

// Libre.fm (Last.fm's API)

/// `params` signed as Last.fm's API asks: every parameter's name and value
/// in name order, then the secret, through MD5.
fn librefm_sign(params: &mut Vec<(String, String)>, (key, secret): (&str, &str)) {
    params.push(("api_key".into(), key.into()));
    params.sort();
    let mut hash = Md5::new();
    for (name, value) in params.iter() {
        hash.update(name.as_bytes());
        hash.update(value.as_bytes());
    }
    hash.update(secret.as_bytes());
    let signature = hash.finalize().iter().map(|b| format!("{b:02x}")).collect();
    params.push(("api_sig".into(), signature));
    params.push(("format".into(), "json".into()));
}

/// A signed call to Libre.fm's API; its answer, or what went wrong. Errors
/// come back as `{"error": n, "message": …}`, usually with HTTP 200.
fn librefm_call(
    agent: &ureq::Agent,
    mut params: Vec<(String, String)>,
) -> Result<Value, (Option<u64>, String)> {
    let Some(account) = LIBREFM_ACCOUNT else {
        // Error 10: invalid API key.
        return Err((Some(10), "this build has no Libre.fm API key".into()));
    };
    librefm_sign(&mut params, account);
    librefm_wait_turn();
    let answer = agent
        .post(LIBREFM_API)
        .header("User-Agent", user_agent())
        .send_form(params.iter().map(|(k, v)| (k.as_str(), v.as_str())));
    let mut answer = match answer {
        Ok(a) => a,
        Err(e) => return Err((None, e.to_string())),
    };
    let value: Value = answer
        .body_mut()
        .read_json()
        .map_err(|e| (None, e.to_string()))?;
    match value.get("error").and_then(Value::as_u64) {
        Some(code) => {
            let message = value
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or_default();
            Err((Some(code), format!("error {code}: {message}")))
        }
        None => Ok(value),
    }
}

/// Wait until it's [`LIBREFM_GAP`] since the last call to Libre.fm.
fn librefm_wait_turn() {
    static LAST: std::sync::Mutex<Option<Instant>> = std::sync::Mutex::new(None);
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(at) = *last {
        std::thread::sleep((at + LIBREFM_GAP).saturating_duration_since(Instant::now()));
    }
    *last = Some(Instant::now());
}

/// What a Libre.fm error means for the plays sent.
fn librefm_failure((code, message): (Option<u64>, String)) -> Failure {
    match code {
        // Couldn't be reached, offline, busy, rate limited.
        None | Some(11 | 16 | 29) => Failure::Later(message),
        // Session or API key no good, or suspended.
        Some(4 | 9 | 10 | 26) => Failure::Rejected(message),
        _ => Failure::Refused(message),
    }
}

/// The parameters describing `track` (as `artist[i]` etc. when `i` is
/// given, for a batch).
fn librefm_track(params: &mut Vec<(String, String)>, track: &Track, i: Option<usize>) {
    let name = |n: &str| match i {
        Some(i) => format!("{n}[{i}]"),
        None => n.to_string(),
    };
    params.push((name("artist"), track.artist.clone()));
    params.push((name("track"), track.title.clone()));
    if !track.album.is_empty() {
        params.push((name("album"), track.album.clone()));
    }
    if let Some(a) = &track.album_artist {
        params.push((name("albumArtist"), a.clone()));
    }
    if let Some(n) = track.number {
        params.push((name("trackNumber"), n.to_string()));
    }
    if track.duration > 0 {
        params.push((name("duration"), track.duration.to_string()));
    }
}

fn librefm_now_playing(agent: &ureq::Agent, session: &str, track: &Track) -> Result<(), Failure> {
    let mut params = vec![
        ("method".into(), "track.updateNowPlaying".into()),
        ("sk".into(), session.into()),
    ];
    librefm_track(&mut params, track, None);
    librefm_call(agent, params)
        .map(drop)
        .map_err(librefm_failure)
}

fn librefm_scrobble(agent: &ureq::Agent, session: &str, tracks: &[&Track]) -> Result<(), Failure> {
    let mut params = vec![
        ("method".into(), "track.scrobble".into()),
        ("sk".into(), session.into()),
    ];
    for (i, track) in tracks.iter().enumerate() {
        librefm_track(&mut params, track, Some(i));
        params.push((format!("timestamp[{i}]"), track.started.to_string()));
    }
    librefm_call(agent, params)
        .map(drop)
        .map_err(librefm_failure)
}

/// Signing in to Libre.fm: Bloom asks for a token, the user allows it on
/// Libre.fm's site, then the token is swapped for a session key. Each step
/// blocks: call them off the UI thread.
pub mod librefm {
    use super::*;

    /// A token for the user to allow, and the page where they do.
    pub fn begin() -> Result<(String, String), String> {
        let answer = librefm_call(&agent(), vec![("method".into(), "auth.getToken".into())])
            .map_err(|(_, e)| e)?;
        let token = answer
            .get("token")
            .and_then(Value::as_str)
            .ok_or("no token in Libre.fm's answer")?
            .to_string();
        let key = LIBREFM_ACCOUNT.map_or("", |(key, _)| key);
        let url = format!("{LIBREFM_AUTH}?api_key={key}&token={token}");
        Ok((token, url))
    }

    pub enum Session {
        /// The user's name and session key.
        Ready { user: String, key: String },
        /// Not allowed yet.
        Waiting,
    }

    /// The session for `token`, once the user has allowed it.
    pub fn session(token: &str) -> Result<Session, String> {
        let params = vec![
            ("method".into(), "auth.getSession".into()),
            ("token".into(), token.into()),
        ];
        match librefm_call(&agent(), params) {
            Ok(answer) => {
                let session = answer.get("session").ok_or("no session in the answer")?;
                let field = |name| {
                    session
                        .get(name)
                        .and_then(Value::as_str)
                        .map(str::to_owned)
                        .ok_or(format!("no {name} in the answer"))
                };
                Ok(Session::Ready {
                    user: field("name")?,
                    key: field("key")?,
                })
            }
            // Not authorised yet; rate limited, or a moment's trouble
            // reaching it: asked again.
            Err((None | Some(11 | 14 | 16 | 29), _)) => Ok(Session::Waiting),
            Err((_, e)) => Err(e),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track() -> Track {
        Track {
            artist: "Artist".into(),
            title: "Song".into(),
            album: "Album".into(),
            album_artist: Some("Various".into()),
            number: Some(3),
            duration: 241,
            started: 1_800_000_000,
        }
    }

    #[test]
    fn signature_follows_lastfm() {
        let mut params = vec![("method".to_string(), "auth.getToken".to_string())];
        librefm_sign(&mut params, ("KEY", "SECRET"));
        let sig = &params.iter().find(|(k, _)| k == "api_sig").unwrap().1;
        // md5("api_key" KEY "methodauth.getToken" SECRET), as checked by
        // Libre.fm itself.
        let mut hash = Md5::new();
        hash.update("api_keyKEYmethodauth.getTokenSECRET");
        let want: String = hash.finalize().iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(sig, &want);
        // `format` isn't signed, but is sent.
        assert!(params.iter().any(|(k, v)| k == "format" && v == "json"));
    }

    #[test]
    fn batch_parameters_are_numbered() {
        let mut params = Vec::new();
        librefm_track(&mut params, &track(), Some(2));
        assert!(params.contains(&("artist[2]".into(), "Artist".into())));
        assert!(params.contains(&("albumArtist[2]".into(), "Various".into())));
        assert!(params.contains(&("duration[2]".into(), "241".into())));
    }

    #[test]
    fn listenbrainz_listens() {
        let listen = listenbrainz_listen(&track(), false);
        assert_eq!(listen["listened_at"], 1_800_000_000);
        assert_eq!(listen["track_metadata"]["release_name"], "Album");
        assert_eq!(
            listen["track_metadata"]["additional_info"]["duration_ms"],
            241_000
        );
        assert!(
            listenbrainz_listen(&track(), true)
                .get("listened_at")
                .is_none()
        );
    }

    #[test]
    fn queue_keeps_the_newest() {
        let mut q = Queue::default();
        for i in 0..MOST_WAITING + 5 {
            let mut t = track();
            t.started = i as i64;
            q.push(Service::LibreFm, t);
        }
        let waiting = &q.waiting[&Service::LibreFm];
        assert_eq!(waiting.len(), MOST_WAITING);
        assert_eq!(waiting[0].started, 5);
    }

    /// Signed calls really reach Libre.fm: a token, not yet allowed.
    #[test]
    #[ignore = "uses the network"]
    fn librefm_live_sign_in() {
        let (token, url) = librefm::begin().unwrap();
        assert!(url.contains(&token));
        assert!(matches!(
            librefm::session(&token).unwrap(),
            librefm::Session::Waiting
        ));
        // An unknown session is turned down, not retried.
        let sent = librefm_now_playing(&agent(), "not-a-session", &track());
        assert!(matches!(sent, Err(Failure::Rejected(_))), "{sent:?}");
    }

    #[test]
    fn libre_errors() {
        assert!(matches!(
            librefm_failure((None, String::new())),
            Failure::Later(_)
        ));
        assert!(matches!(
            librefm_failure((Some(9), String::new())),
            Failure::Rejected(_)
        ));
        assert!(matches!(
            librefm_failure((Some(6), String::new())),
            Failure::Refused(_)
        ));
    }
}
