//! Mouse and keyboard input on the video.

use super::*;

impl PlayerView {
    /// If the shortcut was a playback command, show a toast naming it.
    pub(super) fn keystroke_done(&mut self, ev: &gpui::KeystrokeEvent, cx: &mut Context<Self>) {
        let Some(action) = &ev.action else { return };
        let Some(shortcut) = shortcuts::playback_shortcut(action.as_ref()) else {
            return;
        };
        let Some(keys) = shortcuts::from_keystroke(&ev.keystroke) else {
            return;
        };
        if self.source.is_none() || self.overlay_open() {
            return; // the shortcut did nothing
        }
        let label = match shortcut.id {
            // Name what happened, not "Play / pause". `paused` only flips when the engine confirms,
            // so right now it still holds the old state.
            "play_pause" if self.paused => t!("toast.playing"),
            "play_pause" => t!("toast.paused"),
            // Name what it picked; say nothing if it didn't run.
            "cycle_subtitles" => match &self.cycled_subtitles {
                Some((_, name, at)) if at.elapsed() < Duration::from_secs(1) => {
                    Cow::Owned(name.to_string())
                }
                _ => return,
            },
            "skip_intro" => match self.intro_skipped {
                Some(at) if at.elapsed() < Duration::from_secs(1) => t!("player.intro_skipped"),
                _ => return,
            },
            "cycle_audio" => match &self.cycled_audio {
                Some((name, at)) if at.elapsed() < Duration::from_secs(1) => {
                    Cow::Owned(name.to_string())
                }
                _ => return,
            },
            "audio_earlier" | "audio_later" => t!(
                "toast.audio_delay",
                delay = delays::format_delay(self.audio_delay_ms())
            ),
            "subtitles_earlier" | "subtitles_later" if self.can_delay_subtitles() => t!(
                "toast.subtitle_delay",
                delay = delays::format_delay(self.subtitle_delay_ms())
            ),
            "subtitles_earlier" | "subtitles_later" => t!("toast.no_subtitle_delay"),
            id => match shortcuts::skip_of(id) {
                Some((length, _)) => t!(
                    "toast.skip",
                    label = shortcut.label(),
                    amount = match length.secs(&self.config.controls) {
                        n if n >= 60 && n % 60 == 0 => t!("toast.minutes", n = n / 60),
                        n => t!("settings.seconds", n = n),
                    }
                ),
                None => shortcut.label(),
            },
        };
        let generation = self.key_toast.as_ref().map_or(0, |t| t.generation + 1);
        self.key_toast = Some(KeyToast {
            label: label.into_owned().into(),
            keys: shortcuts::key_caps(&keys),
            generation,
        });
        cx.notify();
        self._key_toast_timer = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(key_toast::SHOWN_FOR).await;
            let _ = this.update(cx, |view, cx| {
                view.key_toast = None;
                cx.notify();
            });
        }));
    }

    /// It disappears after a few seconds.
    pub(super) fn show_notice(&mut self, message: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.notice = Some(message.into());
        cx.notify();
        self._notice_timer = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(3)).await;
            let _ = this.update(cx, |view, cx| {
                view.notice = None;
                cx.notify();
            });
        }));
    }

    pub(super) fn on_mouse_move(
        &mut self,
        ev: &MouseMoveEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.speed_drag {
            if ev.pressed_button == Some(MouseButton::Left) {
                self.drag_speed(ev.position, cx);
            } else {
                self.end_speed_drag(cx); // released outside the window
            }
            return;
        }
        if self.volume_drag {
            if ev.pressed_button == Some(MouseButton::Left) {
                self.drag_volume(ev.position, cx);
            } else {
                self.end_volume_drag(cx); // released outside the window
            }
            return;
        }
        // In fullscreen the header appears when the pointer nears the top, even over disc menus, so
        // its menus and the way out of fullscreen stay reachable with the mouse.
        let at_top = self.fullscreen && f32::from(ev.position.y) < HEADER_H * 1.5;
        if at_top != self.pointer_at_top {
            self.pointer_at_top = at_top;
            cx.notify();
        }
        if self.overlay_open() {
            return;
        }
        if self.source.is_some() && self.controls.pointer_moved(ev.position) {
            self.controls_activity(cx);
        }
        // A nudge too small to bring the controller back shouldn't reveal the pointer either.
        if self.pointer_hidden() {
            super::hide_pointer();
        }
        if let Some(pos) = self.frame.to_frame(ev.position) {
            if self.last_mouse != Some(pos) {
                self.last_mouse = Some(pos);
                // Only forward hover once the pointer rests. Replacing the timer cancels the
                // previous one.
                self._hover_timer = Some(cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(hover::DWELL).await;
                    let _ = this.update(cx, |view, _| {
                        if view.hover.should_hover(pos) {
                            view.send(Command::MouseMove { x: pos.0, y: pos.1 });
                        }
                    });
                }));
            }
        }
    }

    pub(super) fn on_mouse_down(
        &mut self,
        ev: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.focus, cx);
        let Some((x, y)) = self.frame.to_frame(ev.position) else {
            return;
        };
        if self.source.is_none() || self.overlay_open() {
            return;
        }
        if self.in_menu() {
            // Disc menu buttons take the click. Drop any pending hover, which would otherwise
            // re-select what was just clicked.
            self._hover_timer = None;
            self.hover.clicked((x, y));
            self.send(Command::MouseClick { x, y });
        } else {
            // A click on the film itself, as configured in Settings → Controls → Mouse.
            let controls = &self.config.controls;
            let play_pause = controls.click == ClickAction::PlayPause;
            match (ev.click_count, controls.double_click) {
                (2, DoubleClickAction::Fullscreen) => {
                    // If the first click's play/pause is still pending, drop it. In a slower pair
                    // it has already happened, so undo it.
                    if self.click_pending.take().is_none()
                        && self
                            .click_toggled
                            .take()
                            .is_some_and(|at| at.elapsed() < DOUBLE_CLICK)
                    {
                        self.toggle_pause(cx);
                    }
                    self.toggle_fullscreen(window, cx);
                }
                (n, DoubleClickAction::Fullscreen) if n > 2 => {}
                // Double-click has an action, so wait to see if this click is the first of a pair.
                (_, DoubleClickAction::Fullscreen) if play_pause => {
                    self.click_pending = Some(cx.spawn(async move |this, cx| {
                        cx.background_executor().timer(CLICK_WAIT).await;
                        let _ = this.update(cx, |view, cx| {
                            view.click_pending = None;
                            view.click_toggled = Some(Instant::now());
                            view.toggle_pause(cx);
                        });
                    }));
                }
                _ if play_pause => self.toggle_pause(cx),
                _ => {}
            }
        }
    }

    /// Vertical scroll changes volume and horizontal seeks, as set in Settings → Controls → Mouse.
    pub(super) fn on_video_scroll(
        &mut self,
        ev: &ScrollEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let controls = &self.config.controls;
        let vertical = controls.scroll == ScrollAction::Volume;
        let horizontal = controls.horizontal_scroll == HorizontalScrollAction::Seek;
        if !(vertical || horizontal)
            || self.source.is_none()
            || self.overlay_open()
            || self.frame.to_frame(ev.position).is_none()
        {
            self.scroll_steps = (0.0, 0.0);
            return;
        }
        // Mouse wheels report lines (one step each), or pages when set to scroll a page at a time
        // (a step each too); touchpads report pixels.
        let (dx, dy) = match ev.delta {
            ScrollDelta::Lines(p) | ScrollDelta::Pages(p) => (p.x, p.y),
            ScrollDelta::Pixels(p) => (
                f32::from(p.x) / SCROLL_STEP_PX,
                f32::from(p.y) / SCROLL_STEP_PX,
            ),
        };
        let sign = if controls.natural_scrolling {
            -1.0
        } else {
            1.0
        };
        let (sx, sy) = &mut self.scroll_steps;
        *sx = if horizontal { *sx + dx * sign } else { 0.0 };
        *sy = if vertical { *sy + dy * sign } else { 0.0 };
        let whole = |v: &mut f32| {
            let n = v.trunc();
            *v -= n;
            n as i64
        };
        let (steps_x, steps_y) = (whole(sx), whole(sy));
        // Positive is up, which means louder.
        if steps_y != 0 {
            self.nudge_volume(steps_y as f32 * SCROLL_VOLUME_STEP, cx);
        }
        // Scrolling right gives a negative delta, which means forward.
        if steps_x != 0 {
            let secs = i64::from(SkipLength::Micro.secs(&self.config.controls));
            self.skip(-steps_x * secs, cx);
        }
    }
}
