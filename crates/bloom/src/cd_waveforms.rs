//! Audio CD tracks' waveforms, measured in the background when the disc
//! goes in (a CD can't be read for one while it plays) and kept by disc,
//! at `$XDG_CACHE_HOME/bloom/cd-waveforms/<MusicBrainz disc ID>.json`.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

use crate::config::{project_dirs, write_atomic};

/// One disc's waveforms, by track number.
pub type DiscWaveforms = BTreeMap<u8, Arc<[f32]>>;

fn path(disc_id: &str) -> Option<PathBuf> {
    // Disc IDs are letters, digits, '.', '_' and '-': safe as file names.
    if disc_id.is_empty()
        || !disc_id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
    {
        return None;
    }
    Some(
        project_dirs()?
            .cache_dir()
            .join("cd-waveforms")
            .join(format!("{disc_id}.json")),
    )
}

/// The waveforms measured for the disc before (none if it's new).
pub fn load(disc_id: &str) -> DiscWaveforms {
    let Some(text) = path(disc_id).and_then(|p| std::fs::read_to_string(p).ok()) else {
        return DiscWaveforms::new();
    };
    let stored: BTreeMap<u8, Vec<f32>> = serde_json::from_str(&text)
        .inspect_err(|e| tracing::warn!(error = %e, "ignoring unreadable CD waveforms"))
        .unwrap_or_default();
    stored.into_iter().map(|(n, l)| (n, l.into())).collect()
}

/// Keep the disc's waveforms. Writes a file: not on the UI thread.
pub fn save(disc_id: &str, waveforms: &DiscWaveforms) {
    let Some(path) = path(disc_id) else {
        return;
    };
    // Two decimal places are plenty for bars.
    let stored: BTreeMap<u8, Vec<f32>> = waveforms
        .iter()
        .map(|(n, l)| (*n, l.iter().map(|v| (v * 100.0).round() / 100.0).collect()))
        .collect();
    let text = serde_json::to_string(&stored).unwrap_or_default();
    if let Err(e) = write_atomic(&path, &text) {
        tracing::warn!(error = %e, "could not save CD waveforms");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_disc_ids_name_files() {
        assert!(path("Wn8eRBtfLDfM0qjYPdxrz.zRvH4-").is_some());
        assert!(path("../../etc/passwd").is_none());
        assert!(path("").is_none());
    }
}
