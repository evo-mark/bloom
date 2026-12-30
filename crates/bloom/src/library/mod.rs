//! The music library: every audio file in the folders from Settings →
//! Audio, grouped into albums and artists with their art, for the Music
//! tab.
//!
//! Everything happens off the UI thread:
//! - the **library thread** owns the index ([`Store`]) and decides what to
//!   do; it never reads files itself;
//! - **scans** list folders and read tags on worker threads (tags in
//!   parallel, with rayon) and send back what they found;
//! - a **file watcher** reports changes in the folders, which are scanned
//!   again once they've settled;
//! - art is found in two stages: covers and pictures already on disk (in
//!   the folders, the files or the cache) are looked for in parallel, with
//!   their thumbnails; whatever's still missing then goes to the
//!   **download thread**, which asks TheAudioDB one request at a time.
//!   Art on disk never waits behind downloads.
//!
//! The UI is sent [`Event`]s: a fresh [`Snapshot`] when the library changes
//! and a [`Status`] while work is under way. Commands to it never wait.

mod sort;
mod store;

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

use notify::{EventKind, RecursiveMode, Watcher};
use rayon::prelude::*;

use crate::album_art::{AlbumArt, AlbumId};
use crate::audio_files;
#[cfg(test)]
pub use sort::sort_key;
pub use store::{AlbumEntry, ArtistEntry, Snapshot, Track, TrackEntry};

/// The tags of an audio file (in the library or not), if it can be read.
/// Blocks: call it off the UI thread.
pub fn read_tags(path: &std::path::Path) -> Option<Track> {
    let stamp = store::FileStamp::of(path)?;
    Some(store::read_track(path, stamp, None))
}
use store::{FileStamp, Store};

/// Changes settle for this long before they're scanned.
const SETTLE: Duration = Duration::from_millis(1000);
/// How often the library thread looks at the time when nothing arrives.
const TICK: Duration = Duration::from_millis(250);
/// While busy, the Music tab is sent a new snapshot at most this often.
const PUBLISH_EVERY: Duration = Duration::from_secs(1);
/// While busy, the index is saved at most this often.
const SAVE_EVERY: Duration = Duration::from_secs(30);

/// What's going on in the background, for the progress bar.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Status {
    /// Looking through the folders for files.
    pub listing: bool,
    /// Files read so far, of how many (while reading tags).
    pub reading: Option<(usize, usize)>,
    /// Albums and artists looked for art on disk so far, of how many.
    pub art: Option<(usize, usize)>,
    /// Albums and artists looked for on TheAudioDB so far, of how many.
    pub downloading: Option<(usize, usize)>,
}

impl Status {
    pub fn busy(&self) -> bool {
        self.listing || self.reading.is_some() || self.art.is_some() || self.downloading.is_some()
    }

    /// How far along, 0 ..= 1; `None` when it can't be told (listing).
    pub fn progress(&self) -> Option<f32> {
        let (done, total) = self.reading.or(self.art).or(self.downloading)?;
        Some(if total == 0 {
            1.0
        } else {
            done as f32 / total as f32
        })
    }
}

/// From the library to the UI.
#[derive(Debug, Clone)]
pub enum Event {
    Snapshot(Arc<Snapshot>),
    Status(Status),
}

/// A running library. Dropping it stops the background threads.
pub struct Library {
    tx: Sender<Msg>,
}

impl Library {
    /// Start indexing `folders` (showing all but the `hidden` file types
    /// and `hidden_files`, and with `ignore_duplicates` one copy of a song;
    /// downloading art if `online`). Events go to `events`.
    pub fn start(
        folders: Vec<PathBuf>,
        hidden: Vec<String>,
        hidden_files: Vec<PathBuf>,
        ignore_duplicates: bool,
        online: bool,
        events: async_channel::Sender<Event>,
    ) -> Self {
        let library = Self::start_at(index_path(), folders, hidden, online, events);
        library.set_hidden_files(hidden_files);
        library.set_ignore_duplicates(ignore_duplicates);
        library
    }

    /// [`start`](Self::start), keeping the index at `index`.
    fn start_at(
        index: Option<PathBuf>,
        folders: Vec<PathBuf>,
        hidden: Vec<String>,
        online: bool,
        events: async_channel::Sender<Event>,
    ) -> Self {
        let (tx, rx) = mpsc::channel();
        let worker_tx = tx.clone();
        let spawned = std::thread::Builder::new()
            .name("bloom-library".into())
            .spawn(move || {
                Worker::new(index, folders, hidden, online, events, worker_tx).run(rx);
            });
        if let Err(e) = spawned {
            tracing::error!(error = %e, "couldn't start the music library");
        }
        Self { tx }
    }

    pub fn set_folders(&self, folders: Vec<PathBuf>) {
        let _ = self.tx.send(Msg::Folders(folders));
    }

    pub fn set_hidden_extensions(&self, hidden: Vec<String>) {
        let _ = self.tx.send(Msg::Hidden(hidden));
    }

    /// Leave these songs out of what's shown ("Hide from library").
    pub fn set_hidden_files(&self, files: Vec<PathBuf>) {
        let _ = self.tx.send(Msg::HiddenFiles(files.into_iter().collect()));
    }

    pub fn set_ignore_duplicates(&self, ignore: bool) {
        let _ = self.tx.send(Msg::IgnoreDuplicates(ignore));
    }

    pub fn set_online(&self, online: bool) {
        let _ = self.tx.send(Msg::Online(online));
    }

    /// Show `art` (a picture kept by [`crate::album_art::keep_custom`], and
    /// its thumbnail) for `owner` in place of the art found; `None` goes
    /// back to the art found.
    pub fn set_custom_art(&self, owner: ArtOwner, art: Option<(PathBuf, Option<PathBuf>)>) {
        let _ = self.tx.send(Msg::CustomArt { owner, art });
    }
}

impl Drop for Library {
    fn drop(&mut self) {
        let _ = self.tx.send(Msg::Quit);
    }
}

/// What art is shown for: an album or an artist, by key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ArtOwner {
    Album(String),
    Artist(String),
}

/// To the library thread.
enum Msg {
    /// Art chosen by the user for `owner`, or `None` for the art found.
    CustomArt {
        owner: ArtOwner,
        art: Option<(PathBuf, Option<PathBuf>)>,
    },
    Folders(Vec<PathBuf>),
    Hidden(Vec<String>),
    HiddenFiles(HashSet<PathBuf>),
    IgnoreDuplicates(bool),
    Online(bool),
    /// Paths the watcher saw change.
    Changed(Vec<PathBuf>),
    /// A scan's findings: the audio files under `roots` (anything else
    /// indexed under them is gone).
    Listed {
        generation: u64,
        roots: Vec<PathBuf>,
        files: Vec<(PathBuf, FileStamp)>,
    },
    /// A file's tags.
    Read {
        generation: u64,
        path: PathBuf,
        track: Track,
    },
    /// Art found (or not) for `job`: the image and its thumbnail.
    Art {
        stage: ArtStage,
        job: ArtJob,
        art: Option<(PathBuf, Option<PathBuf>)>,
    },
    Quit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ArtStage {
    /// Looked for on disk.
    Local,
    /// Looked for on TheAudioDB.
    Download,
}

/// An album or artist to find art for.
#[derive(Debug, Clone)]
struct ArtJob {
    /// Order asked in (downloads go in this order: newest albums first,
    /// then artists).
    rank: u64,
    target: ArtTarget,
}

#[derive(Debug, Clone)]
enum ArtTarget {
    Album {
        key: String,
        id: AlbumId,
        sample: PathBuf,
    },
    Artist {
        key: String,
        name: String,
    },
}

struct Worker {
    store: Store,
    store_path: Option<PathBuf>,
    folders: Vec<PathBuf>,
    hidden: Vec<String>,
    /// Songs hidden one by one.
    hidden_files: HashSet<PathBuf>,
    ignore_duplicates: bool,
    online: bool,
    events: async_channel::Sender<Event>,
    tx: Sender<Msg>,
    /// Bumped when the folders change: older scans' results are dropped.
    generation: u64,
    watcher: Option<notify::RecommendedWatcher>,
    /// Changed paths waiting to settle, and since when.
    changed: HashSet<PathBuf>,
    changed_at: Instant,
    /// Scans listing folders now.
    listing: usize,
    /// Tags read, of how many asked for.
    reading: (usize, usize),
    /// Whether the download thread may use the network.
    online_flag: Arc<AtomicBool>,
    downloads: Option<Sender<ArtJob>>,
    /// Art looked for on disk, of how many (since that was last idle).
    art: (usize, usize),
    /// Not on disk: to download once the look on disk is done.
    to_download: Vec<ArtJob>,
    /// Downloads done, of how many (since the download thread was idle).
    downloading: (usize, usize),
    /// Albums and artists already looked for this run.
    art_asked: HashSet<String>,
    /// Next [`ArtJob::rank`].
    art_rank: u64,
    status: Status,
    /// The snapshot is out of date, and since when it was last sent.
    stale: bool,
    published: Instant,
    unsaved: bool,
    saved: Instant,
}

impl Worker {
    fn new(
        store_path: Option<PathBuf>,
        folders: Vec<PathBuf>,
        hidden: Vec<String>,
        online: bool,
        events: async_channel::Sender<Event>,
        tx: Sender<Msg>,
    ) -> Self {
        let store = store_path.as_deref().map(Store::load).unwrap_or_default();
        Self {
            store,
            store_path,
            folders,
            hidden,
            hidden_files: HashSet::new(),
            ignore_duplicates: false,
            online,
            events,
            tx,
            generation: 0,
            watcher: None,
            changed: HashSet::new(),
            changed_at: Instant::now(),
            listing: 0,
            reading: (0, 0),
            online_flag: Arc::new(AtomicBool::new(online)),
            downloads: None,
            art: (0, 0),
            to_download: Vec::new(),
            downloading: (0, 0),
            art_asked: HashSet::new(),
            art_rank: 0,
            status: Status::default(),
            stale: true,
            published: Instant::now(),
            unsaved: false,
            saved: Instant::now(),
        }
    }

    fn run(mut self, rx: Receiver<Msg>) {
        self.downloads = start_download_thread(self.online_flag.clone(), self.tx.clone());
        // What was indexed last time, at once; then look for changes.
        self.store.keep_only(&self.folders);
        self.publish();
        self.watch();
        self.scan_all();
        loop {
            match rx.recv_timeout(TICK) {
                Ok(Msg::Quit) | Err(RecvTimeoutError::Disconnected) => break,
                Ok(msg) => self.handle(msg),
                Err(RecvTimeoutError::Timeout) => {}
            }
            self.housekeeping();
        }
        if self.unsaved {
            self.save();
        }
    }

    fn handle(&mut self, msg: Msg) {
        match msg {
            Msg::Folders(folders) => {
                if folders != self.folders {
                    self.folders = folders;
                    self.generation += 1;
                    self.reading = (0, 0);
                    self.changed.clear();
                    self.store.keep_only(&self.folders);
                    self.stale = true;
                    self.unsaved = true;
                    self.watch();
                    self.scan_all();
                }
            }
            Msg::Hidden(hidden) => {
                self.hidden = hidden;
                self.stale = true;
                self.publish();
            }
            Msg::HiddenFiles(files) => {
                if files != self.hidden_files {
                    self.hidden_files = files;
                    self.stale = true;
                    self.publish();
                }
            }
            Msg::IgnoreDuplicates(ignore) => {
                if ignore != self.ignore_duplicates {
                    self.ignore_duplicates = ignore;
                    self.stale = true;
                    self.publish();
                }
            }
            Msg::Online(online) => {
                if online != self.online {
                    self.online = online;
                    // Downloads already queued are skipped when offline.
                    self.online_flag.store(online, Ordering::Relaxed);
                    if online {
                        // Ask again for what wasn't found offline.
                        self.art_asked.clear();
                        self.find_missing_art();
                    }
                }
            }
            Msg::Changed(paths) => {
                if self.changed.is_empty() {
                    self.changed_at = Instant::now();
                }
                self.changed.extend(paths);
            }
            Msg::Listed {
                generation,
                roots,
                files,
            } => {
                self.listing = self.listing.saturating_sub(1);
                if generation == self.generation {
                    self.listed(&roots, files);
                }
            }
            Msg::Read {
                generation,
                path,
                track,
            } => {
                if generation == self.generation {
                    self.reading.0 += 1;
                    if self.store.tracks.get(&path) != Some(&track) {
                        self.store.tracks.insert(path, track);
                        self.stale = true;
                        self.unsaved = true;
                    }
                    if self.reading.0 >= self.reading.1 {
                        self.reading = (0, 0);
                        self.find_missing_art();
                    }
                }
            }
            Msg::Art { stage, job, art } => {
                let found = art.is_some();
                if let Some((art, thumbnail)) = art {
                    if let Some(thumbnail) = thumbnail {
                        self.store.thumbnails.insert(art.clone(), thumbnail);
                    }
                    let (map, key) = match &job.target {
                        ArtTarget::Album { key, .. } => (&mut self.store.album_art, key),
                        ArtTarget::Artist { key, .. } => (&mut self.store.artist_art, key),
                    };
                    if map.get(key) != Some(&art) {
                        map.insert(key.clone(), art);
                        self.stale = true;
                        self.unsaved = true;
                    }
                }
                match stage {
                    ArtStage::Local => {
                        self.art.0 += 1;
                        if !found && self.online {
                            self.to_download.push(job);
                        }
                        if self.art.0 >= self.art.1 {
                            self.art = (0, 0);
                            self.start_downloads();
                        }
                    }
                    ArtStage::Download => {
                        self.downloading.0 += 1;
                        if self.downloading.0 >= self.downloading.1 {
                            self.downloading = (0, 0);
                        }
                    }
                }
            }
            Msg::CustomArt { owner, art } => {
                let (map, key) = match owner {
                    ArtOwner::Album(key) => (&mut self.store.album_art_custom, key),
                    ArtOwner::Artist(key) => (&mut self.store.artist_art_custom, key),
                };
                let old = match art {
                    Some((art, thumbnail)) => {
                        if let Some(thumbnail) = thumbnail {
                            self.store.thumbnails.insert(art.clone(), thumbnail);
                        }
                        map.insert(key, art)
                    }
                    None => map.remove(&key),
                };
                if let Some(old) = old {
                    self.store.thumbnails.remove(&old);
                    crate::album_art::forget_custom(&old);
                }
                self.stale = true;
                self.unsaved = true;
                self.publish();
            }
            Msg::Quit => {}
        }
    }

    /// Settled changes are scanned; the UI and the file on disk are kept up
    /// to date.
    fn housekeeping(&mut self) {
        if !self.changed.is_empty() && self.changed_at.elapsed() >= SETTLE {
            let paths: Vec<PathBuf> = self.changed.drain().collect();
            self.scan_changed(paths);
        }
        let status = Status {
            listing: self.listing > 0,
            reading: (self.reading.1 > 0).then_some(self.reading),
            art: (self.art.1 > 0).then_some(self.art),
            downloading: (self.downloading.1 > 0).then_some(self.downloading),
        };
        if status != self.status {
            self.status = status;
            let _ = self.events.try_send(Event::Status(status));
        }
        let busy = status.busy();
        if self.stale && (!busy || self.published.elapsed() >= PUBLISH_EVERY) {
            self.publish();
        }
        if self.unsaved && (!busy || self.saved.elapsed() >= SAVE_EVERY) {
            self.save();
        }
    }

    fn publish(&mut self) {
        let snapshot =
            self.store
                .snapshot_without(&self.hidden, &self.hidden_files, self.ignore_duplicates);
        let _ = self.events.try_send(Event::Snapshot(Arc::new(snapshot)));
        self.stale = false;
        self.published = Instant::now();
    }

    fn save(&mut self) {
        if let Some(path) = &self.store_path {
            self.store.save(path);
        }
        self.unsaved = false;
        self.saved = Instant::now();
    }

    /// Watch the folders (and everything in them) for changes.
    fn watch(&mut self) {
        self.watcher = None;
        if self.folders.is_empty() {
            return;
        }
        let tx = self.tx.clone();
        let watcher =
            notify::recommended_watcher(move |event: notify::Result<notify::Event>| match event {
                Ok(event) if matters(&event.kind) => {
                    let paths: Vec<PathBuf> = event
                        .paths
                        .into_iter()
                        .filter(|p| worth_scanning(p))
                        .collect();
                    if !paths.is_empty() {
                        let _ = tx.send(Msg::Changed(paths));
                    }
                }
                Ok(_) => {}
                Err(e) => tracing::debug!(error = %e, "music folder watcher"),
            });
        let mut watcher = match watcher {
            Ok(w) => w,
            Err(e) => {
                tracing::warn!(error = %e, "can't watch the music folders for changes");
                return;
            }
        };
        for folder in &self.folders {
            if let Err(e) = watcher.watch(folder, RecursiveMode::Recursive) {
                tracing::warn!(error = %e, folder = %folder.display(), "can't watch a music folder");
            }
        }
        self.watcher = Some(watcher);
    }

    /// Look through every folder.
    fn scan_all(&mut self) {
        self.listing += 1;
        let (tx, generation, roots) = (self.tx.clone(), self.generation, self.folders.clone());
        spawn("bloom-library-scan", move || {
            let files = stamped(audio_files::scan(&roots));
            let _ = tx.send(Msg::Listed {
                generation,
                roots,
                files,
            });
        });
    }

    /// Look at paths that changed: folders (new, or moved in) are looked
    /// through, files read, and anything gone forgotten.
    fn scan_changed(&mut self, paths: Vec<PathBuf>) {
        self.listing += 1;
        let (tx, generation) = (self.tx.clone(), self.generation);
        spawn("bloom-library-scan", move || {
            let mut roots = Vec::new();
            let mut files = Vec::new();
            for path in paths {
                if path.is_dir() {
                    files.extend(audio_files::scan(std::slice::from_ref(&path)));
                    roots.push(path);
                } else if path.exists() {
                    files.push(path);
                } else {
                    roots.push(path); // gone: as is everything under it
                }
            }
            let files = stamped(files);
            let _ = tx.send(Msg::Listed {
                generation,
                roots,
                files,
            });
        });
    }

    /// A scan's findings: forget what's gone, read what's new or changed.
    fn listed(&mut self, roots: &[PathBuf], files: Vec<(PathBuf, FileStamp)>) {
        let found: HashSet<&Path> = files.iter().map(|(p, _)| p.as_path()).collect();
        let before = self.store.tracks.len();
        self.store.tracks.retain(|path, _| {
            found.contains(path.as_path()) || !roots.iter().any(|r| path.starts_with(r))
        });
        if self.store.tracks.len() != before {
            self.stale = true;
            self.unsaved = true;
        }
        let to_read: Vec<(PathBuf, FileStamp, Option<i64>)> = files
            .into_iter()
            .filter(|(path, _)| self.folders.iter().any(|f| path.starts_with(f)))
            .filter_map(|(path, stamp)| match self.store.tracks.get(&path) {
                Some(t) if t.size == stamp.size && t.modified == stamp.modified => None,
                known => {
                    let added = known.map(|t| t.added);
                    Some((path, stamp, added))
                }
            })
            .collect();
        if to_read.is_empty() {
            if self.reading.1 == 0 {
                self.find_missing_art();
            }
            return;
        }
        self.reading.1 += to_read.len();
        let (tx, generation) = (self.tx.clone(), self.generation);
        spawn("bloom-library-tags", move || {
            to_read
                .into_par_iter()
                .for_each_with(tx, |tx, (path, stamp, added)| {
                    let track = store::read_track(&path, stamp, added);
                    let _ = tx.send(Msg::Read {
                        generation,
                        path,
                        track,
                    });
                });
        });
    }

    /// Look on disk for art for every album and artist without any that
    /// hasn't been looked for yet (in parallel, on worker threads). What
    /// isn't found is downloaded afterwards, if allowed.
    fn find_missing_art(&mut self) {
        let snapshot = self.store.snapshot(&[]);
        let mut jobs = Vec::new();
        // Albums first, newest first: their covers also stand in for
        // artist pictures.
        let mut albums: Vec<&AlbumEntry> = snapshot
            .albums
            .iter()
            .filter(|a| !self.store.album_art.contains_key(&a.key))
            .collect();
        albums.sort_by_key(|a| std::cmp::Reverse(a.added));
        for album in albums {
            if self.art_asked.insert(album.key.clone()) {
                jobs.push(ArtTarget::Album {
                    key: album.key.clone(),
                    id: AlbumId {
                        artist: album.artist.clone(),
                        album: album.title.clone(),
                    },
                    sample: album.sample.clone(),
                });
            }
        }
        for artist in &snapshot.artists {
            let ask_key = format!("artist:{}", artist.key);
            if !self.store.artist_art.contains_key(&artist.key) && self.art_asked.insert(ask_key) {
                jobs.push(ArtTarget::Artist {
                    key: artist.key.clone(),
                    name: artist.name.clone(),
                });
            }
        }
        if jobs.is_empty() {
            return;
        }
        let jobs: Vec<ArtJob> = jobs
            .into_iter()
            .map(|target| {
                self.art_rank += 1;
                ArtJob {
                    rank: self.art_rank,
                    target,
                }
            })
            .collect();
        self.art.1 += jobs.len();
        let tx = self.tx.clone();
        spawn("bloom-library-art", move || {
            let art = AlbumArt::new();
            jobs.into_par_iter().for_each_with(tx, |tx, job| {
                let found = art.as_ref().and_then(|art| {
                    let found = match &job.target {
                        ArtTarget::Album { id, sample, .. } => art.local_album(id, sample),
                        ArtTarget::Artist { name, .. } => art.local_artist(name),
                    };
                    with_thumbnail(art, found)
                });
                let _ = tx.send(Msg::Art {
                    stage: ArtStage::Local,
                    job,
                    art: found,
                });
            });
        });
    }

    /// Queue what wasn't found on disk for downloading, in the order it
    /// was asked for.
    fn start_downloads(&mut self) {
        let mut jobs = std::mem::take(&mut self.to_download);
        let (Some(downloads), true) = (&self.downloads, self.online) else {
            return;
        };
        jobs.sort_by_key(|j| j.rank);
        for job in jobs {
            if downloads.send(job).is_ok() {
                self.downloading.1 += 1;
            }
        }
    }
}

/// `found`, with a thumbnail of it.
fn with_thumbnail(art: &AlbumArt, found: Option<PathBuf>) -> Option<(PathBuf, Option<PathBuf>)> {
    found.map(|path| {
        let thumbnail = art.thumbnail(&path);
        (path, thumbnail)
    })
}

/// The download thread: one job at a time, as TheAudioDB allows a request
/// every two seconds. Jobs that arrive while `online` is off are answered
/// "not found" without asking.
fn start_download_thread(online: Arc<AtomicBool>, tx: Sender<Msg>) -> Option<Sender<ArtJob>> {
    let (jobs_tx, jobs) = mpsc::channel::<ArtJob>();
    let spawned = std::thread::Builder::new()
        .name("bloom-library-download".into())
        .spawn(move || {
            let art = AlbumArt::new();
            while let Ok(job) = jobs.recv() {
                let found = art
                    .as_ref()
                    .filter(|_| online.load(Ordering::Relaxed))
                    .and_then(|art| {
                        let found = match &job.target {
                            ArtTarget::Album { id, .. } => art.download_album(id),
                            ArtTarget::Artist { name, .. } => art.download_artist(name),
                        };
                        with_thumbnail(art, found)
                    });
                let msg = Msg::Art {
                    stage: ArtStage::Download,
                    job,
                    art: found,
                };
                if tx.send(msg).is_err() {
                    break;
                }
            }
        });
    match spawned {
        Ok(_) => Some(jobs_tx),
        Err(e) => {
            tracing::error!(error = %e, "couldn't start downloading album art");
            None
        }
    }
}

/// Run `job` on a thread of its own.
fn spawn(name: &str, job: impl FnOnce() + Send + 'static) {
    if let Err(e) = std::thread::Builder::new().name(name.into()).spawn(job) {
        tracing::error!(error = %e, "couldn't start a music library task");
    }
}

/// Each file with its size and times (in parallel: slow disks and network
/// folders answer slowly).
fn stamped(files: Vec<PathBuf>) -> Vec<(PathBuf, FileStamp)> {
    files
        .into_par_iter()
        .filter_map(|p| FileStamp::of(&p).map(|s| (p, s)))
        .collect()
}

/// A watcher event that may change the library (not files being read).
fn matters(kind: &EventKind) -> bool {
    use notify::event::{AccessKind, AccessMode};
    matches!(
        kind,
        EventKind::Create(_)
            | EventKind::Modify(_)
            | EventKind::Remove(_)
            | EventKind::Access(AccessKind::Close(AccessMode::Write))
    )
}

/// A changed path worth looking at: audio, a folder, or something gone
/// (which may have been either).
fn worth_scanning(path: &Path) -> bool {
    audio_files::audio_extension(path).is_some() || path.is_dir() || !path.exists()
}

/// Where the index is kept.
fn index_path() -> Option<PathBuf> {
    let dirs = crate::config::project_dirs()?;
    let dir = dirs.state_dir().unwrap_or(dirs.data_local_dir());
    Some(dir.join("library.json"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progress_follows_whatever_is_happening() {
        let mut s = Status::default();
        assert!(!s.busy());
        s.listing = true;
        assert_eq!(s.progress(), None, "listing: no idea how far");
        s.reading = Some((25, 100));
        assert_eq!(s.progress(), Some(0.25));
        s.reading = None;
        s.listing = false;
        s.art = Some((3, 4));
        assert!(s.busy());
        assert_eq!(s.progress(), Some(0.75));
        s.art = None;
        s.downloading = Some((1, 4));
        assert!(s.busy());
        assert_eq!(s.progress(), Some(0.25));
    }

    /// End to end on a real folder: files are found, a new one is noticed,
    /// a deleted one forgotten. (Tags are empty: files are named only.)
    #[test]
    fn indexes_and_watches_a_folder() {
        let dir = std::env::temp_dir().join(format!("bloom-library-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("Album")).unwrap();
        std::fs::write(dir.join("Album/1.flac"), b"x").unwrap();
        let (tx, rx) = async_channel::unbounded();
        // Offline, with its index in the test's folder: nothing of the
        // user's is touched.
        let index = Some(dir.join("state/library.json"));
        let library = Library::start_at(index, vec![dir.join("Album")], vec![], false, tx);
        let files = |want: usize| {
            let deadline = Instant::now() + Duration::from_secs(10);
            while Instant::now() < deadline {
                match rx.try_recv() {
                    Ok(Event::Snapshot(s)) if s.extensions.get("flac") == Some(&want) => {
                        return true;
                    }
                    Ok(_) => {}
                    Err(_) => std::thread::sleep(Duration::from_millis(20)),
                }
            }
            false
        };
        assert!(files(1), "found at startup");
        std::fs::write(dir.join("Album/2.flac"), b"y").unwrap();
        assert!(files(2), "noticed a new file");
        std::fs::remove_file(dir.join("Album/1.flac")).unwrap();
        assert!(files(1), "forgot a deleted one");
        drop(library);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
