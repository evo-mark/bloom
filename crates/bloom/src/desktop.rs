//! The desktop's view of playback, over the session D-Bus:
//!
//! - Keeping the screen on while a film plays (`org.freedesktop.ScreenSaver`,
//!   which COSMIC's and KDE's idle daemons provide, else the desktop portal's
//!   Inhibit).
//! - MPRIS (`org.mpris.MediaPlayer2`), so media keys and the panel's media
//!   controls work: play/pause, stop, chapters, seeking, volume, and the
//!   title and length of what's playing.
//!
//! - Keeping Bloom to one copy: launching it again (from the launcher, or a
//!   file manager's "Open With") hands the request to the running Bloom,
//!   which shows its window, even from the tray ([`hand_over`]).
//!
//! A background thread owns the connection, so no D-Bus call ever waits on
//! the UI thread. The UI sends it [`MediaState`] and whether to keep the
//! screen on; requests from the desktop come back as [`MediaCommand`]s.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use zbus::blocking::Connection;
use zbus::object_server::SignalEmitter;
use zbus::zvariant::{ObjectPath, OwnedObjectPath, OwnedValue, Value};

const OBJECT_PATH: &str = "/org/mpris/MediaPlayer2";
const BUS_NAME: &str = "org.mpris.MediaPlayer2.bloom";
/// MPRIS's "no track" ID.
const NO_TRACK: &str = "/org/mpris/MediaPlayer2/TrackList/NoTrack";
/// Matches the desktop entry (`packaging/linux/uk.co.evomark.bloom.desktop`).
const DESKTOP_ENTRY: &str = crate::APP_ID;
/// A position this far from where it should be by now is a seek.
const SEEK_TOLERANCE: Duration = Duration::from_secs(2);

/// Bloom's own interface, for a second launch to reach the first.
const LAUNCH_PATH: &str = "/org/bloom/Bloom";
const LAUNCH_INTERFACE: &str = "org.bloom.Bloom";

/// A request from the desktop (media keys, the panel's media controls).
#[derive(Debug, Clone, PartialEq)]
pub enum MediaCommand {
    Play,
    Pause,
    PlayPause,
    Stop,
    Next,
    Previous,
    /// Jump by this many microseconds (negative: back).
    SeekBy(i64),
    /// Jump to this point in the title.
    SeekTo(Duration),
    /// 0 ..= 1.
    SetVolume(f64),
    /// Bring the window forward.
    Raise,
    /// Bloom was launched again: bring the window forward (out of the tray
    /// too) and do what that launch was asked to.
    Launch(Launch),
    Quit,
}

/// What a second launch of Bloom asked for, from its command line.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Launch {
    /// A disc, image, folder or video to play.
    pub source: Option<PathBuf>,
    /// Start at this title (0 = Top Menu).
    pub title: Option<u32>,
    /// Show "Open Disc".
    pub open_disc: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Status {
    #[default]
    Stopped,
    Playing,
    Paused,
}

impl Status {
    fn as_str(self) -> &'static str {
        match self {
            Self::Stopped => "Stopped",
            Self::Playing => "Playing",
            Self::Paused => "Paused",
        }
    }
}

/// What's playing, as the desktop shows it.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct MediaState {
    pub status: Status,
    pub title: Option<String>,
    /// Length of the title playing (`None`: unknown, e.g. a menu).
    pub length: Option<Duration>,
    /// Where in it (as last reported by the engine).
    pub position: Duration,
    /// Which title/playlist: a change is a new "track".
    pub track: u32,
    /// 0 ..= 1 (0 when muted).
    pub volume: f64,
    /// Seeking makes sense (a film, not a menu).
    pub can_seek: bool,
}

enum Request {
    KeepAwake(bool),
    Update(MediaState),
}

/// Handle to the D-Bus thread. Dropping it ends the thread, which releases
/// any screen-on request and leaves the bus.
pub struct Desktop {
    tx: mpsc::Sender<Request>,
    last: Option<MediaState>,
    awake: bool,
}

impl Desktop {
    pub fn start(commands: async_channel::Sender<MediaCommand>) -> Self {
        let (tx, rx) = mpsc::channel();
        let spawned = std::thread::Builder::new()
            .name("bloom-desktop".into())
            .spawn(move || run(rx, commands));
        if let Err(e) = spawned {
            tracing::warn!(error = %e, "no desktop integration thread");
        }
        Self {
            tx,
            last: None,
            awake: false,
        }
    }

    /// Keep the screen on (or let it sleep again). Cheap to call often:
    /// only changes are sent.
    pub fn keep_awake(&mut self, on: bool) {
        if self.awake != on {
            self.awake = on;
            let _ = self.tx.send(Request::KeepAwake(on));
        }
    }

    /// Tell the desktop what's playing. Cheap to call often: only changes
    /// are sent.
    pub fn update(&mut self, state: MediaState) {
        if self.last.as_ref() != Some(&state) {
            self.last = Some(state.clone());
            let _ = self.tx.send(Request::Update(state));
        }
    }
}

fn run(rx: mpsc::Receiver<Request>, commands: async_channel::Sender<MediaCommand>) {
    let connection = match serve(commands) {
        Ok(c) => Some(c),
        Err(e) => {
            tracing::warn!(error = %e, "no media controls (MPRIS)");
            // Keeping the screen on may still work.
            Connection::session()
                .inspect_err(|e| tracing::warn!(error = %e, "no session D-Bus"))
                .ok()
        }
    };
    let mut inhibit: Option<Inhibit> = None;
    let mut shown = Timeline::default();
    // Ends when the UI drops its `Desktop`.
    while let Ok(request) = rx.recv() {
        let Some(conn) = &connection else { continue };
        match request {
            Request::KeepAwake(true) if inhibit.is_none() => inhibit = Inhibit::start(conn),
            Request::KeepAwake(false) => {
                if let Some(i) = inhibit.take() {
                    i.end(conn);
                }
            }
            Request::KeepAwake(true) => {}
            Request::Update(state) => {
                if let Err(e) = publish(conn, &state, &mut shown) {
                    tracing::debug!(error = %e, "MPRIS update failed");
                }
            }
        }
    }
    if let (Some(conn), Some(i)) = (&connection, inhibit) {
        i.end(conn);
    }
}

/// Ask every running Bloom to quit (`bloom --quit`, the launcher's "Quit
/// Bloom"), through MPRIS: Bloom's own name and those of second copies.
/// Returns how many were asked.
pub fn quit_running() -> zbus::Result<usize> {
    let conn = Connection::session()?;
    let bus = zbus::blocking::fdo::DBusProxy::new(&conn)?;
    let mut asked = 0;
    for name in bus.list_names()? {
        let name = name.as_str();
        let ours = name == BUS_NAME
            || name
                .strip_prefix(BUS_NAME)
                .is_some_and(|rest| rest.starts_with(".instance"));
        if !ours {
            continue;
        }
        conn.call_method(
            Some(name),
            OBJECT_PATH,
            Some("org.mpris.MediaPlayer2"),
            "Quit",
            &(),
        )?;
        asked += 1;
    }
    Ok(asked)
}

/// If Bloom's already running, pass `launch` to it (it shows its window)
/// and return true; this copy should then exit. False when there's no
/// other Bloom, or it can't be reached: carry on as the only one.
pub fn hand_over(launch: &Launch) -> bool {
    let handed = (|| -> zbus::Result<bool> {
        let conn = Connection::session()?;
        let bus = zbus::blocking::fdo::DBusProxy::new(&conn)?;
        if !bus.name_has_owner(BUS_NAME.try_into()?)? {
            return Ok(false);
        }
        // The running Bloom has a different working directory.
        let source = launch
            .source
            .as_ref()
            .map(|s| std::path::absolute(s).unwrap_or_else(|_| s.clone()))
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let title = launch.title.map_or(-1, i64::from);
        conn.call_method(
            Some(BUS_NAME),
            LAUNCH_PATH,
            Some(LAUNCH_INTERFACE),
            "Activate",
            &(source, title, launch.open_disc),
        )?;
        Ok(true)
    })();
    handed.unwrap_or_else(|e| {
        tracing::debug!(error = %e, "no running Bloom to hand over to");
        false
    })
}

/// Put Bloom on the bus as an MPRIS player.
fn serve(commands: async_channel::Sender<MediaCommand>) -> zbus::Result<Connection> {
    let conn = zbus::blocking::connection::Builder::session()?
        .serve_at(
            OBJECT_PATH,
            Root {
                commands: commands.clone(),
            },
        )?
        .serve_at(
            LAUNCH_PATH,
            Launcher {
                commands: commands.clone(),
            },
        )?
        .serve_at(
            OBJECT_PATH,
            Player {
                commands,
                state: MediaState::default(),
            },
        )?
        .build()?;
    // A second Bloom gets its own name, as MPRIS asks.
    // Without replacing whoever has it (zbus's `request_name` would), so a
    // second launch can find the first by it ([`hand_over`]).
    let flags = zbus::fdo::RequestNameFlags::DoNotQueue.into();
    let owned = conn.request_name_with_flags(BUS_NAME, flags);
    if !matches!(owned, Ok(zbus::fdo::RequestNameReply::PrimaryOwner)) {
        conn.request_name(format!("{BUS_NAME}.instance{}", std::process::id()))?;
    }
    Ok(conn)
}

/// Where the desktop thinks playback is, to tell a seek from playing on.
#[derive(Default)]
struct Timeline {
    position: Duration,
    at: Option<Instant>,
    playing: bool,
    track: u32,
}

impl Timeline {
    /// Whether `state` jumps from where playback should be by now.
    fn jumped(&mut self, state: &MediaState) -> bool {
        let now = Instant::now();
        let expected = match self.at {
            Some(at) if self.playing => self.position + now.duration_since(at),
            _ => self.position,
        };
        let jumped = self.at.is_some()
            && self.track == state.track
            && expected.abs_diff(state.position) > SEEK_TOLERANCE;
        *self = Self {
            position: state.position,
            at: Some(now),
            playing: state.status == Status::Playing,
            track: state.track,
        };
        jumped
    }
}

fn publish(conn: &Connection, state: &MediaState, shown: &mut Timeline) -> zbus::Result<()> {
    let iface = conn.object_server().interface::<_, Player>(OBJECT_PATH)?;
    let emitter = iface.signal_emitter();
    let old = std::mem::replace(&mut iface.get_mut().state, state.clone());
    let player = iface.get();
    zbus::block_on(async {
        if old.status != state.status {
            player.playback_status_changed(emitter).await?;
        }
        if (&old.title, old.length, old.track) != (&state.title, state.length, state.track) {
            player.metadata_changed(emitter).await?;
        }
        if old.volume != state.volume {
            player.volume_changed(emitter).await?;
        }
        if (old.can_seek, old.status) != (state.can_seek, state.status) {
            player.can_seek_changed(emitter).await?;
            player.can_go_next_changed(emitter).await?;
            player.can_go_previous_changed(emitter).await?;
            player.can_play_changed(emitter).await?;
            player.can_pause_changed(emitter).await?;
        }
        // Position isn't signalled as it plays (players read it when they
        // need it), only when it jumps.
        if shown.jumped(state) {
            Player::seeked(emitter, micros(state.position)).await?;
        }
        Ok(())
    })
}

fn micros(d: Duration) -> i64 {
    i64::try_from(d.as_micros()).unwrap_or(i64::MAX)
}

/// A request to keep the screen on.
enum Inhibit {
    /// `org.freedesktop.ScreenSaver` cookie.
    ScreenSaver(u32),
    /// The portal's request object (closed to end it).
    Portal(OwnedObjectPath),
}

impl Inhibit {
    fn start(conn: &Connection) -> Option<Self> {
        let reason = "Playing a film";
        let screensaver = conn
            .call_method(
                Some("org.freedesktop.ScreenSaver"),
                "/org/freedesktop/ScreenSaver",
                Some("org.freedesktop.ScreenSaver"),
                "Inhibit",
                &("Bloom", reason),
            )
            .and_then(|reply| reply.body().deserialize::<u32>());
        match screensaver {
            Ok(cookie) => {
                tracing::debug!(cookie, "keeping the screen on (ScreenSaver)");
                return Some(Self::ScreenSaver(cookie));
            }
            Err(e) => tracing::debug!(error = %e, "no ScreenSaver service; trying the portal"),
        }
        // Flag 8: idle.
        let options = HashMap::from([("reason", Value::from(reason))]);
        let portal = conn
            .call_method(
                Some("org.freedesktop.portal.Desktop"),
                "/org/freedesktop/portal/desktop",
                Some("org.freedesktop.portal.Inhibit"),
                "Inhibit",
                &("", 8u32, options),
            )
            .and_then(|reply| reply.body().deserialize::<OwnedObjectPath>());
        match portal {
            Ok(handle) => {
                tracing::debug!(%handle, "keeping the screen on (portal)");
                Some(Self::Portal(handle))
            }
            Err(e) => {
                tracing::warn!(error = %e, "can't keep the screen on while playing");
                None
            }
        }
    }

    fn end(self, conn: &Connection) {
        let result = match &self {
            Self::ScreenSaver(cookie) => conn
                .call_method(
                    Some("org.freedesktop.ScreenSaver"),
                    "/org/freedesktop/ScreenSaver",
                    Some("org.freedesktop.ScreenSaver"),
                    "UnInhibit",
                    &(*cookie,),
                )
                .map(drop),
            Self::Portal(handle) => conn
                .call_method(
                    Some("org.freedesktop.portal.Desktop"),
                    handle.as_ref(),
                    Some("org.freedesktop.portal.Request"),
                    "Close",
                    &(),
                )
                .map(drop),
        };
        match result {
            Ok(()) => tracing::debug!("letting the screen sleep again"),
            Err(e) => tracing::debug!(error = %e, "ending the screen-on request failed"),
        }
    }
}

/// `org.bloom.Bloom`: a second launch of Bloom handing over to this one.
struct Launcher {
    commands: async_channel::Sender<MediaCommand>,
}

#[zbus::interface(name = "org.bloom.Bloom")]
impl Launcher {
    /// `source`: empty for none; `title`: negative for none.
    fn activate(&self, source: &str, title: i64, open_disc: bool) {
        let _ = self.commands.try_send(MediaCommand::Launch(Launch {
            source: (!source.is_empty()).then(|| PathBuf::from(source)),
            title: u32::try_from(title).ok(),
            open_disc,
        }));
    }
}

/// `org.mpris.MediaPlayer2`: the application.
struct Root {
    commands: async_channel::Sender<MediaCommand>,
}

#[zbus::interface(name = "org.mpris.MediaPlayer2")]
impl Root {
    fn raise(&self) {
        let _ = self.commands.try_send(MediaCommand::Raise);
    }

    fn quit(&self) {
        let _ = self.commands.try_send(MediaCommand::Quit);
    }

    #[zbus(property)]
    fn can_quit(&self) -> bool {
        true
    }

    #[zbus(property)]
    fn can_raise(&self) -> bool {
        true
    }

    #[zbus(property)]
    fn has_track_list(&self) -> bool {
        false
    }

    #[zbus(property)]
    fn identity(&self) -> &str {
        "Bloom"
    }

    #[zbus(property)]
    fn desktop_entry(&self) -> &str {
        DESKTOP_ENTRY
    }

    #[zbus(property)]
    fn supported_uri_schemes(&self) -> Vec<String> {
        Vec::new()
    }

    #[zbus(property)]
    fn supported_mime_types(&self) -> Vec<String> {
        Vec::new()
    }
}

/// `org.mpris.MediaPlayer2.Player`: playback.
struct Player {
    commands: async_channel::Sender<MediaCommand>,
    state: MediaState,
}

impl Player {
    fn send(&self, command: MediaCommand) {
        let _ = self.commands.try_send(command);
    }

    fn active(&self) -> bool {
        self.state.status != Status::Stopped
    }

    fn track_id(&self) -> ObjectPath<'static> {
        if self.active() {
            ObjectPath::try_from(format!("/org/bloom/track/{}", self.state.track))
                .unwrap_or_else(|_| ObjectPath::from_static_str_unchecked(NO_TRACK))
        } else {
            ObjectPath::from_static_str_unchecked(NO_TRACK)
        }
    }
}

#[zbus::interface(name = "org.mpris.MediaPlayer2.Player")]
impl Player {
    fn next(&self) {
        self.send(MediaCommand::Next);
    }

    fn previous(&self) {
        self.send(MediaCommand::Previous);
    }

    fn pause(&self) {
        self.send(MediaCommand::Pause);
    }

    fn play_pause(&self) {
        self.send(MediaCommand::PlayPause);
    }

    fn stop(&self) {
        self.send(MediaCommand::Stop);
    }

    fn play(&self) {
        self.send(MediaCommand::Play);
    }

    fn seek(&self, offset: i64) {
        if self.state.can_seek {
            self.send(MediaCommand::SeekBy(offset));
        }
    }

    fn set_position(&self, track_id: ObjectPath<'_>, position: i64) {
        // Only for what's playing now, as MPRIS says.
        if self.state.can_seek && track_id == self.track_id() && position >= 0 {
            self.send(MediaCommand::SeekTo(Duration::from_micros(
                position.unsigned_abs(),
            )));
        }
    }

    fn open_uri(&self, _uri: &str) -> zbus::fdo::Result<()> {
        Err(zbus::fdo::Error::NotSupported("open discs in Bloom".into()))
    }

    #[zbus(signal)]
    async fn seeked(emitter: &SignalEmitter<'_>, position: i64) -> zbus::Result<()>;

    #[zbus(property)]
    fn playback_status(&self) -> &str {
        self.state.status.as_str()
    }

    #[zbus(property)]
    fn rate(&self) -> f64 {
        1.0
    }

    #[zbus(property)]
    fn set_rate(&mut self, _rate: f64) {}

    #[zbus(property)]
    fn minimum_rate(&self) -> f64 {
        1.0
    }

    #[zbus(property)]
    fn maximum_rate(&self) -> f64 {
        1.0
    }

    #[zbus(property)]
    fn metadata(&self) -> HashMap<String, OwnedValue> {
        let mut map = HashMap::new();
        let mut put = |key: &str, value: Value<'_>| {
            if let Ok(v) = OwnedValue::try_from(value) {
                map.insert(key.to_string(), v);
            }
        };
        put("mpris:trackid", Value::from(self.track_id()));
        if self.active() {
            if let Some(title) = &self.state.title {
                put("xesam:title", Value::from(title.as_str()));
            }
            if let Some(length) = self.state.length {
                put("mpris:length", Value::from(micros(length)));
            }
        }
        map
    }

    #[zbus(property)]
    fn volume(&self) -> f64 {
        self.state.volume
    }

    #[zbus(property)]
    fn set_volume(&mut self, volume: f64) {
        self.send(MediaCommand::SetVolume(volume.clamp(0.0, 1.0)));
    }

    #[zbus(property(emits_changed_signal = "false"))]
    fn position(&self) -> i64 {
        micros(self.state.position)
    }

    #[zbus(property)]
    fn can_go_next(&self) -> bool {
        self.state.can_seek
    }

    #[zbus(property)]
    fn can_go_previous(&self) -> bool {
        self.state.can_seek
    }

    #[zbus(property)]
    fn can_play(&self) -> bool {
        self.active()
    }

    #[zbus(property)]
    fn can_pause(&self) -> bool {
        self.active()
    }

    #[zbus(property)]
    fn can_seek(&self) -> bool {
        self.state.can_seek
    }

    #[zbus(property(emits_changed_signal = "const"))]
    fn can_control(&self) -> bool {
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state(status: Status, secs: u64, track: u32) -> MediaState {
        MediaState {
            status,
            position: Duration::from_secs(secs),
            track,
            ..MediaState::default()
        }
    }

    #[test]
    fn tells_a_seek_from_playing_on() {
        let mut t = Timeline::default();
        assert!(!t.jumped(&state(Status::Playing, 100, 1)), "first report");
        assert!(
            !t.jumped(&state(Status::Playing, 101, 1)),
            "about a second on"
        );
        assert!(t.jumped(&state(Status::Playing, 200, 1)), "a skip forward");
        assert!(t.jumped(&state(Status::Playing, 150, 1)), "a skip back");
        assert!(
            !t.jumped(&state(Status::Playing, 0, 2)),
            "a new title isn't a seek"
        );
        assert!(!t.jumped(&state(Status::Paused, 0, 2)));
        assert!(
            t.jumped(&state(Status::Paused, 30, 2)),
            "seeking while paused"
        );
    }
}
