//! Settings pages: appearance, playback, video, accessibility and other preferences.

use super::*;

impl PlayerView {
    pub(in crate::ui) fn close_settings(&mut self, cx: &mut Context<Self>) {
        self.settings = None;
        self.open_select = None;
        // Focus might have been in the "Never remember" field; give it back to the player.
        self.refocus_player = true;
        cx.notify();
    }

    pub(in crate::ui) fn toggle_advanced(&mut self, cx: &mut Context<Self>) {
        let Some(page) = self.settings else { return };
        if !self.advanced_open.remove(&page) {
            self.advanced_open.insert(page);
        }
        let generation = self
            .advanced_animation
            .map_or(1, |(_, g)| g.wrapping_add(1));
        self.advanced_animation = Some((page, generation));
        // When the animation finishes, settle the state. A collapsed panel's content is dropped at
        // that point.
        self._advanced_timer = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(settings::ADVANCED_ANIMATION)
                .await;
            let _ = this.update(cx, |view, cx| {
                if view
                    .advanced_animation
                    .is_some_and(|(_, g)| g == generation)
                {
                    view.advanced_animation = None;
                    cx.notify();
                }
            });
        }));
        cx.notify();
    }

    pub(super) fn advanced(&self, page: SettingsPage) -> settings::Advanced {
        settings::Advanced {
            open: self.advanced_open.contains(&page),
            animation: self
                .advanced_animation
                .filter(|(p, _)| *p == page)
                .map(|(_, g)| g),
        }
    }

    pub(in crate::ui) fn ask_reset_settings(&mut self, cx: &mut Context<Self>) {
        self.open_select = None;
        self.reset_confirm = true;
        cx.notify();
    }

    pub(in crate::ui) fn cancel_reset_settings(&mut self, cx: &mut Context<Self>) {
        self.reset_confirm = false;
        cx.notify();
    }

    /// Values that can only be set by hand in config.toml survive: the key file path, the default
    /// source and the OpenSubtitles API key. Imported keys and history live elsewhere and aren't
    /// touched.
    pub(in crate::ui) fn reset_settings(&mut self, cx: &mut Context<Self>) {
        self.reset_confirm = false;
        let old = std::mem::take(&mut self.config);
        self.config = old.reset();
        self.sync_scrobbler();
        self.apply_equaliser();
        // Apply the settings that take effect immediately. The others are read when they're next
        // needed.
        rust_i18n::set_locale(self.config.general.language.code());
        theme::apply(
            self.config.general.theme,
            self.appearance,
            self.desktop_prefs.high_contrast,
        );
        super::motion::apply(
            self.config.general.reduce_motion,
            self.desktop_prefs.reduce_motion,
            cx,
        );
        self.send_engine(Command::SetVolume(self.gain()));
        if self.config.audio.device != old.audio.device {
            self.send_engine(Command::SetAudioDevice(None));
        }
        self.save_settings();
        shortcuts::apply(&self.config.controls.shortcuts, cx);
        cx.refresh_windows();
        cx.notify();
    }

    pub(in crate::ui) fn set_settings_page(&mut self, page: SettingsPage, cx: &mut Context<Self>) {
        self.settings = Some(page);
        cx.notify();
    }

    /// Falls back to the default folder if none has been chosen.
    pub(in crate::ui) fn screenshot_dir(&self) -> Option<PathBuf> {
        self.config
            .video
            .screenshot_dir
            .clone()
            .or_else(screenshot::default_folder)
    }

    pub(in crate::ui) fn choose_screenshot_dir(&mut self, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            starting_directory: None,
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(t!("settings.choose_screenshot_folder").into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = paths.await else {
                return;
            };
            let Some(dir) = paths.into_iter().next() else {
                return;
            };
            let _ = this.update(cx, |view, cx| view.set_screenshot_dir(Some(dir), cx));
        })
        .detach();
    }

    pub(in crate::ui) fn set_screenshot_dir(
        &mut self,
        dir: Option<PathBuf>,
        cx: &mut Context<Self>,
    ) {
        // Picking the default folder explicitly is stored as no choice at all.
        let dir = dir.filter(|d| Some(d) != screenshot::default_folder().as_ref());
        if self.config.video.screenshot_dir != dir {
            self.config.video.screenshot_dir = dir;
            self.save_settings();
        }
        cx.notify();
    }

    /// Takes effect from the next frame.
    pub(in crate::ui) fn update_hdr(
        &mut self,
        change: impl FnOnce(&mut crate::config::VideoConfig),
        cx: &mut Context<Self>,
    ) {
        change(&mut self.config.video);
        self.video_control.set_tone_mapping(self.config.video.hdr());
        self.save_settings();
        cx.notify();
    }

    pub(in crate::ui) fn set_hardware_decoding(&mut self, on: bool, cx: &mut Context<Self>) {
        if self.config.video.hardware_decoding != on {
            self.config.video.hardware_decoding = on;
            self.video_control.set_hardware_decoding(on);
            self.save_settings();
        }
        cx.notify();
    }

    pub(in crate::ui) fn set_sd_upscaling(
        &mut self,
        value: crate::config::SdUpscaling,
        cx: &mut Context<Self>,
    ) {
        if self.config.video.sd_upscaling != value {
            self.config.video.sd_upscaling = value;
            self.video_control.set_upscaling(value.for_video());
            self.save_settings();
        }
        cx.notify();
    }

    pub(in crate::ui) fn set_frame_blending(&mut self, on: bool, cx: &mut Context<Self>) {
        if self.config.video.frame_blending != on {
            self.config.video.frame_blending = on;
            self.save_settings();
        }
        cx.notify();
    }

    /// Every output picks up the new gains at once, including whatever plays next.
    pub(super) fn apply_equaliser(&self) {
        bloom_media::set_equaliser(self.config.audio.equaliser.gains());
    }

    /// Jumps to `pos` as well as starting the drag.
    pub(in crate::ui) fn begin_slider_drag(
        &mut self,
        drag: settings::SliderDrag,
        pos: gpui::Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        self.slider_drag = Some(drag);
        self.drag_slider(pos, cx);
    }

    pub(in crate::ui) fn drag_slider(&mut self, pos: gpui::Point<Pixels>, cx: &mut Context<Self>) {
        let Some(drag) = self.slider_drag else { return };
        let Some(b) = self.slider_bounds.borrow().get(drag.id).copied() else {
            return;
        };
        let (width, height) = (f32::from(b.size.width), f32::from(b.size.height));
        // A slider taller than it is wide is vertical, with its maximum at the top.
        let fraction = if height > width {
            1.0 - f32::from(pos.y - b.origin.y) / height.max(1.0)
        } else {
            f32::from(pos.x - b.origin.x) / width.max(1.0)
        };
        (drag.apply)(&mut self.config, fraction.clamp(0.0, 1.0));
        self.apply_equaliser();
        self.apply_audio_delay();
        cx.notify();
    }

    /// For keyboard and screen-reader changes, which arrive as a fraction rather than a pointer
    /// position.
    pub(in crate::ui) fn set_slider(
        &mut self,
        drag: settings::SliderDrag,
        fraction: f32,
        cx: &mut Context<Self>,
    ) {
        (drag.apply)(&mut self.config, fraction.clamp(0.0, 1.0));
        self.apply_equaliser();
        self.apply_audio_delay();
        self.save_settings();
        cx.notify();
    }

    /// The value is only saved on release.
    pub(in crate::ui) fn end_slider_drag(&mut self) {
        if self.slider_drag.take().is_some() {
            self.save_settings();
        }
    }

    /// For settings with no immediate effect: change, save and redraw.
    pub(in crate::ui) fn update_config(
        &mut self,
        change: impl FnOnce(&mut Config),
        cx: &mut Context<Self>,
    ) {
        let before = toml::to_string(&self.config).ok();
        change(&mut self.config);
        if toml::to_string(&self.config).ok() != before {
            self.save_settings();
            self.sync_scrobbler();
            self.apply_equaliser();
        }
        cx.notify();
    }

    pub(in crate::ui) fn set_check_for_updates(&mut self, on: bool, cx: &mut Context<Self>) {
        if self.config.general.check_for_updates != on {
            self.config.general.check_for_updates = on;
            self.save_settings();
        }
        cx.notify();
    }

    pub(in crate::ui) fn set_theme(&mut self, value: Theme, cx: &mut Context<Self>) {
        if self.config.general.theme != value {
            self.config.general.theme = value;
            self.save_settings();
            self.apply_theme(cx);
        }
        cx.notify();
    }

    /// For the "System" theme this also follows the desktop's appearance. Every window is redrawn
    /// if the palette changed.
    pub(super) fn apply_theme(&mut self, cx: &mut Context<Self>) {
        let contrast = self.desktop_prefs.high_contrast;
        if theme::apply(self.config.general.theme, self.appearance, contrast) {
            cx.refresh_windows();
        }
    }

    /// Keeps focus inside the topmost dialog or popover, if one is open.
    pub(super) fn move_focus(
        &mut self,
        forward: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let scope = super::a11y::Scopes::top(cx);
        let start = window.focused(cx);
        // Cycle through the window's controls until we land in the dialog, or give up after going
        // all the way round.
        for _ in 0..512 {
            if forward {
                window.focus_next(cx);
            } else {
                window.focus_prev(cx);
            }
            let now = window.focused(cx);
            let inside = scope
                .as_ref()
                .is_none_or(|s| s.contains_focused(window, cx));
            if inside || now.is_none() || now == start {
                break;
            }
        }
        self.keyboard_focus = window.focused(cx);
        cx.notify();
    }

    pub(super) fn desktop_prefs_changed(
        &mut self,
        prefs: crate::desktop_prefs::DesktopPrefs,
        cx: &mut Context<Self>,
    ) {
        self.desktop_prefs = prefs;
        self.apply_theme(cx);
        super::motion::apply(self.config.general.reduce_motion, prefs.reduce_motion, cx);
    }

    pub(in crate::ui) fn set_reduce_motion(&mut self, value: ReduceMotion, cx: &mut Context<Self>) {
        if self.config.general.reduce_motion != value {
            self.config.general.reduce_motion = value;
            self.save_settings();
            super::motion::apply(value, self.desktop_prefs.reduce_motion, cx);
        }
        cx.notify();
    }

    pub(in crate::ui) fn set_text_size(&mut self, value: TextSize, cx: &mut Context<Self>) {
        if self.config.general.text_size != value {
            self.config.general.text_size = value;
            self.save_settings();
            // This redraws the cached page view too.
            cx.refresh_windows();
        }
        cx.notify();
    }

    pub(in crate::ui) fn set_language(&mut self, value: Language, cx: &mut Context<Self>) {
        if self.config.general.language != value {
            self.config.general.language = value;
            rust_i18n::set_locale(value.code());
            self.save_settings();
            // Text is looked up at draw time, so every window (picture-in-picture too) has to be
            // redrawn to change language.
            cx.refresh_windows();
        }
        cx.notify();
    }

    pub(in crate::ui) fn set_restart_playback(
        &mut self,
        value: RestartPlayback,
        cx: &mut Context<Self>,
    ) {
        if self.config.general.restart_playback != value {
            self.config.general.restart_playback = value;
            self.save_settings();
        }
        // Saves or drops the queues to match the new setting.
        self.queues_changed(cx);
        cx.notify();
    }

    /// False if `source` matches a "Never remember" pattern, by path or (once known) by disc name.
    pub(super) fn remembers(&self, source: &Path) -> bool {
        let name = self
            .disc
            .as_ref()
            .filter(|_| self.source.as_deref() == Some(source))
            .and_then(|d| d.disc_name.as_deref().or(d.udf_volume_id.as_deref()));
        !self.config.privacy.excludes(source, name)
    }

    /// Needs both "Save recently played items" on and `source` not excluded by "Never remember".
    pub(super) fn remembers_choices(&self, source: &Path) -> bool {
        self.config.privacy.save_recent && self.remembers(source)
    }

    /// Also clears the "Restart playback" session if it's for `source`.
    pub(super) fn forget_history_of(&mut self, source: &Path) {
        self.recent.forget(|e| e.source == source);
        if let Some(frame) = self.played_frames.remove(source) {
            let _ = std::fs::remove_file(frame);
        }
        if let Some(path) = &self.recent_path {
            self.recent.save(path);
        }
        if let Some(path) = &self.session_path {
            Session::clear(path);
        }
    }

    pub(in crate::ui) fn set_skip_menus_bluray(&mut self, on: bool, cx: &mut Context<Self>) {
        self.update_config(|c| c.player.skip_menus_bluray = on, cx);
    }

    pub(in crate::ui) fn set_skip_menus_uhd(&mut self, on: bool, cx: &mut Context<Self>) {
        self.update_config(|c| c.player.skip_menus_uhd = on, cx);
    }

    pub(in crate::ui) fn set_skip_menus_dvd(&mut self, on: bool, cx: &mut Context<Self>) {
        self.update_config(|c| c.player.skip_menus_dvd = on, cx);
    }

    pub(in crate::ui) fn set_save_recent(&mut self, on: bool, cx: &mut Context<Self>) {
        self.update_config(|c| c.privacy.save_recent = on, cx);
        self.queues_changed(cx);
    }

    pub(in crate::ui) fn set_remember_position(&mut self, on: bool, cx: &mut Context<Self>) {
        self.update_config(|c| c.privacy.remember_position = on, cx);
        // Rewrite the session so it includes or drops the position.
        self.save_session();
    }

    /// "Default" (the interface font) comes first, then every installed font.
    pub(in crate::ui) fn open_subtitle_font(&mut self, cx: &mut Context<Self>) {
        let mut fonts: Vec<String> = cx
            .text_system()
            .all_font_names()
            .into_iter()
            // Hide gpui's internal aliases such as ".SystemUIFont".
            .filter(|f| !f.starts_with('.'))
            .collect();
        fonts.sort_by_key(|f| f.to_lowercase());
        fonts.dedup();
        let mut options = vec![SharedString::from(t!("settings.subtitles_font_default"))];
        options.extend(fonts.into_iter().map(SharedString::from));
        self.subtitle_font.set_options(options);
    }

    /// Index 0 is "Default".
    pub(in crate::ui) fn pick_subtitle_font(&mut self, index: usize, cx: &mut Context<Self>) {
        let font = (index > 0)
            .then(|| {
                self.subtitle_font
                    .options()
                    .get(index)
                    .map(ToString::to_string)
            })
            .flatten();
        self.update_config(|c| c.subtitles.font = font, cx);
    }
}
