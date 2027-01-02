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

use super::a11y::RowClick;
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
use super::file_actions;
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
use super::opensubtitles_dialog::{self, SearchState, Status as SearchStatus};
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
use super::text_field::{Edit, TextField};
use super::theme::{self, colors};
use super::title_bar::{self, SidebarToggle};
use super::unlock::{self, Unlock};
use super::update_prompt::{self, UpdateState};
use super::video_card::{self, VideoCard};
use super::video_details::{
    self, DetailsEditor, Field as DetailsField, ItemMenu, Target as DetailsTarget,
};
use super::video_menu::ChapterChoice;
use super::video_menu::{self, Delay, VideoMenuModel, VideoSub};
use super::videos::{self, VideosModel, VideosTab};
use super::*;
use super::{insert_prompt, play_prompt};
use crate::audio_cd::{self, AudioCd, TrackCheck};
use crate::config::{
    AlbumSort, ArtistSort, AutoHide, ClickAction, Config, Decryption, DoubleClickAction,
    HistoryExclusion, HorizontalScrollAction, Language, MusicLayout, MusicView, PlayOnInsert,
    ReduceMotion, RestartPlayback, SKIP_SECS, ScrollAction, SkipIntros, SongSort, TextSize, Theme,
    UnlockDrive, VideoSort, WhilePlaying,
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
use crate::videos::ratings::{Rated, Ratings};
use crate::{bdplus, keys};
use bloom_media::intro::Span as IntroSpan;
use intros::EpisodeIntro;

mod accounts;
mod audio_tracks;
mod cd;
mod cd_import;
mod chapters;
mod choices;
mod choosing;
mod delays;
mod disc_drives;
mod disc_menus;
mod engine_events;
mod file_drops;
mod hide_trash;
mod history_settings;
mod input;
mod intros;
mod keys_devices;
mod library_settings;
mod music_library;
mod picture_in_picture;
mod playlist_actions;
mod preferences;
mod queue;
mod recent_home;
mod render;
mod seek_bar;
mod shortcut_editing;
mod song_playback;
mod song_selection;
mod subtitles;
mod tag_editing;
mod transport;
mod update_check;
mod video_library;
mod video_surface;
mod windowing;
use choices::*;
pub(super) use choices::{PlayChoice, SongChoice, VideoChoice};
pub(super) use delays::format_delay;

/// Blu-ray graphics planes use 1920x1080 coordinates whatever the video's resolution.
const FRAME_W: f32 = 1920.0;
const FRAME_H: f32 = 1080.0;
const HEADER_H: f32 = 36.0;
/// A single click on the film waits this long before toggling pause, in case it turns into a
/// double-click (fullscreen). Any longer and the click starts to feel laggy.
const CLICK_WAIT: Duration = Duration::from_millis(250);
/// Matches gpui's double-click interval on Linux.
const DOUBLE_CLICK: Duration = Duration::from_millis(400);
/// A touchpad produces pixel deltas; this many pixels count as one wheel notch.
const SCROLL_STEP_PX: f32 = 40.0;
/// On the slider's 0..=1 scale.
const SCROLL_VOLUME_STEP: f32 = 0.05;

const LOAD_CHECK: Duration = Duration::from_secs(5);
/// If the engine has said nothing for this long and there's still nothing on screen, assume the
/// drive or disc has hung. Even a BD-J disc spinning up Java opens well within this.
const NOT_RESPONDING: Duration = Duration::from_secs(60);
/// Mirrors the engine: Previous Chapter restarts the current chapter after this much of it has
/// played, otherwise it goes to the one before.
const RESTART_CHAPTER_AFTER: Duration = Duration::from_secs(3);
/// Next Chapter ignores a chapter starting this close to now (we probably just seeked to it). An
/// added chapter this close to one of the video's own counts as a duplicate.
const CHAPTER_SLACK: Duration = Duration::from_secs(1);
const SESSION_SAVE_INTERVAL: Duration = Duration::from_secs(5);

/// Subtitles are lifted clear of the controller, and optionally kept within a height.
#[derive(Clone, Copy)]
struct OverlayPlacement {
    frame: framing::Rect,
    lift: f32,
    keep_within: Option<f32>,
}

/// Time constant in seconds.
const CROP_EASE: f32 = 0.12;

struct OverlayLayer {
    image: Arc<RenderImage>,
    x: u16,
    y: u16,
    w: u16,
    h: u16,
}

/// In window coordinates.
#[derive(Clone, Copy, Default)]
struct FrameRect {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}

impl FrameRect {
    /// Returns `None` when `pos` is outside the frame.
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
    /// 1-based, as libbluray numbers them.
    audio_stream: Option<u32>,
    pg_stream: Option<u32>,
    pg_enabled: bool,
    /// 0-based. Stays `None` until the disc reports it.
    angle: Option<u32>,
}

/// A folder holding several discs, such as a box set, waiting for the user to pick one.
struct DiscChoice {
    root: PathBuf,
    discs: Vec<PathBuf>,
    start: StartMode,
}

struct SecondaryAudio {
    name: String,
    /// Kept so the mix can be restored on resume.
    path: PathBuf,
    /// Linear: 1.0 leaves the file as recorded.
    gain: f32,
    offset_ms: i64,
}

pub struct PlayerView {
    config: Config,
    /// `None` when there's no config directory, in which case nothing is saved.
    config_path: Option<PathBuf>,
    /// Used by "Restart playback".
    session_path: Option<PathBuf>,
    recent: Recent,
    recent_path: Option<PathBuf>,
    /// `playlist.chapters` holds both the disc's chapters and these.
    user_chapters: UserChapters,
    user_chapters_path: Option<PathBuf>,
    own_chapters: Vec<Duration>,
    /// Added chapters are stored against the file's fingerprint, so a renamed or moved file keeps
    /// them.
    file_fingerprint: Option<(PathBuf, String)>,
    chapter_dialog: Option<ChapterDialog>,
    recent_songs: RecentSongs,
    recent_songs_path: Option<PathBuf>,
    /// `None` until the user picks a tab; until then the tab with the newest item is shown.
    recent_tab: Option<RecentTab>,
    recent_confirm: bool,
    /// `videos_scanning` stays true while TheTVDB lookups are still going.
    videos: Arc<crate::videos::Library>,
    videos_scanning: bool,
    _videos_scan: Option<Task<()>>,
    videos_tab: VideosTab,
    /// Keyed by [`Show::override_key`](crate::videos::Show).
    videos_show: Option<String>,
    videos_season: Option<u32>,
    /// Lets the Recent page tell which discs are still in a drive.
    loaded_discs: Vec<DriveMedia>,
    /// `None` while counting.
    video_types: Option<BTreeMap<String, usize>>,
    _video_count: Option<Task<()>>,
    /// `None` when the settings panel is closed.
    settings: Option<SettingsPage>,
    /// Where the menu was opened.
    video_menu: Option<Point<Pixels>>,
    video_sub: VideoSub,
    /// `None` until the engine has listed them.
    disc_titles: Option<Vec<DiscTitle>>,
    aspect_ratio: AspectRatio,
    crop_mode: CropMode,
    /// `shown_crop` eases towards the wanted crop rather than jumping.
    auto_crop: AutoCrop,
    shown_crop: Crop,
    crop_moved: Option<Instant>,
    /// Width ÷ height.
    last_aspect: f32,
    /// Cached on each render. In fullscreen the header floats over the video instead of taking
    /// space from it.
    fullscreen: bool,
    /// Reveals the header in fullscreen.
    pointer_at_top: bool,
    about_open: bool,
    /// This decides which update method is used.
    install: crate::updates::Install,
    update_state: UpdateState,
    update_prompt: bool,
    advanced_open: std::collections::HashSet<SettingsPage>,
    /// The number counts animations, so a timer left over from an earlier one can tell it's stale.
    advanced_animation: Option<(SettingsPage, u32)>,
    _advanced_timer: Option<Task<()>>,
    reset_confirm: bool,
    trash_confirm: Option<file_actions::TrashConfirm>,
    /// Filled in while drawing, so drags can be mapped to values.
    slider_bounds: settings::SliderBounds,
    slider_drag: Option<settings::SliderDrag>,
    open_select: Option<&'static str>,
    keys: KeysState,
    privacy: PrivacyState,
    pub(super) subtitle_font: AutocompleteState,
    /// Shared by Settings → Audio (folder field) and Settings → Integrations (ListenBrainz token,
    /// Libre.fm sign-in).
    integrations: IntegrationsState,
    /// Dropping the task abandons the sign-in.
    _librefm_link: Option<Task<()>>,
    scrobbler: Scrobbler,
    skip_fields: SkipFields,
    shortcut_editor: Option<ShortcutEditor>,
    /// Leftover scroll that hasn't added up to a whole step yet, per axis.
    scroll_steps: (f32, f32),
    /// See `toggle_select` for why this is needed.
    select_closed: Option<(&'static str, Instant)>,
    /// Only used when "Restart playback" is set to Ask.
    resume_prompt: Option<Session>,
    /// Only used when "Play disc on insert" is set to Ask.
    insert_prompt: Option<DriveMedia>,
    _insert_watch: Task<()>,
    /// `None` unless playing from a physical drive.
    drive: Option<DriveMedia>,
    /// For 4K discs, through MakeMKV.
    unlock: Option<Unlock>,
    /// If a disc still won't decrypt after MakeMKV has unlocked its drive, unlocking again won't
    /// help, so we remember which drives have been tried.
    unlock_tried: std::collections::HashSet<PathBuf>,
    unlock_resume: Option<(PathBuf, StartMode)>,
    /// Learned when the region is set to Automatic and a disc turns out to need a particular one.
    disc_regions: DiscRegions,
    disc_regions_path: Option<PathBuf>,
    play_stats: PlayStats,
    play_stats_path: Option<PathBuf>,
    /// `queues_saved` is what was last written (minus the song position), so unchanged queues
    /// aren't rewritten.
    queues_path: Option<PathBuf>,
    queues_saved: String,
    /// After a region warning, Bloom retries the disc in other regions; this tracks which have been
    /// tried.
    region_tries: Option<(String, Vec<Region>)>,
    /// If the same disc goes back into the same drive, playback resumes from here.
    removed: Option<(DriveMedia, PlaybackPosition)>,
    disc_picker: Option<DiscPicker>,
    /// Shown on top of the disc picker.
    add_key: Option<AddKeyState>,
    playlists: Playlists,
    playlists_path: Option<PathBuf>,
    /// Holding this keeps the pictures loaded by [`super::image_cache::cached_img`] alive.
    _pictures: Entity<Pictures>,
    /// Made on first draw. See [`PageView`] for why they're separate views.
    page_view: Option<Entity<PageView>>,
    song_bar: Option<Entity<SongBar>>,
    /// Tracks whether files listed on the Home and Recent pages still exist.
    presence: Presence,
    /// The Audio CD page shows the first CD. `cds_reading` holds the drives whose disc is still
    /// being read.
    audio_cds: Vec<AudioCd>,
    cds_reading: std::collections::HashSet<PathBuf>,
    /// Set after the first look at the drives. Discs found after that were inserted while Bloom was
    /// open, so they get shown once read.
    cds_looked: bool,
    /// Also holds the dialog asking which library folder to import to.
    cd_import: Option<CdImport>,
    /// See [`crate::cd_waveforms`].
    cd_waveforms: HashMap<String, crate::cd_waveforms::DiscWaveforms>,
    /// Only runs while the drive is otherwise idle.
    cd_measuring: Option<CdMeasuring>,
    /// Not retried until the disc is reinserted.
    cd_measure_failed: BTreeSet<String>,
    cd_song_opening: Option<PathBuf>,
    cd_folder_dialog: bool,
    /// `cd_anchor` is where a Shift-click selection starts.
    cd_selected: BTreeSet<usize>,
    cd_anchor: Option<usize>,
    cd_menu: Option<CdMenu>,
    /// Held until the user picks a folder.
    cd_import_tracks: Vec<usize>,
    /// See [`ArtIndex`].
    art_index: RefCell<Option<ArtIndex>>,
    /// A playlist write that finishes late checks these and gives up rather than overwrite a newer
    /// one.
    playlists_changes: u64,
    playlists_written: Arc<std::sync::Mutex<u64>>,
    playlists_tab: PlaylistKind,
    playlist_open: Option<u64>,
    /// Set while the delete confirmation is showing.
    playlist_confirm_delete: bool,
    playlist_picker: Option<PlaylistPicker>,
    playlist_item_menu: Option<PlaylistItemMenu>,
    playlist_name: Option<NameDialog>,
    /// Frames grabbed from played files that have no artwork of their own. `frames_tried` stops us
    /// grabbing again, and the history generation makes clearing history forget them.
    played_frames: HashMap<PathBuf, PathBuf>,
    frames_tried: std::collections::HashSet<PathBuf>,
    frames_era: u64,
    disc_probes: Probes,
    position: Option<PlaybackPosition>,
    playlist: Option<PlaylistInfo>,
    paused: bool,
    pub(super) controls: ControlsState,
    /// Settings → Interface → "Start in compact mode" only sets the initial value.
    compact_controls: bool,
    /// Compared before setting, so the title is only pushed to the window when it changes.
    shown_title: String,
    /// Saving happens shortly after the window stops changing, and only with "Remember size and
    /// position" on.
    _bounds: Subscription,
    _window_save: Option<Task<()>>,
    /// "Keep on top" only works on X11.
    on_x11: bool,
    /// The last value sent to the window manager, so we don't repeat ourselves.
    kept_above: Option<bool>,
    /// `fit_to` is worked out from the next frame and applied on the next draw.
    fit_next_frame: bool,
    fit_to: Option<(f32, f32)>,
    _controls_timer: Option<Task<()>>,
    /// 0..=1 along the bar.
    seek_hover: Option<f32>,
    previews: Option<SeekPreviews>,
    /// Refreshed whenever Settings opens.
    audio_devices: Vec<AudioDevice>,
    /// Shared with the video pipeline: HDR, hardware decoding, the size frames are drawn at and
    /// the audio delay.
    video_control: Arc<VideoControl>,
    /// The audio delay chosen from the menu (or its shortcuts) for what's playing, in ms; `None`
    /// keeps Settings → Audio → "Audio delay".
    audio_delay: Option<i64>,
    /// How much later than their own times subtitles show, in ms (negative: earlier).
    subtitle_delay_ms: i64,
    /// Used to restore the window after picture-in-picture. `None` while Bloom is in the tray.
    main_window: Option<AnyWindowHandle>,
    /// Only exists while "Minimise to tray on close" is on.
    tray: Option<Tray>,
    /// `tray_bounds` remembers where the window was, so it reopens in the same place.
    in_tray: bool,
    /// Created lazily, the first time a notification is shown.
    notifier: Option<Notifier>,
    tray_bounds: Option<gpui::WindowBounds>,
    /// Media commands from the desktop and the tray arrive here.
    media_tx: async_channel::Sender<MediaCommand>,
    pip: Option<WindowHandle<MiniPlayer>>,
    /// Needs layer-shell support from the compositor.
    pip_supported: bool,
    /// `pip_screen` is the size as gpui reports it.
    pip_display: Option<gpui::DisplayId>,
    pip_screen: Size<Pixels>,
    /// Without overlays; screenshots use it.
    on_screen: Option<(Arc<RenderImage>, i64)>,
    notice: Option<SharedString>,
    _notice_timer: Option<Task<()>>,
    volume_drag: bool,
    /// 1.0 is normal speed. It carries over from one video to the next.
    speed: f32,
    speed_drag: bool,
    speed_bounds: Rc<Cell<Option<gpui::Bounds<Pixels>>>>,
    reverse: bool,
    /// Bumping `sleep_generation` stops the old timer's ticks.
    sleep: Option<SleepTimer>,
    sleep_generation: u64,
    /// Runs from 1 (full volume) down to 0.
    sleep_fade: f32,
    streams: Streams,
    external_subs: Option<ExternalSubtitles>,
    external_active: bool,
    media_menu: Option<(MediaAnchor, MediaTab)>,
    /// Drives the tab slide animation; the counter tells one switch from the next.
    media_transition: Option<(MediaTab, usize)>,
    secondary: Option<SecondaryAudio>,
    os_search: Option<SearchState>,
    song_menu: Option<SongMenu>,
    /// `song_anchor` is where a Shift-click selection starts.
    song_selected: music::Selected,
    song_anchor: Option<PathBuf>,
    art_menu: Option<ArtMenu>,
    tag_editor: Option<TagEditor>,
    /// Controls for anything in this mask are greyed out and refused.
    blocked: UoMask,
    /// Set when a dialog with a text field closes, so focus returns to the player on the next
    /// render.
    refocus_player: bool,
    /// Applied once the disc reports its tracks, when resuming.
    pending_subtitles: Option<SavedSubtitles>,
    /// Same idea as `pending_subtitles`, for the audio track.
    pending_audio: Option<SavedAudio>,
    /// Carries the saved mix, if this is a restore.
    loading_secondary: Option<SavedSecondary>,
    /// External subtitles need a finer clock than the engine's position updates, so we extrapolate
    /// from the last report.
    clock: Option<(Duration, Instant)>,
    /// Written during paint.
    volume_bounds: Rc<Cell<Option<gpui::Bounds<Pixels>>>>,
    /// Written while drawing the controller.
    seek_bounds: Rc<Cell<Option<gpui::Bounds<Pixels>>>>,
    sidebar: SidebarToggle,
    /// The rail opens by itself when playback stops and closes when it starts, so we need to know
    /// what the last frame saw.
    idle: Option<bool>,
    sidebar_item: SidebarItem,
    /// Changes every frame while the rail slides.
    rail_space: f32,
    quick_menu: Option<QuickMenu>,
    session_saved: Instant,
    _quit: Subscription,
    /// Only matters for the "System" theme.
    appearance: gpui::WindowAppearance,
    _appearance: Subscription,
    /// Remembers that we did the pausing, so playback resumes when the window comes back.
    paused_while_hidden: bool,
    _visibility: Subscription,
    _activation: Subscription,
    /// Once the main window has lost focus with the mini-player open, its return (e.g. from the
    /// dock) closes the mini-player.
    main_left_for_pip: bool,
    /// Shown briefly as a toast.
    key_toast: Option<KeyToast>,
    _key_toast_timer: Option<Task<()>>,
    /// The engine confirms the change later, so the next press continues from what we chose rather
    /// than what it last reported. The name is for the toast.
    cycled_subtitles: Option<(SubtitlePick, SharedString, Instant)>,
    cycled_audio: Option<(SharedString, Instant)>,
    _keystrokes: Subscription,
    /// Media keys, panel media controls and screen inhibit.
    desktop: Desktop,
    _media_commands: Task<()>,
    _other_players: Task<()>,
    /// Used to pause music gently when another program starts playing.
    fade: Option<Task<()>>,
    /// `music` is the library's latest snapshot of albums and artists.
    library: Library,
    music: Arc<Snapshot>,
    library_status: LibraryStatus,
    /// Artists are matched by name, albums by title.
    music_search: String,
    music_search_field: TextField,
    music_search_focus: FocusHandle,
    videos_search: String,
    videos_search_field: TextField,
    videos_search_focus: FocusHandle,
    videos_scroll: UniformListScrollHandle,
    videos_bar: super::scrollbar::Bar,
    videos_show_bar: super::scrollbar::Bar,
    /// `None` means every genre.
    films_genre: Option<String>,
    shows_genre: Option<String>,
    videos_show_scroll: gpui::ScrollHandle,
    /// Keeps a touchpad fling going after the fingers lift.
    videos_inertia: Inertia,
    /// The user's corrections to the Videos page.
    video_overrides: Overrides,
    /// Your star ratings of films, shows and episodes.
    video_ratings: Arc<Ratings>,
    video_item_menu: Option<ItemMenu>,
    details_editor: Option<DetailsEditor>,
    /// Cached with the key it was built for, and rebuilt only when that key changes.
    music_order: Option<(MusicOrderKey, Arc<[usize]>)>,
    /// Paired with the snapshot it was built from.
    music_songs: Option<(usize, Arc<[music::SongRef]>)>,
    /// Includes the picture animating to or from the artist page.
    music_nav: music::MusicNav,
    /// Never plays alongside a film.
    song: Option<Song>,
    song_queue: std::collections::VecDeque<SongChoice>,
    video_queue: std::collections::VecDeque<VideoChoice>,
    /// Waits for "Play now" or "Add to queue" when Settings → Playback → "When something is
    /// playing" is Ask.
    play_prompt: Option<PlayChoice>,
    drop_prompt: Option<DropPrompt>,
    queue_open: bool,
    queue_scroll: QueueScroll,
    /// See [`Self::watch_for_film_end`].
    film_ending: Option<u32>,
    /// The playing episode's intro, once found.
    intro: Option<EpisodeIntro>,
    /// "Skip Intro" is showing.
    intro_button: bool,
    /// When the intro was last skipped (for the shortcut's toast).
    intro_skipped: Option<Instant>,
    _intro_search: Option<Task<()>>,
    _song_ticker: Option<Task<()>>,
    /// Bumped with each track request; a track whose request has been overtaken by the time it
    /// opens is dropped.
    song_request: u64,
    _library_events: Task<()>,
    /// Only used for the "System" choices.
    desktop_prefs: crate::desktop_prefs::DesktopPrefs,
    _desktop_prefs: Task<()>,
    /// While it has focus, Space and Enter activate it.
    keyboard_focus: Option<FocusHandle>,
    focus: FocusHandle,
    engine: Option<Engine>,
    _events: Option<Task<()>>,
    /// Lets us tell a disc that's slow to load from a drive that has stopped answering.
    engine_heard: Instant,
    _load_watch: Option<Task<()>>,
    _frames: Option<Task<()>>,
    file_subs: FileSubtitles,
    _file_subs: Option<Task<()>>,
    /// Shown against `pts_clock`.
    frames: FrameQueue<VideoImage>,
    /// Driven by audio.
    pts_clock: Option<PtsClock>,
    refresh: Refresh,
    /// Whether the last render asked for another frame.
    animating: bool,
    source: Option<PathBuf>,
    choice: Option<DiscChoice>,
    disc: Option<DiscInfo>,
    nav: NavState,
    error: Option<SharedString>,
    overlays: [Option<OverlayLayer>; 2],
    frame: FrameRect,
    last_mouse: Option<(u16, u16)>,
    hover: HoverFilter,
    /// Fires once the pointer has rested.
    _hover_timer: Option<Task<()>>,
    /// Held back in case it's the first half of a double-click. Dropping the task cancels it.
    click_pending: Option<Task<()>>,
    /// Lets a slow double-click undo the pause toggle its first click already made.
    click_toggled: Option<Instant>,
}

/// Waveforms being measured for an audio CD; see [`PlayerView::sync_cd_waveforms`].
struct CdMeasuring {
    device: PathBuf,
    disc_id: String,
    cancel: Arc<AtomicBool>,
    _task: Task<()>,
}

/// Everything [`import_cd`] needs for one import.
struct CdImportJob {
    device: PathBuf,
    toc: bloom_media::cd::Toc,
    plan: audio_cd::Import,
    /// Indexes into the disc's tracks.
    tracks: Vec<usize>,
    secure: bool,
    format: bloom_media::cd::AudioFormat,
    /// `None` until it's been found for this drive.
    known_offset: Option<i32>,
    silent_tracks: crate::config::CdSilentTracks,
    /// Title for a run of silent tracks combined into one.
    silence_title: String,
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
            config.audio.ignore_duplicates,
            config.audio.download_art,
            library_tx,
        );
        let _library_events = cx.spawn(async move |this, cx| {
            while let Ok(first) = library_rx.recv().await {
                // Library events can pile up; only the newest of each kind matters.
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
        // Not tied to the window, so they keep working while it's in the tray.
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
        // Saved on quit so "Restart playback" can pick up from here.
        let _quit = cx.on_app_quit(|view, _| {
            view.save_session();
            view.save_queues_now();
            async {}
        });
        let video_control = VideoControl::new(config.video.hdr(), config.video.hardware_decoding);
        video_control.set_upscaling(config.video.sd_upscaling.for_video());
        video_control.set_audio_delay(config.audio.delay_ms);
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
                token_field: TextField::default(),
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
            audio_delay: None,
            subtitle_delay_ms: 0,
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
            music_search_field: TextField::default(),
            music_search_focus: cx.focus_handle(),
            videos_search: String::new(),
            videos_search_field: TextField::default(),
            videos_search_focus: cx.focus_handle(),
            videos_scroll: UniformListScrollHandle::new(),
            videos_bar: Default::default(),
            videos_show_bar: Default::default(),
            films_genre: None,
            shows_genre: None,
            videos_show_scroll: gpui::ScrollHandle::new(),
            videos_inertia: Inertia::default(),
            video_overrides: Overrides::default(),
            video_ratings: Arc::default(),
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
            intro: None,
            intro_button: false,
            intro_skipped: None,
            _intro_search: None,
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

    /// Handles discs, ISOs, disc folders and folders of several discs. A folder with more than one
    /// disc shows a chooser instead of playing.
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

    fn start(&mut self, source: PathBuf, start: StartMode, cx: &mut Context<Self>) {
        self.stop_song(cx);
        self.reset(cx);
        // "Resize window to fit video" resizes to the first frame.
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
        // Frames arrive about 100 ms early. If the UI falls far behind they're dropped rather than
        // queued.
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
                // Speed carries over to the next video; playing backwards doesn't.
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
        // Track choices are restored on resume and whenever a file plays again. They're applied
        // once the main title's tracks arrive, because a disc reports its intro clips' tracks first
        // and those would use the choice up.
        let restore = (resuming || is_media_file(&source)) && self.remembers_choices(&source);
        if restore {
            self.restore_subtitles(&source, cx);
            self.restore_audio(&source);
        }
        if self.config.subtitles.find_files && is_media_file(&source) {
            // Don't let a found subtitle file override a choice being restored.
            let restoring = restore && self.recent.subtitles(&source).is_some();
            self.find_subtitles_beside(&source, !restoring, cx);
        }
        if is_media_file(&source) {
            self.fingerprint_file(&source, cx);
        }
        self.find_intro(&source, cx);
        self.restore_framing(&source);
        self.drive = drive;
        self.removed = None;
        self.source = Some(source);
        self.save_session();
        cx.notify();
    }

    /// Shows "not responding" instead of "Loading" for ever when the engine has gone quiet for
    /// [`NOT_RESPONDING`] with nothing on screen. Returns false once there's nothing left to watch.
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

    fn playing_file(&self) -> bool {
        self.source.as_deref().is_some_and(is_media_file)
    }

    fn has_picture(&self) -> bool {
        !self.frames.is_empty() || self.overlays.iter().any(Option::is_some)
    }

    /// True when a disc menu is showing: the Top Menu title, or an interactive menu (such as a
    /// pop-up) over the film.
    fn in_menu(&self) -> bool {
        self.nav.menu_active || self.nav.title == Some(0)
    }

    pub(super) fn toggle_select(&mut self, id: &'static str, cx: &mut Context<Self>) {
        if self.open_select == Some(id) {
            self.open_select = None;
        } else if self
            .select_closed
            .is_some_and(|(closed, at)| closed == id && at.elapsed() < Duration::from_millis(250))
        {
            // The outside-click handler runs on mouse down, so this click already closed the
            // select. Leave it closed.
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

    /// Reloads the file first so hand edits survive and command-line overrides (e.g. `--keydb`)
    /// aren't written back.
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
        // Auto crop checks for black bars now and then, but not in menus, where buttons can sit
        // where bars would be.
        let now = Instant::now();
        if self.crop_mode == CropMode::Auto && !self.in_menu() && self.auto_crop.due(now) {
            let found = framing::letterbox(&frame.bgra, frame.width, frame.height);
            let aspect = self.aspect_ratio.value().unwrap_or(frame.aspect);
            if self.auto_crop.look(found, aspect, now) {
                tracing::debug!(crop = ?self.auto_crop.crop(), "black bars");
            }
        }
        // gpui wants BGRA, which is what the decoder gives us, so the bytes go in untouched.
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

    fn reset(&mut self, cx: &mut Context<Self>) {
        self.engine = None; // joins the engine thread
        self.reverse = false;
        // Framing belongs to what was playing.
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
        self.subtitle_delay_ms = 0;
        self.audio_delay = None;
        self.apply_audio_delay();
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

    /// Skips the guard that blocks input while a popover is open, for controls inside a popover.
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
}

/// View, sort, snapshot and search.
type MusicOrderKey = (MusicView, u8, usize, String, Option<u64>);

struct Song {
    player: MusicPlayer,
    track: TrackEntry,
    artist: String,
    album: String,
    /// See [`AlbumEntry::key`].
    album_key: Option<String>,
    cover: Option<PathBuf>,
    /// A new id tells the desktop it's a new track.
    id: u32,
    /// `None` until measured (Settings → Audio → "Show waveform").
    waveform: Option<Arc<[f32]>>,
    /// Time actually heard, which decides whether it counts as played.
    listening: Listening,
    in_player: SongId,
    /// Includes its position in the player's list.
    following: Option<(SongId, SongChoice)>,
}

/// Measurement resolution. A narrower seek bar draws fewer bars from it.
const WAVEFORM_SLICES: usize = 600;

/// Stopping this close to the end counts as finished, so the video starts from the beginning next
/// time.
const VIDEO_FINISHED: Duration = Duration::from_secs(60);

/// A row shows fewer if they don't fit.
const HOME_ITEMS: usize = 8;

/// MusicBrainz is often briefly busy, so give it a few tries.
const CD_LOOKUP_TRIES: u32 = 5;

/// Polling interval while waiting for the user to approve Bloom on Libre.fm.
const LIBREFM_ASK_EVERY: Duration = Duration::from_secs(5);
/// Five minutes' worth of polling.
const LIBREFM_ASKS: u32 = 60;

/// The slowest the song controller's clock updates.
const SONG_TICK: Duration = Duration::from_millis(250);
/// And the fastest: roughly one display frame.
const SONG_FRAME: Duration = Duration::from_millis(16);

/// A separate view so gpui can reuse it between frames. The song controller ticks often and redraws
/// the window around it; without this, every tick would rebuild the whole page.
pub(super) struct PageView {
    player: WeakEntity<PlayerView>,
    _player_changed: Subscription,
}

/// Its own view, so the song ticker redraws only this.
pub(super) struct SongBar {
    player: WeakEntity<PlayerView>,
}

/// Formats as "12:03", or "1:02:13" once it's an hour or more.
fn short_time(d: Duration) -> String {
    let s = d.as_secs();
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
    } else {
        format!("{}:{:02}", s / 60, s % 60)
    }
}

fn plays_text(n: u32) -> String {
    if n == 1 {
        t!("card.once").into_owned()
    } else {
        t!("card.times", n = n).into_owned()
    }
}

/// `at` is in Unix seconds. Gives today, yesterday or a number of days ago.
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

#[derive(Clone)]
struct VideoImage {
    image: Arc<RenderImage>,
    /// See [`bloom_media::VideoFrame::aspect`].
    aspect: f32,
}

/// The largest `aspect`-shaped rectangle that fits in `area`, centred, as `(x, y, w, h)`.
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

/// Maps each film or episode file to its still (episodes only) and poster (the film's, or the
/// show's for an episode). Rebuilt whenever the library changes.
struct ArtIndex {
    library: Arc<crate::videos::Library>,
    art: HashMap<PathBuf, (Option<PathBuf>, Option<PathBuf>)>,
}

impl ArtIndex {
    fn of(library: Arc<crate::videos::Library>) -> Self {
        let mut art = HashMap::new();
        for show in &library.shows {
            for episode in show.seasons.iter().flat_map(|s| &s.episodes) {
                // If several shows claim the episode, the first one wins.
                art.entry(episode.path.clone())
                    .or_insert_with(|| (episode.still.clone(), show.poster.clone()));
            }
        }
        // Inserted last so a film's poster beats an episode's if a file is both.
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
        assert_eq!(
            fit_shape((1600.0, 900.0), 16.0 / 9.0),
            (0.0, 0.0, 1600.0, 900.0)
        );
        assert_eq!(
            fit_shape((1600.0, 900.0), 4.0 / 3.0),
            (200.0, 0.0, 1200.0, 900.0)
        );
        let (x, y, w, h) = fit_shape((1600.0, 900.0), 2.4);
        assert_eq!((x, w), (0.0, 1600.0));
        assert!((h - 1600.0 / 2.4).abs() < 0.01 && (y - (900.0 - h) / 2.0).abs() < 0.01);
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
        // Songs the user queued stay after the album; leftovers from a previously played album are
        // dropped.
        let queued = [chosen("mine", false), chosen("b3", true)]
            .into_iter()
            .collect();
        let queue = album_queue(&a, Path::new("/music/a2.flac"), queued);
        assert_eq!(titles(&queue), ["a3", "a4", "mine"]);
        assert!(queue[0].from_album && !queue[2].from_album);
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
        let trailer = Duration::from_secs(150);
        assert!(!near_film_end(5, trailer, at(5, 2, 20)));
    }
}

#[derive(Debug, Clone, Copy)]
struct SleepTimer {
    minutes: u32,
    ends: Instant,
}

const SLEEP_TICK: Duration = Duration::from_millis(250);
/// The last stretch of the timer, over which the sound fades out.
const SLEEP_FADE: Duration = Duration::from_secs(30);
/// Reverse playback stops this close to the start rather than at zero.
const REVERSE_START: Duration = Duration::from_millis(250);

/// Clamps and snaps to the Speed slider's steps.
fn snap_speed(speed: f32) -> f32 {
    let speed = speed.clamp(bloom_media::MIN_SPEED, bloom_media::MAX_SPEED);
    (speed / media_menu::SPEED_STEP).round() * media_menu::SPEED_STEP
}
