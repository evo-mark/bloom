//! Main player window: disc picker, video surface, menu overlays, status bar.

use std::borrow::Cow;

use rust_i18n::t;
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use bloom_disc::overlay::{OverlayUpdate, Plane, PlaneImage};
use bloom_disc::{DiscInfo, Event, Key, Region, find_discs};
use bloom_engine::disc::{Uo, UoMask};
use bloom_engine::{
    Command, DiscTitle, Engine, EngineConfig, EngineEvent, NullSink, PlaybackPosition,
    PlaylistInfo, PtsClock, StartMode, StreamSink, Streams, is_media_file,
};
use bloom_media::{
    AudioDevice, FfmpegSink, MusicPlayer, SongId, SubtitleEvent, VideoControl, VideoFrame, waveform,
};
use gpui::{
    AnyElement, AnyWindowHandle, Context, Div, FocusHandle, MouseButton, MouseDownEvent,
    MouseMoveEvent, NavigationDirection, ObjectFit, PathPromptOptions, Pixels, Point, RenderImage,
    ScrollDelta, ScrollEvent, SharedString, Size, StyleRefinement, Subscription, Task,
    UniformListScrollHandle, WeakEntity, Window, WindowHandle, div, img, prelude::*, px, svg,
};
use image::{Frame, RgbaImage};

use super::add_key::{self, AddKeyState};
use super::app_menu::{self, RecentItem};
use super::art_menu::{self, ArtMenu};
use super::audio_cd::{self as audio_cd_ui, CdImport, CdMenu, ImportEvent, ImportPhase};
use super::autocomplete::AutocompleteState;
use super::breadcrumbs::{self, Crumb};
use super::chapter_dialog::{self, ChapterDialog, ChapterNaming, DialogKey};
use super::controls::{self, ControlsModel, ControlsState};
use super::disc_picker::{self, DiscPicker, PickerModel, Probe, Probes};
use super::drop_prompt::{self, DropAnswer, DropPrompt, Dropped, Media};
use super::file_subs::FileSubtitles;
use super::frames::{FrameQueue, Refresh, Shown};
use super::framing::{self, AspectRatio, AutoCrop, Crop, CropMode};
use super::home::{self, HomeModel};
use super::hover::{self, HoverFilter};
use super::image_cache::Pictures;
use super::inertia::{Inertia, Scrollers};
use super::key_toast::{self, KeyToast};
use super::media_menu::{
    self, AudioChoice, MediaAnchor, MediaMenuModel, MediaTab, PlaybackView, SecondaryView,
    SubtitleChoice, SubtitlePick, language_name,
};
use super::music::{self, SearchBox};
use super::opensubtitles_dialog::{self, SearchState, Status as SearchStatus, edit_query};
use super::overlay::{self, text_button};
use super::pip::{self, MiniPlayer};
use super::playlists::{
    self as playlist_ui, ItemMenu as PlaylistItemMenu, NameDialog, Naming, NewItems,
    Picker as PlaylistPicker,
};
use super::presence::Presence;
use super::previews::SeekPreviews;
use super::queue_panel::{QueueEntry, QueueKind, QueueModel, QueueScroll};
use super::quick_menu::{self, QuickMenu};
use super::recent::{self, RecentModel, RecentTab, SongItem, VideoArt, VideoItem};
use super::resume_prompt;
use super::settings::{
    self, IntegrationsState, KeySection, KeysState, LibreFmLink, PrivacyState, SettingsPage,
    SkipEdit, SkipFields, SkipLength,
};
use super::shortcut_editor::{self, ShortcutEditor};
use super::shortcuts;
use super::sidebar::{self, SidebarItem};
use super::song_menu::{self, SongMenu, SongMenuModel};
use super::subtitle_text;
use super::tag_editor::{self, Status as TagStatus, TagEditor};
use super::text_field::Edit;
use super::theme::{self, colors};
use super::title_bar::{self, SidebarToggle};
use super::unlock::{self, Unlock};
use super::update_prompt::{self, UpdateState};
use super::video_card::{self, VideoCard};
use super::video_details::{
    self, DetailsEditor, Field as DetailsField, ItemMenu, Target as DetailsTarget,
};
use super::a11y::RowClick;
use super::file_actions;
use super::video_menu::ChapterChoice;
use super::video_menu::{self, VideoMenuModel, VideoSub};
use super::videos::{self, VideosModel, VideosTab};
use super::*;
use super::{insert_prompt, play_prompt};
use crate::audio_cd::{self, AudioCd, TrackCheck};
use crate::config::{
    AlbumSort, ArtistSort, AutoHide, ClickAction, Config, Decryption, DoubleClickAction,
    HistoryExclusion, HorizontalScrollAction, Language, MusicLayout, MusicView, PlayOnInsert,
    ReduceMotion, RestartPlayback, SKIP_SECS, ScrollAction, SongSort, TextSize, Theme, UnlockDrive,
    VideoSort, WhilePlaying,
};
use crate::desktop::{self, Desktop, MediaCommand, MediaState};
use crate::disc_probe;
use crate::drives::{self, DriveMedia, InsertWatch};
use crate::history::{
    Recent, RecentSongs, SavedAudio, SavedFraming, SavedSecondary, SavedSubtitles, SourceKind,
    Watched,
};
use crate::key_input;
use crate::library::{
    AlbumEntry, ArtistEntry, Event as LibraryEvent, Library, Snapshot, Status as LibraryStatus,
    TrackEntry,
};
use crate::makemkv::{self, UnlockError};
use crate::notifications::{Notifier, SongNotice};
use crate::opensubtitles::{self as os_api, Client as OpenSubtitles};
use crate::play_stats::{self, Listening, PlayStats};
use crate::playlists::{self, PlaylistKind, Playlists};
use crate::queues::{self, SavedQueues, SavedSong, SavedVideo};
use crate::regions::DiscRegions;
use crate::screenshot;
use crate::scrobble::{self, Scrobbler};
use crate::session::Session;
use crate::subtitles::ExternalSubtitles;
use crate::tags::{self, Field, TagError, Tags};
use crate::thumbnails::Thumbnailer;
use crate::tray::{Tray, TrayIcon, TrayState};
use crate::user_chapters::{self, UserChapter, UserChapters};
use crate::video_frames;
use crate::videos::overrides::{Override, Overrides};
use crate::{bdplus, keys};

/// Blu-ray graphics planes are always addressed in 1920x1080 coordinates.
const FRAME_W: f32 = 1920.0;
const FRAME_H: f32 = 1080.0;
const HEADER_H: f32 = 36.0;
/// How long a click on the film waits before playing / pausing, while a
/// double-click does something else (fullscreen): long enough for most
/// double-clicks, short enough not to feel slow.
const CLICK_WAIT: Duration = Duration::from_millis(250);
/// The longest gap between a double-click's clicks (gpui's on Linux).
const DOUBLE_CLICK: Duration = Duration::from_millis(400);
/// Touchpad scrolling (in pixels) that counts as one wheel step.
const SCROLL_STEP_PX: f32 = 40.0;
/// Volume change per scroll step (of the slider's 0..=1).
const SCROLL_VOLUME_STEP: f32 = 0.05;

/// How often a loading disc is checked on.
const LOAD_CHECK: Duration = Duration::from_secs(5);
/// Silence from the engine, with nothing on screen, that means the drive
/// (or disc) has stopped answering. Opening a disc, even a BD-J one
/// starting Java, is well within this.
const NOT_RESPONDING: Duration = Duration::from_secs(60);
/// Previous Chapter goes back to the start of the chapter playing once
/// it's played this long (else to the one before), as the engine does.
const RESTART_CHAPTER_AFTER: Duration = Duration::from_secs(3);
/// Next Chapter skips one starting within this of now (just sought to);
/// a chapter added this close to one of the video's own is the same.
const CHAPTER_SLACK: Duration = Duration::from_secs(1);
/// How often the session file is rewritten during playback.
const SESSION_SAVE_INTERVAL: Duration = Duration::from_secs(5);

/// Where menus and subtitles go: the 1920x1080 frame's rectangle, how far
/// subtitles rise above the controller, and the height they're kept
/// within, if any.
#[derive(Clone, Copy)]
struct OverlayPlacement {
    frame: framing::Rect,
    lift: f32,
    keep_within: Option<f32>,
}

/// How quickly the crop eases to a new one (time constant, seconds).
const CROP_EASE: f32 = 0.12;

struct OverlayLayer {
    image: Arc<RenderImage>,
    x: u16,
    y: u16,
    w: u16,
    h: u16,
}

/// Where the 16:9 video frame was last laid out, in window coordinates.
#[derive(Clone, Copy, Default)]
struct FrameRect {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}

impl FrameRect {
    /// Window position → Blu-ray frame coordinates, if inside the frame.
    fn to_frame(self, pos: gpui::Point<Pixels>) -> Option<(u16, u16)> {
        let (px_, py_) = (f32::from(pos.x) - self.x, f32::from(pos.y) - self.y);
        if self.w <= 0.0 || px_ < 0.0 || py_ < 0.0 || px_ >= self.w || py_ >= self.h {
            return None;
        }
        Some((
            (px_ / self.w * FRAME_W) as u16,
            (py_ / self.h * FRAME_H) as u16,
        ))
    }
}

#[derive(Default)]
struct NavState {
    title: Option<u32>,
    chapter: Option<u32>,
    menu_active: bool,
    popup_available: bool,
    /// Disc audio stream libbluray is playing (1-based).
    audio_stream: Option<u32>,
    /// Disc subtitle stream libbluray has selected, and whether it's shown.
    pg_stream: Option<u32>,
    pg_enabled: bool,
    /// Camera angle being shown (0-based; `None` until the disc says).
    angle: Option<u32>,
}

/// A folder holding several discs (e.g. a box set), awaiting a choice.
struct DiscChoice {
    root: PathBuf,
    discs: Vec<PathBuf>,
    start: StartMode,
}

/// A secondary audio file mixed over the disc audio.
struct SecondaryAudio {
    name: String,
    /// The file, to remember it for resume.
    path: PathBuf,
    /// Linear gain (1.0 = as recorded).
    gain: f32,
    /// Film time at which the file starts, in milliseconds.
    offset_ms: i64,
}

pub struct PlayerView {
    config: Config,
    /// Where settings are saved (`None`: no config directory).
    config_path: Option<PathBuf>,
    /// Where the "Restart playback" session is saved.
    session_path: Option<PathBuf>,
    /// Recently played sources (quick menu "Open Recent") and where they're saved.
    recent: Recent,
    recent_path: Option<PathBuf>,
    /// Chapters added in Bloom, where they're saved, and the playing
    /// playlist's own chapters (`playlist.chapters` holds both).
    user_chapters: UserChapters,
    user_chapters_path: Option<PathBuf>,
    own_chapters: Vec<Duration>,
    /// What's in the playing file (path, fingerprint), once read: what its
    /// added chapters are kept under.
    file_fingerprint: Option<(PathBuf, String)>,
    chapter_dialog: Option<ChapterDialog>,
    /// Songs played lately (the Recent page's Audio tab) and their file.
    recent_songs: RecentSongs,
    recent_songs_path: Option<PathBuf>,
    /// The Recent page's tab, if one's been picked (else the one with the
    /// latest item).
    recent_tab: Option<RecentTab>,
    /// The Recent page is asking to be sure before clearing.
    recent_confirm: bool,
    /// The Videos page's films and shows, and whether they're still being
    /// looked for (and at TheTVDB).
    videos: Arc<crate::videos::Library>,
    videos_scanning: bool,
    _videos_scan: Option<Task<()>>,
    videos_tab: VideosTab,
    /// The show open on the Videos page (its [`Show::override_key`](crate::videos::Show)), and its season showing.
    videos_show: Option<String>,
    videos_season: Option<u32>,
    /// Blu-rays in the drives (from the drive watch), to tell which
    /// recent discs are still in.
    loaded_discs: Vec<DriveMedia>,
    /// How many video files of each type the video folders hold (`None`
    /// while counting), for Settings → Library.
    video_types: Option<BTreeMap<String, usize>>,
    _video_count: Option<Task<()>>,
    /// Open settings page, if the settings panel is shown.
    settings: Option<SettingsPage>,
    /// The video's right-click menu is open, at this point.
    video_menu: Option<Point<Pixels>>,
    /// Its submenus open (Video, then Aspect Ratio or Crop).
    video_sub: VideoSub,
    /// The disc's titles, once the engine has listed them (for the
    /// right-click menu's Titles).
    disc_titles: Option<Vec<DiscTitle>>,
    /// Video → Aspect Ratio and Crop, for what's playing.
    aspect_ratio: AspectRatio,
    crop_mode: CropMode,
    /// "Auto" crop's bars, and the crop on screen (easing toward the one
    /// wanted) and when it last moved.
    auto_crop: AutoCrop,
    shown_crop: Crop,
    crop_moved: Option<Instant>,
    /// The shape of the last frame shown (width ÷ height).
    last_aspect: f32,
    /// Window is fullscreen (cached each render): the header then floats
    /// over the video instead of taking space from it.
    fullscreen: bool,
    /// Pointer is near the top edge (reveals the header in fullscreen).
    pointer_at_top: bool,
    /// The About dialog is open.
    about_open: bool,
    /// How Bloom was installed (which decides how it's updated).
    install: crate::updates::Install,
    /// Looking for and installing updates.
    update_state: UpdateState,
    /// The update dialog is up (while there's something to show in it).
    update_prompt: bool,
    /// Settings pages whose "Advanced Options" are expanded.
    advanced_open: std::collections::HashSet<SettingsPage>,
    /// The page whose "Advanced Options" are opening or closing, and that
    /// animation's generation.
    advanced_animation: Option<(SettingsPage, u32)>,
    _advanced_timer: Option<Task<()>>,
    /// "Reset all settings?" is being asked.
    reset_confirm: bool,
    /// "Move to Trash…" asking first.
    trash_confirm: Option<file_actions::TrashConfirm>,
    /// Where each settings slider is on screen (by id), set while drawing.
    slider_bounds: settings::SliderBounds,
    /// The settings slider being dragged.
    slider_drag: Option<settings::SliderDrag>,
    /// Which settings select has its option list open.
    open_select: Option<&'static str>,
    /// Settings → Keys.
    keys: KeysState,
    /// Settings → Privacy: the "Never remember" field and "Clear history".
    privacy: PrivacyState,
    /// Settings → Subtitles → "Font".
    pub(super) subtitle_font: AutocompleteState,
    /// Settings → Audio: the folder field and the audio found.
    /// Settings → Integrations: the ListenBrainz token field and the
    /// Libre.fm sign-in.
    integrations: IntegrationsState,
    /// Signing in to Libre.fm (dropped to give up).
    _librefm_link: Option<Task<()>>,
    /// Sends what's played to ListenBrainz and Libre.fm.
    scrobbler: Scrobbler,
    /// Settings → Controls: the skip length fields.
    skip_fields: SkipFields,
    /// "Edit Keyboard Shortcuts", while open.
    shortcut_editor: Option<ShortcutEditor>,
    /// Scrolling over the video not yet used, in steps (x, y).
    scroll_steps: (f32, f32),
    /// When a select was last closed (see `toggle_select`).
    select_closed: Option<(&'static str, Instant)>,
    /// "Restart playback: Ask" — the session offered for resuming.
    resume_prompt: Option<Session>,
    /// "Play disc on insert: Ask" — the disc just put in a drive.
    insert_prompt: Option<DriveMedia>,
    /// Watches the drives for Blu-rays and DVDs being put in.
    _insert_watch: Task<()>,
    /// The optical drive the disc playing is in, with the disc's label
    /// (`None`: not playing from a drive).
    drive: Option<DriveMedia>,
    /// Unlocking the drive for a 4K disc (MakeMKV), if under way.
    unlock: Option<Unlock>,
    /// Drives MakeMKV has unlocked since their disc went in: if the disc
    /// still can't be decrypted, unlocking again won't help.
    unlock_tried: std::collections::HashSet<PathBuf>,
    /// What to reopen once the drive is unlocked.
    unlock_resume: Option<(PathBuf, StartMode)>,
    /// Regions that discs turned out to need (Automatic region), and where
    /// they're saved.
    disc_regions: DiscRegions,
    disc_regions_path: Option<PathBuf>,
    /// How often each song's been played.
    play_stats: PlayStats,
    play_stats_path: Option<PathBuf>,
    /// Where the queues are kept between runs, and what was last written
    /// there (less the song's position), so only changes are.
    queues_path: Option<PathBuf>,
    queues_saved: String,
    /// The disc being tried in other regions after a region warning, and
    /// the regions tried so far.
    region_tries: Option<(String, Vec<Region>)>,
    /// A disc taken out mid-film, and where: put back in the same drive, it
    /// resumes there.
    removed: Option<(DriveMedia, PlaybackPosition)>,
    /// "Open Disc", while open.
    disc_picker: Option<DiscPicker>,
    /// Open Disc → Add Key…, over the disc picker.
    add_key: Option<AddKeyState>,
    /// Your playlists, and where they're kept.
    playlists: Playlists,
    playlists_path: Option<PathBuf>,
    /// Pictures loaded from files, drawn through [`super::image_cache::cached_img`]: kept while
    /// this is.
    _pictures: Entity<Pictures>,
    /// The page and a song's controller, as views of their own (made when
    /// first drawn): see [`PageView`].
    page_view: Option<Entity<PageView>>,
    song_bar: Option<Entity<SongBar>>,
    /// Whether the files the Home and Recent pages show are still there.
    presence: Presence,
    /// Audio CDs in the drives, once read (the Audio CD page shows the
    /// first), and the drives whose CD is being read.
    audio_cds: Vec<AudioCd>,
    cds_reading: std::collections::HashSet<PathBuf>,
    /// The drives have been looked at once: discs found from now on were
    /// put in while Bloom was open (and are shown when they've been read).
    cds_looked: bool,
    /// A CD being imported, and asking which library folder to.
    cd_import: Option<CdImport>,
    /// Audio CD tracks' waveforms, by disc ID (see [`crate::cd_waveforms`]).
    cd_waveforms: HashMap<String, crate::cd_waveforms::DiscWaveforms>,
    /// Measuring a disc's waveforms, while its drive has nothing else to do.
    cd_measuring: Option<CdMeasuring>,
    /// Discs whose waveforms couldn't be measured (not tried again until
    /// they're put back).
    cd_measure_failed: BTreeSet<String>,
    /// The drive a song is being opened from.
    cd_song_opening: Option<PathBuf>,
    cd_folder_dialog: bool,
    /// The Audio CD page's selected tracks (indexes), and the last one
    /// clicked (where a Shift-click's run starts).
    cd_selected: BTreeSet<usize>,
    cd_anchor: Option<usize>,
    cd_menu: Option<CdMenu>,
    /// The tracks (indexes) to import once a folder's chosen.
    cd_import_tracks: Vec<usize>,
    /// The Videos page's pictures, by film or episode: see [`ArtIndex`].
    art_index: RefCell<Option<ArtIndex>>,
    /// Counts changes to the playlists, and the latest written (so an
    /// older write finishing late never wins).
    playlists_changes: u64,
    playlists_written: Arc<std::sync::Mutex<u64>>,
    /// The Playlists page's tab, and the playlist open on it.
    playlists_tab: PlaylistKind,
    playlist_open: Option<u64>,
    /// "Delete" pressed on the playlist open: asking to be sure.
    playlist_confirm_delete: bool,
    /// "Add to playlist", the menu of an item in the playlist open, and
    /// the dialog naming one.
    playlist_picker: Option<PlaylistPicker>,
    playlist_item_menu: Option<PlaylistItemMenu>,
    playlist_name: Option<NameDialog>,
    /// Frames from played video files that have no picture of their own
    /// (by the file), those already tried (taken or not), and which
    /// clearing of the history they're since.
    played_frames: HashMap<PathBuf, PathBuf>,
    frames_tried: std::collections::HashSet<PathBuf>,
    frames_era: u64,
    /// What's on the disc in each drive, as last read.
    disc_probes: Probes,
    /// Latest playback position reported by the engine.
    position: Option<PlaybackPosition>,
    /// Duration / chapters of the playing playlist.
    playlist: Option<PlaylistInfo>,
    paused: bool,
    /// On-screen playback controller visibility.
    pub(super) controls: ControlsState,
    /// The film's controls are the small floating ones (Settings →
    /// Interface → "Start in compact mode" sets how Bloom starts).
    compact_controls: bool,
    /// The window's title as last set (set again when it differs).
    shown_title: String,
    /// The window's size and place changing (saved a moment after it
    /// stops, with "Remember size and position" on).
    _bounds: Subscription,
    _window_save: Option<Task<()>>,
    /// The window is an X11 one: "Keep on top" works.
    on_x11: bool,
    /// What the window manager was last asked about "Keep on top".
    kept_above: Option<bool>,
    /// Resize the window to the next frame's size ("Resize window to fit
    /// video"), and the size worked out from it (applied when drawn).
    fit_next_frame: bool,
    fit_to: Option<(f32, f32)>,
    /// Wakes up to hide the controller after it goes idle.
    _controls_timer: Option<Task<()>>,
    /// Pointer position over the seek bar (0..=1).
    seek_hover: Option<f32>,
    /// Seek-bar preview thumbnails for the playing playlist.
    previews: Option<SeekPreviews>,
    /// Output devices, listed when Settings opens.
    audio_devices: Vec<AudioDevice>,
    /// Video settings shared with the video pipeline (HDR, hardware
    /// decoding, the size frames are shown at).
    video_control: Arc<VideoControl>,
    /// The main window (restored when picture-in-picture ends); `None`
    /// while closed to the tray.
    main_window: Option<AnyWindowHandle>,
    /// The tray icon, while "Minimise to tray on close" is on.
    tray: Option<Tray>,
    /// The window's closed to the tray (and where it was, to reopen it).
    in_tray: bool,
    /// Song notifications, started the first time one's shown.
    notifier: Option<Notifier>,
    tray_bounds: Option<gpui::WindowBounds>,
    /// Where the desktop's and tray's requests go.
    media_tx: async_channel::Sender<MediaCommand>,
    /// The picture-in-picture mini-player, while it's open.
    pip: Option<WindowHandle<MiniPlayer>>,
    /// The compositor can show the mini-player (layer shell).
    pip_supported: bool,
    /// The monitor the mini-player is on, and its size as gpui reports it.
    pip_display: Option<gpui::DisplayId>,
    pip_screen: Size<Pixels>,
    /// The video frame last drawn (without overlays), for screenshots.
    on_screen: Option<(Arc<RenderImage>, i64)>,
    /// A brief message shown over the video (e.g. "Screenshot saved").
    notice: Option<SharedString>,
    _notice_timer: Option<Task<()>>,
    /// Dragging the volume slider.
    volume_drag: bool,
    /// How fast playback goes (1.0: normal): the Playback tab's Speed. Kept
    /// from one video to the next.
    speed: f32,
    speed_drag: bool,
    speed_bounds: Rc<Cell<Option<gpui::Bounds<Pixels>>>>,
    /// The file's playing backwards.
    reverse: bool,
    /// The sleep timer, if it's set; its ticks stop when this moves on.
    sleep: Option<SleepTimer>,
    sleep_generation: u64,
    /// How far (1 down to 0) the sleep timer has faded the sound out.
    sleep_fade: f32,
    /// Disc subtitle streams of what's playing.
    streams: Streams,
    /// A loaded external subtitle file, and whether it's the one shown.
    external_subs: Option<ExternalSubtitles>,
    external_active: bool,
    /// The open media popover: which button it hangs from and its tab.
    media_menu: Option<(MediaAnchor, MediaTab)>,
    /// Last media tab switch: the tab left and a switch counter (drives
    /// the slide animation).
    media_transition: Option<(MediaTab, usize)>,
    /// Secondary audio file mixed over the disc audio.
    secondary: Option<SecondaryAudio>,
    /// The "Search OpenSubtitles" dialog, while open.
    os_search: Option<SearchState>,
    /// A song's right-click menu, while open.
    song_menu: Option<SongMenu>,
    /// The songs selected on the Music tab (Ctrl- and Shift-click), and the
    /// one a Shift-click's run starts from.
    song_selected: music::Selected,
    song_anchor: Option<PathBuf>,
    /// The right-click menu on an album's cover or an artist's picture.
    art_menu: Option<ArtMenu>,
    /// The "Edit tags" dialog, while open.
    tag_editor: Option<TagEditor>,
    /// What the disc forbids right now (seeking, skipping, pausing...):
    /// those controls are greyed out and refused.
    blocked: UoMask,
    /// Give keyboard focus back to the player on the next render (after a
    /// dialog with a text field closes).
    refocus_player: bool,
    /// Saved subtitle choice to apply once the disc reports its tracks
    /// (when resuming).
    pending_subtitles: Option<SavedSubtitles>,
    /// A saved audio track waiting for the disc to report its tracks.
    pending_audio: Option<SavedAudio>,
    /// A secondary audio file being opened (and its mix when restored).
    loading_secondary: Option<SavedSecondary>,
    /// Last reported playback time and when it was reported, to time
    /// external subtitles between position updates.
    clock: Option<(Duration, Instant)>,
    /// The volume slider's on-screen bounds (set during paint).
    volume_bounds: Rc<Cell<Option<gpui::Bounds<Pixels>>>>,
    /// The seek bar's on-screen bounds (set while drawing the controller).
    seek_bounds: Rc<Cell<Option<gpui::Bounds<Pixels>>>>,
    /// Whether the sidebar rail is open (and its toggle's animation).
    sidebar: SidebarToggle,
    /// Whether nothing was playing at the last frame: the rail opens by
    /// itself when playback stops, and closes when it starts.
    idle: Option<bool>,
    /// The rail's selected section.
    sidebar_item: SidebarItem,
    /// Width the rail takes from the window this frame (it slides).
    rail_space: f32,
    /// The quick ("more") menu, while open.
    quick_menu: Option<QuickMenu>,
    session_saved: Instant,
    _quit: Subscription,
    /// The desktop's light/dark preference (for the "System" theme).
    appearance: gpui::WindowAppearance,
    _appearance: Subscription,
    /// "Pause video when minimised" paused playback, so it carries on when
    /// the window is back.
    paused_while_hidden: bool,
    _visibility: Subscription,
    /// Whether the main window has the focus.
    _activation: Subscription,
    /// The main window lost the focus (minimised) since the mini-player
    /// opened: its coming back (e.g. from the dock) ends the mini-player.
    main_left_for_pip: bool,
    /// The playback command a shortcut just ran, shown briefly.
    key_toast: Option<KeyToast>,
    _key_toast_timer: Option<Task<()>>,
    /// The subtitles the Cycle Subtitles shortcut last chose, and when: the
    /// next press goes on from there (the engine confirms later), and the
    /// toast names it.
    cycled_subtitles: Option<(SubtitlePick, SharedString, Instant)>,
    /// What Next Audio chose, and when (for its toast).
    cycled_audio: Option<(SharedString, Instant)>,
    _keystrokes: Subscription,
    /// Media keys, the panel's media controls, keeping the screen on.
    desktop: Desktop,
    _media_commands: Task<()>,
    /// Hears when another program starts playing.
    _other_players: Task<()>,
    /// Fading the music out, to pause it for another program.
    fade: Option<Task<()>>,
    /// The music library (indexing in the background) and what it last
    /// sent: the albums and artists, and what it's doing.
    library: Library,
    music: Arc<Snapshot>,
    library_status: LibraryStatus,
    /// What the Music tab's search field holds (artists are matched by
    /// name, albums by title), and its focus.
    music_search: String,
    music_search_focus: FocusHandle,
    /// The Videos page's search, and where its list is scrolled to.
    videos_search: String,
    videos_search_focus: FocusHandle,
    videos_scroll: UniformListScrollHandle,
    /// The Videos grid's or list's scrollbar, and a show page's.
    videos_bar: super::scrollbar::Bar,
    videos_show_bar: super::scrollbar::Bar,
    /// The genre the films and the shows are narrowed to (`None`: all).
    films_genre: Option<String>,
    shows_genre: Option<String>,
    /// A show's page on it.
    videos_show_scroll: gpui::ScrollHandle,
    /// A touchpad scroll on either carrying on after the fingers lift.
    videos_inertia: Inertia,
    /// Your corrections to the Videos page, as last read.
    video_overrides: Overrides,
    /// A film's or show's right-click menu, and its "Edit details…".
    video_item_menu: Option<ItemMenu>,
    details_editor: Option<DetailsEditor>,
    /// The Music tab's items in order, and what they were sorted and
    /// filtered for (view, sort, snapshot, search): worked out again only
    /// when one changes.
    music_order: Option<(MusicOrderKey, Arc<[usize]>)>,
    /// Every song in the library (for the Songs view), and the snapshot
    /// it's of.
    music_songs: Option<(usize, Arc<[music::SongRef]>)>,
    /// The artist page open, and the picture flying to or from it.
    music_nav: music::MusicNav,
    /// The song playing (never alongside a film), and what keeps its time
    /// moving on screen.
    song: Option<Song>,
    /// Songs to play after it, in order.
    song_queue: std::collections::VecDeque<SongChoice>,
    /// Discs and folders to play after the film.
    video_queue: std::collections::VecDeque<VideoChoice>,
    /// Something chosen while something of its kind plays, waiting for
    /// "Play now" or "Add to queue" (Settings → Playback → "When something
    /// is playing": Ask).
    play_prompt: Option<PlayChoice>,
    /// Files dropped on the window: play them now, or queue them?
    drop_prompt: Option<DropPrompt>,
    /// The queue panel is open.
    queue_open: bool,
    queue_scroll: QueueScroll,
    /// The playlist of a film that's played to near its end (see
    /// [`Self::watch_for_film_end`]).
    film_ending: Option<u32>,
    _song_ticker: Option<Task<()>>,
    /// Bumped by each track asked for: one that's overtaken while it opens
    /// is dropped.
    song_request: u64,
    _library_events: Task<()>,
    /// The desktop's high-contrast and reduce-motion settings, as last
    /// heard (for the "System" choices), and the task hearing them.
    desktop_prefs: crate::desktop_prefs::DesktopPrefs,
    _desktop_prefs: Task<()>,
    /// What Tab last moved to: while it has the focus, Space and Enter
    /// press it.
    keyboard_focus: Option<FocusHandle>,
    focus: FocusHandle,
    engine: Option<Engine>,
    _events: Option<Task<()>>,
    /// When the engine last said anything, to tell a disc that's loading
    /// from a drive that's stopped answering.
    engine_heard: Instant,
    /// Watches for that while a disc loads.
    _load_watch: Option<Task<()>>,
    _frames: Option<Task<()>>,
    /// Subtitles inside the playing file, as they're decoded.
    file_subs: FileSubtitles,
    _file_subs: Option<Task<()>>,
    /// Decoded frames around now, shown against `pts_clock`.
    frames: FrameQueue<VideoImage>,
    /// The sink's presentation clock (audio-driven).
    pts_clock: Option<PtsClock>,
    refresh: Refresh,
    /// The last render asked for the next refresh.
    animating: bool,
    source: Option<PathBuf>,
    choice: Option<DiscChoice>,
    disc: Option<DiscInfo>,
    nav: NavState,
    error: Option<SharedString>,
    overlays: [Option<OverlayLayer>; 2],
    frame: FrameRect,
    last_mouse: Option<(u16, u16)>,
    /// Decides which pointer positions become menu hover selections.
    hover: HoverFilter,
    /// Sends the hover once the pointer has rested (see `hover`).
    _hover_timer: Option<Task<()>>,
    /// A click on the film, waiting to play / pause in case it's the first
    /// of a double-click (dropping it cancels).
    click_pending: Option<Task<()>>,
    /// When a click on the film last played / paused, so a slow
    /// double-click can undo it.
    click_toggled: Option<Instant>,
}

/// Import a CD (on the import thread): ask AccurateRip about it, find the
/// drive's read offset if it's not known, rip every track (tagging each
/// as it's done) and check it, then (if it was read fast) read again
/// carefully any that don't match.
/// What [`import_cd`] imports, and how.
/// An audio CD's waveforms being measured (see
/// [`PlayerView::sync_cd_waveforms`]).
struct CdMeasuring {
    device: PathBuf,
    disc_id: String,
    cancel: Arc<AtomicBool>,
    _task: Task<()>,
}

struct CdImportJob {
    device: PathBuf,
    toc: bloom_media::cd::Toc,
    plan: audio_cd::Import,
    /// The tracks to import (indexes).
    tracks: Vec<usize>,
    secure: bool,
    format: bloom_media::cd::AudioFormat,
    /// The drive's read offset, if it's been found before.
    known_offset: Option<i32>,
    /// What's done with silent tracks.
    silent_tracks: crate::config::CdSilentTracks,
    /// The title a run of silent tracks combined into one gets.
    silence_title: String,
}

fn import_cd(
    job: &mut CdImportJob,
    tx: &async_channel::Sender<ImportEvent>,
    cancel: &AtomicBool,
) -> Result<(), String> {
    let CdImportJob {
        device,
        toc,
        plan,
        tracks,
        secure,
        format,
        known_offset,
        silent_tracks,
        silence_title,
    } = job;
    let (device, secure, format) = (device.as_path(), *secure, *format);
    use bloom_media::{accuraterip, cd};
    let pressings = audio_cd::accuraterip(toc).unwrap_or_else(|e| {
        tracing::warn!(error = %e, "can't check the rip against AccurateRip");
        Vec::new()
    });
    let mut offset = *known_offset;
    if offset.is_none() && !pressings.is_empty() {
        let _ = tx.send_blocking(ImportEvent::Phase(ImportPhase::FindingOffset));
        match cd::find_drive_offset(device, toc, &pressings, cancel) {
            Ok(Some(found)) => {
                offset = Some(found);
                let _ = tx.send_blocking(ImportEvent::Offset(found));
            }
            Ok(None) => tracing::info!("couldn't find the CD drive's read offset"),
            Err(_) if cancel.load(Ordering::Relaxed) => return Err("cancelled".into()),
            Err(e) => tracing::warn!(error = %e, "couldn't find the CD drive's read offset"),
        }
    }
    // Each file's tracks (indexes): silent ones left out or combined.
    let pieces = if *silent_tracks == crate::config::CdSilentTracks::Keep {
        tracks.iter().map(|&i| i..i + 1).collect()
    } else {
        // Every track, not just those chosen: the tracks are numbered as
        // the disc would be without its silence.
        let _ = tx.send_blocking(ImportEvent::Phase(ImportPhase::FindingSilence));
        let disc: Vec<cd::CdTrack> = plan.rips.iter().map(|r| r.track).collect();
        let silent = cd::silent_tracks(
            device,
            &disc,
            &mut |j, f| {
                let _ = tx.send_blocking(ImportEvent::Progress(j, f));
            },
            cancel,
        )?;
        let all: Vec<usize> = (0..disc.len()).collect();
        plan.renumber(&audio_cd::pieces(&all, &silent, *silent_tracks));
        let pieces = audio_cd::pieces(tracks, &silent, *silent_tracks);
        let quiet: Vec<usize> = tracks.iter().copied().filter(|&i| silent[i]).collect();
        if !quiet.is_empty() {
            tracing::info!(tracks = ?quiet, mode = ?silent_tracks, "silent CD tracks");
        }
        pieces
    };
    for run in pieces.iter().filter(|r| r.len() > 1) {
        plan.combine(run.clone(), silence_title);
    }
    let plan = &*plan;
    let firsts: Vec<usize> = pieces.iter().map(|r| r.start).collect();
    let _ = tx.send_blocking(ImportEvent::Planned(firsts.clone()));
    let combined = |i: usize| pieces.iter().any(|r| r.start == i && r.len() > 1);
    let check = |i: usize, sums| {
        // A combined run's checksum is nobody else's.
        if pressings.is_empty() || combined(i) {
            TrackCheck::Unchecked
        } else {
            accuraterip::confidence(&pressings, i, sums)
                .map_or(TrackCheck::Mismatch, TrackCheck::Accurate)
        }
    };
    let finish = |i: usize, check: TrackCheck| {
        if let Err(e) = plan.tag(i) {
            tracing::warn!(error = %e, "can't tag an imported track");
        }
        let _ = tx.send_blocking(ImportEvent::Checked(i, check));
    };
    let offset = offset.unwrap_or(0);
    let _ = tx.send_blocking(ImportEvent::Phase(ImportPhase::Ripping));
    let mut mismatched = Vec::new();
    let rips: Vec<cd::Rip> = firsts.iter().map(|&i| plan.rips[i].clone()).collect();
    cd::rip(
        device,
        cd::RipOptions {
            secure,
            offset,
            format,
        },
        &rips,
        &mut |j, f| {
            let _ = tx.send_blocking(ImportEvent::Progress(j, f));
        },
        &mut |j, sums| {
            let i = firsts[j];
            let checked = check(i, sums);
            if checked == TrackCheck::Mismatch {
                mismatched.push(i);
            }
            finish(i, checked);
        },
        cancel,
    )?;
    if secure || mismatched.is_empty() {
        return Ok(());
    }
    tracing::info!(tracks = ?mismatched, "reading tracks that don't match AccurateRip again");
    let _ = tx.send_blocking(ImportEvent::Phase(ImportPhase::Rereading(
        mismatched.clone(),
    )));
    let rips: Vec<cd::Rip> = mismatched.iter().map(|&i| plan.rips[i].clone()).collect();
    cd::rip(
        device,
        cd::RipOptions {
            secure: true,
            offset,
            format,
        },
        &rips,
        &mut |j, f| {
            let _ = tx.send_blocking(ImportEvent::Progress(j, f));
        },
        &mut |j, sums| {
            let i = mismatched[j];
            finish(i, check(i, sums));
        },
        cancel,
    )
}

impl PlayerView {
    pub fn new(
        config: Config,
        config_path: Option<PathBuf>,
        session_path: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let appearance = window.appearance();
        theme::apply(config.general.theme, appearance, false);
        super::motion::apply(config.general.reduce_motion, false, cx);
        let (prefs_tx, prefs_rx) = async_channel::unbounded();
        crate::desktop_prefs::watch(move |prefs| {
            let _ = prefs_tx.send_blocking(prefs);
        });
        let _desktop_prefs = cx.spawn(async move |this, cx| {
            while let Ok(prefs) = prefs_rx.recv().await {
                if this
                    .update(cx, |view, cx| view.desktop_prefs_changed(prefs, cx))
                    .is_err()
                {
                    break;
                }
            }
        });
        // Follow the desktop switching between light and dark.
        let (_appearance, _visibility, _activation) = Self::window_subscriptions(window, cx);
        Self::watch_close(window, cx);
        let _keystrokes = cx.observe_keystrokes(|view, ev, _, cx| view.keystroke_done(ev, cx));
        let (media_tx, media_rx) = async_channel::unbounded();
        let desktop = Desktop::start(media_tx.clone());
        let tray = config
            .interface
            .close_to_tray
            .then(|| Tray::start(media_tx.clone()));
        let (library_tx, library_rx) = async_channel::unbounded();
        let library = Library::start(
            config.audio.roots(),
            config.audio.hidden_extensions.clone(),
            config.audio.hidden_files.clone(),
            config.audio.download_art,
            library_tx,
        );
        let _library_events = cx.spawn(async move |this, cx| {
            while let Ok(first) = library_rx.recv().await {
                // Only the latest of each matters: skip any queued behind.
                let (mut snapshot, mut status) = (None, None);
                let mut event = Some(first);
                while let Some(e) = event.take().or_else(|| library_rx.try_recv().ok()) {
                    match e {
                        LibraryEvent::Snapshot(s) => snapshot = Some(s),
                        LibraryEvent::Status(s) => status = Some(s),
                    }
                }
                let alive = this.update(cx, |view, cx| {
                    view.library_changed(snapshot, status, cx);
                });
                if alive.is_err() {
                    break;
                }
            }
        });
        // Not tied to the window: they work while it's closed to the tray.
        let _media_commands = cx.spawn(async move |this, cx| {
            while let Ok(command) = media_rx.recv().await {
                let handled = this.update(cx, |view, cx| {
                    view.media_command(command, cx);
                });
                if handled.is_err() {
                    break;
                }
            }
        });
        let other_players = crate::other_players::watch();
        let _other_players = cx.spawn(async move |this, cx| {
            while other_players.recv().await.is_ok() {
                if this
                    .update(cx, |view, cx| view.other_player_started(cx))
                    .is_err()
                {
                    break;
                }
            }
        });
        // Record where we were, so "Restart playback" can continue from here.
        let _quit = cx.on_app_quit(|view, _| {
            view.save_session();
            view.save_queues_now();
            async {}
        });
        let video_control = VideoControl::new(config.video.hdr(), config.video.hardware_decoding);
        video_control.set_upscaling(config.video.sd_upscaling.for_video());
        let _insert_watch = Self::watch_drives(cx);
        let recent_path = Recent::default_path();
        let recent = recent_path.as_deref().map(Recent::load).unwrap_or_default();
        let user_chapters_path = UserChapters::default_path();
        let user_chapters = user_chapters_path
            .as_deref()
            .map(UserChapters::load)
            .unwrap_or_default();
        let recent_songs_path = RecentSongs::default_path();
        let recent_songs = recent_songs_path
            .as_deref()
            .map(RecentSongs::load)
            .unwrap_or_default();
        let disc_regions_path = DiscRegions::default_path();
        let play_stats_path = PlayStats::default_path();
        let start_compact = config.interface.start_compact;
        let scrobbler = Scrobbler::start(scrobble::Accounts::from_config(&config));
        bloom_media::set_equaliser(config.audio.equaliser.gains());
        Self {
            scrobbler,
            _librefm_link: None,
            config,
            config_path,
            session_path,
            recent,
            recent_path,
            user_chapters,
            user_chapters_path,
            own_chapters: Vec::new(),
            file_fingerprint: None,
            chapter_dialog: None,
            recent_songs,
            recent_songs_path,
            recent_tab: None,
            recent_confirm: false,
            videos: Arc::default(),
            videos_scanning: false,
            _videos_scan: None,
            videos_tab: VideosTab::default(),
            videos_show: None,
            videos_season: None,
            loaded_discs: drives::video_discs(),
            video_types: None,
            _video_count: None,
            settings: None,
            video_menu: None,
            video_sub: VideoSub::None,
            disc_titles: None,
            aspect_ratio: AspectRatio::default(),
            crop_mode: CropMode::default(),
            auto_crop: AutoCrop::default(),
            shown_crop: Crop::NONE,
            crop_moved: None,
            last_aspect: FRAME_W / FRAME_H,
            fullscreen: false,
            pointer_at_top: false,
            about_open: false,
            install: crate::updates::Install::detect(),
            update_state: UpdateState::Idle,
            update_prompt: false,
            advanced_open: Default::default(),
            advanced_animation: None,
            _advanced_timer: None,
            reset_confirm: false,
            trash_confirm: None,
            slider_bounds: Default::default(),
            slider_drag: None,
            open_select: None,
            keys: KeysState::default(),
            privacy: PrivacyState::new(cx.focus_handle()),
            subtitle_font: AutocompleteState::new(cx.focus_handle()),
            integrations: IntegrationsState {
                token_focus: cx.focus_handle(),
                show_token: false,
                librefm: LibreFmLink::Idle,
            },
            skip_fields: SkipFields {
                focus: std::array::from_fn(|_| cx.focus_handle()),
                editing: None,
            },
            shortcut_editor: None,
            scroll_steps: (0.0, 0.0),
            select_closed: None,
            resume_prompt: None,
            insert_prompt: None,
            _insert_watch,
            drive: None,
            removed: None,
            unlock: None,
            unlock_tried: std::collections::HashSet::new(),
            unlock_resume: None,
            disc_regions: disc_regions_path
                .as_deref()
                .map(DiscRegions::load)
                .unwrap_or_default(),
            disc_regions_path,
            play_stats: play_stats_path
                .as_deref()
                .map(PlayStats::load)
                .unwrap_or_default(),
            play_stats_path,
            queues_path: SavedQueues::default_path(),
            queues_saved: String::new(),
            region_tries: None,
            disc_picker: None,
            add_key: None,
            playlists: Playlists::default_path()
                .as_deref()
                .map(Playlists::load)
                .unwrap_or_default(),
            playlists_path: Playlists::default_path(),
            _pictures: Pictures::install(cx),
            page_view: None,
            song_bar: None,
            presence: Presence::default(),
            audio_cds: Vec::new(),
            cds_reading: Default::default(),
            cds_looked: false,
            cd_import: None,
            cd_waveforms: HashMap::new(),
            cd_measuring: None,
            cd_measure_failed: BTreeSet::new(),
            cd_song_opening: None,
            cd_folder_dialog: false,
            cd_selected: BTreeSet::new(),
            cd_anchor: None,
            cd_menu: None,
            cd_import_tracks: Vec::new(),
            art_index: RefCell::new(None),
            playlists_changes: 0,
            playlists_written: Default::default(),
            playlists_tab: PlaylistKind::default(),
            playlist_open: None,
            playlist_confirm_delete: false,
            playlist_picker: None,
            playlist_item_menu: None,
            playlist_name: None,
            played_frames: HashMap::new(),
            frames_tried: Default::default(),
            frames_era: 0,
            disc_probes: Probes::default(),
            position: None,
            playlist: None,
            paused: false,
            controls: ControlsState::default(),
            compact_controls: start_compact,
            shown_title: String::new(),
            _bounds: Self::watch_bounds(window, cx),
            _window_save: None,
            on_x11: super::window_state::x11_id(window).is_some(),
            kept_above: None,
            fit_next_frame: false,
            fit_to: None,
            _controls_timer: None,
            seek_hover: None,
            previews: None,
            audio_devices: Vec::new(),
            video_control,
            main_window: Some(window.window_handle()),
            tray,
            in_tray: false,
            notifier: None,
            tray_bounds: None,
            media_tx,
            pip: None,
            pip_supported: pip::supported(cx),
            pip_display: None,
            pip_screen: gpui::size(px(1920.), px(1080.)),
            on_screen: None,
            notice: None,
            _notice_timer: None,
            volume_drag: false,
            speed: 1.0,
            speed_drag: false,
            speed_bounds: Rc::default(),
            reverse: false,
            sleep: None,
            sleep_generation: 0,
            sleep_fade: 1.0,
            streams: Streams::default(),
            external_subs: None,
            external_active: false,
            media_menu: None,
            media_transition: None,
            secondary: None,
            os_search: None,
            song_menu: None,
            song_selected: Default::default(),
            song_anchor: None,
            art_menu: None,
            tag_editor: None,
            blocked: UoMask::NONE,
            refocus_player: false,
            pending_subtitles: None,
            pending_audio: None,
            loading_secondary: None,
            clock: None,
            volume_bounds: Rc::default(),
            seek_bounds: Rc::default(),
            sidebar: SidebarToggle::default(),
            idle: None,
            sidebar_item: SidebarItem::default(),
            rail_space: 0.0,
            quick_menu: None,
            session_saved: Instant::now(),
            _quit,
            appearance,
            _appearance,
            paused_while_hidden: false,
            _visibility,
            _activation,
            main_left_for_pip: false,
            key_toast: None,
            _key_toast_timer: None,
            cycled_subtitles: None,
            cycled_audio: None,
            _keystrokes,
            desktop,
            _media_commands,
            _other_players,
            fade: None,
            library,
            music: Arc::default(),
            library_status: LibraryStatus::default(),
            music_search: String::new(),
            music_search_focus: cx.focus_handle(),
            videos_search: String::new(),
            videos_search_focus: cx.focus_handle(),
            videos_scroll: UniformListScrollHandle::new(),
            videos_bar: Default::default(),
            videos_show_bar: Default::default(),
            films_genre: None,
            shows_genre: None,
            videos_show_scroll: gpui::ScrollHandle::new(),
            videos_inertia: Inertia::default(),
            video_overrides: Overrides::default(),
            video_item_menu: None,
            details_editor: None,
            music_order: None,
            music_songs: None,
            music_nav: Default::default(),
            song: None,
            song_queue: Default::default(),
            video_queue: Default::default(),
            play_prompt: None,
            drop_prompt: None,
            queue_open: false,
            queue_scroll: QueueScroll::default(),
            film_ending: None,
            _song_ticker: None,
            song_request: 0,
            _library_events,
            desktop_prefs: Default::default(),
            _desktop_prefs,
            keyboard_focus: None,
            focus,
            engine: None,
            _events: None,
            engine_heard: Instant::now(),
            _load_watch: None,
            _frames: None,
            file_subs: FileSubtitles::default(),
            _file_subs: None,
            frames: FrameQueue::default(),
            pts_clock: None,
            refresh: Refresh::default(),
            animating: false,
            source: None,
            choice: None,
            disc: None,
            nav: NavState::default(),
            error: None,
            overlays: [None, None],
            frame: FrameRect::default(),
            last_mouse: None,
            hover: HoverFilter::default(),
            _hover_timer: None,
            click_pending: None,
            click_toggled: None,
        }
    }

    /// Open a disc, ISO, disc folder, or a folder containing several discs.
    /// A single disc starts playing; several discs show a chooser.
    pub fn open(&mut self, path: PathBuf, start: StartMode, cx: &mut Context<Self>) {
        self.reset(cx);

        let mut discs = find_discs(&path);
        match discs.len() {
            0 => {
                self.error = Some(t!("start.no_bluray", folder = path.display()).into());
                cx.notify();
            }
            1 => self.start(discs.remove(0), start, cx),
            _ => {
                self.choice = Some(DiscChoice {
                    root: path,
                    discs,
                    start,
                });
                cx.notify();
            }
        }
    }

    /// Start playback of a disc root.
    fn start(&mut self, source: PathBuf, start: StartMode, cx: &mut Context<Self>) {
        self.stop_song(cx);
        self.reset(cx);
        // "Resize window to fit video": to the first frame's size.
        self.fit_next_frame =
            self.config.interface.fit_to_video == crate::config::FitToVideo::Always;
        let engine_config = EngineConfig {
            source: source.clone(),
            keydb: keys::active(self.config.keydb.as_deref()),
            storage_root: Config::storage_root(),
            settings: self.config.player_settings(),
            start,
            skip_menus: self.config.player.skip_menus(),
            disc_regions: if self.config.player.fixed_region().is_none() {
                self.disc_regions.all()
            } else {
                Default::default()
            },
            subtitles: self.config.subtitles.preferences(),
        };

        let (tx, rx) = async_channel::unbounded();
        // Frames arrive ~100 ms early; they're dropped (not queued) if the UI
        // falls far behind.
        let (frame_tx, frame_rx) = async_channel::bounded::<VideoFrame>(6);
        let sink: Box<dyn StreamSink> = match FfmpegSink::new(
            self.config.audio.device.as_deref(),
            self.video_control.clone(),
            move |f| {
                let _ = frame_tx.try_send(f);
            },
        ) {
            Ok(mut sink) => {
                sink.set_volume(self.gain());
                let (subs_tx, subs_rx) = async_channel::unbounded::<SubtitleEvent>();
                sink.on_subtitles(move |event| {
                    let _ = subs_tx.try_send(event);
                });
                self._file_subs = Some(cx.spawn(async move |this, cx| {
                    while let Ok(event) = subs_rx.recv().await {
                        let alive = this.update(cx, |view, cx| {
                            let gone = match event {
                                SubtitleEvent::Reset => view.file_subs.clear(),
                                SubtitleEvent::Cue(cue) => view.file_subs.add(cue),
                            };
                            for image in gone {
                                cx.drop_image(image, None);
                            }
                        });
                        if alive.is_err() {
                            break;
                        }
                    }
                }));
                self.pts_clock = sink.clock();
                Box::new(sink)
            }
            Err(e) => {
                tracing::error!(error = %e, "FFmpeg unavailable; video disabled");
                self.error = Some(t!("error.ffmpeg", error = e).into());
                Box::new(NullSink::default())
            }
        };
        match Engine::start(engine_config, sink, move |ev| {
            let _ = tx.try_send(ev);
        }) {
            Ok(engine) => {
                // The speed carries on into the next video; backwards doesn't.
                if self.speed != 1.0 {
                    engine.send(Command::SetSpeed(self.speed));
                }
                self.engine = Some(engine);
            }
            Err(e) => {
                self.error = Some(t!("error.playback_thread", error = e).into());
                cx.notify();
                return;
            }
        }

        self._events = Some(cx.spawn(async move |this, cx| {
            while let Ok(ev) = rx.recv().await {
                if this
                    .update(cx, |view, cx| {
                        view.on_engine_event(ev, cx);
                        view.publish_to_desktop();
                    })
                    .is_err()
                {
                    break;
                }
            }
        }));
        self.engine_heard = Instant::now();
        self._load_watch = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(LOAD_CHECK).await;
                let Ok(going) = this.update(cx, |view, cx| view.check_loading(cx)) else {
                    break;
                };
                if !going {
                    break;
                }
            }
        }));
        self._frames = Some(cx.spawn(async move |this, cx| {
            while let Ok(frame) = frame_rx.recv().await {
                if this
                    .update(cx, |view, cx| view.set_video(frame, cx))
                    .is_err()
                {
                    break;
                }
            }
        }));
        let drive = drives::drive_of(&source).map(|device| DriveMedia {
            label: drives::video_discs()
                .into_iter()
                .find(|m| m.device == device)
                .and_then(|m| m.label),
            device,
        });
        if self.config.privacy.save_recent && self.remembers(&source) {
            let volume = drive.as_ref().and_then(|d| d.label.as_deref());
            self.recent.touch(&source, volume);
            self.want_frames(vec![source.clone()], cx);
        }
        let resuming = matches!(start, StartMode::Resume(_));
        // The tracks chosen for it before come back when resuming, and
        // whenever a file plays again. (A disc reports its intro clips'
        // tracks first: a choice applied then would be used up on them.)
        let restore = (resuming || is_media_file(&source)) && self.remembers_choices(&source);
        if restore {
            self.restore_subtitles(&source, cx);
            self.restore_audio(&source);
        }
        if self.config.subtitles.find_files && is_media_file(&source) {
            // A choice being restored isn't to be overridden.
            let restoring = restore && self.recent.subtitles(&source).is_some();
            self.find_subtitles_beside(&source, !restoring, cx);
        }
        if is_media_file(&source) {
            self.fingerprint_file(&source, cx);
        }
        self.restore_framing(&source);
        self.drive = drive;
        self.removed = None;
        self.source = Some(source);
        self.save_session();
        cx.notify();
    }

    /// While a disc loads: if nothing's on screen and the engine's been
    /// silent for [`NOT_RESPONDING`], the drive (or disc) has most likely
    /// stopped answering, so say so instead of "Loading" for ever. False
    /// once there's no need to keep watching.
    fn check_loading(&mut self, cx: &mut Context<Self>) -> bool {
        if self.engine.is_none() || self.has_picture() {
            return false;
        }
        if self.engine_heard.elapsed() < NOT_RESPONDING || self.error.is_some() {
            return true;
        }
        tracing::warn!("nothing from the engine while loading: drive not responding?");
        self.error = Some(
            if self.drive.is_some() {
                t!("error.drive_not_responding")
            } else {
                t!("error.disc_not_responding")
            }
            .into(),
        );
        cx.notify();
        false
    }

    /// What's playing is a media file (MKV, MP4…), not a disc.
    fn playing_file(&self) -> bool {
        self.source.as_deref().is_some_and(is_media_file)
    }

    /// A video frame or menu graphics are on screen.
    fn has_picture(&self) -> bool {
        !self.frames.is_empty() || self.overlays.iter().any(Option::is_some)
    }

    /// Show the controller (or keep it up) and arm the idle timer.
    /// A disc menu is on screen: the Top Menu title, or an interactive
    /// (e.g. pop-up) menu over the film.
    fn in_menu(&self) -> bool {
        self.nav.menu_active || self.nav.title == Some(0)
    }

    /// The controller is on screen (or sliding).
    fn controls_shown(&self) -> bool {
        !self.controls.hidden()
    }

    /// How long the controller stays up once the pointer is still (Settings
    /// → Interface), or `None` if it shouldn't hide by itself right now.
    fn hide_controls_after(&self) -> Option<Duration> {
        self.auto_hide_after(self.fullscreen)
    }

    /// "Auto-hide controls" and "Hide after" for a player that is (or isn't)
    /// fullscreen: the main window's, or the mini-player's (never
    /// fullscreen).
    pub(super) fn auto_hide_after(&self, fullscreen: bool) -> Option<Duration> {
        let ui = &self.config.interface;
        let hides = match ui.auto_hide {
            AutoHide::Always => true,
            AutoHide::Fullscreen => fullscreen,
            AutoHide::Never => false,
        };
        hides.then(|| Duration::from_secs(ui.hide_after_secs.into()))
    }

    pub(super) fn controls_activity(&mut self, cx: &mut Context<Self>) {
        // No controller over disc menus (it would cover their buttons).
        if self.source.is_none() || self.in_menu() {
            return;
        }
        self.controls.activity();
        cx.notify();
        if self._controls_timer.is_some() {
            return;
        }
        self._controls_timer = Some(cx.spawn(async move |this, cx| {
            loop {
                let Ok(wait) = this.update(cx, |v, _| v.controls.hide_in(v.hide_controls_after()))
                else {
                    return;
                };
                match wait {
                    Some(d) if !d.is_zero() => cx.background_executor().timer(d).await,
                    Some(_) => {
                        let _ = this.update(cx, |v, cx| {
                            v.controls.start_hiding();
                            v._controls_timer = None;
                            cx.notify();
                        });
                        return;
                    }
                    None => {
                        let _ = this.update(cx, |v, _| v._controls_timer = None);
                        return;
                    }
                }
            }
        }));
    }

    /// "Pause video when minimised": pause as the window goes out of sight
    /// (unless the mini-player has taken over), and carry on when it's back
    /// if that pause was ours.
    /// Following the window's light/dark appearance, whether it can be
    /// seen, and whether it has the focus.
    fn window_subscriptions(
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (Subscription, Subscription, Subscription) {
        let appearance = cx.observe_window_appearance(window, |view, window, cx| {
            view.appearance = window.appearance();
            view.apply_theme(cx);
            // A monochrome tray icon follows the desktop's light or dark.
            view.update_tray();
        });
        let visibility = cx.observe_window_visibility(window, |view, visibility, _, cx| {
            view.window_visibility_changed(visibility.is_visible(), cx);
        });
        let activation = cx.observe_window_activation(window, |view, window, cx| {
            view.main_window_activation(window.is_window_active(), cx);
        });
        (appearance, visibility, activation)
    }

    /// The main window gained or lost the focus. Back after the mini-player
    /// took over (the dock icon, the task switcher): the mini-player closes,
    /// rather than both showing.
    fn main_window_activation(&mut self, active: bool, cx: &mut Context<Self>) {
        if self.pip.is_none() {
            return;
        }
        if !active {
            self.main_left_for_pip = true;
        } else if std::mem::take(&mut self.main_left_for_pip) {
            self.exit_pip(cx);
        }
    }

    /// Closing the window may only send it to the tray.
    fn watch_close(window: &mut Window, cx: &mut Context<Self>) {
        let view = cx.weak_entity();
        window.on_window_should_close(cx, move |window, cx| {
            let _ = view.update(cx, |view, cx| {
                if view.config.interface.remember_window {
                    view._window_save = None;
                    super::window_state::save(super::window_state::SavedWindow::of(
                        window.window_bounds(),
                    ));
                }
                view.close_to_tray(window, cx)
            });
            true
        });
    }

    /// A new window for the player (back from the tray).
    pub(super) fn attach_window(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        self.appearance = window.appearance();
        self.apply_theme(cx);
        (self._appearance, self._visibility, self._activation) =
            Self::window_subscriptions(window, cx);
        Self::watch_close(window, cx);
        self.main_window = Some(window.window_handle());
        self._bounds = Self::watch_bounds(window, cx);
        self.on_x11 = super::window_state::x11_id(window).is_some();
        // A new window: its title and "Keep on top" set again.
        self.shown_title.clear();
        self.kept_above = None;
    }

    /// Save the window's size and place a moment after it stops changing.
    fn watch_bounds(window: &mut Window, cx: &mut Context<Self>) -> Subscription {
        cx.observe_window_bounds(window, |view, window, cx| {
            if !view.config.interface.remember_window {
                return;
            }
            let saved = super::window_state::SavedWindow::of(window.window_bounds());
            view._window_save = Some(cx.spawn(async move |_, cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(500))
                    .await;
                cx.background_executor()
                    .spawn(async move { super::window_state::save(saved) })
                    .await;
            }));
        })
    }

    /// Apply what's waiting for the window: "Keep on top" and "Resize
    /// window to fit video".
    fn update_window(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let above = self.config.interface.always_on_top;
        if self.kept_above != Some(above) {
            // Off from the start: nothing to undo.
            let ask = above || self.kept_above.is_some();
            self.kept_above = Some(above);
            if let Some(id) = super::window_state::x11_id(window).filter(|_| ask) {
                cx.background_executor()
                    .spawn(async move {
                        if let Err(e) = super::window_state::keep_above(id, above) {
                            tracing::warn!(error = %e, "can't keep the window on top");
                        }
                    })
                    .detach();
            }
        }
        if let Some((w, h)) = self.fit_to.take()
            && !window.is_fullscreen()
            && !window.is_maximized()
            && self.pip.is_none()
        {
            // The video's pixels, as the window's (logical) size, no
            // bigger than most of the screen.
            let scale = window.scale_factor().max(0.5);
            let (w, h) = (w / scale, h / scale);
            let screen = window
                .display(cx)
                .map(|d| d.bounds().size)
                .unwrap_or(gpui::size(px(1920.), px(1080.)));
            let fit = (f32::from(screen.width) * 0.9 / w)
                .min((f32::from(screen.height) * 0.9 - HEADER_H) / h)
                .min(1.0);
            window.resize(gpui::size(px(w * fit), px(h * fit + HEADER_H)));
        }
    }

    /// The window's closing: if there's a tray to go to, keep playing
    /// there (a film pauses unless the mini-player shows it).
    fn close_to_tray(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.config.interface.close_to_tray || !self.tray.as_ref().is_some_and(Tray::shown) {
            return; // closing quits
        }
        self.tray_bounds = Some(window.window_bounds());
        if self.pip.is_none() && self.engine.is_some() && !self.paused {
            self.send_engine(Command::SetPaused(true));
            self.paused_while_hidden = true;
        }
        self.in_tray = true;
        self.main_window = None;
        self.close_popovers();
        hold_player(cx.entity(), cx);
    }

    /// Close the queue, quick menu and any open select.
    fn close_popovers(&mut self) {
        self.queue_open = false;
        self.quick_menu = None;
        self.open_select = None;
    }

    /// Bring the window forward, reopening it if it's in the tray (and
    /// carrying on with a film paused when it went there).
    pub(super) fn show_window(&mut self, cx: &mut Context<Self>) {
        if !self.in_tray {
            if let Some(main) = self.main_window {
                cx.defer(move |cx| {
                    let _ = main.update(cx, |_, window, _| window.activate_window());
                });
            }
            return;
        }
        self.in_tray = false;
        let bounds = self.tray_bounds.take().unwrap_or_else(|| {
            gpui::WindowBounds::Windowed(gpui::Bounds::centered(
                None,
                gpui::size(px(1280.), px(720. + 36.)),
                cx,
            ))
        });
        reopen_main_window(bounds, cx);
        if std::mem::take(&mut self.paused_while_hidden) && self.paused {
            self.send_engine(Command::SetPaused(false));
        }
        cx.notify();
    }

    pub(super) fn set_close_to_tray(&mut self, on: bool, cx: &mut Context<Self>) {
        self.update_config(|c| c.interface.close_to_tray = on, cx);
        if on && self.tray.is_none() {
            self.tray = Some(Tray::start(self.media_tx.clone()));
            self.update_tray();
        } else if !on {
            self.tray = None;
        }
    }

    /// The song's just started: tell the desktop, if Bloom's in the tray
    /// and Settings → Interface → "Song notifications in the tray" is on.
    fn notify_song(&mut self) {
        if !self.in_tray || !self.config.interface.song_notifications {
            return;
        }
        let Some(song) = &self.song else {
            return;
        };
        let notice = SongNotice {
            title: song.track.title.clone(),
            artist: song.artist.clone(),
            album: song.album.clone(),
            cover: song.cover.clone(),
        };
        let commands = self.media_tx.clone();
        self.notifier
            .get_or_insert_with(|| Notifier::start(commands))
            .show(notice);
    }

    /// What's playing, for the tray icon's tooltip and menu.
    fn tray_state(&self) -> TrayState {
        if self.source.is_none()
            && let Some(song) = &self.song
        {
            let detail = [song.artist.as_str(), song.album.as_str()]
                .into_iter()
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join(" – ");
            return TrayState {
                title: Some(song.track.title.clone()),
                detail: Some(detail).filter(|d| !d.is_empty()),
                paused: song.player.paused(),
                icon: self.tray_icon(),
            };
        }
        let playing = self.source.is_some() && self.engine.is_some();
        TrayState {
            title: playing.then(|| self.now_playing_title()),
            detail: None,
            paused: self.paused,
            icon: self.tray_icon(),
        }
    }

    /// The tray icon's look: Settings → Interface → "Monochrome tray icon",
    /// drawn to suit the desktop's light or dark appearance.
    fn tray_icon(&self) -> TrayIcon {
        if !self.config.interface.monochrome_tray_icon {
            return TrayIcon::Colour;
        }
        let light = matches!(
            self.appearance,
            gpui::WindowAppearance::Light | gpui::WindowAppearance::VibrantLight
        );
        TrayIcon::Monochrome { light }
    }

    /// Settings → Keys → "Use MakeMKV when needed" (applies from the next
    /// disc opened: see [`crate::mmbd`]).
    pub(super) fn set_decrypt_with_makemkv(&mut self, on: bool, cx: &mut Context<Self>) {
        let choice = if on {
            Decryption::MakeMkv
        } else {
            Decryption::Libaacs
        };
        self.update_config(|c| c.decryption = choice, cx);
        crate::mmbd::apply(choice);
    }

    pub(super) fn set_monochrome_tray_icon(&mut self, on: bool, cx: &mut Context<Self>) {
        self.update_config(|c| c.interface.monochrome_tray_icon = on, cx);
        self.update_tray();
    }

    fn update_tray(&mut self) {
        if self.tray.is_some() {
            let state = self.tray_state();
            if let Some(tray) = &mut self.tray {
                tray.update(state);
            }
        }
    }

    fn window_visibility_changed(&mut self, visible: bool, cx: &mut Context<Self>) {
        if visible {
            if std::mem::take(&mut self.paused_while_hidden) && self.paused {
                self.send_engine(Command::SetPaused(false));
                cx.notify();
            }
        } else if self.config.interface.pause_when_minimised
            && self.pip.is_none()
            && self.engine.is_some()
            && !self.paused
        {
            self.send_engine(Command::SetPaused(true));
            self.paused_while_hidden = true;
        }
    }

    pub(super) fn toggle_pause(&mut self, cx: &mut Context<Self>) {
        if self.song.is_some() {
            if !self.overlay_open() {
                self.toggle_song_pause(cx);
            }
            return;
        }
        if self.refused(self.pause_uo(), cx) {
            return;
        }
        self.send(Command::SetPaused(!self.paused));
        self.controls_activity(cx);
    }

    /// The operation pausing (or resuming) is, for the disc's mask.
    fn pause_uo(&self) -> Uo {
        if self.paused {
            Uo::PauseOff
        } else {
            Uo::PauseOn
        }
    }

    /// The disc forbids `uo` here: true, after saying so (for a shortcut or
    /// media key; its controls are greyed out already).
    fn refused(&mut self, uo: Uo, cx: &mut Context<Self>) -> bool {
        if self.song.is_some() || !self.blocked.blocks(uo) {
            return false;
        }
        self.show_notice(t!("playback.not_allowed"), cx);
        true
    }

    /// What the disc forbids, for its controls (nothing while a song plays).
    fn disc_blocked(&self) -> UoMask {
        if self.song.is_some() {
            UoMask::NONE
        } else {
            self.blocked
        }
    }

    pub(super) fn next_chapter(&mut self, cx: &mut Context<Self>) {
        if self.song.is_some() {
            // On to the next song queued, else that's the end.
            self.play_next_song(cx);
            return;
        }
        if self.refused(Uo::SkipToNextPoint, cx) {
            return;
        }
        if self.has_added_chapters() {
            // The engine knows only the video's own chapters.
            let now = self.title_time().unwrap_or_default();
            let next = self.playlist.as_ref().and_then(|p| {
                p.chapters
                    .iter()
                    .copied()
                    .find(|&c| c > now + CHAPTER_SLACK)
            });
            if let Some(next) = next {
                self.seek_to(next, cx);
            }
        } else {
            self.send(Command::NextChapter);
        }
        self.controls_activity(cx);
    }

    /// What the video menu's Chapters lists: the playing title's chapters
    /// (its own and those added, with any names given them), and the one
    /// playing.
    fn chapter_choices(&self) -> (Vec<ChapterChoice>, Option<usize>) {
        let Some(info) = &self.playlist else {
            return (Vec::new(), None);
        };
        let added = self.added_chapters();
        let chapters = info
            .chapters
            .iter()
            .map(|&start| ChapterChoice {
                start,
                added: user_chapters::added_at(&added, start).map(|c| c.name.clone()),
            })
            .collect();
        let current = self
            .title_time()
            .and_then(|t| controls::chapter_at(&info.chapters, t))
            .map(|n| n - 1);
        (chapters, current)
    }

    /// What the playing video's added chapters are kept under, if they
    /// can be: a file by what's in it (once that's been read), so it keeps
    /// them when moved or renamed; a disc by its identity (one that can't
    /// be told apart can't have any).
    fn chapter_key(&self) -> Option<String> {
        let source = self.source.as_deref()?;
        if self.playing_file() {
            let (path, fingerprint) = self.file_fingerprint.as_ref()?;
            return (path == source).then(|| user_chapters::file_key(fingerprint));
        }
        self.disc
            .as_ref()
            .and_then(|d| d.key())
            .map(|k| user_chapters::disc_key(&k))
    }

    /// Read what's in the file starting to play (in the background), for
    /// the key its added chapters are kept under. Chapters kept by its path
    /// (as they were before) move to it.
    fn fingerprint_file(&mut self, source: &Path, cx: &mut Context<Self>) {
        self.file_fingerprint = None;
        let path = source.to_path_buf();
        let reading = cx.background_executor().spawn({
            let path = path.clone();
            async move { user_chapters::fingerprint(&path) }
        });
        cx.spawn(async move |this, cx| {
            let read = reading.await;
            let _ = this.update(cx, |view, cx| {
                if view.source.as_deref() != Some(path.as_path()) {
                    return; // something else is playing now
                }
                match read {
                    Ok(fingerprint) => {
                        let key = user_chapters::file_key(&fingerprint);
                        let old = user_chapters::legacy_file_key(&path);
                        if view.user_chapters.rekey(&old, &key)
                            && let Some(store) = &view.user_chapters_path
                        {
                            view.user_chapters.save(store);
                        }
                        view.file_fingerprint = Some((path, fingerprint));
                        view.merge_user_chapters();
                        cx.notify();
                    }
                    Err(e) => {
                        tracing::warn!(error = %e, file = %path.display(), "can't read the file for its chapters");
                    }
                }
            });
        })
        .detach();
    }

    /// The chapters added to the playing title.
    fn added_chapters(&self) -> Vec<UserChapter> {
        match (self.chapter_key(), &self.playlist) {
            (Some(key), Some(info)) => self.user_chapters.get(&key, info.playlist),
            _ => Vec::new(),
        }
    }

    fn has_added_chapters(&self) -> bool {
        !self.added_chapters().is_empty()
    }

    /// The playing title's chapters: its own and those added.
    fn merge_user_chapters(&mut self) {
        let added = self.added_chapters();
        if let Some(info) = &mut self.playlist {
            info.chapters = user_chapters::merge(&self.own_chapters, &added);
        }
    }

    /// A chapter can be added here: a title is playing, and Bloom can
    /// tell which video it is.
    fn can_add_chapter(&self) -> bool {
        self.song.is_none()
            && self.playlist.is_some()
            && self.title_time().is_some()
            && !self.in_menu()
            && self.chapter_key().is_some()
    }

    /// Video menu → Chapters → "Add New Chapter": ask for a name for a
    /// chapter starting now (now: not when the name's been typed).
    pub(super) fn open_add_chapter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_add_chapter() {
            return;
        }
        let Some(at) = self.title_time() else {
            return;
        };
        // On a chapter of its own: nothing to add.
        if self
            .own_chapters
            .iter()
            .any(|&c| c.abs_diff(at) < CHAPTER_SLACK)
        {
            return;
        }
        // Numbered where it'll go.
        let number = self
            .playlist
            .as_ref()
            .map_or(0, |p| p.chapters.iter().filter(|&&c| c < at).count())
            + 1;
        self.open_chapter_dialog(ChapterNaming::Add, at, String::new(), number, window, cx);
    }

    /// Video menu → Chapters → ✎: rename the added chapter starting at `at`.
    pub(super) fn open_rename_chapter(
        &mut self,
        at: Duration,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let added = self.added_chapters();
        let Some(chapter) = user_chapters::added_at(&added, at) else {
            return;
        };
        let (at, input) = (chapter.at, chapter.name.clone().unwrap_or_default());
        let number = self
            .playlist
            .as_ref()
            .and_then(|p| p.chapters.iter().position(|&c| c == at))
            .map_or(1, |i| i + 1);
        self.open_chapter_dialog(ChapterNaming::Rename, at, input, number, window, cx);
    }

    fn open_chapter_dialog(
        &mut self,
        naming: ChapterNaming,
        at: Duration,
        input: String,
        number: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        self.chapter_dialog = Some(ChapterDialog {
            naming,
            at,
            input,
            numbered: t!("controls.chapter", chapter = number).into(),
            focus,
        });
        cx.notify();
    }

    pub(super) fn close_chapter_dialog(&mut self, cx: &mut Context<Self>) {
        self.chapter_dialog = None;
        self.refocus_player = true;
        cx.notify();
    }

    pub(super) fn chapter_dialog_key(&mut self, ev: &gpui::KeyDownEvent, cx: &mut Context<Self>) {
        let clipboard = || cx.read_from_clipboard().and_then(|c| c.text());
        let Some(dialog) = &mut self.chapter_dialog else {
            return;
        };
        match dialog.key(ev, clipboard) {
            DialogKey::Submit => self.submit_chapter_dialog(cx),
            DialogKey::Close => self.close_chapter_dialog(cx),
            DialogKey::Edited => {}
            DialogKey::Ignored => return,
        }
        cx.stop_propagation();
        cx.notify();
    }

    /// Add or rename the chapter, with the name typed (none: numbered).
    pub(super) fn submit_chapter_dialog(&mut self, cx: &mut Context<Self>) {
        let Some(dialog) = self.chapter_dialog.take() else {
            return;
        };
        self.refocus_player = true;
        let (Some(key), Some(playlist)) = (
            self.chapter_key(),
            self.playlist.as_ref().map(|p| p.playlist),
        ) else {
            cx.notify();
            return;
        };
        let name = dialog.name();
        let changed = match dialog.naming {
            ChapterNaming::Add => self.user_chapters.add(&key, playlist, dialog.at, name),
            ChapterNaming::Rename => self.user_chapters.rename(&key, playlist, dialog.at, name),
        };
        if changed {
            tracing::info!(at = ?dialog.at, naming = ?dialog.naming, "chapter saved");
            self.chapters_changed();
        }
        cx.notify();
    }

    /// Video menu → Chapters: remove the added chapter starting at `at`.
    pub(super) fn remove_chapter(&mut self, at: Duration, cx: &mut Context<Self>) {
        let (Some(key), Some(playlist)) = (
            self.chapter_key(),
            self.playlist.as_ref().map(|p| p.playlist),
        ) else {
            return;
        };
        if self.user_chapters.remove(&key, playlist, at) {
            tracing::info!(?at, "chapter removed");
            self.chapters_changed();
        }
        cx.notify();
    }

    /// Video menu → Chapters: play from the chapter starting at `at`.
    pub(super) fn go_to_chapter(&mut self, at: Duration, cx: &mut Context<Self>) {
        self.seek_to(at, cx);
        self.controls_activity(cx);
    }

    fn chapters_changed(&mut self) {
        self.merge_user_chapters();
        if let Some(path) = &self.user_chapters_path {
            self.user_chapters.save(path);
        }
    }

    /// A song was clicked: play it, unless another is playing, when
    /// Settings → Playback → "When a song is playing" decides.
    pub(super) fn choose_song(&mut self, choice: SongChoice, cx: &mut Context<Self>) {
        if self.song.is_none() {
            self.start_song(choice, cx);
        } else {
            self.choose_while_playing(PlayChoice::Song(choice), cx);
        }
    }

    /// A song was clicked: a click selects just it, Ctrl toggles it in the
    /// selection, Shift selects the run from the last clicked (adding to
    /// the selection with Ctrl); a double-click (or Enter) plays it.
    pub(super) fn click_song(&mut self, choice: SongChoice, click: RowClick, cx: &mut Context<Self>) {
        let path = choice.track.path.clone();
        let modifiers = match click {
            RowClick::Select(modifiers) => modifiers,
            RowClick::Activate => {
                self.song_anchor = Some(path);
                self.choose_song(choice, cx);
                cx.notify();
                return;
            }
            RowClick::Nothing => return,
        };
        if modifiers.shift {
            let shown: Vec<PathBuf> = self
                .shown_songs()
                .into_iter()
                .map(|s| s.track.path)
                .collect();
            let anchor = self.song_anchor.clone().unwrap_or_else(|| path.clone());
            let ends = (
                shown.iter().position(|p| *p == anchor),
                shown.iter().position(|p| *p == path),
            );
            let selected = Arc::make_mut(&mut self.song_selected);
            if !modifiers.control {
                selected.clear();
            }
            match ends {
                (Some(a), Some(b)) => selected.extend(shown[a.min(b)..=a.max(b)].iter().cloned()),
                _ => {
                    selected.insert(path.clone());
                }
            }
            if self.song_anchor.is_none() {
                self.song_anchor = Some(path);
            }
        } else if modifiers.control {
            let selected = Arc::make_mut(&mut self.song_selected);
            if !selected.remove(&path) {
                selected.insert(path.clone());
            }
            self.song_anchor = Some(path);
        } else {
            self.song_selected = Arc::new([path.clone()].into());
            self.song_anchor = Some(path);
        }
        cx.notify();
    }

    /// Ctrl+A on the Music tab: every song shown.
    pub(super) fn select_all_songs(&mut self, cx: &mut Context<Self>) {
        let all = self.shown_songs().into_iter().map(|s| s.track.path).collect();
        self.song_selected = Arc::new(all);
        cx.notify();
    }

    pub(super) fn clear_song_selection(&mut self, cx: &mut Context<Self>) {
        self.song_selected = Default::default();
        self.song_anchor = None;
        cx.notify();
    }

    /// The songs the Music tab shows, in order: an artist's page's, album
    /// by album, or the Songs view's (none in the other views).
    fn shown_songs(&mut self) -> Vec<SongChoice> {
        let artist = self
            .music_nav
            .artist
            .as_ref()
            .map(|(key, _)| key.clone())
            .filter(|key| self.music.artists.iter().any(|a| &a.key == key));
        if let Some(artist) = artist {
            return music::artist_albums(&self.music, &artist)
                .into_iter()
                .flat_map(|album| {
                    album.track_list.iter().map(move |t| SongChoice {
                        track: t.clone(),
                        artist: album.artist.clone(),
                        album: album.title.clone(),
                        cover: album.cover.clone(),
                        album_key: Some(album.key.clone()),
                        from_album: false,
                    })
                })
                .collect();
        }
        if self.config.music.view != MusicView::Songs {
            return Vec::new();
        }
        let (songs, order) = (self.music_songs(), self.music_order());
        self.song_choices(order.iter().map(|&i| songs[i]))
    }

    /// A song was right-clicked: its menu, at `at`; the menu for every
    /// song selected if it's one of them, else just for it.
    pub(super) fn open_song_menu(
        &mut self,
        song: SongChoice,
        at: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        let path = &song.track.path;
        let songs = if self.song_selected.contains(path) && self.song_selected.len() > 1 {
            let selected = self.song_selected.clone();
            self.shown_songs()
                .into_iter()
                .filter(|s| selected.contains(&s.track.path))
                .collect()
        } else {
            self.song_selected = Default::default();
            self.song_anchor = Some(path.clone());
            Vec::new()
        };
        self.song_menu = Some(SongMenu { at, song, songs });
        self.video_menu = None;
        self.quick_menu = None;
        cx.notify();
    }

    pub(super) fn close_song_menu(&mut self, cx: &mut Context<Self>) {
        self.song_menu = None;
        cx.notify();
    }

    /// Right-click on an album's cover or an artist's picture (`custom`
    /// if it's one the user chose).
    pub(super) fn open_art_menu(
        &mut self,
        owner: crate::library::ArtOwner,
        custom: bool,
        at: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        self.art_menu = Some(ArtMenu { at, owner, custom });
        self.song_menu = None;
        self.video_menu = None;
        self.quick_menu = None;
        cx.notify();
    }

    pub(super) fn close_art_menu(&mut self, cx: &mut Context<Self>) {
        self.art_menu = None;
        cx.notify();
    }

    /// "Choose Image…": a picture of the user's for an album or artist,
    /// in place of the art found.
    pub(super) fn choose_custom_art(
        &mut self,
        owner: crate::library::ArtOwner,
        cx: &mut Context<Self>,
    ) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(t!("art_menu.prompt").into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = paths.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let kept = cx
                .background_spawn(async move { crate::album_art::keep_custom(&path) })
                .await;
            let _ = this.update(cx, |view, cx| match kept {
                Some(art) => view.library.set_custom_art(owner, Some(art)),
                None => view.show_notice(t!("art_menu.not_a_picture"), cx),
            });
        })
        .detach();
    }

    /// "Return to Default": the art found again.
    pub(super) fn reset_custom_art(
        &mut self,
        owner: crate::library::ArtOwner,
        _cx: &mut Context<Self>,
    ) {
        self.library.set_custom_art(owner, None);
    }

    /// The song the menu's open for, if any.
    pub(super) fn song_menu_path(&self) -> Option<&Path> {
        self.song_menu.as_ref().map(|m| m.song.track.path.as_path())
    }

    /// `song` and the songs after it on its album (just `song` if its
    /// album isn't in the library); those after marked `from_album` if
    /// asked.
    pub(super) fn album_from(&self, song: &SongChoice, from_album: bool) -> Vec<SongChoice> {
        let album = song
            .album_key
            .as_ref()
            .and_then(|key| self.music.albums.iter().find(|a| &a.key == key));
        let Some(album) = album else {
            return vec![song.clone()];
        };
        let mut rest: Vec<SongChoice> = album_queue(album, &song.track.path, Default::default())
            .into_iter()
            .map(|mut s| {
                s.from_album = from_album;
                s
            })
            .collect();
        rest.insert(0, song.clone());
        rest
    }

    /// Every song on `song`'s album, in order (just `song` if its album
    /// isn't in the library).
    pub(super) fn whole_album(&self, song: &SongChoice) -> Vec<SongChoice> {
        let album = song
            .album_key
            .as_ref()
            .and_then(|key| self.music.albums.iter().find(|a| &a.key == key));
        let Some(album) = album else {
            return vec![song.clone()];
        };
        album
            .track_list
            .iter()
            .map(|t| SongChoice {
                track: t.clone(),
                artist: album.artist.clone(),
                album: album.title.clone(),
                cover: album.cover.clone(),
                album_key: Some(album.key.clone()),
                from_album: false,
            })
            .collect()
    }

    /// Add `songs` to the end of the queue (the first plays now if no song
    /// is playing).
    pub(super) fn queue_songs(&mut self, songs: Vec<SongChoice>, cx: &mut Context<Self>) {
        if self.source.is_some() || songs.is_empty() {
            return;
        }
        let mut songs = songs.into_iter();
        if self.song.is_none()
            && let Some(first) = songs.next()
        {
            self.play_track(first, cx);
        }
        let songs: Vec<SongChoice> = songs.collect();
        let one_album = songs.windows(2).all(|w| w[0].album_key == w[1].album_key);
        match songs.as_slice() {
            [] => {}
            [song] => self.show_notice(t!("queue.added", title = song.track.title), cx),
            _ if !one_album => {
                self.show_notice(t!("queue.added_mixed", count = songs.len()), cx)
            }
            [first, ..] => self.show_notice(
                t!(
                    "queue.added_songs",
                    count = songs.len(),
                    album = first.album
                ),
                cx,
            ),
        }
        self.song_queue.extend(songs);
        self.queues_changed(cx);
        cx.notify();
    }

    /// Empty the queue and play `songs` in order, now.
    pub(super) fn play_now(&mut self, songs: Vec<SongChoice>, cx: &mut Context<Self>) {
        if self.source.is_some() {
            return;
        }
        let mut songs = songs.into_iter();
        let Some(first) = songs.next() else {
            return;
        };
        self.song_queue = songs.collect();
        self.play_track(first, cx);
        self.queues_changed(cx);
        cx.notify();
    }

    /// Forget how often `song` has been played.
    pub(super) fn forget_song_plays(&mut self, song: &SongChoice, cx: &mut Context<Self>) {
        self.play_stats
            .forget(&song.artist, &song.album, &song.track.title);
        self.save_play_stats(cx);
        self.show_notice(t!("music.plays_forgotten", title = song.track.title), cx);
    }

    /// "Edit tags" for `song`: the dialog opens at once and fills in once
    /// its tags are read (off the UI thread).
    pub(super) fn open_tag_editor(
        &mut self,
        song: SongChoice,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_tag_editor_many(vec![song], window, cx);
    }

    /// "Edit tags of N songs…" (or "Edit tags…" for one): the dialog opens
    /// at once and fills in once every file's tags are read (off the UI
    /// thread).
    pub(super) fn open_tag_editor_many(
        &mut self,
        songs: Vec<SongChoice>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if songs.is_empty() {
            return;
        }
        let focus: [FocusHandle; Field::ALL.len()] = std::array::from_fn(|_| cx.focus_handle());
        let paths: Vec<PathBuf> = songs.iter().map(|s| s.track.path.clone()).collect();
        let title = match songs.as_slice() {
            [one] => one.track.title.clone(),
            many => t!("files.n_songs", count = many.len()).into_owned(),
        };
        let editor = TagEditor {
            paths: paths.clone(),
            title,
            before: None,
            values: Tags::default(),
            mixed: Default::default(),
            touched: Default::default(),
            focus,
            fields: Default::default(),
            status: TagStatus::Reading,
        };
        if let Some(&first) = editor.shown().first() {
            window.focus(&editor.focus[first], cx);
        }
        self.tag_editor = Some(editor);
        cx.notify();
        let reading = cx.background_executor().spawn({
            let paths = paths.clone();
            async move {
                paths
                    .iter()
                    .map(|p| tags::read(p).map_err(|e| (p.clone(), e)))
                    .collect::<Result<Vec<Tags>, _>>()
            }
        });
        cx.spawn(async move |this, cx| {
            let read = reading.await;
            let _ = this.update(cx, |view, cx| {
                // Still open, for the same files.
                let Some(editor) = view.tag_editor.as_mut().filter(|e| e.paths == paths) else {
                    return;
                };
                match read {
                    Ok(tags) => editor.read(tags),
                    Err((path, e)) => {
                        tracing::warn!(error = %e, file = %path.display(), "can't read tags");
                        let e = if paths.len() > 1 {
                            let name = path.file_name().unwrap_or_default().to_string_lossy();
                            format!("{name}: {e}")
                        } else {
                            e
                        };
                        editor.status = TagStatus::CantRead(e);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn close_tag_editor(&mut self, cx: &mut Context<Self>) {
        self.tag_editor = None;
        self.refocus_player = true;
        cx.notify();
    }

    /// The left button down on field `i`: focus it and place the cursor
    /// (or select, for Shift and double and triple clicks).
    pub(super) fn tag_field_mouse_down(
        &mut self,
        i: usize,
        ev: &gpui::MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(editor) = &mut self.tag_editor {
            window.focus(&editor.focus[i], cx);
            if editor.before.is_some() {
                let text = editor.values.get(Field::ALL[i]);
                editor.fields[i].mouse_down(text, ev);
            }
            cx.stop_propagation();
            cx.notify();
        }
    }

    /// Dragging across field `i` selects.
    pub(super) fn tag_field_mouse_move(
        &mut self,
        i: usize,
        ev: &gpui::MouseMoveEvent,
        cx: &mut Context<Self>,
    ) {
        if let Some(editor) = &mut self.tag_editor {
            let text = editor.values.get(Field::ALL[i]);
            if editor.fields[i].mouse_move(text, ev) {
                cx.notify();
            }
        }
    }

    pub(super) fn tag_field_mouse_up(&mut self, i: usize) {
        if let Some(editor) = &mut self.tag_editor {
            editor.fields[i].mouse_up();
        }
    }

    /// A key in field `i`: typing edits it, Tab moves between the fields,
    /// Enter saves (Esc, not handled here, closes the dialog).
    pub(super) fn tag_editor_key(
        &mut self,
        i: usize,
        ev: &gpui::KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(editor) = &mut self.tag_editor else {
            return;
        };
        if ev.keystroke.key == "tab" {
            let shown = editor.shown();
            let n = shown.len();
            let at = shown.iter().position(|&s| s == i).unwrap_or(0);
            let next = if ev.keystroke.modifiers.shift {
                shown[(at + n - 1) % n]
            } else {
                shown[(at + 1) % n]
            };
            window.focus(&editor.focus[next], cx);
            editor.fields[next].select_all(editor.values.get(Field::ALL[next]));
        } else if editor.before.is_none() {
            // Nothing to edit until the tags are read.
            if ev.keystroke.key == "escape" {
                return;
            }
        } else {
            let field = Field::ALL[i];
            let value = editor.values.get_mut(field);
            match editor.fields[i].key(value, ev, cx) {
                Edit::Submit => {
                    self.save_tags(cx);
                    cx.stop_propagation();
                    return;
                }
                Edit::Changed => {
                    if field.numeric() {
                        value.retain(|c| c.is_ascii_digit());
                    }
                    editor.touched[i] = true;
                }
                Edit::Moved => {}
                Edit::Ignored => return,
            }
        }
        cx.stop_propagation();
        cx.notify();
    }

    /// Write the edited fields to each file, off the UI thread; the dialog
    /// closes once they're saved. Stops at the first file that can't be
    /// written (those before it keep their new tags).
    pub(super) fn save_tags(&mut self, cx: &mut Context<Self>) {
        let Some(editor) = self.tag_editor.as_mut().filter(|e| e.can_save()) else {
            return;
        };
        let Some(changes) = editor.changes() else {
            self.close_tag_editor(cx);
            return;
        };
        editor.status = TagStatus::Saving;
        let paths = editor.paths.clone();
        let many = editor.many();
        let written = changes.len();
        // One song's new title, for the notice.
        let new_title = changes
            .first()
            .map(|(_, _, after)| after.title.trim().to_string())
            .unwrap_or_default();
        let saving = cx.background_executor().spawn(async move {
            for (path, before, after) in &changes {
                tags::write(path, before, after).map_err(|e| (path.clone(), e))?;
            }
            Ok::<(), (PathBuf, TagError)>(())
        });
        cx.notify();
        cx.spawn(async move |this, cx| {
            let saved = saving.await;
            let _ = this.update(cx, |view, cx| {
                let Some(editor) = view.tag_editor.as_mut().filter(|e| e.paths == paths) else {
                    return;
                };
                match saved {
                    Ok(()) => {
                        let notice = if many {
                            t!("tags.saved_many", count = written)
                        } else {
                            let title = if new_title.is_empty() {
                                editor.title.clone()
                            } else {
                                new_title
                            };
                            t!("tags.saved", title = title)
                        };
                        view.close_tag_editor(cx);
                        view.show_notice(notice, cx);
                    }
                    Err((path, e)) => {
                        let message = match e {
                            TagError::NotANumber(field) => t!(
                                "tags.not_a_number",
                                field = tag_editor::field_label(field)
                            )
                            .into_owned(),
                            TagError::File(e) => {
                                tracing::warn!(error = %e, file = %path.display(), "can't save tags");
                                let e = if many {
                                    let name =
                                        path.file_name().unwrap_or_default().to_string_lossy();
                                    format!("{name}: {e}")
                                } else {
                                    e
                                };
                                t!("tags.cant_save", error = e).into_owned()
                            }
                        };
                        editor.status = TagStatus::Error(message);
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    /// A disc or folder was chosen (Open Disc, Open Folder, a recent item):
    /// open it, unless a film is playing, when Settings → Playback → "When
    /// something is playing" decides.
    fn choose_video(&mut self, path: PathBuf, start: StartMode, cx: &mut Context<Self>) {
        if self.source.is_none() {
            self.open(path, start, cx);
            return;
        }
        let title = self.video_name(&path);
        let video = VideoChoice {
            path,
            start,
            title,
            from_playlist: false,
        };
        self.choose_while_playing(PlayChoice::Video(video), cx);
    }

    /// Something was chosen while something of its kind plays.
    fn choose_while_playing(&mut self, choice: PlayChoice, cx: &mut Context<Self>) {
        match self.config.general.while_playing {
            WhilePlaying::Play => self.play_choice(choice, cx),
            WhilePlaying::Queue => self.queue_choice(choice, cx),
            WhilePlaying::Ask => {
                self.play_prompt = Some(choice);
                cx.notify();
            }
            WhilePlaying::Ignore => {}
        }
    }

    fn play_choice(&mut self, choice: PlayChoice, cx: &mut Context<Self>) {
        match choice {
            PlayChoice::Song(song) => self.start_song(song, cx),
            PlayChoice::Video(video) => self.open(video.path, video.start, cx),
            PlayChoice::Songs(songs) => self.play_songs_in_order(songs, cx),
            PlayChoice::Videos(videos) => self.play_videos_in_order(videos, cx),
        }
    }

    /// Play the first of `songs` now and the rest after it, in place of
    /// the album or playlist that was to follow (what was queued by hand
    /// stays, after them).
    fn play_songs_in_order(&mut self, songs: Vec<SongChoice>, cx: &mut Context<Self>) {
        if self.source.is_some() {
            return;
        }
        let mut songs = songs.into_iter();
        let Some(first) = songs.next() else {
            return;
        };
        let queued = std::mem::take(&mut self.song_queue);
        self.song_queue = songs
            .chain(queued.into_iter().filter(|s| !s.from_album))
            .collect();
        self.play_track(first, cx);
        self.queues_changed(cx);
        cx.notify();
    }

    /// Play the first of `videos` now and the rest after it, in place of
    /// the playlist that was to follow.
    fn play_videos_in_order(&mut self, videos: Vec<VideoChoice>, cx: &mut Context<Self>) {
        let mut videos = videos.into_iter();
        let Some(first) = videos.next() else {
            return;
        };
        self.open(first.path, first.start, cx);
        let queued = std::mem::take(&mut self.video_queue);
        self.video_queue = videos
            .chain(queued.into_iter().filter(|v| !v.from_playlist))
            .collect();
        self.queues_changed(cx);
    }

    /// Play a song that was chosen, with the rest of its album queued after
    /// it (Settings → Playback → "Queue entire album").
    fn start_song(&mut self, choice: SongChoice, cx: &mut Context<Self>) {
        if self.source.is_some() {
            return;
        }
        if self.config.general.queue_album {
            let album = choice
                .album_key
                .as_ref()
                .and_then(|key| self.music.albums.iter().find(|a| &a.key == key));
            if let Some(album) = album {
                let queue = std::mem::take(&mut self.song_queue);
                self.song_queue = album_queue(album, &choice.track.path, queue);
            }
        }
        self.play_track(choice, cx);
    }

    /// Play `choice` after the others of its kind already queued (or now,
    /// if nothing of its kind is playing any more).
    fn queue_choice(&mut self, choice: PlayChoice, cx: &mut Context<Self>) {
        let playing = if choice.is_song() {
            self.song.is_some()
        } else {
            self.source.is_some()
        };
        if !playing {
            self.play_choice(choice, cx);
            return;
        }
        self.show_notice(t!("queue.added", title = choice.title()), cx);
        // From a playlist, as from an album: just the one chosen.
        match choice {
            PlayChoice::Song(song) => self.song_queue.push_back(song),
            PlayChoice::Video(video) => self.video_queue.push_back(video),
            PlayChoice::Songs(songs) => {
                if let Some(mut song) = songs.into_iter().next() {
                    song.from_album = false;
                    self.song_queue.push_back(song);
                }
            }
            PlayChoice::Videos(videos) => {
                if let Some(mut video) = videos.into_iter().next() {
                    video.from_playlist = false;
                    self.video_queue.push_back(video);
                }
            }
        }
        self.queues_changed(cx);
    }

    /// The "Play this?" prompt's answer.
    pub(super) fn answer_play_prompt(&mut self, answer: WhilePlaying, cx: &mut Context<Self>) {
        let Some(choice) = self.play_prompt.take() else {
            return;
        };
        match answer {
            WhilePlaying::Play => self.play_choice(choice, cx),
            WhilePlaying::Queue => self.queue_choice(choice, cx),
            WhilePlaying::Ask | WhilePlaying::Ignore => cx.notify(),
        }
    }

    /// On to the next song queued (the one playing carries on until it's
    /// ready), else stop.
    fn play_next_song(&mut self, cx: &mut Context<Self>) {
        match self.song_queue.pop_front() {
            Some(next) => self.play_track(next, cx),
            None => {
                // Still waiting for an answer about another song.
                let prompt = self.play_prompt.take();
                self.stop_song(cx);
                self.play_prompt = prompt;
            }
        }
    }

    /// The film's finished: on to the next disc or folder queued, if any
    /// (else the disc carries on to its menu, as discs do).
    fn play_next_video(&mut self, cx: &mut Context<Self>) {
        if let Some(next) = self.video_queue.pop_front() {
            tracing::info!(next = %next.path.display(), "film finished: playing the next queued");
            self.open(next.path, next.start, cx);
            self.queues_changed(cx);
        }
    }

    /// What to call a disc or folder: its name in the history, else the
    /// label of the disc in that drive, else the folder's name.
    fn video_name(&self, path: &Path) -> String {
        self.recent
            .entries()
            .iter()
            .find(|e| e.source == path)
            .and_then(|e| e.name.clone())
            .or_else(|| {
                let (label, _) = self.disc_probes.get(path)?;
                let media = DriveMedia {
                    device: path.to_path_buf(),
                    label: label.clone(),
                };
                label.is_some().then(|| media.display_name())
            })
            .or_else(|| path.file_name().map(|n| n.to_string_lossy().into_owned()))
            .unwrap_or_else(|| path.display().to_string())
    }

    /// A film near the end of a feature-length title: once the disc moves
    /// on from it (to its menu, or another title), the film's over.
    fn watch_for_film_end(&mut self, at: PlaybackPosition) {
        if self
            .playlist
            .as_ref()
            .is_some_and(|p| near_film_end(p.playlist, p.duration, at))
        {
            self.film_ending = Some(at.playlist);
        }
    }

    /// The disc moved on (`to` another playlist, if known): was that the
    /// end of the film?
    fn film_moved_on(&mut self, to: Option<u32>, cx: &mut Context<Self>) {
        if self.film_ending.is_none() || to.is_some() && to == self.film_ending {
            return;
        }
        self.film_ending = None;
        if !self.video_queue.is_empty() {
            // Not from inside the engine's event handling, which opening
            // another disc ends.
            cx.spawn(async move |this, cx| {
                let _ = this.update(cx, |view, cx| view.play_next_video(cx));
            })
            .detach();
        }
    }

    /// The queue showing: songs while music plays, else discs and folders
    /// while a film does.
    fn queue_kind(&self) -> Option<QueueKind> {
        if self.source.is_some() {
            Some(QueueKind::Videos)
        } else if self.song.is_some() {
            Some(QueueKind::Music)
        } else {
            None
        }
    }

    fn queue_len(&self) -> usize {
        match self.queue_kind() {
            Some(QueueKind::Music) => self.song_queue.len(),
            Some(QueueKind::Videos) => self.video_queue.len(),
            None => 0,
        }
    }

    /// The controller's queue button.
    pub(super) fn toggle_queue(&mut self, cx: &mut Context<Self>) {
        self.queue_open = !self.queue_open;
        if self.queue_open {
            self.media_menu = None;
            // Opened at the top.
            self.queue_scroll = QueueScroll::default();
        }
        self.controls.pinned = self.queue_open;
        self.controls_activity(cx);
        cx.notify();
    }

    pub(super) fn close_queue(&mut self, cx: &mut Context<Self>) {
        self.queue_open = false;
        self.controls.pinned = false;
        self.controls_activity(cx);
        cx.notify();
    }

    /// What the queue panel shows.
    fn queue_model(&self) -> Option<QueueModel> {
        let kind = self.queue_kind().filter(|_| self.queue_open)?;
        let (now, count) = match kind {
            QueueKind::Music => {
                let now = self.song.as_ref().map(|s| QueueEntry {
                    title: s.track.title.clone().into(),
                    detail: Some(s.artist.clone().into()),
                    cover: s.cover.clone(),
                });
                (now, self.song_queue.len())
            }
            QueueKind::Videos => {
                let now = Some(QueueEntry {
                    title: self.now_playing_title().into(),
                    detail: None,
                    cover: None,
                });
                (now, self.video_queue.len())
            }
        };
        // Songs whose length isn't known count for nothing.
        let length_ms = (kind == QueueKind::Music)
            .then(|| self.song_queue.iter().map(|s| s.track.duration_ms).sum());
        Some(QueueModel {
            kind,
            now,
            count,
            length_ms,
            scroll: self.queue_scroll.handle.clone(),
            bar: self.queue_scroll.bar.clone(),
        })
    }

    /// The queued entries in `range`, as the queue panel shows them (made
    /// only for the rows on screen: a queue can hold a whole library).
    pub(super) fn queue_entries(&self, range: std::ops::Range<usize>) -> Vec<QueueEntry> {
        match self.queue_kind() {
            Some(QueueKind::Music) => self
                .song_queue
                .range(range.start.min(self.song_queue.len())..range.end.min(self.song_queue.len()))
                .map(|s| QueueEntry {
                    title: s.track.title.clone().into(),
                    detail: Some(s.artist.clone().into()),
                    cover: s.cover.clone(),
                })
                .collect(),
            Some(QueueKind::Videos) => self
                .video_queue
                .range(
                    range.start.min(self.video_queue.len())..range.end.min(self.video_queue.len()),
                )
                .map(|v| QueueEntry {
                    title: v.title.clone().into(),
                    detail: None,
                    cover: None,
                })
                .collect(),
            None => Vec::new(),
        }
    }

    /// Queue panel → play: the `i`th queued now (the rest stay queued).
    pub(super) fn play_from_queue(&mut self, i: usize, cx: &mut Context<Self>) {
        match self.queue_kind() {
            Some(QueueKind::Music) => {
                if let Some(song) = self.song_queue.remove(i) {
                    self.close_queue(cx);
                    // Already in the queue: its album isn't queued again.
                    self.play_track(song, cx);
                }
            }
            Some(QueueKind::Videos) => {
                if let Some(video) = self.video_queue.remove(i) {
                    self.close_queue(cx);
                    self.open(video.path, video.start, cx);
                    self.queues_changed(cx);
                }
            }
            None => {}
        }
    }

    /// Queue panel → up (`by` -1) or down (1).
    pub(super) fn move_in_queue(&mut self, i: usize, by: isize, cx: &mut Context<Self>) {
        fn shift<T>(queue: &mut std::collections::VecDeque<T>, i: usize, by: isize) {
            let j = i.checked_add_signed(by).filter(|&j| j < queue.len());
            if let Some(j) = j.filter(|_| i < queue.len()) {
                queue.swap(i, j);
            }
        }
        match self.queue_kind() {
            Some(QueueKind::Music) => shift(&mut self.song_queue, i, by),
            Some(QueueKind::Videos) => shift(&mut self.video_queue, i, by),
            None => {}
        }
        self.queues_changed(cx);
        cx.notify();
    }

    /// Queue panel → remove.
    pub(super) fn remove_from_queue(&mut self, i: usize, cx: &mut Context<Self>) {
        match self.queue_kind() {
            Some(QueueKind::Music) => {
                self.song_queue.remove(i);
            }
            Some(QueueKind::Videos) => {
                self.video_queue.remove(i);
            }
            None => {}
        }
        self.queues_changed(cx);
        cx.notify();
    }

    /// Queue panel → Clear.
    /// The queue panel's "Shuffle": the songs up next in a random order.
    pub(super) fn shuffle_queue(&mut self, cx: &mut Context<Self>) {
        fastrand::shuffle(self.song_queue.make_contiguous());
        // Shuffled in, the rest of an album is no longer the rest of it.
        for song in &mut self.song_queue {
            song.from_album = false;
        }
        self.queues_changed(cx);
        cx.notify();
    }

    pub(super) fn clear_queue(&mut self, cx: &mut Context<Self>) {
        match self.queue_kind() {
            Some(QueueKind::Music) => self.song_queue.clear(),
            Some(QueueKind::Videos) => self.video_queue.clear(),
            None => {}
        }
        self.queues_changed(cx);
        cx.notify();
    }

    /// Play a song from the library now (opened off the UI thread; the one
    /// playing carries on until it's ready).
    fn play_track(&mut self, choice: SongChoice, cx: &mut Context<Self>) {
        self.open_song(choice, None, cx);
    }

    /// Open a song: playing, or paused at `paused_at` (put back as it was
    /// last time).
    fn open_song(
        &mut self,
        choice: SongChoice,
        paused_at: Option<Duration>,
        cx: &mut Context<Self>,
    ) {
        if self.source.is_some() {
            return;
        }
        let SongChoice {
            track,
            artist,
            album,
            cover,
            album_key,
            ..
        } = choice;
        self.song_request += 1;
        let request = self.song_request;
        let path = track.path.clone();
        // The drive's wanted for playing: no more measuring.
        self.cd_song_opening = bloom_media::cd::parse_track_path(&path).map(|(d, _)| d);
        self.sync_cd_waveforms(cx);
        let device = self.config.audio.device.clone();
        let gain = self.gain();
        let normalise = self.config.audio.normalise;
        let opening = cx.background_executor().spawn(async move {
            let paused = paused_at.is_some();
            let mut player = MusicPlayer::open(&path, device.as_deref(), gain, normalise, paused)?;
            if let Some(at) = paused_at.filter(|at| !at.is_zero()) {
                player.seek(at);
            }
            Ok::<_, String>(player)
        });
        cx.spawn(async move |this, cx| {
            let opened = opening.await;
            let _ = this.update(cx, |view, cx| {
                // Overtaken by another track, or a film.
                if view.song_request != request {
                    return;
                }
                if view.source.is_some() {
                    view.cd_song_opening = None;
                    view.sync_cd_waveforms(cx);
                    return;
                }
                match opened {
                    Ok(player) => {
                        view.song = Some(Song {
                            player,
                            track,
                            artist,
                            album,
                            album_key,
                            cover,
                            id: request as u32,
                            waveform: None,
                            listening: Listening::default(),
                            in_player: 0,
                            following: None,
                        });
                        // Playing now (so still busy, if it's from a CD).
                        view.cd_song_opening = None;
                        view.start_song_ticker(cx);
                        view.measure_waveform(cx);
                        view.publish_to_desktop();
                        if paused_at.is_none() {
                            view.notify_song();
                            view.announce_song();
                        }
                        view.queues_changed(cx);
                    }
                    Err(e) => {
                        tracing::warn!(error = %e, file = %track.path.display(), "can't play");
                        view.cd_song_opening = None;
                        view.sync_cd_waveforms(cx);
                        view.show_notice(t!("music.cant_play", title = track.title), cx);
                        // Came up from the queue after a song ended: on to
                        // the next.
                        if view.song.as_ref().is_some_and(|s| s.player.finished()) {
                            view.play_next_song(cx);
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Measure the song's waveform in the background, if it's wanted and
    /// not done yet.
    fn measure_waveform(&mut self, cx: &mut Context<Self>) {
        let Some(song) = self.song.as_ref().filter(|s| s.waveform.is_none()) else {
            return;
        };
        if !self.config.audio.waveform {
            return;
        }
        // A CD track: its waveform if it was measured beforehand.
        if let Some((device, number)) = bloom_media::cd::parse_track_path(&song.track.path) {
            let levels = self
                .audio_cds
                .iter()
                .find(|c| c.device == device)
                .and_then(|c| self.cd_waveforms.get(&c.disc_id))
                .and_then(|w| w.get(&number))
                .cloned();
            if let (Some(levels), Some(song)) = (levels, self.song.as_mut()) {
                song.waveform = Some(levels);
                cx.notify();
            }
            return;
        }
        let (id, path) = (song.id, song.track.path.clone());
        let measuring = cx
            .background_executor()
            .spawn(async move { waveform(&path, WAVEFORM_SLICES) });
        cx.spawn(async move |this, cx| {
            let measured = measuring.await;
            let _ = this.update(cx, |view, cx| match measured {
                // Still the same song.
                Ok(levels) => {
                    if let Some(song) = view.song.as_mut().filter(|s| s.id == id)
                        && !levels.is_empty()
                    {
                        song.waveform = Some(levels.into());
                        cx.notify();
                    }
                }
                Err(e) => tracing::debug!(error = %e, "no waveform"),
            });
        })
        .detach();
    }

    /// Settings → Audio → "Normalise volume": the song playing changes
    /// straight away.
    pub(super) fn set_normalise(&mut self, on: bool, cx: &mut Context<Self>) {
        self.update_config(|c| c.audio.normalise = on, cx);
        if let Some(song) = &mut self.song {
            song.player.set_normalise(on);
        }
    }

    /// Settings → Audio → "Show waveform".
    pub(super) fn set_show_waveform(&mut self, on: bool, cx: &mut Context<Self>) {
        self.update_config(|c| c.audio.waveform = on, cx);
        self.measure_waveform(cx);
        self.sync_cd_waveforms(cx);
    }

    /// Stop the song (if one's playing), and forget the queue.
    /// The queues are kept between runs while Restart playback is on and
    /// played items are being saved (Settings → Privacy).
    fn keeps_queues(&self) -> bool {
        self.config.privacy.save_recent
            && self.config.general.restart_playback != RestartPlayback::Never
    }

    /// The queues, and the song playing, as they're kept for next time.
    fn saved_queues(&self) -> SavedQueues {
        if !self.keeps_queues() {
            return SavedQueues::default();
        }
        let song = self.song.as_ref().filter(|_| self.source.is_none());
        let privacy = &self.config.privacy;
        SavedQueues {
            song: song.map(|s| {
                SongChoice {
                    track: s.track.clone(),
                    artist: s.artist.clone(),
                    album: s.album.clone(),
                    cover: s.cover.clone(),
                    album_key: s.album_key.clone(),
                    from_album: false,
                }
                .to_saved()
            }),
            position: song
                .filter(|_| privacy.remember_position)
                .map_or(0., |s| s.player.position().as_secs_f64()),
            songs: self.song_queue.iter().map(SongChoice::to_saved).collect(),
            videos: self
                .video_queue
                .iter()
                .filter(|v| !privacy.excludes(&v.path, None))
                .map(VideoChoice::to_saved)
                .collect(),
        }
    }

    /// A queue, or the song playing, has changed: keep them for next time
    /// (written off the UI thread).
    fn queues_changed(&mut self, cx: &mut Context<Self>) {
        // What's playing has changed: the CD drive may be free, or wanted.
        self.sync_cd_waveforms(cx);
        let Some(path) = self.queues_path.clone() else {
            return;
        };
        let mut saved = self.saved_queues();
        // Its position moves all the time: only written with a change, and
        // on quitting.
        let position = std::mem::take(&mut saved.position);
        let unchanged = saved.to_text();
        if unchanged == self.queues_saved {
            return;
        }
        self.queues_saved = unchanged;
        saved.position = position;
        let text = if saved.is_empty() {
            String::new()
        } else {
            saved.to_text()
        };
        cx.background_executor()
            .spawn(async move { queues::save_text(&path, &text) })
            .detach();
    }

    /// On quitting: the queues, with where the song had got to.
    fn save_queues_now(&mut self) {
        if let Some(path) = &self.queues_path {
            let saved = self.saved_queues();
            let text = if saved.is_empty() {
                String::new()
            } else {
                saved.to_text()
            };
            queues::save_text(path, &text);
        }
    }

    /// At launch: the queues as they were last time. A song comes back
    /// paused where it was, unless a film's starting (`film`): then it's
    /// first in the queue. The film queue only comes back with last time's
    /// film (`restored_film`).
    pub(super) fn restore_queues(
        &mut self,
        film: bool,
        restored_film: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(path) = &self.queues_path else {
            return;
        };
        if !self.keeps_queues() {
            return;
        }
        let saved = SavedQueues::load(path).without_missing();
        let privacy = &self.config.privacy;
        if restored_film {
            self.video_queue = saved
                .videos
                .into_iter()
                .filter(|v| !privacy.excludes(&v.path, None))
                .map(VideoChoice::from_saved)
                .collect();
        }
        self.song_queue = saved
            .songs
            .into_iter()
            .map(SongChoice::from_saved)
            .collect();
        if let Some(song) = saved.song.map(SongChoice::from_saved) {
            if film {
                self.song_queue.push_front(song);
            } else {
                let at = Duration::try_from_secs_f64(saved.position).unwrap_or_default();
                self.open_song(song, Some(at), cx);
            }
        }
        tracing::info!(
            songs = self.song_queue.len(),
            videos = self.video_queue.len(),
            "queues from last time"
        );
    }

    pub(super) fn stop_song(&mut self, cx: &mut Context<Self>) {
        self.song_request += 1;
        // A song being opened won't be.
        self.cd_song_opening = None;
        self.song_queue.clear();
        if self.play_prompt.as_ref().is_some_and(PlayChoice::is_song) {
            self.play_prompt = None;
        }
        if self.source.is_none() {
            self.queue_open = false;
        }
        if self.song.take().is_some() {
            self._song_ticker = None;
            self.seek_hover = None;
            self.publish_to_desktop();
            cx.notify();
        }
        self.queues_changed(cx);
    }

    /// Another program started playing: with "Pause for other players" on,
    /// and Bloom in the mini-player or the tray, fade the music out and
    /// pause it. (With the window open, the user's watching it: leave it.)
    fn other_player_started(&mut self, cx: &mut Context<Self>) {
        const FADE: Duration = Duration::from_millis(400);
        const STEPS: u32 = 20;
        if !self.config.audio.pause_for_other_players
            || !(self.pip.is_some() || self.in_tray)
            || self.fade.is_some()
            || !self.song.as_ref().is_some_and(|s| !s.player.paused())
        {
            return;
        }
        tracing::info!("another program started playing: pausing the music");
        self.fade = Some(cx.spawn(async move |this, cx| {
            for step in (0..STEPS).rev() {
                cx.background_executor().timer(FADE / STEPS).await;
                let fading = this
                    .update(cx, |view, _| {
                        let gain = view.gain();
                        match &view.song {
                            // Paused (or stopped) meanwhile: no need.
                            Some(song) if !song.player.paused() => {
                                song.player.set_volume(gain * step as f32 / STEPS as f32);
                                true
                            }
                            _ => false,
                        }
                    })
                    .unwrap_or(false);
                if !fading {
                    break;
                }
            }
            let _ = this.update(cx, |view, cx| {
                if let Some(song) = &mut view.song
                    && !song.player.paused()
                {
                    song.player.set_paused(true);
                }
                view.publish_to_desktop();
                cx.notify();
            });
            // Back to full volume for when it's played again, once the
            // pause has reached the speakers.
            cx.background_executor()
                .timer(Duration::from_millis(100))
                .await;
            let _ = this.update(cx, |view, _| {
                view.fade = None;
                if let Some(song) = &view.song {
                    song.player.set_volume(view.gain());
                }
            });
        }));
    }

    fn toggle_song_pause(&mut self, cx: &mut Context<Self>) {
        if let Some(song) = &mut self.song {
            let paused = !song.player.paused();
            song.player.set_paused(paused);
            self.publish_to_desktop();
            cx.notify();
        }
    }

    /// Jump to `to` in the song.
    fn seek_song(&mut self, to: Duration, cx: &mut Context<Self>) {
        if let Some(song) = &mut self.song {
            song.player.seek(to);
            self.publish_to_desktop();
            cx.notify();
        }
    }

    /// The song's time moves on screen; when it ends, it stops.
    /// Tell the player what follows (the front of the queue), so it's got
    /// ready and played on without a break.
    fn sync_next_song(&mut self) {
        let next = self.song_queue.front().cloned();
        let Some(song) = &mut self.song else {
            return;
        };
        let id = song
            .player
            .set_next(next.as_ref().map(|c| c.track.path.as_path()));
        song.following = id.zip(next);
    }

    /// The player's carried on into the song that followed: show that one
    /// (it's no longer queued).
    fn song_followed_on(&mut self, cx: &mut Context<Self>) {
        let Some(song) = &mut self.song else {
            return;
        };
        let audible = song.player.song();
        if audible == song.in_player {
            return;
        }
        let Some((id, choice)) = song.following.take().filter(|(id, _)| *id == audible) else {
            return;
        };
        song.in_player = id;
        song.id = song.id.wrapping_add(1);
        song.track = choice.track;
        song.artist = choice.artist;
        song.album = choice.album;
        song.album_key = choice.album_key;
        song.cover = choice.cover;
        song.waveform = None;
        song.listening = Listening::default();
        let path = song.track.path.clone();
        if let Some(i) = self.song_queue.iter().position(|c| c.track.path == path) {
            self.song_queue.remove(i);
        }
        tracing::debug!(file = %path.display(), "playing on into the next song");
        self.measure_waveform(cx);
        self.publish_to_desktop();
        self.notify_song();
        self.announce_song();
        self.queues_changed(cx);
        cx.notify();
    }

    fn start_song_ticker(&mut self, cx: &mut Context<Self>) {
        if self._song_ticker.is_some() {
            return;
        }
        self._song_ticker = Some(cx.spawn(async move |this, cx| {
            let mut tick = SONG_TICK;
            loop {
                cx.background_executor().timer(tick).await;
                let carry_on = this.update(cx, |view, cx| {
                    if view.song.is_none() {
                        view._song_ticker = None;
                        return false;
                    }
                    view.song_followed_on(cx);
                    view.sync_next_song();
                    let Some(song) = &mut view.song else {
                        return false;
                    };
                    let heard = song
                        .listening
                        .at(song.player.position(), song.player.duration());
                    if heard {
                        view.scrobble_play();
                        view.count_play(cx);
                    }
                    let Some(song) = &view.song else {
                        return false;
                    };
                    if song.player.finished() {
                        // It stays on screen until the next is ready.
                        view._song_ticker = None;
                        view.play_next_song(cx);
                        return false;
                    }
                    if !song.player.paused()
                        && let Some(bar) = &view.song_bar
                    {
                        // Only the controller moves on.
                        bar.update(cx, |_, cx| cx.notify());
                    }
                    tick = view.song_tick();
                    true
                });
                if !matches!(carry_on, Ok(true)) {
                    return;
                }
            }
        }));
    }

    /// How often to redraw the song's controller: often enough that its
    /// playhead glides (a quarter of a pixel at a time, at most once a
    /// frame), and no more often than that.
    fn song_tick(&self) -> Duration {
        let Some(length) = self.song.as_ref().and_then(|s| s.player.duration()) else {
            return SONG_TICK;
        };
        let pixels_per_sec = self.bar_width() / length.as_secs_f32().max(1.0);
        Duration::from_secs_f32(0.25 / pixels_per_sec).clamp(SONG_FRAME, SONG_TICK)
    }

    /// The song playing, as scrobbled: by its own artist (else its
    /// album's), unless it's never to be remembered (Settings → Privacy →
    /// "Never remember items matching") or its tags don't say enough.
    fn scrobble_track(&self) -> Option<scrobble::Track> {
        let song = self.song.as_ref()?;
        if self
            .config
            .privacy
            .excludes(&song.track.path, Some(&song.track.title))
        {
            return None;
        }
        let album_artist = Some(song.artist.clone()).filter(|a| !a.trim().is_empty());
        let artist = song
            .track
            .artist
            .clone()
            .filter(|a| !a.trim().is_empty())
            .or_else(|| album_artist.clone())?;
        let track = scrobble::Track {
            album_artist: album_artist.filter(|a| *a != artist),
            artist,
            title: song.track.title.clone(),
            album: song.album.clone(),
            number: song.track.number,
            duration: song.track.duration_ms / 1000,
            started: scrobble::unix_time(
                song.listening
                    .began()
                    .unwrap_or_else(std::time::SystemTime::now),
            ),
        };
        track.is_complete().then_some(track)
    }

    /// Tell the scrobbling services what's started playing.
    fn announce_song(&self) {
        if let Some(track) = self.scrobble_track() {
            self.scrobbler.now_playing(track);
        }
    }

    /// The song's been heard long enough to count: scrobble it.
    fn scrobble_play(&self) {
        if let Some(track) = self.scrobble_track() {
            self.scrobbler.played(track);
        }
    }

    /// Who to scrobble as, after the settings change.
    fn sync_scrobbler(&self) {
        self.scrobbler
            .set_accounts(scrobble::Accounts::from_config(&self.config));
    }

    /// The song's been listened to long enough to count as a play: add it
    /// to its play count (unless Settings → Privacy → "Save recently
    /// played items" is off).
    fn count_play(&mut self, cx: &mut Context<Self>) {
        let Some(song) = &self.song else {
            return;
        };
        if !self.config.privacy.save_recent {
            return;
        }
        // Everyone the song's by: its own artist tag may differ from the
        // album's (a compilation, a "feat.").
        let track_artist = self
            .music
            .albums
            .iter()
            .find(|a| Some(&a.key) == song.album_key.as_ref())
            .and_then(|a| a.track_list.iter().find(|t| t.path == song.track.path))
            .and_then(|t| t.artist.clone());
        let credits =
            play_stats::credited(&song.artist, track_artist.as_deref(), &song.track.title);
        self.play_stats
            .record(&song.artist, &song.album, &song.track.title, credits);
        if !self
            .config
            .privacy
            .excludes(&song.track.path, Some(&song.track.title))
        {
            self.recent_songs.record(SavedSong {
                path: song.track.path.clone(),
                title: song.track.title.clone(),
                number: song.track.number,
                disc: song.track.disc,
                duration_ms: song.track.duration_ms,
                artist: song.artist.clone(),
                album: song.album.clone(),
                cover: song.cover.clone(),
                album_key: song.album_key.clone(),
                from_album: false,
            });
            self.save_recent_songs(cx);
        }
        self.save_play_stats(cx);
        cx.notify();
    }

    /// Write the recent songs, off the UI thread.
    fn save_recent_songs(&self, cx: &mut Context<Self>) {
        if let Some(path) = self.recent_songs_path.clone() {
            let text = toml::to_string_pretty(&self.recent_songs).unwrap_or_default();
            cx.background_executor()
                .spawn(async move {
                    if let Err(e) = crate::config::write_atomic(&path, &text) {
                        tracing::warn!(error = %e, "could not save recent songs");
                    }
                })
                .detach();
        }
    }

    /// The title `p` is in, for the history: its length, and whether it's
    /// the disc's main feature (when the disc's been read, e.g. by "Open
    /// Disc").
    fn watched(&self, p: PlaybackPosition) -> Option<Watched> {
        let playlist = self
            .playlist
            .as_ref()
            .filter(|i| i.playlist == p.playlist)?;
        let main = self.drive.as_ref().and_then(|d| {
            let (label, Probe::Ready(summary)) = self.disc_probes.get(&d.device)? else {
                return None;
            };
            (label == &d.label)
                .then(|| summary.main.as_ref().map(|m| m.playlist == p.playlist))
                .flatten()
        });
        Some(Watched {
            length: playlist.duration.as_secs_f64(),
            main,
        })
    }

    /// Write the play counts, off the UI thread.
    fn save_play_stats(&self, cx: &mut Context<Self>) {
        if let Some(path) = self.play_stats_path.clone() {
            let text = self.play_stats.to_text();
            cx.background_executor()
                .spawn(async move { play_stats::save_text(&path, &text) })
                .detach();
        }
    }

    /// The song's controller, docked at the bottom while it plays.
    fn song_controls(&mut self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let song = self.song.as_ref().filter(|_| self.source.is_none())?;
        let model = ControlsModel {
            blocked: self.disc_blocked(),
            paused: song.player.paused(),
            time: Some(song.player.position()),
            playlist: None,
            duration: song.player.duration(),
            waveform: song.waveform.clone().filter(|_| self.config.audio.waveform),
            now_playing: Some(controls::NowPlaying {
                title: song.track.title.clone().into(),
                artist: song.artist.clone().into(),
                cover: song.cover.clone(),
                in_library: self.song_in_library().is_some(),
            }),
            remaining: self.controls.remaining,
            hover: self.seek_hover,
            preview: None,
            bar_width: self.bar_width(),
            seek_bounds: self.seek_bounds.clone(),
            volume: self.config.audio.volume,
            muted: self.config.audio.muted,
            volume_dragging: self.volume_drag,
            volume_bounds: self.volume_bounds.clone(),
            subtitles_on: false,
            secondary_on: false,
            playback_on: false,
            media_menu: None,
            queued: self.queue_len(),
            queue: self.queue_model(),
            compact: false,
        };
        Some(
            div()
                .relative()
                .flex_none()
                .h(px(controls::HEIGHT))
                .border_t_1()
                .border_color(colors().border)
                .child(controls::controller(model, 1.0, cx)),
        )
    }

    /// What's playing, or the sidebar item's page: drawn by [`PageView`].
    fn page(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        // Scrolled pages' flings (those drawn last time).
        if cx.default_global::<Scrollers>().end_frame(true) {
            window.request_animation_frame();
        }
        let playing = self.source.is_some();
        let music_showing = self.sidebar_item == SidebarItem::Music && !playing;
        // An artist's page, if one's open (and they're still in the library).
        let artist = music_showing
            .then(|| {
                let (key, _) = self.music_nav.artist.as_ref()?;
                self.music.artists.iter().find(|a| &a.key == key).cloned()
            })
            .flatten();
        // The Music tab's grid or list, when it's the one showing.
        let mut music_model = (music_showing && artist.is_none()).then(|| music::MusicModel {
            config: self.config.music.clone(),
            snapshot: self.music.clone(),
            order: self.music_order(),
            songs: self.music_songs(),
            playing: self.song_path().map(Path::to_path_buf),
            menu_for: self.song_menu_path().map(Path::to_path_buf),
            selected: self.song_selected.clone(),
            status: self.library_status,
            no_folders: self.config.audio.roots().is_empty(),
            sort_open: self.open_select == Some(music::MUSIC_SORT),
            search: self.music_search.clone().into(),
            search_focus: self.music_search_focus.clone(),
            search_focused: self.music_search_focus.is_focused(window),
            width: f32::from(window.viewport_size().width) - self.rail_space,
        });
        let page = div()
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .map(|d| {
                if playing {
                    d.child(self.video(window, cx))
                } else if let Some(artist) = &artist {
                    d.child(music::artist_page(
                        artist,
                        &self.music,
                        &self.music_nav,
                        self.song_path(),
                        self.song_menu_path(),
                        &self.song_selected,
                        &self.play_stats,
                        cx,
                    ))
                } else if let Some(model) = music_model.take() {
                    d.child(music::view(model, self.music_nav.items_nav(), cx))
                } else if let Some(choice) = &self.choice {
                    d.child(self.disc_chooser(choice, cx).into_any_element())
                } else if self.sidebar_item == SidebarItem::AudioCd
                    && let Some(cd) = self.audio_cds.first()
                {
                    let model = audio_cd_ui::CdModel {
                        cd,
                        playing: self.song_path(),
                        import: self.cd_import.as_ref().filter(|i| i.device == cd.device),
                        selected: &self.cd_selected,
                    };
                    d.child(audio_cd_ui::page(model, cx))
                } else if self.sidebar_item == SidebarItem::Recent {
                    d.child(recent::page(self.recent_model(), cx))
                } else if self.sidebar_item == SidebarItem::Playlists {
                    let model = playlist_ui::PageModel {
                        tab: self.playlists_tab,
                        lists: &self.playlists,
                        open: self.playlist_open,
                        playing: self.song_path().or(self.source.as_deref()),
                        menu_for: self.playlist_item_menu.as_ref().map(|m| m.index),
                        confirm_delete: self.playlist_confirm_delete,
                        frames: &self.played_frames,
                    };
                    d.child(playlist_ui::page(model, cx))
                } else if self.sidebar_item == SidebarItem::Videos {
                    d.child(videos::page(self.videos_model(window), cx))
                } else {
                    d.child(home::page(self.home_model(window), cx))
                }
            })
            .into_any_element();
        self.check_presence(cx);
        page
    }

    /// The path of the song playing, if any.
    fn song_path(&self) -> Option<&Path> {
        self.song.as_ref().map(|s| s.track.path.as_path())
    }

    /// Skip by one of the Settings → Controls lengths; `forward` or back.
    fn skip_by(&mut self, length: SkipLength, forward: bool, cx: &mut Context<Self>) {
        let secs = i64::from(length.secs(&self.config.controls));
        self.skip(if forward { secs } else { -secs }, cx);
    }

    /// Jump `secs` seconds forward (or back, if negative) in the playlist.
    pub(super) fn skip(&mut self, secs: i64, cx: &mut Context<Self>) {
        if let Some(song) = &self.song {
            let now = song.player.position();
            let step = Duration::from_secs(secs.unsigned_abs());
            let to = if secs < 0 {
                now.saturating_sub(step)
            } else {
                now + step
            };
            self.seek_song(to, cx);
            return;
        }
        self.controls_activity(cx);
        let Some(info) = &self.playlist else { return };
        let Some(now) = self
            .position
            .filter(|p| p.playlist == info.playlist)
            .map(|p| p.time)
        else {
            return;
        };
        let step = Duration::from_secs(secs.unsigned_abs());
        let target = if secs < 0 {
            now.saturating_sub(step)
        } else {
            now + step
        };
        self.seek_to(target, cx);
    }

    /// Where in the playing title playback is, as the engine last said.
    fn title_time(&self) -> Option<Duration> {
        let info = self.playlist.as_ref()?;
        self.position
            .filter(|p| p.playlist == info.playlist)
            .map(|p| p.time)
    }

    /// Jump to `target` in the playing title.
    fn seek_to(&mut self, target: Duration, cx: &mut Context<Self>) {
        if self.refused(Uo::TimeSearch, cx) {
            return;
        }
        let Some(info) = &self.playlist else { return };
        // Stop short of the very end, which would end the title.
        let target = target.min(info.duration.saturating_sub(Duration::from_secs(1)));
        self.send(Command::Seek(target));
        // Move the bar now (and let repeated clicks add up); the engine's
        // next position confirms it.
        if let Some(p) = &mut self.position {
            p.time = target;
        }
        self.publish_to_desktop();
    }

    /// A request from the desktop: media keys, the panel's controls.
    fn media_command(&mut self, command: MediaCommand, cx: &mut Context<Self>) {
        let playing = self.engine.is_some() || self.song.is_some();
        match command {
            MediaCommand::Play if playing && self.paused => self.toggle_pause_any(cx),
            MediaCommand::Pause if playing && !self.paused => self.toggle_pause_any(cx),
            MediaCommand::PlayPause if playing => self.toggle_pause_any(cx),
            MediaCommand::Stop if playing => self.stop_by_user(cx),
            MediaCommand::Next if playing => self.next_chapter(cx),
            MediaCommand::Previous if playing => self.previous_chapter(cx),
            MediaCommand::SeekBy(micros) => {
                let song_time = self.song.as_ref().map(|s| s.player.position());
                if let Some(now) = self.title_time().or(song_time) {
                    let step = Duration::from_micros(micros.unsigned_abs());
                    self.seek_to(
                        if micros < 0 {
                            now.saturating_sub(step)
                        } else {
                            now + step
                        },
                        cx,
                    );
                }
            }
            MediaCommand::SeekTo(target) => {
                if self.song.is_some() {
                    self.seek_song(target, cx);
                } else {
                    self.seek_to(target, cx);
                }
            }
            MediaCommand::SetVolume(v) => {
                self.config.audio.volume = v as f32;
                self.config.audio.muted = false;
                self.apply_volume(cx);
                self.save_settings();
            }
            MediaCommand::Raise => self.show_window(cx),
            MediaCommand::Launch(launch) => {
                self.show_window(cx);
                if launch.open_disc {
                    self.open_disc_picker(cx);
                } else if let Some(source) = launch.source {
                    let start = match launch.title {
                        None => StartMode::FirstPlay,
                        Some(0) => StartMode::TopMenu,
                        Some(t) => StartMode::Title(t),
                    };
                    self.open(source, start, cx);
                }
            }
            MediaCommand::Quit => cx.quit(),
            _ => {}
        }
    }

    /// Tell the desktop what's playing, and keep the screen on while a film
    /// plays (not paused, not a disc menu). Only changes go out.
    fn publish_to_desktop(&mut self) {
        self.update_tray();
        if self.source.is_none()
            && let Some(song) = &self.song
        {
            let audio = &self.config.audio;
            let state = MediaState {
                status: if song.player.paused() {
                    desktop::Status::Paused
                } else {
                    desktop::Status::Playing
                },
                title: Some(format!("{} – {}", song.track.title, song.artist)),
                length: song.player.duration(),
                position: song.player.position(),
                track: song.id,
                volume: if audio.muted {
                    0.0
                } else {
                    f64::from(audio.volume)
                },
                can_seek: song.player.duration().is_some(),
            };
            // Music doesn't keep the screen on.
            self.desktop.keep_awake(false);
            self.desktop.update(state);
            return;
        }
        let playing = self.source.is_some() && self.engine.is_some();
        let film = playing && !self.in_menu();
        let status = match (playing, self.paused) {
            (false, _) => desktop::Status::Stopped,
            (true, true) => desktop::Status::Paused,
            (true, false) => desktop::Status::Playing,
        };
        let audio = &self.config.audio;
        let state = MediaState {
            status,
            title: playing.then(|| self.now_playing_title()),
            length: self.playlist.as_ref().filter(|_| film).map(|p| p.duration),
            position: self.title_time().unwrap_or_default(),
            track: self.position.map_or(0, |p| p.playlist),
            volume: if audio.muted {
                0.0
            } else {
                f64::from(audio.volume)
            },
            can_seek: film && self.playlist.is_some(),
        };
        self.desktop
            .keep_awake(film && status == desktop::Status::Playing);
        self.desktop.update(state);
    }

    pub(super) fn previous_chapter(&mut self, cx: &mut Context<Self>) {
        if let Some(song) = &mut self.song {
            // Nothing's queued before it yet: back to its start, to be
            // heard (and counted) again.
            song.listening = Listening::default();
            self.seek_song(Duration::ZERO, cx);
            return;
        }
        if self.refused(Uo::SkipToPrevPoint, cx) {
            return;
        }
        if self.has_added_chapters() {
            // Back to this chapter's start if it's been playing a while,
            // else to the one before, as the engine does.
            let now = self.title_time().unwrap_or_default();
            let chapters = self
                .playlist
                .as_ref()
                .map(|p| p.chapters.clone())
                .unwrap_or_default();
            let mut before = chapters.iter().copied().filter(|&c| c <= now).rev();
            let target = match before.next() {
                Some(c) if now.saturating_sub(c) > RESTART_CHAPTER_AFTER => c,
                Some(_) => before.next().unwrap_or(Duration::ZERO),
                None => Duration::ZERO,
            };
            self.seek_to(target, cx);
        } else {
            self.send(Command::PreviousChapter);
        }
        self.controls_activity(cx);
    }

    /// Change the volume by `delta` (of the slider's 0..=1), e.g. from the
    /// scroll wheel.
    pub(super) fn nudge_volume(&mut self, delta: f32, cx: &mut Context<Self>) {
        let audio = &mut self.config.audio;
        audio.volume = (audio.volume + delta).clamp(0.0, 1.0);
        if delta > 0.0 {
            audio.muted = false;
        }
        self.apply_volume(cx);
        self.save_settings();
    }

    fn apply_volume(&mut self, cx: &mut Context<Self>) {
        if let Some(song) = &self.song {
            song.player.set_volume(self.gain());
        }
        self.send(Command::SetVolume(self.gain()));
        self.publish_to_desktop();
        self.controls_activity(cx);
        cx.notify();
    }

    pub(super) fn toggle_mute(&mut self, cx: &mut Context<Self>) {
        let audio = &mut self.config.audio;
        if audio.muted || audio.volume <= 0.0 {
            audio.muted = false;
            if audio.volume <= 0.0 {
                audio.volume = 0.5; // unmuting a zeroed slider: somewhere audible
            }
        } else {
            audio.muted = true;
        }
        self.apply_volume(cx);
        self.save_settings();
    }

    pub(super) fn begin_volume_drag(&mut self, pos: gpui::Point<Pixels>, cx: &mut Context<Self>) {
        self.volume_drag = true;
        self.drag_volume(pos, cx);
    }

    fn drag_volume(&mut self, pos: gpui::Point<Pixels>, cx: &mut Context<Self>) {
        let Some(b) = self.volume_bounds.get() else {
            return;
        };
        let width = f32::from(b.size.width).max(1.0);
        let v = (f32::from(pos.x - b.origin.x) / width).clamp(0.0, 1.0);
        self.config.audio.volume = v;
        self.config.audio.muted = false;
        self.apply_volume(cx);
    }

    /// Finish a drag; the volume is saved once, on release.
    fn end_volume_drag(&mut self, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.volume_drag) {
            self.save_settings();
            cx.notify(); // hide the % bubble
        }
    }

    /// Everything the media popover shows for `tab`.
    fn media_menu_model(&self, tab: MediaTab) -> MediaMenuModel {
        let video = self
            .streams
            .video
            .first()
            .map(|v| {
                let mut rows = vec![(t!("media.codec").into(), v.codec().into())];
                if let Some(r) = v.resolution() {
                    rows.push((t!("media.resolution").into(), r.into()));
                }
                if let Some(f) = v.frame_rate() {
                    rows.push((t!("media.frame_rate").into(), f.into()));
                }
                rows
            })
            .unwrap_or_default();
        let audio = self.audio_choices();
        let secondary = self.secondary.as_ref().map(|s| SecondaryView {
            name: s.name.clone().into(),
            gain: s.gain,
            offset_ms: s.offset_ms,
        });
        MediaMenuModel {
            tab,
            playback: self.playback_view(),
            transition: self.media_transition.filter(|(from, _)| *from != tab),
            video,
            audio,
            secondary,
            subtitles: self.subtitle_choices(),
        }
    }

    /// The audio tracks to choose from (the media panel's Audio tab, the
    /// video menu's Audio), the one playing ticked.
    fn audio_choices(&self) -> Vec<AudioChoice> {
        self.streams
            .audio
            .iter()
            .map(|a| {
                let mut detail = a.codec().to_string();
                if let Some(ch) = a.channels() {
                    detail.push_str(&format!(" · {ch}"));
                }
                AudioChoice {
                    number: a.number,
                    label: language_name(&a.language).into(),
                    detail: detail.into(),
                    checked: self.nav.audio_stream == Some(a.number),
                    enabled: !self.disc_blocked().blocks(Uo::PrimaryAudioChange),
                }
            })
            .collect()
    }

    pub(super) fn pick_audio(&mut self, number: u32, cx: &mut Context<Self>) {
        if self.refused(Uo::PrimaryAudioChange, cx) {
            return;
        }
        self.send_engine(Command::SelectAudio(number));
        self.nav.audio_stream = Some(number); // the disc confirms with an event
        if let (Some(source), Some(track)) = (
            self.source.clone().filter(|s| self.remembers_choices(s)),
            self.streams.audio.iter().find(|t| t.number == number),
        ) {
            let saved = SavedAudio {
                number,
                language: track.language.clone(),
            };
            self.recent.set_audio(&source, saved);
            self.save_session();
        }
        cx.notify();
    }

    /// When resuming `source`: reopen its secondary audio file now, and hold
    /// its disc audio track until the disc reports its tracks.
    fn restore_audio(&mut self, source: &Path) {
        let Some(entry) = self.recent.entry(source) else {
            return;
        };
        self.pending_audio = entry.audio.clone();
        if let Some(sec) = entry.secondary.clone() {
            if sec.path.is_file() {
                tracing::info!(path = %sec.path.display(), "restoring secondary audio");
                // The engine applies the mix to the file once it's open.
                self.send_engine(Command::SetSecondaryMix {
                    gain: sec.gain,
                    offset_ms: sec.offset_ms,
                });
                self.send_engine(Command::SetSecondaryAudio(Some(sec.path.clone())));
                self.loading_secondary = Some(sec);
            } else {
                tracing::warn!(path = %sec.path.display(), "saved secondary audio missing");
            }
        }
    }

    /// Apply a saved disc audio track now that the tracks are known: the
    /// same stream number if its language still matches, else the first
    /// track in that language.
    fn apply_pending_audio(&mut self) {
        let Some(saved) = self.pending_audio.take() else {
            return;
        };
        let tracks = &self.streams.audio;
        let number = tracks
            .iter()
            .find(|t| t.number == saved.number && t.language == saved.language)
            .or_else(|| tracks.iter().find(|t| t.language == saved.language))
            .map(|t| t.number);
        tracing::info!(?saved, ?number, "applying saved audio track");
        if let Some(n) = number {
            self.send_engine(Command::SelectAudio(n));
            self.nav.audio_stream = Some(n);
        }
    }

    /// Record the secondary audio (or its absence) for the playing source.
    fn remember_secondary(&mut self) {
        let Some(source) = self.source.clone() else {
            return;
        };
        let saved = self.secondary.as_ref().map(|s| SavedSecondary {
            path: s.path.clone(),
            gain: s.gain,
            offset_ms: s.offset_ms,
        });
        self.recent.set_secondary(&source, saved);
        self.save_session();
    }

    pub(super) fn add_secondary_audio(&mut self, cx: &mut Context<Self>) {
        self.close_media_menu(cx);
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(t!("media.add_audio_prompt").into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = paths.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let _ = this.update(cx, |view, _| {
                let (gain, offset_ms) = view
                    .secondary
                    .as_ref()
                    .map_or((1.0, 0), |s| (s.gain, s.offset_ms));
                // Set the mix first: the engine applies it to the new file.
                view.send_engine(Command::SetSecondaryMix { gain, offset_ms });
                view.send_engine(Command::SetSecondaryAudio(Some(path.clone())));
                view.loading_secondary = Some(SavedSecondary {
                    path,
                    gain,
                    offset_ms,
                });
            });
        })
        .detach();
    }

    pub(super) fn remove_secondary_audio(&mut self, cx: &mut Context<Self>) {
        self.send_engine(Command::SetSecondaryAudio(None));
        self.secondary = None;
        self.loading_secondary = None;
        self.remember_secondary();
        cx.notify();
    }

    pub(super) fn nudge_secondary_offset(&mut self, delta_ms: i64, cx: &mut Context<Self>) {
        if let Some(s) = &mut self.secondary {
            s.offset_ms += delta_ms;
        }
        self.apply_secondary_mix(cx);
    }

    /// `delta` in percent.
    pub(super) fn nudge_secondary_volume(&mut self, delta: i64, cx: &mut Context<Self>) {
        if let Some(s) = &mut self.secondary {
            s.gain = ((s.gain * 100.0).round() + delta as f32).clamp(0.0, 200.0) / 100.0;
        }
        self.apply_secondary_mix(cx);
    }

    fn apply_secondary_mix(&mut self, cx: &mut Context<Self>) {
        if let Some(s) = &self.secondary {
            self.send_engine(Command::SetSecondaryMix {
                gain: s.gain,
                offset_ms: s.offset_ms,
            });
        }
        self.remember_secondary();
        self.controls_activity(cx);
        cx.notify();
    }

    /// The output volume: the chosen one, faded by the sleep timer.
    fn gain(&self) -> f32 {
        self.config.audio.gain() * self.sleep_fade
    }

    /// The Playback tab's Speed: play at `speed` (snapped to steps).
    pub(super) fn set_speed(&mut self, speed: f32, cx: &mut Context<Self>) {
        let speed = snap_speed(speed);
        if speed != self.speed {
            // Where it is now, at the old speed: the new one runs from here.
            self.clock = self.playback_time().map(|t| (t, Instant::now()));
            self.speed = speed;
            self.send_engine(Command::SetSpeed(speed));
        }
        self.controls_activity(cx);
        cx.notify();
    }

    pub(super) fn begin_speed_drag(&mut self, pos: gpui::Point<Pixels>, cx: &mut Context<Self>) {
        self.speed_drag = true;
        self.drag_speed(pos, cx);
    }

    fn drag_speed(&mut self, pos: gpui::Point<Pixels>, cx: &mut Context<Self>) {
        let Some(b) = self.speed_bounds.get() else {
            return;
        };
        let width = f32::from(b.size.width).max(1.0);
        let fraction = (f32::from(pos.x - b.origin.x) / width).clamp(0.0, 1.0);
        self.set_speed(media_menu::speed_at(fraction), cx);
    }

    fn end_speed_drag(&mut self, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.speed_drag) {
            cx.notify();
        }
    }

    /// Reverse can be turned on: a file's playing (a disc's read forwards,
    /// through its menus).
    fn can_reverse(&self) -> bool {
        self.song.is_none() && self.playing_file() && self.engine.is_some()
    }

    /// The Playback tab's Reverse.
    pub(super) fn set_reverse(&mut self, on: bool, cx: &mut Context<Self>) {
        if on == self.reverse || (on && !self.can_reverse()) {
            return;
        }
        self.clock = self.playback_time().map(|t| (t, Instant::now()));
        self.reverse = on;
        self.send_engine(Command::SetReverse(on));
        self.controls_activity(cx);
        cx.notify();
    }

    /// Playing backwards has reached the start: stop there, paused, ready
    /// to play forwards.
    fn watch_for_reverse_start(&mut self, p: PlaybackPosition) {
        if self.reverse && p.time < REVERSE_START {
            tracing::info!("played back to the start");
            self.reverse = false;
            self.send_engine(Command::SetReverse(false));
            self.send_engine(Command::SetPaused(true));
        }
    }

    /// The Playback tab's Sleep Timer: stop playback after `minutes`
    /// (fading out first), or never (`None`).
    pub(super) fn set_sleep_timer(&mut self, minutes: Option<u32>, cx: &mut Context<Self>) {
        self.sleep_generation += 1;
        self.sleep = minutes.map(|minutes| SleepTimer {
            minutes,
            ends: Instant::now() + Duration::from_secs(u64::from(minutes) * 60),
        });
        if self.sleep_fade < 1.0 {
            self.sleep_fade = 1.0;
            self.restore_volume();
        }
        if self.sleep.is_some() {
            let generation = self.sleep_generation;
            cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor().timer(SLEEP_TICK).await;
                    let going = this
                        .update(cx, |view, cx| view.sleep_tick(generation, cx))
                        .unwrap_or(false);
                    if !going {
                        break;
                    }
                }
            })
            .detach();
        }
        cx.notify();
    }

    /// The sleep timer's tick: fade out over its last moments, then stop.
    /// False once it's done with (or replaced).
    fn sleep_tick(&mut self, generation: u64, cx: &mut Context<Self>) -> bool {
        if generation != self.sleep_generation {
            return false;
        }
        let Some(timer) = self.sleep else {
            return false;
        };
        let left = timer.ends.saturating_duration_since(Instant::now());
        if left.is_zero() {
            tracing::info!(minutes = timer.minutes, "sleep timer: stopping");
            self.sleep = None;
            self.sleep_generation += 1;
            if self.source.is_some() || self.song.is_some() {
                self.stop_by_user(cx);
            }
            // Back to the chosen volume for whatever plays next.
            self.sleep_fade = 1.0;
            self.restore_volume();
            cx.notify();
            return false;
        }
        let fade = (left.as_secs_f32() / SLEEP_FADE.as_secs_f32()).min(1.0);
        if (fade - self.sleep_fade).abs() > f32::EPSILON {
            self.sleep_fade = fade;
            self.restore_volume();
        }
        // The time left shows in the Playback tab.
        if self
            .media_menu
            .is_some_and(|(_, tab)| tab == MediaTab::Playback)
        {
            cx.notify();
        }
        true
    }

    /// Put the output at [`Self::gain`] (not as a change of the volume
    /// setting: nothing's saved or shown).
    fn restore_volume(&self) {
        if let Some(song) = &self.song {
            song.player.set_volume(self.gain());
        }
        self.send_engine(Command::SetVolume(self.gain()));
    }

    /// What the Playback tab shows.
    fn playback_view(&self) -> PlaybackView {
        PlaybackView {
            reverse: self.reverse,
            can_reverse: self.can_reverse(),
            speed: self.speed,
            speed_dragging: self.speed_drag,
            speed_bounds: self.speed_bounds.clone(),
            sleep: self.sleep.map(|s| s.minutes),
            sleep_left: self
                .sleep
                .map(|s| s.ends.saturating_duration_since(Instant::now())),
            sleep_open: self.open_select == Some(media_menu::SLEEP_SELECT),
        }
    }

    /// Playback time now, interpolated between engine position updates.
    fn playback_time(&self) -> Option<Duration> {
        let (t, at) = self.clock?;
        if self.paused {
            return Some(t);
        }
        let passed = at.elapsed().mul_f32(self.speed);
        Some(if self.reverse {
            t.saturating_sub(passed)
        } else {
            t + passed
        })
    }

    /// Open the media popover from `anchor` on `tab`, or close it if it's
    /// already open there.
    pub(super) fn toggle_media_menu(
        &mut self,
        anchor: MediaAnchor,
        tab: MediaTab,
        cx: &mut Context<Self>,
    ) {
        self.media_menu = match self.media_menu {
            Some((a, _)) if a == anchor => None,
            _ => Some((anchor, tab)),
        };
        self.queue_open = false;
        // Opening shows the tab straight away; only switches slide. Keep the
        // counter so a later switch never reuses a finished animation's id.
        self.media_transition = self.media_transition.map(|(_, g)| (tab, g));
        self.controls.pinned = self.media_menu.is_some();
        self.controls_activity(cx);
        cx.notify();
    }

    pub(super) fn set_media_tab(&mut self, tab: MediaTab, cx: &mut Context<Self>) {
        if let Some((_, t)) = &mut self.media_menu
            && *t != tab
        {
            let generation = self.media_transition.map_or(0, |(_, g)| g + 1);
            self.media_transition = Some((*t, generation));
            *t = tab;
        }
        cx.notify();
    }

    pub(super) fn close_media_menu(&mut self, cx: &mut Context<Self>) {
        self.media_menu = None;
        if self.open_select == Some(media_menu::SLEEP_SELECT) {
            self.open_select = None;
        }
        self.controls.pinned = false;
        self.controls_activity(cx);
        cx.notify();
    }

    /// Entries for the subtitle popover.
    /// What choosing `pick` does to the disc's subtitles, as the disc's
    /// mask sees it: turning them on or off, switching track, or nothing.
    fn subtitle_uo(&self, pick: SubtitlePick) -> Option<Uo> {
        let disc_on = self.nav.pg_enabled && !self.external_active;
        match pick {
            SubtitlePick::Off | SubtitlePick::External => disc_on.then_some(Uo::PgEnableDisable),
            SubtitlePick::Disc(_) if !disc_on => Some(Uo::PgEnableDisable),
            SubtitlePick::Disc(n) => (self.nav.pg_stream != Some(n)).then_some(Uo::PgChange),
        }
    }

    pub(super) fn subtitle_choices(&self) -> Vec<SubtitleChoice> {
        let disc_on = self.nav.pg_enabled && !self.external_active;
        let allowed = |pick| {
            self.subtitle_uo(pick)
                .is_none_or(|uo| !self.disc_blocked().blocks(uo))
        };
        let mut choices = vec![SubtitleChoice {
            label: t!("common.off").into(),
            detail: None,
            checked: !disc_on && !self.external_active,
            pick: SubtitlePick::Off,
            enabled: allowed(SubtitlePick::Off),
        }];
        choices.extend(self.streams.subtitles.iter().map(|t| SubtitleChoice {
            label: language_name(&t.language).into(),
            // A file's track's own name tells same-language tracks apart.
            detail: Some(match &t.title {
                Some(title) => format!("#{} · {title}", t.number).into(),
                None if t.text && !self.playing_file() => {
                    format!("#{} · {}", t.number, t!("media.text")).into()
                }
                None => format!("#{}", t.number).into(),
            }),
            checked: disc_on && self.nav.pg_stream == Some(t.number),
            pick: SubtitlePick::Disc(t.number),
            enabled: allowed(SubtitlePick::Disc(t.number)),
        }));
        if let Some(ext) = &self.external_subs {
            choices.push(SubtitleChoice {
                label: ext.name.clone().into(),
                detail: Some(t!("media.file").into()),
                checked: self.external_active,
                pick: SubtitlePick::External,
                enabled: allowed(SubtitlePick::External),
            });
        }
        choices
    }

    pub(super) fn pick_subtitle(&mut self, pick: SubtitlePick, cx: &mut Context<Self>) {
        // Close first: commands are ignored while a popover is open.
        self.close_media_menu(cx);
        if let Some(uo) = self.subtitle_uo(pick).filter(|&uo| self.blocked.blocks(uo))
            && self.refused(uo, cx)
        {
            return;
        }
        // One source at a time: an external file hides the disc's subtitles.
        let (disc, external) = match pick {
            SubtitlePick::Off => (None, false),
            SubtitlePick::Disc(n) => (Some(n), false),
            SubtitlePick::External => (None, self.external_subs.is_some()),
        };
        self.external_active = external;
        self.send(Command::SelectSubtitle(disc));
        let saved = match pick {
            SubtitlePick::Off => Some(SavedSubtitles::Off),
            SubtitlePick::Disc(n) => {
                self.streams
                    .subtitles
                    .iter()
                    .find(|t| t.number == n)
                    .map(|t| SavedSubtitles::Disc {
                        number: n,
                        language: t.language.clone(),
                    })
            }
            SubtitlePick::External => self.external_file_choice(),
        };
        if let Some(saved) = saved {
            self.remember_subtitles(saved);
        }
        cx.notify();
    }

    /// The Next Audio shortcut: the next audio track, round again after
    /// the last.
    fn cycle_audio(&mut self, cx: &mut Context<Self>) {
        self.cycled_audio = None;
        if self.source.is_none() || self.overlay_open() {
            return;
        }
        let choices = self.audio_choices();
        let current = choices.iter().position(|c| c.checked).unwrap_or(0);
        let next = (1..choices.len())
            .map(|step| &choices[(current + step) % choices.len()])
            .find(|c| c.enabled);
        let Some(next) = next else {
            // Nothing else to choose: say so.
            self.cycled_audio = Some((t!("toast.no_other_audio").into(), Instant::now()));
            return;
        };
        let name: SharedString = t!(
            "toast.audio",
            name = format!("{} ({})", next.label, next.detail)
        )
        .into();
        let number = next.number;
        self.pick_audio(number, cx);
        self.cycled_audio = Some((name, Instant::now()));
    }

    /// The Cycle Subtitles shortcut: the next subtitles the disc allows
    /// (off, each track, then a subtitle file), round again after the last.
    fn cycle_subtitles(&mut self, cx: &mut Context<Self>) {
        // Pressed again before the engine's confirmed the last: from that.
        let recent = self.cycled_subtitles_recent();
        self.cycled_subtitles = None;
        if self.source.is_none() || self.overlay_open() {
            return;
        }
        let choices = self.subtitle_choices();
        let current = match &recent {
            Some(pick) => choices.iter().position(|c| c.pick == *pick),
            None => choices.iter().position(|c| c.checked),
        }
        .unwrap_or(0);
        let Some(next) = (1..choices.len())
            .map(|step| &choices[(current + step) % choices.len()])
            .find(|c| c.enabled)
        else {
            // Nothing else to choose: say so.
            self.cycled_subtitles = Some((
                choices.get(current).map_or(SubtitlePick::Off, |c| c.pick),
                t!("toast.no_subtitles").into(),
                Instant::now(),
            ));
            return;
        };
        let name: SharedString = match next.pick {
            SubtitlePick::Off => t!("toast.subtitles_off").into(),
            _ => match &next.detail {
                Some(detail) => t!(
                    "toast.subtitles",
                    name = format!("{} ({detail})", next.label)
                ),
                None => t!("toast.subtitles", name = next.label),
            }
            .into(),
        };
        let pick = next.pick;
        self.pick_subtitle(pick, cx);
        self.cycled_subtitles = Some((pick, name, Instant::now()));
    }

    /// What Cycle Subtitles chose, if it was only just now.
    fn cycled_subtitles_recent(&self) -> Option<SubtitlePick> {
        self.cycled_subtitles
            .as_ref()
            .filter(|(_, _, at)| at.elapsed() < Duration::from_secs(2))
            .map(|(pick, _, _)| *pick)
    }

    fn external_file_choice(&self) -> Option<SavedSubtitles> {
        let path = self.external_subs.as_ref()?.path.clone()?;
        Some(SavedSubtitles::File { path })
    }

    /// Record the subtitle choice for the playing source (saved with the
    /// recent list, restored on resume).
    fn remember_subtitles(&mut self, saved: SavedSubtitles) {
        if let Some(source) = self.source.clone().filter(|s| self.remembers_choices(s)) {
            tracing::debug!(?saved, "subtitle choice remembered");
            self.recent.set_subtitles(&source, saved);
            self.save_session();
        }
    }

    /// When resuming `source`: reload a saved subtitle file now, or hold a
    /// disc track choice until the disc reports its tracks.
    fn restore_subtitles(&mut self, source: &Path, cx: &mut Context<Self>) {
        let Some(saved) = self.recent.subtitles(source).cloned() else {
            return;
        };
        tracing::info!(?saved, "restoring subtitles");
        match saved {
            SavedSubtitles::File { path } => {
                let encoding = self.config.subtitles.file_encoding();
                let load = cx
                    .background_executor()
                    .spawn(async move { ExternalSubtitles::load(&path, encoding) });
                cx.spawn(async move |this, cx| {
                    let loaded = load.await;
                    let _ = this.update(cx, |view, cx| {
                        match loaded {
                            Ok(subs) => {
                                view.external_subs = Some(subs);
                                view.external_active = true;
                                view.send(Command::SelectSubtitle(None));
                            }
                            Err(e) => tracing::warn!(error = %e, "saved subtitle file unavailable"),
                        }
                        cx.notify();
                    });
                })
                .detach();
            }
            other => self.pending_subtitles = Some(other),
        }
    }

    /// Load a subtitle file found beside the video file `source` (Settings
    /// → Subtitles → "Find subtitle files"), so it's in the subtitles menu;
    /// shown straight away if `may_show`, subtitles show by default, and
    /// it's in a language wanted.
    fn find_subtitles_beside(&mut self, source: &Path, may_show: bool, cx: &mut Context<Self>) {
        let subtitles = &self.config.subtitles;
        let languages = subtitles.languages();
        let encoding = subtitles.file_encoding();
        let show = may_show && subtitles.show_by_default;
        let video = source.to_path_buf();
        let load = cx.background_executor().spawn(async move {
            let found = crate::subtitles::find_beside(&video, &languages)?;
            match ExternalSubtitles::load(&found.path, encoding) {
                Ok(subs) => Some((subs, found.wanted)),
                Err(e) => {
                    tracing::warn!(error = %e, "subtitle file beside the video unreadable");
                    None
                }
            }
        });
        let source = source.to_path_buf();
        cx.spawn(async move |this, cx| {
            let Some((subs, wanted)) = load.await else {
                return;
            };
            let _ = this.update(cx, |view, cx| {
                // Unless playback moved on, or a file was chosen meanwhile.
                if view.source.as_deref() != Some(source.as_path()) || view.external_subs.is_some()
                {
                    return;
                }
                tracing::info!(file = %subs.name, wanted, "subtitle file found beside the video");
                view.external_subs = Some(subs);
                if show && wanted {
                    view.external_active = true;
                    view.send(Command::SelectSubtitle(None));
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Apply a saved disc subtitle choice now that the tracks are known:
    /// the same stream number if its language still matches, else the first
    /// track in that language.
    fn apply_pending_subtitles(&mut self) {
        let Some(saved) = self.pending_subtitles.take() else {
            return;
        };
        let number = match &saved {
            SavedSubtitles::Disc { number, language } => self
                .streams
                .subtitles
                .iter()
                .find(|t| t.number == *number && &t.language == language)
                .or_else(|| {
                    self.streams
                        .subtitles
                        .iter()
                        .find(|t| &t.language == language)
                })
                .map(|t| t.number),
            _ => None,
        };
        tracing::info!(?saved, ?number, "applying saved subtitles");
        self.send_engine(Command::SelectSubtitle(number));
    }

    pub(super) fn add_external_subtitles(&mut self, cx: &mut Context<Self>) {
        self.close_media_menu(cx);
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(t!("media.add_subtitles_prompt").into()),
        });
        let encoding = self.config.subtitles.file_encoding();
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = paths.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let loaded = ExternalSubtitles::load(&path, encoding);
            let _ = this.update(cx, |view, cx| {
                match loaded {
                    Ok(subs) => {
                        tracing::info!(file = %subs.name, "external subtitles loaded");
                        view.external_subs = Some(subs);
                        view.external_active = true;
                        view.send(Command::SelectSubtitle(None));
                        if let Some(saved) = view.external_file_choice() {
                            view.remember_subtitles(saved);
                        }
                    }
                    Err(e) => view.error = Some(t!("error.load_subtitles", error = e).into()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Open the OpenSubtitles search, pre-filled with the disc's title.
    pub(super) fn open_opensubtitles(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_media_menu(cx);
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let language = self
            .config
            .subtitles
            .languages()
            .first()
            .and_then(|l| os_api::search_language(l))
            .map(|code| (code, language_name(code)));
        let has_key = self.config.opensubtitles.api_key().is_some();
        let query = if self.source.is_some() {
            self.now_playing_title()
        } else {
            String::new()
        };
        self.os_search = Some(SearchState {
            query,
            focus,
            language_only: language.is_some(),
            language,
            status: if has_key {
                SearchStatus::Idle
            } else {
                SearchStatus::NoKey
            },
            results: Vec::new(),
            searched: false,
            task: None,
        });
        if has_key
            && self
                .os_search
                .as_ref()
                .is_some_and(|s| !s.query.trim().is_empty())
        {
            self.opensubtitles_search(cx);
        }
        cx.notify();
    }

    pub(super) fn close_opensubtitles(&mut self, cx: &mut Context<Self>) {
        self.os_search = None; // drops any running request's UI update
        self.refocus_player = true;
        cx.notify();
    }

    pub(super) fn opensubtitles_key(&mut self, ev: &gpui::KeyDownEvent, cx: &mut Context<Self>) {
        let clipboard = || cx.read_from_clipboard().and_then(|c| c.text());
        let Some(state) = &mut self.os_search else {
            return;
        };
        match state.key(ev, clipboard) {
            Some(true) => self.opensubtitles_search(cx),
            Some(false) => {}
            None => return, // not ours (e.g. Esc closes the dialog)
        }
        cx.stop_propagation();
        cx.notify();
    }

    pub(super) fn opensubtitles_toggle_language(&mut self, cx: &mut Context<Self>) {
        if let Some(state) = &mut self.os_search {
            state.language_only = !state.language_only;
        }
        self.opensubtitles_search(cx);
    }

    pub(super) fn opensubtitles_search(&mut self, cx: &mut Context<Self>) {
        let Some(key) = self.config.opensubtitles.api_key() else {
            return;
        };
        let Some(state) = &mut self.os_search else {
            return;
        };
        let query = state.query.trim().to_string();
        if query.is_empty() {
            return;
        }
        let languages: Vec<&'static str> = state
            .language
            .as_ref()
            .filter(|_| state.language_only)
            .map(|(code, _)| vec![*code])
            .unwrap_or_default();
        state.status = SearchStatus::Searching;
        let request = cx
            .background_executor()
            .spawn(async move { OpenSubtitles::new(key).search(&query, &languages) });
        state.task = Some(cx.spawn(async move |this, cx| {
            let result = request.await;
            let _ = this.update(cx, |view, cx| {
                let Some(state) = &mut view.os_search else {
                    return;
                };
                state.searched = true;
                match result {
                    Ok(results) => {
                        state.results = results;
                        state.status = SearchStatus::Idle;
                    }
                    Err(e) => state.status = SearchStatus::Error(e),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// Download result `index` and show it as external subtitles.
    pub(super) fn opensubtitles_pick(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(key) = self.config.opensubtitles.api_key() else {
            return;
        };
        let encoding = self.config.subtitles.file_encoding();
        let Some(state) = &mut self.os_search else {
            return;
        };
        let Some(result) = state.results.get(index).cloned() else {
            return;
        };
        state.status = SearchStatus::Downloading(result.file_name.clone());
        let request = cx.background_executor().spawn(async move {
            let file = OpenSubtitles::new(key).download(result.file_id)?;
            tracing::info!(file = %file.file_name, remaining = ?file.remaining, "subtitle downloaded");
            // Cached so a resumed session can reload it without downloading.
            ExternalSubtitles::save_to_cache(&file.file_name, &file.bytes, encoding)
        });
        state.task = Some(cx.spawn(async move |this, cx| {
            let result = request.await;
            let _ = this.update(cx, |view, cx| {
                match result {
                    Ok(subs) => {
                        view.external_subs = Some(subs);
                        view.external_active = true;
                        view.close_opensubtitles(cx);
                        view.send(Command::SelectSubtitle(None));
                        if let Some(saved) = view.external_file_choice() {
                            view.remember_subtitles(saved);
                        }
                    }
                    Err(e) => {
                        if let Some(state) = &mut view.os_search {
                            state.status = SearchStatus::Error(e);
                        }
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// The text subtitles due now (a subtitle file's, or a file's text
    /// track's) for a picture `frame_h` tall, raised by `lift` (to clear
    /// the controller), in the style chosen in Settings → Subtitles.
    fn external_cue(&self, frame_h: f32, lift: f32) -> Option<impl IntoElement + use<>> {
        let text = if self.external_active {
            self.external_subs
                .as_ref()?
                .text_at(self.playback_time()?)?
        } else {
            self.file_subs
                .at(self.file_subtitle_stream()?, self.playback_time()?)
                .text?
        };
        Some(subtitle_text::cue(
            &text,
            &self.config.subtitles,
            frame_h,
            lift,
        ))
    }

    /// The playing file's subtitle stream that's showing (its index), if
    /// one is.
    fn file_subtitle_stream(&self) -> Option<usize> {
        if self.external_active || !self.nav.pg_enabled || !self.playing_file() {
            return None;
        }
        let n = self.nav.pg_stream?;
        let track = self.streams.subtitles.iter().find(|t| t.number == n)?;
        Some(usize::from(track.pid))
    }

    /// The playing file's picture subtitles due now, on the picture at
    /// `place` (in the showing part's coordinates, `within` tall), raised
    /// by `lift`.
    fn file_subtitle_pictures(
        &self,
        place: framing::Rect,
        lift: f32,
        within: f32,
    ) -> Vec<impl IntoElement + use<>> {
        let Some((stream, t)) = self.file_subtitle_stream().zip(self.playback_time()) else {
            return Vec::new();
        };
        let Some(((cw, ch), parts)) = self.file_subs.at(stream, t).pictures else {
            return Vec::new();
        };
        let (sx, sy) = (place.w / cw.max(1.0), place.h / ch.max(1.0));
        parts
            .iter()
            .map(|p| {
                let (w, h) = (p.w * sx, p.h * sy);
                // Kept in the part showing (a bar may be cropped away), and
                // above the controller.
                let y = (place.y + p.y * sy).min(within - h).max(0.0) - lift;
                img(p.image.clone())
                    .absolute()
                    .left(px(place.x + p.x * sx))
                    .top(px(y))
                    .w(px(w))
                    .h(px(h))
            })
            .collect()
    }

    /// The seek bar's width, as last laid out.
    fn bar_width(&self) -> f32 {
        self.seek_bounds
            .get()
            .map_or(1.0, |b| f32::from(b.size.width).max(1.0))
    }

    /// Window position → fraction along the seek bar.
    fn bar_fraction(&self, pos: gpui::Point<Pixels>) -> f32 {
        let left = self
            .seek_bounds
            .get()
            .map_or(0.0, |b| f32::from(b.origin.x));
        ((f32::from(pos.x) - left) / self.bar_width()).clamp(0.0, 1.0)
    }

    pub(super) fn hover_seek_bar(&mut self, pos: gpui::Point<Pixels>, cx: &mut Context<Self>) {
        let fraction = self.bar_fraction(pos);
        self.seek_hover = Some(fraction);
        if let (Some(previews), Some(info)) = (self.previews.as_mut(), self.playlist.as_ref()) {
            previews.hover(info.duration.mul_f32(fraction));
        }
        cx.notify();
    }

    pub(super) fn clear_seek_hover(&mut self, cx: &mut Context<Self>) {
        if let Some(p) = self.previews.as_mut() {
            p.unhover();
        }
        if self.seek_hover.take().is_some() {
            cx.notify();
        }
    }

    /// Start a thumbnail worker for a newly playing playlist (or keep the
    /// current one if it's the same playlist).
    fn start_previews(&mut self, info: &PlaylistInfo, cx: &mut Context<Self>) {
        if self
            .previews
            .as_ref()
            .is_some_and(|p| p.playlist() == info.playlist)
        {
            return;
        }
        self.stop_previews(cx);
        let Some(source) = self.source.clone() else {
            return;
        };
        let (tx, rx) = async_channel::unbounded();
        let on_result = move |time, frame| {
            let _ = tx.try_send((time, frame));
        };
        let worker = if self.playing_file() {
            Thumbnailer::start_file(&source, info.playlist, on_result)
        } else {
            Thumbnailer::start(
                &source,
                keys::active(self.config.keydb.as_deref()),
                info.playlist,
                on_result,
            )
        };
        let Some(worker) = worker else {
            return;
        };
        let results = cx.spawn(async move |this, cx| {
            while let Ok((time, frame)) = rx.recv().await {
                let image = frame.and_then(|f| {
                    RgbaImage::from_raw(f.width, f.height, f.bgra)
                        .map(|b| Arc::new(RenderImage::new(vec![Frame::new(b)])))
                });
                let alive = this.update(cx, |view, cx| {
                    let Some(previews) = view.previews.as_mut() else {
                        return;
                    };
                    if let Some(old) = previews.insert(time, image) {
                        cx.drop_image(old, None);
                    }
                    cx.notify();
                });
                if alive.is_err() {
                    return;
                }
            }
        });
        self.previews = Some(SeekPreviews::new(worker, info.duration, results));
    }

    pub(super) fn can_screenshot(&self) -> bool {
        self.source.is_some() && self.on_screen.is_some()
    }

    /// Save the video frame on screen (no subtitles or menus) as a PNG.
    pub(super) fn take_screenshot(&mut self, cx: &mut Context<Self>) {
        let Some((image, pts)) = self.on_screen.clone().filter(|_| self.source.is_some()) else {
            return;
        };
        let control = self.video_control.clone();
        let title = self.now_playing_title();
        let at = self
            .position
            .filter(|p| {
                self.playlist
                    .as_ref()
                    .is_some_and(|i| i.playlist == p.playlist)
            })
            .map(|p| p.time);
        let Some(dir) = self.screenshot_dir() else {
            self.show_notice(t!("notice.screenshot_no_folder"), cx);
            return;
        };
        let task = cx.background_executor().spawn(async move {
            // Shown scaled down to fit the window: save the full-size frame.
            if let Some(full) = control.full_size_frame(pts) {
                return screenshot::save_in(&dir, &full.bgra, full.width, full.height, &title, at);
            }
            let size = image.size(0);
            let bytes = image
                .as_bytes(0)
                .ok_or_else(|| t!("screenshot.err.no_frame").into_owned())?;
            screenshot::save_in(
                &dir,
                bytes,
                size.width.0 as u32,
                size.height.0 as u32,
                &title,
                at,
            )
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |view, cx| {
                let message = match result {
                    Ok(path) => {
                        tracing::info!(path = %path.display(), "screenshot saved");
                        let shown = screenshot::tilde(&path);
                        t!("notice.screenshot_saved", path = shown)
                    }
                    Err(e) => {
                        tracing::warn!(error = %e, "screenshot failed");
                        t!("notice.screenshot_failed", error = e)
                    }
                };
                view.show_notice(message, cx);
            });
        })
        .detach();
    }

    /// A keyboard shortcut ran: if it was a playback command, say which.
    fn keystroke_done(&mut self, ev: &gpui::KeystrokeEvent, cx: &mut Context<Self>) {
        let Some(action) = &ev.action else { return };
        let Some(shortcut) = shortcuts::playback_shortcut(action.as_ref()) else {
            return;
        };
        let Some(keys) = shortcuts::from_keystroke(&ev.keystroke) else {
            return;
        };
        if self.source.is_none() || self.overlay_open() {
            return; // the shortcut did nothing
        }
        let label = match shortcut.id {
            // Say what happened, not "Play / pause". `paused` changes when
            // the engine confirms, later: for now it's the state before.
            "play_pause" if self.paused => t!("toast.playing"),
            "play_pause" => t!("toast.paused"),
            // What it chose (nothing to say if it didn't run).
            "cycle_subtitles" => match &self.cycled_subtitles {
                Some((_, name, at)) if at.elapsed() < Duration::from_secs(1) => {
                    Cow::Owned(name.to_string())
                }
                _ => return,
            },
            "cycle_audio" => match &self.cycled_audio {
                Some((name, at)) if at.elapsed() < Duration::from_secs(1) => {
                    Cow::Owned(name.to_string())
                }
                _ => return,
            },
            id => match shortcuts::skip_of(id) {
                Some((length, _)) => t!(
                    "toast.skip",
                    label = shortcut.label(),
                    amount = match length.secs(&self.config.controls) {
                        n if n >= 60 && n % 60 == 0 => t!("toast.minutes", n = n / 60),
                        n => t!("settings.seconds", n = n),
                    }
                ),
                None => shortcut.label(),
            },
        };
        let generation = self.key_toast.as_ref().map_or(0, |t| t.generation + 1);
        self.key_toast = Some(KeyToast {
            label: label.into_owned().into(),
            keys: shortcuts::key_caps(&keys),
            generation,
        });
        cx.notify();
        self._key_toast_timer = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(key_toast::SHOWN_FOR).await;
            let _ = this.update(cx, |view, cx| {
                view.key_toast = None;
                cx.notify();
            });
        }));
    }

    /// Show `message` over the video for a few seconds.
    fn show_notice(&mut self, message: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.notice = Some(message.into());
        cx.notify();
        self._notice_timer = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(3)).await;
            let _ = this.update(cx, |view, cx| {
                view.notice = None;
                cx.notify();
            });
        }));
    }

    fn stop_previews(&mut self, cx: &mut Context<Self>) {
        if let Some(mut previews) = self.previews.take() {
            for image in previews.drain() {
                cx.drop_image(image, None);
            }
        }
    }

    /// Click on the seek bar at window position `pos`.
    pub(super) fn seek_from_bar(
        &mut self,
        pos: gpui::Point<Pixels>,
        duration: Duration,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let fraction = self.bar_fraction(pos);
        let target = duration.mul_f32(fraction);
        if self.song.is_some() {
            self.seek_song(target, cx);
            return;
        }
        if self.refused(Uo::TimeSearch, cx) {
            return;
        }
        self.send(Command::Seek(target));
        // Move the bar right away; the engine's next position confirms it.
        if let Some(p) = &mut self.position {
            p.time = target;
        }
        self.controls_activity(cx);
    }

    /// Persist what is playing (and where) for "Restart playback" and the
    /// recent list.
    fn save_session(&mut self) {
        if let (Some(path), Some(source)) = (&self.session_path, &self.source) {
            if self.remembers(source) {
                let position = self
                    .position
                    .filter(|_| self.config.privacy.remember_position);
                Session::new(source.clone(), position).save(path);
            } else {
                // Settings → Privacy → "Never remember": not even as the
                // last thing played.
                Session::clear(path);
            }
        }
        if let Some(path) = &self.recent_path {
            self.recent.save(path);
        }
        self.session_saved = Instant::now();
    }

    /// What the Recent page shows.
    fn recent_model(&self) -> RecentModel {
        let saving = self.config.privacy.save_recent;
        let (videos, latest_video) = if saving {
            self.recent_videos()
        } else {
            (Vec::new(), None)
        };
        let (songs, latest_song) = if saving {
            self.recent_song_items()
        } else {
            (Vec::new(), None)
        };
        let tabs = if latest_song > latest_video {
            [RecentTab::Audio, RecentTab::Video]
        } else {
            [RecentTab::Video, RecentTab::Audio]
        };
        RecentModel {
            tabs,
            tab: self.recent_tab.unwrap_or(tabs[0]),
            layout: self.config.interface.recent_layout,
            saving,
            videos,
            songs,
            confirm_clear: self.recent_confirm,
        }
    }

    /// The recent videos that can be played now (a disc only while it's in
    /// its drive, a file while it's there), and when the latest was.
    fn recent_videos(&self) -> (Vec<VideoItem>, Option<u64>) {
        self.recent_video_items(|_| true, usize::MAX)
    }

    /// Up to `limit` of the recent videos that can be played now and that
    /// `keep` keeps (checked before the files are), and when the latest of
    /// those was.
    fn recent_video_items(
        &self,
        keep: impl Fn(&crate::history::RecentEntry) -> bool,
        limit: usize,
    ) -> (Vec<VideoItem>, Option<u64>) {
        let privacy = &self.config.privacy;
        let entries: Vec<_> = self
            .recent
            .entries()
            .iter()
            .filter(|e| !privacy.excludes(&e.source, e.name.as_deref()))
            .filter(|e| keep(e))
            .filter_map(|e| {
                let kind = SourceKind::of(&e.source);
                let disc = match kind {
                    SourceKind::Disc => Some(self.loaded_discs.iter().find(|m| {
                        m.device == e.source
                            && m.label.as_deref().is_some_and(|l| e.is_disc_labelled(l))
                    })?),
                    SourceKind::Stream => None,
                    SourceKind::File | SourceKind::Folder => {
                        self.presence.exists(&e.source).then_some(())?;
                        None
                    }
                };
                Some((e, kind, disc))
            })
            .take(limit)
            .collect();
        let latest = entries.iter().map(|(e, ..)| e.last_played).max();
        let items = entries
            .into_iter()
            .map(|(e, kind, disc)| {
                let resume = e
                    .position
                    .filter(|_| privacy.remember_position)
                    .map(|p| p.to_position());
                let length = e.watched.map(|w| Duration::from_secs_f64(w.length.max(0.)));
                // The disc's artwork, if "Open Disc" has read it.
                let artwork = disc.and_then(|m| match self.disc_probes.get(&m.device)? {
                    (label, Probe::Ready(summary)) if label == &m.label => summary.artwork.clone(),
                    _ => None,
                });
                let name = match (&e.name, disc.and_then(|m| m.label.as_deref())) {
                    (None, Some(label)) => drives::title_case(label),
                    _ => e.display_name(),
                };
                let detail = match resume {
                    _ if !privacy.remember_position => screenshot::tilde(&e.source),
                    None => t!("recent.not_started").into_owned(),
                    Some(p) => {
                        let at = match length {
                            Some(l) => t!(
                                "recent.stopped_at_of",
                                time = short_time(p.time),
                                length = short_time(l)
                            ),
                            None => t!("recent.stopped_at_time", time = short_time(p.time)),
                        };
                        if kind == SourceKind::Disc {
                            let what = match e.watched.and_then(|w| w.main) {
                                Some(true) => t!("recent.main_feature"),
                                _ => t!("recent.title_n", n = p.title),
                            };
                            format!("{what} · {at}")
                        } else {
                            at.into_owned()
                        }
                    }
                };
                let progress = resume.zip(length).and_then(|(p, l)| {
                    (!l.is_zero()).then(|| p.time.as_secs_f32() / l.as_secs_f32())
                });
                VideoItem {
                    source: e.source.clone(),
                    resume,
                    name: name.into(),
                    detail: detail.into(),
                    when: played_when(e.last_played).into(),
                    icon: kind.icon(),
                    artwork,
                    picture: self.video_art(&e.source),
                    progress,
                }
            })
            .collect();
        (items, latest)
    }

    /// The picture for the video at `path`: from the Videos page, else a
    /// frame from it, if it's been played.
    fn video_art(&self, path: &Path) -> Option<VideoArt> {
        self.library_art(path, |p| self.presence.exists(p))
            .or_else(|| self.played_frames.get(path).cloned().map(VideoArt::Still))
    }

    /// Frames for the recent video files with no picture of their own.
    fn want_frames_for_recent(&mut self, cx: &mut Context<Self>) {
        if !self.config.privacy.save_recent {
            return;
        }
        let sources = self
            .recent
            .entries()
            .iter()
            .map(|e| e.source.clone())
            .filter(|s| is_media_file(s))
            .collect();
        self.want_frames(sources, cx);
    }

    /// A frame from each of `sources` (video files) that has no picture of
    /// its own: kept from before, else taken in the background, one at a
    /// time.
    fn want_frames(&mut self, sources: Vec<PathBuf>, cx: &mut Context<Self>) {
        let mut todo = Vec::new();
        for source in sources {
            if !is_media_file(&source)
                || self.played_frames.contains_key(&source)
                || self.library_art(&source, Path::is_file).is_some()
            {
                continue;
            }
            if let Some(frame) = video_frames::cached(&source) {
                self.played_frames.insert(source, frame);
            } else if self.frames_tried.insert(source.clone()) && source.is_file() {
                todo.push(source);
            }
        }
        if todo.is_empty() {
            return;
        }
        let era = self.frames_era;
        cx.spawn(async move |this, cx| {
            for source in todo {
                let video = source.clone();
                let frame = cx
                    .background_executor()
                    .spawn(async move { video_frames::capture(&video) })
                    .await;
                let Some(frame) = frame else {
                    tracing::debug!(file = %source.display(), "no frame for its picture");
                    continue;
                };
                let alive = this.update(cx, |view, cx| {
                    // The history's been cleared since.
                    if view.frames_era != era {
                        let _ = std::fs::remove_file(&frame);
                        return false;
                    }
                    view.played_frames.insert(source, frame);
                    cx.notify();
                    true
                });
                if !matches!(alive, Ok(true)) {
                    return;
                }
            }
        })
        .detach();
    }

    /// Forget the frames taken for played files (the history's cleared).
    fn forget_frames(&mut self, cx: &mut Context<Self>) {
        self.played_frames.clear();
        self.frames_tried.clear();
        self.frames_era += 1;
        cx.background_executor()
            .spawn(async { video_frames::clear() })
            .detach();
    }

    /// The Videos page's picture for the film or episode at `path`: an
    /// episode's still (else its show's poster), or a film's poster.
    /// (`there` says whether a picture's file is still there.)
    fn library_art(&self, path: &Path, there: impl Fn(&Path) -> bool) -> Option<VideoArt> {
        let mut index = self.art_index.borrow_mut();
        if index
            .as_ref()
            .is_none_or(|i| !Arc::ptr_eq(&i.library, &self.videos))
        {
            *index = Some(ArtIndex::of(self.videos.clone()));
        }
        let (still, poster) = index.as_ref()?.art.get(path)?;
        let there = |p: &Option<PathBuf>| p.clone().filter(|p| there(p));
        there(still)
            .map(VideoArt::Still)
            .or_else(|| there(poster).map(VideoArt::Poster))
    }

    /// Check the files the page just drawn asked about, in the background.
    fn check_presence(&mut self, cx: &mut Context<Self>) {
        let due = self.presence.due(Instant::now());
        if due.is_empty() {
            return;
        }
        cx.spawn(async move |this, cx| {
            let results = cx
                .background_executor()
                .spawn(async move { Presence::check(due) })
                .await;
            let _ = this.update(cx, |view, cx| {
                if view.presence.checked(results) {
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// The songs played lately that are still there, and when the latest
    /// was.
    fn recent_song_items(&self) -> (Vec<SongItem>, Option<u64>) {
        self.recent_song_items_up_to(usize::MAX)
    }

    /// Up to `limit` of the songs played lately that are still there.
    fn recent_song_items_up_to(&self, limit: usize) -> (Vec<SongItem>, Option<u64>) {
        let privacy = &self.config.privacy;
        let songs: Vec<_> = self
            .recent_songs
            .songs()
            .iter()
            .filter(|s| !privacy.excludes(&s.song.path, Some(&s.song.title)))
            .filter(|s| self.presence.exists(&s.song.path))
            .take(limit)
            .collect();
        let latest = songs.iter().map(|s| s.played).max();
        let items = songs
            .into_iter()
            .map(|s| {
                let mut song = s.song.clone();
                // A cover that's gone shows the stand-in.
                song.cover = song.cover.filter(|c| self.presence.exists(c));
                SongItem {
                    song,
                    when: played_when(s.played).into(),
                }
            })
            .collect();
        (items, latest)
    }

    /// What the home page shows.
    fn home_model(&self, window: &Window) -> HomeModel {
        let keys = |id: &str| {
            shortcuts::SHORTCUTS
                .iter()
                .find(|s| s.id == id)
                .map(|s| shortcuts::key_caps(s.keys(&self.config.controls.shortcuts)))
                .filter(|caps| caps.iter().any(|k| !k.is_empty()))
                .unwrap_or_default()
        };
        let saving = self.config.privacy.save_recent;
        // Stopped part-way through (and not near the end).
        let watching = if saving && self.config.privacy.remember_position {
            self.recent_video_items(
                |e| {
                    let Some(at) = e.position else {
                        return false;
                    };
                    e.watched
                        .is_none_or(|w| w.length <= 0. || at.seconds / w.length < 0.95)
                },
                HOME_ITEMS,
            )
            .0
        } else {
            Vec::new()
        };
        let songs = if saving {
            self.recent_song_items_up_to(HOME_ITEMS).0
        } else {
            Vec::new()
        };
        let music = (!self.config.audio.roots().is_empty()).then(|| {
            let albums = &self.music.albums;
            home::MusicSummary {
                albums: albums.len(),
                artists: self.music.artists.len(),
                songs: albums.iter().map(|a| a.track_list.len()).sum(),
                length_ms: albums
                    .iter()
                    .flat_map(|a| &a.track_list)
                    .map(|t| t.duration_ms)
                    .sum(),
                busy: self.library_status.busy(),
            }
        });
        let videos = (!self.config.video.roots().is_empty()).then(|| home::VideoSummary {
            films: self.videos.films.len(),
            shows: self.videos.shows.len(),
            episodes: self.videos.shows.iter().map(|s| s.episode_count()).sum(),
            busy: self.videos_scanning,
        });
        let plays = self.play_stats.total_plays();
        let listening = (plays > 0).then(|| {
            let artists = &self.music.artists;
            // One pass (it's redrawn often while a song plays).
            let top_artist = artists
                .iter()
                .filter_map(|a| Some((self.play_stats.artist(&a.name)?, a)))
                .max_by_key(|(p, _)| (p.count, p.last_played))
                .map(|(p, a)| home::TopArtist {
                    key: a.key.clone(),
                    name: a.name.clone(),
                    picture: a.picture.clone(),
                    plays: p.count,
                });
            home::ListeningSummary {
                plays,
                songs_played: self.play_stats.songs_played(),
                top_artist,
            }
        });
        HomeModel {
            open_disc_keys: keys("open_disc"),
            open_file_keys: keys("open_file"),
            open_folder_keys: keys("open_folder"),
            watching,
            songs,
            music,
            videos,
            listening,
            width: f32::from(window.viewport_size().width) - self.rail_space,
        }
    }

    /// Home → "Shuffle All": every song in the library, in a random order.
    pub(super) fn shuffle_all_songs(&mut self, cx: &mut Context<Self>) {
        let songs = self.music_songs();
        let mut choices = self.song_choices(songs.iter().copied());
        fastrand::shuffle(&mut choices);
        self.play_now(choices, cx);
    }

    /// Home → the most played artist: their page.
    pub(super) fn open_artist_from_home(
        &mut self,
        key: String,
        picture: Option<PathBuf>,
        cx: &mut Context<Self>,
    ) {
        self.select_sidebar(SidebarItem::Music, cx);
        // Nothing on screen to fly from.
        self.music_nav.open(key, picture, None, false);
        cx.notify();
    }

    /// Home → "See all": the Recent page, at `tab`.
    pub(super) fn open_recent_tab(&mut self, tab: RecentTab, cx: &mut Context<Self>) {
        self.select_sidebar(SidebarItem::Recent, cx);
        self.set_recent_tab(tab, cx);
    }

    pub(super) fn set_recent_tab(&mut self, tab: RecentTab, cx: &mut Context<Self>) {
        self.recent_tab = Some(tab);
        self.recent_confirm = false;
        cx.notify();
    }

    /// Look through the video folders again (and at TheTVDB, for what
    /// isn't known yet, if that's turned on). What's found replaces the
    /// Videos page's library as it comes.
    pub(super) fn scan_videos(&mut self, cx: &mut Context<Self>) {
        let video = &self.config.video;
        if video.roots().is_empty() {
            self.videos = Arc::default();
            self._videos_scan = None;
            self.videos_scanning = false;
            return;
        }
        let client = video
            .download_info
            .then(|| self.config.thetvdb.api_key())
            .flatten()
            .map(crate::videos::tvdb::Client::new);
        self.video_overrides = Overrides::default_path()
            .map(|p| Overrides::load(&p))
            .unwrap_or_default();
        let updates = crate::videos::start(
            video.roots(),
            video.hidden_extensions.clone(),
            video.hidden_files.clone(),
            client,
            self.video_overrides.clone(),
        );
        self.videos_scanning = true;
        self._videos_scan = Some(cx.spawn(async move |this, cx| {
            while let Ok(library) = updates.recv().await {
                let alive = this.update(cx, |view, cx| {
                    view.videos = library;
                    cx.notify();
                });
                if alive.is_err() {
                    return;
                }
            }
            let _ = this.update(cx, |view, cx| {
                view.videos_scanning = false;
                // Now what has a poster or still is known: frames for
                // the played files that don't.
                view.want_frames_for_recent(cx);
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// The show open on the Videos page, if it's still in the library.
    fn shown_show(&self) -> Option<&crate::videos::Show> {
        let key = self.videos_show.as_ref()?;
        self.videos.shows.iter().find(|s| &s.override_key == key)
    }

    fn videos_model(&self, window: &Window) -> VideosModel {
        let show = self.videos_show.as_ref().and_then(|key| {
            self.videos
                .shows
                .iter()
                .position(|s| &s.override_key == key)
        });
        let interface = &self.config.interface;
        let sort = match self.videos_tab {
            VideosTab::Films => interface.films_sort,
            VideosTab::Tv => interface.shows_sort,
        };
        let search = music::Search::new(&self.videos_search);
        let watched: videos::Watched = self
            .recent
            .entries()
            .iter()
            .map(|e| (e.source.clone(), e.last_played))
            .collect();
        let (mut order, hits) = match self.videos_tab {
            VideosTab::Films => (
                videos::film_order(&self.videos.films, sort, &search, &watched),
                HashMap::new(),
            ),
            VideosTab::Tv => videos::show_order(&self.videos.shows, sort, &search, &watched),
        };
        let library = &self.videos;
        let genres_of = |i: usize| -> &[String] {
            match self.videos_tab {
                VideosTab::Films => &library.films[i].genres,
                VideosTab::Tv => &library.shows[i].genres,
            }
        };
        let count = match self.videos_tab {
            VideosTab::Films => library.films.len(),
            VideosTab::Tv => library.shows.len(),
        };
        let genres = videos::all_genres((0..count).map(genres_of));
        // A genre no longer there (after a rescan) shows them all.
        let genre = self
            .videos_genre(self.videos_tab)
            .filter(|g| genres.contains(g))
            .cloned();
        if let Some(genre) = &genre {
            order.retain(|&i| genres_of(i).contains(genre));
        }
        VideosModel {
            order,
            hits,
            sort,
            sort_open: self.open_select == Some(videos::VIDEOS_SORT),
            genres,
            genre,
            genre_open: self.open_select == Some(videos::VIDEOS_GENRE),
            search: self.videos_search.clone().into(),
            search_focus: self.videos_search_focus.clone(),
            search_focused: self.videos_search_focus.is_focused(window),
            scroll: self.videos_scroll.clone(),
            bar: self.videos_bar.clone(),
            width: f32::from(window.viewport_size().width) - self.rail_space,
            show_scroll: self.videos_show_scroll.clone(),
            show_bar: self.videos_show_bar.clone(),
            library: self.videos.clone(),
            tab: self.videos_tab,
            layout: self.config.interface.videos_layout,
            show,
            season: self.videos_season,
            scanning: self.videos_scanning,
            no_folders: self.config.video.roots().is_empty(),
            progress: self.video_progress(),
            frames: self.played_frames.clone(),
        }
    }

    /// How far into each video playback got, from the history (if
    /// positions are remembered). A video watched to its end starts again.
    fn video_progress(&self) -> HashMap<PathBuf, videos::Progress> {
        let privacy = &self.config.privacy;
        if !privacy.remember_position {
            return HashMap::new();
        }
        self.recent
            .entries()
            .iter()
            .filter_map(|e| {
                let p = e.position?.to_position();
                let length = e.watched.map(|w| Duration::from_secs_f64(w.length.max(0.)));
                let finished = length.is_some_and(|l| p.time + VIDEO_FINISHED >= l);
                let fraction = length
                    .filter(|l| !l.is_zero())
                    .map(|l| p.time.as_secs_f32() / l.as_secs_f32());
                let progress = videos::Progress {
                    resume: (!finished).then_some(p),
                    fraction,
                };
                Some((e.source.clone(), progress))
            })
            .collect()
    }

    pub(super) fn set_videos_tab(&mut self, tab: VideosTab, cx: &mut Context<Self>) {
        self.videos_tab = tab;
        self.videos_show = None;
        cx.notify();
    }

    /// A film or show was right-clicked: its menu, at `at`.
    pub(super) fn open_video_item_menu(
        &mut self,
        target: DetailsTarget,
        name: String,
        at: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        let videos = match &target {
            DetailsTarget::Film(path) => self
                .videos
                .films
                .iter()
                .filter(|f| &f.path == path)
                .map(playlist_ui::film_item)
                .collect(),
            DetailsTarget::Show(key) => self
                .videos
                .shows
                .iter()
                .find(|s| &s.override_key == key)
                .map(playlist_ui::show_items)
                .unwrap_or_default(),
        };
        let file = match &target {
            DetailsTarget::Film(path) => Some(path.clone()),
            DetailsTarget::Show(_) => None,
        };
        self.video_item_menu = Some(ItemMenu {
            at,
            target: Some(target),
            name,
            videos,
            file,
        });
        self.video_menu = None;
        self.quick_menu = None;
        cx.notify();
    }

    /// An episode was right-clicked: its menu, at `at`.
    pub(super) fn open_episode_menu(
        &mut self,
        path: PathBuf,
        at: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        let found = self.videos.shows.iter().find_map(|show| {
            show.seasons.iter().find_map(|season| {
                let e = season.episodes.iter().find(|e| e.path == path)?;
                Some(playlist_ui::episode_item(show, season.number, e))
            })
        });
        let Some(episode) = found else {
            return;
        };
        self.video_item_menu = Some(ItemMenu {
            at,
            target: None,
            name: episode.title.clone(),
            videos: vec![episode],
            file: Some(path),
        });
        self.video_menu = None;
        self.quick_menu = None;
        cx.notify();
    }

    pub(super) fn close_video_item_menu(&mut self, cx: &mut Context<Self>) {
        self.video_item_menu = None;
        cx.notify();
    }

    /// "Edit details…" for `target` (called `name`).
    pub(super) fn open_details_editor(
        &mut self,
        target: DetailsTarget,
        name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let library = self.videos.clone();
        let current = match &target {
            DetailsTarget::Film(path) => self.video_overrides.film(path),
            DetailsTarget::Show(key) => self.video_overrides.show(key),
        }
        .cloned();
        let year = |y: Option<u32>| y.map(|y| y.to_string()).unwrap_or_default();
        let found: Box<dyn Fn(DetailsField) -> String> = match &target {
            DetailsTarget::Film(path) => {
                let film = library.films.iter().find(|f| &f.path == path).cloned();
                Box::new(move |field| match (field, &film) {
                    (DetailsField::Title, Some(f)) => f.title.clone(),
                    (DetailsField::Year, Some(f)) => year(f.year),
                    (DetailsField::Edition, Some(f)) => f.edition.clone().unwrap_or_default(),
                    (DetailsField::TvdbId, _) => t!("details.automatic").into_owned(),
                    _ => String::new(),
                })
            }
            DetailsTarget::Show(key) => {
                let show = library
                    .shows
                    .iter()
                    .find(|s| &s.override_key == key)
                    .cloned();
                Box::new(move |field| match (field, &show) {
                    (DetailsField::Title, Some(s)) => s.name.clone(),
                    (DetailsField::Year, Some(s)) => year(s.year),
                    (DetailsField::TvdbId, _) => t!("details.automatic").into_owned(),
                    _ => String::new(),
                })
            }
        };
        let found_poster = match &target {
            DetailsTarget::Film(path) => library
                .films
                .iter()
                .find(|f| &f.path == path)
                .and_then(|f| f.poster.clone()),
            DetailsTarget::Show(key) => library
                .shows
                .iter()
                .find(|s| &s.override_key == key)
                .and_then(|s| s.poster.clone()),
        };
        let editor = DetailsEditor::new(target, name, current.as_ref(), found, found_poster, cx);
        if let Some(first) = editor.focus.first() {
            window.focus(first, cx);
        }
        self.details_editor = Some(editor);
        cx.notify();
    }

    pub(super) fn close_details_editor(&mut self, cx: &mut Context<Self>) {
        self.details_editor = None;
        self.refocus_player = true;
        cx.notify();
    }

    pub(super) fn focus_details_field(
        &mut self,
        i: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(editor) = &self.details_editor {
            window.focus(&editor.focus[i], cx);
            cx.notify();
        }
    }

    /// A key in field `i`: typing edits it, Tab moves between the fields,
    /// Enter saves (Esc, not handled here, closes the dialog).
    pub(super) fn details_key(
        &mut self,
        i: usize,
        ev: &gpui::KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let clipboard = || cx.read_from_clipboard().and_then(|c| c.text());
        let Some(editor) = &mut self.details_editor else {
            return;
        };
        if ev.keystroke.key == "tab" {
            let n = editor.fields.len();
            let next = if ev.keystroke.modifiers.shift {
                (i + n - 1) % n
            } else {
                (i + 1) % n
            };
            window.focus(&editor.focus[next], cx);
        } else {
            match edit_query(&mut editor.values[i], ev, clipboard) {
                Some(true) => {
                    self.save_details(cx);
                    cx.stop_propagation();
                    return;
                }
                Some(false) => {
                    editor.tidy(i);
                    editor.error = None;
                }
                None => return,
            }
        }
        cx.stop_propagation();
        cx.notify();
    }

    /// "Choose…" beside the poster: pick a picture for it.
    pub(super) fn choose_details_poster(&mut self, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(t!("details.choose_poster_prompt").into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = paths.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let _ = this.update(cx, |view, cx| {
                let Some(editor) = &mut view.details_editor else {
                    return;
                };
                if crate::videos::is_poster_image(&path) {
                    editor.poster = Some(path);
                    editor.error = None;
                } else {
                    editor.error = Some(t!("details.not_a_picture").into());
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// "Automatic" beside the poster: the poster Bloom finds, not yours.
    pub(super) fn clear_details_poster(&mut self, cx: &mut Context<Self>) {
        if let Some(editor) = &mut self.details_editor {
            editor.poster = None;
            cx.notify();
        }
    }

    /// Keep the dialog's corrections and look through the folders again
    /// with them.
    pub(super) fn save_details(&mut self, cx: &mut Context<Self>) {
        let Some(editor) = &mut self.details_editor else {
            return;
        };
        let corrections = match editor.corrections() {
            Ok(c) => c,
            Err(e) => {
                editor.error = Some(e);
                cx.notify();
                return;
            }
        };
        let target = editor.target.clone();
        self.store_details(&target, corrections, cx);
    }

    /// Forget the corrections to the dialog's film or show.
    pub(super) fn reset_details(&mut self, cx: &mut Context<Self>) {
        if let Some(target) = self.details_editor.as_ref().map(|e| e.target.clone()) {
            self.store_details(&target, Override::default(), cx);
        }
    }

    fn store_details(&mut self, target: &DetailsTarget, value: Override, cx: &mut Context<Self>) {
        let Some(path) = Overrides::default_path() else {
            return;
        };
        // From the file, in case it was edited by hand meanwhile.
        let mut overrides = Overrides::load(&path);
        match target {
            DetailsTarget::Film(film) => overrides.set_film(film, value),
            DetailsTarget::Show(key) => overrides.set_show(key, value),
        }
        if let Err(e) = overrides.save(&path) {
            tracing::warn!(error = %e, "can't save video details");
            if let Some(editor) = &mut self.details_editor {
                editor.error = Some(t!("details.cant_save", error = e).into());
            }
            cx.notify();
            return;
        }
        self.close_details_editor(cx);
        self.scan_videos(cx);
    }

    /// The details card for a film or show on the Videos page (gathered
    /// as it's about to show).
    pub(super) fn video_card(&self, target: &DetailsTarget) -> Option<VideoCard> {
        let privacy = &self.config.privacy;
        let date = |secs: u64| music::played_at(i64::try_from(secs).unwrap_or(0));
        let size_of = |path: &Path| {
            std::fs::metadata(path)
                .ok()
                .filter(|m| m.is_file())
                .map(|m| m.len())
        };
        match target {
            DetailsTarget::Film(path) => {
                let film = self.videos.films.iter().find(|f| &f.path == path)?;
                let mut subtitle: Vec<String> =
                    film.year.map(|y| y.to_string()).into_iter().collect();
                subtitle.extend(film.edition.clone());
                let mut stats = Vec::new();
                if privacy.save_recent {
                    match self.recent.entry(path) {
                        None => stats.push((
                            t!("card.played").into(),
                            t!("card.not_watched").into_owned(),
                        )),
                        Some(e) => {
                            if e.plays > 0 {
                                stats.push((t!("card.played").into(), plays_text(e.plays)));
                            }
                            if e.first_played > 0 {
                                stats.push((t!("card.first_watched").into(), date(e.first_played)));
                            }
                            stats.push((t!("card.last_watched").into(), date(e.last_played)));
                            let length =
                                e.watched.map(|w| Duration::from_secs_f64(w.length.max(0.)));
                            let at = e
                                .position
                                .filter(|_| privacy.remember_position)
                                .map(|p| p.to_position().time);
                            if let Some(at) = at {
                                let progress = match length {
                                    Some(l) if at + VIDEO_FINISHED >= l => {
                                        t!("card.finished").into_owned()
                                    }
                                    Some(l) => t!(
                                        "recent.stopped_at_of",
                                        time = short_time(at),
                                        length = short_time(l)
                                    )
                                    .into_owned(),
                                    None => t!("recent.stopped_at_time", time = short_time(at))
                                        .into_owned(),
                                };
                                stats.push((t!("card.progress").into(), progress));
                            }
                            if let Some(l) = length.filter(|l| !l.is_zero()) {
                                stats.push((t!("card.length").into(), short_time(l)));
                            }
                        }
                    }
                }
                let mut file = vec![(
                    if path.is_dir() {
                        t!("card.folder")
                    } else {
                        t!("card.file")
                    }
                    .into(),
                    screenshot::tilde(path),
                )];
                if let Some(bytes) = size_of(path) {
                    file.push((t!("card.size").into(), video_card::size(bytes)));
                }
                if film.added > 0 {
                    file.push((t!("card.added").into(), music::played_at(film.added)));
                }
                Some(VideoCard {
                    title: film.title.clone(),
                    subtitle: subtitle.join(" · "),
                    genres: film.genres.clone(),
                    overview: film.overview.clone(),
                    poster: film.poster.clone(),
                    stats,
                    file,
                })
            }
            DetailsTarget::Show(key) => {
                let show = self.videos.shows.iter().find(|s| &s.override_key == key)?;
                let episodes: Vec<(u32, &crate::videos::Episode)> = show
                    .seasons
                    .iter()
                    .flat_map(|s| s.episodes.iter().map(move |e| (s.number, e)))
                    .collect();
                let mut subtitle: Vec<String> =
                    show.year.map(|y| y.to_string()).into_iter().collect();
                subtitle.push(videos::show_detail(show));
                let mut stats = Vec::new();
                if privacy.save_recent {
                    let played: Vec<(u32, &crate::videos::Episode, &crate::history::RecentEntry)> =
                        episodes
                            .iter()
                            .filter_map(|&(season, e)| {
                                Some((season, e, self.recent.entry(&e.path)?))
                            })
                            .collect();
                    stats.push((
                        t!("card.episodes_played").into(),
                        t!("card.of", done = played.len(), total = episodes.len()).into_owned(),
                    ));
                    let plays: u32 = played.iter().map(|(.., r)| r.plays).sum();
                    if plays > 0 {
                        stats.push((t!("card.played").into(), plays_text(plays)));
                    }
                    if let Some(first) = played
                        .iter()
                        .map(|(.., r)| r.first_played)
                        .filter(|&t| t > 0)
                        .min()
                    {
                        stats.push((t!("card.first_watched").into(), date(first)));
                    }
                    if let Some((season, episode, entry)) =
                        played.iter().max_by_key(|(.., r)| r.last_played)
                    {
                        let mut label = match episode.number {
                            Some(n) => format!("S{season} E{n}"),
                            None => format!("S{season}"),
                        };
                        if let Some(title) = &episode.title {
                            label = format!("{label} · {title}");
                        }
                        stats.push((t!("card.last_episode").into(), label));
                        stats.push((t!("card.last_watched").into(), date(entry.last_played)));
                    }
                }
                let mut file = Vec::new();
                if let Some(folder) = episodes.first().and_then(|(_, e)| e.path.parent()) {
                    file.push((t!("card.folder").into(), screenshot::tilde(folder)));
                }
                let bytes: u64 = episodes.iter().filter_map(|(_, e)| size_of(&e.path)).sum();
                if bytes > 0 {
                    file.push((t!("card.size").into(), video_card::size(bytes)));
                }
                if show.added > 0 {
                    file.push((t!("card.newest_added").into(), music::played_at(show.added)));
                }
                Some(VideoCard {
                    title: show.name.clone(),
                    subtitle: subtitle.join(" · "),
                    genres: show.genres.clone(),
                    overview: show.overview.clone(),
                    poster: show.poster.clone(),
                    stats,
                    file,
                })
            }
        }
    }

    /// The genre the Videos page's films or shows are narrowed to.
    fn videos_genre(&self, tab: VideosTab) -> Option<&String> {
        match tab {
            VideosTab::Films => self.films_genre.as_ref(),
            VideosTab::Tv => self.shows_genre.as_ref(),
        }
    }

    pub(super) fn set_videos_genre(
        &mut self,
        tab: VideosTab,
        genre: Option<String>,
        cx: &mut Context<Self>,
    ) {
        match tab {
            VideosTab::Films => self.films_genre = genre,
            VideosTab::Tv => self.shows_genre = genre,
        }
        self.open_select = None;
        self.videos_to_top();
        self.videos_inertia.stop();
        cx.notify();
    }

    /// The Videos page's order for the films or the shows.
    pub(super) fn set_videos_sort(
        &mut self,
        tab: VideosTab,
        sort: VideoSort,
        cx: &mut Context<Self>,
    ) {
        self.update_config(
            |c| match tab {
                VideosTab::Films => c.interface.films_sort = sort,
                VideosTab::Tv => c.interface.shows_sort = sort,
            },
            cx,
        );
        self.videos_to_top();
        self.videos_inertia.stop();
    }

    pub(super) fn set_videos_layout(&mut self, layout: MusicLayout, cx: &mut Context<Self>) {
        self.update_config(|c| c.interface.videos_layout = layout, cx);
    }

    /// Open a show on the Videos page, at its first season.
    pub(super) fn open_show(&mut self, key: String, cx: &mut Context<Self>) {
        self.videos_tab = VideosTab::Tv;
        // At the top of its page.
        self.videos_show_scroll = gpui::ScrollHandle::new();
        self.videos_show_bar = Default::default();
        self.videos_inertia.stop();
        // Kept by what its files call it, which "Edit details…" doesn't
        // change: renamed, it's still the show open.
        self.videos_show = self
            .videos
            .shows
            .iter()
            .find(|s| s.key == key)
            .map(|s| s.override_key.clone());
        self.videos_season = None;
        cx.notify();
    }

    /// Open a show at `season` (else its first).
    pub(super) fn open_show_at(
        &mut self,
        key: String,
        season: Option<u32>,
        cx: &mut Context<Self>,
    ) {
        self.open_show(key, cx);
        self.videos_season = season;
    }

    pub(super) fn close_show(&mut self, cx: &mut Context<Self>) {
        self.videos_show = None;
        self.videos_inertia.stop();
        cx.notify();
    }

    pub(super) fn set_season(&mut self, number: u32, cx: &mut Context<Self>) {
        self.videos_season = Some(number);
        cx.notify();
    }

    /// Play a film or episode from the Videos page, from where it was
    /// left if it wasn't finished.
    pub(super) fn play_video_file(
        &mut self,
        path: PathBuf,
        resume: Option<PlaybackPosition>,
        cx: &mut Context<Self>,
    ) {
        self.open_recent_source(path, resume, cx);
    }

    pub(super) fn set_recent_layout(&mut self, layout: MusicLayout, cx: &mut Context<Self>) {
        self.update_config(|c| c.interface.recent_layout = layout, cx);
    }

    /// "Clear history" pressed (`true`), or its question cancelled.
    pub(super) fn ask_clear_recent(&mut self, asking: bool, cx: &mut Context<Self>) {
        self.recent_confirm = asking;
        cx.notify();
    }

    /// Forget the recent videos (and where the last one was left, for
    /// "Restart playback"), or the recent songs (their play counts stay).
    pub(super) fn clear_recent(&mut self, tab: RecentTab, cx: &mut Context<Self>) {
        match tab {
            RecentTab::Video => {
                self.recent.clear();
                if let Some(path) = &self.recent_path {
                    self.recent.save(path);
                }
                self.forget_frames(cx);
                if let Some(path) = &self.session_path {
                    Session::clear(path);
                }
            }
            RecentTab::Audio => {
                self.recent_songs.clear();
                self.save_recent_songs(cx);
            }
        }
        self.recent_confirm = false;
        cx.notify();
    }

    /// Open Settings at Privacy (from the Recent page, while saving's off).
    pub(super) fn open_privacy_settings(&mut self, cx: &mut Context<Self>) {
        self.open_settings(cx);
        self.settings = Some(SettingsPage::Privacy);
        cx.notify();
    }

    /// Play a video from the Recent page, where it was left if known.
    pub(super) fn open_recent_source(
        &mut self,
        source: PathBuf,
        resume: Option<PlaybackPosition>,
        cx: &mut Context<Self>,
    ) {
        let start = resume.map_or(StartMode::FirstPlay, StartMode::Resume);
        self.choose_video(source, start, cx);
    }

    /// Play a song from the Recent page (in place of the queue).
    pub(super) fn play_recent_song(&mut self, song: SavedSong, cx: &mut Context<Self>) {
        self.play_now(vec![SongChoice::from_saved(song)], cx);
    }

    /// Reopen a recent source where it was left.
    pub(super) fn open_recent(&mut self, item: &RecentItem, cx: &mut Context<Self>) {
        self.quick_menu = None;
        let start = item.resume.map_or(StartMode::FirstPlay, StartMode::Resume);
        self.choose_video(item.source.clone(), start, cx);
    }

    /// Up to five recent sources other than the one playing (none when
    /// Settings → Privacy → "Save recently played items" is off).
    fn recent_items(&self) -> Vec<RecentItem> {
        let privacy = &self.config.privacy;
        if !privacy.save_recent {
            return Vec::new();
        }
        self.recent
            .entries()
            .iter()
            .filter(|e| Some(&e.source) != self.source.as_ref())
            .filter(|e| !privacy.excludes(&e.source, e.name.as_deref()))
            .take(5)
            .map(|e| {
                let resume = e
                    .position
                    .filter(|_| privacy.remember_position)
                    .map(|p| p.to_position());
                RecentItem {
                    source: e.source.clone(),
                    name: e.display_name().into(),
                    detail: match resume {
                        Some(p) => t!(
                            "recent.stopped_at",
                            time = format_time(p.time),
                            title = p.title
                        )
                        .into_owned(),
                        None if !privacy.remember_position => screenshot::tilde(&e.source),
                        None => t!("recent.not_started").into_owned(),
                    }
                    .into(),
                    icon: SourceKind::of(&e.source).icon(),
                    resume,
                }
            })
            .collect()
    }

    /// Stop requested by the viewer: nothing to restart next time.
    pub(super) fn stop_by_user(&mut self, cx: &mut Context<Self>) {
        if self.source.is_none() && self.song.is_some() {
            self.stop_song(cx);
            return;
        }
        // Stopping the film stops what was to follow it.
        self.video_queue.clear();
        self.queues_changed(cx);
        if self.play_prompt.as_ref().is_some_and(|c| !c.is_song()) {
            self.play_prompt = None;
        }
        self.reset(cx);
        if let Some(path) = &self.session_path {
            Session::clear(path);
        }
    }

    pub(super) fn open_settings(&mut self, cx: &mut Context<Self>) {
        self.quick_menu = None;
        self.video_menu = None;
        self.settings.get_or_insert_default();
        self.keys.aacs.message = None;
        self.keys.bdplus.message = None;
        self.privacy.cleared = false;
        self.privacy.error = None;
        self.integrations.show_token = false;
        self.refresh_keys(cx);
        self.refresh_audio_devices(cx);
        // Files may have come and gone since: count again.
        self.count_video_types(cx);
        cx.notify();
    }

    /// Settings → Audio → "Add Folders…": choose one or more folders and
    /// add those not already listed.
    pub(super) fn choose_audio_folders(&mut self, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: true,
            prompt: Some(t!("settings.audio_folders_prompt").into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = paths.await else {
                return;
            };
            let _ = this.update(cx, |view, cx| {
                let folders = &mut view.config.audio.folders;
                let before = folders.len();
                for path in paths {
                    if path.is_dir() && !folders.contains(&path) {
                        folders.push(path);
                    }
                }
                if view.config.audio.folders.len() != before {
                    view.save_settings();
                    view.library.set_folders(view.config.audio.roots());
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(super) fn remove_audio_folder(&mut self, index: usize, cx: &mut Context<Self>) {
        if index < self.config.audio.folders.len() {
            self.config.audio.folders.remove(index);
            self.save_settings();
            self.library.set_folders(self.config.audio.roots());
        }
        cx.notify();
    }

    /// Count the video folders' files by type, off the UI thread.
    fn count_video_types(&mut self, cx: &mut Context<Self>) {
        self.video_types = None;
        let folders = self.config.video.roots();
        self._video_count = Some(cx.spawn(async move |this, cx| {
            let counts = cx
                .background_spawn(async move { crate::video_files::count_types(&folders) })
                .await;
            let _ = this.update(cx, |view, cx| {
                view.video_types = Some(counts);
                cx.notify();
            });
        }));
    }

    pub(super) fn choose_video_folders(&mut self, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: true,
            prompt: Some(t!("settings.video_folders_prompt").into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = paths.await else {
                return;
            };
            let _ = this.update(cx, |view, cx| {
                let folders = &mut view.config.video.folders;
                let before = folders.len();
                for path in paths {
                    if path.is_dir() && !folders.contains(&path) {
                        folders.push(path);
                    }
                }
                if view.config.video.folders.len() != before {
                    view.save_settings();
                    view.count_video_types(cx);
                    view.scan_videos(cx);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(super) fn remove_video_folder(&mut self, index: usize, cx: &mut Context<Self>) {
        if index < self.config.video.folders.len() {
            self.config.video.folders.remove(index);
            self.save_settings();
            self.count_video_types(cx);
            self.scan_videos(cx);
        }
        cx.notify();
    }

    /// Tick or untick a file type in "Show video types".
    pub(super) fn toggle_video_extension(&mut self, ext: &str, cx: &mut Context<Self>) {
        let hidden = &mut self.config.video.hidden_extensions;
        match hidden.iter().position(|e| e == ext) {
            Some(i) => {
                hidden.remove(i);
            }
            None => {
                hidden.push(ext.to_string());
                hidden.sort();
            }
        }
        self.save_settings();
        self.scan_videos(cx);
        cx.notify();
    }

    /// Tick or untick a file type in "Show audio types".
    pub(super) fn toggle_audio_extension(&mut self, ext: &str, cx: &mut Context<Self>) {
        let hidden = &mut self.config.audio.hidden_extensions;
        match hidden.iter().position(|e| e == ext) {
            Some(i) => {
                hidden.remove(i);
            }
            None => {
                hidden.push(ext.to_string());
                hidden.sort();
            }
        }
        self.save_settings();
        self.library
            .set_hidden_extensions(self.config.audio.hidden_extensions.clone());
        cx.notify();
    }

    /// Settings → Audio → "Download missing artwork".
    /// Settings → Library → "Download film and TV information": on, look
    /// up what isn't known yet.
    pub(super) fn set_download_video_info(&mut self, on: bool, cx: &mut Context<Self>) {
        self.update_config(|c| c.video.download_info = on, cx);
        if on {
            self.scan_videos(cx);
        }
    }

    pub(super) fn set_download_art(&mut self, on: bool, cx: &mut Context<Self>) {
        self.update_config(|c| c.audio.download_art = on, cx);
        self.library.set_online(on);
    }

    /// The library sent news: a new snapshot, what it's doing, or both.
    fn library_changed(
        &mut self,
        snapshot: Option<Arc<Snapshot>>,
        status: Option<LibraryStatus>,
        cx: &mut Context<Self>,
    ) {
        if let Some(snapshot) = snapshot {
            self.music = snapshot;
            self.credit_plays(cx);
        }
        if let Some(status) = status {
            self.library_status = status;
        }
        cx.notify();
    }

    /// Credit the songs played so far to everyone the library says they're
    /// by, so a compilation's plays count for its songs' artists (plays from
    /// before the library knew, or before Bloom kept track, included).
    fn credit_plays(&mut self, cx: &mut Context<Self>) {
        let credits: HashMap<String, Vec<String>> = self
            .music
            .albums
            .iter()
            .flat_map(|album| {
                album.track_list.iter().map(move |track| {
                    (
                        play_stats::song_key(&album.artist, &album.title, &track.title),
                        play_stats::credited(&album.artist, track.artist.as_deref(), &track.title),
                    )
                })
            })
            .collect();
        if self.play_stats.set_credits(&credits) {
            self.save_play_stats(cx);
        }
    }

    /// The Music tab's items in order: sorted again only when the view, its
    /// sort or the library has changed.
    fn music_order(&mut self) -> Arc<[usize]> {
        let music = &self.config.music;
        let sort = match music.view {
            MusicView::Albums => music.album_sort as u8,
            MusicView::Artists => music.artist_sort as u8,
            MusicView::Songs => music.song_sort as u8,
        };
        // Sorts by plays sort again as the counts change.
        let by_plays = match music.view {
            MusicView::Albums => music.album_sort == AlbumSort::MostPlayed,
            MusicView::Artists => music.artist_sort == ArtistSort::MostPlayed,
            MusicView::Songs => matches!(
                music.song_sort,
                SongSort::MostPlayed | SongSort::RecentlyPlayed
            ),
        };
        let key = (
            music.view,
            sort,
            Arc::as_ptr(&self.music) as usize,
            self.music_search.clone(),
            by_plays.then(|| self.play_stats.version()),
        );
        if let Some((k, order)) = &self.music_order {
            if *k == key {
                return order.clone();
            }
        }
        let search = music::Search::new(&self.music_search);
        let songs = (music.view == MusicView::Songs).then(|| self.music_songs());
        let music = &self.config.music;
        let order: Arc<[usize]> = match music.view {
            MusicView::Songs => {
                let songs = songs.unwrap_or_default();
                let snapshot = &self.music;
                music::song_order(snapshot, &songs, music.song_sort, &self.play_stats)
                    .into_iter()
                    .filter(|&i| {
                        let (a, t) = songs[i];
                        let album = &snapshot.albums[a];
                        music::song_matches(&search, album, &album.track_list[t])
                    })
                    .collect()
            }
            MusicView::Albums => {
                music::album_order(&self.music.albums, music.album_sort, &self.play_stats)
                    .into_iter()
                    .filter(|&i| search.matches(&self.music.albums[i].title))
                    .collect()
            }
            MusicView::Artists => {
                music::artist_order(&self.music.artists, music.artist_sort, &self.play_stats)
                    .into_iter()
                    .filter(|&i| search.matches(&self.music.artists[i].name))
                    .collect()
            }
        };
        self.music_order = Some((key, order.clone()));
        order
    }

    /// Every song in the library, worked out again when it changes.
    fn music_songs(&mut self) -> Arc<[music::SongRef]> {
        let at = Arc::as_ptr(&self.music) as usize;
        if let Some((of, songs)) = &self.music_songs
            && *of == at
        {
            return songs.clone();
        }
        let songs: Arc<[music::SongRef]> = music::all_songs(&self.music).into();
        self.music_songs = Some((at, songs.clone()));
        songs
    }

    /// The Songs view's "Play" and "Shuffle": play the songs it shows (all
    /// of them, or those the search finds), in order or shuffled, in place
    /// of what's queued.
    pub(super) fn play_shown_songs(&mut self, shuffle: bool, cx: &mut Context<Self>) {
        let (songs, order) = (self.music_songs(), self.music_order());
        let mut choices = self.song_choices(order.iter().map(|&i| songs[i]));
        if shuffle {
            fastrand::shuffle(&mut choices);
        }
        self.play_now(choices, cx);
    }

    /// `songs` of the library, to play.
    fn song_choices(&self, songs: impl Iterator<Item = music::SongRef>) -> Vec<SongChoice> {
        songs
            .map(|(a, t)| {
                let album = &self.music.albums[a];
                SongChoice {
                    track: album.track_list[t].clone(),
                    artist: album.artist.clone(),
                    album: album.title.clone(),
                    cover: album.cover.clone(),
                    album_key: Some(album.key.clone()),
                    from_album: false,
                }
            })
            .collect()
    }

    fn search_text(&mut self, which: SearchBox) -> &mut String {
        match which {
            SearchBox::Music => &mut self.music_search,
            SearchBox::Videos => &mut self.videos_search,
        }
    }

    /// The search changed: back to the top of what it finds.
    fn search_changed(&mut self, which: SearchBox) {
        match which {
            SearchBox::Music => self.music_nav.scroll_to_top(),
            SearchBox::Videos => self.videos_to_top(),
        }
    }

    /// A key press in a page's search field. Esc empties it (or, when it's
    /// empty, leaves it); Enter leaves it.
    pub(super) fn search_key(
        &mut self,
        which: SearchBox,
        ev: &gpui::KeyDownEvent,
        cx: &mut Context<Self>,
    ) {
        let before = self.search_text(which).clone();
        if ev.keystroke.key == "escape" {
            if before.is_empty() {
                self.refocus_player = true;
            } else {
                self.search_text(which).clear();
            }
        } else {
            let clipboard = || cx.read_from_clipboard().and_then(|c| c.text());
            match edit_query(self.search_text(which), ev, clipboard) {
                Some(true) => self.refocus_player = true,
                Some(false) => {}
                None => return,
            }
        }
        if *self.search_text(which) != before {
            self.search_changed(which);
        }
        cx.stop_propagation();
        cx.notify();
    }

    pub(super) fn focus_search(
        &mut self,
        which: SearchBox,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let focus = match which {
            SearchBox::Music => &self.music_search_focus,
            SearchBox::Videos => &self.videos_search_focus,
        };
        window.focus(focus, cx);
        cx.notify();
    }

    pub(super) fn clear_search(&mut self, which: SearchBox, cx: &mut Context<Self>) {
        self.search_text(which).clear();
        self.search_changed(which);
        cx.notify();
    }

    /// A scroll over the artist's page or the Music grid or list: with
    /// Settings → Controls → Mouse → "Inertial scrolling" on, a touchpad
    /// swipe carries on after the fingers lift.
    pub(super) fn music_scrolled(&mut self, ev: &ScrollEvent, cx: &mut Context<Self>) {
        if self.config.controls.inertial_scrolling && self.music_nav.scrolled(ev) {
            cx.notify();
        }
    }

    /// A scroll over the Videos page's films, shows or a show's page
    /// (inertial, as the setting says).
    pub(super) fn videos_scrolled(&mut self, ev: &ScrollEvent, cx: &mut Context<Self>) {
        if self.config.controls.inertial_scrolling && self.videos_inertia.scroll(ev, Instant::now())
        {
            cx.notify();
        }
    }

    /// A click on the Videos page stops a fling.
    /// Back to the top of the Videos page's grid or list.
    fn videos_to_top(&self) {
        self.videos_scroll
            .0
            .borrow()
            .base_handle
            .set_offset(gpui::Point::default());
    }

    pub(super) fn stop_videos_fling(&mut self) {
        self.videos_inertia.stop();
    }

    /// Settings → Controls → Mouse → "Inertial scrolling".
    pub(super) fn inertial_scrolling(&self) -> bool {
        self.config.controls.inertial_scrolling
    }

    /// A scroll over the queue panel's list (inertial, as the setting says).
    pub(super) fn queue_scrolled(&mut self, ev: &ScrollEvent, cx: &mut Context<Self>) {
        if self.config.controls.inertial_scrolling && self.queue_scroll.scrolled(ev) {
            cx.notify();
        }
    }

    /// A click on the queue's list stops a fling.
    pub(super) fn stop_queue_fling(&mut self) {
        self.queue_scroll.stop_fling();
    }

    /// A click on the artist's page or the grid or list stops a fling.
    pub(super) fn stop_music_fling(&mut self) {
        self.music_nav.stop_fling();
    }

    pub(super) fn set_music_view(&mut self, view: MusicView, cx: &mut Context<Self>) {
        self.music_nav.close(false);
        self.update_config(|c| c.music.view = view, cx);
    }

    /// Show an artist's page (their picture flies there).
    pub(super) fn open_artist(
        &mut self,
        key: String,
        picture: Option<PathBuf>,
        cx: &mut Context<Self>,
    ) {
        self.music_nav.open(key, picture, None, true);
        cx.notify();
    }

    /// Show an album: its artist's page, at the album's section.
    pub(super) fn open_album(&mut self, key: String, artist_key: String, cx: &mut Context<Self>) {
        let Some(artist) = self.music.artists.iter().find(|a| a.key == artist_key) else {
            tracing::debug!(
                album = key,
                artist = artist_key,
                "album's artist not in the library"
            );
            return;
        };
        let picture = artist.picture.clone();
        // No picture to fly: the grid or list shows albums, not artists.
        self.music_nav.open(artist_key, picture, Some(key), false);
        cx.notify();
    }

    /// The playing song's album in the library, and the album's artist.
    fn song_in_library(&self) -> Option<(&AlbumEntry, &ArtistEntry)> {
        let key = self.song.as_ref()?.album_key.as_ref()?;
        let album = self.music.albums.iter().find(|a| &a.key == key)?;
        let artist = self
            .music
            .artists
            .iter()
            .find(|a| a.key == album.artist_key)?;
        Some((album, artist))
    }

    /// Show the playing song's artist's page: at its album if `at_album`.
    pub(super) fn show_song_page(&mut self, at_album: bool, cx: &mut Context<Self>) {
        let Some((album, artist)) = self.song_in_library() else {
            return;
        };
        let (key, picture) = (artist.key.clone(), artist.picture.clone());
        let album = at_album.then(|| album.key.clone());
        // Their picture flies from the grid or list if that's showing.
        let from_grid = self.sidebar_item == SidebarItem::Music && self.music_nav.artist.is_none();
        self.close_popovers();
        self.sidebar_item = SidebarItem::Music;
        self.music_nav.close(false);
        self.music_nav.open(key, picture, album, from_grid);
        cx.notify();
    }

    /// Back from an artist's page to the grid or list. Returns whether one
    /// was open.
    pub(super) fn close_artist(&mut self, cx: &mut Context<Self>) -> bool {
        let open = self.music_nav.artist.is_some()
            && self.sidebar_item == SidebarItem::Music
            && self.source.is_none();
        if open {
            self.music_nav.close(true);
            cx.notify();
        }
        open
    }

    pub(super) fn set_playlists_tab(&mut self, kind: PlaylistKind, cx: &mut Context<Self>) {
        self.playlists_tab = kind;
        self.playlist_open = None;
        self.playlist_confirm_delete = false;
        cx.notify();
    }

    pub(super) fn open_playlist(&mut self, id: u64, cx: &mut Context<Self>) {
        self.playlist_open = Some(id);
        self.playlist_confirm_delete = false;
        cx.notify();
    }

    /// Back from a playlist to the list. Returns whether one was open.
    pub(super) fn close_playlist(&mut self, cx: &mut Context<Self>) -> bool {
        let open = self.playlist_open.is_some()
            && self.sidebar_item == SidebarItem::Playlists
            && self.source.is_none();
        if open {
            self.playlist_open = None;
            self.playlist_confirm_delete = false;
            cx.notify();
        }
        open
    }

    /// How many items the playlist open has.
    fn open_playlist_len(&self) -> usize {
        let Some(id) = self.playlist_open else {
            return 0;
        };
        match self.playlists_tab {
            PlaylistKind::Music => self
                .playlists
                .music
                .iter()
                .find(|p| p.id == id)
                .map_or(0, |p| p.items.len()),
            PlaylistKind::Videos => self
                .playlists
                .videos
                .iter()
                .find(|p| p.id == id)
                .map_or(0, |p| p.items.len()),
        }
    }

    /// Save the playlists (off the UI thread).
    fn playlists_changed(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self.playlists_path.clone() else {
            return;
        };
        self.playlists_changes += 1;
        let change = self.playlists_changes;
        let written = self.playlists_written.clone();
        let text = self.playlists.to_text();
        cx.background_executor()
            .spawn(async move {
                let mut last = written.lock().unwrap_or_else(|e| e.into_inner());
                if *last < change {
                    playlists::save_text(&path, &text);
                    *last = change;
                }
            })
            .detach();
    }

    /// Play playlist `id` (of the tab's kind) from item `index`, the rest
    /// of it after, as an album plays. Items whose files have gone are
    /// skipped.
    pub(super) fn play_playlist(&mut self, id: u64, index: usize, cx: &mut Context<Self>) {
        let choice = match self.playlists_tab {
            PlaylistKind::Music => {
                let Some(list) = self.playlists.music.iter().find(|p| p.id == id) else {
                    return;
                };
                let songs: Vec<SongChoice> = list
                    .items
                    .iter()
                    .skip(index)
                    .filter(|s| s.path.exists())
                    .enumerate()
                    .map(|(i, saved)| {
                        let mut song = SongChoice::from_saved(saved.clone());
                        // The rest, like the rest of an album: replaced
                        // when another album or playlist is chosen.
                        song.from_album = i > 0;
                        song
                    })
                    .collect();
                (!songs.is_empty()).then_some(PlayChoice::Songs(songs))
            }
            PlaylistKind::Videos => {
                let Some(list) = self.playlists.videos.iter().find(|p| p.id == id) else {
                    return;
                };
                let progress = self.video_progress();
                let videos: Vec<VideoChoice> = list
                    .items
                    .iter()
                    .skip(index)
                    .filter(|v| v.path.exists())
                    .enumerate()
                    .map(|(i, v)| VideoChoice {
                        path: v.path.clone(),
                        // The first from where it was left, as from the
                        // Videos page.
                        start: progress
                            .get(&v.path)
                            .and_then(|p| p.resume)
                            .filter(|_| i == 0)
                            .map_or(StartMode::FirstPlay, StartMode::Resume),
                        title: v.title.clone(),
                        from_playlist: i > 0,
                    })
                    .collect();
                (!videos.is_empty()).then_some(PlayChoice::Videos(videos))
            }
        };
        let Some(choice) = choice else {
            self.show_notice(t!("playlists.missing"), cx);
            return;
        };
        let playing = if choice.is_song() {
            self.song.is_some()
        } else {
            self.source.is_some()
        };
        if playing {
            self.choose_while_playing(choice, cx);
        } else {
            self.play_choice(choice, cx);
        }
    }

    /// "Play from here" on an item of the playlist open.
    pub(super) fn play_open_playlist(&mut self, index: usize, cx: &mut Context<Self>) {
        if let Some(id) = self.playlist_open {
            self.play_playlist(id, index, cx);
        }
    }

    /// "Add to playlist…": the playlists `items` could go in, at `at`.
    pub(super) fn open_playlist_picker(
        &mut self,
        items: NewItems,
        at: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        self.song_menu = None;
        self.video_item_menu = None;
        self.playlist_item_menu = None;
        self.video_menu = None;
        self.playlist_picker = Some(PlaylistPicker { at, items });
        cx.notify();
    }

    pub(super) fn close_playlist_picker(&mut self, cx: &mut Context<Self>) {
        self.playlist_picker = None;
        cx.notify();
    }

    /// A playlist chosen in the picker: what it was opened for goes in.
    pub(super) fn add_to_playlist(&mut self, id: u64, cx: &mut Context<Self>) {
        if let Some(picker) = self.playlist_picker.take() {
            self.put_in_playlist(picker.items, id, cx);
        }
    }

    /// Put `items` in playlist `id`, and say so.
    fn put_in_playlist(&mut self, items: NewItems, id: u64, cx: &mut Context<Self>) {
        let offered = items.len();
        let Some((added, name)) = items.add_to(&mut self.playlists, id) else {
            return;
        };
        let notice = match added {
            0 => t!("playlists.already_in", name = name),
            1 if offered == 1 => t!("playlists.added", name = name),
            n => t!("playlists.added_n", count = n, name = name),
        };
        self.show_notice(notice, cx);
        if added > 0 {
            self.playlists_changed(cx);
        }
        cx.notify();
    }

    /// "New playlist": name it, then put `items` in it (if any).
    pub(super) fn open_new_playlist(
        &mut self,
        kind: PlaylistKind,
        items: Option<NewItems>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        self.playlist_name = Some(NameDialog {
            naming: Naming::New { kind, items },
            input: String::new(),
            focus,
        });
        cx.notify();
    }

    pub(super) fn open_rename_playlist(
        &mut self,
        kind: PlaylistKind,
        id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(name) = self.playlists.name(kind, id) else {
            return;
        };
        let input = name.to_string();
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        self.playlist_name = Some(NameDialog {
            naming: Naming::Rename { kind, id },
            input,
            focus,
        });
        cx.notify();
    }

    pub(super) fn close_playlist_name(&mut self, cx: &mut Context<Self>) {
        self.playlist_name = None;
        self.refocus_player = true;
        cx.notify();
    }

    pub(super) fn playlist_name_key(&mut self, ev: &gpui::KeyDownEvent, cx: &mut Context<Self>) {
        let clipboard = || cx.read_from_clipboard().and_then(|c| c.text());
        let Some(dialog) = &mut self.playlist_name else {
            return;
        };
        match dialog.key(ev, clipboard) {
            Some(true) => self.submit_playlist_name(cx),
            Some(false) => {}
            None => return, // not ours (e.g. Esc closes the dialog)
        }
        cx.stop_propagation();
        cx.notify();
    }

    /// Create or rename the playlist, with the name typed.
    pub(super) fn submit_playlist_name(&mut self, cx: &mut Context<Self>) {
        let Some(name) = self.playlist_name.as_ref().and_then(NameDialog::name) else {
            return;
        };
        let Some(dialog) = self.playlist_name.take() else {
            return;
        };
        self.refocus_player = true;
        match dialog.naming {
            Naming::New { kind, items } => {
                let id = match kind {
                    PlaylistKind::Music => self.playlists.new_music(name),
                    PlaylistKind::Videos => self.playlists.new_videos(name),
                };
                self.playlists_changed(cx);
                match items {
                    Some(items) => self.put_in_playlist(items, id, cx),
                    // Made on the Playlists page: open it there.
                    None => {
                        self.playlists_tab = kind;
                        self.playlist_open = Some(id);
                    }
                }
            }
            Naming::Rename { kind, id } => {
                self.playlists.rename(kind, id, name);
                self.playlists_changed(cx);
            }
        }
        cx.notify();
    }

    /// "Delete" pressed (`true`), or its question cancelled.
    pub(super) fn ask_delete_playlist(&mut self, asking: bool, cx: &mut Context<Self>) {
        self.playlist_confirm_delete = asking;
        cx.notify();
    }

    pub(super) fn delete_playlist(&mut self, id: u64, cx: &mut Context<Self>) {
        self.playlists.delete(self.playlists_tab, id);
        self.playlist_open = None;
        self.playlist_confirm_delete = false;
        self.playlists_changed(cx);
        cx.notify();
    }

    /// An item in the playlist open was right-clicked: its menu, at `at`.
    pub(super) fn open_playlist_item_menu(
        &mut self,
        index: usize,
        at: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        self.playlist_item_menu = Some(PlaylistItemMenu { at, index });
        self.video_menu = None;
        self.quick_menu = None;
        cx.notify();
    }

    pub(super) fn close_playlist_item_menu(&mut self, cx: &mut Context<Self>) {
        self.playlist_item_menu = None;
        cx.notify();
    }

    pub(super) fn shift_playlist_item(&mut self, index: usize, by: isize, cx: &mut Context<Self>) {
        if let Some(id) = self.playlist_open {
            self.playlists.shift(self.playlists_tab, id, index, by);
            self.playlists_changed(cx);
            cx.notify();
        }
    }

    pub(super) fn remove_playlist_item(&mut self, index: usize, cx: &mut Context<Self>) {
        if let Some(id) = self.playlist_open {
            self.playlists.remove(self.playlists_tab, id, index);
            self.playlists_changed(cx);
            cx.notify();
        }
    }

    /// "Add to playlist…" on an item of the playlist open.
    pub(super) fn open_picker_for_playlist_item(
        &mut self,
        index: usize,
        at: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        let Some(id) = self.playlist_open else {
            return;
        };
        let items = match self.playlists_tab {
            PlaylistKind::Music => self
                .playlists
                .music
                .iter()
                .find(|p| p.id == id)
                .and_then(|p| p.items.get(index).cloned())
                .map(|s| NewItems::Songs(vec![s])),
            PlaylistKind::Videos => self
                .playlists
                .videos
                .iter()
                .find(|p| p.id == id)
                .and_then(|p| p.items.get(index).cloned())
                .map(|v| NewItems::Videos(vec![v])),
        };
        if let Some(items) = items {
            self.open_playlist_picker(items, at, cx);
        }
    }

    /// Go to a section from the breadcrumbs: leaving a film, as the
    /// sidebar does for Home and Music (keeping its place).
    fn go_to_section(&mut self, item: SidebarItem, cx: &mut Context<Self>) {
        let playing = self.source.is_some();
        if playing {
            self.save_session();
            self.reset(cx);
        }
        // From a film chosen there: back to the page as it was left (a
        // show still open).
        if playing && item == self.sidebar_item {
            cx.notify();
            return;
        }
        self.select_sidebar(item, cx);
    }

    /// Where you are, for the header.
    fn breadcrumbs(&self) -> Vec<Crumb> {
        let item = self.sidebar_item;
        if self.source.is_some() {
            return vec![
                Crumb::back(item.label(), move |view, cx| view.go_to_section(item, cx)),
                Crumb::plain(self.now_playing_title()),
            ];
        }
        if item == SidebarItem::Videos {
            let tab = match self.videos_tab {
                VideosTab::Films => t!("videos.films"),
                VideosTab::Tv => t!("videos.tv"),
            };
            return match self.shown_show() {
                Some(show) => vec![
                    Crumb::back(item.label(), |view, cx| view.close_show(cx)),
                    Crumb::back(tab, |view, cx| view.close_show(cx)),
                    Crumb::plain(show.name.clone()),
                ],
                None => vec![Crumb::plain(item.label()), Crumb::plain(tab)],
            };
        }
        if item == SidebarItem::Playlists {
            let tab = match self.playlists_tab {
                PlaylistKind::Music => t!("playlists.music"),
                PlaylistKind::Videos => t!("playlists.videos"),
            };
            let open = self
                .playlist_open
                .and_then(|id| self.playlists.name(self.playlists_tab, id));
            return match open {
                Some(name) => vec![
                    Crumb::back(item.label(), |view, cx| {
                        view.close_playlist(cx);
                    }),
                    Crumb::back(tab, |view, cx| {
                        view.close_playlist(cx);
                    }),
                    Crumb::plain(name.to_string()),
                ],
                None => vec![Crumb::plain(item.label()), Crumb::plain(tab)],
            };
        }
        if item != SidebarItem::Music {
            return vec![Crumb::plain(item.label())];
        }
        let view = match self.config.music.view {
            MusicView::Albums => t!("music.albums"),
            MusicView::Artists => t!("music.artists"),
            MusicView::Songs => t!("music.songs"),
        };
        let artist = self
            .music_nav
            .artist
            .as_ref()
            .and_then(|(key, _)| self.music.artists.iter().find(|a| &a.key == key));
        match artist {
            Some(artist) => vec![
                Crumb::back(item.label(), |view, cx| {
                    view.close_artist(cx);
                }),
                Crumb::back(view, |view, cx| {
                    view.close_artist(cx);
                }),
                Crumb::plain(artist.name.clone()),
            ],
            None => vec![Crumb::plain(item.label()), Crumb::plain(view)],
        }
    }

    pub(super) fn set_music_layout(&mut self, layout: MusicLayout, cx: &mut Context<Self>) {
        self.update_config(|c| c.music.layout = layout, cx);
    }

    pub(super) fn set_album_sort(&mut self, sort: AlbumSort, cx: &mut Context<Self>) {
        self.update_config(|c| c.music.album_sort = sort, cx);
    }

    pub(super) fn set_artist_sort(&mut self, sort: ArtistSort, cx: &mut Context<Self>) {
        self.update_config(|c| c.music.artist_sort = sort, cx);
    }

    pub(super) fn set_song_sort(&mut self, sort: SongSort, cx: &mut Context<Self>) {
        self.update_config(|c| c.music.song_sort = sort, cx);
    }

    /// Open Settings at the Library page (where the music folders are).
    pub(super) fn open_library_settings(&mut self, cx: &mut Context<Self>) {
        self.open_settings(cx);
        self.settings = Some(SettingsPage::Library);
        cx.notify();
    }

    /// Re-list output devices (off the UI thread: it asks PipeWire).
    fn refresh_audio_devices(&mut self, cx: &mut Context<Self>) {
        let task = cx
            .background_executor()
            .spawn(async { bloom_media::audio_devices() });
        cx.spawn(async move |this, cx| {
            let devices = task.await;
            let _ = this.update(cx, |view, cx| {
                view.audio_devices = devices;
                cx.notify();
            });
        })
        .detach();
    }

    /// Play through `device` (`None`: the system default), now and from
    /// now on.
    pub(super) fn set_audio_device(&mut self, device: Option<AudioDevice>, cx: &mut Context<Self>) {
        let id = device.as_ref().map(|d| d.id.clone());
        if self.config.audio.device != id {
            self.config.audio.device = id.clone();
            self.config.audio.device_name = device.map(|d| d.name);
            self.save_settings();
            if let Some(song) = &mut self.song {
                song.player.set_device(id.as_deref());
            }
            self.send_engine(Command::SetAudioDevice(id));
        }
        cx.notify();
    }

    /// Re-read what's imported (off the UI thread: key files can be
    /// several MB).
    fn refresh_keys(&mut self, cx: &mut Context<Self>) {
        let task = cx.background_executor().spawn(async {
            let aacs = keys::stored_path()
                .filter(|p| p.is_file())
                .and_then(|p| keys::inspect(&p).ok());
            let bdplus = bdplus::stored_path()
                .filter(|p| p.is_dir())
                .and_then(|p| bdplus::inspect(&p).ok());
            (aacs, bdplus)
        });
        cx.spawn(async move |this, cx| {
            let (aacs, bdplus) = task.await;
            let _ = this.update(cx, |view, cx| {
                view.keys.aacs.imported = aacs;
                view.keys.bdplus.imported = bdplus;
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn import_keys(&mut self, cx: &mut Context<Self>) {
        self.import_into(
            false,
            |view| &mut view.keys.aacs,
            |path| keys::import(&path),
            t!("keys.key_file_added").into(),
            cx,
        );
    }

    pub(super) fn import_bdplus(&mut self, cx: &mut Context<Self>) {
        self.import_into(
            true,
            |view| &mut view.keys.bdplus,
            |path| bdplus::import(&path),
            t!("keys.bdplus_added_notice").into(),
            cx,
        );
    }

    /// Pick a file (or folder), import it in the background and report the
    /// result in its Settings → Keys section.
    fn import_into<T: Send + 'static>(
        &mut self,
        folder: bool,
        section: fn(&mut Self) -> &mut KeySection<T>,
        import: fn(PathBuf) -> Result<T, String>,
        done: SharedString,
        cx: &mut Context<Self>,
    ) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: !folder,
            directories: folder,
            multiple: false,
            prompt: Some(t!("keys.import_prompt").into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = paths.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let Ok(task) = this.update(cx, |view, cx| {
                let s = section(view);
                s.busy = true;
                s.message = None;
                cx.notify();
                cx.background_executor().spawn(async move { import(path) })
            }) else {
                return;
            };
            let result = task.await;
            let _ = this.update(cx, |view, cx| {
                let s = section(view);
                s.busy = false;
                match result {
                    Ok(info) => {
                        s.message = Some((true, t!("keys.used_next_time", done = done).into()));
                        s.imported = Some(info);
                    }
                    Err(e) => s.message = Some((false, e.into())),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn remove_keys(&mut self, cx: &mut Context<Self>) {
        Self::report_removal(
            &mut self.keys.aacs,
            keys::remove(),
            t!("keys.key_file_removed"),
        );
        // Keys added in Bloom stay in the file.
        self.refresh_keys(cx);
        cx.notify();
    }

    pub(super) fn remove_bdplus(&mut self, cx: &mut Context<Self>) {
        Self::report_removal(
            &mut self.keys.bdplus,
            bdplus::remove(),
            t!("keys.bdplus_removed"),
        );
        cx.notify();
    }

    fn report_removal<T>(
        s: &mut KeySection<T>,
        result: Result<(), String>,
        done: Cow<'static, str>,
    ) {
        match result {
            Ok(()) => {
                s.imported = None;
                s.message = Some((true, done.into()));
            }
            Err(e) => s.message = Some((false, e.into())),
        }
    }

    /// Open the video's menu at `at`, if that's on the video (right-click).
    fn open_video_menu(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        if self.source.is_none() || self.frame.to_frame(at).is_none() {
            return;
        }
        self.video_menu = Some(at);
        self.video_sub = VideoSub::None;
        self.quick_menu = None;
        // Listed now, so they're ready by the time Titles is opened.
        if self.disc_titles.is_none() && !self.playing_file() {
            self.send(Command::ListTitles);
        }
        cx.notify();
    }

    /// Titles → a title: play it without menus (the Top Menu brings them
    /// back).
    pub(super) fn play_disc_title(&mut self, title: DiscTitle, cx: &mut Context<Self>) {
        self.send(Command::PlayDirect(title));
        // What the menus showed goes with them.
        self.nav.title = Some(title.number);
        self.nav.menu_active = false;
        self.nav.popup_available = false;
        self.nav.angle = None;
        for slot in &mut self.overlays {
            if let Some(old) = slot.take() {
                cx.drop_image(old.image, None);
            }
        }
        cx.notify();
    }

    /// Angle → an angle (0-based).
    pub(super) fn select_angle(&mut self, angle: u32, cx: &mut Context<Self>) {
        if self.refused(Uo::AngleChange, cx) {
            return;
        }
        self.send(Command::SelectAngle(angle));
        self.nav.angle = Some(angle);
        cx.notify();
    }

    /// Open (or close) the right-click menu's submenus.
    pub(super) fn set_video_sub(&mut self, sub: VideoSub, cx: &mut Context<Self>) {
        if self.video_sub != sub {
            self.video_sub = sub;
            cx.notify();
        }
    }

    /// The Video submenu, or one of its own, is open.
    pub(super) fn video_sub_open(&self) -> bool {
        self.video_sub.top() == VideoSub::Video
    }

    /// Which of the video menu's submenus is open.
    pub(super) fn video_sub(&self) -> VideoSub {
        self.video_sub
    }

    /// Video → Aspect Ratio.
    pub(super) fn set_aspect_ratio(&mut self, aspect: AspectRatio, cx: &mut Context<Self>) {
        self.aspect_ratio = aspect;
        // Bars are measured at the shape the picture's shown at.
        self.auto_crop = AutoCrop::default();
        self.remember_framing();
        cx.notify();
    }

    /// Video → Crop.
    pub(super) fn set_crop_mode(&mut self, crop: CropMode, cx: &mut Context<Self>) {
        self.crop_mode = crop;
        if crop == CropMode::Auto {
            self.auto_crop = AutoCrop::default();
        }
        self.remember_framing();
        cx.notify();
    }

    /// Keep Video → Aspect Ratio and Crop with the playing film in the
    /// history, for the next time it's played (forgotten when they're back
    /// to the defaults).
    fn remember_framing(&mut self) {
        let Some(source) = self.source.clone() else {
            return;
        };
        let defaults =
            self.aspect_ratio == AspectRatio::default() && self.crop_mode == CropMode::default();
        let framing = (!defaults).then(|| SavedFraming {
            aspect: self.aspect_ratio.id().to_string(),
            crop: self.crop_mode.id().to_string(),
        });
        self.recent.set_framing(&source, framing);
        self.save_session();
    }

    /// Put back the Aspect Ratio and Crop last chosen for `source`.
    fn restore_framing(&mut self, source: &Path) {
        let Some(saved) = self.recent.entry(source).and_then(|e| e.framing.clone()) else {
            return;
        };
        tracing::info!(?saved, "restoring aspect ratio and crop");
        self.aspect_ratio = AspectRatio::from_id(&saved.aspect).unwrap_or_default();
        self.crop_mode = CropMode::from_id(&saved.crop).unwrap_or_default();
    }

    pub(super) fn toggle_quick_menu(&mut self, cx: &mut Context<Self>) {
        self.quick_menu = match self.quick_menu {
            Some(_) => None,
            None => Some(QuickMenu::default()),
        };
        self.video_menu = None;
        cx.notify();
    }

    pub(super) fn close_quick_menu(&mut self, cx: &mut Context<Self>) {
        self.quick_menu = None;
        cx.notify();
    }

    /// Show or hide the quick menu's "Open Recent" submenu.
    pub(super) fn set_quick_recent(&mut self, open: bool, cx: &mut Context<Self>) {
        if let Some(menu) = &mut self.quick_menu {
            if menu.recent_open != open {
                menu.recent_open = open;
                cx.notify();
            }
        }
    }

    pub(super) fn close_video_menu(&mut self, cx: &mut Context<Self>) {
        self.video_menu = None;
        cx.notify();
    }

    pub(super) fn top_menu(&mut self, cx: &mut Context<Self>) {
        if self.refused(Uo::MenuCall, cx) {
            return;
        }
        self.send(Command::TopMenu);
        cx.notify();
    }

    /// Pick a section in the sidebar rail. From a film, any of them stops
    /// it (keeping the place, to carry on later).
    pub(super) fn select_sidebar(&mut self, item: SidebarItem, cx: &mut Context<Self>) {
        // Music again, from an artist's page: back to the grid or list.
        let back = item == SidebarItem::Music && self.sidebar_item == item;
        self.music_nav.close(back);
        if item == SidebarItem::Videos {
            // Videos again, from a show: back to the shows.
            if self.sidebar_item == item {
                self.videos_show = None;
            }
            self.scan_videos(cx);
        }
        if item == SidebarItem::Playlists && self.sidebar_item == item {
            // Playlists again, from a playlist: back to the list.
            self.playlist_open = None;
        }
        self.playlist_confirm_delete = false;
        // Back from a film opened there: the page as it was left.
        let returning = self.source.is_some() && item == self.sidebar_item;
        if item == SidebarItem::Recent && !returning {
            // Opened afresh: the tab with the latest item.
            self.recent_tab = None;
            self.recent_confirm = false;
        }
        self.sidebar_item = item;
        if self.source.is_some() {
            self.save_session();
            self.reset(cx);
        }
        cx.notify();
    }

    /// Leave fullscreen, if in it. Returns whether it was.
    fn leave_fullscreen(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let fullscreen = window.is_fullscreen();
        if fullscreen {
            self.toggle_fullscreen(window, cx);
        }
        fullscreen
    }

    /// Switch the film's controls between the full bar and the small
    /// floating ones (shown, so the change is seen).
    pub(super) fn toggle_compact_controls(&mut self, cx: &mut Context<Self>) {
        self.compact_controls = !self.compact_controls;
        self.media_menu = None;
        self.controls_activity(cx);
        cx.notify();
    }

    pub(super) fn toggle_fullscreen(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.toggle_fullscreen();
        cx.notify();
    }

    pub(super) fn open_about(&mut self, cx: &mut Context<Self>) {
        self.quick_menu = None;
        self.about_open = true;
        cx.notify();
    }

    pub(super) fn close_about(&mut self, cx: &mut Context<Self>) {
        self.about_open = false;
        cx.notify();
    }

    /// Settings → General → "Check for updates automatically".
    pub(super) fn check_for_updates_at_start(&mut self, cx: &mut Context<Self>) {
        if self.config.general.check_for_updates {
            self.check_for_update(false, cx);
        }
    }

    /// Look for a newer Bloom. `asked`: from Settings, rather than at
    /// startup, so the answer shows even over a film.
    pub(super) fn check_for_update(&mut self, asked: bool, cx: &mut Context<Self>) {
        if !self.install.checks()
            || matches!(
                self.update_state,
                UpdateState::Checking | UpdateState::Installing(..) | UpdateState::Installed(_)
            )
        {
            return;
        }
        tracing::info!(install = ?self.install, "looking for updates");
        self.update_state = UpdateState::Checking;
        cx.notify();
        let install = self.install.clone();
        let checking = cx
            .background_executor()
            .spawn(async move { crate::updates::check(&install) });
        cx.spawn(async move |this, cx| {
            let found = checking.await;
            let _ = this.update(cx, |view, cx| {
                view.update_state = match found {
                    Ok(Some(release)) => {
                        tracing::info!(version = %release.version, file = ?release.download.as_ref().map(|d| &d.name), "update available");
                        if asked || view.source.is_none() {
                            view.update_prompt = true;
                        } else {
                            // Not over what's playing: Settings has it.
                            view.show_notice(
                                t!("update.notice", version = release.version),
                                cx,
                            );
                        }
                        UpdateState::Available(release)
                    }
                    Ok(None) => UpdateState::UpToDate,
                    Err(e) => {
                        tracing::warn!(error = format!("{e:#}"), "couldn't check for updates");
                        UpdateState::Failed(None, format!("{e:#}"))
                    }
                };
                cx.notify();
            });
        })
        .detach();
    }

    /// Download and install the update found, on a thread of its own.
    pub(super) fn install_update(&mut self, cx: &mut Context<Self>) {
        let release = match &self.update_state {
            UpdateState::Available(r) | UpdateState::Failed(Some(r), _) => r.clone(),
            _ => return,
        };
        enum Progress {
            Downloaded(f32),
            Done(Result<(), String>),
        }
        self.update_state = UpdateState::Installing(release.clone(), 0.0);
        self.update_prompt = true;
        cx.notify();
        let (tx, rx) = async_channel::unbounded();
        let install = self.install.clone();
        let spawned = std::thread::Builder::new().name("update".into()).spawn({
            let release = release.clone();
            move || {
                let last = std::cell::Cell::new(u32::MAX);
                let result = crate::updates::install(&install, &release, |p| {
                    let percent = (p * 100.0) as u32;
                    if last.replace(percent) != percent {
                        let _ = tx.send_blocking(Progress::Downloaded(p));
                    }
                });
                if let Err(e) = &result {
                    tracing::warn!(error = format!("{e:#}"), "update failed");
                }
                let _ = tx.send_blocking(Progress::Done(result.map_err(|e| format!("{e:#}"))));
            }
        });
        if let Err(e) = spawned {
            self.update_state = UpdateState::Failed(Some(release), e.to_string());
            return;
        }
        cx.spawn(async move |this, cx| {
            while let Ok(progress) = rx.recv().await {
                let gone = this
                    .update(cx, |view, cx| {
                        match progress {
                            Progress::Downloaded(p) => {
                                if let UpdateState::Installing(_, at) = &mut view.update_state {
                                    *at = p;
                                }
                            }
                            Progress::Done(Ok(())) => {
                                view.update_state = UpdateState::Installed(release.clone());
                                view.update_prompt = true;
                            }
                            Progress::Done(Err(e)) => {
                                view.update_state = UpdateState::Failed(Some(release.clone()), e);
                                view.update_prompt = true;
                            }
                        }
                        cx.notify();
                    })
                    .is_err();
                if gone {
                    break;
                }
            }
        })
        .detach();
    }

    pub(super) fn show_update(&mut self, cx: &mut Context<Self>) {
        self.update_prompt = true;
        cx.notify();
    }

    /// Close the update dialog (an update carries on in the background).
    pub(super) fn dismiss_update(&mut self, cx: &mut Context<Self>) {
        self.update_prompt = false;
        cx.notify();
    }

    /// Quit, and start the updated Bloom once quit.
    pub(super) fn restart_for_update(&mut self, cx: &mut Context<Self>) {
        match crate::updates::restart(&self.install) {
            Ok(()) => cx.quit(),
            Err(e) => {
                tracing::warn!(error = %e, "couldn't restart");
                self.update_prompt = false;
                self.show_notice(t!("update.restart_failed"), cx);
            }
        }
    }

    /// A popover or dialog has the input.
    /// Hide the mouse pointer: playing a film (not a disc menu, which is
    /// clicked) with the controller idle and nothing else open.
    fn pointer_hidden(&self) -> bool {
        self.source.is_some()
            && self.controls.hidden()
            && !self.in_menu()
            && !self.overlay_open()
            && !self.pointer_at_top
            && !self.volume_drag
    }

    fn overlay_open(&self) -> bool {
        self.cd_folder_dialog
            || self.cd_menu.is_some()
            || self.os_search.is_some()
            || self.song_menu.is_some()
            || self.art_menu.is_some()
            || self.tag_editor.is_some()
            || self.video_item_menu.is_some()
            || self.details_editor.is_some()
            || self.shortcut_editor.is_some()
            || self.media_menu.is_some()
            || self.settings.is_some()
            || self.video_menu.is_some()
            || self.quick_menu.is_some()
            || self.about_open
            || self.reset_confirm
            || self.trash_confirm.is_some()
            || self.resume_prompt.is_some()
            || self.insert_prompt.is_some()
            || self.play_prompt.is_some()
            || (self.update_prompt && self.update_state.has_dialog())
            || self.drop_prompt.is_some()
            || self.queue_open
            || self.unlock.is_some()
            || self.disc_picker.is_some()
            || self.add_key.is_some()
            || self.playlist_picker.is_some()
            || self.playlist_item_menu.is_some()
            || self.playlist_name.is_some()
            || self.chapter_dialog.is_some()
    }

    /// Close the topmost popover/dialog; `false` if none was open.
    fn close_topmost(&mut self, cx: &mut Context<Self>) -> bool {
        if self.cd_folder_dialog {
            self.close_cd_folder_dialog(cx);
        } else if self.cd_menu.is_some() {
            self.close_cd_menu(cx);
        } else if self.shortcut_editor.is_some() {
            self.close_shortcut_editor(cx);
        } else if self.reset_confirm {
            self.cancel_reset_settings(cx);
        } else if self.trash_confirm.is_some() {
            self.cancel_trash_file(cx);
        } else if self.add_key.is_some() {
            self.close_add_key(cx);
        } else if self.playlist_name.is_some() {
            self.close_playlist_name(cx);
        } else if self.chapter_dialog.is_some() {
            self.close_chapter_dialog(cx);
        } else if self.playlist_picker.is_some() {
            self.close_playlist_picker(cx);
        } else if self.playlist_item_menu.is_some() {
            self.close_playlist_item_menu(cx);
        } else if self.os_search.is_some() {
            self.close_opensubtitles(cx);
        } else if self.tag_editor.is_some() {
            self.close_tag_editor(cx);
        } else if self.details_editor.is_some() {
            self.close_details_editor(cx);
        } else if self.video_item_menu.is_some() {
            self.close_video_item_menu(cx);
        } else if self.song_menu.is_some() {
            self.close_song_menu(cx);
        } else if self.art_menu.is_some() {
            self.close_art_menu(cx);
        } else if self.media_menu.is_some() {
            self.close_media_menu(cx);
        } else if self.open_select.is_some() {
            self.close_select(cx);
        } else if self.unlock.is_some() {
            self.answer_unlock(false, cx);
        } else if self.update_prompt && self.update_state.has_dialog() {
            self.dismiss_update(cx);
        } else if self.insert_prompt.is_some() {
            self.answer_insert(false, cx);
        } else if self.play_prompt.is_some() {
            self.answer_play_prompt(WhilePlaying::Ignore, cx);
        } else if self.queue_open {
            self.close_queue(cx);
        } else if self.disc_picker.is_some() {
            self.close_disc_picker(cx);
        } else if self.resume_prompt.is_some() {
            self.dismiss_resume(cx);
        } else if self.about_open {
            self.close_about(cx);
        } else if self.video_menu.is_some() {
            self.close_video_menu(cx);
        } else if self.quick_menu.is_some() {
            self.close_quick_menu(cx);
        } else if self.settings.is_some() {
            self.close_settings(cx);
        } else if !self.song_selected.is_empty() {
            self.clear_song_selection(cx);
        } else {
            return false;
        }
        true
    }

    /// Name of what's playing: the disc's name, else the source's file
    /// name.
    /// The window's title: Bloom's name, after what's playing with
    /// Settings → Interface → "Show filename in title" on.
    fn window_title(&self) -> String {
        if !self.config.interface.filename_in_title {
            return "Bloom".into();
        }
        let playing = if self.source.is_some() {
            Some(self.now_playing_title())
        } else {
            self.song.as_ref().map(|s| {
                let artist = s.track.artist.as_deref().unwrap_or(&s.artist);
                if artist.is_empty() {
                    s.track.title.clone()
                } else {
                    format!("{} \u{2013} {artist}", s.track.title)
                }
            })
        };
        match playing {
            Some(p) => format!("{p} \u{2014} Bloom"),
            None => "Bloom".into(),
        }
    }

    fn now_playing_title(&self) -> String {
        let Some(source) = &self.source else {
            return t!("error.nothing_playing").into_owned();
        };
        self.disc
            .as_ref()
            .and_then(|d| d.disc_name.clone().or_else(|| d.udf_volume_id.clone()))
            .or_else(|| source.file_name().map(|n| n.to_string_lossy().into_owned()))
            .unwrap_or_else(|| source.display().to_string())
    }

    pub(super) fn close_settings(&mut self, cx: &mut Context<Self>) {
        self.settings = None;
        self.open_select = None;
        // Out of the "Never remember" field, if it had focus.
        self.refocus_player = true;
        cx.notify();
    }

    /// Expand or collapse the current settings page's "Advanced Options".
    pub(super) fn toggle_advanced(&mut self, cx: &mut Context<Self>) {
        let Some(page) = self.settings else { return };
        if !self.advanced_open.remove(&page) {
            self.advanced_open.insert(page);
        }
        let generation = self
            .advanced_animation
            .map_or(1, |(_, g)| g.wrapping_add(1));
        self.advanced_animation = Some((page, generation));
        // Once it has played: settle (a closed panel's content goes away).
        self._advanced_timer = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(settings::ADVANCED_ANIMATION)
                .await;
            let _ = this.update(cx, |view, cx| {
                if view
                    .advanced_animation
                    .is_some_and(|(_, g)| g == generation)
                {
                    view.advanced_animation = None;
                    cx.notify();
                }
            });
        }));
        cx.notify();
    }

    /// The current settings page's "Advanced Options" state.
    fn advanced(&self, page: SettingsPage) -> settings::Advanced {
        settings::Advanced {
            open: self.advanced_open.contains(&page),
            animation: self
                .advanced_animation
                .filter(|(p, _)| *p == page)
                .map(|(_, g)| g),
        }
    }

    pub(super) fn ask_reset_settings(&mut self, cx: &mut Context<Self>) {
        self.open_select = None;
        self.reset_confirm = true;
        cx.notify();
    }

    pub(super) fn cancel_reset_settings(&mut self, cx: &mut Context<Self>) {
        self.reset_confirm = false;
        cx.notify();
    }

    /// Put every setting back to its default and apply it. Kept: what's
    /// only set by hand in config.toml (key file path, default source,
    /// OpenSubtitles API key); imported keys and history live elsewhere.
    pub(super) fn reset_settings(&mut self, cx: &mut Context<Self>) {
        self.reset_confirm = false;
        let old = std::mem::take(&mut self.config);
        self.config = old.reset();
        self.sync_scrobbler();
        self.apply_equaliser();
        // Apply what takes effect immediately; the rest is read when used.
        rust_i18n::set_locale(self.config.general.language.code());
        theme::apply(
            self.config.general.theme,
            self.appearance,
            self.desktop_prefs.high_contrast,
        );
        super::motion::apply(
            self.config.general.reduce_motion,
            self.desktop_prefs.reduce_motion,
            cx,
        );
        self.send_engine(Command::SetVolume(self.gain()));
        if self.config.audio.device != old.audio.device {
            self.send_engine(Command::SetAudioDevice(None));
        }
        self.save_settings();
        shortcuts::apply(&self.config.controls.shortcuts, cx);
        cx.refresh_windows();
        cx.notify();
    }

    pub(super) fn set_settings_page(&mut self, page: SettingsPage, cx: &mut Context<Self>) {
        self.settings = Some(page);
        cx.notify();
    }

    /// Where screenshots go: the chosen folder, else the default.
    pub(super) fn screenshot_dir(&self) -> Option<PathBuf> {
        self.config
            .video
            .screenshot_dir
            .clone()
            .or_else(screenshot::default_folder)
    }

    pub(super) fn choose_screenshot_dir(&mut self, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(t!("settings.choose_screenshot_folder").into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = paths.await else {
                return;
            };
            let Some(dir) = paths.into_iter().next() else {
                return;
            };
            let _ = this.update(cx, |view, cx| view.set_screenshot_dir(Some(dir), cx));
        })
        .detach();
    }

    /// `None` returns to the default folder.
    pub(super) fn set_screenshot_dir(&mut self, dir: Option<PathBuf>, cx: &mut Context<Self>) {
        // Choosing the default folder itself is the same as the default.
        let dir = dir.filter(|d| Some(d) != screenshot::default_folder().as_ref());
        if self.config.video.screenshot_dir != dir {
            self.config.video.screenshot_dir = dir;
            self.save_settings();
        }
        cx.notify();
    }

    /// Change an HDR setting: saved, and applied from the next frame.
    pub(super) fn update_hdr(
        &mut self,
        change: impl FnOnce(&mut crate::config::VideoConfig),
        cx: &mut Context<Self>,
    ) {
        change(&mut self.config.video);
        self.video_control.set_tone_mapping(self.config.video.hdr());
        self.save_settings();
        cx.notify();
    }

    /// Applies from the next seek or title change.
    pub(super) fn set_hardware_decoding(&mut self, on: bool, cx: &mut Context<Self>) {
        if self.config.video.hardware_decoding != on {
            self.config.video.hardware_decoding = on;
            self.video_control.set_hardware_decoding(on);
            self.save_settings();
        }
        cx.notify();
    }

    /// Applies from the next frame.
    pub(super) fn set_sd_upscaling(
        &mut self,
        value: crate::config::SdUpscaling,
        cx: &mut Context<Self>,
    ) {
        if self.config.video.sd_upscaling != value {
            self.config.video.sd_upscaling = value;
            self.video_control.set_upscaling(value.for_video());
            self.save_settings();
        }
        cx.notify();
    }

    pub(super) fn set_frame_blending(&mut self, on: bool, cx: &mut Context<Self>) {
        if self.config.video.frame_blending != on {
            self.config.video.frame_blending = on;
            self.save_settings();
        }
        cx.notify();
    }

    /// Settings → Audio → "Equaliser", on whatever's playing (and played
    /// next): every output takes it up at once.
    fn apply_equaliser(&self) {
        bloom_media::set_equaliser(self.config.audio.equaliser.gains());
    }

    /// Press on a settings slider: start dragging it, and jump to `pos`.
    pub(super) fn begin_slider_drag(
        &mut self,
        drag: settings::SliderDrag,
        pos: gpui::Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        self.slider_drag = Some(drag);
        self.drag_slider(pos, cx);
    }

    /// Pointer moved while dragging a settings slider.
    pub(super) fn drag_slider(&mut self, pos: gpui::Point<Pixels>, cx: &mut Context<Self>) {
        let Some(drag) = self.slider_drag else { return };
        let Some(b) = self.slider_bounds.borrow().get(drag.id).copied() else {
            return;
        };
        let (width, height) = (f32::from(b.size.width), f32::from(b.size.height));
        // Taller than wide: a slider standing up, its top the far end.
        let fraction = if height > width {
            1.0 - f32::from(pos.y - b.origin.y) / height.max(1.0)
        } else {
            f32::from(pos.x - b.origin.x) / width.max(1.0)
        };
        (drag.apply)(&mut self.config, fraction.clamp(0.0, 1.0));
        self.apply_equaliser();
        cx.notify();
    }

    /// A settings slider moved to `fraction` from the keyboard or a screen
    /// reader.
    pub(super) fn set_slider(
        &mut self,
        drag: settings::SliderDrag,
        fraction: f32,
        cx: &mut Context<Self>,
    ) {
        (drag.apply)(&mut self.config, fraction.clamp(0.0, 1.0));
        self.apply_equaliser();
        self.save_settings();
        cx.notify();
    }

    /// Release a settings slider; its value is saved once, here.
    pub(super) fn end_slider_drag(&mut self) {
        if self.slider_drag.take().is_some() {
            self.save_settings();
        }
    }

    /// Change a setting with no immediate effect: update, save, redraw.
    pub(super) fn update_config(
        &mut self,
        change: impl FnOnce(&mut Config),
        cx: &mut Context<Self>,
    ) {
        let before = toml::to_string(&self.config).ok();
        change(&mut self.config);
        if toml::to_string(&self.config).ok() != before {
            self.save_settings();
            self.sync_scrobbler();
            self.apply_equaliser();
        }
        cx.notify();
    }

    pub(super) fn set_check_for_updates(&mut self, on: bool, cx: &mut Context<Self>) {
        if self.config.general.check_for_updates != on {
            self.config.general.check_for_updates = on;
            self.save_settings();
        }
        cx.notify();
    }

    pub(super) fn set_theme(&mut self, value: Theme, cx: &mut Context<Self>) {
        if self.config.general.theme != value {
            self.config.general.theme = value;
            self.save_settings();
            self.apply_theme(cx);
        }
        cx.notify();
    }

    /// Switch to the palette for the theme setting (and, for "System", the
    /// desktop's appearance); redraws every window if it changed.
    fn apply_theme(&mut self, cx: &mut Context<Self>) {
        let contrast = self.desktop_prefs.high_contrast;
        if theme::apply(self.config.general.theme, self.appearance, contrast) {
            cx.refresh_windows();
        }
    }

    /// Tab (`forward`) or Shift+Tab: the next or previous control, keeping
    /// to the topmost dialog or popover if one's open.
    fn move_focus(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let scope = super::a11y::Scopes::top(cx);
        let start = window.focused(cx);
        // Round the window's controls until one's in the dialog (or it's
        // gone all the way round).
        for _ in 0..512 {
            if forward {
                window.focus_next(cx);
            } else {
                window.focus_prev(cx);
            }
            let now = window.focused(cx);
            let inside = scope
                .as_ref()
                .is_none_or(|s| s.contains_focused(window, cx));
            if inside || now.is_none() || now == start {
                break;
            }
        }
        self.keyboard_focus = window.focused(cx);
        cx.notify();
    }

    /// The desktop's high-contrast or reduce-motion setting changed.
    fn desktop_prefs_changed(
        &mut self,
        prefs: crate::desktop_prefs::DesktopPrefs,
        cx: &mut Context<Self>,
    ) {
        self.desktop_prefs = prefs;
        self.apply_theme(cx);
        super::motion::apply(self.config.general.reduce_motion, prefs.reduce_motion, cx);
    }

    pub(super) fn set_reduce_motion(&mut self, value: ReduceMotion, cx: &mut Context<Self>) {
        if self.config.general.reduce_motion != value {
            self.config.general.reduce_motion = value;
            self.save_settings();
            super::motion::apply(value, self.desktop_prefs.reduce_motion, cx);
        }
        cx.notify();
    }

    pub(super) fn set_text_size(&mut self, value: TextSize, cx: &mut Context<Self>) {
        if self.config.general.text_size != value {
            self.config.general.text_size = value;
            self.save_settings();
            // Every view in the window, the cached page included.
            cx.refresh_windows();
        }
        cx.notify();
    }

    pub(super) fn set_language(&mut self, value: Language, cx: &mut Context<Self>) {
        if self.config.general.language != value {
            self.config.general.language = value;
            rust_i18n::set_locale(value.code());
            self.save_settings();
            // All text is looked up while drawing: redraw every window
            // (picture-in-picture included) in the new language.
            cx.refresh_windows();
        }
        cx.notify();
    }

    pub(super) fn set_restart_playback(&mut self, value: RestartPlayback, cx: &mut Context<Self>) {
        if self.config.general.restart_playback != value {
            self.config.general.restart_playback = value;
            self.save_settings();
        }
        // Kept for next time, or not.
        self.queues_changed(cx);
        cx.notify();
    }

    /// Whether `source` may be kept in the history: it doesn't match a
    /// Settings → Privacy → "Never remember" pattern (by path, or by disc
    /// name once known).
    fn remembers(&self, source: &Path) -> bool {
        let name = self
            .disc
            .as_ref()
            .filter(|_| self.source.as_deref() == Some(source))
            .and_then(|d| d.disc_name.as_deref().or(d.udf_volume_id.as_deref()));
        !self.config.privacy.excludes(source, name)
    }

    /// The tracks chosen for `source` may be kept with its recent entry
    /// (Settings → Privacy: recent items saved, and it isn't one never to
    /// remember).
    fn remembers_choices(&self, source: &Path) -> bool {
        self.config.privacy.save_recent && self.remembers(source)
    }

    /// Drop `source` from the recent list and the "Restart playback"
    /// session.
    fn forget_history_of(&mut self, source: &Path) {
        self.recent.forget(|e| e.source == source);
        if let Some(frame) = self.played_frames.remove(source) {
            let _ = std::fs::remove_file(frame);
        }
        if let Some(path) = &self.recent_path {
            self.recent.save(path);
        }
        if let Some(path) = &self.session_path {
            Session::clear(path);
        }
    }

    /// Takes effect the next time a disc is opened.
    pub(super) fn set_skip_menus_bluray(&mut self, on: bool, cx: &mut Context<Self>) {
        self.update_config(|c| c.player.skip_menus_bluray = on, cx);
    }

    pub(super) fn set_skip_menus_uhd(&mut self, on: bool, cx: &mut Context<Self>) {
        self.update_config(|c| c.player.skip_menus_uhd = on, cx);
    }

    pub(super) fn set_skip_menus_dvd(&mut self, on: bool, cx: &mut Context<Self>) {
        self.update_config(|c| c.player.skip_menus_dvd = on, cx);
    }

    pub(super) fn set_save_recent(&mut self, on: bool, cx: &mut Context<Self>) {
        self.update_config(|c| c.privacy.save_recent = on, cx);
        self.queues_changed(cx);
    }

    pub(super) fn set_remember_position(&mut self, on: bool, cx: &mut Context<Self>) {
        self.update_config(|c| c.privacy.remember_position = on, cx);
        // Rewrite the session with (or without) the position now.
        self.save_session();
    }

    /// Settings → Subtitles → "Font" opened: "Default" (the interface's
    /// font), then every installed font.
    pub(super) fn open_subtitle_font(&mut self, cx: &mut Context<Self>) {
        let mut fonts: Vec<String> = cx
            .text_system()
            .all_font_names()
            .into_iter()
            // gpui's own aliases (".SystemUIFont"…).
            .filter(|f| !f.starts_with('.'))
            .collect();
        fonts.sort_by_key(|f| f.to_lowercase());
        fonts.dedup();
        let mut options = vec![SharedString::from(t!("settings.subtitles_font_default"))];
        options.extend(fonts.into_iter().map(SharedString::from));
        self.subtitle_font.set_options(options);
    }

    /// A font picked for subtitles (option 0: the default).
    pub(super) fn pick_subtitle_font(&mut self, index: usize, cx: &mut Context<Self>) {
        let font = (index > 0)
            .then(|| {
                self.subtitle_font
                    .options()
                    .get(index)
                    .map(ToString::to_string)
            })
            .flatten();
        self.update_config(|c| c.subtitles.font = font, cx);
    }

    /// A key press in the "Never remember" field.
    pub(super) fn exclusion_key(&mut self, ev: &gpui::KeyDownEvent, cx: &mut Context<Self>) {
        let clipboard = || cx.read_from_clipboard().and_then(|c| c.text());
        match edit_query(&mut self.privacy.text, ev, clipboard) {
            Some(true) => self.add_exclusion(cx),
            Some(false) => self.privacy.error = None,
            None => return, // not ours (e.g. Esc closes settings)
        }
        cx.stop_propagation();
        cx.notify();
    }

    /// A key press in the ListenBrainz "User token" field. Saved as typed
    /// (pasted, usually); surrounding spaces are dropped.
    pub(super) fn token_key(&mut self, ev: &gpui::KeyDownEvent, cx: &mut Context<Self>) {
        let clipboard = || cx.read_from_clipboard().and_then(|c| c.text());
        let lb = &mut self.config.integrations.listenbrainz;
        let mut token = lb.token.clone().unwrap_or_default();
        if edit_query(&mut token, ev, clipboard).is_none() {
            return; // not ours (e.g. Esc closes settings)
        }
        let token = Some(token.trim().to_string()).filter(|t| !t.is_empty());
        if token != lb.token {
            lb.token = token;
            self.save_settings();
            self.sync_scrobbler();
        }
        cx.stop_propagation();
        cx.notify();
    }

    /// Settings → Integrations → Libre.fm → "Connect": ask Libre.fm for a
    /// token, open the page where the user allows Bloom, then wait for them
    /// to do so (asking every few seconds, for a while).
    pub(super) fn connect_librefm(&mut self, cx: &mut Context<Self>) {
        self.integrations.librefm = LibreFmLink::Starting;
        cx.notify();
        let executor = cx.background_executor().clone();
        self._librefm_link = Some(cx.spawn(async move |this, cx| {
            let begun = executor.spawn(async { scrobble::librefm::begin() }).await;
            let (token, url) = match begun {
                Ok(b) => b,
                Err(e) => {
                    tracing::warn!(error = %e, "can't connect to Libre.fm");
                    let _ = this.update(cx, |view, cx| {
                        view.integrations.librefm =
                            LibreFmLink::Failed(t!("settings.librefm.failed", error = e).into());
                        cx.notify();
                    });
                    return;
                }
            };
            let opened = this.update(cx, |view, cx| {
                cx.open_url(&url);
                view.integrations.librefm = LibreFmLink::Waiting { url };
                cx.notify();
            });
            if opened.is_err() {
                return;
            }
            let mut tries = 0;
            let outcome = loop {
                executor.timer(LIBREFM_ASK_EVERY).await;
                tries += 1;
                let token = token.clone();
                match executor
                    .spawn(async move { scrobble::librefm::session(&token) })
                    .await
                {
                    Ok(scrobble::librefm::Session::Ready { user, key }) => break Ok((user, key)),
                    Ok(scrobble::librefm::Session::Waiting) if tries < LIBREFM_ASKS => {}
                    Ok(scrobble::librefm::Session::Waiting) => {
                        break Err(t!("settings.librefm.timed_out").into_owned());
                    }
                    Err(e) => break Err(t!("settings.librefm.failed", error = e).into_owned()),
                }
            };
            let _ = this.update(cx, |view, cx| {
                match outcome {
                    Ok((user, key)) => {
                        view.integrations.librefm = LibreFmLink::Idle;
                        view.update_config(
                            |c| {
                                let lfm = &mut c.integrations.librefm;
                                lfm.username = Some(user);
                                lfm.session = Some(key);
                                lfm.scrobble = true;
                            },
                            cx,
                        );
                    }
                    Err(e) => {
                        tracing::warn!(error = %e, "Libre.fm not connected");
                        view.integrations.librefm = LibreFmLink::Failed(e.into());
                    }
                }
                view._librefm_link = None;
                cx.notify();
            });
        }));
    }

    /// Stop waiting for the user to allow Bloom on Libre.fm.
    pub(super) fn cancel_librefm(&mut self, cx: &mut Context<Self>) {
        self._librefm_link = None;
        self.integrations.librefm = LibreFmLink::Idle;
        cx.notify();
    }

    /// Settings → Integrations → Libre.fm → "Disconnect": forget the
    /// account (Bloom's access is taken away on Libre.fm's site).
    pub(super) fn disconnect_librefm(&mut self, cx: &mut Context<Self>) {
        self.cancel_librefm(cx);
        self.update_config(|c| c.integrations.librefm = Default::default(), cx);
    }

    pub(super) fn toggle_token_visible(&mut self, cx: &mut Context<Self>) {
        self.integrations.show_token = !self.integrations.show_token;
        cx.notify();
    }

    pub(super) fn open_shortcut_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_select = None;
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        self.shortcut_editor = Some(ShortcutEditor {
            focus,
            recording: None,
            message: None,
        });
        cx.notify();
    }

    pub(super) fn close_shortcut_editor(&mut self, cx: &mut Context<Self>) {
        if self.shortcut_editor.take().is_some() {
            // Recording had switched the shortcuts off.
            shortcuts::apply(&self.config.controls.shortcuts, cx);
            self.refocus_player = true;
            cx.notify();
        }
    }

    /// Click on a shortcut's keys: wait for new ones (or stop waiting).
    pub(super) fn toggle_shortcut_recording(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(editor) = &mut self.shortcut_editor else {
            return;
        };
        if editor.recording == Some(index) {
            self.stop_shortcut_recording(cx);
            return;
        }
        editor.recording = Some(index);
        editor.message = None;
        window.focus(&editor.focus, cx);
        // Every key, even Escape or a global shortcut, goes to the editor.
        shortcuts::suspend(cx);
        cx.notify();
    }

    pub(super) fn stop_shortcut_recording(&mut self, cx: &mut Context<Self>) {
        if let Some(editor) = &mut self.shortcut_editor {
            editor.recording = None;
        }
        shortcuts::apply(&self.config.controls.shortcuts, cx);
        cx.notify();
    }

    /// A key pressed in the shortcut editor: the new shortcut, if waiting
    /// for one.
    pub(super) fn shortcut_key(&mut self, ev: &gpui::KeyDownEvent, cx: &mut Context<Self>) {
        let Some(index) = self.shortcut_editor.as_ref().and_then(|e| e.recording) else {
            return;
        };
        let Some(keys) = shortcuts::from_keystroke(&ev.keystroke) else {
            return; // a modifier on its own: wait for the rest
        };
        cx.stop_propagation();
        self.set_shortcut(index, keys, cx);
    }

    /// Give the shortcut at `index` no keys.
    pub(super) fn clear_shortcut(&mut self, index: usize, cx: &mut Context<Self>) {
        self.set_shortcut(index, String::new(), cx);
    }

    /// Put the shortcut at `index` back to its default keys.
    pub(super) fn reset_shortcut(&mut self, index: usize, cx: &mut Context<Self>) {
        self.set_shortcut(index, shortcuts::SHORTCUTS[index].default.to_string(), cx);
    }

    /// Give the shortcut at `index` new `keys` (`""`: none), taking them
    /// from any other action that had them; then apply and save.
    fn set_shortcut(&mut self, index: usize, keys: String, cx: &mut Context<Self>) {
        let changed = &mut self.config.controls.shortcuts;
        let target = &shortcuts::SHORTCUTS[index];
        let taken_from: Vec<usize> = shortcuts::SHORTCUTS
            .iter()
            .enumerate()
            .filter(|&(i, s)| i != index && !keys.is_empty() && s.keys(changed) == keys)
            .map(|(i, _)| i)
            .collect();
        let mut assign = |i: usize, keys: &str| {
            let s = &shortcuts::SHORTCUTS[i];
            if keys == s.default {
                changed.remove(s.id);
            } else {
                changed.insert(s.id.to_string(), keys.to_string());
            }
        };
        for &i in &taken_from {
            assign(i, "");
        }
        assign(index, &keys);
        let message = taken_from.first().map(|&i| {
            SharedString::from(t!(
                "shortcuts.taken",
                from = shortcuts::SHORTCUTS[i].label(),
                to = target.label()
            ))
        });
        if let Some(editor) = &mut self.shortcut_editor {
            editor.recording = None;
            editor.message = message;
        }
        shortcuts::apply(&self.config.controls.shortcuts, cx);
        self.save_settings();
        cx.notify();
    }

    /// Settings → Controls → "Reset all shortcuts".
    pub(super) fn reset_all_shortcuts(&mut self, cx: &mut Context<Self>) {
        self.config.controls.shortcuts.clear();
        shortcuts::apply(&self.config.controls.shortcuts, cx);
        self.save_settings();
        cx.notify();
    }

    /// Click on a skip length field: edit it (the first key typed replaces
    /// the value).
    pub(super) fn focus_skip_field(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.skip_fields.focus[index], cx);
        self.start_skip_edit(index);
        cx.notify();
    }

    fn start_skip_edit(&mut self, index: usize) {
        if self
            .skip_fields
            .editing
            .as_ref()
            .is_some_and(|e| e.index == index)
        {
            return;
        }
        let secs = SkipLength::ALL[index].secs(&self.config.controls);
        self.skip_fields.editing = Some(SkipEdit {
            index,
            text: secs.to_string(),
            replace: true,
        });
    }

    /// A key pressed in a skip length field: digits, Backspace, and Up /
    /// Down to step. Each valid value is saved as typed.
    pub(super) fn skip_field_key(
        &mut self,
        index: usize,
        ev: &gpui::KeyDownEvent,
        cx: &mut Context<Self>,
    ) {
        let k = &ev.keystroke;
        if k.modifiers.control || k.modifiers.alt || k.modifiers.platform {
            return;
        }
        match k.key.as_str() {
            "up" => {
                cx.stop_propagation();
                return self.step_skip(index, 1, cx);
            }
            "down" => {
                cx.stop_propagation();
                return self.step_skip(index, -1, cx);
            }
            _ => {}
        }
        self.start_skip_edit(index);
        let Some(edit) = &mut self.skip_fields.editing else {
            return;
        };
        match k.key.as_str() {
            "backspace" => {
                if std::mem::take(&mut edit.replace) {
                    edit.text.clear();
                } else {
                    edit.text.pop();
                }
            }
            "enter" => edit.replace = true,
            key if key.len() == 1 && key.as_bytes()[0].is_ascii_digit() => {
                if std::mem::take(&mut edit.replace) {
                    edit.text.clear();
                }
                if edit.text.len() < 4 {
                    edit.text.push_str(key);
                }
            }
            _ => return, // not ours (e.g. Esc closes settings)
        }
        cx.stop_propagation();
        if let Ok(secs) = edit.text.parse::<u32>()
            && SKIP_SECS.contains(&secs)
        {
            self.set_skip_secs(index, secs);
        }
        cx.notify();
    }

    /// The up / down arrows of a skip length field.
    pub(super) fn step_skip(&mut self, index: usize, delta: i64, cx: &mut Context<Self>) {
        let length = SkipLength::ALL[index];
        let secs = i64::from(length.secs(&self.config.controls)) + delta;
        let secs = secs.clamp(i64::from(*SKIP_SECS.start()), i64::from(*SKIP_SECS.end())) as u32;
        self.set_skip_secs(index, secs);
        if let Some(edit) = &mut self.skip_fields.editing
            && edit.index == index
        {
            edit.text = secs.to_string();
            edit.replace = true;
        }
        cx.notify();
    }

    fn set_skip_secs(&mut self, index: usize, secs: u32) {
        let field = SkipLength::ALL[index].field(&mut self.config.controls);
        if *field != secs {
            *field = secs;
            self.save_settings();
        }
    }

    pub(super) fn set_exclusion_regex(&mut self, regex: bool, cx: &mut Context<Self>) {
        self.privacy.regex = regex;
        self.privacy.error = None;
        cx.notify();
    }

    /// Add the "Never remember" field's pattern, and forget what it matches.
    pub(super) fn add_exclusion(&mut self, cx: &mut Context<Self>) {
        let text = self.privacy.text.trim();
        if text.is_empty() {
            return;
        }
        match HistoryExclusion::new(text, self.privacy.regex) {
            Ok(pattern) => {
                if !self.config.privacy.never_remember.contains(&pattern) {
                    self.config.privacy.never_remember.push(pattern);
                    self.save_settings();
                }
                self.privacy.text.clear();
                self.privacy.error = None;
                self.apply_exclusions();
            }
            Err(e) => {
                tracing::debug!(error = %e, "invalid history pattern");
                self.privacy.error = Some(t!("settings.never_remember_bad_regex").into());
            }
        }
        cx.notify();
    }

    pub(super) fn remove_exclusion(&mut self, index: usize, cx: &mut Context<Self>) {
        let patterns = &mut self.config.privacy.never_remember;
        if index < patterns.len() {
            patterns.remove(index);
            self.save_settings();
        }
        cx.notify();
    }

    /// Forget recent items (and the session) matching a "Never remember"
    /// pattern.
    fn apply_exclusions(&mut self) {
        let privacy = &self.config.privacy;
        self.recent
            .forget(|e| privacy.excludes(&e.source, e.name.as_deref()));
        self.recent_songs
            .forget(|s| privacy.excludes(&s.song.path, Some(&s.song.title)));
        if let Some(path) = &self.recent_path {
            self.recent.save(path);
        }
        if let Some(path) = &self.recent_songs_path {
            self.recent_songs.save(path);
        }
        if let Some(path) = &self.session_path {
            let playing_excluded = self.source.as_ref().is_some_and(|s| !self.remembers(s));
            let saved_excluded =
                Session::load(path).is_some_and(|s| privacy.excludes(&s.source, None));
            if playing_excluded || saved_excluded {
                Session::clear(path);
            }
        }
    }

    /// Settings → Privacy → "Clear history now": the recent list (with its
    /// remembered positions and track choices), the "Restart playback"
    /// session, disc regions, song play counts and downloaded subtitles.
    pub(super) fn clear_history(&mut self, cx: &mut Context<Self>) {
        self.recent.clear();
        self.forget_frames(cx);
        self.disc_regions.clear();
        if let Some(path) = &self.disc_regions_path {
            self.disc_regions.save(path);
        }
        self.play_stats.clear();
        self.save_play_stats(cx);
        self.recent_songs.clear();
        self.save_recent_songs(cx);
        if let Some(path) = &self.recent_path {
            self.recent.save(path);
        }
        if let Some(path) = &self.session_path {
            Session::clear(path);
        }
        if let Some(path) = &self.queues_path {
            queues::clear(path);
            self.queues_saved.clear();
        }
        crate::subtitles::clear_cache();
        self.privacy.cleared = true;
        cx.notify();
    }

    pub(super) fn toggle_select(&mut self, id: &'static str, cx: &mut Context<Self>) {
        if self.open_select == Some(id) {
            self.open_select = None;
        } else if self
            .select_closed
            .is_some_and(|(closed, at)| closed == id && at.elapsed() < Duration::from_millis(250))
        {
            // This click on the select's button already closed it via the
            // outside-click handler (which runs on mouse down): keep it closed.
        } else {
            self.open_select = Some(id);
        }
        cx.notify();
    }

    pub(super) fn close_select(&mut self, cx: &mut Context<Self>) {
        if let Some(id) = self.open_select.take() {
            self.select_closed = Some((id, Instant::now()));
            cx.notify();
        }
    }

    /// "Restart playback: Ask": offer to continue `session`.
    pub fn ask_resume(&mut self, session: Session, cx: &mut Context<Self>) {
        self.resume_prompt = Some(session);
        cx.notify();
    }

    pub(super) fn answer_resume(&mut self, resume: bool, cx: &mut Context<Self>) {
        let Some(session) = self.resume_prompt.take() else {
            return;
        };
        let start = match session.resume_at() {
            Some(p) if resume => StartMode::Resume(p),
            _ => StartMode::FirstPlay,
        };
        self.open(session.source, start, cx);
    }

    /// The drives holding audio CDs now: read those put in (and look them
    /// up), and forget those taken out.
    fn audio_cds_changed(&mut self, devices: &[PathBuf], cx: &mut Context<Self>) {
        let gone: Vec<PathBuf> = self
            .audio_cds
            .iter()
            .map(|c| c.device.clone())
            .filter(|d| !devices.contains(d))
            .collect();
        if !gone.is_empty() {
            self.audio_cds.retain(|c| devices.contains(&c.device));
            for device in &gone {
                self.cd_removed(device, cx);
            }
            cx.notify();
        }
        self.cds_reading.retain(|d| devices.contains(d));
        // A disc already in when Bloom starts isn't put in front of you.
        let inserted = std::mem::replace(&mut self.cds_looked, true);
        for device in devices {
            if !self.audio_cds.iter().any(|c| &c.device == device)
                && self.cds_reading.insert(device.clone())
            {
                self.read_cd(device.clone(), inserted, cx);
            }
        }
    }

    /// Read the CD in `device`, then ask MusicBrainz about it, then fetch
    /// its cover (each in the background, shown as it comes).
    /// `show`: go to its page once it's read (it was just put in), unless
    /// a film's playing.
    fn read_cd(&mut self, device: PathBuf, show: bool, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let reading = device.clone();
            let read = cx
                .background_spawn(async move {
                    AudioCd::read(&reading).map(|cd| {
                        let waveforms = crate::cd_waveforms::load(&cd.disc_id);
                        (cd, waveforms)
                    })
                })
                .await;
            let (cd, waveforms) = match read {
                Ok(read) => read,
                Err(e) => {
                    // Not tried again until it's taken out and put back.
                    tracing::warn!(device = %device.display(), error = %e, "can't read the CD");
                    return;
                }
            };
            let _ = this.update(cx, |view, cx| {
                // Taken out while it was read.
                if !view.cds_reading.remove(&device) {
                    return;
                }
                tracing::info!(device = %device.display(), disc = %cd.disc_id, tracks = cd.tracks.len(), "audio CD");
                let disc_id = cd.disc_id.clone();
                view.cd_waveforms.insert(disc_id.clone(), waveforms);
                view.cd_measure_failed.remove(&disc_id);
                view.audio_cds.push(cd);
                view.look_up_cd(disc_id.clone(), cx);
                view.sync_cd_waveforms(cx);
                if show && view.source.is_none() {
                    view.select_sidebar(SidebarItem::AudioCd, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Ask MusicBrainz about the CD with `disc_id` (asking again, a few
    /// times, while it's busy or can't be reached), then fetch its cover.
    fn look_up_cd(&mut self, disc_id: String, cx: &mut Context<Self>) {
        let Some(cd) = self.audio_cds.iter_mut().find(|c| c.disc_id == disc_id) else {
            return;
        };
        cd.looking_up = true;
        cd.lookup_failed = false;
        let toc = cd.toc.clone();
        cx.spawn(async move |this, cx| {
            let mut result = Err(audio_cd::LookupError::Failed(String::new()));
            for attempt in 0..CD_LOOKUP_TRIES {
                let (id, toc) = (disc_id.clone(), toc.clone());
                result = cx
                    .background_spawn(async move { audio_cd::look_up(&id, &toc) })
                    .await;
                let wait = match &result {
                    Ok(_) => break,
                    // A little longer each time.
                    Err(audio_cd::LookupError::Busy(after)) => {
                        *after + Duration::from_secs(attempt.into())
                    }
                    Err(audio_cd::LookupError::Failed(_)) => Duration::from_secs(2 << attempt),
                };
                if let Err(e) = &result {
                    tracing::debug!(error = %e, attempt, "CD lookup: asking again");
                }
                if attempt + 1 < CD_LOOKUP_TRIES {
                    cx.background_executor().timer(wait).await;
                }
            }
            let mut failed = result.is_err();
            let mut release = result
                .inspect_err(|e| tracing::warn!(error = %e, "can't look the CD up"))
                .ok()
                .flatten();
            // MusicBrainz doesn't know it, or can't be reached: GnuDB.
            if release.is_none() {
                let (id, toc) = (disc_id.clone(), toc.clone());
                match cx
                    .background_spawn(async move { audio_cd::look_up_gnudb(&id, &toc) })
                    .await
                {
                    Ok(found) => {
                        if found.is_some() {
                            tracing::info!("CD found on GnuDB");
                            failed = false;
                        }
                        release = found;
                    }
                    Err(e) => {
                        tracing::warn!(error = %e, "can't look the CD up on GnuDB");
                        failed = true;
                    }
                }
            }
            let for_cover = release.clone();
            let _ = this.update(cx, |view, cx| {
                if let Some(cd) = view.audio_cds.iter_mut().find(|c| c.disc_id == disc_id) {
                    cd.release = release;
                    cd.looking_up = false;
                    cd.lookup_failed = failed;
                    cx.notify();
                }
            });
            let Some(release) = for_cover else { return };
            let id = disc_id.clone();
            let theaudiodb = this
                .update(cx, |view, _| view.config.audio.download_art)
                .unwrap_or(false);
            let cover = cx
                .background_spawn(async move { audio_cd::cover(&id, &release, theaudiodb) })
                .await;
            let _ = this.update(cx, |view, cx| {
                if let Some(cd) = view.audio_cds.iter_mut().find(|c| c.disc_id == disc_id) {
                    cd.cover = cover;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// The Audio CD page's "Try again", after MusicBrainz couldn't be
    /// asked.
    pub(super) fn retry_cd_lookup(&mut self, cx: &mut Context<Self>) {
        if let Some(disc_id) = self.audio_cds.first().map(|c| c.disc_id.clone()) {
            self.look_up_cd(disc_id, cx);
            cx.notify();
        }
    }

    /// The CD in `device` was taken out: stop playing it, and leave its
    /// page.
    /// Something else wants the CD drive (or has finished with it): a
    /// song from the disc playing or being opened, or an import.
    fn cd_drive_busy(&self, device: &Path) -> bool {
        let from_drive =
            |path: &Path| bloom_media::cd::parse_track_path(path).is_some_and(|(d, _)| d == device);
        self.cd_import.as_ref().is_some_and(|i| i.device == device)
            || self.cd_song_opening.as_deref() == Some(device)
            || self
                .song
                .as_ref()
                .is_some_and(|s| !s.player.finished() && from_drive(&s.track.path))
    }

    /// Measure audio CDs' waveforms in the background (with Settings →
    /// Audio → "Show waveform" on), a disc at a time, while nothing else
    /// uses its drive: stopped the moment something does, and carried on
    /// from the tracks still to do once it's free.
    fn sync_cd_waveforms(&mut self, cx: &mut Context<Self>) {
        if let Some(m) = &self.cd_measuring {
            let still_in = self
                .audio_cds
                .iter()
                .any(|c| c.device == m.device && c.disc_id == m.disc_id);
            if still_in && self.config.audio.waveform && !self.cd_drive_busy(&m.device) {
                return;
            }
            tracing::debug!(disc = %m.disc_id, "stopped measuring the CD's waveforms");
            m.cancel.store(true, Ordering::Relaxed);
            self.cd_measuring = None;
        }
        if !self.config.audio.waveform {
            return;
        }
        let next = self.audio_cds.iter().find_map(|cd| {
            if self.cd_drive_busy(&cd.device) || self.cd_measure_failed.contains(&cd.disc_id) {
                return None;
            }
            let known = self.cd_waveforms.get(&cd.disc_id);
            let missing: Vec<bloom_media::cd::CdTrack> = cd
                .tracks
                .iter()
                .filter(|t| !known.is_some_and(|w| w.contains_key(&t.number)))
                .copied()
                .collect();
            (!missing.is_empty()).then(|| (cd.device.clone(), cd.disc_id.clone(), missing))
        });
        let Some((device, disc_id, missing)) = next else {
            return;
        };
        tracing::info!(disc = %disc_id, tracks = missing.len(), "measuring the CD's waveforms");
        let cancel = Arc::new(AtomicBool::new(false));
        let (tx, rx) = async_channel::unbounded();
        let spawned = {
            let (device, cancel) = (device.clone(), cancel.clone());
            std::thread::Builder::new()
                .name("bloom-cd-waveforms".into())
                .spawn(move || {
                    let result = bloom_media::cd::waveforms(
                        &device,
                        &missing,
                        WAVEFORM_SLICES,
                        &mut |number, levels| {
                            let _ = tx.send_blocking(Ok((number, levels)));
                        },
                        &cancel,
                    );
                    // Stopped on purpose: not a failure.
                    if let Err(e) = result
                        && !cancel.load(Ordering::Relaxed)
                    {
                        let _ = tx.send_blocking(Err(e));
                    }
                })
        };
        if let Err(e) = spawned {
            tracing::warn!(error = %e, "can't measure the CD's waveforms");
            return;
        }
        let id = disc_id.clone();
        let task = cx.spawn(async move |this, cx| {
            while let Ok(measured) = rx.recv().await {
                let carry_on =
                    this.update(cx, |view, cx| view.cd_waveform_measured(&id, measured, cx));
                if !matches!(carry_on, Ok(true)) {
                    return;
                }
            }
            // Every track done.
            let _ = this.update(cx, |view, _| {
                if view.cd_measuring.as_ref().is_some_and(|m| m.disc_id == id) {
                    tracing::info!(disc = %id, "measured the CD's waveforms");
                    view.cd_measuring = None;
                }
            });
        });
        self.cd_measuring = Some(CdMeasuring {
            device,
            disc_id,
            cancel,
            _task: task,
        });
    }

    /// A CD track's waveform has been measured (or measuring failed):
    /// keep it. False once there's no more to come.
    fn cd_waveform_measured(
        &mut self,
        disc_id: &str,
        measured: Result<(u8, Vec<f32>), String>,
        cx: &mut Context<Self>,
    ) -> bool {
        let (number, levels) = match measured {
            Ok(m) => m,
            Err(e) => {
                tracing::warn!(disc = %disc_id, error = %e, "can't measure the CD's waveforms");
                self.cd_measure_failed.insert(disc_id.to_string());
                self.cd_measuring = None;
                return false;
            }
        };
        let waveforms = self.cd_waveforms.entry(disc_id.to_string()).or_default();
        waveforms.insert(number, levels.into());
        let (id, saved) = (disc_id.to_string(), waveforms.clone());
        cx.background_executor()
            .spawn(async move { crate::cd_waveforms::save(&id, &saved) })
            .detach();
        true
    }

    fn cd_removed(&mut self, device: &Path, cx: &mut Context<Self>) {
        let from_cd =
            |path: &Path| bloom_media::cd::parse_track_path(path).is_some_and(|(d, _)| d == device);
        let queued = self.song_queue.len();
        self.song_queue.retain(|s| !from_cd(&s.track.path));
        if self.song.as_ref().is_some_and(|s| from_cd(&s.track.path)) {
            self.stop_song(cx);
        } else if self.song_queue.len() != queued {
            self.queues_changed(cx);
        }
        if let Some(import) = self.cd_import.as_ref().filter(|i| i.device == device) {
            import.cancel.store(true, Ordering::Relaxed);
        }
        self.sync_cd_waveforms(cx);
        if self.audio_cds.is_empty() {
            self.cd_folder_dialog = false;
            self.cd_menu = None;
            self.cd_selected.clear();
            self.cd_anchor = None;
            if self.sidebar_item == SidebarItem::AudioCd {
                self.sidebar_item = SidebarItem::Music;
            }
        }
    }

    /// Play the CD from track `from` (an index), the rest after it, as an
    /// album.
    pub(super) fn play_cd(&mut self, from: usize, cx: &mut Context<Self>) {
        let count = self.audio_cds.first().map_or(0, |cd| cd.tracks.len());
        self.play_cd_tracks((from..count).collect(), cx);
    }

    /// Play these of the CD's tracks (indexes), in order, as an album.
    fn play_cd_tracks(&mut self, tracks: Vec<usize>, cx: &mut Context<Self>) {
        let Some(cd) = self.audio_cds.first() else {
            return;
        };
        if self
            .cd_import
            .as_ref()
            .is_some_and(|i| i.device == cd.device)
        {
            self.show_notice(t!("cd.busy"), cx);
            return;
        }
        let (artist, album) = (audio_cd_ui::artist_name(cd), audio_cd_ui::album_name(cd));
        let disc = cd.release.as_ref().map(|r| r.disc);
        let songs: Vec<SongChoice> = tracks
            .iter()
            .enumerate()
            .filter_map(|(k, &i)| Some((k, i, cd.tracks.get(i)?)))
            .map(|(k, i, t)| SongChoice {
                track: TrackEntry {
                    path: bloom_media::cd::track_path(&cd.device, t.number),
                    title: audio_cd_ui::track_title(cd, i),
                    number: Some(u32::from(t.number)),
                    disc,
                    duration_ms: t.duration().as_millis() as u64,
                    artist: cd.guest_artist(i).map(str::to_string),
                },
                artist: artist.clone(),
                album: album.clone(),
                cover: cd.cover.clone(),
                album_key: None,
                from_album: k > 0,
            })
            .collect();
        if songs.is_empty() {
            return;
        }
        let choice = PlayChoice::Songs(songs);
        if self.song.is_some() {
            self.choose_while_playing(choice, cx);
        } else {
            self.play_choice(choice, cx);
        }
    }

    /// "Import": to the music folder, or ask which if there's more than
    /// one.
    pub(super) fn import_cd(&mut self, cx: &mut Context<Self>) {
        let count = self.audio_cds.first().map_or(0, |cd| cd.tracks.len());
        self.import_cd_tracks((0..count).collect(), cx);
    }

    /// Import these of the CD's tracks (indexes): to the music folder, or
    /// ask which if there's more than one.
    fn import_cd_tracks(&mut self, tracks: Vec<usize>, cx: &mut Context<Self>) {
        if self.cd_import.is_some() || tracks.is_empty() {
            return;
        }
        self.cd_import_tracks = tracks;
        let roots = self.config.audio.roots();
        match roots.as_slice() {
            [] => {
                self.show_notice(t!("cd.no_folders"), cx);
                self.open_library_settings(cx);
            }
            [root] => self.start_cd_import(root.clone(), cx),
            _ => {
                self.cd_folder_dialog = true;
                cx.notify();
            }
        }
    }

    pub(super) fn close_cd_folder_dialog(&mut self, cx: &mut Context<Self>) {
        self.cd_folder_dialog = false;
        cx.notify();
    }

    /// A CD track clicked: a click selects just it, Ctrl toggles it in the
    /// selection, Shift selects the run from the last clicked; a
    /// double-click (or Enter) plays the disc from it.
    pub(super) fn click_cd_track(&mut self, i: usize, click: RowClick, cx: &mut Context<Self>) {
        let modifiers = match click {
            RowClick::Select(modifiers) => modifiers,
            RowClick::Activate => {
                self.cd_anchor = Some(i);
                self.play_cd(i, cx);
                cx.notify();
                return;
            }
            RowClick::Nothing => return,
        };
        if modifiers.shift {
            let from = self.cd_anchor.unwrap_or(i);
            if !modifiers.control {
                self.cd_selected.clear();
            }
            self.cd_selected.extend(from.min(i)..=from.max(i));
        } else if modifiers.control {
            if !self.cd_selected.remove(&i) {
                self.cd_selected.insert(i);
            }
            self.cd_anchor = Some(i);
        } else {
            self.cd_selected = BTreeSet::from([i]);
            self.cd_anchor = Some(i);
        }
        cx.notify();
    }

    /// A CD track right-clicked: the menu for the selection (just this
    /// track, if it's not in it).
    pub(super) fn open_cd_track_menu(
        &mut self,
        i: usize,
        at: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        if !self.cd_selected.contains(&i) {
            self.cd_selected = BTreeSet::from([i]);
            self.cd_anchor = Some(i);
        }
        self.cd_menu = Some(CdMenu { at });
        self.song_menu = None;
        self.video_menu = None;
        self.quick_menu = None;
        cx.notify();
    }

    pub(super) fn close_cd_menu(&mut self, cx: &mut Context<Self>) {
        self.cd_menu = None;
        cx.notify();
    }

    pub(super) fn play_selected_cd_tracks(&mut self, cx: &mut Context<Self>) {
        let tracks: Vec<usize> = self.cd_selected.iter().copied().collect();
        match tracks.as_slice() {
            [only] => self.play_cd(*only, cx),
            _ => self.play_cd_tracks(tracks, cx),
        }
    }

    pub(super) fn import_selected_cd_tracks(&mut self, cx: &mut Context<Self>) {
        let tracks = self.cd_selected.iter().copied().collect();
        self.import_cd_tracks(tracks, cx);
    }

    pub(super) fn select_all_cd_tracks(&mut self, cx: &mut Context<Self>) {
        let count = self.audio_cds.first().map_or(0, |cd| cd.tracks.len());
        self.cd_selected = (0..count).collect();
        cx.notify();
    }

    /// Import the CD to the library folder `root`, on a thread of its own.
    pub(super) fn start_cd_import(&mut self, root: PathBuf, cx: &mut Context<Self>) {
        self.cd_folder_dialog = false;
        let Some(cd) = self.audio_cds.first() else {
            return;
        };
        if self.cd_import.is_some() {
            return;
        }
        let device = cd.device.clone();
        let album = audio_cd_ui::album_name(cd);
        let toc = cd.toc.clone();
        let tracks_on_disc = cd.tracks.len();
        let mut indexes = std::mem::take(&mut self.cd_import_tracks);
        indexes.retain(|&i| i < tracks_on_disc);
        if indexes.is_empty() {
            indexes = (0..tracks_on_disc).collect();
        }
        let format = self.config.audio.cd_format.audio_format();
        let plan = audio_cd::Import::plan(
            cd,
            &root,
            format.extension(),
            &t!("cd.unknown_artist"),
            &t!("cd.unknown_album"),
            |n| t!("cd.track", n = n).into_owned(),
        );
        // The drive can't play it and rip it at once.
        let playing_it = self
            .song
            .as_ref()
            .and_then(|s| bloom_media::cd::parse_track_path(&s.track.path))
            .is_some_and(|(d, _)| d == device);
        if playing_it {
            self.stop_song(cx);
        }
        let secure = self.config.audio.cd_import == crate::config::CdImportMode::Secure;
        // The drive's offset, if it's been found before.
        let model = drives::drives()
            .into_iter()
            .find(|d| d.device == device)
            .and_then(|d| d.model);
        let known_offset = model
            .as_ref()
            .and_then(|m| self.config.audio.drive_offsets.get(m).copied());
        if let Some(cd) = self.audio_cds.iter_mut().find(|c| c.device == device) {
            cd.checks.resize(tracks_on_disc, None);
            for &i in &indexes {
                cd.checks[i] = None;
            }
        }
        self.cd_selected.clear();
        self.cd_anchor = None;
        let cancel = Arc::new(AtomicBool::new(false));
        self.cd_import = Some(CdImport {
            device: device.clone(),
            folder: plan.folder.clone(),
            indexes: indexes.clone(),
            phase: ImportPhase::Preparing,
            track: 0,
            fraction: 0.,
            tracks: indexes.len(),
            tracks_on_disc,
            whole: indexes.len() == tracks_on_disc,
            cancel: cancel.clone(),
        });
        // The drive's wanted for importing: no more measuring.
        self.sync_cd_waveforms(cx);
        let job = CdImportJob {
            device,
            toc,
            plan,
            tracks: indexes,
            secure,
            format,
            known_offset,
            silent_tracks: self.config.audio.cd_silent_tracks,
            silence_title: t!("cd.silence").into_owned(),
        };
        let (tx, rx) = async_channel::unbounded();
        let spawned = std::thread::Builder::new()
            .name("bloom-cd-import".into())
            .spawn(move || {
                let mut job = job;
                let result = import_cd(&mut job, &tx, &cancel);
                if result.is_ok() {
                    job.plan.place_cover();
                }
                let _ = tx.send_blocking(ImportEvent::Done(result));
            });
        if let Err(e) = spawned {
            self.cd_import = None;
            self.show_notice(t!("cd.import_failed", error = e), cx);
            return;
        }
        cx.spawn(async move |this, cx| {
            while let Ok(event) = rx.recv().await {
                if this
                    .update(cx, |view, cx| {
                        view.cd_import_event(event, &album, model.as_deref(), cx)
                    })
                    .is_err()
                {
                    return;
                }
            }
        })
        .detach();
        cx.notify();
    }

    fn cd_import_event(
        &mut self,
        event: ImportEvent,
        album: &str,
        drive: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        match event {
            ImportEvent::Phase(phase) => {
                if let Some(import) = &mut self.cd_import {
                    import.phase = phase;
                    import.track = 0;
                    import.fraction = 0.;
                }
            }
            ImportEvent::Progress(track, fraction) => {
                if let Some(import) = &mut self.cd_import {
                    import.track = track;
                    import.fraction = fraction;
                }
            }
            ImportEvent::Checked(i, check) => {
                let device = self.cd_import.as_ref().map(|im| im.device.clone());
                if let Some(slot) = self
                    .audio_cds
                    .iter_mut()
                    .find(|c| Some(&c.device) == device.as_ref())
                    .and_then(|c| c.checks.get_mut(i))
                {
                    *slot = Some(check);
                }
            }
            ImportEvent::Planned(firsts) => {
                if let Some(import) = &mut self.cd_import {
                    import.tracks = firsts.len();
                    import.indexes = firsts;
                }
            }
            ImportEvent::Offset(offset) => {
                tracing::info!(drive, offset, "found the CD drive's read offset");
                if let Some(drive) = drive {
                    self.config
                        .audio
                        .drive_offsets
                        .insert(drive.to_string(), offset);
                    self.save_settings();
                }
            }
            ImportEvent::Done(result) => {
                let Some(import) = self.cd_import.take() else {
                    return;
                };
                // The drive's free again.
                self.sync_cd_waveforms(cx);
                match result {
                    Ok(()) => {
                        tracing::info!(folder = %import.folder.display(), "CD imported");
                        let cd = self.audio_cds.iter().find(|c| c.device == import.device);
                        let checks: Vec<TrackCheck> = cd
                            .map(|c| {
                                import
                                    .indexes
                                    .iter()
                                    .filter_map(|&i| c.checks.get(i).copied().flatten())
                                    .collect()
                            })
                            .unwrap_or_default();
                        let some = !import.whole;
                        let count = checks.len();
                        let mismatched = checks
                            .iter()
                            .filter(|c| **c == TrackCheck::Mismatch)
                            .count();
                        let accurate = checks.iter().all(|c| matches!(c, TrackCheck::Accurate(_)));
                        let notice = if mismatched > 0 {
                            t!(
                                "cd.imported_mismatch",
                                album = album,
                                n = mismatched,
                                count = count
                            )
                        } else if accurate && count > 0 && !some {
                            t!("cd.imported_accurate", album = album)
                        } else if let (true, [only], Some(cd)) =
                            (some, import.indexes.as_slice(), cd)
                        {
                            t!(
                                "cd.imported_track",
                                title = audio_cd_ui::track_title(cd, *only)
                            )
                        } else if some {
                            t!(
                                "cd.imported_tracks",
                                album = album,
                                count = import.indexes.len()
                            )
                        } else {
                            t!("cd.imported", album = album)
                        };
                        self.show_notice(notice, cx);
                    }
                    Err(_) if import.cancel.load(Ordering::Relaxed) => {
                        self.show_notice(t!("cd.import_cancelled"), cx);
                    }
                    Err(e) => {
                        tracing::warn!(error = %e, "CD import failed");
                        self.show_notice(t!("cd.import_failed", error = e), cx);
                    }
                }
            }
        }
        cx.notify();
    }

    pub(super) fn cancel_cd_import(&mut self, cx: &mut Context<Self>) {
        if let Some(import) = &self.cd_import {
            import.cancel.store(true, Ordering::Relaxed);
        }
        cx.notify();
    }

    /// The Audio CD page's "Eject".
    pub(super) fn eject_cd(&mut self, cx: &mut Context<Self>) {
        let Some(device) = self.audio_cds.first().map(|c| c.device.clone()) else {
            return;
        };
        if let Some(import) = self.cd_import.as_ref().filter(|i| i.device == device) {
            import.cancel.store(true, Ordering::Relaxed);
        }
        cx.spawn(async move |this, cx| {
            let target = device.clone();
            let result = cx
                .background_spawn(async move { drives::eject(&target) })
                .await;
            if let Err(e) = result {
                tracing::warn!(device = %device.display(), error = %e, "eject failed");
                let _ = this.update(cx, |view, cx| {
                    view.show_notice(
                        t!("discs.eject_failed", device = device.display(), error = e),
                        cx,
                    );
                });
            }
        })
        .detach();
    }

    /// Check the drives every couple of seconds (as often as the kernel looks
    /// for media changes) for Blu-rays and DVDs being put in.
    fn watch_drives(cx: &mut Context<Self>) -> Task<()> {
        cx.spawn(async move |this, cx| {
            let mut watch = cx.background_spawn(async { InsertWatch::new() }).await;
            // CDs already in.
            let cds = watch.audio_cds().to_vec();
            if this
                .update(cx, |view, cx| view.audio_cds_changed(&cds, cx))
                .is_err()
            {
                return;
            }
            loop {
                cx.background_executor().timer(Duration::from_secs(2)).await;
                let (inserted, removed);
                ((inserted, removed), watch) = cx
                    .background_spawn(async move {
                        let changes = watch.poll();
                        (changes, watch)
                    })
                    .await;
                let alive = this.update(cx, |view, cx| {
                    view.audio_cds_changed(watch.audio_cds(), cx);
                    if view.loaded_discs != watch.media() {
                        view.loaded_discs = watch.media().to_vec();
                        cx.notify();
                    }
                    // A new disc: unlocking may be needed (and may work) again.
                    view.unlock_tried.retain(|d| {
                        !removed.contains(d) && !inserted.iter().any(|m| &m.device == d)
                    });
                    if view
                        .drive
                        .as_ref()
                        .is_some_and(|d| removed.contains(&d.device))
                    {
                        view.disc_removed(cx);
                    }
                    // The offered disc was taken out: nothing left to play.
                    if view
                        .insert_prompt
                        .as_ref()
                        .is_some_and(|m| !watch.is_loaded(&m.device))
                    {
                        view.insert_prompt = None;
                        cx.notify();
                    }
                    if view.disc_picker.is_some() {
                        view.refresh_disc_picker(cx);
                    }
                    for media in inserted {
                        view.disc_inserted(media, cx);
                    }
                });
                if alive.is_err() {
                    return; // view closed
                }
            }
        })
    }

    /// The disc can't be decrypted. From a drive, that's usually a 4K disc
    /// in a drive not in LibreDrive mode: stop, and (per Settings →
    /// Playback) have MakeMKV unlock it, then carry on.
    fn cannot_decrypt(&mut self, cx: &mut Context<Self>) {
        let (Some(source), Some(drive)) = (self.source.clone(), self.drive.clone()) else {
            // A folder or image: nothing to unlock; the keys are the problem.
            self.error = Some(t!("unlock.cannot_decrypt").into());
            return;
        };
        let device = drive.device;
        let start = self
            .position
            .filter(|p| p.is_resumable())
            .map_or(StartMode::FirstPlay, StartMode::Resume);
        self.save_session();
        self.reset(cx);
        if self.unlock_tried.contains(&device) {
            self.unlock = Some(Unlock::Failed(t!("unlock.still_encrypted").into()));
            return;
        }
        self.unlock_resume = Some((source, start));
        match self.config.player.unlock_drive {
            UnlockDrive::Never => {
                self.unlock = Some(Unlock::Failed(t!("unlock.needed").into()));
            }
            UnlockDrive::Ask => self.unlock = Some(Unlock::Asking { device }),
            UnlockDrive::Always => self.run_unlock(device, cx),
        }
        cx.notify();
    }

    /// The disc seems to be showing a region warning. With Automatic region,
    /// play it again with the next region not yet tried (remembering it for
    /// this disc); with a region chosen in Settings, suggest changing it.
    fn region_warning(&mut self, cx: &mut Context<Self>) {
        let (Some(source), Some(disc)) = (
            self.source.clone(),
            self.disc.as_ref().and_then(|d| d.key()),
        ) else {
            return;
        };
        let player = &self.config.player;
        if let Some(region) = player.fixed_region() {
            self.show_notice(t!("region.wrong", region = region.letter()), cx);
            return;
        }
        let current = self
            .disc_regions
            .get(&disc)
            .unwrap_or_else(crate::regions::from_locale);
        let tried = match &mut self.region_tries {
            Some((d, tried)) if *d == disc => tried,
            other => &mut other.insert((disc.clone(), Vec::new())).1,
        };
        if !tried.contains(&current) {
            tried.push(current);
        }
        let next = Region::ALL.into_iter().find(|r| !tried.contains(r));
        // Remember the one to try: if it plays, that's this disc's region.
        self.disc_regions.set(disc, next);
        if self.config.privacy.save_recent {
            if let Some(path) = &self.disc_regions_path {
                self.disc_regions.save(path);
            }
        }
        match next {
            Some(region) => {
                tracing::info!(?region, "region warning: trying another region");
                self.start(source, StartMode::FirstPlay, cx);
                self.show_notice(t!("region.trying", region = region.letter()), cx);
            }
            None => {
                tracing::info!("region warning in every region");
                self.region_tries = None;
                self.show_notice(t!("region.none_worked"), cx);
            }
        }
    }

    /// Have MakeMKV put `device` in LibreDrive mode, then reopen the disc.
    fn run_unlock(&mut self, device: PathBuf, cx: &mut Context<Self>) {
        if !makemkv::installed() {
            self.unlock = Some(Unlock::Failed(t!("unlock.not_installed").into()));
            cx.notify();
            return;
        }
        tracing::info!(device = %device.display(), "unlocking the drive with MakeMKV");
        self.unlock = Some(Unlock::Running);
        self.unlock_tried.insert(device.clone());
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move { makemkv::unlock(&device) })
                .await;
            this.update(cx, |view, cx| {
                match result {
                    Ok(()) => {
                        view.unlock = None;
                        if let Some((source, start)) = view.unlock_resume.take() {
                            view.open(source, start, cx);
                        }
                    }
                    Err(e) => {
                        tracing::warn!(error = ?e, "MakeMKV couldn't unlock the drive");
                        let why = match e {
                            UnlockError::NotInstalled => t!("unlock.not_installed"),
                            UnlockError::TimedOut => t!("unlock.timed_out"),
                            UnlockError::NoLibreDrive => t!("unlock.no_libredrive"),
                            UnlockError::Failed(Some(message)) => {
                                t!("unlock.makemkv_failed", message = message)
                            }
                            UnlockError::Failed(None) => t!("unlock.makemkv_failed_silent"),
                        };
                        view.unlock = Some(Unlock::Failed(why.into()));
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// The unlock dialog's buttons: unlock now, or not (also closes an
    /// explanation). Ignored while MakeMKV runs.
    pub(super) fn answer_unlock(&mut self, unlock: bool, cx: &mut Context<Self>) {
        match self.unlock.take() {
            Some(Unlock::Asking { device }) if unlock => self.run_unlock(device, cx),
            Some(Unlock::Running) => self.unlock = Some(Unlock::Running),
            _ => self.unlock_resume = None,
        }
        cx.notify();
    }

    /// The disc playing was taken out of its drive (e.g. with the drive's
    /// own button): stop, keeping the place to resume from.
    fn disc_removed(&mut self, cx: &mut Context<Self>) {
        tracing::info!(drive = ?self.drive, "disc removed during playback");
        let resume_at = self
            .position
            .filter(|p| p.is_resumable() && self.config.privacy.remember_position);
        let drive = self.drive.take();
        self.save_session();
        self.reset(cx);
        self.removed = drive.zip(resume_at);
        let message = if self.removed.is_some()
            && self.config.general.play_on_insert != PlayOnInsert::Never
        {
            t!("discs.removed_resume")
        } else {
            t!("discs.removed")
        };
        self.show_notice(message, cx);
    }

    /// How to start `media`, just put in: where it was taken out, if it's
    /// the same disc back in the same drive.
    fn start_for_inserted(&mut self, media: &DriveMedia) -> StartMode {
        match self.removed.take() {
            Some((disc, at)) if disc == *media => StartMode::Resume(at),
            _ => StartMode::FirstPlay,
        }
    }

    /// Whether the drive the disc was playing from is empty now.
    fn drive_emptied(&self) -> bool {
        self.drive.as_ref().is_some_and(|playing| {
            drives::drives()
                .iter()
                .find(|d| d.device == playing.device)
                .is_none_or(|d| d.media.video_disc().is_none())
        })
    }

    /// Eject (Ctrl+E): the drive playing, else the first drive holding a
    /// disc, else the first drive (to open its tray for one).
    pub(super) fn eject(&mut self, cx: &mut Context<Self>) {
        self.quick_menu = None;
        let target = self.drive.as_ref().map(|d| d.device.clone()).or_else(|| {
            let drives = drives::drives();
            drives
                .iter()
                .find(|d| d.media != drives::Media::Empty)
                .or(drives.first())
                .map(|d| d.device.clone())
        });
        match target {
            Some(device) => self.eject_drive(&device, cx),
            None => self.show_notice(t!("discs.no_drives"), cx),
        }
    }

    /// A Blu-ray or DVD was put in a drive: "Play disc on insert".
    fn disc_inserted(&mut self, media: DriveMedia, cx: &mut Context<Self>) {
        tracing::info!(?media, "disc inserted");
        match self.config.general.play_on_insert {
            PlayOnInsert::Never => {}
            PlayOnInsert::Ask => {
                self.insert_prompt = Some(media);
                cx.notify();
            }
            PlayOnInsert::Always => {
                let start = self.start_for_inserted(&media);
                self.open(media.device, start, cx);
            }
        }
    }

    pub(super) fn answer_insert(&mut self, play: bool, cx: &mut Context<Self>) {
        let Some(media) = self.insert_prompt.take() else {
            return;
        };
        if play {
            let start = self.start_for_inserted(&media);
            self.open(media.device, start, cx);
        } else {
            cx.notify();
        }
    }

    /// "Open Disc": list the drives and what's in them.
    pub fn open_disc_picker(&mut self, cx: &mut Context<Self>) {
        self.quick_menu = None;
        self.disc_picker = Some(DiscPicker::default());
        self.refresh_disc_picker(cx);
    }

    pub(super) fn close_disc_picker(&mut self, cx: &mut Context<Self>) {
        self.disc_picker = None;
        cx.notify();
    }

    /// Re-list the drives, and start reading any Blu-ray or DVD not read yet.
    fn refresh_disc_picker(&mut self, cx: &mut Context<Self>) {
        let Some(picker) = self.disc_picker.as_mut() else {
            return;
        };
        let drives = drives::drives();
        if drives == picker.drives {
            return;
        }
        picker.drives = drives;
        let to_read: Vec<(PathBuf, Option<String>)> = picker
            .drives
            .iter()
            .filter_map(|d| Some((d.device.clone(), d.media.video_disc()?.map(str::to_owned))))
            // Known already, or playing (a second reader would make the
            // drive seek back and forth under the film).
            .filter(|(device, label)| {
                self.disc_probes.get(device).is_none_or(|(l, _)| l != label)
                    && self.drive.as_ref().is_none_or(|d| &d.device != device)
            })
            .collect();
        for (device, label) in to_read {
            // Another disc in this drive: release the old one's artwork.
            if let Some((_, Probe::Ready(old))) = self
                .disc_probes
                .insert(device.clone(), (label.clone(), Probe::Reading))
            {
                if let Some(image) = old.artwork.clone() {
                    cx.drop_image(image, None);
                }
            }
            let keydb = keys::active(self.config.keydb.as_deref());
            let settings = self.config.player_settings();
            cx.spawn(async move |this, cx| {
                let source = device.clone();
                let result = cx
                    .background_spawn(async move {
                        disc_probe::probe(&source, keydb.as_deref(), &settings)
                    })
                    .await;
                this.update(cx, |view, cx| {
                    let probe = match result {
                        Ok(summary) => Probe::Ready(Arc::new(summary)),
                        Err(e) => Probe::Failed(e.into()),
                    };
                    // Unless another disc went in meanwhile.
                    if let Some((l, slot)) = view.disc_probes.get_mut(&device) {
                        if *l == label {
                            *slot = probe;
                        }
                    }
                    cx.notify();
                })
                .ok();
            })
            .detach();
        }
        cx.notify();
    }

    /// Where each listed disc was left, from the history (if remembered).
    fn picker_resume_points(&self) -> HashMap<PathBuf, PlaybackPosition> {
        let privacy = &self.config.privacy;
        if !privacy.save_recent || !privacy.remember_position {
            return HashMap::new();
        }
        self.disc_probes
            .iter()
            .filter_map(|(device, (_, probe))| {
                let Probe::Ready(summary) = probe else {
                    return None;
                };
                let entry = self.recent.entries().iter().find(|e| {
                    &e.source == device
                        && e.name
                            .as_ref()
                            .is_some_and(|n| summary.history_names.contains(n))
                })?;
                let p = entry.position?.to_position();
                p.is_resumable().then(|| (device.clone(), p))
            })
            .collect()
    }

    /// "Open Disc" → Play / Resume.
    pub(super) fn play_from_picker(
        &mut self,
        device: &Path,
        resume: Option<PlaybackPosition>,
        cx: &mut Context<Self>,
    ) {
        self.disc_picker = None;
        if self.drive.as_ref().is_some_and(|d| d.device == device) && resume.is_none() {
            cx.notify(); // already playing
            return;
        }
        let start = resume.map_or(StartMode::FirstPlay, StartMode::Resume);
        self.choose_video(device.to_path_buf(), start, cx);
    }

    /// Put a disc's AACS Disc ID on the clipboard, and say so on its button
    /// for a moment.
    pub(super) fn copy_disc_id(&mut self, id: &str, cx: &mut Context<Self>) {
        cx.write_to_clipboard(gpui::ClipboardItem::new_string(id.to_owned()));
        let Some(picker) = self.disc_picker.as_mut() else {
            return;
        };
        picker.copied_id = Some(id.to_owned());
        cx.notify();
        let id = id.to_owned();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(2)).await;
            let _ = this.update(cx, |view, cx| {
                if let Some(picker) = view.disc_picker.as_mut()
                    && picker.copied_id.as_ref() == Some(&id)
                {
                    picker.copied_id = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// "Open Disc" → Add Key…: ask for a key for the disc in `device`.
    pub(super) fn open_add_key(
        &mut self,
        device: PathBuf,
        disc_id: String,
        title: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        self.add_key = Some(AddKeyState {
            device,
            disc_id,
            title,
            input: String::new(),
            focus,
            error: None,
            busy: false,
        });
        cx.notify();
    }

    pub(super) fn close_add_key(&mut self, cx: &mut Context<Self>) {
        self.add_key = None;
        self.refocus_player = true;
        cx.notify();
    }

    pub(super) fn add_key_key(&mut self, ev: &gpui::KeyDownEvent, cx: &mut Context<Self>) {
        let clipboard = || cx.read_from_clipboard().and_then(|c| c.text());
        let Some(state) = &mut self.add_key else {
            return;
        };
        if state.busy {
            return;
        }
        match state.key(ev, clipboard) {
            Some(true) => self.submit_add_key(cx),
            Some(false) => {}
            None => return, // not ours (e.g. Esc closes the dialog)
        }
        cx.stop_propagation();
        cx.notify();
    }

    /// Check the key (trimmed, see [`key_input::parse`]) and, if it's good,
    /// save it in the background; then read the disc again, so the card
    /// shows whether it works.
    pub(super) fn submit_add_key(&mut self, cx: &mut Context<Self>) {
        let explicit = self.config.keydb.clone();
        let Some(state) = &mut self.add_key else {
            return;
        };
        if state.busy {
            return;
        }
        let key = match key_input::parse(&state.input, &state.disc_id) {
            Ok(key) => key,
            Err(e) => {
                state.error = Some(e.message().into());
                cx.notify();
                return;
            }
        };
        state.busy = true;
        state.error = None;
        cx.notify();
        let (device, disc_id, title) = (
            state.device.clone(),
            state.disc_id.clone(),
            state.title.clone(),
        );
        cx.spawn(async move |this, cx| {
            let saved_title = title.clone();
            let result = cx
                .background_spawn(async move {
                    keys::add_disc_key(explicit.as_deref(), &disc_id, &saved_title, &key)
                })
                .await;
            let _ = this.update(cx, |view, cx| {
                match result {
                    Ok(added) => {
                        let notice = match &added.seeded_from {
                            Some(path) => {
                                t!("add_key.seeded", title = title, path = path.display())
                            }
                            None if added.replaced => t!("add_key.replaced", title = title),
                            None => t!("add_key.added", title = title),
                        };
                        view.add_key = None;
                        view.refocus_player = true;
                        view.keys.aacs.imported = Some(added.info);
                        if let Some(picker) = view.disc_picker.as_mut() {
                            picker.key_notice = Some((device.clone(), notice.into()));
                        }
                        view.reread_disc(&device, cx);
                    }
                    Err(e) => {
                        if let Some(state) = &mut view.add_key {
                            state.busy = false;
                            state.error = Some(e.into());
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Forget what was read from the disc in `device` and read it again
    /// (after its keys changed).
    fn reread_disc(&mut self, device: &Path, cx: &mut Context<Self>) {
        if let Some((_, Probe::Ready(old))) = self.disc_probes.remove(device) {
            if let Some(image) = old.artwork.clone() {
                cx.drop_image(image, None);
            }
        }
        if let Some(picker) = self.disc_picker.as_mut() {
            picker.drives.clear(); // so the refresh re-lists and reads it
        }
        self.refresh_disc_picker(cx);
    }

    /// Settings → Keys: remove a key added in Bloom.
    pub(super) fn remove_added_key(&mut self, disc_id: &str, title: &str, cx: &mut Context<Self>) {
        match keys::remove_added_key(disc_id) {
            Ok(info) => {
                self.keys.aacs.imported = info;
                self.keys.aacs.message = Some((true, t!("add_key.removed", title = title).into()));
            }
            Err(e) => self.keys.aacs.message = Some((false, e.into())),
        }
        cx.notify();
    }

    /// "Open Disc" → Eject. Stops playback first if it's this drive's.
    pub(super) fn eject_drive(&mut self, device: &Path, cx: &mut Context<Self>) {
        if self.drive.as_ref().is_some_and(|d| d.device == device) {
            self.save_session(); // keep the place, to resume when it's back
            self.reset(cx);
        }
        if let Some(picker) = self.disc_picker.as_mut() {
            picker.ejecting.insert(device.to_path_buf());
        }
        cx.notify();
        let device = device.to_path_buf();
        cx.spawn(async move |this, cx| {
            let target = device.clone();
            let result = cx
                .background_spawn(async move { drives::eject(&target) })
                .await;
            this.update(cx, |view, cx| {
                if let Some(picker) = view.disc_picker.as_mut() {
                    picker.ejecting.remove(&device);
                }
                if let Err(e) = result {
                    tracing::warn!(device = %device.display(), error = %e, "eject failed");
                    view.show_notice(
                        t!("discs.eject_failed", device = device.display(), error = e),
                        cx,
                    );
                }
                view.refresh_disc_picker(cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub(super) fn set_queue_album(&mut self, on: bool, cx: &mut Context<Self>) {
        self.update_config(|c| c.general.queue_album = on, cx);
    }

    pub(super) fn set_while_playing(&mut self, value: WhilePlaying, cx: &mut Context<Self>) {
        self.update_config(|c| c.general.while_playing = value, cx);
    }

    pub(super) fn set_play_on_insert(&mut self, value: PlayOnInsert, cx: &mut Context<Self>) {
        self.update_config(|c| c.general.play_on_insert = value, cx);
    }

    pub(super) fn dismiss_resume(&mut self, cx: &mut Context<Self>) {
        self.resume_prompt = None;
        cx.notify();
    }

    /// Write the settings sections to the config file. The file is reloaded
    /// first so hand edits and command-line overrides (e.g. `--keydb`) are
    /// neither lost nor persisted.
    fn save_settings(&mut self) {
        let Some(path) = &self.config_path else {
            return;
        };
        let mut on_disk = Config::load(Some(path)).unwrap_or_else(|e| {
            tracing::warn!(error = %e, "config unreadable; rewriting settings only");
            Config::default()
        });
        on_disk.general = self.config.general.clone();
        on_disk.interface = self.config.interface.clone();
        on_disk.video = self.config.video.clone();
        on_disk.player = self.config.player.clone();
        on_disk.subtitles = self.config.subtitles.clone();
        on_disk.audio = self.config.audio.clone();
        // The Music tab's view, layout and sorting.
        on_disk.music = self.config.music.clone();
        on_disk.privacy = self.config.privacy.clone();
        on_disk.integrations = self.config.integrations.clone();
        on_disk.controls = self.config.controls.clone();
        if let Err(e) = on_disk.save(path) {
            tracing::error!(error = %e, "could not save settings");
            self.error = Some(t!("error.save_settings", error = format!("{e:#}")).into());
        }
    }

    fn set_video(&mut self, frame: VideoFrame, cx: &mut Context<Self>) {
        tracing::trace!(pts = frame.pts, "video frame");
        if std::mem::take(&mut self.fit_next_frame) && frame.height > 0 {
            self.fit_to = Some((frame.height as f32 * frame.aspect, frame.height as f32));
        }
        // "Auto" crop looks for black bars now and then (not in menus,
        // whose buttons can sit where bars would be).
        let now = Instant::now();
        if self.crop_mode == CropMode::Auto && !self.in_menu() && self.auto_crop.due(now) {
            let found = framing::letterbox(&frame.bgra, frame.width, frame.height);
            let aspect = self.aspect_ratio.value().unwrap_or(frame.aspect);
            if self.auto_crop.look(found, aspect, now) {
                tracing::debug!(crop = ?self.auto_crop.crop(), "black bars");
            }
        }
        // BGRA bytes go straight into the image buffer (gpui expects BGRA).
        let Some(buffer) = RgbaImage::from_raw(frame.width, frame.height, frame.bgra) else {
            return;
        };
        let image = Arc::new(RenderImage::new(vec![Frame::new(buffer)]));
        let image = VideoImage {
            image,
            aspect: frame.aspect,
        };
        for old in self.frames.push(frame.pts, image) {
            cx.drop_image(old.image, None);
        }
        cx.notify();
    }

    /// Stop playback and clear all playback state.
    fn reset(&mut self, cx: &mut Context<Self>) {
        self.engine = None; // joins the engine thread
        self.reverse = false;
        // Framing is for what was playing.
        self.aspect_ratio = AspectRatio::default();
        self.crop_mode = CropMode::default();
        self.auto_crop = AutoCrop::default();
        self.shown_crop = Crop::NONE;
        self.crop_moved = None;
        self.film_ending = None;
        self.queue_open = false;
        self.position = None;
        self.streams = Streams::default();
        self.blocked = UoMask::NONE;
        self.secondary = None;
        self.external_subs = None;
        self.external_active = false;
        self._file_subs = None;
        for image in self.file_subs.clear() {
            cx.drop_image(image, None);
        }
        self.media_menu = None;
        self.controls.pinned = false;
        self.clock = None;
        self.pending_subtitles = None;
        self.pending_audio = None;
        self.loading_secondary = None;
        self.playlist = None;
        self.disc_titles = None;
        self.stop_previews(cx);
        self.exit_pip(cx);
        self.paused = false;
        self.controls.hide_now();
        self._events = None;
        self._frames = None;
        for old in self.frames.clear() {
            cx.drop_image(old.image, None);
        }
        self.pts_clock = None;
        self.on_screen = None;
        self.disc = None;
        self.source = None;
        self.drive = None;
        self.choice = None;
        self.nav = NavState::default();
        self.publish_to_desktop();
        self.error = None;
        self.last_mouse = None;
        self.hover.reset();
        self._hover_timer = None;
        for slot in &mut self.overlays {
            if let Some(old) = slot.take() {
                cx.drop_image(old.image, None);
            }
        }
        cx.notify();
    }

    /// Files or folders were dropped on the window: sort out what they are
    /// (off the UI thread), then ask whether to play or queue them.
    fn files_dropped(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        if paths.is_empty() {
            return;
        }
        let sorting = cx
            .background_executor()
            .spawn(async move { Dropped::sort_out(paths) });
        cx.spawn(async move |this, cx| {
            let dropped = sorting.await;
            let _ = this.update(cx, |view, cx| view.ask_about_drop(dropped, cx));
        })
        .detach();
    }

    fn ask_about_drop(&mut self, dropped: Dropped, cx: &mut Context<Self>) {
        let Some(media) = dropped.first_media() else {
            self.show_notice(t!("drop.nothing"), cx);
            return;
        };
        let outside = dropped
            .items
            .iter()
            .filter(|i| i.media == media)
            .filter(|i| match media {
                Media::Video => !self.config.video.holds(&i.path),
                Media::Audio => !self.config.audio.holds(&i.path),
            })
            .cloned()
            .collect();
        self.drop_prompt = Some(DropPrompt {
            dropped,
            media,
            outside,
            add_to_library: false,
        });
        cx.notify();
    }

    pub(super) fn toggle_drop_library(&mut self, cx: &mut Context<Self>) {
        if let Some(prompt) = &mut self.drop_prompt {
            prompt.add_to_library = !prompt.add_to_library;
            cx.notify();
        }
    }

    /// The drop prompt's answer.
    pub(super) fn answer_drop(&mut self, answer: DropAnswer, cx: &mut Context<Self>) {
        let Some(prompt) = self.drop_prompt.take() else {
            return;
        };
        cx.notify();
        if answer == DropAnswer::Cancel {
            return;
        }
        if prompt.add_to_library {
            self.add_to_library(&prompt.outside, cx);
        }
        let play = answer == DropAnswer::Play;
        match prompt.media {
            Media::Video => {
                let mut videos = prompt.dropped.videos.into_iter();
                let Some(first) = videos.next() else {
                    return;
                };
                let mut rest: Vec<VideoChoice> = videos
                    .map(|path| VideoChoice {
                        title: self.video_name(&path),
                        path,
                        start: StartMode::FirstPlay,
                        from_playlist: false,
                    })
                    .collect();
                if play || self.source.is_none() {
                    self.open(first, StartMode::FirstPlay, cx);
                    // Next, ahead of what was queued.
                    for video in rest.into_iter().rev() {
                        self.video_queue.push_front(video);
                    }
                } else {
                    let title = self.video_name(&first);
                    self.show_notice(t!("queue.added", title = title), cx);
                    rest.insert(
                        0,
                        VideoChoice {
                            path: first,
                            start: StartMode::FirstPlay,
                            title,
                            from_playlist: false,
                        },
                    );
                    self.video_queue.extend(rest);
                }
                self.queues_changed(cx);
            }
            Media::Audio => {
                let in_library: HashMap<&Path, (usize, usize)> = music::all_songs(&self.music)
                    .into_iter()
                    .map(|(a, t)| (self.music.albums[a].track_list[t].path.as_path(), (a, t)))
                    .collect();
                let songs: Vec<SongChoice> = prompt
                    .dropped
                    .songs
                    .into_iter()
                    .map(|(path, tags)| match in_library.get(path.as_path()) {
                        Some(&song) => self.song_choices(std::iter::once(song)).remove(0),
                        None => song_for_file(path, tags),
                    })
                    .collect();
                if play {
                    // A film stops for them.
                    if self.source.is_some() {
                        self.stop_by_user(cx);
                    }
                    self.play_now(songs, cx);
                } else if self.source.is_some() {
                    self.show_notice(t!("drop.songs_while_video"), cx);
                } else {
                    self.queue_songs(songs, cx);
                }
            }
        }
    }

    /// "Add to library": `items` join the music or video library (listed
    /// in Settings → Library → Manually added).
    fn add_to_library(&mut self, items: &[drop_prompt::DroppedItem], cx: &mut Context<Self>) {
        let (mut music, mut videos) = (false, false);
        for item in items {
            let added = match item.media {
                Media::Video => &mut self.config.video.added,
                Media::Audio => &mut self.config.audio.added,
            };
            if added.contains(&item.path) {
                continue;
            }
            added.push(item.path.clone());
            match item.media {
                Media::Video => videos = true,
                Media::Audio => music = true,
            }
        }
        if !music && !videos {
            return;
        }
        self.save_settings();
        if music {
            self.library.set_folders(self.config.audio.roots());
        }
        if videos {
            self.count_video_types(cx);
            self.scan_videos(cx);
        }
        self.show_notice(t!("drop.added_to_library"), cx);
    }

    /// Settings → Library → Manually added → Remove.
    /// "Hide from library": leave `path` out of the music or video library
    /// (Settings → Library lists it, to show it again).
    pub(super) fn hide_file(&mut self, media: Media, path: PathBuf, cx: &mut Context<Self>) {
        self.hide_files(media, vec![path], cx);
    }

    /// "Hide from library" for several at once.
    pub(super) fn hide_files(&mut self, media: Media, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        let count = paths.len();
        let hidden = self.hidden_files(media);
        hidden.extend(paths);
        hidden.sort();
        hidden.dedup();
        self.save_settings();
        self.apply_hidden_files(media, cx);
        self.clear_song_selection(cx);
        let notice = if count == 1 {
            t!("files.hidden")
        } else {
            t!("files.hidden_many", count = count)
        };
        self.show_notice(notice, cx);
    }

    /// Settings → Library → "Hidden" → Show: put the `index`th hidden file
    /// back in the library.
    pub(super) fn unhide_file(&mut self, media: Media, index: usize, cx: &mut Context<Self>) {
        let hidden = self.hidden_files(media);
        if index >= hidden.len() {
            return;
        }
        hidden.remove(index);
        self.save_settings();
        self.apply_hidden_files(media, cx);
        cx.notify();
    }

    fn hidden_files(&mut self, media: Media) -> &mut Vec<PathBuf> {
        match media {
            Media::Video => &mut self.config.video.hidden_files,
            Media::Audio => &mut self.config.audio.hidden_files,
        }
    }

    fn apply_hidden_files(&mut self, media: Media, cx: &mut Context<Self>) {
        match media {
            Media::Audio => self
                .library
                .set_hidden_files(self.config.audio.hidden_files.clone()),
            Media::Video => self.scan_videos(cx),
        }
    }

    /// "Move to Trash…": ask first.
    pub(super) fn ask_trash_file(
        &mut self,
        media: Media,
        path: PathBuf,
        name: String,
        cx: &mut Context<Self>,
    ) {
        self.trash_confirm = Some(file_actions::TrashConfirm {
            paths: vec![path],
            name,
            media,
        });
        cx.notify();
    }

    /// "Move to Trash…" for several at once: ask first.
    pub(super) fn ask_trash_files(&mut self, media: Media, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        let name = t!("files.n_songs", count = paths.len()).into_owned();
        self.trash_confirm = Some(file_actions::TrashConfirm { paths, name, media });
        cx.notify();
    }

    pub(super) fn cancel_trash_file(&mut self, cx: &mut Context<Self>) {
        self.trash_confirm = None;
        cx.notify();
    }

    /// Move the file asked about to the Trash (off the UI thread), then
    /// take it out of the library.
    pub(super) fn trash_file(&mut self, cx: &mut Context<Self>) {
        let Some(confirm) = self.trash_confirm.take() else {
            return;
        };
        cx.notify();
        cx.spawn(async move |this, cx| {
            let paths = confirm.paths.clone();
            let results = cx
                .background_spawn(async move {
                    paths
                        .iter()
                        .map(|p| crate::file_trash::move_to_trash(p))
                        .collect::<Vec<_>>()
                })
                .await;
            let _ = this.update(cx, |view, cx| {
                let mut error = None;
                let mut gone = Vec::new();
                for (path, result) in confirm.paths.iter().zip(results) {
                    match result {
                        Ok(()) => {
                            tracing::info!(path = %path.display(), "moved to the Trash");
                            gone.push(path.clone());
                        }
                        Err(e) => {
                            tracing::warn!(path = %path.display(), error = %e, "can't move to the Trash");
                            error.get_or_insert(e);
                        }
                    }
                }
                view.forget_trashed(confirm.media, &gone, cx);
                view.clear_song_selection(cx);
                let total = confirm.paths.len();
                let notice = match error {
                    None if total == 1 => t!("files.trashed", name = confirm.name),
                    None => t!("files.trashed_many", count = total),
                    Some(e) if total == 1 => t!("files.trash_failed", error = e),
                    Some(e) => t!(
                        "files.trash_failed_some",
                        n = total - gone.len(),
                        count = total,
                        error = e
                    ),
                };
                view.show_notice(notice, cx);
            });
        })
        .detach();
    }

    /// `path` has gone to the Trash: out of the library (the music
    /// library's watcher sees it go from its folders; not what was added
    /// by hand) and of the lists of what's hidden and added.
    fn forget_trashed(&mut self, media: Media, paths: &[PathBuf], cx: &mut Context<Self>) {
        if paths.is_empty() {
            return;
        }
        let (hidden, added) = match media {
            Media::Video => (&mut self.config.video.hidden_files, &mut self.config.video.added),
            Media::Audio => (&mut self.config.audio.hidden_files, &mut self.config.audio.added),
        };
        hidden.retain(|p| !paths.contains(p));
        let was_added = added.iter().any(|p| paths.contains(p));
        added.retain(|p| !paths.contains(p));
        self.save_settings();
        match media {
            Media::Audio if was_added => self.library.set_folders(self.config.audio.roots()),
            Media::Audio => {}
            Media::Video => self.scan_videos(cx),
        }
    }

    pub(super) fn remove_added(&mut self, media: Media, index: usize, cx: &mut Context<Self>) {
        let added = match media {
            Media::Video => &mut self.config.video.added,
            Media::Audio => &mut self.config.audio.added,
        };
        if index >= added.len() {
            return;
        }
        added.remove(index);
        self.save_settings();
        match media {
            Media::Audio => self.library.set_folders(self.config.audio.roots()),
            Media::Video => {
                self.count_video_types(cx);
                self.scan_videos(cx);
            }
        }
        cx.notify();
    }

    /// "Open File(s)…": play a video file from anywhere (the first, if
    /// several are chosen; the rest are queued after it).
    pub(super) fn prompt_open_file(&mut self, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some(t!("start.open_file_prompt").into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = paths.await else {
                return;
            };
            this.update(cx, |view, cx| {
                let mut paths = paths.into_iter();
                let Some(first) = paths.next() else {
                    return;
                };
                let rest: Vec<VideoChoice> = paths
                    .map(|path| VideoChoice {
                        title: view.video_name(&path),
                        path,
                        start: StartMode::FirstPlay,
                        from_playlist: false,
                    })
                    .collect();
                view.choose_video(first, StartMode::FirstPlay, cx);
                if !rest.is_empty() {
                    view.video_queue.extend(rest);
                    view.queues_changed(cx);
                }
            })
            .ok();
        })
        .detach();
    }

    pub(super) fn prompt_open(&mut self, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(t!("start.open_folder_prompt").into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = paths.await {
                if let Some(path) = paths.into_iter().next() {
                    this.update(cx, |view, cx| {
                        view.choose_video(path, StartMode::FirstPlay, cx)
                    })
                    .ok();
                }
            }
        })
        .detach();
    }

    /// Send without the "a popover has the input" guard: for controls that
    /// live inside a popover.
    fn send_engine(&self, cmd: Command) {
        if let Some(engine) = &self.engine {
            engine.send(cmd);
        }
    }

    fn send(&self, cmd: Command) {
        if self.overlay_open() {
            return; // a popover/dialog has the input
        }
        if let Some(engine) = &self.engine {
            engine.send(cmd);
        }
    }

    fn key(&self, key: Key) {
        self.send(Command::Key(key));
    }

    fn on_engine_event(&mut self, ev: EngineEvent, cx: &mut Context<Self>) {
        self.engine_heard = Instant::now();
        match ev {
            EngineEvent::Opened(mut info) => {
                // A DVD names itself by its volume label: "DARK_CITY" → "Dark City".
                if info.dvd && info.disc_name.is_none() {
                    info.disc_name = info.udf_volume_id.as_deref().map(drives::title_case);
                }
                // A film or episode from the Videos page goes by its name
                // there, not its file's.
                if let Some(title) = self.source.as_deref().and_then(|p| self.videos.title_of(p)) {
                    info.disc_name = Some(title);
                }
                let name = info
                    .disc_name
                    .clone()
                    .or_else(|| info.udf_volume_id.clone());
                self.disc = Some(info);
                if let Some(source) = self.source.clone() {
                    self.recent.set_name(&source, name);
                    // Only now is the disc's name known to match against.
                    if !self.remembers(&source) {
                        self.forget_history_of(&source);
                    }
                }
            }
            EngineEvent::Navigation(nav) => {
                if matches!(nav, Event::Title(_) | Event::EndOfTitle) {
                    self.film_moved_on(None, cx);
                }
                match nav {
                    Event::Title(t) => {
                        self.nav.title = Some(t);
                        // Java (BD-J) menus never report closing: going to
                        // another title is the sign. A title that opens
                        // a menu of its own reports it after this.
                        self.nav.menu_active = false;
                    }
                    Event::Chapter(c) => self.nav.chapter = Some(c),
                    Event::MenuActive(on) => self.nav.menu_active = on,
                    Event::PopupAvailable(on) => self.nav.popup_available = on,
                    Event::PgTextStStream(n) => self.nav.pg_stream = n,
                    Event::AudioStream(n) => self.nav.audio_stream = n,
                    Event::PgTextStEnabled(on) => self.nav.pg_enabled = on,
                    Event::Angle(a) => self.nav.angle = Some(a),
                    _ => return, // nothing visible changed
                }
                // The controller would cover the menu's buttons: fade it out.
                if self.in_menu() {
                    self.controls.start_hiding();
                }
            }
            EngineEvent::Overlay(OverlayUpdate::Frame(image)) => self.set_overlay(image, cx),
            EngineEvent::Overlay(OverlayUpdate::Closed { plane, .. }) => {
                tracing::debug!(?plane, "overlay removed");
                if let Some(old) = self.overlays[plane_index(plane)].take() {
                    cx.drop_image(old.image, None);
                }
            }
            // Reads fail once the disc is out: say that, not the error.
            EngineEvent::Error(_) if self.drive_emptied() => self.disc_removed(cx),
            EngineEvent::Error(message) => self.error = Some(message.into()),
            EngineEvent::CannotDecrypt => self.cannot_decrypt(cx),
            EngineEvent::MissingLibrary(library) => {
                self.error = Some(match library {
                    "libdvdcss" => t!("dvd.needs_libdvdcss").into(),
                    _ => t!("dvd.needs_libdvdnav").into(),
                });
            }
            EngineEvent::Blocked(mask) => self.blocked = mask,
            EngineEvent::RegionWarning => self.region_warning(cx),
            EngineEvent::Titles(titles) => self.disc_titles = Some(titles),
            EngineEvent::Playlist(info) => {
                if self.playlist.as_ref().map(|p| p.playlist) != Some(info.playlist) {
                    self.nav.angle = None;
                }
                self.film_moved_on(Some(info.playlist), cx);
                self.start_previews(&info, cx);
                self.own_chapters = info.chapters.clone();
                self.playlist = Some(info);
                self.merge_user_chapters();
            }
            EngineEvent::SecondaryAudio(result) => match result {
                Ok(Some(name)) => {
                    if let Some(l) = self.loading_secondary.take() {
                        self.secondary = Some(SecondaryAudio {
                            name,
                            path: l.path,
                            gain: l.gain,
                            offset_ms: l.offset_ms,
                        });
                        self.remember_secondary();
                    }
                }
                Ok(None) => self.secondary = None,
                Err(e) => {
                    self.loading_secondary = None;
                    self.error = Some(t!("error.play_audio_file", error = e).into());
                }
            },
            EngineEvent::Streams(streams) => {
                self.streams = streams;
                self.apply_pending_subtitles();
                self.apply_pending_audio();
            }
            EngineEvent::Paused(p) => {
                // Freeze / restart the interpolated clock at the current time.
                self.clock = self.playback_time().map(|t| (t, Instant::now()));
                self.paused = p;
            }
            EngineEvent::Position(p) => {
                self.watch_for_film_end(p);
                self.watch_for_reverse_start(p);
                self.position = Some(p);
                self.clock = Some((p.time, Instant::now()));
                if let Some(source) = self.source.clone()
                    && self.config.privacy.remember_position
                {
                    self.recent.set_position(&source, p);
                    if p.is_resumable()
                        && let Some(watched) = self.watched(p)
                    {
                        self.recent.set_watched(&source, watched);
                    }
                }
                if self.session_saved.elapsed() >= SESSION_SAVE_INTERVAL {
                    self.save_session();
                }
                if self.controls.visibility_at(Instant::now()) <= 0.0 {
                    return; // nothing visible changed
                }
            }
            EngineEvent::Stopped => {
                self.engine = None;
                self._events = None;
                if self.playing_file() && self.error.is_none() {
                    // The end of the file: on to the next one queued, else
                    // back to where it was chosen. Not from inside the
                    // engine's event handling, which either ends.
                    cx.spawn(async move |this, cx| {
                        let _ = this.update(cx, |view, cx| {
                            if view.video_queue.is_empty() {
                                view.stop_by_user(cx);
                            } else {
                                view.play_next_video(cx);
                            }
                        });
                    })
                    .detach();
                }
            }
        }
        cx.notify();
    }

    fn set_overlay(&mut self, plane: PlaneImage, cx: &mut Context<Self>) {
        if tracing::enabled!(tracing::Level::DEBUG) {
            let visible = plane.pixels.iter().filter(|p| *p >> 24 != 0).count();
            tracing::debug!(plane = ?plane.plane, visible, pts = plane.pts, "overlay shown");
        }
        // libbluray pixels are 0xAARRGGBB words: little-endian bytes are
        // B, G, R, A, which is the BGRA layout gpui expects for RenderImage.
        let bytes: Vec<u8> = plane.pixels.iter().flat_map(|p| p.to_le_bytes()).collect();
        let Some(buffer) = RgbaImage::from_raw(plane.width.into(), plane.height.into(), bytes)
        else {
            return;
        };
        let layer = OverlayLayer {
            image: Arc::new(RenderImage::new(vec![Frame::new(buffer)])),
            x: plane.x,
            y: plane.y,
            w: plane.shown_width,
            h: plane.shown_height,
        };
        if let Some(old) = self.overlays[plane_index(plane.plane)].replace(layer) {
            cx.drop_image(old.image, None);
        }
    }

    fn on_mouse_move(&mut self, ev: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.speed_drag {
            if ev.pressed_button == Some(MouseButton::Left) {
                self.drag_speed(ev.position, cx);
            } else {
                self.end_speed_drag(cx); // released outside the window
            }
            return;
        }
        if self.volume_drag {
            if ev.pressed_button == Some(MouseButton::Left) {
                self.drag_volume(ev.position, cx);
            } else {
                self.end_volume_drag(cx); // released outside the window
            }
            return;
        }
        // In fullscreen the header appears when the pointer nears the top,
        // even over disc menus, so its menus (and leaving fullscreen) stay
        // reachable by mouse.
        let at_top = self.fullscreen && f32::from(ev.position.y) < HEADER_H * 1.5;
        if at_top != self.pointer_at_top {
            self.pointer_at_top = at_top;
            cx.notify();
        }
        if self.overlay_open() {
            return;
        }
        if self.source.is_some() && self.controls.pointer_moved(ev.position) {
            self.controls_activity(cx);
        }
        // A nudge too small to bring the controller back keeps the pointer
        // hidden too.
        if self.pointer_hidden() {
            super::hide_pointer();
        }
        if let Some(pos) = self.frame.to_frame(ev.position) {
            if self.last_mouse != Some(pos) {
                self.last_mouse = Some(pos);
                // Forward hover only once the pointer rests (replacing the
                // timer cancels the previous one).
                self._hover_timer = Some(cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(hover::DWELL).await;
                    let _ = this.update(cx, |view, _| {
                        if view.hover.should_hover(pos) {
                            view.send(Command::MouseMove { x: pos.0, y: pos.1 });
                        }
                    });
                }));
            }
        }
    }

    fn on_mouse_down(&mut self, ev: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        let Some((x, y)) = self.frame.to_frame(ev.position) else {
            return;
        };
        if self.source.is_none() || self.overlay_open() {
            return;
        }
        if self.in_menu() {
            // Disc menu buttons take the click.
            // A pending hover would now re-select what was just clicked.
            self._hover_timer = None;
            self.hover.clicked((x, y));
            self.send(Command::MouseClick { x, y });
        } else {
            // Over the film itself (Settings → Controls → Mouse).
            let controls = &self.config.controls;
            let play_pause = controls.click == ClickAction::PlayPause;
            match (ev.click_count, controls.double_click) {
                (2, DoubleClickAction::Fullscreen) => {
                    // The first click's play / pause hasn't happened yet:
                    // drop it. A slower pair's has: undo it.
                    if self.click_pending.take().is_none()
                        && self
                            .click_toggled
                            .take()
                            .is_some_and(|at| at.elapsed() < DOUBLE_CLICK)
                    {
                        self.toggle_pause(cx);
                    }
                    self.toggle_fullscreen(window, cx);
                }
                (n, DoubleClickAction::Fullscreen) if n > 2 => {}
                // A double-click does something: wait to see if this is one.
                (_, DoubleClickAction::Fullscreen) if play_pause => {
                    self.click_pending = Some(cx.spawn(async move |this, cx| {
                        cx.background_executor().timer(CLICK_WAIT).await;
                        let _ = this.update(cx, |view, cx| {
                            view.click_pending = None;
                            view.click_toggled = Some(Instant::now());
                            view.toggle_pause(cx);
                        });
                    }));
                }
                _ if play_pause => self.toggle_pause(cx),
                _ => {}
            }
        }
    }

    /// The scroll wheel over the video: volume (up / down) and seeking
    /// (sideways), as set in Settings → Controls → Mouse.
    fn on_video_scroll(&mut self, ev: &ScrollEvent, _: &mut Window, cx: &mut Context<Self>) {
        let controls = &self.config.controls;
        let vertical = controls.scroll == ScrollAction::Volume;
        let horizontal = controls.horizontal_scroll == HorizontalScrollAction::Seek;
        if !(vertical || horizontal)
            || self.source.is_none()
            || self.overlay_open()
            || self.frame.to_frame(ev.position).is_none()
        {
            self.scroll_steps = (0.0, 0.0);
            return;
        }
        // Wheels report lines (one step each); touchpads, pixels.
        let (dx, dy) = match ev.delta {
            ScrollDelta::Lines(p) => (p.x, p.y),
            ScrollDelta::Pixels(p) => (
                f32::from(p.x) / SCROLL_STEP_PX,
                f32::from(p.y) / SCROLL_STEP_PX,
            ),
        };
        let sign = if controls.natural_scrolling {
            -1.0
        } else {
            1.0
        };
        let (sx, sy) = &mut self.scroll_steps;
        *sx = if horizontal { *sx + dx * sign } else { 0.0 };
        *sy = if vertical { *sy + dy * sign } else { 0.0 };
        let whole = |v: &mut f32| {
            let n = v.trunc();
            *v -= n;
            n as i64
        };
        let (steps_x, steps_y) = (whole(sx), whole(sy));
        // Up (positive) is louder.
        if steps_y != 0 {
            self.nudge_volume(steps_y as f32 * SCROLL_VOLUME_STEP, cx);
        }
        // Sideways to the right (negative) goes forward.
        if steps_x != 0 {
            let secs = i64::from(SkipLength::Micro.secs(&self.config.controls));
            self.skip(-steps_x * secs, cx);
        }
    }

    fn header(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut badges: Vec<Cow<'static, str>> = Vec::new();
        if let Some(d) = &self.disc {
            if d.uhd {
                badges.push("UHD".into());
            }
            if d.bdj_detected {
                badges.push(if d.bdj_handled {
                    "BD-J".into()
                } else {
                    t!("header.no_jvm")
                });
            }
            if d.aacs.detected {
                badges.push(
                    if d.aacs.handled {
                        "AACS ✓"
                    } else {
                        "AACS ✗"
                    }
                    .into(),
                );
            }
            if d.bdplus.detected {
                badges.push(
                    if d.bdplus.handled {
                        "BD+ ✓"
                    } else {
                        "BD+ ✗"
                    }
                    .into(),
                );
            }
        }

        div()
            .id("header")
            .h(px(HEADER_H))
            .w_full()
            // Keeps the (fullscreen) header and controller up while pointed at.
            .on_hover(cx.listener(|view, hovered: &bool, _, cx| {
                view.controls.hovered = *hovered;
                if !*hovered {
                    view.controls_activity(cx);
                }
            }))
            // Clicks on the bar (floating over the video in fullscreen)
            // aren't clicks on the video: no play / pause or disc menu
            // presses. Its own buttons have already had them.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .px_2()
            .flex()
            .flex_row()
            .items_center()
            .gap_1()
            .bg(colors().header)
            .text_sm()
            .child(
                svg()
                    .path("logo.svg")
                    .flex_none()
                    .size(px(20.))
                    .mx_1()
                    .text_color(colors().logo),
            )
            .child(
                // Column so the anchored menu opens just below the button.
                div()
                    .flex()
                    .flex_col()
                    .child(
                        title_bar::more_button(self.quick_menu.is_some())
                            .when(self.quick_menu.is_some(), |d| d.bg(colors().hover))
                            .on_click(cx.listener(|this, _, _, cx| this.toggle_quick_menu(cx))),
                    )
                    .when_some(self.quick_menu, |d, state| {
                        d.child(quick_menu::menu(state, self.recent_items(), cx))
                    }),
            )
            .child(
                title_bar::sidebar_button(self.sidebar).on_click(cx.listener(|this, _, _, cx| {
                    this.sidebar.toggle();
                    cx.notify();
                })),
            )
            .child(title_bar::divider())
            .child(breadcrumbs::bar(self.breadcrumbs(), cx))
            .child(div().flex_1())
            .children(badges.into_iter().map(|b| {
                div()
                    .px_2()
                    .rounded_sm()
                    .bg(colors().control)
                    .text_xs()
                    .child(b)
            }))
            .when(self.pip_supported, |d| {
                d.child(
                    title_bar::pip_button(self.pip.is_some())
                        .on_click(cx.listener(|this, _, window, cx| this.toggle_pip(window, cx))),
                )
            })
            .child(
                title_bar::fullscreen_button(window.is_fullscreen()).on_click(
                    cx.listener(|this, _, window, cx| this.toggle_fullscreen(window, cx)),
                ),
            )
    }

    fn disc_chooser(&self, choice: &DiscChoice, cx: &mut Context<Self>) -> impl IntoElement {
        let heading = t!(
            "start.many_discs",
            folder = display_name(&choice.root),
            count = choice.discs.len()
        );
        let start = choice.start;
        let buttons = choice.discs.iter().enumerate().map(|(i, disc)| {
            let label = disc
                .strip_prefix(&choice.root)
                .map(|p| p.display().to_string())
                .unwrap_or_else(|_| disc.display().to_string());
            let disc = disc.clone();
            div()
                .id(("disc", i))
                .w(px(480.))
                .px_4()
                .py_2()
                .rounded_md()
                .bg(colors().control)
                .hover(|s| s.bg(colors().accent).text_color(colors().on_accent))
                .cursor_pointer()
                .truncate()
                .child(label)
                .on_click(cx.listener(move |this, _, _, cx| this.start(disc.clone(), start, cx)))
        });

        div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap_2()
            .child(div().text_xl().mb_2().child(heading))
            .children(buttons)
            .child(
                div()
                    .id("cancel-choice")
                    .mt_2()
                    .text_sm()
                    .text_color(colors().muted)
                    .hover(|s| s.text_color(colors().text))
                    .cursor_pointer()
                    .child(t!("common.cancel"))
                    .on_click(cx.listener(|this, _, _, cx| this.reset(cx))),
            )
    }

    /// Height the header takes from the video (none in fullscreen).
    fn header_space(&self) -> f32 {
        if self.fullscreen { 0.0 } else { HEADER_H }
    }

    /// Opacity of the floating fullscreen header.
    fn fullscreen_header_opacity(&self) -> f32 {
        let pinned = self.source.is_none() || self.pointer_at_top || self.quick_menu.is_some();
        if pinned {
            1.0
        } else {
            self.controls.visibility_at(Instant::now())
        }
    }

    /// The frame(s) for the screen refresh being drawn; keeps redrawing every
    /// refresh while frames are queued and playing.
    fn shown_frames(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Shown<VideoImage>> {
        self.refresh.frame(Instant::now(), self.animating);
        let vsync = self.refresh.ticks();
        // This frame reaches the screen at the next refresh.
        let t0 = self.pts_clock.as_ref().and_then(|c| c()).map(|t| t + vsync);
        let (shown, done) = self
            .frames
            .pick(t0, vsync, self.config.video.frame_blending);
        for old in done {
            cx.drop_image(old.image, Some(window));
        }
        self.animating = !self.paused && self.frames.len() > 1;
        if self.animating {
            window.request_animation_frame();
        }
        shown
    }

    fn video(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        // Letterbox a 16:9 frame into the space under the header and beside
        // the sidebar rail. (`frame` is in window coordinates, for mapping
        // the pointer onto disc menus.)
        let vp = window.viewport_size();
        let top = self.header_space();
        let left = self.rail_space;
        let (aw, ah) = (
            (f32::from(vp.width) - left).max(0.0),
            (f32::from(vp.height) - top).max(0.0),
        );
        self.ease_crop(window);
        let layout = framing::layout(
            (aw, ah),
            FRAME_W / FRAME_H,
            self.last_aspect,
            self.aspect_ratio.value(),
            self.shown_crop,
        );
        let (frame, visible, picture) = (layout.frame, layout.visible, layout.picture);
        self.frame = FrameRect {
            x: left + frame.x,
            y: top + frame.y,
            w: frame.w,
            h: frame.h,
        };

        if self.pip.is_some() {
            return self.pip_placeholder(cx).into_any_element();
        }
        // Frames no bigger than the part showing needs.
        self.show_video_at(picture.w.min(aw * 2.0), picture.h.min(ah * 2.0), window);
        let has_picture = self.has_picture();
        // The picture, from the top left of the part showing.
        let place = framing::Rect {
            x: picture.x - visible.x,
            y: picture.y - visible.y,
            ..picture
        };
        let video = self.current_frame((visible.w, visible.h), Some(place), window, cx);
        // Subtitles (PG plane) rise above the controller while it shows, in
        // step with its slide, instead of being hidden underneath it. The
        // controller sits at the bottom of the window, so only the part of
        // it that reaches up past the space below the picture covers it.
        let raised = controls::HEIGHT * controls::ease(self.controls.visibility_at(Instant::now()));
        let lift = (raised - (ah - visible.bottom())).max(0.0);
        let menus_and_subtitles = OverlayPlacement {
            frame: framing::Rect {
                x: frame.x - visible.x,
                y: frame.y - visible.y,
                ..frame
            },
            lift,
            // Subtitles in a bar that's been cropped away come up into the
            // picture instead.
            keep_within: Some(visible.h),
        };
        let layers = self.overlay_layers(menus_and_subtitles);
        let pictures = self.file_subtitle_pictures(place, lift, visible.h);
        let cue = self.external_cue(visible.h, lift);

        div()
            .relative()
            .flex_1()
            .child(
                div()
                    .absolute()
                    .left(px(frame.x))
                    .top(px(frame.y))
                    .w(px(frame.w))
                    .h(px(frame.h))
                    .bg(colors().video)
                    .when(!has_picture, |d| {
                        d.flex()
                            .items_center()
                            .justify_center()
                            .text_color(colors().faint)
                            .child(t!("common.loading"))
                    }),
            )
            .child(
                // The part of the picture showing: cropped parts cut off.
                div()
                    .absolute()
                    .left(px(visible.x))
                    .top(px(visible.y))
                    .w(px(visible.w))
                    .h(px(visible.h))
                    .overflow_hidden()
                    .children(video)
                    .children(layers)
                    .children(pictures),
            )
            .child(
                div()
                    .absolute()
                    .left(px(visible.x))
                    .top(px(visible.y))
                    .w(px(visible.w))
                    .h(px(visible.h))
                    .children(cue),
            )
            // Along the bottom of the window (beside the sidebar rail), not
            // the letterboxed picture. Clipped while it slides in and out.
            .overflow_hidden()
            .children(self.controller(window, cx))
            .into_any_element()
    }

    /// The picture is `w` × `h` (logical pixels) in `window`: have frames
    /// made no bigger than that, so large video stays cheap to draw.
    /// Rounded up a little, so resizing the window rebuilds the scaler only
    /// now and then.
    fn show_video_at(&mut self, w: f32, h: f32, window: &Window) {
        const STEP: u32 = 128;
        let device = |v: f32| ((v * window.scale_factor()).ceil() as u32).div_ceil(STEP) * STEP;
        let (w, h) = (device(w), device(h));
        if w > 0 && h > 0 {
            self.video_control.set_output_size(Some((w, h)));
        }
    }

    /// The video frame due now (blended with the next one if configured),
    /// in the picture area (`area`, logical pixels, from its parent's top
    /// left) at the frame's own shape: SD video with non-square pixels
    /// stretched to 16:9 or 4:3, and anything not 16:9 centred in it.
    /// Advances the frame queue for `window`.
    /// `place`: where the picture goes instead (from the area's top left),
    /// cropped or reshaped.
    fn current_frame(
        &mut self,
        area: (f32, f32),
        place: Option<framing::Rect>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let shown = self.shown_frames(window, cx)?;
        self.on_screen = Some((shown.base.image.clone(), shown.base_pts));
        self.last_aspect = shown.base.aspect;
        let (x, y, w, h) = match place {
            Some(r) => (r.x, r.y, r.w, r.h),
            None => fit_shape(area, shown.base.aspect),
        };
        // Both images placed absolutely, at exactly the same bounds: an
        // image in the flow takes its height from its own pixel shape (gpui
        // gives images an aspect ratio), which drew a blended 3:2 SD frame
        // enlarged and shifted, as a ghost.
        let picture = |image: Arc<RenderImage>| {
            img(image)
                .absolute()
                .left(px(x))
                .top(px(y))
                .w(px(w))
                .h(px(h))
                .object_fit(ObjectFit::Fill)
        };
        Some(
            div()
                .absolute()
                .size_full()
                .child(picture(shown.base.image))
                .children(shown.next.map(|(next, alpha)| {
                    div()
                        .absolute()
                        .size_full()
                        .opacity(alpha)
                        .child(picture(next.image))
                })),
        )
    }

    /// Menu and subtitle planes, on the 1920x1080 frame as `place` puts it.
    fn overlay_layers(&self, place: OverlayPlacement) -> Vec<impl IntoElement + use<>> {
        let frame = place.frame;
        let (sx, sy) = (frame.w / FRAME_W, frame.h / FRAME_H);
        self.overlays
            .iter()
            .enumerate()
            .filter_map(|(i, l)| l.as_ref().map(|l| (i, l)))
            .map(|(i, l)| {
                let (w, h) = (f32::from(l.w) * sx, f32::from(l.h) * sy);
                let mut y = frame.y + f32::from(l.y) * sy;
                if i == plane_index(Plane::Pg) {
                    if let Some(bottom) = place.keep_within {
                        y = y.min(bottom - h).max(0.0);
                    }
                    y -= place.lift;
                }
                img(l.image.clone())
                    .absolute()
                    .left(px(frame.x + f32::from(l.x) * sx))
                    .top(px(y))
                    .w(px(w))
                    .h(px(h))
            })
            .collect()
    }

    /// The crop wanted now: Video → Crop's shape, or the bars "Auto" has
    /// found (none in disc menus).
    fn target_crop(&self) -> Crop {
        match self.crop_mode {
            CropMode::Auto if self.in_menu() => Crop::NONE,
            CropMode::Auto => self.auto_crop.crop(),
            mode => mode.fixed_crop(self.aspect_ratio.value().unwrap_or(self.last_aspect)),
        }
    }

    /// Move the crop on screen toward the one wanted, smoothly.
    fn ease_crop(&mut self, window: &mut Window) {
        let target = self.target_crop();
        let now = Instant::now();
        if self.shown_crop.is_close(target) || super::motion::reduced() {
            self.shown_crop = target;
            self.crop_moved = None;
            return;
        }
        let dt = self
            .crop_moved
            .map_or(0.016, |t| now.duration_since(t).as_secs_f32().min(0.1));
        self.shown_crop = self
            .shown_crop
            .toward(target, 1.0 - (-dt / CROP_EASE).exp());
        self.crop_moved = Some(now);
        window.request_animation_frame();
    }

    /// The picture for the mini-player (`w` x `h`), drawn in its window.
    pub(super) fn pip_picture(
        &mut self,
        w: f32,
        h: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        self.source.as_ref()?;
        let scale = (w / FRAME_W).min(h / FRAME_H);
        self.show_video_at(FRAME_W * scale, FRAME_H * scale, window);
        let video = self.current_frame((FRAME_W * scale, FRAME_H * scale), None, window, cx);
        let place = OverlayPlacement {
            frame: framing::Rect {
                x: 0.0,
                y: 0.0,
                w: FRAME_W * scale,
                h: FRAME_H * scale,
            },
            lift: 0.0,
            keep_within: None,
        };
        Some(
            div()
                .absolute()
                .inset_0()
                .children(video)
                .children(self.overlay_layers(place))
                .children(self.external_cue(FRAME_H * scale, 0.0))
                .into_any_element(),
        )
    }

    /// Main window while the film plays in the mini-player.
    fn pip_placeholder(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .relative()
            .flex_1()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap_3()
            .child(
                svg()
                    .path("icons/pip.svg")
                    .size(px(48.))
                    .text_color(colors().faint),
            )
            .child(div().text_color(colors().muted).child(t!("pip.playing")))
            .child(
                text_button("pip-return", t!("pip.bring_back"))
                    .on_click(cx.listener(|view, _, _, cx| view.exit_pip(cx))),
            )
    }

    pub(super) fn is_paused(&self) -> bool {
        self.paused
    }

    /// Play/pause from the mini-player (popovers in the main window don't
    /// block it).
    pub(super) fn toggle_pause_any(&mut self, cx: &mut Context<Self>) {
        if self.song.is_some() {
            self.toggle_song_pause(cx);
            return;
        }
        if self.refused(self.pause_uo(), cx) {
            return;
        }
        self.send_engine(Command::SetPaused(!self.paused));
        cx.notify();
    }

    /// Picture-in-picture on or off.
    pub(super) fn toggle_pip(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.pip.is_some() {
            self.exit_pip(cx);
            return;
        }
        let Some(kind) = self.pip_kind().filter(|_| self.pip_supported) else {
            return;
        };
        let saved = pip::Placement::load();
        let main_display = window.display(cx).map(|d| d.id());
        let screen = pip::Screen::choose(
            saved.as_ref().and_then(|p| p.display.as_deref()),
            main_display,
            cx,
        );
        let placement = pip::Placement::for_screen(saved, &screen, kind);
        self.pip_display = screen.id;
        self.pip_screen = screen.size;
        self.open_pip(kind, placement, true, cx);
    }

    /// What the mini-player would show: the film, else the song playing.
    pub(super) fn pip_kind(&self) -> Option<pip::Kind> {
        if self.source.is_some() {
            Some(pip::Kind::Video)
        } else if self.song.is_some() {
            Some(pip::Kind::Music)
        } else {
            None
        }
    }

    /// The song playing, for the music mini-player.
    pub(super) fn pip_song(&self) -> Option<pip::PipSong> {
        let song = self.song.as_ref().filter(|_| self.source.is_none())?;
        Some(pip::PipSong {
            title: song.track.title.clone().into(),
            artist: song.artist.clone().into(),
            cover: song.cover.clone(),
            paused: song.player.paused(),
        })
    }

    /// Open a `kind` mini-player at `placement`, minimizing the main window
    /// if asked. The window opens asynchronously (drawing it reads this
    /// view).
    fn open_pip(
        &mut self,
        kind: pip::Kind,
        placement: pip::Placement,
        minimize_main: bool,
        cx: &mut Context<Self>,
    ) {
        let opening = pip::open(
            cx.entity().downgrade(),
            kind,
            placement,
            self.pip_display,
            self.pip_screen,
            cx,
        );
        let main = self.main_window;
        cx.spawn(async move |this, cx| {
            let opened = opening.await;
            let ok = opened.is_ok();
            let _ = this.update(cx, |view, cx| match opened {
                Ok(handle) => {
                    view.pip = Some(handle);
                    if minimize_main {
                        // Minimising it, next: only its return after that
                        // counts (a reopened, dragged one keeps the flag).
                        view.main_left_for_pip = false;
                    }
                    view.controls.hide_now();
                    cx.notify();
                }
                Err(e) => {
                    tracing::warn!(error = %e, "cannot open picture-in-picture");
                    view.show_notice(t!("pip.unavailable"), cx);
                    view.restore_main(cx);
                }
            });
            if ok
                && minimize_main
                && let Some(main) = main
            {
                // Out of the way: the mini-player takes over.
                let _ = main.update(cx, |_, window, _| window.minimize_window());
            }
        })
        .detach();
    }

    /// Reopen the mini-player at `placement` (after the user dragged it).
    pub(super) fn move_pip(
        &mut self,
        placement: pip::Placement,
        kind: pip::Kind,
        cx: &mut Context<Self>,
    ) {
        let Some(old) = self.pip.take() else { return };
        cx.defer(move |cx| {
            let _ = old.update(cx, |_, window, _| window.remove_window());
        });
        self.open_pip(kind, placement, false, cx);
    }

    /// Close the mini-player and bring the main window back.
    pub(super) fn exit_pip(&mut self, cx: &mut Context<Self>) {
        let Some(handle) = self.pip.take() else {
            return;
        };
        // Deferred: this may run while either window is mid-update.
        cx.defer(move |cx| {
            let _ = handle.update(cx, |_, window, _| window.remove_window());
        });
        self.restore_main(cx);
        cx.notify();
    }

    fn restore_main(&mut self, cx: &mut Context<Self>) {
        self.show_window(cx);
    }

    /// The playback controller, while visible (drives its own fade).
    fn controller(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement> {
        let now = Instant::now();
        self.controls.settle(now);
        if self.controls.animating(now) {
            window.request_animation_frame();
        }
        let visibility = self.controls.visibility_at(now);
        if visibility <= 0.0 {
            // Hidden without a hover-out event: forget the bar hover.
            self.seek_hover = None;
            if let Some(p) = self.previews.as_mut() {
                p.unhover();
            }
            return None;
        }
        let playlist = self.playlist.as_ref();
        let time = self
            .position
            .filter(|p| playlist.is_some_and(|i| i.playlist == p.playlist))
            .map(|p| p.time);
        let model = ControlsModel {
            blocked: self.disc_blocked(),
            paused: self.paused,
            time,
            playlist,
            duration: None,
            waveform: None,
            now_playing: None,
            remaining: self.controls.remaining,
            hover: self.seek_hover,
            preview: self.previews.as_ref().map(SeekPreviews::shown),
            bar_width: self.bar_width(),
            seek_bounds: self.seek_bounds.clone(),
            volume: self.config.audio.volume,
            muted: self.config.audio.muted,
            volume_dragging: self.volume_drag,
            volume_bounds: self.volume_bounds.clone(),
            subtitles_on: self.external_active || self.nav.pg_enabled,
            secondary_on: self.secondary.is_some(),
            playback_on: !media_menu::is_normal_speed(self.speed)
                || self.reverse
                || self.sleep.is_some(),
            media_menu: self
                .media_menu
                .map(|(anchor, tab)| (anchor, self.media_menu_model(tab))),
            queued: self.queue_len(),
            queue: self.queue_model(),
            compact: self.compact_controls,
        };
        Some(controls::controller(model, visibility, cx))
    }
}

/// What the Music tab's order was worked out for: view, sort, snapshot,
/// search.
type MusicOrderKey = (MusicView, u8, usize, String, Option<u64>);

/// A song or video chosen while something of its kind plays.
pub(super) enum PlayChoice {
    Song(SongChoice),
    Video(VideoChoice),
    /// From a playlist: the item chosen, then the rest of the playlist.
    Songs(Vec<SongChoice>),
    Videos(Vec<VideoChoice>),
}

impl PlayChoice {
    pub(super) fn title(&self) -> String {
        match self {
            Self::Song(song) => song.track.title.clone(),
            Self::Video(video) => video.title.clone(),
            Self::Songs(songs) => songs
                .first()
                .map(|s| s.track.title.clone())
                .unwrap_or_default(),
            Self::Videos(videos) => videos.first().map(|v| v.title.clone()).unwrap_or_default(),
        }
    }

    fn is_song(&self) -> bool {
        matches!(self, Self::Song(_) | Self::Songs(_))
    }
}

/// A disc or folder, to play.
pub(super) struct VideoChoice {
    pub path: PathBuf,
    pub start: StartMode,
    /// What the queue and prompts call it.
    pub title: String,
    /// Queued as the rest of a playlist.
    pub from_playlist: bool,
}

impl VideoChoice {
    fn to_saved(&self) -> SavedVideo {
        SavedVideo {
            path: self.path.clone(),
            title: self.title.clone(),
            title_number: match self.start {
                StartMode::Title(n) => Some(n),
                _ => None,
            },
            top_menu: self.start == StartMode::TopMenu,
            from_playlist: self.from_playlist,
        }
    }

    fn from_saved(saved: SavedVideo) -> Self {
        let start = match (saved.title_number, saved.top_menu) {
            (Some(n), _) => StartMode::Title(n),
            (None, true) => StartMode::TopMenu,
            (None, false) => StartMode::FirstPlay,
        };
        Self {
            path: saved.path,
            start,
            title: saved.title,
            from_playlist: saved.from_playlist,
        }
    }
}

impl SongChoice {
    pub(super) fn to_saved(&self) -> SavedSong {
        SavedSong {
            path: self.track.path.clone(),
            title: self.track.title.clone(),
            number: self.track.number,
            disc: self.track.disc,
            duration_ms: self.track.duration_ms,
            artist: self.artist.clone(),
            album: self.album.clone(),
            cover: self.cover.clone(),
            album_key: self.album_key.clone(),
            from_album: self.from_album,
        }
    }

    fn from_saved(saved: SavedSong) -> Self {
        Self {
            track: TrackEntry {
                path: saved.path,
                title: saved.title,
                number: saved.number,
                disc: saved.disc,
                duration_ms: saved.duration_ms,
                artist: None,
            },
            artist: saved.artist,
            album: saved.album,
            // A cover that's gone shows the stand-in.
            cover: saved.cover.filter(|c| c.exists()),
            album_key: saved.album_key,
            from_album: saved.from_album,
        }
    }
}

/// A title this long or longer is a film (not an extra or a trailer).
const FEATURE_LENGTH: Duration = Duration::from_secs(20 * 60);
/// Playing to within this of a film's end is watching it to the end (the
/// rest is credits).
const FILM_END_MARGIN: Duration = Duration::from_secs(60);

/// `at` is within [`FILM_END_MARGIN`] of the end of `playlist` (`length`
/// long), and that's a film.
fn near_film_end(playlist: u32, length: Duration, at: PlaybackPosition) -> bool {
    playlist == at.playlist && length >= FEATURE_LENGTH && at.time + FILM_END_MARGIN >= length
}

/// A song from the library, to play.
#[derive(Clone)]
pub(super) struct SongChoice {
    pub track: TrackEntry,
    /// Its album's artist and title (what its plays are counted under).
    pub artist: String,
    pub album: String,
    pub cover: Option<PathBuf>,
    /// The library album it's from ([`AlbumEntry::key`]).
    pub album_key: Option<String>,
    /// Queued as the rest of its album ("Queue entire album"), rather than
    /// chosen.
    pub from_album: bool,
}

/// A song from a file outside the library, by its tags (else its name).
fn song_for_file(path: PathBuf, tags: Option<crate::library::Track>) -> SongChoice {
    let tags = tags.as_ref();
    let title = tags
        .and_then(|t| t.title.clone())
        .or_else(|| path.file_stem().map(|s| s.to_string_lossy().into_owned()))
        .unwrap_or_default();
    let artist = tags
        .and_then(|t| t.album_artist.clone().or_else(|| t.artist.clone()))
        .unwrap_or_default();
    SongChoice {
        track: TrackEntry {
            title,
            number: tags.and_then(|t| t.track),
            disc: tags.and_then(|t| t.disc),
            duration_ms: tags.map_or(0, |t| t.duration_ms),
            artist: tags.and_then(|t| t.artist.clone()),
            path: path.clone(),
        },
        artist,
        album: tags.and_then(|t| t.album.clone()).unwrap_or_default(),
        cover: path.parent().and_then(crate::album_art::folder_art),
        album_key: None,
        from_album: false,
    }
}

/// The queue for playing `track` of `album`: the album's tracks after it,
/// then the songs `queued` by choice (songs queued as the rest of another
/// album make way).
fn album_queue(
    album: &AlbumEntry,
    track: &Path,
    queued: std::collections::VecDeque<SongChoice>,
) -> std::collections::VecDeque<SongChoice> {
    let rest = album
        .track_list
        .iter()
        .skip_while(|t| t.path != track)
        .skip(1)
        .map(|t| SongChoice {
            track: t.clone(),
            artist: album.artist.clone(),
            album: album.title.clone(),
            cover: album.cover.clone(),
            album_key: Some(album.key.clone()),
            from_album: true,
        });
    rest.chain(queued.into_iter().filter(|s| !s.from_album))
        .collect()
}

/// A song playing, and what the controller shows of it.
struct Song {
    player: MusicPlayer,
    track: TrackEntry,
    artist: String,
    album: String,
    /// Its album in the library ([`AlbumEntry::key`]).
    album_key: Option<String>,
    cover: Option<PathBuf>,
    /// Tells the desktop it's a new track.
    id: u32,
    /// Its shape for the seek bar, once measured (Settings → Audio →
    /// "Show waveform").
    waveform: Option<Arc<[f32]>>,
    /// How long it's been heard, to count it as played.
    listening: Listening,
    /// Which of the player's songs it is.
    in_player: SongId,
    /// The song the player's been told comes next, and its number there.
    following: Option<(SongId, SongChoice)>,
}

/// Slices a song's waveform is measured in (drawn as fewer bars when the
/// seek bar is narrower).
const WAVEFORM_SLICES: usize = 600;

/// A video stopped this close to its end was finished: it starts again.
const VIDEO_FINISHED: Duration = Duration::from_secs(60);

/// Most videos or songs a home page row shows (fewer as fit).
const HOME_ITEMS: usize = 8;

/// How many times MusicBrainz is asked about a CD before giving up (it's
/// often busy for a moment).
const CD_LOOKUP_TRIES: u32 = 5;

/// How often Libre.fm is asked whether the user has allowed Bloom yet…
const LIBREFM_ASK_EVERY: Duration = Duration::from_secs(5);
/// …and how many times, before giving up (five minutes).
const LIBREFM_ASKS: u32 = 60;

/// How often the controller's time moves while a song plays, at slowest.
const SONG_TICK: Duration = Duration::from_millis(250);
/// The fastest it moves: about one display frame.
const SONG_FRAME: Duration = Duration::from_millis(16);

/// The page (what's playing, or the sidebar item's page), as a view of its
/// own: gpui keeps what it drew from one frame to the next unless the player
/// has changed since, so a song's controller moving on (which redraws the
/// window around it) doesn't build the page again.
pub(super) struct PageView {
    player: WeakEntity<PlayerView>,
    _player_changed: Subscription,
}

impl Render for PageView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.player
            .update(cx, |player, cx| player.page(window, cx))
            .unwrap_or_else(|_| gpui::Empty.into_any_element())
    }
}

/// A song's controller, as a view of its own: what the song ticker
/// redraws.
pub(super) struct SongBar {
    player: WeakEntity<PlayerView>,
}

impl Render for SongBar {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.player
            .update(cx, |player, cx| {
                player.song_controls(cx).map(IntoElement::into_any_element)
            })
            .ok()
            .flatten()
            .unwrap_or_else(|| gpui::Empty.into_any_element())
    }
}

impl Render for PlayerView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Settings → General → "Text size": the interface's text is sized
        // in rems.
        let text_scale = self.config.general.text_size.scale(cx.text_scale_factor());
        window.set_rem_size(px(16.0 * text_scale));
        super::a11y::Scopes::begin_frame(window, cx);
        let keyboard_focus = self
            .keyboard_focus
            .as_ref()
            .is_some_and(|f| f.is_focused(window));
        let title = self.window_title();
        if title != self.shown_title {
            window.set_window_title(&title);
            self.shown_title = title;
        }
        self.update_window(window, cx);
        let playing = self.source.is_some();
        let music_showing = self.sidebar_item == SidebarItem::Music && !playing;
        // An artist's picture flying to or from their page.
        let flight = music_showing
            .then(|| self.music_nav.flight_frame(Instant::now()))
            .flatten();
        if flight.is_some() {
            window.request_animation_frame();
        }
        // A touchpad scroll carrying on after the fingers lifted.
        if music_showing && self.music_nav.fling(Instant::now()) {
            window.request_animation_frame();
        }
        // Whichever of the Videos page's list and a show's page shows.
        if self.sidebar_item == SidebarItem::Videos && !playing {
            let handle = if self.shown_show().is_some() {
                self.videos_show_scroll.clone()
            } else {
                self.videos_scroll.0.borrow().base_handle.clone()
            };
            if self.videos_inertia.fling(&handle, Instant::now()) {
                window.request_animation_frame();
            }
        }
        if self.queue_open && self.queue_scroll.fling(Instant::now()) {
            window.request_animation_frame();
        }
        // Every other scrolled dialog (those drawn last time).
        if cx.default_global::<Scrollers>().end_frame(false) {
            window.request_animation_frame();
        }
        if self.page_view.is_none() {
            let player = cx.entity();
            self.page_view = Some(cx.new(|cx| PageView {
                player: player.downgrade(),
                _player_changed: cx.observe(&player, |_, _, cx| cx.notify()),
            }));
        }
        if self.song_bar.is_none() {
            let player = cx.weak_entity();
            self.song_bar = Some(cx.new(|_| SongBar { player }));
        }
        if std::mem::take(&mut self.refocus_player) {
            window.focus(&self.focus, cx);
        }
        // A skip length field that lost focus shows the saved value again.
        if let Some(edit) = &self.skip_fields.editing
            && !self.skip_fields.focus[edit.index].is_focused(window)
        {
            self.skip_fields.editing = None;
        }
        let was_fullscreen = std::mem::replace(&mut self.fullscreen, window.is_fullscreen());
        if !self.fullscreen {
            self.pointer_at_top = false;
        }
        // "Auto-hide controls: In Fullscreen Only" changes with fullscreen:
        // show the controller and (re)start its hide timer.
        if self.fullscreen != was_fullscreen && self.controls_shown() {
            self.controls_activity(cx);
        }
        let header_opacity = self.fullscreen_header_opacity();
        // Nothing playing: show the rail; playing: hide it. Only on the
        // change, so the toggle still works either way.
        let idle = self.source.is_none();
        if self.idle != Some(idle) {
            self.sidebar.set_open(idle, self.idle.is_some());
            self.idle = Some(idle);
        }
        // The rail is under the header, so not in fullscreen. It slides as
        // it opens and closes; keep drawing until it settles.
        let (openness, sliding) = self.sidebar.openness(Instant::now());
        self.rail_space = if self.fullscreen {
            0.0
        } else {
            sidebar::RAIL_W * openness
        };
        if sliding {
            window.request_animation_frame();
        }
        // Hide the pointer with the controller. Moving the mouse brings both
        // back (the platform shows the pointer on any movement).
        self.controls.settle(Instant::now());
        if self.pointer_hidden() && cx.is_cursor_visible() {
            super::hide_pointer();
        }
        let song_showing = self.song.is_some() && !playing;
        let page_view = self.page_view.clone();
        let song_bar = self.song_bar.clone().filter(|_| song_showing);
        div()
            .id("player")
            .font_family(super::ui_font())
            .key_context(if keyboard_focus {
                "Player KeyboardFocus"
            } else {
                "Player"
            })
            .track_focus(&self.focus)
            .on_action(
                cx.listener(|this, _: &FocusNext, window, cx| this.move_focus(true, window, cx)),
            )
            .on_action(
                cx.listener(|this, _: &FocusPrev, window, cx| this.move_focus(false, window, cx)),
            )
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(colors().background)
            .text_color(colors().text)
            .on_drop(cx.listener(|this, paths: &gpui::ExternalPaths, _, cx| {
                this.files_dropped(paths.paths().to_vec(), cx)
            }))
            .on_action(cx.listener(|this, _: &OpenFile, _, cx| this.prompt_open_file(cx)))
            .on_action(cx.listener(|this, _: &OpenFolder, _, cx| this.prompt_open(cx)))
            .on_action(cx.listener(|this, _: &OpenDisc, _, cx| this.open_disc_picker(cx)))
            .on_action(cx.listener(|this, _: &Eject, _, cx| this.eject(cx)))
            .on_action(cx.listener(|this, _: &OpenSettings, _, cx| this.open_settings(cx)))
            .on_action(cx.listener(|this, _: &EditShortcuts, window, cx| {
                this.open_shortcut_editor(window, cx)
            }))
            .on_action(cx.listener(|this, _: &TogglePause, _, cx| this.toggle_pause(cx)))
            .on_action(cx.listener(|this, _: &TakeScreenshot, _, cx| this.take_screenshot(cx)))
            .on_action(cx.listener(|this, _: &CycleSubtitles, _, cx| this.cycle_subtitles(cx)))
            .on_action(cx.listener(|this, _: &CycleAudio, _, cx| this.cycle_audio(cx)))
            .on_action(cx.listener(|this, _: &NextChapter, _, cx| this.next_chapter(cx)))
            .on_action(cx.listener(|this, _: &PreviousChapter, _, cx| this.previous_chapter(cx)))
            .on_action(cx.listener(|this, _: &StopPlayback, window, cx| {
                // Esc closes popovers/dialogs and leaves fullscreen before
                // it stops playback.
                if !this.close_topmost(cx)
                    && !this.leave_fullscreen(window, cx)
                    && !this.close_artist(cx)
                    && !this.close_playlist(cx)
                {
                    this.stop_by_user(cx);
                }
            }))
            .on_action(cx.listener(|this, _: &MenuUp, _, _| this.key(Key::Up)))
            .on_action(cx.listener(|this, _: &MenuDown, _, _| this.key(Key::Down)))
            .on_action(cx.listener(|this, _: &MenuLeft, _, _| this.key(Key::Left)))
            .on_action(cx.listener(|this, _: &MenuRight, _, _| this.key(Key::Right)))
            .on_action(cx.listener(|this, _: &MenuEnter, _, _| this.key(Key::Enter)))
            .on_action(cx.listener(|this, _: &TopMenu, _, cx| this.top_menu(cx)))
            .on_action(cx.listener(|this, _: &ToggleFullscreen, window, cx| {
                this.toggle_fullscreen(window, cx)
            }))
            .on_action(cx.listener(|this, _: &ToggleCompactControls, _, cx| {
                this.toggle_compact_controls(cx)
            }))
            .on_action(cx.listener(|this, _: &PopupMenu, _, cx| {
                if !this.refused(Uo::PopupOn, cx) {
                    this.key(Key::Popup);
                }
            }))
            .on_action(cx.listener(|this, _: &ColorRed, _, _| this.key(Key::Red)))
            .on_action(cx.listener(|this, _: &ColorGreen, _, _| this.key(Key::Green)))
            .on_action(cx.listener(|this, _: &ColorYellow, _, _| this.key(Key::Yellow)))
            .on_action(cx.listener(|this, _: &ColorBlue, _, _| this.key(Key::Blue)))
            .on_action(cx.listener(|this, _: &Dismiss, window, cx| {
                if !this.close_topmost(cx)
                    && !this.leave_fullscreen(window, cx)
                    && !this.close_artist(cx)
                {
                    this.close_playlist(cx);
                }
            }))
            .on_action(cx.listener(|this, _: &SkipBackMicro, _, cx| {
                this.skip_by(SkipLength::Micro, false, cx)
            }))
            .on_action(cx.listener(|this, _: &SkipForwardMicro, _, cx| {
                this.skip_by(SkipLength::Micro, true, cx)
            }))
            .on_action(cx.listener(|this, _: &SkipBackShort, _, cx| {
                this.skip_by(SkipLength::Short, false, cx)
            }))
            .on_action(cx.listener(|this, _: &SkipForwardShort, _, cx| {
                this.skip_by(SkipLength::Short, true, cx)
            }))
            .on_action(cx.listener(|this, _: &SkipBackMedium, _, cx| {
                this.skip_by(SkipLength::Medium, false, cx)
            }))
            .on_action(cx.listener(|this, _: &SkipForwardMedium, _, cx| {
                this.skip_by(SkipLength::Medium, true, cx)
            }))
            .on_action(cx.listener(|this, _: &SkipBackLong, _, cx| {
                this.skip_by(SkipLength::Long, false, cx)
            }))
            .on_action(cx.listener(|this, _: &SkipForwardLong, _, cx| {
                this.skip_by(SkipLength::Long, true, cx)
            }))
            .on_scroll(cx.listener(Self::on_video_scroll))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            // The mouse's back button leaves an artist's page.
            .on_mouse_down(
                MouseButton::Navigate(NavigationDirection::Back),
                cx.listener(|view, _, _, cx| {
                    if !view.overlay_open() && !view.close_artist(cx) {
                        view.close_playlist(cx);
                    }
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|view, ev: &MouseDownEvent, _, cx| {
                    if !view.overlay_open() {
                        view.open_video_menu(ev.position, cx);
                    }
                }),
            )
            // Shift+F10 or the Menu key while a film plays: its menu, in
            // the middle of the window.
            .on_key_down(cx.listener(|view, ev: &gpui::KeyDownEvent, window, cx| {
                if super::a11y::is_menu_key(&ev.keystroke)
                    && view.source.is_some()
                    && !view.overlay_open()
                {
                    let size = window.viewport_size();
                    view.open_video_menu(gpui::point(size.width / 2., size.height / 2.), cx);
                    cx.stop_propagation();
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.end_volume_drag(cx);
                    this.end_speed_drag(cx);
                }),
            )
            .when(!self.fullscreen, |d| d.child(self.header(window, cx)))
            .child(
                // The sidebar rail, then the main content beside it.
                div()
                    .flex_1()
                    .min_h(px(0.))
                    .flex()
                    .flex_row()
                    .when(self.rail_space > 0.0, |d| {
                        d.child(sidebar::rail(
                            self.sidebar_item,
                            self.rail_space,
                            !self.audio_cds.is_empty(),
                            cx,
                        ))
                    })
                    .child(
                        div()
                            .relative()
                            .flex_1()
                            .min_w(px(0.))
                            .flex()
                            .flex_col()
                            .children(page_view.map(|page| {
                                page.cached(StyleRefinement::default().flex_1().min_h(px(0.)))
                            }))
                            // A song's controller stays at the bottom while it plays.
                            .children(song_bar),
                    ),
            )
            .when_some(flight, |d, flight| d.child(music::flying_picture(flight)))
            .when_some(self.settings, |d, page| {
                d.child(settings::panel(
                    settings::PanelModel {
                        page,
                        config: &self.config,
                        keys_state: &self.keys,
                        privacy: &self.privacy,
                        privacy_focused: self.privacy.focus.is_focused(window),
                        subtitle_font: &self.subtitle_font,
                        subtitle_font_focused: self.subtitle_font.focus.is_focused(window),
                        // While the first look is under way, "Looking…".
                        audio_types: (!(self.music.extensions.is_empty()
                            && self.library_status.busy()))
                        .then_some(&self.music.extensions),
                        video_types: self.video_types.as_ref(),
                        integrations: &self.integrations,
                        token_focused: self.integrations.token_focus.is_focused(window),
                        listenbrainz_rejected: self
                            .scrobbler
                            .rejected(scrobble::Service::ListenBrainz),
                        librefm_rejected: self.scrobbler.rejected(scrobble::Service::LibreFm),
                        keep_on_top_supported: self.on_x11,
                        skip_fields: &self.skip_fields,
                        skip_focused: std::array::from_fn(|i| {
                            self.skip_fields.focus[i].is_focused(window)
                        }),
                        audio_devices: &self.audio_devices,
                        open_select: self.open_select,
                        advanced: self.advanced(page),
                        slider_bounds: &self.slider_bounds,
                        update: &self.update_state,
                        updates_shown: self.install.checks(),
                    },
                    cx,
                ))
            })
            .when(self.reset_confirm, |d| d.child(settings::reset_dialog(cx)))
            .when_some(self.trash_confirm.as_ref(), |d, confirm| {
                d.child(file_actions::trash_dialog(confirm, cx))
            })
            .when(self.cd_folder_dialog, |d| {
                d.child(audio_cd_ui::folder_dialog(
                    &self.config.audio.roots(),
                    self.config.audio.cd_format,
                    cx,
                ))
            })
            .when_some(self.cd_menu.as_ref(), |d, menu| {
                let count = self.audio_cds.first().map_or(0, |cd| cd.tracks.len());
                d.child(
                    overlay::backdrop(
                        "cd-menu-backdrop",
                        false,
                        |view, cx| view.close_cd_menu(cx),
                        cx,
                    )
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(|view, _, _, cx| {
                            view.close_cd_menu(cx);
                            cx.stop_propagation();
                        }),
                    ),
                )
                .child(audio_cd_ui::track_menu(
                    menu,
                    &self.cd_selected,
                    count,
                    self.cd_import.is_some(),
                    cx,
                ))
            })
            .when_some(self.shortcut_editor.as_ref(), |d, editor| {
                d.child(shortcut_editor::dialog(
                    editor,
                    &self.config.controls.shortcuts,
                    cx,
                ))
            })
            // Fullscreen: the header floats over the video.
            .when(self.fullscreen && header_opacity > 0.0, |d| {
                d.child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .right_0()
                        .opacity(header_opacity)
                        .child(self.header(window, cx)),
                )
            })
            .when_some(self.key_toast.as_ref(), |d, toast| {
                d.child(key_toast::toast(toast, self.header_space() + 16.))
            })
            // Errors float too, so they never shift the video (which would
            // also throw off menu mouse coordinates).
            .when_some(self.notice.clone(), |d, notice| {
                d.child(
                    div()
                        .absolute()
                        .top(px(self.header_space() + 16.))
                        .left_0()
                        .right_0()
                        .flex()
                        .justify_center()
                        .child(
                            div()
                                .px_3()
                                .py_1p5()
                                .rounded_md()
                                .bg(colors().popover)
                                .border_1()
                                .border_color(colors().popover_border)
                                .text_sm()
                                .child(notice),
                        ),
                )
            })
            .when_some(self.error.clone(), |d, err| {
                d.child(
                    div()
                        .absolute()
                        .top(px(HEADER_H))
                        .left_0()
                        .right_0()
                        .px_3()
                        .py_2()
                        .bg(colors().error_bg)
                        .text_sm()
                        .child(err),
                )
            })
            .when(self.media_menu.is_some(), |d| {
                d.child(overlay::backdrop(
                    "subtitle-menu-backdrop",
                    false,
                    |view, cx| view.close_media_menu(cx),
                    cx,
                ))
            })
            .when(self.queue_open, |d| {
                d.child(overlay::backdrop(
                    "queue-backdrop",
                    false,
                    |view, cx| view.close_queue(cx),
                    cx,
                ))
            })
            // Invisible layer so a click outside the video's menu closes it
            // without reaching the disc menu (the menu itself draws above).
            // Right-clicking elsewhere on the video moves the menu there.
            .when_some(self.video_menu, |d, at| {
                let (chapters, current_chapter) = self.chapter_choices();
                d.child(
                    overlay::backdrop(
                        "video-menu-backdrop",
                        false,
                        |view, cx| view.close_video_menu(cx),
                        cx,
                    )
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(|view, ev: &MouseDownEvent, _, cx| {
                            view.video_menu = None;
                            view.open_video_menu(ev.position, cx);
                            cx.notify();
                            cx.stop_propagation();
                        }),
                    ),
                )
                .child(video_menu::menu(
                    VideoMenuModel {
                        playing: self.source.is_some(),
                        paused: self.paused,
                        fullscreen: window.is_fullscreen(),
                        can_screenshot: self.can_screenshot(),
                        blocked: self.disc_blocked(),
                        sub: self.video_sub,
                        aspect: self.aspect_ratio,
                        crop: self.crop_mode,
                        disc: self.source.is_some() && !self.playing_file(),
                        titles: self.disc_titles.clone(),
                        current_playlist: self.playlist.as_ref().map(|p| p.playlist),
                        angles: self.playlist.as_ref().map_or(1, |p| p.angle_count),
                        angle: self.nav.angle.unwrap_or(0),
                        audio: self.audio_choices(),
                        subtitles: self.subtitle_choices(),
                        muted: self.config.audio.muted,
                        chapters,
                        current_chapter,
                        can_add_chapter: self.can_add_chapter(),
                    },
                    at,
                    cx,
                ))
            })
            // Same for the quick menu.
            .when(self.quick_menu.is_some(), |d| {
                d.child(overlay::backdrop(
                    "quick-menu-backdrop",
                    false,
                    |view, cx| view.close_quick_menu(cx),
                    cx,
                ))
            })
            .when(self.about_open, |d| {
                d.child(app_menu::about(self.disc.as_ref(), cx))
            })
            .when_some(self.os_search.as_ref(), |d, state| {
                d.child(opensubtitles_dialog::dialog(state, cx))
            })
            .when_some(self.song_menu.as_ref(), |d, menu| {
                let model = SongMenuModel {
                    can_play: self.source.is_none(),
                    more_after: self.album_from(&menu.song, false).len() > 1,
                    album_has_more: self.whole_album(&menu.song).len() > 1,
                    plays: self
                        .play_stats
                        .get(&menu.song.artist, &menu.song.album, &menu.song.track.title)
                        .map_or(0, |p| p.count),
                };
                d.child(
                    overlay::backdrop(
                        "song-menu-backdrop",
                        false,
                        |view, cx| view.close_song_menu(cx),
                        cx,
                    )
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(|view, _, _, cx| {
                            view.close_song_menu(cx);
                            cx.stop_propagation();
                        }),
                    ),
                )
                .child(song_menu::menu(menu, model, cx))
            })
            .when_some(self.art_menu.as_ref(), |d, menu| {
                d.child(
                    overlay::backdrop(
                        "art-menu-backdrop",
                        false,
                        |view, cx| view.close_art_menu(cx),
                        cx,
                    )
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(|view, _, _, cx| {
                            view.close_art_menu(cx);
                            cx.stop_propagation();
                        }),
                    ),
                )
                .child(art_menu::menu(menu, cx))
            })
            .when_some(self.tag_editor.as_ref(), |d, editor| {
                let focused = editor.focus.iter().position(|f| f.is_focused(window));
                d.child(tag_editor::dialog(editor, focused, cx))
            })
            .when_some(self.video_item_menu.as_ref(), |d, menu| {
                d.child(
                    overlay::backdrop(
                        "video-item-menu-backdrop",
                        false,
                        |view, cx| view.close_video_item_menu(cx),
                        cx,
                    )
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(|view, _, _, cx| {
                            view.close_video_item_menu(cx);
                            cx.stop_propagation();
                        }),
                    ),
                )
                .child(video_details::menu(menu, cx))
            })
            .when_some(self.details_editor.as_ref(), |d, editor| {
                let focused = editor.focus.iter().position(|f| f.is_focused(window));
                d.child(video_details::dialog(editor, focused, cx))
            })
            .when_some(self.resume_prompt.as_ref(), |d, session| {
                d.child(resume_prompt::dialog(session, cx))
            })
            // Highlights the window while files are dragged over it.
            .child(drop_prompt::drop_target())
            .when_some(self.drop_prompt.as_ref(), |d, prompt| {
                d.child(drop_prompt::dialog(prompt, cx))
            })
            .when_some(self.play_prompt.as_ref(), |d, choice| {
                let playing = if choice.is_song() {
                    self.song.as_ref().map(|s| s.track.title.clone())
                } else {
                    self.source.is_some().then(|| self.now_playing_title())
                };
                d.child(play_prompt::dialog(choice, playing, cx))
            })
            .when_some(self.insert_prompt.as_ref(), |d, media| {
                d.child(insert_prompt::dialog(media, cx))
            })
            .when(self.update_prompt && self.update_state.has_dialog(), |d| {
                d.child(update_prompt::dialog(&self.update_state, &self.install, cx))
            })
            .when_some(self.unlock.as_ref(), |d, state| {
                d.child(unlock::dialog(state, cx))
            })
            .when_some(self.disc_picker.as_ref(), |d, picker| {
                let model = PickerModel {
                    picker,
                    probes: &self.disc_probes,
                    playing: self.source.as_ref(),
                    resume: self.picker_resume_points(),
                };
                d.child(disc_picker::dialog(model, cx))
            })
            .when_some(self.add_key.as_ref(), |d, state| {
                d.child(add_key::dialog(state, cx))
            })
            .when_some(self.playlist_picker.as_ref(), |d, picker| {
                d.child(
                    overlay::backdrop(
                        "playlist-picker-backdrop",
                        false,
                        |view, cx| view.close_playlist_picker(cx),
                        cx,
                    )
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(|view, _, _, cx| {
                            view.close_playlist_picker(cx);
                            cx.stop_propagation();
                        }),
                    ),
                )
                .child(playlist_ui::picker(picker, &self.playlists, cx))
            })
            .when_some(self.playlist_item_menu.as_ref(), |d, menu| {
                let count = self.open_playlist_len();
                d.child(
                    overlay::backdrop(
                        "playlist-item-menu-backdrop",
                        false,
                        |view, cx| view.close_playlist_item_menu(cx),
                        cx,
                    )
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(|view, _, _, cx| {
                            view.close_playlist_item_menu(cx);
                            cx.stop_propagation();
                        }),
                    ),
                )
                .child(playlist_ui::item_menu(menu, count, cx))
            })
            .when_some(self.playlist_name.as_ref(), |d, state| {
                d.child(playlist_ui::name_dialog(state, cx))
            })
            .when_some(self.chapter_dialog.as_ref(), |d, state| {
                d.child(chapter_dialog::dialog(state, cx))
            })
    }
}

/// `h:mm:ss`.
/// `d` as "12:03", or "1:02:13" from an hour.
fn short_time(d: Duration) -> String {
    let s = d.as_secs();
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
    } else {
        format!("{}:{:02}", s / 60, s % 60)
    }
}

/// "Once", "3 times".
fn plays_text(n: u32) -> String {
    if n == 1 {
        t!("card.once").into_owned()
    } else {
        t!("card.times", n = n).into_owned()
    }
}

/// When something was played (Unix seconds): today, yesterday, or how many
/// days ago.
fn played_when(at: u64) -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    match now.saturating_sub(at) / 86_400 {
        0 => t!("common.today").into_owned(),
        1 => t!("common.yesterday").into_owned(),
        n => t!("common.days_ago", n = n).into_owned(),
    }
}

pub(super) fn format_time(d: Duration) -> String {
    let s = d.as_secs();
    format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
}

fn display_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string())
}

fn plane_index(plane: Plane) -> usize {
    match plane {
        Plane::Pg => 0,
        Plane::Ig => 1,
    }
}

/// A decoded frame, ready to draw, and the shape to draw it at.
#[derive(Clone)]
struct VideoImage {
    image: Arc<RenderImage>,
    /// Width ÷ height (see [`bloom_media::VideoFrame::aspect`]).
    aspect: f32,
}

/// Where a picture `aspect` wide (width ÷ height) goes in `area`: as large
/// as fits, centred. `(x, y, w, h)`.
fn fit_shape((aw, ah): (f32, f32), aspect: f32) -> (f32, f32, f32, f32) {
    if !(aspect.is_finite() && aspect > 0.0) || aw <= 0.0 || ah <= 0.0 {
        return (0.0, 0.0, aw.max(0.0), ah.max(0.0));
    }
    let (w, h) = if aw / ah > aspect {
        (ah * aspect, ah)
    } else {
        (aw, aw / aspect)
    };
    ((aw - w) / 2.0, (ah - h) / 2.0, w, h)
}

/// The Videos page's pictures, by the file of each film and episode: its
/// still (episodes) and poster (a film's, or an episode's show's). Made
/// again when the library changes.
struct ArtIndex {
    library: Arc<crate::videos::Library>,
    art: HashMap<PathBuf, (Option<PathBuf>, Option<PathBuf>)>,
}

impl ArtIndex {
    fn of(library: Arc<crate::videos::Library>) -> Self {
        let mut art = HashMap::new();
        for show in &library.shows {
            for episode in show.seasons.iter().flat_map(|s| &s.episodes) {
                // The first show with it, if more than one has.
                art.entry(episode.path.clone())
                    .or_insert_with(|| (episode.still.clone(), show.poster.clone()));
            }
        }
        // A film's poster comes first.
        for film in &library.films {
            art.insert(film.path.clone(), (None, film.poster.clone()));
        }
        Self { library, art }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pictures_keep_their_shape() {
        // 16:9 fills a 16:9 area.
        assert_eq!(
            fit_shape((1600.0, 900.0), 16.0 / 9.0),
            (0.0, 0.0, 1600.0, 900.0)
        );
        // 4:3 SD is pillarboxed.
        assert_eq!(
            fit_shape((1600.0, 900.0), 4.0 / 3.0),
            (200.0, 0.0, 1200.0, 900.0)
        );
        // Scope (2.39:1) is letterboxed.
        let (x, y, w, h) = fit_shape((1600.0, 900.0), 2.4);
        assert_eq!((x, w), (0.0, 1600.0));
        assert!((h - 1600.0 / 2.4).abs() < 0.01 && (y - (900.0 - h) / 2.0).abs() < 0.01);
        // No shape known: the whole area.
        assert_eq!(
            fit_shape((1600.0, 900.0), f32::NAN),
            (0.0, 0.0, 1600.0, 900.0)
        );
    }

    fn track(name: &str) -> TrackEntry {
        TrackEntry {
            path: PathBuf::from(format!("/music/{name}.flac")),
            title: name.into(),
            number: None,
            disc: None,
            duration_ms: 0,
            artist: None,
        }
    }

    fn album(key: &str, tracks: &[&str]) -> AlbumEntry {
        AlbumEntry {
            key: key.into(),
            title: key.into(),
            artist: "Artist".into(),
            artist_key: "artist".into(),
            title_sort: key.into(),
            artist_sort: "artist".into(),
            year: None,
            tracks: tracks.len(),
            added: 0,
            cover: None,
            custom_art: false,
            sample: PathBuf::new(),
            track_list: tracks.iter().map(|t| track(t)).collect(),
        }
    }

    fn chosen(name: &str, from_album: bool) -> SongChoice {
        SongChoice {
            track: track(name),
            artist: "Artist".into(),
            album: "x".into(),
            cover: None,
            album_key: None,
            from_album,
        }
    }

    #[test]
    fn queued_items_are_kept_as_they_were() {
        let song = SongChoice {
            album_key: Some("veni".into()),
            ..chosen("Main Offender", true)
        };
        let back = SongChoice::from_saved(song.to_saved());
        assert_eq!(back.track, song.track);
        assert_eq!(
            (back.artist, back.album, back.album_key, back.from_album),
            (song.artist, song.album, song.album_key, true)
        );
        for start in [
            StartMode::FirstPlay,
            StartMode::TopMenu,
            StartMode::Title(3),
        ] {
            let video = VideoChoice {
                path: "/films/heat".into(),
                start,
                title: "Heat".into(),
                from_playlist: false,
            };
            let back = VideoChoice::from_saved(video.to_saved());
            assert_eq!(
                (back.path, back.start, back.title),
                (video.path, start, video.title)
            );
        }
    }

    #[test]
    fn the_rest_of_the_album_plays_next() {
        let titles = |q: &std::collections::VecDeque<SongChoice>| {
            q.iter().map(|s| s.track.title.clone()).collect::<Vec<_>>()
        };
        let a = album("a", &["a1", "a2", "a3", "a4"]);
        // Songs queued by choice stay, after the album; the rest of an
        // album played before makes way.
        let queued = [chosen("mine", false), chosen("b3", true)]
            .into_iter()
            .collect();
        let queue = album_queue(&a, Path::new("/music/a2.flac"), queued);
        assert_eq!(titles(&queue), ["a3", "a4", "mine"]);
        assert!(queue[0].from_album && !queue[2].from_album);
        // The last track: nothing more of the album.
        let queue = album_queue(&a, Path::new("/music/a4.flac"), Default::default());
        assert!(queue.is_empty());
    }

    #[test]
    fn a_film_ends_near_the_end_of_a_feature() {
        let at = |playlist, mins: u64, secs: u64| PlaybackPosition {
            title: 1,
            playlist,
            time: Duration::from_secs(mins * 60 + secs),
        };
        let film = Duration::from_secs(2 * 3600);
        assert!(near_film_end(800, film, at(800, 119, 10)), "in the credits");
        assert!(!near_film_end(800, film, at(800, 100, 0)), "still watching");
        assert!(
            !near_film_end(800, film, at(801, 119, 30)),
            "another playlist"
        );
        // A trailer or extra isn't a film.
        let trailer = Duration::from_secs(150);
        assert!(!near_film_end(5, trailer, at(5, 2, 20)));
    }
}

/// The sleep timer.
#[derive(Debug, Clone, Copy)]
struct SleepTimer {
    minutes: u32,
    ends: Instant,
}

/// How often the sleep timer looks at the time.
const SLEEP_TICK: Duration = Duration::from_millis(250);
/// The sleep timer fades the sound out over its last this long.
const SLEEP_FADE: Duration = Duration::from_secs(30);
/// Playing backwards stops this near the start.
const REVERSE_START: Duration = Duration::from_millis(250);

/// `speed` to the Speed slider's steps, within its range.
fn snap_speed(speed: f32) -> f32 {
    let speed = speed.clamp(bloom_media::MIN_SPEED, bloom_media::MAX_SPEED);
    (speed / media_menu::SPEED_STEP).round() * media_menu::SPEED_STEP
}
