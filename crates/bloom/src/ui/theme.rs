//! Colour themes. Each theme is a file in `themes/` (built into the app)
//! naming a colour for every role the interface draws with. Everything is
//! drawn with [`colors()`], the active theme's palette.

use std::sync::LazyLock;
use std::sync::atomic::{AtomicU8, Ordering};

use gpui::{Rgba, WindowAppearance};
use serde::Deserialize;

use crate::config::Theme;

/// Every colour role. Values in the files are `"#rrggbb"` or `"#rrggbbaa"`
/// (gpui reads them).
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Palette {
    // Window chrome.
    /// Window background (behind the empty state and dialogs).
    pub background: Rgba,
    /// Header bar, the sidebar rail and the playback controller.
    pub header: Rgba,
    /// Cards: menus, popovers, dialogs.
    pub surface: Rgba,
    /// Settings dialog's sidebar.
    pub sidebar: Rgba,
    /// Text fields and select buttons.
    pub field: Rgba,
    /// Secondary buttons.
    pub control: Rgba,
    pub border: Rgba,
    /// Hovered rows and buttons.
    pub hover: Rgba,

    // Text.
    pub text: Rgba,
    /// Secondary text, icons.
    pub muted: Rgba,
    /// Disabled items.
    pub disabled: Rgba,
    /// Placeholder text (e.g. "Loading…").
    pub faint: Rgba,

    // Accents.
    /// Filled buttons and selections.
    pub accent: Rgba,
    pub accent_hover: Rgba,
    /// Text on [`Palette::accent`].
    pub on_accent: Rgba,
    /// Ticks, headings, active tab underline, focus borders, active icons.
    pub highlight: Rgba,
    /// Background of selected chips and drop targets.
    pub highlight_tint: Rgba,
    pub logo: Rgba,
    /// The two-tone glow behind the logo on the home page.
    pub glow: Rgba,
    pub glow_alt: Rgba,
    pub success: Rgba,
    /// Filled stars of a rating.
    pub rating: Rgba,
    pub error: Rgba,
    /// Error banner.
    pub error_bg: Rgba,
    /// Buttons for destructive actions, and their text.
    pub danger: Rgba,
    pub danger_hover: Rgba,
    pub on_danger: Rgba,
    /// Dims the player behind modal dialogs.
    pub backdrop: Rgba,
    /// Small cards over the video (seek preview, notices).
    pub popover: Rgba,
    pub popover_border: Rgba,

    // Playback controller (its background is [`Palette::header`]).
    pub overlay_text: Rgba,
    pub overlay_muted: Rgba,
    pub overlay_hover: Rgba,
    pub seek_track: Rgba,
    pub seek_fill: Rgba,
    pub seek_hover_line: Rgba,
    pub playhead: Rgba,
    /// A song's waveform on the seek bar: still to play, and played.
    pub waveform: Rgba,
    pub waveform_played: Rgba,
    pub play: Rgba,
    pub play_hover: Rgba,
    pub play_icon: Rgba,
    pub volume_track: Rgba,
    /// Volume fill gradient.
    pub volume_from: Rgba,
    pub volume_to: Rgba,
    /// Slider knobs.
    pub knob: Rgba,

    // On the picture itself.
    /// Behind the video (letterbox) and loading thumbnails.
    pub video: Rgba,
    /// Text and icons drawn straight on the video.
    pub on_video: Rgba,
    /// Darkening behind text and buttons on the video.
    pub video_scrim: Rgba,
    /// Lighter darkening (picture-in-picture hover).
    pub video_shade: Rgba,
    /// Picture-in-picture buttons.
    pub video_button: Rgba,
    pub video_button_hover: Rgba,
    /// The stand-in picture behind Settings → Subtitles' preview: its
    /// top and bottom.
    pub subtitle_preview: Rgba,
    pub subtitle_preview_alt: Rgba,
}

static DARK: LazyLock<Palette> = LazyLock::new(|| parse(include_str!("../../themes/dark.toml")));
static LIGHT: LazyLock<Palette> = LazyLock::new(|| parse(include_str!("../../themes/light.toml")));
static HIGH_CONTRAST: LazyLock<Palette> =
    LazyLock::new(|| parse(include_str!("../../themes/high-contrast.toml")));

fn parse(text: &str) -> Palette {
    // The files are built in and checked by the tests.
    toml::from_str(text).expect("built-in theme file is valid")
}

/// The palette in use.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
enum Active {
    Dark,
    Light,
    HighContrast,
}

static ACTIVE: AtomicU8 = AtomicU8::new(Active::Dark as u8);

fn active() -> Active {
    match ACTIVE.load(Ordering::Relaxed) {
        1 => Active::Light,
        2 => Active::HighContrast,
        _ => Active::Dark,
    }
}

/// The active palette.
pub(super) fn colors() -> &'static Palette {
    match active() {
        Active::Dark => &DARK,
        Active::Light => &LIGHT,
        Active::HighContrast => &HIGH_CONTRAST,
    }
}

/// The high-contrast palette is in use.
pub(super) fn high_contrast() -> bool {
    active() == Active::HighContrast
}

/// Switch palettes for the chosen theme, given the desktop's appearance
/// and whether it asks for high contrast (both for [`Theme::System`]).
/// Returns `true` if the palette changed.
pub(super) fn apply(theme: Theme, appearance: WindowAppearance, desktop_contrast: bool) -> bool {
    let palette = match theme {
        Theme::Dark => Active::Dark,
        Theme::Light => Active::Light,
        Theme::HighContrast => Active::HighContrast,
        Theme::System if desktop_contrast => Active::HighContrast,
        Theme::System => match appearance {
            WindowAppearance::Light | WindowAppearance::VibrantLight => Active::Light,
            _ => Active::Dark,
        },
    };
    ACTIVE.swap(palette as u8, Ordering::Relaxed) != palette as u8
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn built_in_themes_parse() {
        // Every role present (deny_unknown_fields catches extras).
        let _ = &*DARK;
        let _ = &*LIGHT;
        let _ = &*HIGH_CONTRAST;
    }

    #[test]
    fn dark_theme_keeps_the_original_colours() {
        assert_eq!(DARK.text, gpui::rgb(0xf0f0f5));
        assert_eq!(DARK.header, gpui::rgb(0x16161a));
    }

    #[test]
    fn system_follows_the_desktop() {
        apply(Theme::System, WindowAppearance::Dark, false);
        assert_eq!(active(), Active::Dark);
        assert!(apply(Theme::System, WindowAppearance::Light, false));
        assert!(
            !apply(Theme::Light, WindowAppearance::Dark, false),
            "already light"
        );
        assert!(apply(Theme::Dark, WindowAppearance::Light, false));
        assert!(apply(Theme::System, WindowAppearance::Light, true));
        assert!(high_contrast(), "the desktop asks for high contrast");
        assert!(!apply(Theme::HighContrast, WindowAppearance::Dark, false));
        apply(Theme::Dark, WindowAppearance::Dark, false);
    }
}
