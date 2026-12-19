//! The desktop's accessibility preferences: high contrast and reduced
//! motion, from the desktop portal's settings (`org.freedesktop.appearance`:
//! `contrast` and `reduced-motion`), else GNOME's (`high-contrast`,
//! `enable-animations`), which its portal passes on. Read on a background
//! thread, at the start and again whenever the desktop changes them.

use std::collections::HashMap;

use zbus::blocking::{Connection, Proxy};
use zbus::zvariant::{OwnedValue, Value};

const APPEARANCE: &str = "org.freedesktop.appearance";
const GNOME_INTERFACE: &str = "org.gnome.desktop.interface";
const GNOME_A11Y: &str = "org.gnome.desktop.a11y.interface";

/// What the desktop asks for (`false` where it doesn't say).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct DesktopPrefs {
    pub high_contrast: bool,
    pub reduce_motion: bool,
}

/// The settings that decide [`DesktopPrefs`], as the portal has them.
#[derive(Debug, Default)]
struct Known {
    /// `org.freedesktop.appearance`'s: 1 = high contrast / reduce motion.
    contrast: Option<u32>,
    reduced_motion: Option<u32>,
    /// GNOME's.
    gnome_high_contrast: Option<bool>,
    gnome_animations: Option<bool>,
}

impl Known {
    fn prefs(&self) -> DesktopPrefs {
        DesktopPrefs {
            high_contrast: match self.contrast {
                Some(c) => c == 1,
                None => self.gnome_high_contrast.unwrap_or(false),
            },
            reduce_motion: match self.reduced_motion {
                Some(m) => m == 1,
                None => self.gnome_animations == Some(false),
            },
        }
    }

    /// Note a setting; `false` if it isn't one of these.
    fn set(&mut self, namespace: &str, key: &str, value: &Value<'_>) -> bool {
        let value = unwrap(value);
        match (namespace, key) {
            (APPEARANCE, "contrast") => self.contrast = as_u32(value),
            (APPEARANCE, "reduced-motion") => self.reduced_motion = as_u32(value),
            (GNOME_A11Y, "high-contrast") => self.gnome_high_contrast = as_bool(value),
            (GNOME_INTERFACE, "enable-animations") => self.gnome_animations = as_bool(value),
            _ => return false,
        }
        true
    }
}

/// A value, out of the variants the portal wraps it in.
fn unwrap<'a>(value: &'a Value<'a>) -> &'a Value<'a> {
    match value {
        Value::Value(inner) => unwrap(inner),
        other => other,
    }
}

fn as_u32(value: &Value<'_>) -> Option<u32> {
    match value {
        Value::U32(n) => Some(*n),
        Value::I32(n) => u32::try_from(*n).ok(),
        Value::U8(n) => Some(u32::from(*n)),
        _ => None,
    }
}

fn as_bool(value: &Value<'_>) -> Option<bool> {
    match value {
        Value::Bool(b) => Some(*b),
        _ => None,
    }
}

/// Watch the desktop's preferences: `on_change` is called with them at
/// once (if the portal answers) and each time they change.
pub fn watch(on_change: impl Fn(DesktopPrefs) + Send + 'static) {
    let spawned = std::thread::Builder::new()
        .name("desktop-prefs".into())
        .spawn(move || {
            if let Err(e) = run(on_change) {
                tracing::debug!(error = %e, "can't read the desktop's accessibility settings");
            }
        });
    if let Err(e) = spawned {
        tracing::warn!(error = %e, "couldn't start watching the desktop's settings");
    }
}

fn run(on_change: impl Fn(DesktopPrefs)) -> zbus::Result<()> {
    let conn = Connection::session()?;
    let portal = Proxy::new(
        &conn,
        "org.freedesktop.portal.Desktop",
        "/org/freedesktop/portal/desktop",
        "org.freedesktop.portal.Settings",
    )?;
    let mut known = Known::default();
    // Everything in the namespaces wanted, in one call.
    let all: HashMap<String, HashMap<String, OwnedValue>> = portal
        .call("ReadAll", &(vec![APPEARANCE, GNOME_INTERFACE, GNOME_A11Y],))
        .unwrap_or_default();
    for (namespace, settings) in &all {
        for (key, value) in settings {
            known.set(namespace, key, value);
        }
    }
    let mut last = known.prefs();
    on_change(last);

    for signal in portal.receive_signal("SettingChanged")? {
        let Ok((namespace, key, value)) =
            signal.body().deserialize::<(String, String, OwnedValue)>()
        else {
            continue;
        };
        if known.set(&namespace, &key, &value) && known.prefs() != last {
            last = known.prefs();
            on_change(last);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_portals_own_settings_come_first() {
        let mut known = Known::default();
        assert_eq!(known.prefs(), DesktopPrefs::default());
        known.set(GNOME_INTERFACE, "enable-animations", &Value::Bool(false));
        known.set(GNOME_A11Y, "high-contrast", &Value::Bool(true));
        assert_eq!(
            known.prefs(),
            DesktopPrefs {
                high_contrast: true,
                reduce_motion: true
            }
        );
        // Wrapped in a variant, as the portal sends it.
        let no_preference = Value::Value(Box::new(Value::U32(0)));
        known.set(APPEARANCE, "contrast", &no_preference);
        known.set(APPEARANCE, "reduced-motion", &no_preference);
        assert_eq!(known.prefs(), DesktopPrefs::default());
        known.set(APPEARANCE, "reduced-motion", &Value::U32(1));
        assert!(known.prefs().reduce_motion);
        assert!(!known.set("org.other", "reduced-motion", &Value::U32(1)));
    }
}
