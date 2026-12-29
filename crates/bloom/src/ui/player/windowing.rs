//! Window, tray and controls visibility: showing, hiding and closing the window, fullscreen, the topmost overlay and the window title.

use super::*;

impl PlayerView {
    /// Still true while the controller is sliding in or out.
    pub(super) fn controls_shown(&self) -> bool {
        !self.controls.hidden()
    }

    /// Returns `None` when the controller shouldn't hide on its own at the moment.
    pub(super) fn hide_controls_after(&self) -> Option<Duration> {
        self.auto_hide_after(self.fullscreen)
    }

    /// The mini-player is never fullscreen, so it always gets the windowed settings.
    pub(in crate::ui) fn auto_hide_after(&self, fullscreen: bool) -> Option<Duration> {
        let ui = &self.config.interface;
        let hides = match ui.auto_hide {
            AutoHide::Always => true,
            AutoHide::Fullscreen => fullscreen,
            AutoHide::Never => false,
        };
        hides.then(|| Duration::from_secs(ui.hide_after_secs.into()))
    }

    pub(in crate::ui) fn controls_activity(&mut self, cx: &mut Context<Self>) {
        // Disc menus don't get a controller, because it would sit over their buttons.
        if self.source.is_none() || self.in_menu() {
            return;
        }
        self.controls.activity();
        cx.notify();
        if self._controls_timer.is_some() {
            return;
        }
        self._controls_timer = Some(cx.spawn(async move |this, cx| {
            loop {
                let Ok(wait) = this.update(cx, |v, _| v.controls.hide_in(v.hide_controls_after()))
                else {
                    return;
                };
                match wait {
                    Some(d) if !d.is_zero() => cx.background_executor().timer(d).await,
                    Some(_) => {
                        let _ = this.update(cx, |v, cx| {
                            v.controls.start_hiding();
                            v._controls_timer = None;
                            cx.notify();
                        });
                        return;
                    }
                    None => {
                        let _ = this.update(cx, |v, _| v._controls_timer = None);
                        return;
                    }
                }
            }
        }));
    }

    /// Pauses when the window is minimised (if "Pause video when minimised" is on) and resumes only
    /// if we were the ones who paused it, unless the mini-player has taken over. Also follows the
    /// light/dark appearance and focus changes.
    pub(super) fn window_subscriptions(
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (Subscription, Subscription, Subscription) {
        let appearance = cx.observe_window_appearance(window, |view, window, cx| {
            view.appearance = window.appearance();
            view.apply_theme(cx);
            // A monochrome tray icon is drawn to match the desktop's appearance, so redraw it.
            view.update_tray();
        });
        let visibility = cx.observe_window_visibility(window, |view, visibility, _, cx| {
            view.window_visibility_changed(visibility.is_visible(), cx);
        });
        let activation = cx.observe_window_activation(window, |view, window, cx| {
            view.main_window_activation(window.is_window_active(), cx);
        });
        (appearance, visibility, activation)
    }

    /// If the user brings the main window back (dock icon, task switcher) while the mini-player is
    /// up, close the mini-player rather than showing both.
    pub(super) fn main_window_activation(&mut self, active: bool, cx: &mut Context<Self>) {
        if self.pip.is_none() {
            return;
        }
        if !active {
            self.main_left_for_pip = true;
        } else if std::mem::take(&mut self.main_left_for_pip) {
            self.exit_pip(cx);
        }
    }

    /// With close-to-tray on, closing the window only hides it.
    pub(super) fn watch_close(window: &mut Window, cx: &mut Context<Self>) {
        let view = cx.weak_entity();
        window.on_window_should_close(cx, move |window, cx| {
            let _ = view.update(cx, |view, cx| {
                if view.config.interface.remember_window {
                    view._window_save = None;
                    super::window_state::save(super::window_state::SavedWindow::of(
                        window.window_bounds(),
                    ));
                }
                view.close_to_tray(window, cx)
            });
            true
        });
    }

    /// Rebuilds the window's state after it comes back from the tray.
    pub(in crate::ui) fn attach_window(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        self.appearance = window.appearance();
        self.apply_theme(cx);
        (self._appearance, self._visibility, self._activation) =
            Self::window_subscriptions(window, cx);
        Self::watch_close(window, cx);
        self.main_window = Some(window.window_handle());
        self._bounds = Self::watch_bounds(window, cx);
        self.on_x11 = super::window_state::x11_id(window).is_some();
        // Fresh window, so the title and "Keep on top" need applying again.
        self.shown_title.clear();
        self.kept_above = None;
    }

    /// Waits until the window stops moving or resizing before saving, so a drag doesn't write the
    /// config on every frame.
    pub(super) fn watch_bounds(window: &mut Window, cx: &mut Context<Self>) -> Subscription {
        cx.observe_window_bounds(window, |view, window, cx| {
            if !view.config.interface.remember_window {
                return;
            }
            let saved = super::window_state::SavedWindow::of(window.window_bounds());
            view._window_save = Some(cx.spawn(async move |_, cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(500))
                    .await;
                cx.background_executor()
                    .spawn(async move { super::window_state::save(saved) })
                    .await;
            }));
        })
    }

    pub(super) fn update_window(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let above = self.config.interface.always_on_top;
        if self.kept_above != Some(above) {
            // If keep-on-top has never been switched on there's nothing to undo, so leave the
            // window manager alone.
            let ask = above || self.kept_above.is_some();
            self.kept_above = Some(above);
            if let Some(id) = super::window_state::x11_id(window).filter(|_| ask) {
                cx.background_executor()
                    .spawn(async move {
                        if let Err(e) = super::window_state::keep_above(id, above) {
                            tracing::warn!(error = %e, "can't keep the window on top");
                        }
                    })
                    .detach();
            }
        }
        if let Some((w, h)) = self.fit_to.take()
            && !window.is_fullscreen()
            && !window.is_maximized()
            && self.pip.is_none()
        {
            // Video pixels become logical window size, capped at 90% of the screen.
            let scale = window.scale_factor().max(0.5);
            let (w, h) = (w / scale, h / scale);
            let screen = window
                .display(cx)
                .map(|d| d.bounds().size)
                .unwrap_or(gpui::size(px(1920.), px(1080.)));
            let fit = (f32::from(screen.width) * 0.9 / w)
                .min((f32::from(screen.height) * 0.9 - HEADER_H) / h)
                .min(1.0);
            window.resize(gpui::size(px(w * fit), px(h * fit + HEADER_H)));
        }
    }

    /// A film pauses on its way to the tray unless the mini-player is showing it.
    pub(super) fn close_to_tray(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.config.interface.close_to_tray || !self.tray.as_ref().is_some_and(Tray::shown) {
            return; // closing quits
        }
        self.tray_bounds = Some(window.window_bounds());
        if self.pip.is_none() && self.engine.is_some() && !self.paused {
            self.send_engine(Command::SetPaused(true));
            self.paused_while_hidden = true;
        }
        self.in_tray = true;
        self.main_window = None;
        self.close_popovers();
        hold_player(cx.entity(), cx);
    }

    pub(super) fn close_popovers(&mut self) {
        self.queue_open = false;
        self.quick_menu = None;
        self.open_select = None;
    }

    /// Reopens the window if it's in the tray, and resumes a film that was paused on the way there.
    pub(in crate::ui) fn show_window(&mut self, cx: &mut Context<Self>) {
        if !self.in_tray {
            if let Some(main) = self.main_window {
                cx.defer(move |cx| {
                    let _ = main.update(cx, |_, window, _| window.activate_window());
                });
            }
            return;
        }
        self.in_tray = false;
        let bounds = self.tray_bounds.take().unwrap_or_else(|| {
            gpui::WindowBounds::Windowed(gpui::Bounds::centered(
                None,
                gpui::size(px(1280.), px(720. + 36.)),
                cx,
            ))
        });
        reopen_main_window(bounds, cx);
        if std::mem::take(&mut self.paused_while_hidden) && self.paused {
            self.send_engine(Command::SetPaused(false));
        }
        cx.notify();
    }

    pub(in crate::ui) fn set_close_to_tray(&mut self, on: bool, cx: &mut Context<Self>) {
        self.update_config(|c| c.interface.close_to_tray = on, cx);
        if on && self.tray.is_none() {
            self.tray = Some(Tray::start(self.media_tx.clone()));
            self.update_tray();
        } else if !on {
            self.tray = None;
        }
    }

    /// Only notifies while Bloom is in the tray and "Song notifications in the tray" is on.
    pub(super) fn notify_song(&mut self) {
        if !self.in_tray || !self.config.interface.song_notifications {
            return;
        }
        let Some(song) = &self.song else {
            return;
        };
        let notice = SongNotice {
            title: song.track.title.clone(),
            artist: song.artist.clone(),
            album: song.album.clone(),
            cover: song.cover.clone(),
        };
        let commands = self.media_tx.clone();
        self.notifier
            .get_or_insert_with(|| Notifier::start(commands))
            .show(notice);
    }

    pub(super) fn tray_state(&self) -> TrayState {
        if self.source.is_none()
            && let Some(song) = &self.song
        {
            let detail = [song.artist.as_str(), song.album.as_str()]
                .into_iter()
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join(" – ");
            return TrayState {
                title: Some(song.track.title.clone()),
                detail: Some(detail).filter(|d| !d.is_empty()),
                paused: song.player.paused(),
                icon: self.tray_icon(),
            };
        }
        let playing = self.source.is_some() && self.engine.is_some();
        TrayState {
            title: playing.then(|| self.now_playing_title()),
            detail: None,
            paused: self.paused,
            icon: self.tray_icon(),
        }
    }

    pub(super) fn tray_icon(&self) -> TrayIcon {
        if !self.config.interface.monochrome_tray_icon {
            return TrayIcon::Colour;
        }
        let light = matches!(
            self.appearance,
            gpui::WindowAppearance::Light | gpui::WindowAppearance::VibrantLight
        );
        TrayIcon::Monochrome { light }
    }

    /// Takes effect from the next disc opened; see [`crate::mmbd`].
    pub(in crate::ui) fn set_decrypt_with_makemkv(&mut self, on: bool, cx: &mut Context<Self>) {
        let choice = if on {
            Decryption::MakeMkv
        } else {
            Decryption::Libaacs
        };
        self.update_config(|c| c.decryption = choice, cx);
        crate::mmbd::apply(choice);
    }

    pub(in crate::ui) fn set_monochrome_tray_icon(&mut self, on: bool, cx: &mut Context<Self>) {
        self.update_config(|c| c.interface.monochrome_tray_icon = on, cx);
        self.update_tray();
    }

    pub(super) fn update_tray(&mut self) {
        if self.tray.is_some() {
            let state = self.tray_state();
            if let Some(tray) = &mut self.tray {
                tray.update(state);
            }
        }
    }

    pub(super) fn window_visibility_changed(&mut self, visible: bool, cx: &mut Context<Self>) {
        if visible {
            if std::mem::take(&mut self.paused_while_hidden) && self.paused {
                self.send_engine(Command::SetPaused(false));
                cx.notify();
            }
        } else if self.config.interface.pause_when_minimised
            && self.pip.is_none()
            && self.engine.is_some()
            && !self.paused
        {
            self.send_engine(Command::SetPaused(true));
            self.paused_while_hidden = true;
        }
    }

    /// Returns whether the window was fullscreen.
    pub(super) fn leave_fullscreen(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let fullscreen = window.is_fullscreen();
        if fullscreen {
            self.toggle_fullscreen(window, cx);
        }
        fullscreen
    }

    /// Shows the controls as well, so the user sees the change.
    pub(in crate::ui) fn toggle_compact_controls(&mut self, cx: &mut Context<Self>) {
        self.compact_controls = !self.compact_controls;
        self.media_menu = None;
        self.controls_activity(cx);
        cx.notify();
    }

    pub(in crate::ui) fn toggle_fullscreen(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.toggle_fullscreen();
        cx.notify();
    }

    pub(in crate::ui) fn open_about(&mut self, cx: &mut Context<Self>) {
        self.quick_menu = None;
        self.about_open = true;
        cx.notify();
    }

    pub(in crate::ui) fn close_about(&mut self, cx: &mut Context<Self>) {
        self.about_open = false;
        cx.notify();
    }

    /// Disc menus keep the pointer, since they're clicked.
    pub(super) fn pointer_hidden(&self) -> bool {
        self.source.is_some()
            && self.controls.hidden()
            && !self.in_menu()
            && !self.overlay_open()
            && !self.pointer_at_top
            && !self.volume_drag
    }

    pub(super) fn overlay_open(&self) -> bool {
        self.cd_folder_dialog
            || self.cd_menu.is_some()
            || self.os_search.is_some()
            || self.song_menu.is_some()
            || self.art_menu.is_some()
            || self.tag_editor.is_some()
            || self.video_item_menu.is_some()
            || self.details_editor.is_some()
            || self.shortcut_editor.is_some()
            || self.media_menu.is_some()
            || self.settings.is_some()
            || self.video_menu.is_some()
            || self.quick_menu.is_some()
            || self.about_open
            || self.reset_confirm
            || self.trash_confirm.is_some()
            || self.resume_prompt.is_some()
            || self.insert_prompt.is_some()
            || self.play_prompt.is_some()
            || (self.update_prompt && self.update_state.has_dialog())
            || self.drop_prompt.is_some()
            || self.queue_open
            || self.unlock.is_some()
            || self.disc_picker.is_some()
            || self.add_key.is_some()
            || self.playlist_picker.is_some()
            || self.playlist_item_menu.is_some()
            || self.playlist_name.is_some()
            || self.chapter_dialog.is_some()
    }

    /// Returns `false` if nothing was open.
    pub(super) fn close_topmost(&mut self, cx: &mut Context<Self>) -> bool {
        if self.cd_folder_dialog {
            self.close_cd_folder_dialog(cx);
        } else if self.cd_menu.is_some() {
            self.close_cd_menu(cx);
        } else if self.shortcut_editor.is_some() {
            self.close_shortcut_editor(cx);
        } else if self.reset_confirm {
            self.cancel_reset_settings(cx);
        } else if self.trash_confirm.is_some() {
            self.cancel_trash_file(cx);
        } else if self.add_key.is_some() {
            self.close_add_key(cx);
        } else if self.playlist_name.is_some() {
            self.close_playlist_name(cx);
        } else if self.chapter_dialog.is_some() {
            self.close_chapter_dialog(cx);
        } else if self.playlist_picker.is_some() {
            self.close_playlist_picker(cx);
        } else if self.playlist_item_menu.is_some() {
            self.close_playlist_item_menu(cx);
        } else if self.os_search.is_some() {
            self.close_opensubtitles(cx);
        } else if self.tag_editor.is_some() {
            self.close_tag_editor(cx);
        } else if self.details_editor.is_some() {
            self.close_details_editor(cx);
        } else if self.video_item_menu.is_some() {
            self.close_video_item_menu(cx);
        } else if self.song_menu.is_some() {
            self.close_song_menu(cx);
        } else if self.art_menu.is_some() {
            self.close_art_menu(cx);
        } else if self.media_menu.is_some() {
            self.close_media_menu(cx);
        } else if self.open_select.is_some() {
            self.close_select(cx);
        } else if self.unlock.is_some() {
            self.answer_unlock(false, cx);
        } else if self.update_prompt && self.update_state.has_dialog() {
            self.dismiss_update(cx);
        } else if self.insert_prompt.is_some() {
            self.answer_insert(false, cx);
        } else if self.play_prompt.is_some() {
            self.answer_play_prompt(WhilePlaying::Ignore, cx);
        } else if self.queue_open {
            self.close_queue(cx);
        } else if self.disc_picker.is_some() {
            self.close_disc_picker(cx);
        } else if self.resume_prompt.is_some() {
            self.dismiss_resume(cx);
        } else if self.about_open {
            self.close_about(cx);
        } else if self.video_menu.is_some() {
            self.close_video_menu(cx);
        } else if self.quick_menu.is_some() {
            self.close_quick_menu(cx);
        } else if self.settings.is_some() {
            self.close_settings(cx);
        } else if !self.song_selected.is_empty() {
            self.clear_song_selection(cx);
        } else {
            return false;
        }
        true
    }

    /// Shows the filename only when Settings → Interface → "Show filename in title" is on.
    pub(super) fn window_title(&self) -> String {
        if !self.config.interface.filename_in_title {
            return "Bloom".into();
        }
        let playing = if self.source.is_some() {
            Some(self.now_playing_title())
        } else {
            self.song.as_ref().map(|s| {
                let artist = s.track.artist.as_deref().unwrap_or(&s.artist);
                if artist.is_empty() {
                    s.track.title.clone()
                } else {
                    format!("{} \u{2013} {artist}", s.track.title)
                }
            })
        };
        match playing {
            Some(p) => format!("{p} \u{2014} Bloom"),
            None => "Bloom".into(),
        }
    }

    pub(super) fn now_playing_title(&self) -> String {
        let Some(source) = &self.source else {
            return t!("error.nothing_playing").into_owned();
        };
        self.disc
            .as_ref()
            .and_then(|d| d.disc_name.clone().or_else(|| d.udf_volume_id.clone()))
            .or_else(|| source.file_name().map(|n| n.to_string_lossy().into_owned()))
            .unwrap_or_else(|| source.display().to_string())
    }
}
