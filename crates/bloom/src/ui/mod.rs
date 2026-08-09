//! gpui front end.

mod app_menu;
mod assets;
mod controls;
mod frames;
mod hover;
mod media_menu;
mod opensubtitles_dialog;
mod overlay;
mod pip;
mod playback_menu;
mod player;
mod previews;
mod quick_menu;
mod resume_prompt;
mod settings;
mod sidebar;
mod theme;
mod title_bar;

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
        TakeScreenshot,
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
        KeyBinding::new("ctrl-f", OpenFolder, None),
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
        KeyBinding::new("s", TakeScreenshot, ctx),
        KeyBinding::new("p", PopupMenu, ctx),
        KeyBinding::new("f1", ColorRed, ctx),
        KeyBinding::new("f2", ColorGreen, ctx),
        KeyBinding::new("f3", ColorYellow, ctx),
        KeyBinding::new("f4", ColorBlue, ctx),
    ]
}

thread_local! {
    /// The platform Bloom runs on (for calls gpui doesn't wrap, such as
    /// hiding the pointer).
    static PLATFORM: std::cell::RefCell<Option<std::rc::Rc<dyn gpui::Platform>>> =
        const { std::cell::RefCell::new(None) };
}

thread_local! {
    static UI_FONT: std::cell::RefCell<gpui::SharedString> =
        const { std::cell::RefCell::new(gpui::SharedString::new_static(".SystemUIFont")) };
}

/// The desktop's sans-serif font (gpui's own Linux default, IBM Plex Sans,
/// usually isn't installed).
pub(super) fn ui_font() -> gpui::SharedString {
    UI_FONT.with_borrow(Clone::clone)
}

fn choose_ui_font(cx: &App) {
    let installed = cx.text_system().all_font_names();
    let has = |name: &str| installed.iter().any(|f| f == name);
    let from_fontconfig = std::process::Command::new("fc-match")
        .args(["-f", "%{family[0]}", "sans-serif"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .map(|f| f.trim().to_string());
    let chosen = from_fontconfig.filter(|f| has(f)).or_else(|| {
        [
            "Noto Sans",
            "Open Sans",
            "Cantarell",
            "Ubuntu",
            "DejaVu Sans",
            "Liberation Sans",
        ]
        .into_iter()
        .find(|f| has(f))
        .map(str::to_string)
    });
    if let Some(font) = chosen {
        tracing::debug!(%font, "UI font");
        UI_FONT.set(font.into());
    }
}

/// Hide the mouse pointer until it next moves.
pub(super) fn hide_pointer() {
    PLATFORM.with_borrow(|p| {
        if let Some(p) = p {
            p.hide_cursor_until_mouse_moves();
        }
    });
}

pub fn run(config: Config, cli: Cli) {
    let platform = gpui_platform::current_platform(false);
    PLATFORM.set(Some(platform.clone()));
    Application::with_platform(platform)
        .with_assets(assets::Assets)
        .run(move |cx: &mut App| {
            choose_ui_font(cx);
            cx.bind_keys(key_bindings());
            cx.on_action(|_: &Quit, cx| cx.quit());
            // Closing the main window quits, even with the mini-player open.
            let main_window = std::rc::Rc::new(std::cell::Cell::new(None));
            cx.on_window_closed({
                let main_window = main_window.clone();
                move |cx, id| {
                    if main_window.get() == Some(id) || cx.windows().is_empty() {
                        cx.quit();
                    }
                }
            })
            .detach();

            // 16:9 video area (1280x720) plus the header: no bars at launch.
            let bounds = Bounds::centered(None, size(px(1280.), px(720. + 36.)), cx);
            let session_path = Session::default_path();
            let initial = initial_source(&config, &cli, session_path.as_deref());
            let config_path = cli.config.clone().or_else(Config::default_path);
            let opening = cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    app_id: Some("bloom".into()),
                    // Video needs every refresh, even while another window
                    // has focus.
                    inactive_frame_interval: None,
                    low_power_frame_interval: None,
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
            );
            cx.spawn(async move |cx| match opening.await {
                Ok(handle) => {
                    main_window.set(Some(handle.window_id()));
                    cx.update(|cx| cx.activate(true));
                }
                Err(e) => {
                    tracing::error!(error = %e, "cannot open the main window");
                    cx.update(|cx| cx.quit());
                }
            })
            .detach();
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
