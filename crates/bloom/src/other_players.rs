//! Noticing another program start playing (Settings → Audio → "Pause for
//! other players").
//!
//! Media players, browsers playing video and the like publish MPRIS
//! (`org.mpris.MediaPlayer2.*`) on the session bus, as Bloom does; when one
//! starts playing, its `PlaybackStatus` changes to `Playing`. Notification
//! sounds and other short blips don't publish MPRIS, so they don't count.

use std::collections::HashMap;

use zbus::MatchRule;
use zbus::blocking::{Connection, MessageIterator};
use zbus::message::Type;
use zbus::names::BusName;
use zbus::zvariant::OwnedValue;

const PLAYER_INTERFACE: &str = "org.mpris.MediaPlayer2.Player";

/// Watch the session bus on a thread of its own; the receiver gets a
/// message each time another program's player starts playing.
pub fn watch() -> async_channel::Receiver<()> {
    let (tx, rx) = async_channel::unbounded();
    let spawned = std::thread::Builder::new()
        .name("other-players".into())
        .spawn(move || {
            if let Err(e) = run(&tx) {
                tracing::warn!(error = %e, "can't watch other media players");
            }
        });
    if let Err(e) = spawned {
        tracing::warn!(error = %e, "can't watch other media players");
    }
    rx
}

fn run(tx: &async_channel::Sender<()>) -> zbus::Result<()> {
    let conn = Connection::session()?;
    let rule = MatchRule::builder()
        .msg_type(Type::Signal)
        .interface("org.freedesktop.DBus.Properties")?
        .member("PropertiesChanged")?
        .path("/org/mpris/MediaPlayer2")?
        .build();
    let messages = MessageIterator::for_match_rule(rule, &conn, None)?;
    let bus = zbus::blocking::fdo::DBusProxy::new(&conn)?;
    // Whether each sender (a unique bus name) is Bloom itself.
    let mut ours: HashMap<String, bool> = HashMap::new();
    let me = std::process::id();
    for msg in messages {
        let Ok(msg) = msg else { continue };
        let Ok((interface, changed, _)) =
            msg.body()
                .deserialize::<(String, HashMap<String, OwnedValue>, Vec<String>)>()
        else {
            continue;
        };
        if interface != PLAYER_INTERFACE || !changed.get("PlaybackStatus").is_some_and(playing) {
            continue;
        }
        let header = msg.header();
        let Some(sender) = header.sender() else {
            continue;
        };
        let is_ours = *ours.entry(sender.to_string()).or_insert_with(|| {
            bus.get_connection_unix_process_id(BusName::Unique(sender.clone()))
                .is_ok_and(|pid| pid == me)
        });
        if is_ours {
            continue;
        }
        tracing::debug!(%sender, "another player started playing");
        if tx.send_blocking(()).is_err() {
            return Ok(()); // Bloom's closing
        }
    }
    Ok(())
}

fn playing(status: &OwnedValue) -> bool {
    status.downcast_ref::<&str>().is_ok_and(|s| s == "Playing")
}

#[cfg(test)]
mod tests {
    use std::process::Command;
    use std::time::Duration;

    /// Needs a session bus and `gdbus`:
    /// `cargo test -p bloom other_players -- --ignored`
    #[test]
    #[ignore]
    fn hears_another_player_start() {
        let rx = super::watch();
        std::thread::sleep(Duration::from_millis(500));
        let emit = |status: &str| {
            let ok = Command::new("gdbus")
                // Not an AppImage's libraries, if run from one.
                .env_remove("LD_LIBRARY_PATH")
                .args([
                    "emit",
                    "--session",
                    "--object-path",
                    "/org/mpris/MediaPlayer2",
                    "--signal",
                    "org.freedesktop.DBus.Properties.PropertiesChanged",
                    "'org.mpris.MediaPlayer2.Player'",
                    &format!("{{'PlaybackStatus': <'{status}'>}}"),
                    "@as []",
                ])
                .status()
                .unwrap()
                .success();
            assert!(ok);
        };
        emit("Paused");
        emit("Playing");
        let heard = (0..20).any(|_| {
            std::thread::sleep(Duration::from_millis(100));
            rx.try_recv().is_ok()
        });
        assert!(heard, "a player starting");
        assert!(rx.try_recv().is_err(), "only once: pausing doesn't count");
    }
}
