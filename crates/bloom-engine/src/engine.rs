use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread::JoinHandle;
use std::time::Duration;

use bloom_disc::overlay::OverlayUpdate;
use bloom_disc::{ALIGNED_UNIT_SIZE, Disc, DiscInfo, Event, Key, PlayerSettings, ReadOutcome};

use crate::StreamSink;

/// How long to wait for user input when libbluray has nothing to output.
const IDLE_POLL: Duration = Duration::from_millis(15);
/// Read 32 aligned units (~192 KiB) per call.
const READ_SIZE: usize = ALIGNED_UNIT_SIZE * 32;

/// What to start playing once the disc is open.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum StartMode {
    /// First Play title, i.e. the normal "insert disc" experience with menus.
    #[default]
    FirstPlay,
    /// Jump straight to the Top Menu.
    TopMenu,
    /// Play a specific title from the disc index.
    Title(u32),
}

#[derive(Debug, Clone)]
pub struct EngineConfig {
    /// Device node, ISO image, or BDMV folder.
    pub source: PathBuf,
    /// User-provided libaacs `KEYDB.cfg`; `None` = libaacs default search path.
    pub keydb: Option<PathBuf>,
    /// Root for BD-J persistent storage / cache.
    pub storage_root: Option<PathBuf>,
    pub settings: PlayerSettings,
    pub start: StartMode,
}

/// Requests from the UI to the engine thread.
#[derive(Debug, Clone)]
pub enum Command {
    Key(Key),
    /// Pointer moved over the video frame (video-frame pixel coordinates).
    MouseMove {
        x: u16,
        y: u16,
    },
    /// Pointer clicked at the given position.
    MouseClick {
        x: u16,
        y: u16,
    },
    TopMenu,
    PlayTitle(u32),
    SkipStill,
    Stop,
}

/// Notifications from the engine thread to the UI.
#[derive(Debug, Clone)]
pub enum EngineEvent {
    Opened(DiscInfo),
    Navigation(Event),
    Overlay(OverlayUpdate),
    Error(String),
    /// The engine thread has exited.
    Stopped,
}

/// Handle to a running engine thread. Dropping it stops playback.
pub struct Engine {
    commands: Sender<Command>,
    thread: Option<JoinHandle<()>>,
}

impl Engine {
    /// Spawn the engine thread. `on_event` is called from the engine thread
    /// and from libbluray's overlay threads, so keep it cheap (e.g. push onto
    /// a channel).
    pub fn start(
        config: EngineConfig,
        sink: Box<dyn StreamSink>,
        on_event: impl Fn(EngineEvent) + Send + Sync + 'static,
    ) -> std::io::Result<Self> {
        let (tx, rx) = mpsc::channel();
        let emit: Arc<dyn Fn(EngineEvent) + Send + Sync> = Arc::new(on_event);
        let thread = std::thread::Builder::new()
            .name("bloom-engine".into())
            .spawn(move || {
                if let Err(message) = run(config, sink, rx, emit.clone()) {
                    tracing::error!(%message, "engine stopped with error");
                    emit(EngineEvent::Error(message));
                }
                emit(EngineEvent::Stopped);
            })?;
        Ok(Self {
            commands: tx,
            thread: Some(thread),
        })
    }

    /// Send a command; silently ignored if the engine already stopped.
    pub fn send(&self, cmd: Command) {
        let _ = self.commands.send(cmd);
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        let _ = self.commands.send(Command::Stop);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

type Emit = Arc<dyn Fn(EngineEvent) + Send + Sync>;

fn run(
    config: EngineConfig,
    mut sink: Box<dyn StreamSink>,
    commands: Receiver<Command>,
    emit: Emit,
) -> Result<(), String> {
    let mut disc =
        Disc::open(&config.source, config.keydb.as_deref()).map_err(|e| e.to_string())?;
    let info = disc.info();
    tracing::info!(?info, "disc opened");

    if !info.aacs.playable() {
        return Err(format!(
            "AACS-protected disc cannot be decrypted (libaacs found: {}, error code {}). \
             Check that libaacs is installed and your KEYDB.cfg contains keys for this disc.",
            info.aacs.library_found, info.aacs_error_code
        ));
    }
    if !info.bdplus.playable() {
        tracing::warn!("disc uses BD+ which libbdplus cannot handle; playback may fail");
    }
    emit(EngineEvent::Opened(info));

    disc.apply_settings(&config.settings, config.storage_root.as_deref())
        .map_err(|e| e.to_string())?;
    {
        let emit = emit.clone();
        disc.set_overlay_sink(Box::new(move |u| emit(EngineEvent::Overlay(u))));
    }

    match config.start {
        StartMode::FirstPlay => disc.play(),
        StartMode::TopMenu => disc.play().and_then(|()| disc.play_title(0)),
        StartMode::Title(t) => disc.play().and_then(|()| disc.play_title(t)),
    }
    .map_err(|e| e.to_string())?;

    let mut buf = vec![0u8; READ_SIZE];
    let mut idle = false;

    loop {
        // While idle (menus, stills) block briefly on input instead of spinning.
        let next = if idle {
            match commands.recv_timeout(IDLE_POLL) {
                Ok(c) => Some(c),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => return Ok(()),
            }
        } else {
            commands.try_recv().ok()
        };
        if let Some(cmd) = next {
            if !handle_command(&mut disc, &*sink, cmd) {
                return Ok(());
            }
            // Drain any further queued input before reading again.
            while let Ok(cmd) = commands.try_recv() {
                if !handle_command(&mut disc, &*sink, cmd) {
                    return Ok(());
                }
            }
        }

        match disc.read(&mut buf).map_err(|e| e.to_string())? {
            ReadOutcome::Data(n) => {
                idle = false;
                sink.push(&buf[..n]);
            }
            ReadOutcome::Empty => idle = true,
            ReadOutcome::Event(event) => {
                tracing::debug!(?event, "navigation event");
                match event {
                    Event::Error => return Err("fatal libbluray playback error".into()),
                    Event::Encrypted => {
                        return Err("stream is encrypted and no usable key was found".into());
                    }
                    Event::Idle => idle = true,
                    Event::Still(on) => sink.set_still(on),
                    e if e.requires_flush() => sink.flush(),
                    _ => {}
                }
                emit(EngineEvent::Navigation(event));
            }
        }
    }
}

/// Returns `false` when the engine should stop.
fn handle_command(disc: &mut Disc, sink: &dyn StreamSink, cmd: Command) -> bool {
    let pts = sink.pts();
    let result = match cmd {
        Command::Stop => return false,
        Command::Key(k) => disc.user_input(pts, k),
        Command::MouseMove { x, y } => disc.mouse_select(pts, x, y),
        Command::MouseClick { x, y } => disc
            .mouse_select(pts, x, y)
            .and_then(|()| disc.user_input(pts, Key::MouseActivate)),
        Command::TopMenu => disc.menu_call(pts),
        Command::PlayTitle(t) => disc.play_title(t),
        Command::SkipStill => disc.skip_still(),
    };
    if let Err(e) = result {
        tracing::debug!(error = %e, "command rejected by disc (e.g. masked by UO mask)");
    }
    true
}
