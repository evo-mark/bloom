//! gpui front end.

mod player;

use gpui::{
    App, Application, Bounds, KeyBinding, WindowBounds, WindowOptions, actions, prelude::*, px,
    size,
};

use crate::Cli;
use crate::config::Config;
pub use player::PlayerView;

actions!(
    bloom,
    [
        OpenFolder,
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

fn key_bindings() -> Vec<KeyBinding> {
    vec![
        KeyBinding::new("ctrl-o", OpenFolder, None),
        KeyBinding::new("ctrl-q", Quit, None),
        KeyBinding::new("escape", StopPlayback, None),
        KeyBinding::new("up", MenuUp, None),
        KeyBinding::new("down", MenuDown, None),
        KeyBinding::new("left", MenuLeft, None),
        KeyBinding::new("right", MenuRight, None),
        KeyBinding::new("enter", MenuEnter, None),
        KeyBinding::new("m", TopMenu, None),
        KeyBinding::new("p", PopupMenu, None),
        KeyBinding::new("f1", ColorRed, None),
        KeyBinding::new("f2", ColorGreen, None),
        KeyBinding::new("f3", ColorYellow, None),
        KeyBinding::new("f4", ColorBlue, None),
    ]
}

pub fn run(config: Config, cli: Cli) {
    Application::new().run(move |cx: &mut App| {
        cx.bind_keys(key_bindings());
        cx.on_action(|_: &Quit, cx| cx.quit());
        cx.on_window_closed(|cx| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();

        let bounds = Bounds::centered(None, size(px(1280.), px(760.)), cx);
        let initial = cli.source.clone().or_else(|| config.default_source.clone());
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                app_id: Some("bloom".into()),
                ..Default::default()
            },
            move |window, cx| {
                cx.new(|cx| {
                    let mut view = PlayerView::new(config, window, cx);
                    if let Some(source) = initial {
                        view.open(source, cli.title, cx);
                    }
                    view
                })
            },
        )
        .expect("failed to open main window");
        cx.activate(true);
    });
}
