//! Keyboard shortcuts: every action that can have one, its default, and
//! the user's changes (Settings → Controls → Keyboard Shortcuts).

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::rc::Rc;

use gpui::{Action, App, KeyBinding, KeyBindingContextPredicate, Keystroke};
use rust_i18n::t;

use super::settings::SkipLength;
use super::*;

/// Playback shortcuts only apply while no text field has focus, so typing
/// (e.g. a subtitle search) doesn't pause the film or open the menu.
const PLAYER_KEYS: &str = "Player && !TextInput";
/// Space and Enter press the control Tab has moved to, rather than doing
/// what they do over the player.
const ACTIVATION_KEYS: &str = "Player && !TextInput && !KeyboardFocus";

/// Where a shortcut is listed in the editor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Group {
    General,
    Playback,
    DiscMenus,
}

impl Group {
    pub const ALL: [Self; 3] = [Self::General, Self::Playback, Self::DiscMenus];

    pub fn label(self) -> Cow<'static, str> {
        match self {
            Self::General => t!("shortcuts.group.general"),
            Self::Playback => t!("shortcuts.group.playback"),
            Self::DiscMenus => t!("shortcuts.group.disc_menus"),
        }
    }
}

/// An action that can have a keyboard shortcut.
pub(super) struct Shortcut {
    /// Stable name: the config key and (as `shortcut.<id>`) the
    /// translation key.
    pub id: &'static str,
    pub group: Group,
    /// gpui keystroke syntax; `""` for none.
    pub default: &'static str,
    /// Works everywhere, even while typing in a text field.
    global: bool,
    action: fn() -> Box<dyn Action>,
}

impl Shortcut {
    pub fn label(&self) -> Cow<'static, str> {
        t!(format!("shortcut.{}", self.id))
    }

    /// The keys currently assigned (`""`: none).
    pub fn keys<'a>(&'a self, changed: &'a BTreeMap<String, String>) -> &'a str {
        changed.get(self.id).map_or(self.default, String::as_str)
    }
}

macro_rules! shortcut {
    ($id:literal, $group:ident, $default:literal, $action:ident) => {
        shortcut!($id, $group, $default, $action, false)
    };
    ($id:literal, $group:ident, $default:literal, $action:ident, $global:literal) => {
        Shortcut {
            id: $id,
            group: Group::$group,
            default: $default,
            global: $global,
            action: || Box::new($action),
        }
    };
}

/// Every shortcut, in the editor's order.
pub(super) const SHORTCUTS: &[Shortcut] = &[
    shortcut!("open_file", General, "ctrl-o", OpenFile, true),
    shortcut!("open_folder", General, "ctrl-f", OpenFolder, true),
    shortcut!("open_disc", General, "ctrl-d", OpenDisc, true),
    shortcut!("eject", General, "ctrl-e", Eject, true),
    shortcut!("open_settings", General, "ctrl-,", OpenSettings, true),
    shortcut!("edit_shortcuts", General, "ctrl-/", EditShortcuts, true),
    shortcut!("fullscreen", General, "f11", ToggleFullscreen, true),
    shortcut!("screenshot", General, "ctrl-s", TakeScreenshot),
    shortcut!("quit", General, "ctrl-q", Quit, true),
    shortcut!("play_pause", Playback, "space", TogglePause),
    shortcut!("stop", Playback, "escape", StopPlayback, true),
    shortcut!("next_chapter", Playback, "pagedown", NextChapter),
    shortcut!("previous_chapter", Playback, "pageup", PreviousChapter),
    shortcut!("skip_intro", Playback, "i", SkipIntro),
    shortcut!("cycle_subtitles", Playback, "s", CycleSubtitles),
    shortcut!("cycle_audio", Playback, "l", CycleAudio),
    shortcut!("audio_earlier", Playback, "j", AudioEarlier),
    shortcut!("audio_later", Playback, "k", AudioLater),
    shortcut!("subtitles_earlier", Playback, "g", SubtitlesEarlier),
    shortcut!("subtitles_later", Playback, "h", SubtitlesLater),
    shortcut!("compact_controls", Playback, "c", ToggleCompactControls),
    shortcut!("skip_back_micro", Playback, "shift-left", SkipBackMicro),
    shortcut!(
        "skip_forward_micro",
        Playback,
        "shift-right",
        SkipForwardMicro
    ),
    shortcut!("skip_back_short", Playback, "alt-left", SkipBackShort),
    shortcut!(
        "skip_forward_short",
        Playback,
        "alt-right",
        SkipForwardShort
    ),
    shortcut!("skip_back_medium", Playback, "ctrl-left", SkipBackMedium),
    shortcut!(
        "skip_forward_medium",
        Playback,
        "ctrl-right",
        SkipForwardMedium
    ),
    shortcut!("skip_back_long", Playback, "ctrl-alt-left", SkipBackLong),
    shortcut!(
        "skip_forward_long",
        Playback,
        "ctrl-alt-right",
        SkipForwardLong
    ),
    shortcut!("menu_up", DiscMenus, "up", MenuUp),
    shortcut!("menu_down", DiscMenus, "down", MenuDown),
    shortcut!("menu_left", DiscMenus, "left", MenuLeft),
    shortcut!("menu_right", DiscMenus, "right", MenuRight),
    shortcut!("menu_enter", DiscMenus, "enter", MenuEnter),
    shortcut!("top_menu", DiscMenus, "m", TopMenu),
    shortcut!("popup_menu", DiscMenus, "p", PopupMenu),
    shortcut!("color_red", DiscMenus, "f1", ColorRed),
    shortcut!("color_green", DiscMenus, "f2", ColorGreen),
    shortcut!("color_yellow", DiscMenus, "f3", ColorYellow),
    shortcut!("color_blue", DiscMenus, "f4", ColorBlue),
];

/// The playback shortcut that runs `action`, if any (Stop excepted: it
/// ends what a toast would be shown over).
pub(super) fn playback_shortcut(action: &dyn Action) -> Option<&'static Shortcut> {
    SHORTCUTS
        .iter()
        .filter(|s| s.group == Group::Playback && s.id != "stop")
        .find(|s| (s.action)().partial_eq(action))
}

/// The skip a playback shortcut makes: its length, and whether forward.
pub(super) fn skip_of(id: &str) -> Option<(SkipLength, bool)> {
    let (forward, length) = match id.strip_prefix("skip_forward_") {
        Some(l) => (true, l),
        None => (false, id.strip_prefix("skip_back_")?),
    };
    let length = match length {
        "micro" => SkipLength::Micro,
        "short" => SkipLength::Short,
        "medium" => SkipLength::Medium,
        "long" => SkipLength::Long,
        _ => return None,
    };
    Some((length, forward))
}

/// Replace the app's key bindings with the shortcuts as configured.
/// Escape always closes dialogs, even when Stop has another key.
pub(super) fn apply(changed: &BTreeMap<String, String>, cx: &mut App) {
    let player = Rc::new(KeyBindingContextPredicate::parse(PLAYER_KEYS).expect("valid context"));
    let activation =
        Rc::new(KeyBindingContextPredicate::parse(ACTIVATION_KEYS).expect("valid context"));
    let mut bindings = Vec::new();
    for s in SHORTCUTS {
        let keys = s.keys(changed);
        if keys.is_empty() {
            continue;
        }
        // A global shortcut given keys that type text (e.g. "x") would fire
        // while typing in a field: it only works over the player then.
        let global = s.global && !types_text(keys);
        let context = (!global).then(|| {
            // Arrows too: they move a slider or list Tab has moved to.
            if matches!(
                split_keys(keys).1,
                "space" | "enter" | "left" | "right" | "up" | "down" | "home" | "end"
            ) {
                activation.clone()
            } else {
                player.clone()
            }
        });
        match KeyBinding::load(keys, (s.action)(), context, false, None, cx) {
            Ok(b) => bindings.push(b),
            Err(e) => {
                tracing::warn!(shortcut = s.id, keys, error = %e, "ignoring invalid shortcut")
            }
        }
    }
    if !SHORTCUTS
        .iter()
        .any(|s| s.keys(changed) == "escape" && s.id == "stop")
    {
        bindings.push(KeyBinding::new("escape", Dismiss, None));
    }
    bindings.push(KeyBinding::new("tab", FocusNext, None));
    bindings.push(KeyBinding::new("shift-tab", FocusPrev, None));
    cx.clear_key_bindings();
    cx.bind_keys(bindings);
}

/// Whether `keys` would type into a text field: a character or Space /
/// Enter / Backspace, alone or with Shift.
fn types_text(keys: &str) -> bool {
    let (modifiers, key) = split_keys(keys);
    modifiers.iter().all(|&m| m == "shift")
        && (key.chars().count() == 1 || matches!(key, "space" | "enter" | "backspace"))
}

/// Remove every binding (while the editor waits for a new shortcut, so the
/// key reaches it instead of doing something).
pub(super) fn suspend(cx: &mut App) {
    cx.clear_key_bindings();
}

/// A pressed key in shortcut syntax (`"ctrl-shift-s"`), or `None` for a
/// modifier on its own.
pub(super) fn from_keystroke(k: &Keystroke) -> Option<String> {
    if k.is_modifier_key() || k.key.is_empty() {
        return None;
    }
    let m = k.modifiers;
    let mut s = String::new();
    for (on, name) in [
        (m.control, "ctrl-"),
        (m.alt, "alt-"),
        (m.shift, "shift-"),
        (m.platform, "super-"),
        (m.function, "fn-"),
    ] {
        if on {
            s.push_str(name);
        }
    }
    s.push_str(&k.key);
    Some(s)
}

/// The keys assigned to the shortcut `id`, as written in a menu: "Ctrl+S" (`""`: none).
pub(super) fn menu_keys(id: &str, changed: &BTreeMap<String, String>) -> String {
    SHORTCUTS
        .iter()
        .find(|s| s.id == id)
        .map(|s| s.keys(changed))
        .filter(|keys| !keys.is_empty())
        .map_or_else(String::new, |keys| key_caps(keys).join("+"))
}

/// The keys of a shortcut as shown on key caps: `"ctrl-alt-left"` →
/// `["Ctrl", "Alt", "←"]`.
pub(super) fn key_caps(keys: &str) -> Vec<String> {
    let (modifiers, key) = split_keys(keys);
    modifiers.into_iter().chain([key]).map(key_name).collect()
}

/// A shortcut's modifiers and key: `"ctrl-alt-left"` → `(["ctrl", "alt"],
/// "left")`. Modifiers end in '-'; whatever is left (which may itself be
/// "-") is the key.
fn split_keys(keys: &str) -> (Vec<&str>, &str) {
    let mut modifiers = Vec::new();
    let mut rest = keys;
    while let Some(i) = rest.find('-').filter(|&i| i > 0) {
        let (m, tail) = rest.split_at(i);
        if !matches!(m, "ctrl" | "alt" | "shift" | "super" | "cmd" | "win" | "fn") {
            break;
        }
        modifiers.push(m);
        rest = &tail[1..];
    }
    (modifiers, rest)
}

fn key_name(key: &str) -> String {
    let named = match key {
        "ctrl" => "Ctrl",
        "alt" => "Alt",
        "shift" => "Shift",
        "super" | "cmd" | "win" => "Super",
        "fn" => "Fn",
        "left" => "←",
        "right" => "→",
        "up" => "↑",
        "down" => "↓",
        "space" => "Space",
        "enter" => "Enter",
        "escape" => "Esc",
        "tab" => "Tab",
        "backspace" => "Backspace",
        "delete" => "Delete",
        "insert" => "Insert",
        "home" => "Home",
        "end" => "End",
        "pageup" => "Page Up",
        "pagedown" => "Page Down",
        _ => "",
    };
    if !named.is_empty() {
        return named.to_string();
    }
    // f1…f24 and letters in capitals; punctuation as it is.
    key.to_uppercase()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_unique_and_defaults_distinct() {
        let mut ids: Vec<_> = SHORTCUTS.iter().map(|s| s.id).collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), SHORTCUTS.len());
        let mut keys: Vec<_> = SHORTCUTS.iter().map(|s| s.default).collect();
        keys.sort();
        keys.dedup();
        assert_eq!(keys.len(), SHORTCUTS.len());
        for s in SHORTCUTS {
            assert!(Keystroke::parse(s.default).is_ok(), "{}", s.id);
        }
    }

    #[test]
    fn changed_keys_win() {
        let stop = SHORTCUTS.iter().find(|s| s.id == "stop").unwrap();
        let mut changed = BTreeMap::new();
        assert_eq!(stop.keys(&changed), "escape");
        changed.insert("stop".into(), String::new());
        assert_eq!(stop.keys(&changed), "");
    }

    #[test]
    fn text_keys_are_never_global() {
        assert!(types_text("x"));
        assert!(types_text("shift-x"));
        assert!(types_text("space"));
        assert!(!types_text("ctrl-x"));
        assert!(!types_text("escape"));
        assert!(!types_text("f11"));
        assert!(!types_text("left"));
    }

    #[test]
    fn playback_actions_found() {
        let s = playback_shortcut(&SkipBackShort).unwrap();
        assert_eq!(s.id, "skip_back_short");
        assert!(playback_shortcut(&StopPlayback).is_none());
        assert!(playback_shortcut(&OpenSettings).is_none());
        assert!(matches!(skip_of(s.id), Some((SkipLength::Short, false))));
        assert!(matches!(
            skip_of("skip_forward_long"),
            Some((SkipLength::Long, true))
        ));
        assert!(skip_of("play_pause").is_none());
    }

    #[test]
    fn caps() {
        assert_eq!(key_caps("ctrl-alt-left"), ["Ctrl", "Alt", "←"]);
        assert_eq!(key_caps("ctrl--"), ["Ctrl", "-"]);
        assert_eq!(key_caps("-"), ["-"]);
        assert_eq!(key_caps("f11"), ["F11"]);
        assert_eq!(key_caps("ctrl-,"), ["Ctrl", ","]);
        assert_eq!(key_caps("pagedown"), ["Page Down"]);
    }

    #[test]
    fn records_keystrokes() {
        let k = Keystroke::parse("ctrl-shift-s").unwrap();
        assert_eq!(from_keystroke(&k).as_deref(), Some("ctrl-shift-s"));
        let k = Keystroke::parse("shift").unwrap();
        assert_eq!(from_keystroke(&k), None);
    }
}
