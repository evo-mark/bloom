//! Your own corrections to the Videos page ("Edit details…"): a film's or
//! show's title, year, edition, or the TheTVDB entry it is. Kept in
//! `$XDG_CONFIG_HOME/bloom/video-overrides.toml`, which can be edited by
//! hand too:
//!
//! ```toml
//! [films."/home/me/Videos/Brazil.mkv"]
//! title = "Brazil"
//! year = 1985
//! edition = "Director's Cut"
//!
//! [shows.buffythevampireslayer]
//! tvdb_id = 70327
//! ```
//!
//! They win over what file names say and what TheTVDB says.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// One film's or show's corrections; what's left out is worked out as
/// usual.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Override {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub year: Option<u32>,
    /// Shown beside a film's title ("Director's Cut", "Bonus Disc").
    #[serde(skip_serializing_if = "Option::is_none")]
    pub edition: Option<String>,
    /// The TheTVDB entry it is, instead of the one searching finds.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tvdb_id: Option<u64>,
    /// A picture of your choosing for its poster.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub poster: Option<PathBuf>,
}

impl Override {
    /// The poster chosen, if it's still there.
    pub fn poster(&self) -> Option<PathBuf> {
        self.poster.clone().filter(|p| p.is_file())
    }
}

impl Override {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Overrides {
    /// By the film's file or Blu-ray folder.
    pub films: BTreeMap<String, Override>,
    /// By the show's key (its name squashed, and year, as file names give
    /// them: [`crate::videos::Show::override_key`]).
    pub shows: BTreeMap<String, Override>,
}

impl Overrides {
    pub fn default_path() -> Option<PathBuf> {
        crate::config::project_dirs().map(|d| d.config_dir().join("video-overrides.toml"))
    }

    /// The overrides at `path` (none if it isn't there or can't be read).
    pub fn load(path: &Path) -> Self {
        let Ok(text) = std::fs::read_to_string(path) else {
            return Self::default();
        };
        toml::from_str(&text)
            .inspect_err(|e| tracing::warn!(error = %e, "ignoring unreadable video overrides"))
            .unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        let text = toml::to_string_pretty(self).map_err(std::io::Error::other)?;
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        crate::config::write_atomic(path, &text)
    }

    pub fn film(&self, path: &Path) -> Option<&Override> {
        self.films.get(path.to_string_lossy().as_ref())
    }

    pub fn show(&self, key: &str) -> Option<&Override> {
        self.shows.get(key)
    }

    /// Set a film's corrections (an empty one removes them).
    pub fn set_film(&mut self, path: &Path, value: Override) {
        let key = path.to_string_lossy().into_owned();
        if value.is_empty() {
            self.films.remove(&key);
        } else {
            self.films.insert(key, value);
        }
    }

    /// Set a show's corrections (an empty one removes them).
    pub fn set_show(&mut self, key: &str, value: Override) {
        if value.is_empty() {
            self.shows.remove(key);
        } else {
            self.shows.insert(key.to_string(), value);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saves_only_whats_set_and_reads_it_back() {
        let dir = std::env::temp_dir().join(format!("bloom-overrides-{}", std::process::id()));
        let path = dir.join("video-overrides.toml");
        let mut overrides = Overrides::default();
        overrides.set_film(
            Path::new("/v/Brazil.mkv"),
            Override {
                edition: Some("Director's Cut".into()),
                ..Override::default()
            },
        );
        overrides.set_show(
            "buffy",
            Override {
                tvdb_id: Some(70327),
                ..Override::default()
            },
        );
        overrides.save(&path).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(
            !text.contains("title"),
            "unset fields are left out:\n{text}"
        );

        let back = Overrides::load(&path);
        assert_eq!(back, overrides);
        assert_eq!(
            back.film(Path::new("/v/Brazil.mkv"))
                .unwrap()
                .edition
                .as_deref(),
            Some("Director's Cut")
        );

        let mut back = back;
        back.set_show("buffy", Override::default());
        assert!(back.show("buffy").is_none(), "an empty override goes");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
