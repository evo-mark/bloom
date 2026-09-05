//! Blu-ray regions in "Automatic" mode: a first guess from where the
//! computer is set up for, and the region each disc turned out to need.
//! Stored at `$XDG_STATE_HOME/bloom/regions.toml`.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use bloom_disc::Region;
use serde::{Deserialize, Serialize};

use crate::config::{project_dirs, write_atomic};

/// The region to try first: the one for the country in the system's
/// locale (`en_GB.UTF-8` → B), else A.
pub fn from_locale() -> Region {
    ["LC_ALL", "LC_MESSAGES", "LANG"]
        .iter()
        .filter_map(|var| std::env::var(var).ok())
        .find(|v| !v.is_empty())
        .and_then(|locale| country_of(&locale).map(region_of_country))
        .unwrap_or(Region::A)
}

/// `en_GB.UTF-8@euro` → `GB`.
fn country_of(locale: &str) -> Option<String> {
    let rest = locale.split_once('_')?.1;
    let country = rest.split(['.', '@']).next()?;
    (country.len() == 2).then(|| country.to_ascii_uppercase())
}

/// Region A: the Americas and East and South-East Asia. Region C: China,
/// Russia, and Central and South Asia. Region B: everywhere else (Europe,
/// Africa, the Middle East, Oceania). A wrong guess costs one retry.
fn region_of_country(country: String) -> Region {
    const A: &[&str] = &[
        // North, Central and South America and the Caribbean.
        "US", "CA", "MX", "GT", "BZ", "SV", "HN", "NI", "CR", "PA", "CU", "JM", "HT", "DO", "PR",
        "BS", "BB", "TT", "AG", "DM", "GD", "KN", "LC", "VC", "AR", "BO", "BR", "CL", "CO", "EC",
        "GY", "PY", "PE", "SR", "UY", "VE", // East and South-East Asia.
        "JP", "KR", "KP", "TW", "HK", "MO", "PH", "ID", "MY", "SG", "TH", "VN", "KH", "LA", "BN",
        "MM", "TL",
    ];
    const C: &[&str] = &[
        "CN", "RU", "BY", "UA", "MN", "IN", "PK", "BD", "NP", "LK", "BT", "MV", "AF", "KZ", "UZ",
        "KG", "TJ", "TM",
    ];
    if A.contains(&country.as_str()) {
        Region::A
    } else if C.contains(&country.as_str()) {
        Region::C
    } else {
        Region::B
    }
}

/// The region each disc (by `DiscInfo::key`) plays with.
#[derive(Debug, Default, Serialize, Deserialize)]
pub struct DiscRegions {
    #[serde(default)]
    discs: HashMap<String, String>,
}

impl DiscRegions {
    pub fn default_path() -> Option<PathBuf> {
        let dirs = project_dirs()?;
        let dir = dirs.state_dir().unwrap_or(dirs.data_local_dir());
        Some(dir.join("regions.toml"))
    }

    pub fn load(path: &Path) -> Self {
        std::fs::read_to_string(path)
            .ok()
            .and_then(|t| {
                toml::from_str(&t)
                    .inspect_err(|e| tracing::warn!(error = %e, "ignoring unreadable disc regions"))
                    .ok()
            })
            .unwrap_or_default()
    }

    pub fn save(&self, path: &Path) {
        let result = toml::to_string_pretty(self)
            .map_err(std::io::Error::other)
            .and_then(|text| write_atomic(path, &text));
        if let Err(e) = result {
            tracing::warn!(error = %e, "could not save disc regions");
        }
    }

    pub fn get(&self, disc: &str) -> Option<Region> {
        self.discs.get(disc).and_then(|r| Region::from_letter(r))
    }

    pub fn set(&mut self, disc: String, region: Option<Region>) {
        match region {
            Some(r) => self.discs.insert(disc, r.letter().into()),
            None => self.discs.remove(&disc),
        };
    }

    pub fn all(&self) -> HashMap<String, Region> {
        self.discs
            .iter()
            .filter_map(|(disc, r)| Some((disc.clone(), Region::from_letter(r)?)))
            .collect()
    }

    pub fn clear(&mut self) {
        self.discs.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn region_from_locale_country() {
        assert_eq!(country_of("en_GB.UTF-8").as_deref(), Some("GB"));
        assert_eq!(country_of("de_DE@euro").as_deref(), Some("DE"));
        assert_eq!(country_of("C.UTF-8"), None);
        assert_eq!(region_of_country("GB".into()), Region::B);
        assert_eq!(region_of_country("US".into()), Region::A);
        assert_eq!(region_of_country("JP".into()), Region::A);
        assert_eq!(region_of_country("IN".into()), Region::C);
        assert_eq!(region_of_country("AU".into()), Region::B);
    }

    #[test]
    fn remembers_by_disc() {
        let mut r = DiscRegions::default();
        r.set("CABIN|The Cabin".into(), Some(Region::B));
        assert_eq!(r.get("CABIN|The Cabin"), Some(Region::B));
        let text = toml::to_string_pretty(&r).unwrap();
        let back: DiscRegions = toml::from_str(&text).unwrap();
        assert_eq!(back.all().get("CABIN|The Cabin"), Some(&Region::B));
        r.set("CABIN|The Cabin".into(), None);
        assert_eq!(r.get("CABIN|The Cabin"), None);
    }
}
