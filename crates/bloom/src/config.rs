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
    pub player: PlayerConfig,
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

    /// Directory for BD-J persistent storage and cache.
    pub fn storage_root() -> Option<PathBuf> {
        project_dirs().map(|d| d.data_dir().join("bdj"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_partial_config() {
        let c: Config =
            toml::from_str("keydb = \"/tmp/KEYDB.cfg\"\n[player]\nregion = \"b\"\n").unwrap();
        assert_eq!(c.keydb.as_deref(), Some(Path::new("/tmp/KEYDB.cfg")));
        assert_eq!(c.player.to_settings().region, Region::B);
        assert_eq!(c.player.audio_language, "eng");
    }
}
