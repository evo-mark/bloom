//! User configuration, stored at `$XDG_CONFIG_HOME/bloom/config.toml`.
//!
//! Decryption keys are never bundled with Bloom. Users point `keydb` at
//! their own libaacs `KEYDB.cfg`, or leave it unset to let libaacs search
//! its default locations (`~/.config/aacs/KEYDB.cfg`, …).

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use bloom_disc::{PlayerSettings, Region};
use directories::ProjectDirs;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// Path to a user-supplied libaacs `KEYDB.cfg`.
    pub keydb: Option<PathBuf>,
    /// Default disc device / folder to open on launch.
    pub default_source: Option<PathBuf>,
    pub general: GeneralConfig,
    pub video: VideoConfig,
    pub audio: AudioConfig,
    pub player: PlayerConfig,
    pub opensubtitles: OpenSubtitlesConfig,
}

/// OpenSubtitles search (Subtitles → Search OpenSubtitles…).
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct OpenSubtitlesConfig {
    /// API key from opensubtitles.com. Kept out of the source tree; the
    /// `BLOOM_OPENSUBTITLES_API_KEY` environment variable overrides it.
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

impl OpenSubtitlesConfig {
    /// The key to use: environment variable first, then the config file.
    pub fn api_key(&self) -> Option<String> {
        std::env::var(crate::opensubtitles::API_KEY_ENV)
            .ok()
            .or_else(|| self.api_key.clone())
            .map(|k| k.trim().to_string())
            .filter(|k| !k.is_empty())
    }
}

/// Settings → Video.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct VideoConfig {
    /// Blend neighbouring frames on the refresh where the picture changes,
    /// so film frame rates move evenly on displays that aren't a multiple.
    pub frame_blending: bool,
    /// Where Take Screenshot saves. `None`: the default
    /// ([`crate::screenshot::default_folder`]).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub screenshot_dir: Option<PathBuf>,
}

impl Default for VideoConfig {
    fn default() -> Self {
        Self {
            frame_blending: true,
            screenshot_dir: None,
        }
    }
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
}

impl Default for AudioConfig {
    fn default() -> Self {
        Self {
            volume: 1.0,
            muted: false,
            device: None,
            device_name: None,
        }
    }
}

impl AudioConfig {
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

/// Settings → General.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct GeneralConfig {
    /// On launch, continue playing the disc and position from last time.
    pub restart_playback: RestartPlayback,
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

    pub fn label(self) -> &'static str {
        match self {
            Self::Always => "Always",
            Self::Ask => "Ask",
            Self::Never => "Never",
        }
    }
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

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct PlayerConfig {
    /// "A", "B" or "C".
    pub region: String,
    pub audio_language: String,
    pub subtitle_language: String,
    pub menu_language: String,
    pub country_code: String,
    pub parental_age: u32,
    pub uhd: bool,
}

impl Default for PlayerConfig {
    fn default() -> Self {
        let d = PlayerSettings::default();
        Self {
            region: "A".into(),
            audio_language: d.audio_language,
            subtitle_language: d.subtitle_language,
            menu_language: d.menu_language,
            country_code: d.country_code,
            parental_age: d.parental_age,
            uhd: d.uhd,
        }
    }
}

impl PlayerConfig {
    pub fn to_settings(&self) -> PlayerSettings {
        let region = match self.region.trim().to_ascii_uppercase().as_str() {
            "B" => Region::B,
            "C" => Region::C,
            _ => Region::A,
        };
        PlayerSettings {
            region,
            audio_language: self.audio_language.clone(),
            subtitle_language: self.subtitle_language.clone(),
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
    pub fn save(&self, path: &Path) -> Result<()> {
        let text = toml::to_string_pretty(self).context("serialising config")?;
        write_atomic(path, &text).with_context(|| format!("writing {}", path.display()))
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

#[cfg(test)]
mod tests {
    use super::*;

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
    fn parses_partial_config() {
        let c: Config =
            toml::from_str("keydb = \"/tmp/KEYDB.cfg\"\n[player]\nregion = \"b\"\n").unwrap();
        assert_eq!(c.keydb.as_deref(), Some(Path::new("/tmp/KEYDB.cfg")));
        assert_eq!(c.player.to_settings().region, Region::B);
        assert_eq!(c.player.audio_language, "eng");
    }
}
