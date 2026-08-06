//! gpui front end.

mod app_menu;
mod assets;
mod controls;
mod frames;
mod hover;
mod media_menu;
mod opensubtitles_dialog;
mod overlay;
mod playback_menu;
mod player;
mod resume_prompt;
mod settings;

use gpui::{
    App, Application, Bounds, KeyBinding, WindowBounds, WindowOptions, actions, prelude::*, px,
    size,
};

use bloom_engine::StartMode;

use crate::Cli;
use crate::config::{Config, RestartPlayback};
use crate::session::Session;
pub use player::PlayerView;

actions!(
    bloom,
    [
        OpenFolder,
        OpenSettings,
        TogglePause,
        ToggleFullscreen,
        NextChapter,
        PreviousChapter,
        Quit,
        StopPlayback,
        MenuUp,
        MenuDown,
        MenuLeft,
        MenuRight,
        MenuEnter,
        TopMenu,
        PopupMenu,
        ColorRed,
        ColorGreen,
        ColorYellow,
        ColorBlue,
    ]
);

/// Playback shortcuts only apply while no text field has focus, so typing
/// (e.g. a subtitle search) doesn't pause the film or open the menu.
const PLAYER_KEYS: &str = "Player && !TextInput";

fn key_bindings() -> Vec<KeyBinding> {
    let ctx = Some(PLAYER_KEYS);
    vec![
        // Global.
        KeyBinding::new("ctrl-o", OpenFolder, None),
        KeyBinding::new("ctrl-,", OpenSettings, None),
        KeyBinding::new("ctrl-q", Quit, None),
        KeyBinding::new("escape", StopPlayback, None),
        KeyBinding::new("f11", ToggleFullscreen, None),
        // Playback / disc menus.
        KeyBinding::new("space", TogglePause, ctx),
        KeyBinding::new("pagedown", NextChapter, ctx),
        KeyBinding::new("pageup", PreviousChapter, ctx),
        KeyBinding::new("up", MenuUp, ctx),
        KeyBinding::new("down", MenuDown, ctx),
        KeyBinding::new("left", MenuLeft, ctx),
        KeyBinding::new("right", MenuRight, ctx),
        KeyBinding::new("enter", MenuEnter, ctx),
        KeyBinding::new("m", TopMenu, ctx),
        KeyBinding::new("p", PopupMenu, ctx),
        KeyBinding::new("f1", ColorRed, ctx),
        KeyBinding::new("f2", ColorGreen, ctx),
        KeyBinding::new("f3", ColorYellow, ctx),
        KeyBinding::new("f4", ColorBlue, ctx),
    ]
}

pub fn run(config: Config, cli: Cli) {
    Application::new()
        .with_assets(assets::Assets)
        .run(move |cx: &mut App| {
            cx.bind_keys(key_bindings());
            cx.on_action(|_: &Quit, cx| cx.quit());
            cx.on_window_closed(|cx| {
                if cx.windows().is_empty() {
                    cx.quit();
                }
            })
            .detach();

            // 16:9 video area (1280x720) plus the header: no bars at launch.
            let bounds = Bounds::centered(None, size(px(1280.), px(720. + 36.)), cx);
            let session_path = Session::default_path();
            let initial = initial_source(&config, &cli, session_path.as_deref());
            let config_path = cli.config.clone().or_else(Config::default_path);
            cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    app_id: Some("bloom".into()),
                    ..Default::default()
                },
                move |window, cx| {
                    cx.new(|cx| {
                        let mut view =
                            PlayerView::new(config, config_path, session_path, window, cx);
                        match initial {
                            Launch::Open(source, start) => view.open(source, start, cx),
                            Launch::Ask(session) => view.ask_resume(session, cx),
                            Launch::Idle => {}
                        }
                        view
                    })
                },
            )
            .expect("failed to open main window");
            cx.activate(true);
        });
}

/// What to do at launch.
enum Launch {
    Open(std::path::PathBuf, StartMode),
    /// Offer to continue the last session (Restart playback: Ask).
    Ask(Session),
    Idle,
}

/// The command line wins, then the last session (Settings → General →
/// Restart playback), then `default_source`.
fn initial_source(config: &Config, cli: &Cli, session: Option<&std::path::Path>) -> Launch {
    if let Some(source) = &cli.source {
        let start = match cli.title {
            None => StartMode::FirstPlay,
            Some(0) => StartMode::TopMenu,
            Some(t) => StartMode::Title(t),
        };
        return Launch::Open(source.clone(), start);
    }
    let restart = config.general.restart_playback;
    if restart != RestartPlayback::Never {
        if let Some(session) = session.and_then(Session::load) {
            tracing::info!(?restart, source = %session.source.display(), position = ?session.position, "previous session");
            if restart == RestartPlayback::Ask {
                return Launch::Ask(session);
            }
            let start = session
                .resume_at()
                .map_or(StartMode::FirstPlay, StartMode::Resume);
            return Launch::Open(session.source, start);
        }
    }
    match &config.default_source {
        Some(s) => Launch::Open(s.clone(), StartMode::FirstPlay),
        None => Launch::Idle,
    }
}
