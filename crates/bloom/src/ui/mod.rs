//! gpui front end.

mod a11y;
mod add_key;
mod app_menu;
mod art_menu;
mod assets;
mod audio_cd;
mod autocomplete;
mod breadcrumbs;
mod chapter_dialog;
mod controls;
mod disc_picker;
mod drop_prompt;
mod file_actions;
mod file_subs;
mod frames;
mod framing;
mod home;
mod hover;
mod image_cache;
mod inertia;
mod insert_prompt;
mod key_toast;
mod media_menu;
mod motion;
mod music;
mod opensubtitles_dialog;
mod overlay;
mod pip;
mod play_prompt;
mod player;
mod playlists;
mod presence;
mod previews;
mod queue_panel;
mod quick_menu;
mod rating;
mod recent;
mod resume_prompt;
mod scrollbar;
mod settings;
mod shortcut_editor;
mod shortcuts;
mod sidebar;
mod song_menu;
mod subtitle_text;
mod tag_editor;
mod text_field;
mod theme;
mod title_bar;
mod unlock;
mod update_prompt;
mod video_card;
mod video_details;
mod video_menu;
mod videos;
mod window_state;

use gpui::{
    App, Application, Bounds, Entity, Global, WindowBounds, WindowId, WindowOptions, actions,
    prelude::*, px, size,
};

use bloom_engine::StartMode;

use crate::Cli;
use crate::config::{Config, RestartPlayback};
use crate::session::Session;
pub use player::PlayerView;

actions!(
    bloom,
    [
        OpenFile,
        OpenFolder,
        OpenDisc,
        Eject,
        OpenSettings,
        EditShortcuts,
        TogglePause,
        TakeScreenshot,
        CycleSubtitles,
        CycleAudio,
        AudioEarlier,
        AudioLater,
        SubtitlesEarlier,
        SubtitlesLater,
        ToggleFullscreen,
        ToggleCompactControls,
        NextChapter,
        PreviousChapter,
        SkipIntro,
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
        SkipBackMicro,
        SkipForwardMicro,
        SkipBackShort,
        SkipForwardShort,
        SkipBackMedium,
        SkipForwardMedium,
        SkipBackLong,
        SkipForwardLong,
        /// Close the topmost dialog or popover (Escape, when Stop has
        /// another key).
        Dismiss,
        /// Tab and Shift+Tab: the next or previous control.
        FocusNext,
        FocusPrev,
    ]
);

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
        // Bloom decides when closing the last window quits (not when it's
        // gone to the tray).
        .with_quit_mode(gpui::QuitMode::Explicit)
        .run(move |cx: &mut App| {
            choose_ui_font(cx);
            shortcuts::apply(&config.controls.shortcuts, cx);
            cx.on_action(|_: &Quit, cx| cx.quit());
            // Closing the main window quits, even with the mini-player open,
            // unless Bloom's gone to the tray.
            cx.on_window_closed(|cx, id| {
                let main = cx.default_global::<MainWindow>();
                if main.held.is_some() {
                    return;
                }
                if main.id == Some(id) || cx.windows().is_empty() {
                    cx.quit();
                }
            })
            .detach();

            // As it was last time (Settings → Interface → "Remember size
            // and position"), else a 16:9 video area (1280x720) plus the
            // header: no bars at launch.
            let bounds = config
                .interface
                .remember_window
                .then(window_state::load)
                .flatten()
                .map(|saved| saved.bounds(cx))
                .unwrap_or_else(|| {
                    WindowBounds::Windowed(Bounds::centered(
                        None,
                        size(px(1280.), px(720. + 36.)),
                        cx,
                    ))
                });
            let session_path = Session::default_path();
            let initial = initial_source(&config, &cli, session_path.as_deref());
            let config_path = cli.config.clone().or_else(Config::default_path);
            let open_disc = cli.open_disc;
            let opening = cx.open_window(main_window_options(bounds), move |window, cx| {
                cx.new(|cx| {
                    let mut view = PlayerView::new(config, config_path, session_path, window, cx);
                    // A film from last time brings its queue back too; a
                    // song's put back paused unless a film's starting.
                    let (film, restored_film) = match &initial {
                        Launch::Open(_, _, restored) => (true, *restored),
                        Launch::Ask(_) => (true, true),
                        Launch::Idle => (false, false),
                    };
                    match initial {
                        Launch::Open(source, start, _) => view.open(source, start, cx),
                        Launch::Ask(session) => view.ask_resume(session, cx),
                        Launch::Idle => {}
                    }
                    view.restore_queues(film, restored_film, cx);
                    // The home page counts the films and shows.
                    view.scan_videos(cx);
                    view.check_for_updates_at_start(cx);
                    if open_disc {
                        view.open_disc_picker(cx);
                    }
                    view
                })
            });
            cx.spawn(async move |cx| match opening.await {
                Ok(handle) => cx.update(|cx| {
                    cx.default_global::<MainWindow>().id = Some(handle.window_id());
                    cx.activate(true);
                }),
                Err(e) => {
                    tracing::error!(error = %e, "cannot open the main window");
                    cx.update(|cx| cx.quit());
                }
            })
            .detach();
        });
}

fn main_window_options(bounds: WindowBounds) -> WindowOptions {
    WindowOptions {
        window_bounds: Some(bounds),
        app_id: Some(crate::APP_ID.into()),
        // Video needs every refresh, even while another window has focus.
        inactive_frame_interval: None,
        low_power_frame_interval: None,
        ..Default::default()
    }
}

/// The main window, and the player while its window is closed to the tray
/// (kept here so it plays on).
#[derive(Default)]
struct MainWindow {
    id: Option<WindowId>,
    held: Option<Entity<PlayerView>>,
}

impl Global for MainWindow {}

/// Keep `player` going while its window closes (to the tray).
fn hold_player(player: Entity<PlayerView>, cx: &mut App) {
    cx.default_global::<MainWindow>().held = Some(player);
}

/// Open the window again, at `bounds`, for the player held in the tray.
fn reopen_main_window(bounds: WindowBounds, cx: &mut App) {
    let Some(player) = cx.default_global::<MainWindow>().held.clone() else {
        return;
    };
    let opening = cx.open_window(main_window_options(bounds), move |window, cx| {
        player.update(cx, |view, cx| view.attach_window(window, cx));
        player
    });
    cx.spawn(async move |cx| match opening.await {
        Ok(handle) => cx.update(|cx| {
            let main = cx.default_global::<MainWindow>();
            main.id = Some(handle.window_id());
            main.held = None; // the window has it now
            cx.activate(true);
        }),
        Err(e) => {
            tracing::error!(error = %e, "cannot reopen the main window");
            cx.update(|cx| cx.quit());
        }
    })
    .detach();
}

/// What to do at launch.
enum Launch {
    /// And whether it's last time's (Restart playback).
    Open(std::path::PathBuf, StartMode, bool),
    /// Offer to continue the last session (Restart playback: Ask).
    Ask(Session),
    Idle,
}

/// The command line wins, then the last session (Settings → General →
/// Restart playback), then `default_source`.
fn initial_source(config: &Config, cli: &Cli, session: Option<&std::path::Path>) -> Launch {
    if cli.open_disc {
        return Launch::Idle; // the disc list instead
    }
    if let Some(source) = &cli.source {
        let start = match cli.title {
            None => StartMode::FirstPlay,
            Some(0) => StartMode::TopMenu,
            Some(t) => StartMode::Title(t),
        };
        return Launch::Open(source.clone(), start, false);
    }
    let restart = config.general.restart_playback;
    if restart != RestartPlayback::Never {
        if let Some(mut session) = session.and_then(Session::load) {
            // Settings → Privacy → "Remember playback position" off: start
            // the disc afresh.
            if !config.privacy.remember_position {
                session.position = None;
            }
            tracing::info!(?restart, source = %session.source.display(), position = ?session.position, "previous session");
            if restart == RestartPlayback::Ask {
                return Launch::Ask(session);
            }
            let start = session
                .resume_at()
                .map_or(StartMode::FirstPlay, StartMode::Resume);
            return Launch::Open(session.source, start, true);
        }
    }
    match &config.default_source {
        Some(s) => Launch::Open(s.clone(), StartMode::FirstPlay, false),
        None => Launch::Idle,
    }
}
