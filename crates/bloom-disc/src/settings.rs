//! Player settings (PSRs) that must be applied before playback starts.

/// Blu-ray playback region (PSR20).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Region {
    #[default]
    A,
    B,
    C,
}

impl Region {
    pub(crate) fn raw(self) -> u32 {
        match self {
            Region::A => 1,
            Region::B => 2,
            Region::C => 4,
        }
    }

    pub const ALL: [Self; 3] = [Self::A, Self::B, Self::C];

    /// "A", "B" or "C".
    pub fn letter(self) -> &'static str {
        match self {
            Region::A => "A",
            Region::B => "B",
            Region::C => "C",
        }
    }

    /// From "A", "B" or "C" (any case).
    pub fn from_letter(letter: &str) -> Option<Self> {
        match letter.trim().to_ascii_uppercase().as_str() {
            "A" => Some(Region::A),
            "B" => Some(Region::B),
            "C" => Some(Region::C),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlayerSettings {
    pub region: Region,
    /// ISO 639-2/T, e.g. `"eng"`.
    pub audio_language: String,
    /// ISO 639-2/T, e.g. `"eng"`.
    pub subtitle_language: String,
    /// ISO 639-2/T, e.g. `"eng"`.
    pub menu_language: String,
    /// ISO 3166-1 alpha-2, e.g. `"us"`.
    pub country_code: String,
    /// Parental-control age (255 = no restriction).
    pub parental_age: u32,
    /// Advertise UHD (profile 6) capabilities to the disc.
    pub uhd: bool,
    /// Let libbluray decode PG subtitles into overlays (instead of the
    /// player's own decoder).
    pub decode_pg: bool,
}

impl Default for PlayerSettings {
    fn default() -> Self {
        Self {
            region: Region::A,
            audio_language: "eng".into(),
            subtitle_language: "eng".into(),
            menu_language: "eng".into(),
            country_code: "us".into(),
            parental_age: 255,
            uhd: true,
            decode_pg: true,
        }
    }
}

/// Raw `bd_player_setting` ids (bluray.h).
pub(crate) mod id {
    pub const PARENTAL: u32 = 13;
    pub const AUDIO_LANG: u32 = 16;
    pub const PG_LANG: u32 = 17;
    pub const MENU_LANG: u32 = 18;
    pub const COUNTRY_CODE: u32 = 19;
    pub const REGION_CODE: u32 = 20;
    pub const PLAYER_PROFILE: u32 = 31;
    pub const DECODE_PG: u32 = 0x100;
    pub const PERSISTENT_ROOT: u32 = 0x200;
    pub const CACHE_ROOT: u32 = 0x201;
}

/// Profile 6 v3.1 (UHD) and Profile 5 v2.4 (3D-capable BD), player_settings.h.
pub(crate) const PROFILE_UHD: u32 = 0x0310;
pub(crate) const PROFILE_BD: u32 = (0x13 << 16) | 0x0240;
