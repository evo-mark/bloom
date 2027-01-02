//! User configuration, stored at `$XDG_CONFIG_HOME/bloom/config.toml`.
//!
//! Decryption keys are never bundled with Bloom. Users point `keydb` at
//! their own libaacs `KEYDB.cfg`, or leave it unset to let libaacs search
//! its default locations (`~/.config/aacs/KEYDB.cfg`, …).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use bloom_disc::{PlayerSettings, Region};
use bloom_engine::SkipMenus;
use directories::ProjectDirs;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// Path to a user-supplied libaacs `KEYDB.cfg`.
    pub keydb: Option<PathBuf>,
    /// What decrypts discs (Settings → Keys); applies from the next start.
    pub decryption: Decryption,
    /// Default disc device / folder to open on launch.
    pub default_source: Option<PathBuf>,
    pub general: GeneralConfig,
    pub interface: InterfaceConfig,
    pub video: VideoConfig,
    pub audio: AudioConfig,
    pub music: MusicConfig,
    pub player: PlayerConfig,
    pub subtitles: SubtitlesConfig,
    pub opensubtitles: OpenSubtitlesConfig,
    pub thetvdb: TheTvdbConfig,
    pub privacy: PrivacyConfig,
    pub integrations: IntegrationsConfig,
    pub controls: ControlsConfig,
}

/// Settings → Controls.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ControlsConfig {
    /// Keyboard shortcuts changed from their defaults, by action name
    /// (gpui keystroke syntax, e.g. `"ctrl-f"`; `""` for none).
    #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub shortcuts: std::collections::BTreeMap<String, String>,
    /// Skip lengths in seconds.
    pub micro_skip_secs: u32,
    pub short_skip_secs: u32,
    pub medium_skip_secs: u32,
    pub long_skip_secs: u32,
    /// Pressing on the film.
    pub click: ClickAction,
    pub double_click: DoubleClickAction,
    /// The scroll wheel over the video.
    pub scroll: ScrollAction,
    pub horizontal_scroll: HorizontalScrollAction,
    /// Reverse both scroll directions.
    pub natural_scrolling: bool,
    /// Touchpad scrolling in lists and pages carries on after the fingers
    /// lift, slowing to a stop.
    pub inertial_scrolling: bool,
}

impl Default for ControlsConfig {
    fn default() -> Self {
        Self {
            shortcuts: Default::default(),
            micro_skip_secs: 3,
            short_skip_secs: 10,
            medium_skip_secs: 60,
            long_skip_secs: 300,
            click: ClickAction::PlayPause,
            double_click: DoubleClickAction::Nothing,
            scroll: ScrollAction::Nothing,
            horizontal_scroll: HorizontalScrollAction::Nothing,
            natural_scrolling: false,
            inertial_scrolling: false,
        }
    }
}

/// Range of a skip length, in seconds.
pub const SKIP_SECS: std::ops::RangeInclusive<u32> = 1..=3600;

/// What a single click on the film does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClickAction {
    #[default]
    PlayPause,
    Nothing,
}

impl ClickAction {
    pub const ALL: [Self; 2] = [Self::PlayPause, Self::Nothing];
}

/// What a double-click on the video does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DoubleClickAction {
    Fullscreen,
    #[default]
    Nothing,
}

impl DoubleClickAction {
    pub const ALL: [Self; 2] = [Self::Fullscreen, Self::Nothing];
}

/// What decrypts Blu-ray discs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Decryption {
    /// The user's keys (libaacs), then MakeMKV's libmmbd for discs they don't
    /// open, when it's installed.
    #[default]
    MakeMkv,
    /// libaacs and libbdplus only, with the user's KEYDB.
    Libaacs,
}

/// What the scroll wheel does over the video.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScrollAction {
    Volume,
    #[default]
    Nothing,
}

impl ScrollAction {
    pub const ALL: [Self; 2] = [Self::Volume, Self::Nothing];
}

/// What scrolling sideways (tilting the wheel, two-finger swipes) does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HorizontalScrollAction {
    /// By the micro skip length per step.
    Seek,
    #[default]
    Nothing,
}

impl HorizontalScrollAction {
    pub const ALL: [Self; 2] = [Self::Seek, Self::Nothing];
}

/// Settings → Subtitles. The style is for text subtitles (subtitle files,
/// a file's text tracks); picture subtitles (discs, PGS, VobSub) keep the
/// look they were made with.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SubtitlesConfig {
    /// Languages wanted, most wanted first (ISO 639-3 codes). Empty: the
    /// system's language.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub languages: Vec<String>,
    /// Show subtitles in a preferred language when playback starts.
    pub show_by_default: bool,
    /// When none are showing, show forced subtitles (signs, other
    /// languages spoken) in the audio's language.
    pub forced: bool,
    /// Load a subtitle file found beside a video file (`film.en.srt`…).
    pub find_files: bool,
    /// What subtitle files are written in, when it can't be told.
    pub encoding: SubtitleEncoding,
    /// Font family; `None`: the interface's.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub font: Option<String>,
    pub bold: bool,
    /// Text size, in percent of the usual (see [`SUBTITLE_SIZE`]).
    pub size: u32,
    /// `#rrggbb`.
    pub colour: String,
    pub outline: Outline,
    pub outline_colour: String,
    pub shadow: bool,
    /// A box behind the text.
    pub background: bool,
    pub background_colour: String,
    /// The box's opacity, in percent.
    pub background_opacity: u32,
    /// Distance from the bottom of the picture, in percent of its height
    /// (see [`SUBTITLE_POSITION`]).
    pub position: u32,
    pub alignment: Alignment,
}

/// Range of [`SubtitlesConfig::size`], in percent.
pub const SUBTITLE_SIZE: std::ops::RangeInclusive<u32> = 50..=200;
/// Range of [`SubtitlesConfig::position`], in percent of the picture.
pub const SUBTITLE_POSITION: std::ops::RangeInclusive<u32> = 0..=40;

impl Default for SubtitlesConfig {
    fn default() -> Self {
        Self {
            languages: Vec::new(),
            show_by_default: false,
            forced: true,
            find_files: true,
            encoding: SubtitleEncoding::default(),
            font: None,
            bold: false,
            size: 100,
            colour: "#ffffff".into(),
            outline: Outline::default(),
            outline_colour: "#000000".into(),
            shadow: false,
            background: false,
            background_colour: "#000000".into(),
            background_opacity: 65,
            position: 6,
            alignment: Alignment::default(),
        }
    }
}

impl SubtitlesConfig {
    /// The languages wanted, most wanted first: those chosen, else the
    /// system's.
    pub fn languages(&self) -> Vec<String> {
        if self.languages.is_empty() {
            vec![bloom_engine::languages::system().to_string()]
        } else {
            self.languages.clone()
        }
    }

    /// What subtitle files are read as.
    pub fn file_encoding(&self) -> crate::subtitles::Encoding {
        encoding_rs::Encoding::for_label(self.encoding.label()?.as_bytes())
    }

    /// For the playback engine.
    pub fn preferences(&self) -> bloom_engine::SubtitlePreferences {
        bloom_engine::SubtitlePreferences {
            languages: self.languages(),
            show: self.show_by_default,
            forced: self.forced,
        }
    }
}

/// How thick the line around subtitle text is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Outline {
    None,
    Thin,
    #[default]
    Normal,
    Thick,
}

impl Outline {
    pub const ALL: [Self; 4] = [Self::None, Self::Thin, Self::Normal, Self::Thick];

    /// Thickness as a fraction of the text size.
    pub fn fraction(self) -> f32 {
        match self {
            Self::None => 0.0,
            Self::Thin => 0.035,
            Self::Normal => 0.06,
            Self::Thick => 0.1,
        }
    }
}

/// Which side subtitle lines line up on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Alignment {
    Left,
    #[default]
    Centre,
    Right,
}

impl Alignment {
    pub const ALL: [Self; 3] = [Self::Left, Self::Centre, Self::Right];
}

/// The character encoding assumed for subtitle files that don't say.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SubtitleEncoding {
    /// Guessed from the file's contents.
    #[default]
    Auto,
    Utf8,
    /// Western European.
    Windows1252,
    /// Central European.
    Windows1250,
    /// Cyrillic.
    Windows1251,
    Windows1253,
    Windows1254,
    Windows1255,
    Windows1256,
    Windows1257,
    Windows874,
    Koi8R,
    Gbk,
    Big5,
    ShiftJis,
    EucKr,
}

impl SubtitleEncoding {
    pub const ALL: [Self; 16] = [
        Self::Auto,
        Self::Utf8,
        Self::Windows1252,
        Self::Windows1250,
        Self::Windows1251,
        Self::Koi8R,
        Self::Windows1253,
        Self::Windows1254,
        Self::Windows1255,
        Self::Windows1256,
        Self::Windows1257,
        Self::Windows874,
        Self::Gbk,
        Self::Big5,
        Self::ShiftJis,
        Self::EucKr,
    ];

    /// The WHATWG label, for decoding; `None` to guess.
    pub fn label(self) -> Option<&'static str> {
        Some(match self {
            Self::Auto => return None,
            Self::Utf8 => "utf-8",
            Self::Windows1252 => "windows-1252",
            Self::Windows1250 => "windows-1250",
            Self::Windows1251 => "windows-1251",
            Self::Windows1253 => "windows-1253",
            Self::Windows1254 => "windows-1254",
            Self::Windows1255 => "windows-1255",
            Self::Windows1256 => "windows-1256",
            Self::Windows1257 => "windows-1257",
            Self::Windows874 => "windows-874",
            Self::Koi8R => "koi8-r",
            Self::Gbk => "gbk",
            Self::Big5 => "big5",
            Self::ShiftJis => "shift_jis",
            Self::EucKr => "euc-kr",
        })
    }
}

/// Settings → Integrations.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct IntegrationsConfig {
    pub listenbrainz: ListenBrainzConfig,
    pub librefm: LibreFmConfig,
}

/// Scrobbling to Libre.fm (libre.fm), as the account the user signed in to
/// (Settings → Integrations → "Connect").
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct LibreFmConfig {
    /// Scrobble what's played (needs `session`).
    pub scrobble: bool,
    /// The Libre.fm user signed in.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub username: Option<String>,
    /// Their session key, for Bloom's API key.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
}

impl std::fmt::Debug for LibreFmConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Never print the session key (e.g. in logs).
        let session = self.session.as_ref().map(|_| "<set>");
        f.debug_struct("LibreFmConfig")
            .field("scrobble", &self.scrobble)
            .field("username", &self.username)
            .field("session", &session)
            .finish()
    }
}

/// Submitting listens to ListenBrainz (listenbrainz.org).
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ListenBrainzConfig {
    /// Submit what's played as listens (needs `token`).
    pub scrobble: bool,
    /// The user token from listenbrainz.org/settings, sent as
    /// `Authorization: Token …`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub token: Option<String>,
}

impl std::fmt::Debug for ListenBrainzConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Never print the token (e.g. in logs).
        let token = self.token.as_ref().map(|_| "<set>");
        f.debug_struct("ListenBrainzConfig")
            .field("scrobble", &self.scrobble)
            .field("token", &token)
            .finish()
    }
}

/// Settings → Privacy.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct PrivacyConfig {
    /// Keep the "Open Recent" list (and each source's remembered subtitle
    /// and audio choices).
    pub save_recent: bool,
    /// Remember where playback got to, for resuming.
    pub remember_position: bool,
    /// Sources never recorded in the history, matched against their path
    /// and disc name.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub never_remember: Vec<HistoryExclusion>,
}

impl Default for PrivacyConfig {
    fn default() -> Self {
        Self {
            save_recent: true,
            remember_position: true,
            never_remember: Vec::new(),
        }
    }
}

impl PrivacyConfig {
    /// Whether `source` (or its disc `name`) matches a "Never remember"
    /// pattern.
    pub fn excludes(&self, source: &Path, name: Option<&str>) -> bool {
        let path = source.to_string_lossy();
        self.never_remember
            .iter()
            .any(|p| p.matches(&path) || name.is_some_and(|n| p.matches(n)))
    }
}

/// A "Never remember items matching" pattern.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistoryExclusion {
    pub pattern: String,
    /// `pattern` is a regular expression; otherwise it's text matched
    /// anywhere, ignoring case.
    #[serde(default)]
    pub regex: bool,
}

impl HistoryExclusion {
    /// A pattern as typed; `Err` if it's an invalid regular expression.
    pub fn new(pattern: &str, regex: bool) -> Result<Self, regex::Error> {
        if regex {
            regex::Regex::new(pattern)?;
        }
        Ok(Self {
            pattern: pattern.to_string(),
            regex,
        })
    }

    pub fn matches(&self, text: &str) -> bool {
        if self.pattern.is_empty() {
            return false;
        }
        if self.regex {
            // Validated when added; one broken by a hand edit matches nothing.
            regex::Regex::new(&self.pattern).is_ok_and(|r| r.is_match(text))
        } else {
            text.to_lowercase().contains(&self.pattern.to_lowercase())
        }
    }
}

/// OpenSubtitles search (Subtitles → Search OpenSubtitles…).
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct OpenSubtitlesConfig {
    /// API key from opensubtitles.com, overriding the one built in. Kept
    /// out of the source tree; the `BLOOM_OPENSUBTITLES_API_KEY`
    /// environment variable overrides it.
    pub api_key: Option<String>,
}

impl std::fmt::Debug for OpenSubtitlesConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Never print the key (e.g. in logs).
        let key = self.api_key.as_ref().map(|_| "<set>");
        f.debug_struct("OpenSubtitlesConfig")
            .field("api_key", &key)
            .finish()
    }
}

/// TheTVDB, for the Videos page's posters, titles and episode names.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct TheTvdbConfig {
    /// Project API key from thetvdb.com, overriding the one built in. Kept
    /// out of the source tree; the `BLOOM_THETVDB_API_KEY` environment
    /// variable overrides it.
    pub api_key: Option<String>,
}

impl std::fmt::Debug for TheTvdbConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Never print the key (e.g. in logs).
        let key = self.api_key.as_ref().map(|_| "<set>");
        f.debug_struct("TheTvdbConfig")
            .field("api_key", &key)
            .finish()
    }
}

impl TheTvdbConfig {
    /// The key to use: the environment variable, the config file, or the
    /// key built into Bloom (`BLOOM_THETVDB_API_KEY` when it was compiled).
    pub fn api_key(&self) -> Option<String> {
        choose_key(
            std::env::var(crate::videos::tvdb::API_KEY_ENV).ok(),
            self.api_key.as_deref(),
            option_env!("BLOOM_THETVDB_API_KEY"),
        )
    }
}

impl OpenSubtitlesConfig {
    /// The key to use: the environment variable, the config file, or the
    /// key built into Bloom (`BLOOM_OPENSUBTITLES_API_KEY` when it was
    /// compiled).
    pub fn api_key(&self) -> Option<String> {
        choose_key(
            std::env::var(crate::opensubtitles::API_KEY_ENV).ok(),
            self.api_key.as_deref(),
            option_env!("BLOOM_OPENSUBTITLES_API_KEY"),
        )
    }
}

/// An application API key: from the environment, else the config file,
/// else the one built in (blank ones don't count).
fn choose_key(env: Option<String>, file: Option<&str>, built_in: Option<&str>) -> Option<String> {
    [env.as_deref(), file, built_in]
        .into_iter()
        .flatten()
        .map(str::trim)
        .find(|k| !k.is_empty())
        .map(String::from)
}

/// The Music tab: what it shows and how.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct MusicConfig {
    pub view: MusicView,
    pub layout: MusicLayout,
    pub album_sort: AlbumSort,
    pub artist_sort: ArtistSort,
    pub song_sort: SongSort,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MusicView {
    Artists,
    #[default]
    Albums,
    /// Every song, not grouped by artist or album.
    Songs,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MusicLayout {
    #[default]
    Grid,
    List,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AlbumSort {
    /// By title, A to Z.
    #[default]
    AToZ,
    ZToA,
    /// By artist, then year.
    Artist,
    RecentlyAdded,
    /// Newest release first.
    Year,
    /// The most plays of its songs together first.
    MostPlayed,
}

impl AlbumSort {
    pub const ALL: [Self; 6] = [
        Self::AToZ,
        Self::ZToA,
        Self::Artist,
        Self::RecentlyAdded,
        Self::Year,
        Self::MostPlayed,
    ];
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ArtistSort {
    #[default]
    AToZ,
    ZToA,
    RecentlyAdded,
    MostAlbums,
    /// The most plays of their songs together first.
    MostPlayed,
}

impl ArtistSort {
    pub const ALL: [Self; 5] = [
        Self::AToZ,
        Self::ZToA,
        Self::RecentlyAdded,
        Self::MostAlbums,
        Self::MostPlayed,
    ];
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SongSort {
    /// By title, A to Z.
    #[default]
    AToZ,
    ZToA,
    /// By artist, then album, then track number.
    Artist,
    /// By album, then track number.
    Album,
    RecentlyAdded,
    MostPlayed,
    /// The last played first.
    RecentlyPlayed,
}

impl SongSort {
    pub const ALL: [Self; 7] = [
        Self::AToZ,
        Self::ZToA,
        Self::Artist,
        Self::Album,
        Self::RecentlyAdded,
        Self::MostPlayed,
        Self::RecentlyPlayed,
    ];
}

/// Settings → Video.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct VideoConfig {
    /// Blend neighbouring frames on the refresh where the picture changes,
    /// so film frame rates move evenly on displays that aren't a multiple.
    pub frame_blending: bool,
    /// How DVDs and other SD video are enlarged.
    pub sd_upscaling: SdUpscaling,
    /// Where Take Screenshot saves. `None`: the default
    /// ([`crate::screenshot::default_folder`]).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub screenshot_dir: Option<PathBuf>,
    /// How HDR (UHD) brightness is fitted to an SDR display.
    pub tone_mapping: ToneMapping,
    /// Measure each scene's brightness while playing (GPU only).
    pub hdr_peak_detection: bool,
    pub hdr_contrast_recovery: ContrastRecovery,
    pub hdr_gamut_mapping: GamutMapping,
    pub hdr_processing: HdrProcessing,
    /// Follow Dolby Vision metadata where the disc has it.
    pub hdr_dolby_vision: bool,
    /// Decode video on the graphics card (VA-API) where it can.
    pub hardware_decoding: bool,
    /// Folders where video files are kept (Settings → Library).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub folders: Vec<PathBuf>,
    /// Video file types (lowercase extensions) left out of what's found
    /// there.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub hidden_extensions: Vec<String>,
    /// Files, disc images and folders added to the library one by one
    /// (dropped on the window with "Add to library"), outside the folders.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub added: Vec<PathBuf>,
    /// Videos (files or Blu-ray folders) hidden from the library with
    /// "Hide from library".
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub hidden_files: Vec<PathBuf>,
    /// Look the films and shows up on TheTVDB, for posters, titles and
    /// episode names (Settings → Library). Needs `[thetvdb] api_key`.
    pub download_info: bool,
    /// What happens at a TV episode's intro (Settings → Playback).
    pub skip_intros: SkipIntros,
}

/// What happens when a TV episode's intro starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SkipIntros {
    /// Nothing: intros aren't looked for.
    Off,
    /// A "Skip Intro" button shows while it plays.
    #[default]
    Button,
    /// It's skipped straight away.
    Auto,
}

impl SkipIntros {
    pub const ALL: [Self; 3] = [Self::Off, Self::Button, Self::Auto];
}

impl Default for VideoConfig {
    fn default() -> Self {
        Self {
            frame_blending: true,
            sd_upscaling: SdUpscaling::default(),
            screenshot_dir: None,
            tone_mapping: ToneMapping::default(),
            hdr_peak_detection: true,
            hdr_contrast_recovery: ContrastRecovery::default(),
            hdr_gamut_mapping: GamutMapping::default(),
            hdr_processing: HdrProcessing::default(),
            hdr_dolby_vision: true,
            hardware_decoding: true,
            folders: Vec::new(),
            hidden_extensions: Vec::new(),
            added: Vec::new(),
            hidden_files: Vec::new(),
            download_info: true,
            skip_intros: SkipIntros::default(),
        }
    }
}

impl VideoConfig {
    /// Where the library is looked for: the folders, and what's been added
    /// one by one.
    pub fn roots(&self) -> Vec<PathBuf> {
        library_roots(&self.folders, &self.added)
    }

    /// `path` is already in the library (in a folder, or added).
    pub fn holds(&self, path: &Path) -> bool {
        self.folders
            .iter()
            .chain(&self.added)
            .any(|root| path.starts_with(root))
    }
    /// The HDR settings, for the video pipeline.
    pub fn hdr(&self) -> bloom_media::ToneMapping {
        bloom_media::ToneMapping {
            mapper: match self.tone_mapping {
                ToneMapping::Auto => bloom_media::ToneMapper::Auto,
                ToneMapping::Bt2390 => bloom_media::ToneMapper::Bt2390,
                ToneMapping::Bt2446a => bloom_media::ToneMapper::Bt2446a,
                ToneMapping::Spline => bloom_media::ToneMapper::Spline,
                ToneMapping::Filmic => bloom_media::ToneMapper::Hable,
                ToneMapping::Mobius => bloom_media::ToneMapper::Mobius,
                ToneMapping::Reinhard => bloom_media::ToneMapper::Reinhard,
                ToneMapping::Off => bloom_media::ToneMapper::Clip,
            },
            peak_detection: self.hdr_peak_detection,
            contrast_recovery: match self.hdr_contrast_recovery {
                ContrastRecovery::Off => 0.0,
                ContrastRecovery::Low => 0.3,
                ContrastRecovery::Medium => 1.0,
                ContrastRecovery::High => 2.0,
            },
            gamut: match self.hdr_gamut_mapping {
                GamutMapping::Perceptual => bloom_media::GamutMapping::Perceptual,
                GamutMapping::Relative => bloom_media::GamutMapping::Relative,
                GamutMapping::Saturation => bloom_media::GamutMapping::Saturation,
                GamutMapping::Desaturate => bloom_media::GamutMapping::Desaturate,
                GamutMapping::Clip => bloom_media::GamutMapping::Clip,
            },
            processing: match self.hdr_processing {
                HdrProcessing::Gpu => bloom_media::HdrProcessing::Gpu,
                HdrProcessing::Cpu => bloom_media::HdrProcessing::Cpu,
            },
            dolby_vision: self.hdr_dolby_vision,
        }
    }
}

/// Settings → Video → "SD upscaling".
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SdUpscaling {
    /// Stretched by the display.
    Standard,
    #[default]
    HighQuality,
}

impl SdUpscaling {
    pub const ALL: [Self; 2] = [Self::Standard, Self::HighQuality];

    pub fn for_video(self) -> bloom_media::Upscaling {
        match self {
            Self::Standard => bloom_media::Upscaling::Standard,
            Self::HighQuality => bloom_media::Upscaling::HighQuality,
        }
    }
}

/// HDR tone-mapping curve.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ToneMapping {
    #[default]
    Auto,
    Bt2390,
    Bt2446a,
    Spline,
    Filmic,
    Mobius,
    Reinhard,
    /// No tone mapping: highlights are clipped.
    Off,
}

impl ToneMapping {
    pub const ALL: [Self; 8] = [
        Self::Auto,
        Self::Bt2390,
        Self::Bt2446a,
        Self::Spline,
        Self::Filmic,
        Self::Mobius,
        Self::Reinhard,
        Self::Off,
    ];
}

/// How strongly HDR highlight detail is brought back.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ContrastRecovery {
    Off,
    #[default]
    Low,
    Medium,
    High,
}

impl ContrastRecovery {
    pub const ALL: [Self; 4] = [Self::Off, Self::Low, Self::Medium, Self::High];
}

/// How colours outside the display's range are brought inside it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum GamutMapping {
    #[default]
    Perceptual,
    Relative,
    Saturation,
    Desaturate,
    Clip,
}

impl GamutMapping {
    pub const ALL: [Self; 5] = [
        Self::Perceptual,
        Self::Relative,
        Self::Saturation,
        Self::Desaturate,
        Self::Clip,
    ];
}

/// Where HDR tone mapping runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum HdrProcessing {
    /// The graphics card (Vulkan), else the processor.
    #[default]
    Gpu,
    Cpu,
}

impl HdrProcessing {
    pub const ALL: [Self; 2] = [Self::Gpu, Self::Cpu];
}

/// Settings → Audio (volume is set from the playback controller).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AudioConfig {
    /// Slider position, 0.0 ..= 1.0 (perceptual, see [`AudioConfig::gain`]).
    pub volume: f32,
    pub muted: bool,
    /// Output device (PipeWire node name); `None` follows the system default.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub device: Option<String>,
    /// The device's name when it was chosen, shown if it's unplugged.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub device_name: Option<String>,
    /// Folders to find audio files in (commentaries, scores…).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub folders: Vec<PathBuf>,
    /// File types (lowercase extensions) left out of the audio found
    /// there. Everything else is shown, including types found later.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub hidden_extensions: Vec<String>,
    /// Files and folders added to the library one by one (dropped on the
    /// window with "Add to library"), outside the folders.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub added: Vec<PathBuf>,
    /// Songs hidden from the library with "Hide from library".
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub hidden_files: Vec<PathBuf>,
    /// Show one copy of a song an album has more than once.
    pub ignore_duplicates: bool,
    /// Download covers and artist pictures not found locally, from
    /// TheAudioDB.
    pub download_art: bool,
    /// Draw a song's waveform on the seek bar.
    pub waveform: bool,
    /// Bring every song to the same loudness.
    pub normalise: bool,
    /// While Bloom is in the mini-player or the tray, fade out and pause
    /// the music when another program starts playing.
    pub pause_for_other_players: bool,
    /// How audio CDs are read when they're imported.
    pub cd_import: CdImportMode,
    /// What imported CD tracks are written as.
    pub cd_format: CdFormat,
    /// What's done with silent tracks (the filler before a hidden track)
    /// when a CD's imported.
    pub cd_silent_tracks: CdSilentTracks,
    /// Each CD drive's read offset in samples (by make and model), found
    /// when a CD AccurateRip knows is imported.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub drive_offsets: BTreeMap<String, i32>,
    /// The graphic equaliser over everything played.
    pub equaliser: EqualiserConfig,
    /// How much later than the picture each video's sound is heard, in
    /// milliseconds (negative: earlier), until it's changed from the menu.
    pub delay_ms: i64,
}

/// Settings → Audio → "Equaliser".
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct EqualiserConfig {
    pub preset: EqPreset,
    /// The "Custom" curve: dB for each of [`bloom_media::EQ_BANDS`].
    pub custom: bloom_media::EqGains,
}

impl EqualiserConfig {
    /// The gains to play with (`None`: off).
    pub fn gains(&self) -> Option<bloom_media::EqGains> {
        match self.preset {
            EqPreset::Off => None,
            EqPreset::Custom => Some(self.custom),
            preset => preset.gains(),
        }
    }

    /// Set band `band` to `db` (whole and half dB). From a preset, its
    /// curve becomes the custom one first, so a preset can be adjusted.
    pub fn set_band(&mut self, band: usize, db: f32) {
        if let Some(gains) = self.gains().filter(|_| self.preset != EqPreset::Custom) {
            self.custom = gains;
        }
        self.preset = EqPreset::Custom;
        if let Some(g) = self.custom.get_mut(band) {
            let max = bloom_media::EQ_MAX_GAIN;
            *g = ((db * 2.0).round() / 2.0).clamp(-max, max);
        }
    }
}

/// An equaliser curve.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum EqPreset {
    #[default]
    Off,
    BassBoost,
    TrebleBoost,
    Rock,
    Pop,
    Jazz,
    Classical,
    Electronic,
    Acoustic,
    Vocal,
    Loudness,
    Custom,
}

impl EqPreset {
    pub const ALL: [Self; 12] = [
        Self::Off,
        Self::BassBoost,
        Self::TrebleBoost,
        Self::Rock,
        Self::Pop,
        Self::Jazz,
        Self::Classical,
        Self::Electronic,
        Self::Acoustic,
        Self::Vocal,
        Self::Loudness,
        Self::Custom,
    ];

    /// The preset's curve: dB at 31, 62, 125, 250, 500 Hz, 1, 2, 4, 8 and
    /// 16 kHz. `None` for Off and Custom.
    pub fn gains(self) -> Option<bloom_media::EqGains> {
        Some(match self {
            Self::Off | Self::Custom => return None,
            Self::BassBoost => [6.0, 5.0, 4.0, 2.0, 0.5, 0.0, 0.0, 0.0, 0.0, 0.0],
            Self::TrebleBoost => [0.0, 0.0, 0.0, 0.0, 0.0, 0.5, 2.0, 4.0, 5.0, 6.0],
            Self::Rock => [4.0, 3.0, 2.0, 0.5, -1.0, -1.0, 0.5, 2.0, 3.0, 3.5],
            Self::Pop => [-1.0, 0.0, 1.5, 3.0, 3.5, 2.5, 1.0, 0.0, -0.5, -1.0],
            Self::Jazz => [3.0, 2.0, 1.0, 1.5, -1.0, -1.0, 0.0, 1.0, 2.0, 2.5],
            Self::Classical => [3.5, 3.0, 2.0, 1.0, 0.0, 0.0, 0.0, 1.0, 2.0, 3.0],
            Self::Electronic => [5.0, 4.0, 1.5, 0.0, -1.5, 0.5, 0.0, 1.5, 3.0, 4.0],
            Self::Acoustic => [3.0, 2.5, 1.5, 0.5, 1.0, 1.0, 2.0, 2.5, 2.0, 1.5],
            Self::Vocal => [-2.0, -1.5, -0.5, 1.5, 3.5, 4.0, 3.0, 1.5, 0.0, -1.0],
            Self::Loudness => [5.0, 4.0, 1.5, 0.0, -1.0, 0.0, 0.0, 1.0, 3.5, 4.5],
        })
    }
}

/// How an audio CD is read when it's imported.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CdImportMode {
    /// With error correction (libcdio-paranoia): read again where it's
    /// unsure, so scratches don't become clicks. Slower.
    #[default]
    Secure,
    /// Straight through, as fast as the drive goes.
    Fast,
}

impl CdImportMode {
    pub const ALL: [Self; 2] = [Self::Secure, Self::Fast];
}

/// What imported CD tracks are written as.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum CdFormat {
    /// Lossless.
    #[default]
    #[serde(rename = "flac")]
    Flac,
    /// MP3 at a constant 320 kbit/s.
    #[serde(rename = "mp3-320")]
    Mp3Cbr320,
    /// MP3 at LAME's best variable bit rate.
    #[serde(rename = "mp3-v0")]
    Mp3V0,
}

impl CdFormat {
    pub const ALL: [Self; 3] = [Self::Flac, Self::Mp3Cbr320, Self::Mp3V0];

    pub fn audio_format(self) -> bloom_media::cd::AudioFormat {
        use bloom_media::cd::AudioFormat;
        match self {
            Self::Flac => AudioFormat::Flac,
            Self::Mp3Cbr320 => AudioFormat::Mp3Cbr320,
            Self::Mp3V0 => AudioFormat::Mp3V0,
        }
    }
}

/// What's done with a CD's silent tracks when it's imported: the dozens of
/// short ones some discs put between the album and a hidden track.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CdSilentTracks {
    /// Left out.
    #[default]
    Remove,
    /// Each run of them imported as one track.
    Combine,
    /// Imported like any other.
    Keep,
}

impl CdSilentTracks {
    pub const ALL: [Self; 3] = [Self::Remove, Self::Combine, Self::Keep];
}

impl Default for AudioConfig {
    fn default() -> Self {
        Self {
            volume: 1.0,
            muted: false,
            device: None,
            device_name: None,
            folders: Vec::new(),
            hidden_extensions: Vec::new(),
            added: Vec::new(),
            hidden_files: Vec::new(),
            ignore_duplicates: true,
            download_art: true,
            waveform: true,
            normalise: false,
            pause_for_other_players: false,
            cd_import: CdImportMode::default(),
            cd_format: CdFormat::default(),
            cd_silent_tracks: CdSilentTracks::default(),
            drive_offsets: BTreeMap::new(),
            equaliser: EqualiserConfig::default(),
            delay_ms: 0,
        }
    }
}

impl AudioConfig {
    /// Where the library is looked for: the folders, and what's been added
    /// one by one.
    pub fn roots(&self) -> Vec<PathBuf> {
        library_roots(&self.folders, &self.added)
    }

    /// `path` is already in the library (in a folder, or added).
    pub fn holds(&self, path: &Path) -> bool {
        self.folders
            .iter()
            .chain(&self.added)
            .any(|root| path.starts_with(root))
    }
    /// Linear gain for the slider position. Loudness is perceived roughly
    /// logarithmically, so a cubic curve makes equal slider steps sound like
    /// equal changes (a linear slider does little in its top half).
    pub fn gain(&self) -> f32 {
        if self.muted {
            0.0
        } else {
            self.volume.clamp(0.0, 1.0).powi(3)
        }
    }
}

impl Config {
    /// "Reset all settings": every setting back to its default, keeping only
    /// what's set by hand in the file (key file path, default source and
    /// OpenSubtitles and TheTVDB API keys), the ListenBrainz token and the
    /// Libre.fm sign-in (credentials, not preferences).
    pub fn reset(&self) -> Self {
        let mut reset = Self {
            keydb: self.keydb.clone(),
            default_source: self.default_source.clone(),
            opensubtitles: self.opensubtitles.clone(),
            thetvdb: self.thetvdb.clone(),
            ..Self::default()
        };
        reset.integrations.listenbrainz.token = self.integrations.listenbrainz.token.clone();
        reset.integrations.librefm.username = self.integrations.librefm.username.clone();
        reset.integrations.librefm.session = self.integrations.librefm.session.clone();
        reset
    }

    /// The disc player's settings: discs pick their subtitles in the most
    /// wanted language.
    pub fn player_settings(&self) -> PlayerSettings {
        let languages = self.subtitles.languages();
        self.player
            .to_settings(languages.first().map_or("eng", String::as_str))
    }

    /// The file holds a credential (API key or token).
    fn has_secrets(&self) -> bool {
        self.opensubtitles.api_key.is_some()
            || self.thetvdb.api_key.is_some()
            || self.integrations.listenbrainz.token.is_some()
            || self.integrations.librefm.session.is_some()
    }
}

/// Settings → Interface. The window options are stored but not yet
/// applied; the playback-control hiding and minimised-pause ones are.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct InterfaceConfig {
    /// Keep Bloom's window above other windows.
    pub always_on_top: bool,
    /// Show what's playing in the window title.
    pub filename_in_title: bool,
    /// Reopen the window where it was, at the same size.
    pub remember_window: bool,
    /// Closing the window leaves Bloom running, as an icon in the panel's
    /// tray.
    pub close_to_tray: bool,
    /// The tray icon in one colour, to suit the panel, rather than the
    /// logo's.
    pub monochrome_tray_icon: bool,
    /// A desktop notification as each song starts while Bloom's in the
    /// tray.
    pub song_notifications: bool,
    /// Resize the window to the video's size when playback starts.
    pub fit_to_video: FitToVideo,
    /// Open with the small player controls instead of the full bar.
    pub start_compact: bool,
    /// When the playback controls hide after the pointer stops moving.
    pub auto_hide: AutoHide,
    /// Seconds without pointer movement before the controls hide (0–10).
    pub hide_after_secs: u32,
    /// Pause while the window is minimised (or otherwise out of sight) and
    /// carry on when it's back.
    pub pause_when_minimised: bool,
    /// The Recent page as tiles or a list.
    pub recent_layout: MusicLayout,
    /// The Videos page as tiles or a list.
    pub videos_layout: MusicLayout,
    /// The order of the Videos page's films…
    pub films_sort: VideoSort,
    /// …and its TV shows.
    pub shows_sort: VideoSort,
}

/// An order for the Videos page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VideoSort {
    #[default]
    AToZ,
    ZToA,
    RecentlyAdded,
    /// Newest release first.
    Year,
    /// Oldest release first.
    OldestFirst,
    RecentlyWatched,
    /// Most stars first.
    Rating,
}

impl VideoSort {
    pub const ALL: [Self; 7] = [
        Self::AToZ,
        Self::ZToA,
        Self::RecentlyAdded,
        Self::Year,
        Self::OldestFirst,
        Self::RecentlyWatched,
        Self::Rating,
    ];
}

impl Default for InterfaceConfig {
    fn default() -> Self {
        Self {
            always_on_top: false,
            filename_in_title: true,
            remember_window: false,
            close_to_tray: false,
            monochrome_tray_icon: false,
            song_notifications: false,
            fit_to_video: FitToVideo::Never,
            start_compact: false,
            auto_hide: AutoHide::Always,
            hide_after_secs: 3,
            pause_when_minimised: false,
            recent_layout: MusicLayout::List,
            videos_layout: MusicLayout::Grid,
            films_sort: VideoSort::AToZ,
            shows_sort: VideoSort::AToZ,
        }
    }
}

/// When the playback controls hide by themselves.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AutoHide {
    /// Only while fullscreen.
    Fullscreen,
    #[default]
    Always,
    Never,
}

impl AutoHide {
    pub const ALL: [Self; 3] = [Self::Fullscreen, Self::Always, Self::Never];
}

/// Longest "Hide after" delay, in seconds.
pub const MAX_HIDE_AFTER_SECS: u32 = 10;

/// When to resize the window to fit the video.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FitToVideo {
    #[default]
    Never,
    Always,
}

impl FitToVideo {
    pub const ALL: [Self; 2] = [Self::Never, Self::Always];
}

/// Settings → General (and Playback's choices about what plays).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct GeneralConfig {
    /// On launch, continue playing the disc and position from last time.
    pub restart_playback: RestartPlayback,
    /// What to do when a Blu-ray is put in a drive.
    pub play_on_insert: PlayOnInsert,
    /// What choosing a song or video does while another is playing.
    pub while_playing: WhilePlaying,
    /// Playing a song queues the rest of its album after it.
    pub queue_album: bool,
    /// Language of Bloom's own text.
    pub language: Language,
    /// Colour scheme.
    pub theme: Theme,
    /// Cut out animations (slides, fades, the artist picture's flight).
    pub reduce_motion: ReduceMotion,
    /// How big Bloom's text is.
    pub text_size: TextSize,
    /// Look for a newer Bloom at startup (not yet implemented).
    pub check_for_updates: bool,
}

impl Default for GeneralConfig {
    fn default() -> Self {
        Self {
            restart_playback: RestartPlayback::default(),
            play_on_insert: PlayOnInsert::default(),
            while_playing: WhilePlaying::default(),
            queue_album: true,
            language: Language::default(),
            theme: Theme::default(),
            reduce_motion: ReduceMotion::default(),
            text_size: TextSize::default(),
            check_for_updates: false,
        }
    }
}

/// Interface colour scheme.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
    Dark,
    Light,
    /// White on black, with yellow for what's selected or focused.
    #[serde(rename = "high-contrast")]
    HighContrast,
    /// Follow the desktop's light/dark preference (and its high-contrast
    /// setting).
    #[default]
    System,
}

impl Theme {
    pub const ALL: [Self; 4] = [Self::Dark, Self::Light, Self::HighContrast, Self::System];
}

/// Whether to cut out animations.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ReduceMotion {
    /// As the desktop asks (its "reduce animations" setting).
    #[default]
    System,
    On,
    Off,
}

impl ReduceMotion {
    pub const ALL: [Self; 3] = [Self::System, Self::On, Self::Off];
}

/// How big Bloom's text is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TextSize {
    /// As the desktop's text scaling says.
    #[default]
    System,
    /// 100%.
    Normal,
    /// 115%.
    Large,
    /// 130%.
    Larger,
    /// 150%.
    Largest,
}

impl TextSize {
    pub const ALL: [Self; 5] = [
        Self::System,
        Self::Normal,
        Self::Large,
        Self::Larger,
        Self::Largest,
    ];

    /// How much bigger than normal, given the desktop's text scaling (for
    /// `System`, kept to what the layout has room for).
    pub fn scale(self, desktop: f32) -> f32 {
        match self {
            Self::System => desktop.clamp(1.0, 1.5),
            Self::Normal => 1.0,
            Self::Large => 1.15,
            Self::Larger => 1.3,
            Self::Largest => 1.5,
        }
    }
}

/// Display language for Bloom's interface.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Language {
    /// Also the fallback for text missing in another language.
    #[default]
    #[serde(rename = "en-GB")]
    EnglishBritish,
    #[serde(rename = "en-US")]
    EnglishUs,
}

impl Language {
    pub const ALL: [Self; 2] = [Self::EnglishBritish, Self::EnglishUs];

    /// Locale code for the translations (`locales/app.yml`).
    pub fn code(self) -> &'static str {
        match self {
            Self::EnglishBritish => "en-GB",
            Self::EnglishUs => "en-US",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::EnglishBritish => "English (British)",
            Self::EnglishUs => "English (US)",
        }
    }
}

/// Whether to continue the last disc when Bloom starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum RestartPlayback {
    Always,
    Ask,
    #[default]
    Never,
}

impl RestartPlayback {
    pub const ALL: [Self; 3] = [Self::Always, Self::Ask, Self::Never];
}

impl<'de> Deserialize<'de> for RestartPlayback {
    /// Accepts `"always" | "ask" | "never"`, and the earlier boolean form
    /// (`true` = always, `false` = never).
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Repr {
            Bool(bool),
            Str(String),
        }
        match Repr::deserialize(d)? {
            Repr::Bool(true) => Ok(Self::Always),
            Repr::Bool(false) => Ok(Self::Never),
            Repr::Str(s) => match s.to_ascii_lowercase().as_str() {
                "always" => Ok(Self::Always),
                "ask" => Ok(Self::Ask),
                "never" => Ok(Self::Never),
                _ => Err(serde::de::Error::unknown_variant(
                    &s,
                    &["always", "ask", "never"],
                )),
            },
        }
    }
}

/// Whether to run MakeMKV to put a drive in LibreDrive mode, which 4K discs
/// need to be readable.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum UnlockDrive {
    Never,
    Ask,
    #[default]
    Always,
}

impl UnlockDrive {
    pub const ALL: [Self; 3] = [Self::Never, Self::Ask, Self::Always];
}

/// What choosing a song does while another is playing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WhilePlaying {
    /// Play it instead.
    Play,
    /// Play it after the songs already queued.
    #[default]
    Queue,
    Ask,
    /// Carry on with the song playing.
    Ignore,
}

impl WhilePlaying {
    pub const ALL: [Self; 4] = [Self::Play, Self::Queue, Self::Ask, Self::Ignore];
}

/// What to do when a Blu-ray is put in a drive.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PlayOnInsert {
    #[default]
    Never,
    Ask,
    Always,
}

impl PlayOnInsert {
    pub const ALL: [Self; 3] = [Self::Never, Self::Ask, Self::Always];
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct PlayerConfig {
    /// "auto", "A", "B" or "C". Automatic starts from the system's
    /// country, tries the others when a disc shows a region warning, and
    /// remembers what each disc needed.
    pub region: String,
    pub audio_language: String,
    pub menu_language: String,
    pub country_code: String,
    pub parental_age: u32,
    pub uhd: bool,
    /// Play the main title straight away on Blu-ray discs, without menus.
    pub skip_menus_bluray: bool,
    /// The same for 4K UHD discs…
    pub skip_menus_uhd: bool,
    /// …and for DVDs (their longest title).
    pub skip_menus_dvd: bool,
    /// When a 4K disc can't be decrypted because the drive isn't in
    /// LibreDrive mode: switch it on with MakeMKV.
    pub unlock_drive: UnlockDrive,
}

impl Default for PlayerConfig {
    fn default() -> Self {
        let d = PlayerSettings::default();
        Self {
            region: AUTO_REGION.into(),
            audio_language: d.audio_language,
            menu_language: d.menu_language,
            country_code: d.country_code,
            parental_age: d.parental_age,
            uhd: d.uhd,
            skip_menus_bluray: false,
            skip_menus_uhd: false,
            skip_menus_dvd: false,
            unlock_drive: UnlockDrive::default(),
        }
    }
}

pub const AUTO_REGION: &str = "auto";

impl PlayerConfig {
    /// The region chosen in Settings; `None` for Automatic (anything that
    /// isn't A, B or C).
    pub fn fixed_region(&self) -> Option<Region> {
        Region::from_letter(&self.region)
    }

    pub fn skip_menus(&self) -> SkipMenus {
        SkipMenus {
            bluray: self.skip_menus_bluray,
            uhd: self.skip_menus_uhd,
            dvd: self.skip_menus_dvd,
        }
    }

    /// The disc player's settings, with subtitles in `subtitle_language`
    /// (see [`Config::player_settings`]).
    pub fn to_settings(&self, subtitle_language: &str) -> PlayerSettings {
        let region = self
            .fixed_region()
            .unwrap_or_else(crate::regions::from_locale);
        PlayerSettings {
            region,
            audio_language: self.audio_language.clone(),
            subtitle_language: subtitle_language.to_string(),
            menu_language: self.menu_language.clone(),
            country_code: self.country_code.clone(),
            parental_age: self.parental_age,
            uhd: self.uhd,
            ..PlayerSettings::default()
        }
    }
}

pub fn project_dirs() -> Option<ProjectDirs> {
    ProjectDirs::from("", "", "bloom")
}

impl Config {
    pub fn default_path() -> Option<PathBuf> {
        project_dirs().map(|d| d.config_dir().join("config.toml"))
    }

    /// Load from `path`, or the default location. A missing file yields
    /// defaults.
    pub fn load(path: Option<&Path>) -> Result<Self> {
        let Some(path) = path.map(Path::to_path_buf).or_else(Self::default_path) else {
            return Ok(Self::default());
        };
        match std::fs::read_to_string(&path) {
            Ok(text) => {
                toml::from_str(&text).with_context(|| format!("parsing {}", path.display()))
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e).with_context(|| format!("reading {}", path.display())),
        }
    }

    /// Write to `path` (creating its directory), replacing it atomically.
    /// A file holding a credential is made readable by its owner only.
    pub fn save(&self, path: &Path) -> Result<()> {
        use std::os::unix::fs::PermissionsExt;
        let text = toml::to_string_pretty(self).context("serialising config")?;
        write_atomic(path, &text).with_context(|| format!("writing {}", path.display()))?;
        if self.has_secrets() {
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
                .with_context(|| format!("restricting {}", path.display()))?;
        }
        Ok(())
    }

    /// Directory for BD-J persistent storage and cache.
    pub fn storage_root() -> Option<PathBuf> {
        project_dirs().map(|d| d.data_dir().join("bdj"))
    }
}

/// Write via a temporary file + rename so a crash never leaves a torn file.
/// The existing file's permissions are kept (e.g. a config holding an API
/// key made owner-only stays that way).
pub fn write_atomic(path: &Path, text: &str) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, text)?;
    if let Ok(meta) = std::fs::metadata(path) {
        std::fs::set_permissions(&tmp, meta.permissions())?;
    }
    std::fs::rename(&tmp, path)
}

/// `folders` then `added`, without repeats.
fn library_roots(folders: &[PathBuf], added: &[PathBuf]) -> Vec<PathBuf> {
    let mut roots = folders.to_vec();
    for path in added {
        if !roots.contains(path) {
            roots.push(path.clone());
        }
    }
    roots
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn api_keys_come_from_the_environment_then_the_file_then_the_build() {
        let key =
            |env: Option<&str>, file, built_in| choose_key(env.map(String::from), file, built_in);
        assert_eq!(
            key(Some("env"), Some("file"), Some("built")).as_deref(),
            Some("env")
        );
        assert_eq!(
            key(None, Some(" file "), Some("built")).as_deref(),
            Some("file")
        );
        assert_eq!(
            key(Some(""), Some(""), Some("built")).as_deref(),
            Some("built")
        );
        assert_eq!(key(None, None, None), None);
    }

    #[test]
    fn save_round_trips() {
        let dir = std::env::temp_dir().join(format!("bloom-config-{}", std::process::id()));
        let path = dir.join("config.toml");
        let mut c = Config::default();
        c.general.restart_playback = RestartPlayback::Ask;
        c.player.region = "B".into();
        c.save(&path).unwrap();
        let back = Config::load(Some(&path)).unwrap();
        assert_eq!(back.general.restart_playback, RestartPlayback::Ask);
        assert!(
            std::fs::read_to_string(&path)
                .unwrap()
                .contains("restart_playback = \"ask\"")
        );
        assert_eq!(back.player.region, "B");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn language_defaults_to_british() {
        assert_eq!(Config::default().general.language, Language::EnglishBritish);
        let c: Config = toml::from_str("[general]\n").unwrap();
        assert_eq!(c.general.language, Language::EnglishBritish);
    }

    #[test]
    fn reset_keeps_only_hand_set_values() {
        let mut c = Config {
            keydb: Some(PathBuf::from("/keys/KEYDB.cfg")),
            ..Config::default()
        };
        c.opensubtitles.api_key = Some("secret".into());
        c.general.theme = Theme::Light;
        c.general.check_for_updates = true;
        c.audio.volume = 0.2;
        let r = c.reset();
        assert_eq!(r.keydb, c.keydb);
        assert_eq!(r.opensubtitles.api_key.as_deref(), Some("secret"));
        assert_eq!(r.general.theme, Theme::System);
        assert!(!r.general.check_for_updates);
        assert_eq!(r.audio.volume, AudioConfig::default().volume);
    }

    #[test]
    fn interface_defaults() {
        let i = Config::default().interface;
        assert!(!i.always_on_top);
        assert!(i.filename_in_title);
        assert!(!i.remember_window);
        assert!(!i.close_to_tray);
        assert!(!i.monochrome_tray_icon);
        assert!(!i.song_notifications);
        assert_eq!(i.fit_to_video, FitToVideo::Never);
        assert!(!i.start_compact);
        assert_eq!(i.auto_hide, AutoHide::Always);
        assert_eq!(i.hide_after_secs, 3);
        assert!(!i.pause_when_minimised);
        // A file without the section, or with only some keys, fills the rest.
        let c: Config = toml::from_str("[interface]\nfit_to_video = \"always\"\n").unwrap();
        assert!(c.interface.filename_in_title);
        assert_eq!(c.interface.fit_to_video, FitToVideo::Always);
    }

    #[test]
    fn update_checks_are_opt_in() {
        assert!(!Config::default().general.check_for_updates);
        let c: Config = toml::from_str("[general]\ncheck_for_updates = true\n").unwrap();
        assert!(c.general.check_for_updates);
    }

    #[test]
    fn theme_round_trips() {
        assert_eq!(Config::default().general.theme, Theme::System);
        let mut c = Config::default();
        c.general.theme = Theme::Light;
        let text = toml::to_string(&c).unwrap();
        assert!(text.contains("theme = \"light\""), "{text}");
        let back: Config = toml::from_str(&text).unwrap();
        assert_eq!(back.general.theme, Theme::Light);
    }

    #[test]
    fn language_round_trips() {
        let mut c = Config::default();
        c.general.language = Language::EnglishUs;
        let text = toml::to_string(&c).unwrap();
        assert!(text.contains("language = \"en-US\""), "{text}");
        let back: Config = toml::from_str(&text).unwrap();
        assert_eq!(back.general.language, Language::EnglishUs);
    }

    #[test]
    fn songs_chosen_while_playing_are_queued_by_default() {
        assert_eq!(Config::default().general.while_playing, WhilePlaying::Queue);
        assert!(Config::default().general.queue_album);
        let queue_album = |t: &str| toml::from_str::<Config>(t).map(|c| c.general.queue_album);
        assert!(
            queue_album("[general]\ntheme = \"dark\"").unwrap(),
            "on when unset"
        );
        assert!(!queue_album("[general]\nqueue_album = false").unwrap());
        let parse = |t: &str| toml::from_str::<Config>(t).map(|c| c.general.while_playing);
        assert_eq!(
            parse("[general]\nwhile_playing = \"ask\"").unwrap(),
            WhilePlaying::Ask
        );
        assert_eq!(parse("[general]").unwrap(), WhilePlaying::Queue);
    }

    #[test]
    fn restart_playback_accepts_old_booleans() {
        let parse = |t: &str| toml::from_str::<Config>(t).map(|c| c.general.restart_playback);
        assert_eq!(
            parse("[general]\nrestart_playback = true").unwrap(),
            RestartPlayback::Always
        );
        assert_eq!(
            parse("[general]\nrestart_playback = false").unwrap(),
            RestartPlayback::Never
        );
        assert_eq!(
            parse("[general]\nrestart_playback = \"Ask\"").unwrap(),
            RestartPlayback::Ask
        );
        assert_eq!(parse("").unwrap(), RestartPlayback::Never);
        assert!(parse("[general]\nrestart_playback = \"sometimes\"").is_err());
    }

    #[test]
    fn keeps_permissions_and_hides_key() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("bloom-perm-{}", std::process::id()));
        let path = dir.join("config.toml");
        let mut c = Config::default();
        c.opensubtitles.api_key = Some("secret".into());
        c.save(&path).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
        c.save(&path).unwrap();
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        assert_eq!(
            Config::load(Some(&path))
                .unwrap()
                .opensubtitles
                .api_key
                .as_deref(),
            Some("secret")
        );
        assert!(!format!("{c:?}").contains("secret"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn screenshot_dir_only_written_when_chosen() {
        let mut c = Config::default();
        assert!(!toml::to_string(&c).unwrap().contains("screenshot_dir"));
        c.video.screenshot_dir = Some(PathBuf::from("/tmp/shots"));
        let text = toml::to_string(&c).unwrap();
        let back: Config = toml::from_str(&text).unwrap();
        assert_eq!(back.video.screenshot_dir, c.video.screenshot_dir);
    }

    #[test]
    fn volume_curve() {
        let a = |volume, muted| {
            AudioConfig {
                volume,
                muted,
                ..Default::default()
            }
            .gain()
        };
        assert_eq!(a(1.0, false), 1.0);
        assert_eq!(a(0.0, false), 0.0);
        assert!((a(0.5, false) - 0.125).abs() < 1e-6, "half slider ≈ -18 dB");
        assert_eq!(a(1.0, true), 0.0);
        assert_eq!(a(4.0, false), 1.0, "clamped");
    }

    #[test]
    fn privacy_defaults_and_exclusions() {
        let p = Config::default().privacy;
        assert!(p.save_recent);
        assert!(p.remember_position);
        assert!(
            !toml::to_string(&Config::default())
                .unwrap()
                .contains("never_remember")
        );

        let mut c = Config::default();
        c.privacy.never_remember = vec![
            HistoryExclusion::new("Private", false).unwrap(),
            HistoryExclusion::new(r"^/media/.*\.iso$", true).unwrap(),
        ];
        let back: Config = toml::from_str(&toml::to_string(&c).unwrap()).unwrap();
        assert_eq!(back.privacy.never_remember, c.privacy.never_remember);
        let p = &back.privacy;
        assert!(p.excludes(Path::new("/discs/my private films"), None));
        assert!(p.excludes(Path::new("/dev/sr0"), Some("PRIVATE_DISC")));
        assert!(p.excludes(Path::new("/media/x/film.iso"), None));
        assert!(!p.excludes(Path::new("/media/x/film.iso.bak"), None));
        assert!(!p.excludes(Path::new("/dev/sr0"), Some("Interstellar")));
        assert!(HistoryExclusion::new("(unclosed", true).is_err());
        assert!(HistoryExclusion::new("(unclosed", false).is_ok());
    }

    #[test]
    fn listenbrainz_token_is_private() {
        use std::os::unix::fs::PermissionsExt;
        let lb = &Config::default().integrations.listenbrainz;
        assert!(!lb.scrobble, "opt-in");
        assert!(
            !toml::to_string(&Config::default())
                .unwrap()
                .contains("token")
        );

        let dir = std::env::temp_dir().join(format!("bloom-lb-{}", std::process::id()));
        let path = dir.join("config.toml");
        let mut c = Config::default();
        c.integrations.listenbrainz.scrobble = true;
        c.integrations.listenbrainz.token = Some("tok-secret".into());
        c.save(&path).unwrap();
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        let back = Config::load(Some(&path)).unwrap().integrations.listenbrainz;
        assert!(back.scrobble);
        assert_eq!(back.token.as_deref(), Some("tok-secret"));
        assert!(!format!("{c:?}").contains("tok-secret"));
        let r = c.reset();
        assert!(!r.integrations.listenbrainz.scrobble);
        assert_eq!(
            r.integrations.listenbrainz.token.as_deref(),
            Some("tok-secret")
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn librefm_session_is_private() {
        use std::os::unix::fs::PermissionsExt;
        assert!(!Config::default().integrations.librefm.scrobble, "opt-in");
        let dir = std::env::temp_dir().join(format!("bloom-lfm-{}", std::process::id()));
        let path = dir.join("config.toml");
        let mut c = Config::default();
        c.integrations.librefm.scrobble = true;
        c.integrations.librefm.username = Some("someone".into());
        c.integrations.librefm.session = Some("sk-secret".into());
        c.save(&path).unwrap();
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        let back = Config::load(Some(&path)).unwrap().integrations.librefm;
        assert!(back.scrobble);
        assert_eq!(back.session.as_deref(), Some("sk-secret"));
        assert!(!format!("{c:?}").contains("sk-secret"));
        let r = c.reset().integrations.librefm;
        assert!(!r.scrobble);
        assert_eq!(r.username.as_deref(), Some("someone"));
        assert_eq!(r.session.as_deref(), Some("sk-secret"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn equaliser_presets() {
        let mut eq = EqualiserConfig::default();
        assert_eq!(eq.gains(), None, "off by default");
        for preset in EqPreset::ALL {
            let Some(gains) = preset.gains() else {
                continue;
            };
            assert!(gains.iter().all(|g| g.abs() <= bloom_media::EQ_MAX_GAIN));
        }
        // Adjusting a preset starts from its curve.
        eq.preset = EqPreset::Rock;
        eq.set_band(0, 1.26);
        assert_eq!(eq.preset, EqPreset::Custom);
        let mut want = EqPreset::Rock.gains().unwrap();
        want[0] = 1.5;
        assert_eq!(eq.gains(), Some(want));
        eq.set_band(9, 40.0);
        assert_eq!(eq.custom[9], bloom_media::EQ_MAX_GAIN);
        let toml = toml::to_string(&eq).unwrap();
        assert!(toml.contains("preset = \"custom\""), "{toml}");
        assert_eq!(toml::from_str::<EqualiserConfig>(&toml).unwrap(), eq);
    }

    #[test]
    fn controls_defaults() {
        let c = Config::default().controls;
        assert_eq!(
            (
                c.micro_skip_secs,
                c.short_skip_secs,
                c.medium_skip_secs,
                c.long_skip_secs
            ),
            (3, 10, 60, 300)
        );
        assert_eq!(c.click, ClickAction::PlayPause);
        assert_eq!(c.double_click, DoubleClickAction::Nothing);
        assert_eq!(c.scroll, ScrollAction::Nothing);
        assert_eq!(c.horizontal_scroll, HorizontalScrollAction::Nothing);
        assert!(!c.natural_scrolling);
        assert!(!c.inertial_scrolling);
        let text = toml::to_string(&Config::default()).unwrap();
        assert!(!text.contains("[controls.shortcuts]"), "{text}");

        let c: Config = toml::from_str(
            "[controls]\ndouble_click = \"fullscreen\"\n[controls.shortcuts]\ntop_menu = \"t\"\n",
        )
        .unwrap();
        assert_eq!(c.controls.double_click, DoubleClickAction::Fullscreen);
        assert_eq!(c.controls.short_skip_secs, 10);
        assert_eq!(c.controls.shortcuts["top_menu"], "t");
    }

    #[test]
    fn parses_partial_config() {
        let c: Config =
            toml::from_str("keydb = \"/tmp/KEYDB.cfg\"\n[player]\nregion = \"b\"\n").unwrap();
        assert_eq!(c.keydb.as_deref(), Some(Path::new("/tmp/KEYDB.cfg")));
        assert_eq!(c.player_settings().region, Region::B);
        assert_eq!(c.player.audio_language, "eng");
    }
}

#[cfg(test)]
mod library_tests {
    use super::*;

    #[test]
    fn whats_added_counts_as_in_the_library() {
        let audio = AudioConfig {
            folders: vec!["/music".into()],
            added: vec!["/downloads/song.flac".into(), "/music/x.flac".into()],
            ..AudioConfig::default()
        };
        assert!(audio.holds(Path::new("/music/a/b.flac")));
        assert!(audio.holds(Path::new("/downloads/song.flac")));
        assert!(!audio.holds(Path::new("/downloads/other.flac")));
        assert!(
            !audio.holds(Path::new("/musical/b.flac")),
            "whole folder names"
        );
        assert_eq!(
            audio.roots().len(),
            3,
            "folders, then what's added (no repeats of the same path)"
        );
    }
}
