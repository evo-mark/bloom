//! Picture-in-picture.

use super::*;

impl PlayerView {
    /// Drawn inside the mini-player's own window.
    pub(in crate::ui) fn pip_picture(
        &mut self,
        w: f32,
        h: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        self.source.as_ref()?;
        let scale = (w / FRAME_W).min(h / FRAME_H);
        self.show_video_at(FRAME_W * scale, FRAME_H * scale, window);
        let video = self.current_frame((FRAME_W * scale, FRAME_H * scale), None, window, cx);
        let place = OverlayPlacement {
            frame: framing::Rect {
                x: 0.0,
                y: 0.0,
                w: FRAME_W * scale,
                h: FRAME_H * scale,
            },
            lift: 0.0,
            keep_within: None,
        };
        Some(
            div()
                .absolute()
                .inset_0()
                .children(video)
                .children(self.overlay_layers(place))
                .children(self.external_cue(FRAME_H * scale, 0.0))
                .into_any_element(),
        )
    }

    /// Shown in the main window while the film plays in the mini-player.
    pub(super) fn pip_placeholder(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .relative()
            .flex_1()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap_3()
            .child(
                svg()
                    .path("icons/pip.svg")
                    .size(px(48.))
                    .text_color(colors().faint),
            )
            .child(div().text_color(colors().muted).child(t!("pip.playing")))
            .child(
                text_button("pip-return", t!("pip.bring_back"))
                    .on_click(cx.listener(|view, _, _, cx| view.exit_pip(cx))),
            )
    }

    pub(in crate::ui) fn toggle_pip(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.pip.is_some() {
            self.exit_pip(cx);
            return;
        }
        let Some(kind) = self.pip_kind().filter(|_| self.pip_supported) else {
            return;
        };
        let saved = pip::Placement::load();
        let main_display = window.display(cx).map(|d| d.id());
        let screen = pip::Screen::choose(
            saved.as_ref().and_then(|p| p.display.as_deref()),
            main_display,
            cx,
        );
        let placement = pip::Placement::for_screen(saved, &screen, kind);
        self.pip_display = screen.id;
        self.pip_screen = screen.size;
        self.open_pip(kind, placement, true, cx);
    }

    /// The film if one is playing, otherwise the song.
    pub(in crate::ui) fn pip_kind(&self) -> Option<pip::Kind> {
        if self.source.is_some() {
            Some(pip::Kind::Video)
        } else if self.song.is_some() {
            Some(pip::Kind::Music)
        } else {
            None
        }
    }

    pub(in crate::ui) fn pip_song(&self) -> Option<pip::PipSong> {
        let song = self.song.as_ref().filter(|_| self.source.is_none())?;
        Some(pip::PipSong {
            title: song.track.title.clone().into(),
            artist: song.artist.clone().into(),
            cover: song.cover.clone(),
            paused: song.player.paused(),
        })
    }

    /// Optionally minimises the main window. The new window opens asynchronously because drawing it
    /// reads this view.
    pub(super) fn open_pip(
        &mut self,
        kind: pip::Kind,
        placement: pip::Placement,
        minimize_main: bool,
        cx: &mut Context<Self>,
    ) {
        let opening = pip::open(
            cx.entity().downgrade(),
            kind,
            placement,
            self.pip_display,
            self.pip_screen,
            cx,
        );
        let main = self.main_window;
        cx.spawn(async move |this, cx| {
            let opened = opening.await;
            let ok = opened.is_ok();
            let _ = this.update(cx, |view, cx| match opened {
                Ok(handle) => {
                    view.pip = Some(handle);
                    if minimize_main {
                        // Only the main window's return after this minimise should count. A
                        // mini-player reopened by dragging keeps the flag.
                        view.main_left_for_pip = false;
                    }
                    view.controls.hide_now();
                    cx.notify();
                }
                Err(e) => {
                    tracing::warn!(error = %e, "cannot open picture-in-picture");
                    view.show_notice(t!("pip.unavailable"), cx);
                    view.restore_main(cx);
                }
            });
            if ok
                && minimize_main
                && let Some(main) = main
            {
                // Get the main window out of the way now the mini-player has taken over.
                let _ = main.update(cx, |_, window, _| window.minimize_window());
            }
        })
        .detach();
    }

    /// Used after the user drags it.
    pub(in crate::ui) fn move_pip(
        &mut self,
        placement: pip::Placement,
        kind: pip::Kind,
        cx: &mut Context<Self>,
    ) {
        let Some(old) = self.pip.take() else { return };
        cx.defer(move |cx| {
            let _ = old.update(cx, |_, window, _| window.remove_window());
        });
        self.open_pip(kind, placement, false, cx);
    }

    pub(in crate::ui) fn exit_pip(&mut self, cx: &mut Context<Self>) {
        let Some(handle) = self.pip.take() else {
            return;
        };
        // Deferred, because this can run while either window is in the middle of an update.
        cx.defer(move |cx| {
            let _ = handle.update(cx, |_, window, _| window.remove_window());
        });
        self.restore_main(cx);
        cx.notify();
    }

    pub(super) fn restore_main(&mut self, cx: &mut Context<Self>) {
        self.show_window(cx);
    }
}
