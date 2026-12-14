use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use bloom_disc::overlay::OverlayUpdate;
use bloom_disc::{
    ALIGNED_UNIT_SIZE, AudioTrack, Disc, DiscInfo, Event, Key, PlayerSettings, PlaylistInfo,
    PlaylistUo, ReadOutcome, Region, SubtitleTrack, TitleFilter, UoMask, VideoTrack,
};

use crate::StreamSink;
use crate::overlay_schedule::OverlayScheduler;

/// How often `EngineEvent::Position` is emitted during playback.
pub(crate) const POSITION_INTERVAL: Duration = Duration::from_millis(250);
/// Units that failed to decrypt before playback is reported undecryptable:
/// a scratch or two fails a few; a drive sending encrypted data fails all.
const UNDECRYPTABLE_UNITS: u64 = 64;
/// "Previous chapter" restarts the current one if this far into it.
pub(crate) const RESTART_CHAPTER_AFTER: Duration = Duration::from_secs(3);
/// libbluray's title number for First Play.
const FIRST_PLAY_TITLE: u32 = 0xFFFF;
/// How long to wait for user input when libbluray has nothing to output.
const IDLE_POLL: Duration = Duration::from_millis(15);
/// Read 32 aligned units (~192 KiB) per call.
const READ_SIZE: usize = ALIGNED_UNIT_SIZE * 32;

/// What to start playing once the disc is open.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum StartMode {
    /// First Play title, i.e. the normal "insert disc" experience with menus.
    #[default]
    FirstPlay,
    /// Jump straight to the Top Menu.
    TopMenu,
    /// Play a specific title from the disc index.
    Title(u32),
    /// Re-enter `title`, then seek to `time` once `playlist` starts.
    Resume(PlaybackPosition),
}

/// Which kinds of disc skip their menus: a First Play start goes straight
/// to the main title instead (the Top Menu command still brings the menus
/// back).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SkipMenus {
    /// Blu-ray (1080p and below).
    pub bluray: bool,
    /// 4K UHD Blu-ray.
    pub uhd: bool,
    /// DVD (its longest title is played).
    pub dvd: bool,
}

impl SkipMenus {
    pub fn applies(self, uhd: bool) -> bool {
        if uhd { self.uhd } else { self.bluray }
    }
}

/// Where playback is, as needed to resume it later.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlaybackPosition {
    /// Title from the disc index (as in `Event::Title`).
    pub title: u32,
    /// `xxxxx.mpls` number.
    pub playlist: u32,
    /// Position within the playlist.
    pub time: Duration,
}

impl PlaybackPosition {
    /// Positions inside menus / First Play aren't worth resuming.
    pub fn is_resumable(&self) -> bool {
        self.title != 0 && self.title != FIRST_PLAY_TITLE
    }
}

#[derive(Debug, Clone)]
pub struct EngineConfig {
    /// Device node, ISO image, BDMV folder, or a media file (MKV, MP4…).
    pub source: PathBuf,
    /// User-provided libaacs `KEYDB.cfg`; `None` = libaacs default search path.
    pub keydb: Option<PathBuf>,
    /// Root for BD-J persistent storage / cache.
    pub storage_root: Option<PathBuf>,
    pub settings: PlayerSettings,
    pub start: StartMode,
    /// Play the main title without menus on these discs.
    pub skip_menus: SkipMenus,
    /// Regions to play particular discs with (by [`DiscInfo::key`]),
    /// overriding `settings.region`.
    pub disc_regions: HashMap<String, Region>,
    /// Which subtitles show when playback starts.
    pub subtitles: SubtitlePreferences,
}

/// Which subtitles show when playback starts (Settings → Subtitles).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SubtitlePreferences {
    /// Languages wanted, most wanted first (any ISO 639 code).
    pub languages: Vec<String>,
    /// Show subtitles in the first of `languages` there are, rather than
    /// none (or only forced ones).
    pub show: bool,
    /// When none show otherwise, show a file's forced subtitles (the
    /// lines to read when the film's in your language) in its audio's
    /// language.
    pub forced: bool,
}

impl SubtitlePreferences {
    /// Of `tracks` (language, is a forced track), the one to show when
    /// playback starts, if any: the first preferred language's full track
    /// (its forced-only one if that's all there is), else, with `forced`,
    /// the forced track in `audio_language`.
    pub fn choose<'a>(
        &self,
        tracks: impl IntoIterator<Item = (u32, &'a str, bool)> + Clone,
        audio_language: &str,
    ) -> Option<u32> {
        use crate::languages;
        let wanted = self
            .show
            .then(|| {
                tracks
                    .clone()
                    .into_iter()
                    .filter_map(|(n, lang, forced)| {
                        languages::rank(&self.languages, lang).map(|rank| (rank, forced, n))
                    })
                    // Best language first; within it, a full track first.
                    .min_by_key(|&(rank, forced, n)| (rank, forced, n))
                    .map(|(_, _, n)| n)
            })
            .flatten();
        wanted.or_else(|| {
            self.forced
                .then(|| {
                    tracks
                        .into_iter()
                        .find(|&(_, lang, forced)| forced && languages::same(lang, audio_language))
                        .map(|(n, _, _)| n)
                })
                .flatten()
        })
    }
}

/// Requests from the UI to the engine thread.
#[derive(Debug, Clone)]
pub enum Command {
    Key(Key),
    /// Pointer moved over the video frame (video-frame pixel coordinates).
    MouseMove {
        x: u16,
        y: u16,
    },
    /// Pointer clicked at the given position.
    MouseClick {
        x: u16,
        y: u16,
    },
    TopMenu,
    PlayTitle(u32),
    /// Send the disc's titles ([`EngineEvent::Titles`]).
    ListTitles,
    /// Play one of [`EngineEvent::Titles`]' titles without menus, from its
    /// start (the Top Menu brings the menus back).
    PlayDirect(DiscTitle),
    /// Switch to camera angle `n` (0-based, as in `Event::Angle`).
    SelectAngle(u32),
    SkipStill,
    /// Pause (`true`) or resume playback.
    SetPaused(bool),
    /// Output volume as a linear gain, 0.0 ..= 1.0.
    SetVolume(f32),
    /// Play through output device `id` (`None`: the system default).
    SetAudioDevice(Option<String>),
    /// Show disc subtitle stream `n` (1-based), or none.
    SelectSubtitle(Option<u32>),
    /// Switch to disc audio stream `n` (1-based).
    SelectAudio(u32),
    /// Mix an audio file over the disc's audio (`None` removes it).
    SetSecondaryAudio(Option<std::path::PathBuf>),
    /// Secondary audio gain (linear) and offset (film time at which the
    /// file starts, in milliseconds).
    SetSecondaryMix {
        gain: f32,
        offset_ms: i64,
    },
    /// Play at this speed (1.0: normal), keeping the sound's pitch.
    SetSpeed(f32),
    /// Play a file backwards (the picture only), or forwards again; a
    /// disc only plays forwards.
    SetReverse(bool),
    /// Seek within the current playlist.
    Seek(Duration),
    NextChapter,
    PreviousChapter,
    Stop,
}

impl Command {
    /// Input from the viewer that takes over navigation.
    fn is_user_navigation(&self) -> bool {
        !matches!(
            self,
            Command::MouseMove { .. }
                | Command::Stop
                | Command::SkipStill
                | Command::ListTitles
                | Command::SetVolume(_)
                | Command::SetAudioDevice(_)
                | Command::SetSpeed(_)
                | Command::SetReverse(_)
        )
    }
}

/// A title of the disc, to play without menus.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DiscTitle {
    /// Its place in the disc's title list, from 1 (as when skipping menus
    /// and resuming).
    pub number: u32,
    /// `xxxxx.mpls` number.
    pub playlist: u32,
    pub duration: Duration,
    pub chapters: usize,
    pub angles: u8,
    /// The main feature, by libbluray's reckoning.
    pub main: bool,
}

/// Titles shorter than this (menu backgrounds, logos, trailers' pieces)
/// aren't listed, unless that would leave none.
const SHORTEST_LISTED_TITLE: Duration = Duration::from_secs(60);

/// The disc's titles worth listing: duplicates left out, and short ones too
/// (unless that would leave none).
fn list_titles(disc: &mut Disc) -> Vec<DiscTitle> {
    let main = disc.main_title().map(|t| t.playlist);
    let all: Vec<DiscTitle> = disc
        .titles(TitleFilter::Relevant, Duration::ZERO)
        .into_iter()
        .map(|t| DiscTitle {
            number: t.index + 1,
            playlist: t.playlist,
            duration: t.duration,
            chapters: t.chapters.len(),
            angles: t.angle_count.max(1),
            main: Some(t.playlist) == main,
        })
        .collect();
    worth_listing(all)
}

/// `all` without its short titles, unless they're all short.
pub(crate) fn worth_listing(all: Vec<DiscTitle>) -> Vec<DiscTitle> {
    let long: Vec<DiscTitle> = all
        .iter()
        .copied()
        .filter(|t| t.duration >= SHORTEST_LISTED_TITLE)
        .collect();
    if long.is_empty() { all } else { long }
}

/// Notifications from the engine thread to the UI.
#[derive(Debug, Clone)]
pub enum EngineEvent {
    Opened(DiscInfo),
    Navigation(Event),
    Overlay(OverlayUpdate),
    Error(String),
    /// Periodic (~1 s) playback position while a title plays.
    Position(PlaybackPosition),
    /// Duration and chapters of the playlist that just started.
    Playlist(PlaylistInfo),
    /// The disc's titles (answering [`Command::ListTitles`]).
    Titles(Vec<DiscTitle>),
    /// Video / audio / subtitle streams of what is playing now.
    Streams(Streams),
    /// Result of `SetSecondaryAudio`: the loaded file's name, or an error.
    SecondaryAudio(Result<Option<String>, String>),
    Paused(bool),
    /// The disc's data can't be decrypted (many units in a row failed): for
    /// a UHD disc, usually a drive that isn't in LibreDrive mode. Sent once.
    CannotDecrypt,
    /// The disc seems to have stopped at a region warning: before anything
    /// with sound has played, a short silent clip ran into an endless still
    /// with no menu graphics. Playing it with another region may help. Sent
    /// at most once.
    RegionWarning,
    /// What the disc forbids the viewer to do now (seeking, skipping,
    /// pausing, the menus...); sent when it changes.
    Blocked(UoMask),
    /// The disc needs a library that isn't installed to play: libdvdnav
    /// (for any DVD) or libdvdcss (for an encrypted one). Playback stops.
    MissingLibrary(&'static str),
    /// The engine thread has exited.
    Stopped,
}

/// What the disc forbids, put together from the playlist playing, its
/// play item and libbluray's own mask (Menu Call and Title Search).
#[derive(Default)]
struct UoState {
    playlist: Option<PlaylistUo>,
    item: u32,
    title: UoMask,
    sent: UoMask,
}

impl UoState {
    /// Follow `event`; the mask now, if it's changed.
    fn update(&mut self, event: &Event, disc: &mut Disc) -> Option<UoMask> {
        match *event {
            Event::Playlist(p) => {
                self.playlist = disc.playlist_uo(p);
                self.item = 0;
            }
            Event::PlayItem(i) => self.item = i,
            Event::UoMaskChanged(bits) => self.title = UoMask::from_event(bits),
            Event::PlaylistStop => self.playlist = None,
            _ => return None,
        }
        let now = self
            .playlist
            .as_ref()
            .map_or(UoMask::NONE, |p| p.at(self.item))
            .union(self.title);
        (now != self.sent).then(|| {
            self.sent = now;
            now
        })
    }
}

/// Streams of the clip that's playing.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Streams {
    pub video: Vec<VideoTrack>,
    pub audio: Vec<AudioTrack>,
    pub subtitles: Vec<SubtitleTrack>,
}

/// Handle to a running engine thread. Dropping it stops playback.
pub struct Engine {
    commands: Sender<Command>,
    thread: Option<JoinHandle<()>>,
}

impl Engine {
    /// Spawn the engine thread. `on_event` is called from the engine thread
    /// and from libbluray's overlay threads, so keep it cheap (e.g. push onto
    /// a channel).
    pub fn start(
        config: EngineConfig,
        sink: Box<dyn StreamSink>,
        on_event: impl Fn(EngineEvent) + Send + Sync + 'static,
    ) -> std::io::Result<Self> {
        let (tx, rx) = mpsc::channel();
        let emit: Arc<dyn Fn(EngineEvent) + Send + Sync> = Arc::new(on_event);
        let thread = std::thread::Builder::new()
            .name("bloom-engine".into())
            .spawn(move || {
                if let Err(message) = run(config, sink, rx, emit.clone()) {
                    tracing::error!(%message, "engine stopped with error");
                    emit(EngineEvent::Error(message));
                }
                emit(EngineEvent::Stopped);
            })?;
        Ok(Self {
            commands: tx,
            thread: Some(thread),
        })
    }

    /// Send a command; silently ignored if the engine already stopped.
    pub fn send(&self, cmd: Command) {
        let _ = self.commands.send(cmd);
    }
}

/// How long stopping waits for the engine thread to finish.
const STOP_WAIT: Duration = Duration::from_secs(3);

impl Drop for Engine {
    fn drop(&mut self) {
        let _ = self.commands.send(Command::Stop);
        let Some(thread) = self.thread.take() else {
            return;
        };
        // It finishes at its next read or event. A drive that's stopped
        // answering can hold it in a read (or in libaacs talking to the
        // drive) for good: then it's left to finish on its own, rather than
        // freezing whoever's stopping it.
        let deadline = Instant::now() + STOP_WAIT;
        while !thread.is_finished() {
            if Instant::now() >= deadline {
                tracing::warn!("engine thread not stopping (drive not responding?): leaving it");
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let _ = thread.join();
    }
}

pub(crate) type Emit = Arc<dyn Fn(EngineEvent) + Send + Sync>;

fn run(
    config: EngineConfig,
    mut sink: Box<dyn StreamSink>,
    commands: Receiver<Command>,
    emit: Emit,
) -> Result<(), String> {
    if crate::file::is_media_file(&config.source) {
        return crate::file::run(config, sink, commands, emit);
    }
    if bloom_dvd::is_dvd(&config.source) {
        return crate::dvd::run(config, sink, commands, emit);
    }
    let mut disc =
        Disc::open(&config.source, config.keydb.as_deref()).map_err(|e| e.to_string())?;
    let info = disc.info();
    tracing::info!(?info, "disc opened");

    if !info.aacs.playable() {
        return Err(format!(
            "AACS-protected disc cannot be decrypted (libaacs found: {}, error code {}). \
             Check that libaacs is installed and your KEYDB.cfg contains keys for this disc.",
            info.aacs.library_found, info.aacs_error_code
        ));
    }
    if !info.bdplus.playable() {
        tracing::warn!("disc uses BD+ which libbdplus cannot handle; playback may fail");
    }
    let index_uhd = info.uhd;
    let disc_key = info.key();
    emit(EngineEvent::Opened(info));

    let mut settings = config.settings.clone();
    if let Some(&region) = disc_key.and_then(|k| config.disc_regions.get(&k)) {
        tracing::info!(?region, "playing with the region remembered for this disc");
        settings.region = region;
    }
    disc.apply_settings(&settings, config.storage_root.as_deref())
        .map_err(|e| e.to_string())?;
    // Graphics are decoded ahead of presentation: show them on time.
    // Planes showing graphics now (bit per plane): a menu, not a warning.
    let graphics = Arc::new(AtomicU8::new(0));
    let overlays = {
        let emit = emit.clone();
        let graphics = graphics.clone();
        OverlayScheduler::start(sink.clock(), move |u| {
            note_graphics(&graphics, &u);
            emit(EngineEvent::Overlay(u));
        })
    };
    disc.set_overlay_sink(Box::new(overlays.sender()));

    let mut streams = StreamState::default();
    let mut pending_start = None;
    let direct = match config.start {
        StartMode::Resume(p) => play_direct(&mut disc, &mut *sink, &mut streams, p, &config),
        StartMode::FirstPlay if config.skip_menus != SkipMenus::default() => {
            play_main_title(&mut disc, &mut *sink, &mut streams, &config, index_uhd)
        }
        _ => false,
    };
    if !direct {
        // Always run First Play: it initialises the registers the disc's
        // other programs rely on (jumping in cold can leave e.g. the Top Menu
        // looping forever). A requested title is entered once First Play
        // hands over.
        disc.play().map_err(|e| e.to_string())?;
        pending_start = match config.start {
            StartMode::TopMenu | StartMode::Title(_) => Some(config.start),
            StartMode::FirstPlay | StartMode::Resume(_) => None,
        };
    }

    let mut buf = vec![0u8; READ_SIZE];
    let mut idle = false;
    // Data pushed since the sink last finished a segment: when the disc goes
    // quiet (a still, or a menu with nothing playing) the sink is told, so a
    // short menu clip's pictures appear instead of waiting for more data.
    let mut unfinished = false;
    // Deadline of a timed still (libbluray re-sends `StillTime` on every read
    // while the still lasts; the player must call `bd_read_skip_still` itself).
    let mut still: Option<Still> = None;
    let mut last_position = Instant::now();
    // Units libbluray couldn't decrypt, counted from here: a drive sending
    // bus-encrypted data fails every one.
    let decrypt_base = bloom_disc::decrypt_failures();
    let mut decrypt_reported = false;
    // Region warning detection: whether anything with sound has played,
    // when a suspicious still is checked (time for menu graphics to appear
    // first), and whether it's been reported.
    let mut heard_audio = false;
    let mut region_check: Option<Instant> = None;
    let mut region_reported = false;
    let mut paused = false;
    let mut playlist_info: Option<PlaylistInfo> = None;
    let mut uo = UoState::default();
    let mut current_streams = Streams::default();
    // The viewer picked an audio stream (overrides language preference when
    // playing without menus).
    let mut user_audio = false;
    // Last secondary-audio mix settings, re-applied when a file is loaded.
    let mut secondary_mix = (1.0f32, 0i64);
    // The disc's titles, listed when first asked for (it reads every
    // playlist on the disc).
    let mut titles: Option<Vec<DiscTitle>> = None;
    // Direct (resumed) playback may not announce its playlist as an event.
    if let Some(p) = streams.playlist {
        playlist_info = disc.playlist_info(p);
        if let Some(info) = &playlist_info {
            emit(EngineEvent::Playlist(info.clone()));
        }
        current_streams = read_streams(&mut disc, &streams);
        emit(EngineEvent::Streams(current_streams.clone()));
        sink.set_timeline(timeline_offset(playlist_info.as_ref(), streams.play_item));
    }

    loop {
        if let Some(Still::Until(deadline)) = still {
            if Instant::now() >= deadline {
                tracing::debug!("timed still expired");
                still = None;
                if let Err(e) = disc.skip_still() {
                    tracing::warn!(error = %e, "bd_read_skip_still failed");
                }
            }
        }

        if region_check.is_some_and(|at| Instant::now() >= at) {
            region_check = None;
            if matches!(still, Some(Still::Infinite)) && graphics.load(Ordering::Acquire) == 0 {
                tracing::info!("the disc seems to be showing a region warning");
                region_reported = true;
                emit(EngineEvent::RegionWarning);
            }
        }

        // While idle (menus, stills) block briefly on input instead of spinning.
        let next = if idle {
            match commands.recv_timeout(IDLE_POLL) {
                Ok(c) => Some(c),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => return Ok(()),
            }
        } else {
            commands.try_recv().ok()
        };
        // Handle this command and any further queued input before reading again.
        for cmd in next
            .into_iter()
            .chain(std::iter::from_fn(|| commands.try_recv().ok()))
        {
            if matches!(
                cmd,
                Command::SkipStill | Command::PlayTitle(_) | Command::TopMenu
            ) {
                still = None; // navigation leaves the still
            }
            if pending_start.is_some() && cmd.is_user_navigation() {
                tracing::info!("start title cancelled by user input");
                pending_start = None;
            }
            match cmd {
                Command::SetVolume(gain) => {
                    sink.set_volume(gain);
                    continue;
                }
                Command::SetSpeed(speed) => {
                    sink.set_speed(speed);
                    continue;
                }
                Command::SetReverse(_) => continue,
                Command::SetAudioDevice(device) => {
                    sink.set_audio_device(device);
                    continue;
                }
                Command::SelectSubtitle(n) => {
                    disc.select_subtitle(n);
                    continue;
                }
                Command::SelectAudio(n) => {
                    disc.select_audio(n);
                    streams.audio = Some(n);
                    user_audio = true;
                    let pid = streams.audio_pid(&mut disc);
                    if pid.is_some() && pid != streams.selected_pid {
                        tracing::info!(?pid, n, "audio stream chosen");
                        streams.selected_pid = pid;
                        sink.select_audio(pid);
                    }
                    continue;
                }
                Command::SetSecondaryAudio(path) => {
                    let result = sink.set_secondary_audio(path.as_deref());
                    if let Ok(Some(_)) = &result {
                        sink.set_secondary_mix(secondary_mix.0, secondary_mix.1);
                    }
                    emit(EngineEvent::SecondaryAudio(result));
                    continue;
                }
                Command::SetSecondaryMix { gain, offset_ms } => {
                    secondary_mix = (gain, offset_ms);
                    sink.set_secondary_mix(gain, offset_ms);
                    continue;
                }
                Command::ListTitles => {
                    let list = titles.get_or_insert_with(|| list_titles(&mut disc));
                    emit(EngineEvent::Titles(list.clone()));
                    continue;
                }
                Command::SelectAngle(n) => {
                    if let Err(e) = disc.select_angle(n) {
                        tracing::debug!(error = %e, n, "angle change rejected");
                    }
                    continue;
                }
                Command::PlayDirect(title) => {
                    tracing::info!(?title, "playing a title without menus");
                    if disc.is_navigation() {
                        // The menus' programs (a BD-J disc's run on threads
                        // of their own) would carry on steering playback and
                        // drawing: start again with the disc fresh, as a
                        // resume does.
                        match reopen(&config, &settings, &overlays) {
                            Ok(fresh) => {
                                disc = fresh;
                                uo = UoState::default();
                                emit(EngineEvent::Blocked(UoMask::NONE));
                            }
                            Err(e) => {
                                tracing::warn!(error = %e, "couldn't reopen the disc for a title");
                                continue;
                            }
                        }
                    }
                    sink.flush();
                    unfinished = false;
                    overlays.flush();
                    still = None;
                    region_check = None;
                    pending_start = None;
                    user_audio = false;
                    streams = StreamState::default();
                    let start = PlaybackPosition {
                        title: title.number,
                        playlist: title.playlist,
                        time: Duration::ZERO,
                    };
                    if !play_direct(&mut disc, &mut *sink, &mut streams, start, &config) {
                        // Back to the menus rather than nothing at all.
                        if let Err(e) = disc.play() {
                            tracing::warn!(error = %e, "could not restart with menus");
                        }
                        continue;
                    }
                    if paused {
                        paused = false;
                        sink.set_paused(false);
                        emit(EngineEvent::Paused(false));
                    }
                    playlist_info = disc.playlist_info(title.playlist);
                    if let Some(info) = &playlist_info {
                        emit(EngineEvent::Playlist(info.clone()));
                    }
                    current_streams = read_streams(&mut disc, &streams);
                    emit(EngineEvent::Streams(current_streams.clone()));
                    sink.set_timeline(timeline_offset(playlist_info.as_ref(), 0));
                    continue;
                }
                Command::SetPaused(p) => {
                    if p != paused {
                        paused = p;
                        sink.set_paused(p);
                        emit(EngineEvent::Paused(p));
                    }
                    continue;
                }
                Command::Seek(_) | Command::NextChapter | Command::PreviousChapter => {
                    if paused {
                        paused = false;
                        sink.set_paused(false);
                        emit(EngineEvent::Paused(false));
                    }
                    let now = current_time(&disc, &*sink, &streams, playlist_info.as_ref());
                    let r = match cmd {
                        Command::Seek(t) => disc.seek_time(t),
                        Command::NextChapter => match (streams.chapter, &playlist_info) {
                            // `Chapter` events are 1-based, seeks 0-based.
                            (Some(c), Some(info)) if (c as usize) < info.chapters.len() => {
                                disc.seek_chapter(c)
                            }
                            _ => Ok(()),
                        },
                        _ => {
                            let c = streams.chapter.unwrap_or(1).max(1) - 1;
                            let into = playlist_info
                                .as_ref()
                                .and_then(|i| i.chapters.get(c as usize))
                                .map(|&start| now.saturating_sub(start));
                            let target = if into.is_some_and(|d| d > RESTART_CHAPTER_AFTER) {
                                c
                            } else {
                                c.saturating_sub(1)
                            };
                            disc.seek_chapter(target)
                        }
                    };
                    if let Err(e) = r {
                        tracing::debug!(error = %e, "seek rejected (e.g. masked by the disc)");
                    }
                    continue;
                }
                _ => {}
            }
            if !disc.is_navigation() && matches!(cmd, Command::TopMenu) {
                // Direct (resumed) playback has no menus: restart the disc
                // with them; First Play leads to the menu.
                tracing::info!("switching to menu playback");
                sink.flush();
                unfinished = false;
                overlays.flush();
                streams = StreamState::default();
                if let Err(e) = disc.play() {
                    tracing::warn!(error = %e, "could not restart with menus");
                }
                continue;
            }
            if !handle_command(&mut disc, &*sink, cmd) {
                return Ok(());
            }
        }

        if paused {
            idle = true; // wait for commands without reading
            continue;
        }

        match disc.read(&mut buf).map_err(|e| e.to_string())? {
            ReadOutcome::Data(n) => {
                idle = false;
                still = None;
                region_check = None;
                if !decrypt_reported
                    && bloom_disc::decrypt_failures() - decrypt_base >= UNDECRYPTABLE_UNITS
                {
                    decrypt_reported = true;
                    tracing::warn!("the disc's data can't be decrypted");
                    emit(EngineEvent::CannotDecrypt);
                }
                sink.push(&buf[..n]);
                unfinished = true;
                if last_position.elapsed() >= POSITION_INTERVAL {
                    last_position = Instant::now();
                    if let (Some(title), Some(playlist)) = (streams.title, streams.playlist) {
                        let time = current_time(&disc, &*sink, &streams, playlist_info.as_ref());
                        emit(EngineEvent::Position(PlaybackPosition {
                            title,
                            playlist,
                            time,
                        }));
                    }
                }
            }
            ReadOutcome::Empty => {
                idle = true;
                end_of_data(&mut *sink, &mut unfinished);
            }
            ReadOutcome::Event(event) => {
                if let Event::StillTime(secs) = event {
                    // Repeated on every read during a still: start it once,
                    // then just wait for input or the deadline.
                    idle = true;
                    end_of_data(&mut *sink, &mut unfinished);
                    if still.is_none() {
                        tracing::debug!(secs, "still");
                        let short_and_silent = playlist_info
                            .as_ref()
                            .is_some_and(|p| p.duration <= REGION_WARNING_MAX)
                            && current_streams.audio.is_empty();
                        if secs == 0 && !heard_audio && !region_reported && short_and_silent {
                            region_check = Some(Instant::now() + REGION_WARNING_WAIT);
                        }
                        still = Some(if secs == 0 {
                            Still::Infinite
                        } else {
                            Still::Until(Instant::now() + Duration::from_secs(secs.into()))
                        });
                        emit(EngineEvent::Navigation(event));
                    }
                    continue;
                }
                tracing::debug!(?event, "navigation event");
                if let Event::Title(t) = event {
                    // Direct playback reports First Play here; keep the
                    // title the resumed position belongs to.
                    if disc.is_navigation() {
                        streams.title = Some(t);
                    }
                }
                // Enter the requested start title once First Play has handed
                // over, retrying while the disc forbids it (e.g. mandatory
                // warnings with title search masked).
                let retry_point = matches!(
                    event,
                    Event::Title(_) | Event::Playlist(_) | Event::UoMaskChanged(_)
                );
                if retry_point && streams.title.is_some_and(|t| t != FIRST_PLAY_TITLE) {
                    if let Some(start) = pending_start {
                        let r = match start {
                            StartMode::TopMenu => disc.menu_call(None),
                            StartMode::Title(t) => disc.play_title(t),
                            StartMode::FirstPlay | StartMode::Resume(_) => Ok(()),
                        };
                        match r {
                            Ok(()) => {
                                tracing::info!(?start, "entered start title");
                                pending_start = None;
                            }
                            Err(e) => {
                                tracing::debug!(error = %e, ?start, "start title not allowed yet")
                            }
                        }
                    }
                }
                if let Some(mask) = uo.update(&event, &mut disc) {
                    tracing::debug!(?mask, "user operations masked");
                    emit(EngineEvent::Blocked(mask));
                }
                if let Event::Playlist(p) = event {
                    playlist_info = disc.playlist_info(p);
                    sink.set_timeline(timeline_offset(playlist_info.as_ref(), 0));
                    if let Some(info) = &playlist_info {
                        emit(EngineEvent::Playlist(info.clone()));
                    }
                }
                if let Event::Chapter(c) = event {
                    streams.chapter = Some(c);
                }
                let stream_change = matches!(event, Event::Playlist(_) | Event::PlayItem(_));
                if streams.update(&event) && stream_change && streams.playlist.is_some() {
                    let now = read_streams(&mut disc, &streams);
                    if now != current_streams {
                        current_streams = now;
                        heard_audio |= !current_streams.audio.is_empty();
                        emit(EngineEvent::Streams(current_streams.clone()));
                    }
                    if let Event::PlayItem(i) = event {
                        sink.set_timeline(timeline_offset(playlist_info.as_ref(), i));
                    }
                }
                if stream_change || matches!(event, Event::AudioStream(_)) {
                    let pid = if disc.is_navigation() || user_audio {
                        streams.audio_pid(&mut disc)
                    } else {
                        // No menu-selected stream number without navigation.
                        preferred_audio(&mut disc, &streams, &config.settings.audio_language)
                    };
                    if pid != streams.selected_pid {
                        tracing::info!(?pid, "audio stream selected");
                        streams.selected_pid = pid;
                        sink.select_audio(pid);
                    }
                }
                match event {
                    Event::Error => return Err("fatal libbluray playback error".into()),
                    Event::Encrypted => {
                        return Err("stream is encrypted and no usable key was found".into());
                    }
                    Event::Idle => {
                        idle = true;
                        end_of_data(&mut *sink, &mut unfinished);
                    }
                    Event::Still(on) => {
                        if on {
                            end_of_data(&mut *sink, &mut unfinished);
                        }
                        sink.set_still(on);
                    }
                    e if e.requires_flush() => {
                        sink.flush();
                        unfinished = false;
                        overlays.flush();
                    }
                    _ => {}
                }
                emit(EngineEvent::Navigation(event));
            }
        }
    }
}

/// All streams of the current clip.
fn read_streams(disc: &mut Disc, streams: &StreamState) -> Streams {
    let Some(p) = streams.playlist else {
        return Streams::default();
    };
    let item = streams.play_item;
    Streams {
        video: disc.video_tracks(p, item),
        audio: disc.audio_tracks(p, item),
        subtitles: disc.subtitle_tracks(p, item),
    }
}

/// The disc opened again from scratch, set up as at the start.
fn reopen(
    config: &EngineConfig,
    settings: &PlayerSettings,
    overlays: &OverlayScheduler,
) -> Result<Disc, String> {
    let mut disc =
        Disc::open(&config.source, config.keydb.as_deref()).map_err(|e| e.to_string())?;
    disc.apply_settings(settings, config.storage_root.as_deref())
        .map_err(|e| e.to_string())?;
    disc.set_overlay_sink(Box::new(overlays.sender()));
    Ok(disc)
}

/// Ticks to add to a PTS of play item `item` to get film (playlist) time.
fn timeline_offset(info: Option<&PlaylistInfo>, item: u32) -> Option<i64> {
    let clip = info?.clips.get(item as usize)?;
    Some(clip.start_time as i64 - clip.in_time as i64)
}

/// Tracks what libbluray is playing, to resolve stream numbers to PIDs.
#[derive(Debug, Default)]
struct StreamState {
    /// Current title from the disc index.
    title: Option<u32>,
    playlist: Option<u32>,
    play_item: u32,
    /// Current chapter, 1-based (as in `Event::Chapter`).
    chapter: Option<u32>,
    /// 1-based primary audio stream number (`None` = no audio).
    audio: Option<u32>,
    /// PID last passed to the sink.
    selected_pid: Option<u16>,
}

impl StreamState {
    /// Returns `true` if the audio PID may have changed.
    fn update(&mut self, event: &Event) -> bool {
        match *event {
            Event::Playlist(p) => {
                self.playlist = Some(p);
                self.play_item = 0;
            }
            Event::PlayItem(i) => self.play_item = i,
            Event::AudioStream(a) => self.audio = a,
            _ => return false,
        }
        true
    }

    fn audio_pid(&self, disc: &mut Disc) -> Option<u16> {
        let (playlist, n) = (self.playlist?, self.audio?);
        let tracks = disc.audio_tracks(playlist, self.play_item);
        let track = tracks.get(usize::try_from(n).ok()?.checked_sub(1)?)?;
        tracing::debug!(pid = track.pid, language = %track.language, "audio track");
        Some(track.pid)
    }
}

/// Playlist time of what is being presented: the sink's PTS mapped through
/// the clip timing, falling back to libbluray's (read-ahead) position.
fn current_time(
    disc: &Disc,
    sink: &dyn StreamSink,
    streams: &StreamState,
    info: Option<&PlaylistInfo>,
) -> Duration {
    sink.pts()
        .zip(info)
        .and_then(|(pts, info)| info.playlist_time(streams.play_item, pts))
        .unwrap_or_else(|| disc.position())
}

/// Start direct (menu-less) playback of a saved position. Returns `false`
/// (caller falls back to First Play) if the playlist can't be played.
/// Play the disc's main title directly if `skip` covers this kind of disc.
/// Returns `false` (play with menus) if it doesn't, or there's no main title.
fn play_main_title(
    disc: &mut Disc,
    sink: &mut dyn StreamSink,
    streams: &mut StreamState,
    config: &EngineConfig,
    index_uhd: bool,
) -> bool {
    let Some(main) = disc.main_title() else {
        tracing::warn!("no main title found; playing with menus");
        return false;
    };
    // UHD discs may declare their 1080p menus' format in the index; the
    // main feature's video settles it.
    let uhd = index_uhd
        || disc
            .video_tracks(main.playlist, 0)
            .first()
            .is_some_and(|v| v.is_uhd());
    if !config.skip_menus.applies(uhd) {
        return false;
    }
    // Without navigation there's no disc-index title; number it by its
    // place in the title list (1-based), as other players do.
    let p = PlaybackPosition {
        title: main.index + 1,
        playlist: main.playlist,
        time: Duration::ZERO,
    };
    tracing::info!(?p, duration = ?main.duration, "skipping menus: main title");
    play_direct(disc, sink, streams, p, config)
}

/// Play `p`'s playlist without menus, from `p.time`.
fn play_direct(
    disc: &mut Disc,
    sink: &mut dyn StreamSink,
    streams: &mut StreamState,
    p: PlaybackPosition,
    config: &EngineConfig,
) -> bool {
    let settings = &config.settings;
    // Title search is often masked by the disc (menus, warnings), so a saved
    // position is resumed by playing its playlist directly, like a bookmark.
    if let Err(e) = disc.play_playlist(p.playlist) {
        tracing::warn!(error = %e, ?p, "cannot play directly; starting from First Play");
        return false;
    }
    if !p.time.is_zero() {
        if let Err(e) = disc.seek_time(p.time) {
            tracing::warn!(error = %e, ?p, "resume seek failed; playing from start of playlist");
        }
    }
    streams.title = Some(p.title);
    streams.playlist = Some(p.playlist);
    let pid = preferred_audio(disc, streams, &settings.audio_language);
    streams.selected_pid = pid;
    sink.select_audio(pid);
    // Without the disc's menus nobody else chooses subtitles. Blu-ray
    // streams aren't marked forced: libbluray shows forced captions itself.
    if config.subtitles.show {
        let tracks = disc.subtitle_tracks(p.playlist, streams.play_item);
        let preferences = SubtitlePreferences {
            forced: false,
            ..config.subtitles.clone()
        };
        let chosen = preferences.choose(
            tracks
                .iter()
                .map(|t| (t.number, t.language.as_str(), false)),
            "",
        );
        if chosen.is_some() {
            tracing::info!(?chosen, "subtitles in a preferred language");
            disc.select_subtitle(chosen);
        }
    }
    tracing::info!(?p, ?pid, "playing without menus");
    true
}

/// Audio track matching the preferred language, else the first one.
fn preferred_audio(disc: &mut Disc, streams: &StreamState, language: &str) -> Option<u16> {
    let tracks = disc.audio_tracks(streams.playlist?, streams.play_item);
    tracks
        .iter()
        .find(|t| crate::languages::same(&t.language, language))
        .or_else(|| tracks.first())
        .map(|t| t.pid)
}

/// A region warning is a clip at most this long...
const REGION_WARNING_MAX: Duration = Duration::from_secs(60);
/// ...held on a still that has no menu graphics this long after it starts.
const REGION_WARNING_WAIT: Duration = Duration::from_secs(2);

/// Keep `shown` (a bit per plane) up to date with an overlay update.
fn note_graphics(shown: &AtomicU8, update: &OverlayUpdate) {
    let (plane, visible) = match update {
        // Fully transparent counts as nothing drawn.
        OverlayUpdate::Frame(image) => (image.plane, image.pixels.iter().any(|p| p >> 24 != 0)),
        OverlayUpdate::Closed { plane, .. } => (*plane, false),
    };
    let bit = 1 << plane as u8;
    if visible {
        shown.fetch_or(bit, Ordering::AcqRel);
    } else {
        shown.fetch_and(!bit, Ordering::AcqRel);
    }
}

/// Tell the sink the data has paused, once per stretch of data.
fn end_of_data(sink: &mut dyn StreamSink, unfinished: &mut bool) {
    if std::mem::take(unfinished) {
        tracing::debug!("end of data for now");
        sink.end_of_data();
    }
}

#[derive(Debug, Clone, Copy)]
enum Still {
    /// Held until the user acts (typical for menus).
    Infinite,
    Until(Instant),
}

/// Returns `false` when the engine should stop.
fn handle_command(disc: &mut Disc, sink: &dyn StreamSink, cmd: Command) -> bool {
    let pts = sink.pts();
    let result = match cmd {
        Command::Stop => return false,
        Command::Key(k) => disc.user_input(pts, k),
        Command::MouseMove { x, y } => disc.mouse_select(pts, x, y),
        Command::MouseClick { x, y } => disc
            .mouse_select(pts, x, y)
            .and_then(|()| disc.user_input(pts, Key::MouseActivate)),
        Command::TopMenu => disc.menu_call(pts),
        Command::PlayTitle(t) => disc.play_title(t),
        Command::SkipStill => disc.skip_still(),
        // Handled in the main loop.
        Command::ListTitles | Command::PlayDirect(_) | Command::SelectAngle(_) => Ok(()),
        // Handled in the main loop (they need its state).
        Command::SetPaused(_)
        | Command::SetVolume(_)
        | Command::SetSpeed(_)
        | Command::SetReverse(_)
        | Command::SetAudioDevice(_)
        | Command::SelectSubtitle(_)
        | Command::SelectAudio(_)
        | Command::SetSecondaryAudio(_)
        | Command::SetSecondaryMix { .. }
        | Command::Seek(_)
        | Command::NextChapter
        | Command::PreviousChapter => Ok(()),
    };
    if let Err(e) = result {
        tracing::debug!(error = %e, "command rejected by disc (e.g. masked by UO mask)");
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn subtitles_chosen_by_preference() {
        // (number, language, forced)
        let tracks = [
            (1, "eng", true),
            (2, "fre", false),
            (3, "eng", false),
            (4, "ger", true),
        ];
        let prefs = |languages: &[&str], show, forced| SubtitlePreferences {
            languages: languages.iter().map(|l| l.to_string()).collect(),
            show,
            forced,
        };
        // The best language's full track, not its forced one.
        assert_eq!(
            prefs(&["en", "fr"], true, true).choose(tracks, "eng"),
            Some(3)
        );
        assert_eq!(
            prefs(&["fra", "eng"], true, true).choose(tracks, "eng"),
            Some(2)
        );
        // Only a forced track in that language: it's shown.
        assert_eq!(prefs(&["deu"], true, false).choose(tracks, "eng"), Some(4));
        // Not shown: only the forced track in the audio's language.
        assert_eq!(prefs(&["fra"], false, true).choose(tracks, "eng"), Some(1));
        assert_eq!(prefs(&["fra"], false, true).choose(tracks, "ger"), Some(4));
        assert_eq!(prefs(&["fra"], false, false).choose(tracks, "eng"), None);
        // None in a preferred language: forced ones still.
        assert_eq!(prefs(&["spa"], true, true).choose(tracks, "eng"), Some(1));
    }

    fn title(number: u32, secs: u64) -> DiscTitle {
        DiscTitle {
            number,
            playlist: 800 + number,
            duration: Duration::from_secs(secs),
            chapters: 0,
            angles: 1,
            main: false,
        }
    }

    #[test]
    fn lists_titles_worth_choosing() {
        let listed = worth_listing(vec![title(1, 12), title(2, 7_200), title(3, 300)]);
        assert_eq!(listed.iter().map(|t| t.number).collect::<Vec<_>>(), [2, 3]);
        // A disc of nothing but short clips still lists them.
        assert_eq!(worth_listing(vec![title(1, 12), title(2, 30)]).len(), 2);
    }
}
