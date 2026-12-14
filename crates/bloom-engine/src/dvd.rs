//! Playing a DVD: libdvdnav runs the disc's navigation and hands over its
//! MPEG program stream a pack at a time, which goes to the sink in batches.
//! What the sink doesn't decode, this thread does: the subpictures (the
//! disc's subtitles, and the graphics of its menu buttons, drawn with the
//! selected one highlighted), sent as overlays on the 1920×1080 frame the
//! player draws menus on.

use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

use bloom_disc::overlay::{OverlayUpdate, Plane, PlaneImage};
use bloom_disc::{AudioTrack, DiscInfo, Event, Key, PlaylistInfo, SubtitleTrack, VideoTrack};
use bloom_dvd::spu::{Assembler, Subpicture};
use bloom_dvd::{Button, Dvd, Read};

use crate::StreamSink;
use crate::engine::{
    Command, DiscTitle, Emit, EngineConfig, EngineEvent, POSITION_INTERVAL, PlaybackPosition,
    RESTART_CHAPTER_AFTER, StartMode, Streams, worth_listing,
};
use crate::overlay_schedule::OverlayScheduler;

/// Packs are passed on in batches of this much (about a sixth of a second
/// of a DVD at its highest rate), as the sink's queue counts batches.
const BATCH: usize = 96 * bloom_dvd::BLOCK;
/// How long to wait for input while the disc has nothing to play.
const IDLE_POLL: Duration = Duration::from_millis(15);
/// Scrambled packs in a row before the disc's reported undecryptable.
const SCRAMBLED_PACKS: u32 = 32;
/// Failed reads in a row before playback stops.
const READ_FAILURES: u32 = 16;
/// Failed reads in a row, in a title, before skipping ahead past them.
const SKIP_AFTER_FAILURES: u32 = 3;
/// Skipping past a part that can't be read, by blocks from where it began
/// (each skip snapped back to a VOBU's start by the disc's address map):
/// [`SKIP_BLOCKS`] further each time for the first [`FINE_SKIPS`], finer
/// than a VOBU (some 170 blocks), so the first readable one is found
/// rather than jumped over; then twice as far each time, to cross a long
/// damaged stretch quickly, up to [`MAX_SKIPS`] (16384 blocks, 32 MB, about
/// half a minute of film) before giving up.
///
/// A disc with a mastering fault can need this where nothing's damaged:
/// on Dark City's, 928 blocks just after the layer change are written
/// twice, shifting what follows (whose NAV packets then aren't where their
/// predecessors and the address map say) until the next cell.
const SKIP_BLOCKS: u32 = 128;
const FINE_SKIPS: u32 = 16;
const MAX_SKIPS: u32 = FINE_SKIPS + 3;

/// How far the `n`th skip in a row goes (from 0), in blocks.
fn skip_blocks(n: u32) -> u32 {
    if n < FINE_SKIPS {
        SKIP_BLOCKS * (n + 1)
    } else {
        (SKIP_BLOCKS * FINE_SKIPS) << (n + 1 - FINE_SKIPS)
    }
}
/// Where the disc has no position to skip from: by time, from 1 s.
const SKIP_STEP: Duration = Duration::from_secs(1);
const READ_AFTER_SKIP: u32 = 32;
/// NAV packets' timing kept to map the clock to title time (a few
/// minutes' worth: far more than is ever buffered).
const TIMING_KEPT: usize = 1024;
/// The frame menus and subtitles are drawn on.
const FRAME: (f32, f32) = (1920.0, 1080.0);

pub(crate) fn run(
    config: EngineConfig,
    sink: Box<dyn StreamSink>,
    commands: Receiver<Command>,
    emit: Emit,
) -> Result<(), String> {
    let mut dvd = match Dvd::open(&config.source) {
        Ok(dvd) => dvd,
        Err(bloom_dvd::Error::NoLibrary(why)) => {
            tracing::warn!(why, "libdvdnav unavailable");
            emit(EngineEvent::MissingLibrary("libdvdnav"));
            return Ok(());
        }
        Err(e) => return Err(e.to_string()),
    };
    let settings = &config.settings;
    let two = |code: &str| bloom_dvd::to_639_1(code).unwrap_or("en");
    dvd.set_languages(
        two(&settings.menu_language),
        two(&settings.audio_language),
        two(&settings.subtitle_language),
    );
    let titles = dvd.titles();
    let label = dvd.title_string();
    tracing::info!(?label, titles = titles.len(), "DVD opened");
    emit(EngineEvent::Opened(DiscInfo {
        udf_volume_id: label,
        dvd: true,
        first_play_supported: true,
        top_menu_supported: true,
        num_titles: titles.len() as u32,
        num_hdmv_titles: titles.len() as u32,
        ..DiscInfo::default()
    }));

    let main = titles.iter().max_by_key(|t| t.duration).map(|t| t.number);
    let overlays = {
        let emit = emit.clone();
        OverlayScheduler::start(sink.clock(), move |u| emit(EngineEvent::Overlay(u)))
    };
    let mut p = Player {
        overlay: Box::new(overlays.sender()),
        overlays,
        dvd,
        sink,
        emit,
        titles,
        main,
        batch: Vec::with_capacity(BATCH),
        unfinished: false,
        title: None,
        chapter: None,
        timing: VecDeque::new(),
        last_time: Duration::ZERO,
        playlist: None,
        geometry: Geometry::default(),
        palette: [0; 16],
        assemblers: std::array::from_fn(|_| Assembler::default()),
        shown: None,
        plane: None,
        buttons: false,
        audio: Vec::new(),
        spus: Vec::new(),
        streams: Streams::default(),
        disc_audio: None,
        user_audio: None,
        selected_audio: None,
        disc_spu: None,
        user_spu: None,
        sent_spu: None,
        want_subtitles: None,
        pending_seek: None,
        start: None,
        paused: false,
        secondary_mix: (1.0, 0),
        skips: 0,
        skip_from: None,
        read_since_skip: 0,
    };
    p.geometry = Geometry::of(&p.dvd);
    if config.subtitles.show
        && matches!(config.start, StartMode::FirstPlay)
        && config.skip_menus.dvd
    {
        p.want_subtitles = Some(config.subtitles.clone());
    }

    // Where to begin, once libdvdnav's machine has started (at the first
    // read): a title skips the rest of First Play, as other players do, and
    // as resuming and choosing a title need.
    p.start = match config.start {
        StartMode::FirstPlay if config.skip_menus.dvd => {
            main.map(|t| Start::Title(t, Duration::ZERO))
        }
        StartMode::Title(t) => Some(Start::Title(t, Duration::ZERO)),
        StartMode::Resume(at) => Some(Start::Title(at.title, at.time)),
        StartMode::TopMenu => Some(Start::Menu),
        StartMode::FirstPlay => None,
    };
    p.run(commands)
}

/// How DVD pictures (720×480 or ×576, or smaller) sit on the 1920×1080
/// frame: a 16:9 one fills it, a 4:3 one is in its middle.
#[derive(Debug, Clone, Copy)]
struct Geometry {
    width: f32,
    height: f32,
    wide: bool,
}

impl Default for Geometry {
    fn default() -> Self {
        Self {
            width: 720.0,
            height: 480.0,
            wide: true,
        }
    }
}

impl Geometry {
    fn of(dvd: &Dvd) -> Self {
        let ((w, h), wide) = dvd.video_format();
        if w == 0 || h == 0 {
            return Self::default();
        }
        Self {
            width: w as f32,
            height: h as f32,
            wide,
        }
    }

    /// Scale and left edge of the picture on the frame.
    fn placement(self) -> (f32, f32, f32) {
        let shown_w = if self.wide {
            FRAME.0
        } else {
            FRAME.1 * 4.0 / 3.0
        };
        let left = (FRAME.0 - shown_w) / 2.0;
        (shown_w / self.width, FRAME.1 / self.height, left)
    }

    /// A rectangle of the picture, on the frame.
    fn to_frame(self, x: u16, y: u16, w: u16, h: u16) -> (u16, u16, u16, u16) {
        let (sx, sy, left) = self.placement();
        let f = |v: f32| v.round().clamp(0.0, f32::from(u16::MAX)) as u16;
        (
            f(left + f32::from(x) * sx),
            f(f32::from(y) * sy),
            f(f32::from(w) * sx).max(1),
            f(f32::from(h) * sy).max(1),
        )
    }

    /// A point of the frame, on the picture (if it's on it).
    fn on_picture(self, x: u16, y: u16) -> Option<(u32, u32)> {
        let (sx, sy, left) = self.placement();
        let (px, py) = ((f32::from(x) - left) / sx, f32::from(y) / sy);
        (px >= 0.0 && px < self.width && py >= 0.0 && py < self.height)
            .then_some((px as u32, py as u32))
    }
}

/// A NAV packet's span of stream time and the title time it starts at.
#[derive(Debug, Clone, Copy)]
struct Span {
    start: i64,
    end: i64,
    time: Duration,
}

struct Player {
    dvd: Dvd,
    sink: Box<dyn StreamSink>,
    emit: Emit,
    overlays: OverlayScheduler,
    overlay: Box<dyn Fn(OverlayUpdate) + Send + Sync>,
    titles: Vec<bloom_dvd::TitleInfo>,
    /// The longest title: the film, most likely.
    main: Option<u32>,
    /// Packs not yet passed to the sink.
    batch: Vec<u8>,
    /// Data has gone to the sink since it was last told the data paused.
    unfinished: bool,

    /// The title playing (0 in menus) and its chapter.
    title: Option<u32>,
    chapter: Option<u32>,
    /// Spans of stream time read and not yet shown, oldest first.
    timing: VecDeque<Span>,
    last_time: Duration,
    playlist: Option<PlaylistInfo>,
    /// Go here once the title's begun (resuming).
    pending_seek: Option<Duration>,
    /// Where to go once the disc's machine has started.
    start: Option<Start>,

    geometry: Geometry,
    /// Subpicture palette, `0x00YYCrCb`.
    palette: [u32; 16],
    /// Subpicture packets being put together, per stream.
    assemblers: [Assembler; 32],
    /// The subpicture last shown (redrawn when the selected button moves).
    shown: Option<Subpicture>,
    /// The plane it's on.
    plane: Option<Plane>,
    /// The menu has buttons (to select and press).
    buttons: bool,

    audio: Vec<bloom_dvd::AudioStream>,
    spus: Vec<bloom_dvd::SpuStream>,
    streams: Streams,
    /// Physical audio stream the disc chose, and the logical one the viewer
    /// did (`None`: the disc's).
    disc_audio: Option<u8>,
    user_audio: Option<u8>,
    selected_audio: Option<u16>,
    /// Physical subpicture stream the disc chose and whether it's shown…
    disc_spu: Option<(u8, bool)>,
    /// …and the viewer's choice of logical stream (`Some(None)`: off).
    user_spu: Option<Option<u8>>,
    /// What the player was last told about subtitles.
    sent_spu: Option<(Option<u32>, bool)>,
    /// Subtitles to choose by language once the film's streams are known
    /// (played without menus, with subtitles shown by default).
    want_subtitles: Option<crate::SubtitlePreferences>,

    paused: bool,
    secondary_mix: (f32, i64),

    /// Skips past unreadable parts in a row, and NAV packets read since.
    skips: u32,
    /// Where the first of them was from (block, title time).
    skip_from: Option<(Option<u32>, Duration)>,
    read_since_skip: u32,
}

/// Somewhere other than First Play to begin.
#[derive(Debug, Clone, Copy)]
enum Start {
    /// A title, from a time in it.
    Title(u32, Duration),
    Menu,
}

enum Still {
    Infinite,
    Until(Instant),
}

impl Player {
    fn emit(&self, event: EngineEvent) {
        (self.emit)(event);
    }

    fn run(&mut self, commands: Receiver<Command>) -> Result<(), String> {
        let mut idle = false;
        let mut still: Option<Still> = None;
        let mut last_position = Instant::now();
        let mut scrambled = 0u32;
        let mut failures = 0u32;
        loop {
            if let Some(Still::Until(at)) = still
                && Instant::now() >= at
            {
                still = None;
                self.dvd.skip_still();
            }
            let next = if idle || self.paused {
                match commands.recv_timeout(IDLE_POLL) {
                    Ok(c) => Some(c),
                    Err(RecvTimeoutError::Timeout) => None,
                    Err(RecvTimeoutError::Disconnected) => return Ok(()),
                }
            } else {
                commands.try_recv().ok()
            };
            for cmd in next
                .into_iter()
                .chain(std::iter::from_fn(|| commands.try_recv().ok()))
            {
                if matches!(
                    cmd,
                    Command::SkipStill | Command::PlayTitle(_) | Command::TopMenu
                ) {
                    still = None;
                }
                if !self.command(cmd) {
                    return Ok(());
                }
            }
            if self.paused {
                continue;
            }
            if self.title.is_some_and(|t| t > 0) && last_position.elapsed() >= POSITION_INTERVAL {
                last_position = Instant::now();
                self.report_position();
            }

            let read = match self.dvd.read() {
                Ok(read) => {
                    failures = 0;
                    if let Some(start) = self.start.take() {
                        self.begin(start);
                        continue;
                    }
                    read
                }
                Err(e) => {
                    // An encrypted disc's video can't even be read without
                    // libdvdcss: the drive refuses.
                    if !bloom_dvd::css_available() {
                        tracing::warn!(error = %e, "DVD unreadable: encrypted, without libdvdcss?");
                        self.emit(EngineEvent::MissingLibrary("libdvdcss"));
                        return Ok(());
                    }
                    failures += 1;
                    if failures >= SKIP_AFTER_FAILURES && self.skip_unreadable() {
                        failures = 0;
                        continue;
                    }
                    if failures >= READ_FAILURES {
                        return Err(e.to_string());
                    }
                    tracing::debug!(error = %e, "DVD read failed; carrying on");
                    continue;
                }
            };
            match read {
                Read::Block { data, nav } => {
                    idle = false;
                    still = None;
                    let pack = bloom_dvd::ps::parse(data);
                    scrambled = if pack.scrambled { scrambled + 1 } else { 0 };
                    if scrambled >= SCRAMBLED_PACKS {
                        if bloom_dvd::css_available() {
                            return Err("the DVD's encryption couldn't be removed".into());
                        }
                        self.emit(EngineEvent::MissingLibrary("libdvdcss"));
                        return Ok(());
                    }
                    let subpictures: Vec<_> = pack
                        .subpictures
                        .iter()
                        .filter_map(|&(stream, pts, payload)| {
                            self.assemblers[usize::from(stream)]
                                .push(pts, payload)
                                .map(|sp| (stream, sp))
                        })
                        .collect();
                    self.batch.extend_from_slice(data);
                    if nav {
                        self.nav_packet();
                    }
                    for (stream, sp) in subpictures {
                        self.subpicture(stream, sp);
                    }
                    if self.batch.len() >= BATCH {
                        self.send_batch();
                    }
                }
                Read::Event(event) => {
                    if !matches!(
                        event,
                        bloom_dvd::Event::Still(_) | bloom_dvd::Event::Nothing
                    ) {
                        tracing::debug!(?event, "DVD event");
                    }
                    match event {
                        bloom_dvd::Event::Still(length) => {
                            // Repeated on every read while it lasts.
                            idle = true;
                            if still.is_none() {
                                self.data_paused();
                                still = Some(match length {
                                    None => Still::Infinite,
                                    Some(d) => Still::Until(Instant::now() + d),
                                });
                            }
                        }
                        bloom_dvd::Event::Wait => {
                            self.send_batch();
                            self.dvd.skip_wait();
                        }
                        bloom_dvd::Event::Jump => self.jumped(),
                        bloom_dvd::Event::Stop => {
                            tracing::info!("DVD finished");
                            self.data_paused();
                            return Ok(());
                        }
                        bloom_dvd::Event::TitleSet { domain } => {
                            tracing::debug!(?domain, "title set");
                            self.geometry = Geometry::of(&self.dvd);
                            self.read_streams();
                        }
                        bloom_dvd::Event::Cell(_) => self.cell(),
                        bloom_dvd::Event::Palette(palette) => {
                            self.palette = palette;
                            self.redraw();
                        }
                        bloom_dvd::Event::Highlight { .. } => self.redraw(),
                        bloom_dvd::Event::AudioStream(physical) => {
                            self.disc_audio = u8::try_from(physical).ok();
                            self.choose_audio();
                        }
                        bloom_dvd::Event::SpuStream { wide, .. } => {
                            self.disc_spu = u8::try_from(wide)
                                .ok()
                                .map(|raw| (raw & 0x1f, raw & 0x80 == 0));
                            self.report_subtitles();
                        }
                        bloom_dvd::Event::Nothing => {}
                    }
                }
            }
        }
    }

    /// Returns `false` to stop.
    fn command(&mut self, cmd: Command) -> bool {
        let result = match cmd {
            Command::Stop => return false,
            Command::Key(key) => self.key(key),
            Command::MouseMove { x, y } => match self.geometry.on_picture(x, y) {
                Some((x, y)) if self.buttons => self.dvd.mouse_select(x, y).map(|()| self.redraw()),
                _ => Ok(()),
            },
            Command::MouseClick { x, y } => match self.geometry.on_picture(x, y) {
                Some((x, y)) if self.buttons => self.dvd.mouse_activate(x, y),
                _ => Ok(()),
            },
            Command::TopMenu => self.dvd.title_menu(),
            Command::PlayTitle(t) => self.play_title(t),
            Command::PlayDirect(t) => self.play_title(t.number),
            Command::ListTitles => {
                let list = self.disc_titles();
                self.emit(EngineEvent::Titles(list));
                Ok(())
            }
            Command::SelectAngle(n) => self.dvd.set_angle(n + 1),
            Command::SkipStill => {
                self.dvd.skip_still();
                Ok(())
            }
            Command::SetPaused(p) => {
                if p != self.paused {
                    self.paused = p;
                    self.sink.set_paused(p);
                    self.emit(EngineEvent::Paused(p));
                }
                Ok(())
            }
            Command::SetVolume(gain) => {
                self.sink.set_volume(gain);
                Ok(())
            }
            Command::SetSpeed(speed) => {
                self.sink.set_speed(speed);
                Ok(())
            }
            // A DVD only plays forwards.
            Command::SetReverse(_) => Ok(()),
            Command::SetAudioDevice(device) => {
                self.sink.set_audio_device(device);
                Ok(())
            }
            Command::SelectAudio(n) => {
                self.user_audio = n.checked_sub(1).and_then(|n| u8::try_from(n).ok());
                self.choose_audio();
                Ok(())
            }
            Command::SelectSubtitle(n) => {
                self.user_spu = Some(n.and_then(|n| u8::try_from(n.checked_sub(1)?).ok()));
                self.report_subtitles();
                // Off (or another stream): what's showing goes.
                if self.plane == Some(Plane::Pg) {
                    self.close(Plane::Pg);
                }
                Ok(())
            }
            Command::SetSecondaryAudio(path) => {
                let result = self.sink.set_secondary_audio(path.as_deref());
                if let Ok(Some(_)) = &result {
                    self.sink
                        .set_secondary_mix(self.secondary_mix.0, self.secondary_mix.1);
                }
                self.emit(EngineEvent::SecondaryAudio(result));
                Ok(())
            }
            Command::SetSecondaryMix { gain, offset_ms } => {
                self.secondary_mix = (gain, offset_ms);
                self.sink.set_secondary_mix(gain, offset_ms);
                Ok(())
            }
            Command::Seek(t) => {
                self.resume_if_paused();
                self.dvd.seek(t).map(|()| self.jumped())
            }
            Command::NextChapter => {
                self.resume_if_paused();
                self.dvd.next_chapter().map(|()| self.jumped())
            }
            Command::PreviousChapter => {
                self.resume_if_paused();
                self.previous_chapter().map(|()| self.jumped())
            }
        };
        if let Err(e) = result {
            tracing::debug!(error = %e, "the disc didn't allow that");
        }
        true
    }

    fn key(&mut self, key: Key) -> Result<(), bloom_dvd::Error> {
        let button = match key {
            Key::Up => Button::Up,
            Key::Down => Button::Down,
            Key::Left => Button::Left,
            Key::Right => Button::Right,
            Key::Enter => Button::Activate,
            Key::Digit(d) if d > 0 => Button::Number(u32::from(d)),
            // The title's own menu, as a remote's Menu button gives.
            Key::RootMenu | Key::Popup => return self.dvd.root_menu(),
            _ => return Ok(()),
        };
        if !self.buttons {
            return Ok(());
        }
        self.dvd.press(button)?;
        self.redraw();
        Ok(())
    }

    /// Go to `start` instead of carrying on with First Play.
    fn begin(&mut self, start: Start) {
        let result = match start {
            Start::Title(title, time) => self.dvd.play_title(title).map(|()| {
                self.pending_seek = (!time.is_zero()).then_some(time);
            }),
            Start::Menu => self.dvd.title_menu(),
        };
        match result {
            Ok(()) => self.jumped(),
            Err(e) => {
                tracing::warn!(error = %e, ?start, "can't start there; playing from the start")
            }
        }
    }

    fn resume_if_paused(&mut self) {
        if self.paused {
            self.paused = false;
            self.sink.set_paused(false);
            self.emit(EngineEvent::Paused(false));
        }
    }

    fn play_title(&mut self, title: u32) -> Result<(), bloom_dvd::Error> {
        self.resume_if_paused();
        self.dvd.play_title(title)?;
        self.jumped();
        Ok(())
    }

    /// Back to the start of the chapter if it's been playing a while, else
    /// to the one before.
    fn previous_chapter(&mut self) -> Result<(), bloom_dvd::Error> {
        let (Some(title), Some(chapter)) = (self.title, self.chapter) else {
            return self.dvd.previous_chapter();
        };
        let now = self.time();
        let into = self
            .playlist
            .as_ref()
            .and_then(|p| p.chapters.get(chapter as usize - 1))
            .map(|&start| now.saturating_sub(start));
        if into.is_some_and(|d| d > RESTART_CHAPTER_AFTER) {
            self.dvd.play_chapter(title, chapter)
        } else {
            self.dvd.previous_chapter()
        }
    }

    fn disc_titles(&self) -> Vec<DiscTitle> {
        worth_listing(
            self.titles
                .iter()
                .map(|t| DiscTitle {
                    number: t.number,
                    playlist: t.number,
                    duration: t.duration,
                    chapters: t.chapters.len(),
                    angles: t.angles.min(9) as u8,
                    main: Some(t.number) == self.main,
                })
                .collect(),
        )
    }

    /// Hand the batch to the sink (it blocks while the sink is full).
    fn send_batch(&mut self) {
        if !self.batch.is_empty() {
            self.sink.push(&self.batch);
            self.batch.clear();
            self.unfinished = true;
        }
    }

    /// The disc's data has stopped for now (a still or a wait): send what's
    /// read, and have the sink decode all of it.
    fn data_paused(&mut self) {
        self.send_batch();
        if std::mem::take(&mut self.unfinished) {
            self.sink.end_of_data();
        }
    }

    /// Playback jumped: what's read and buffered (and drawn) is stale.
    fn jumped(&mut self) {
        self.batch.clear();
        self.unfinished = false;
        self.sink.flush();
        self.overlays.flush();
        self.timing.clear();
        for a in &mut self.assemblers {
            a.clear();
        }
        self.shown = None;
        if let Some(plane) = self.plane.take() {
            (self.overlay)(OverlayUpdate::Closed { plane, pts: -1 });
        }
    }

    /// libdvdnav stays where it can't read on (a scratch, or a VOBU that
    /// isn't where the last one said, "Expected NAV packet but none found"):
    /// skip ahead past it in the title, as players do, keeping what's
    /// already read. `false`: not in a title, or skipped too far already.
    fn skip_unreadable(&mut self) -> bool {
        if !self.title.is_some_and(|t| t > 0) || self.skips >= MAX_SKIPS {
            return false;
        }
        if self.skips == 0 || self.skip_from.is_none() {
            self.skip_from = Some((self.dvd.position(), self.dvd.read_time()));
        }
        let Some((block, time)) = self.skip_from else {
            return false;
        };
        // Each skip goes further from where the first was.
        let result = match block {
            Some(block) => {
                let to = block.saturating_add(skip_blocks(self.skips));
                tracing::warn!(
                    block,
                    to,
                    ?time,
                    "part of the DVD can't be read; skipping it"
                );
                self.dvd.seek_block(to)
            }
            None => {
                let to = time + SKIP_STEP * 2u32.pow(self.skips);
                if self.playlist.as_ref().is_some_and(|p| to >= p.duration) {
                    return false;
                }
                tracing::warn!(?time, ?to, "part of the DVD can't be read; skipping it");
                self.dvd.seek(to)
            }
        };
        self.skips += 1;
        self.read_since_skip = 0;
        match result {
            Ok(()) => true,
            Err(e) => {
                tracing::warn!(error = %e, "couldn't skip");
                false
            }
        }
    }

    fn nav_packet(&mut self) {
        if self.skips > 0 {
            self.read_since_skip += 1;
            if self.read_since_skip >= READ_AFTER_SKIP {
                tracing::info!(from = ?self.skip_from.map(|(_, t)| t), to = ?self.dvd.read_time(), "read on past the part skipped");
                self.skips = 0;
                self.skip_from = None;
            }
        }
        let buttons = self.dvd.highlight(false).is_some();
        if buttons != self.buttons {
            self.buttons = buttons;
            self.emit(EngineEvent::Navigation(Event::MenuActive(buttons)));
            self.redraw();
        }
        if self.title.is_some_and(|t| t > 0)
            && let Some(t) = self.dvd.nav_timing()
        {
            if self.timing.len() >= TIMING_KEPT {
                self.timing.pop_front();
            }
            self.timing.push_back(Span {
                start: i64::from(t.start_ptm),
                end: i64::from(t.end_ptm),
                // libdvdnav's title time of this VOBU: the cells before
                // (bar other angles') plus how far into its cell it is. Not
                // the cell event's start plus `cell_elapsed`: on some discs
                // that start is wrong (Dark City says 0.47 s for chapter 2's
                // cell, which starts at 115.2 s).
                time: self.dvd.read_time(),
            });
        }
    }

    fn cell(&mut self) {
        let now = if self.dvd.in_title() {
            self.dvd.title_and_chapter()
        } else {
            None
        };
        let title = now.map_or(0, |(t, _)| t);
        if self.title != Some(title) {
            tracing::info!(title, "DVD title");
            self.title = Some(title);
            self.chapter = None;
            self.timing.clear();
            self.emit(EngineEvent::Navigation(Event::Title(title)));
            // In a title, the remote's Menu button: the DVD's root menu.
            self.emit(EngineEvent::Navigation(Event::PopupAvailable(title > 0)));
            if title > 0 {
                self.title_started(title);
            }
        }
        if let Some((_, chapter)) = now
            && self.chapter != Some(chapter)
        {
            self.chapter = Some(chapter);
            self.emit(EngineEvent::Navigation(Event::Chapter(chapter)));
        }
    }

    fn title_started(&mut self, title: u32) {
        let (duration, chapters) = self
            .dvd
            .describe_title(title as i32)
            .unwrap_or((Duration::ZERO, vec![Duration::ZERO]));
        let (angle, angles) = self.dvd.angle();
        let info = PlaylistInfo {
            playlist: title,
            duration,
            chapters,
            clips: Vec::new(),
            angle_count: angles.min(9) as u8,
        };
        self.emit(EngineEvent::Playlist(info.clone()));
        self.playlist = Some(info);
        if angles > 1 {
            self.emit(EngineEvent::Navigation(Event::Angle(angle - 1)));
        }
        self.read_streams();
        if let Some(time) = self.pending_seek.take() {
            tracing::info!(?time, "resuming");
            match self.dvd.seek(time) {
                Ok(()) => self.jumped(),
                Err(e) => tracing::warn!(error = %e, "couldn't resume; playing from the start"),
            }
        }
    }

    /// Title time of what's being shown.
    fn time(&mut self) -> Duration {
        let shown = self.sink.pts().and_then(|pts| {
            let i = self
                .timing
                .iter()
                .position(|s| s.start <= pts && pts < s.end)?;
            self.timing.drain(..i);
            let s = self.timing.front()?;
            Some(s.time + bloom_dvd::ticks(pts - s.start))
        });
        if let Some(t) = shown {
            self.last_time = t;
        } else if self.last_time.is_zero() {
            self.last_time = self.dvd.read_time();
        }
        self.last_time
    }

    fn report_position(&mut self) {
        let Some(title) = self.title else { return };
        let time = self.time();
        self.emit(EngineEvent::Position(PlaybackPosition {
            title,
            playlist: title,
            time,
        }));
    }

    /// The streams of the title set (or menu) now playing.
    fn read_streams(&mut self) {
        self.audio = self.dvd.audio_streams();
        self.spus = self.dvd.spu_streams();
        self.choose_wanted_subtitles();
        let streams = streams(&self.dvd, &self.audio, &self.spus);
        if streams != self.streams {
            self.streams = streams.clone();
            self.emit(EngineEvent::Streams(streams));
        }
        self.choose_audio();
        self.report_subtitles();
    }

    /// Played without menus: once in the film, show subtitles in the most
    /// wanted language it has (unless the viewer's chosen already).
    fn choose_wanted_subtitles(&mut self) {
        let in_title = self.title.is_some_and(|t| t != 0) && self.dvd.in_title();
        if !in_title || self.spus.is_empty() {
            return;
        }
        let Some(wanted) = self.want_subtitles.take() else {
            return;
        };
        if self.user_spu.is_some() {
            return;
        }
        let preferences = crate::SubtitlePreferences {
            forced: false,
            ..wanted
        };
        let tracks = self.spus.iter().map(|s| {
            (
                u32::from(s.logical),
                s.language.as_deref().unwrap_or_default(),
                false,
            )
        });
        if let Some(logical) = preferences.choose(tracks, "") {
            tracing::info!(logical, "DVD subtitles in a preferred language");
            self.user_spu = Some(u8::try_from(logical).ok());
        }
    }

    /// Play the audio stream the viewer chose, else the disc's.
    fn choose_audio(&mut self) {
        let stream = self
            .user_audio
            .and_then(|logical| self.audio.iter().find(|a| a.logical == logical))
            .or_else(|| {
                let physical = self.disc_audio?;
                self.audio.iter().find(|a| a.physical == physical)
            })
            .or(self.audio.first());
        let id = stream.map(bloom_dvd::AudioStream::stream_id);
        let number = stream.map(|a| u32::from(a.logical) + 1);
        if id != self.selected_audio {
            tracing::info!(?id, ?number, "DVD audio stream");
            self.selected_audio = id;
            self.sink.select_audio(id);
            self.emit(EngineEvent::Navigation(Event::AudioStream(number)));
        }
    }

    /// The physical subpicture stream to show, and whether all of it is
    /// (else just its forced subpictures). Menus always show theirs.
    fn spu_shown(&self) -> Option<(u8, bool)> {
        let in_menu = self.title == Some(0) || !self.dvd.in_title();
        match self.user_spu {
            _ if in_menu => self
                .dvd
                .active_spu()
                .or(self.disc_spu)
                .map(|(stream, _)| (stream, true)),
            Some(Some(logical)) => self
                .spus
                .iter()
                .find(|s| s.logical == logical)
                .map(|s| (s.physical, true)),
            Some(None) => self.disc_spu.map(|(stream, _)| (stream, false)),
            None => self.disc_spu,
        }
    }

    /// Tell the player which subtitles are showing, if that's changed.
    fn report_subtitles(&mut self) {
        let Some((physical, all)) = self.spu_shown() else {
            return;
        };
        let number = self
            .spus
            .iter()
            .find(|s| s.physical == physical)
            .map(|s| u32::from(s.logical) + 1);
        let now = (number, all && number.is_some());
        if self.sent_spu != Some(now) {
            self.sent_spu = Some(now);
            if number.is_some() {
                self.emit(EngineEvent::Navigation(Event::PgTextStStream(number)));
            }
            self.emit(EngineEvent::Navigation(Event::PgTextStEnabled(now.1)));
        }
    }

    /// A subpicture of `stream` has been read: show it if it's wanted.
    fn subpicture(&mut self, stream: u8, sp: Subpicture) {
        let Some((shown, all)) = self.spu_shown() else {
            return;
        };
        if stream != shown || !(all || sp.forced) {
            return;
        }
        self.draw(&sp, false);
        self.shown = Some(sp);
    }

    /// Draw the subpicture shown again now (the selected button moved, or
    /// the palette changed).
    fn redraw(&mut self) {
        if let Some(sp) = self.shown.take() {
            self.draw(&sp, true);
            self.shown = Some(sp);
        }
    }

    /// Send a subpicture to the player: at its time, or `now`.
    fn draw(&mut self, sp: &Subpicture, now: bool) {
        let highlight = self.dvd.highlight(false);
        // Menus go on the menu plane (not moved about as subtitles are).
        let plane = if self.buttons || self.title == Some(0) {
            Plane::Ig
        } else {
            Plane::Pg
        };
        let pts = if now { -1 } else { sp.pts + sp.start };
        if let Some(old) = self.plane.replace(plane)
            && old != plane
        {
            (self.overlay)(OverlayUpdate::Closed { plane: old, pts });
        }
        let pixels = sp.render(&self.palette, highlight.as_ref());
        let (x, y, shown_width, shown_height) =
            self.geometry.to_frame(sp.x, sp.y, sp.width, sp.height);
        (self.overlay)(OverlayUpdate::Frame(PlaneImage {
            plane,
            x,
            y,
            width: sp.width,
            height: sp.height,
            shown_width,
            shown_height,
            pts,
            pixels: Arc::from(pixels),
        }));
        if let Some(stop) = sp.stop
            && !now
        {
            (self.overlay)(OverlayUpdate::Closed {
                plane,
                pts: sp.pts + stop,
            });
        }
    }

    fn close(&mut self, plane: Plane) {
        (self.overlay)(OverlayUpdate::Closed { plane, pts: -1 });
        if self.plane == Some(plane) {
            self.plane = None;
            self.shown = None;
        }
    }
}

/// The streams of the DVD's title set (or menu) now playing, as the player
/// lists them.
pub fn dvd_streams(dvd: &Dvd) -> Streams {
    streams(dvd, &dvd.audio_streams(), &dvd.spu_streams())
}

fn streams(dvd: &Dvd, audio: &[bloom_dvd::AudioStream], spus: &[bloom_dvd::SpuStream]) -> Streams {
    let ((_, height), _) = dvd.video_format();
    let pal = height == 576;
    Streams {
        video: vec![VideoTrack {
            coding_type: 0x02,
            // 480i / 576i, at 29.97 / 25 frames a second.
            format: if pal { 2 } else { 1 },
            rate: if pal { 3 } else { 4 },
        }],
        audio: audio
            .iter()
            .map(|a| AudioTrack {
                number: u32::from(a.logical) + 1,
                pid: a.stream_id(),
                language: bloom_dvd::to_639_2(a.language.as_deref()),
                coding_type: match a.format {
                    bloom_dvd::AudioFormat::Lpcm => 0x80,
                    bloom_dvd::AudioFormat::Dts => 0x82,
                    bloom_dvd::AudioFormat::Mpeg => 0x03,
                    _ => 0x81,
                },
                format: match a.channels {
                    1 => 1,
                    2 => 3,
                    _ => 6,
                },
            })
            .collect(),
        subtitles: spus
            .iter()
            .map(|s| SubtitleTrack {
                number: u32::from(s.logical) + 1,
                pid: u16::from(s.physical),
                language: bloom_dvd::to_639_2(s.language.as_deref()),
                text: false,
                title: None,
            })
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skips_finely_then_further() {
        assert_eq!(skip_blocks(0), 128);
        assert_eq!(skip_blocks(15), 2048);
        assert_eq!(skip_blocks(16), 4096);
        assert_eq!(skip_blocks(MAX_SKIPS - 1), 16384);
    }

    #[test]
    fn places_pictures_on_the_frame() {
        let wide = Geometry {
            width: 720.0,
            height: 576.0,
            wide: true,
        };
        assert_eq!(wide.to_frame(0, 0, 720, 576), (0, 0, 1920, 1080));
        assert_eq!(wide.on_picture(960, 540), Some((360, 288)));

        let narrow = Geometry {
            width: 720.0,
            height: 480.0,
            wide: false,
        };
        // 4:3 in the middle of 16:9: 1440 wide, from x = 240.
        assert_eq!(narrow.to_frame(0, 0, 720, 480), (240, 0, 1440, 1080));
        assert_eq!(narrow.on_picture(100, 10), None, "left of the picture");
        assert_eq!(narrow.on_picture(240 + 2 * 360, 540), Some((360, 240)));
    }
}
