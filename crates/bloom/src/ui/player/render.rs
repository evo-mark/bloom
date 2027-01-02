//! Drawing the player: the page, the song controller and the whole window.

use super::*;

impl Render for PageView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.player
            .update(cx, |player, cx| player.page(window, cx))
            .unwrap_or_else(|_| gpui::Empty.into_any_element())
    }
}

impl Render for SongBar {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.player
            .update(cx, |player, cx| {
                player.song_controls(cx).map(IntoElement::into_any_element)
            })
            .ok()
            .flatten()
            .unwrap_or_else(|| gpui::Empty.into_any_element())
    }
}

impl Render for PlayerView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Interface text is sized in rems, so "Text size" works by scaling the rem.
        let text_scale = self.config.general.text_size.scale(cx.text_scale_factor());
        window.set_rem_size(px(16.0 * text_scale));
        super::a11y::Scopes::begin_frame(window, cx);
        let keyboard_focus = self
            .keyboard_focus
            .as_ref()
            .is_some_and(|f| f.is_focused(window));
        let title = self.window_title();
        if title != self.shown_title {
            window.set_window_title(&title);
            self.shown_title = title;
        }
        self.update_window(window, cx);
        let playing = self.source.is_some();
        let music_showing = self.sidebar_item == SidebarItem::Music && !playing;
        // The artist's picture animating to or from their page.
        let flight = music_showing
            .then(|| self.music_nav.flight_frame(Instant::now()))
            .flatten();
        if flight.is_some() {
            window.request_animation_frame();
        }
        // Keep a touchpad fling going after the fingers lift.
        if music_showing && self.music_nav.fling(Instant::now()) {
            window.request_animation_frame();
        }
        // Either the Videos list or a show's page, whichever is showing.
        if self.sidebar_item == SidebarItem::Videos && !playing {
            let handle = if self.shown_show().is_some() {
                self.videos_show_scroll.clone()
            } else {
                self.videos_scroll.0.borrow().base_handle.clone()
            };
            if self.videos_inertia.fling(&handle, Instant::now()) {
                window.request_animation_frame();
            }
        }
        if self.queue_open && self.queue_scroll.fling(Instant::now()) {
            window.request_animation_frame();
        }
        // End flings for any other scrolled dialogs drawn last frame.
        if cx.default_global::<Scrollers>().end_frame(false) {
            window.request_animation_frame();
        }
        if self.page_view.is_none() {
            let player = cx.entity();
            self.page_view = Some(cx.new(|cx| PageView {
                player: player.downgrade(),
                _player_changed: cx.observe(&player, |_, _, cx| cx.notify()),
            }));
        }
        if self.song_bar.is_none() {
            let player = cx.weak_entity();
            self.song_bar = Some(cx.new(|_| SongBar { player }));
        }
        if std::mem::take(&mut self.refocus_player) {
            window.focus(&self.focus, cx);
        }
        // Once a skip length field loses focus, go back to showing the saved value.
        if let Some(edit) = &self.skip_fields.editing
            && !self.skip_fields.focus[edit.index].is_focused(window)
        {
            self.skip_fields.editing = None;
        }
        let was_fullscreen = std::mem::replace(&mut self.fullscreen, window.is_fullscreen());
        if !self.fullscreen {
            self.pointer_at_top = false;
        }
        // With "Auto-hide controls: In Fullscreen Only", entering or leaving fullscreen changes the
        // rules, so show the controller and restart its hide timer.
        if self.fullscreen != was_fullscreen && self.controls_shown() {
            self.controls_activity(cx);
        }
        let header_opacity = self.fullscreen_header_opacity();
        // Show the rail when nothing is playing and hide it when something starts. Only act on the
        // change, so the user's toggle still works in either state.
        let idle = self.source.is_none();
        if self.idle != Some(idle) {
            self.sidebar.set_open(idle, self.idle.is_some());
            self.idle = Some(idle);
        }
        // The rail sits under the header, so there's none in fullscreen. Keep drawing while it
        // slides.
        let (openness, sliding) = self.sidebar.openness(Instant::now());
        self.rail_space = if self.fullscreen {
            0.0
        } else {
            sidebar::RAIL_W * openness
        };
        if sliding {
            window.request_animation_frame();
        }
        // Hide the pointer along with the controller. Any mouse movement brings both back, since
        // the platform shows the pointer whenever it moves.
        self.controls.settle(Instant::now());
        if self.pointer_hidden() && cx.is_cursor_visible() {
            super::hide_pointer();
        }
        let song_showing = self.song.is_some() && !playing;
        let page_view = self.page_view.clone();
        let song_bar = self.song_bar.clone().filter(|_| song_showing);
        div()
            .id("player")
            .font_family(super::ui_font())
            .key_context(if keyboard_focus {
                "Player KeyboardFocus"
            } else {
                "Player"
            })
            .track_focus(&self.focus)
            .on_action(
                cx.listener(|this, _: &FocusNext, window, cx| this.move_focus(true, window, cx)),
            )
            .on_action(
                cx.listener(|this, _: &FocusPrev, window, cx| this.move_focus(false, window, cx)),
            )
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(colors().background)
            .text_color(colors().text)
            .on_drop(cx.listener(|this, paths: &gpui::ExternalPaths, _, cx| {
                this.files_dropped(paths.paths().to_vec(), cx)
            }))
            .on_action(cx.listener(|this, _: &OpenFile, _, cx| this.prompt_open_file(cx)))
            .on_action(cx.listener(|this, _: &OpenFolder, _, cx| this.prompt_open(cx)))
            .on_action(cx.listener(|this, _: &OpenDisc, _, cx| this.open_disc_picker(cx)))
            .on_action(cx.listener(|this, _: &Eject, _, cx| this.eject(cx)))
            .on_action(cx.listener(|this, _: &OpenSettings, _, cx| this.open_settings(cx)))
            .on_action(cx.listener(|this, _: &EditShortcuts, window, cx| {
                this.open_shortcut_editor(window, cx)
            }))
            .on_action(cx.listener(|this, _: &TogglePause, _, cx| this.toggle_pause(cx)))
            .on_action(cx.listener(|this, _: &TakeScreenshot, _, cx| this.take_screenshot(cx)))
            .on_action(cx.listener(|this, _: &CycleSubtitles, _, cx| this.cycle_subtitles(cx)))
            .on_action(cx.listener(|this, _: &CycleAudio, _, cx| this.cycle_audio(cx)))
            .on_action(
                cx.listener(|this, _: &AudioEarlier, _, cx| this.nudge_audio_delay(false, cx)),
            )
            .on_action(cx.listener(|this, _: &AudioLater, _, cx| this.nudge_audio_delay(true, cx)))
            .on_action(
                cx.listener(|this, _: &SubtitlesEarlier, _, cx| {
                    this.nudge_subtitle_delay(false, cx)
                }),
            )
            .on_action(
                cx.listener(|this, _: &SubtitlesLater, _, cx| this.nudge_subtitle_delay(true, cx)),
            )
            .on_action(cx.listener(|this, _: &NextChapter, _, cx| this.next_chapter(cx)))
            .on_action(cx.listener(|this, _: &PreviousChapter, _, cx| this.previous_chapter(cx)))
            .on_action(cx.listener(|this, _: &SkipIntro, _, cx| this.skip_intro(cx)))
            .on_action(cx.listener(|this, _: &StopPlayback, window, cx| {
                // Esc closes popovers and dialogs, then leaves fullscreen, and only then stops
                // playback.
                if !this.close_topmost(cx)
                    && !this.leave_fullscreen(window, cx)
                    && !this.close_artist(cx)
                    && !this.close_playlist(cx)
                {
                    this.stop_by_user(cx);
                }
            }))
            .on_action(cx.listener(|this, _: &MenuUp, _, _| this.key(Key::Up)))
            .on_action(cx.listener(|this, _: &MenuDown, _, _| this.key(Key::Down)))
            .on_action(cx.listener(|this, _: &MenuLeft, _, _| this.key(Key::Left)))
            .on_action(cx.listener(|this, _: &MenuRight, _, _| this.key(Key::Right)))
            .on_action(cx.listener(|this, _: &MenuEnter, _, _| this.key(Key::Enter)))
            .on_action(cx.listener(|this, _: &TopMenu, _, cx| this.top_menu(cx)))
            .on_action(cx.listener(|this, _: &ToggleFullscreen, window, cx| {
                this.toggle_fullscreen(window, cx)
            }))
            .on_action(cx.listener(|this, _: &ToggleCompactControls, _, cx| {
                this.toggle_compact_controls(cx)
            }))
            .on_action(cx.listener(|this, _: &PopupMenu, _, cx| {
                if !this.refused(Uo::PopupOn, cx) {
                    this.key(Key::Popup);
                }
            }))
            .on_action(cx.listener(|this, _: &ColorRed, _, _| this.key(Key::Red)))
            .on_action(cx.listener(|this, _: &ColorGreen, _, _| this.key(Key::Green)))
            .on_action(cx.listener(|this, _: &ColorYellow, _, _| this.key(Key::Yellow)))
            .on_action(cx.listener(|this, _: &ColorBlue, _, _| this.key(Key::Blue)))
            .on_action(cx.listener(|this, _: &Dismiss, window, cx| {
                if !this.close_topmost(cx)
                    && !this.leave_fullscreen(window, cx)
                    && !this.close_artist(cx)
                {
                    this.close_playlist(cx);
                }
            }))
            .on_action(cx.listener(|this, _: &SkipBackMicro, _, cx| {
                this.skip_by(SkipLength::Micro, false, cx)
            }))
            .on_action(cx.listener(|this, _: &SkipForwardMicro, _, cx| {
                this.skip_by(SkipLength::Micro, true, cx)
            }))
            .on_action(cx.listener(|this, _: &SkipBackShort, _, cx| {
                this.skip_by(SkipLength::Short, false, cx)
            }))
            .on_action(cx.listener(|this, _: &SkipForwardShort, _, cx| {
                this.skip_by(SkipLength::Short, true, cx)
            }))
            .on_action(cx.listener(|this, _: &SkipBackMedium, _, cx| {
                this.skip_by(SkipLength::Medium, false, cx)
            }))
            .on_action(cx.listener(|this, _: &SkipForwardMedium, _, cx| {
                this.skip_by(SkipLength::Medium, true, cx)
            }))
            .on_action(cx.listener(|this, _: &SkipBackLong, _, cx| {
                this.skip_by(SkipLength::Long, false, cx)
            }))
            .on_action(cx.listener(|this, _: &SkipForwardLong, _, cx| {
                this.skip_by(SkipLength::Long, true, cx)
            }))
            .on_scroll(cx.listener(Self::on_video_scroll))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_down(
                MouseButton::Navigate(NavigationDirection::Back),
                cx.listener(|view, _, _, cx| {
                    if !view.overlay_open() && !view.close_artist(cx) {
                        view.close_playlist(cx);
                    }
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|view, ev: &MouseDownEvent, _, cx| {
                    if !view.overlay_open() {
                        view.open_video_menu(ev.position, cx);
                    }
                }),
            )
            // Shift+F10 or the Menu key during a film opens its menu in the middle of the window.
            .on_key_down(cx.listener(|view, ev: &gpui::KeyDownEvent, window, cx| {
                if super::a11y::is_menu_key(&ev.keystroke)
                    && view.source.is_some()
                    && !view.overlay_open()
                {
                    let size = window.viewport_size();
                    view.open_video_menu(gpui::point(size.width / 2., size.height / 2.), cx);
                    cx.stop_propagation();
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.end_volume_drag(cx);
                    this.end_speed_drag(cx);
                }),
            )
            .when(!self.fullscreen, |d| d.child(self.header(window, cx)))
            .child(
                div()
                    .flex_1()
                    .min_h(px(0.))
                    .flex()
                    .flex_row()
                    .when(self.rail_space > 0.0, |d| {
                        d.child(sidebar::rail(
                            self.sidebar_item,
                            self.rail_space,
                            !self.audio_cds.is_empty(),
                            cx,
                        ))
                    })
                    .child(
                        div()
                            .relative()
                            .flex_1()
                            .min_w(px(0.))
                            .flex()
                            .flex_col()
                            .children(page_view.map(|page| {
                                page.cached(StyleRefinement::default().flex_1().min_h(px(0.)))
                            }))
                            // The song controller stays docked at the bottom while a song plays.
                            .children(song_bar),
                    ),
            )
            .when_some(flight, |d, flight| d.child(music::flying_picture(flight)))
            .when_some(self.settings, |d, page| {
                d.child(settings::panel(
                    settings::PanelModel {
                        page,
                        config: &self.config,
                        keys_state: &self.keys,
                        privacy: &self.privacy,
                        privacy_focused: self.privacy.focus.is_focused(window),
                        subtitle_font: &self.subtitle_font,
                        subtitle_font_focused: self.subtitle_font.focus.is_focused(window),
                        // Show "Looking…" while the first scan is still running.
                        audio_types: (!(self.music.extensions.is_empty()
                            && self.library_status.busy()))
                        .then_some(&self.music.extensions),
                        video_types: self.video_types.as_ref(),
                        integrations: &self.integrations,
                        token_focused: self.integrations.token_focus.is_focused(window),
                        listenbrainz_rejected: self
                            .scrobbler
                            .rejected(scrobble::Service::ListenBrainz),
                        librefm_rejected: self.scrobbler.rejected(scrobble::Service::LibreFm),
                        keep_on_top_supported: self.on_x11,
                        skip_fields: &self.skip_fields,
                        skip_focused: std::array::from_fn(|i| {
                            self.skip_fields.focus[i].is_focused(window)
                        }),
                        audio_devices: &self.audio_devices,
                        open_select: self.open_select,
                        advanced: self.advanced(page),
                        slider_bounds: &self.slider_bounds,
                        update: &self.update_state,
                        updates_shown: self.install.checks(),
                    },
                    cx,
                ))
            })
            .when(self.reset_confirm, |d| d.child(settings::reset_dialog(cx)))
            .when_some(self.trash_confirm.as_ref(), |d, confirm| {
                d.child(file_actions::trash_dialog(confirm, cx))
            })
            .when(self.cd_folder_dialog, |d| {
                d.child(audio_cd_ui::folder_dialog(
                    &self.config.audio.roots(),
                    self.config.audio.cd_format,
                    cx,
                ))
            })
            .when_some(self.cd_menu.as_ref(), |d, menu| {
                let count = self.audio_cds.first().map_or(0, |cd| cd.tracks.len());
                d.child(
                    overlay::backdrop(
                        "cd-menu-backdrop",
                        false,
                        |view, cx| view.close_cd_menu(cx),
                        cx,
                    )
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(|view, _, _, cx| {
                            view.close_cd_menu(cx);
                            cx.stop_propagation();
                        }),
                    ),
                )
                .child(audio_cd_ui::track_menu(
                    menu,
                    &self.cd_selected,
                    count,
                    self.cd_import.is_some(),
                    cx,
                ))
            })
            .when_some(self.shortcut_editor.as_ref(), |d, editor| {
                d.child(shortcut_editor::dialog(
                    editor,
                    &self.config.controls.shortcuts,
                    cx,
                ))
            })
            // In fullscreen the header floats over the video.
            .when(self.fullscreen && header_opacity > 0.0, |d| {
                d.child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .right_0()
                        .opacity(header_opacity)
                        .child(self.header(window, cx)),
                )
            })
            .when_some(self.key_toast.as_ref(), |d, toast| {
                d.child(key_toast::toast(toast, self.header_space() + 16.))
            })
            // Errors float as well, so they never push the video around, which would also throw off
            // menu mouse coordinates.
            .when_some(self.notice.clone(), |d, notice| {
                d.child(
                    div()
                        .absolute()
                        .top(px(self.header_space() + 16.))
                        .left_0()
                        .right_0()
                        .flex()
                        .justify_center()
                        .child(
                            div()
                                .px_3()
                                .py_1p5()
                                .rounded_md()
                                .bg(colors().popover)
                                .border_1()
                                .border_color(colors().popover_border)
                                .text_sm()
                                .child(notice),
                        ),
                )
            })
            .when_some(self.error.clone(), |d, err| {
                d.child(
                    div()
                        .absolute()
                        .top(px(HEADER_H))
                        .left_0()
                        .right_0()
                        .px_3()
                        .py_2()
                        .bg(colors().error_bg)
                        .text_sm()
                        .child(err),
                )
            })
            .when(self.media_menu.is_some(), |d| {
                d.child(overlay::backdrop(
                    "subtitle-menu-backdrop",
                    false,
                    |view, cx| view.close_media_menu(cx),
                    cx,
                ))
            })
            .when(self.queue_open, |d| {
                d.child(overlay::backdrop(
                    "queue-backdrop",
                    false,
                    |view, cx| view.close_queue(cx),
                    cx,
                ))
            })
            // An invisible layer catches clicks outside the video menu so they close it without
            // reaching the disc menu underneath. Right-clicking elsewhere on the video moves the
            // menu there.
            .when_some(self.video_menu, |d, at| {
                let (chapters, current_chapter) = self.chapter_choices();
                d.child(
                    overlay::backdrop(
                        "video-menu-backdrop",
                        false,
                        |view, cx| view.close_video_menu(cx),
                        cx,
                    )
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(|view, ev: &MouseDownEvent, _, cx| {
                            view.video_menu = None;
                            view.open_video_menu(ev.position, cx);
                            cx.notify();
                            cx.stop_propagation();
                        }),
                    ),
                )
                .child(video_menu::menu(
                    VideoMenuModel {
                        playing: self.source.is_some(),
                        paused: self.paused,
                        fullscreen: window.is_fullscreen(),
                        can_screenshot: self.can_screenshot(),
                        blocked: self.disc_blocked(),
                        sub: self.video_sub,
                        aspect: self.aspect_ratio,
                        crop: self.crop_mode,
                        disc: self.source.is_some() && !self.playing_file(),
                        titles: self.disc_titles.clone(),
                        current_playlist: self.playlist.as_ref().map(|p| p.playlist),
                        angles: self.playlist.as_ref().map_or(1, |p| p.angle_count),
                        angle: self.nav.angle.unwrap_or(0),
                        audio: self.audio_choices(),
                        subtitles: self.subtitle_choices(),
                        muted: self.config.audio.muted,
                        audio_delay: Delay {
                            ms: self.audio_delay_ms(),
                            enabled: true,
                            can_reset: self.audio_delay_changed(),
                            keys: self.delay_keys("audio_earlier", "audio_later"),
                        },
                        subtitle_delay: Delay {
                            ms: self.subtitle_delay_ms(),
                            enabled: self.can_delay_subtitles(),
                            can_reset: self.subtitle_delay_ms() != 0,
                            keys: self.delay_keys("subtitles_earlier", "subtitles_later"),
                        },
                        chapters,
                        current_chapter,
                        can_add_chapter: self.can_add_chapter(),
                    },
                    at,
                    cx,
                ))
            })
            // The quick menu gets the same click-catching layer.
            .when(self.quick_menu.is_some(), |d| {
                d.child(overlay::backdrop(
                    "quick-menu-backdrop",
                    false,
                    |view, cx| view.close_quick_menu(cx),
                    cx,
                ))
            })
            .when(self.about_open, |d| {
                d.child(app_menu::about(self.disc.as_ref(), cx))
            })
            .when_some(self.os_search.as_ref(), |d, state| {
                d.child(opensubtitles_dialog::dialog(state, cx))
            })
            .when_some(self.song_menu.as_ref(), |d, menu| {
                let model = SongMenuModel {
                    can_play: self.source.is_none(),
                    more_after: self.album_from(&menu.song, false).len() > 1,
                    album_has_more: self.whole_album(&menu.song).len() > 1,
                    plays: self
                        .play_stats
                        .get(&menu.song.artist, &menu.song.album, &menu.song.track.title)
                        .map_or(0, |p| p.count),
                };
                d.child(
                    overlay::backdrop(
                        "song-menu-backdrop",
                        false,
                        |view, cx| view.close_song_menu(cx),
                        cx,
                    )
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(|view, _, _, cx| {
                            view.close_song_menu(cx);
                            cx.stop_propagation();
                        }),
                    ),
                )
                .child(song_menu::menu(menu, model, cx))
            })
            .when_some(self.art_menu.as_ref(), |d, menu| {
                d.child(
                    overlay::backdrop(
                        "art-menu-backdrop",
                        false,
                        |view, cx| view.close_art_menu(cx),
                        cx,
                    )
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(|view, _, _, cx| {
                            view.close_art_menu(cx);
                            cx.stop_propagation();
                        }),
                    ),
                )
                .child(art_menu::menu(menu, cx))
            })
            .when_some(self.tag_editor.as_ref(), |d, editor| {
                let focused = editor.focus.iter().position(|f| f.is_focused(window));
                d.child(tag_editor::dialog(editor, focused, cx))
            })
            .when_some(self.video_item_menu.as_ref(), |d, menu| {
                d.child(
                    overlay::backdrop(
                        "video-item-menu-backdrop",
                        false,
                        |view, cx| view.close_video_item_menu(cx),
                        cx,
                    )
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(|view, _, _, cx| {
                            view.close_video_item_menu(cx);
                            cx.stop_propagation();
                        }),
                    ),
                )
                .child(video_details::menu(
                    menu,
                    self.video_ratings.get(&menu.rated).unwrap_or(0),
                    cx,
                ))
            })
            .when_some(self.details_editor.as_ref(), |d, editor| {
                let focused = editor.focus.iter().position(|f| f.is_focused(window));
                d.child(video_details::dialog(editor, focused, cx))
            })
            .when_some(self.resume_prompt.as_ref(), |d, session| {
                d.child(resume_prompt::dialog(session, cx))
            })
            .child(drop_prompt::drop_target())
            .when_some(self.drop_prompt.as_ref(), |d, prompt| {
                d.child(drop_prompt::dialog(prompt, cx))
            })
            .when_some(self.play_prompt.as_ref(), |d, choice| {
                let playing = if choice.is_song() {
                    self.song.as_ref().map(|s| s.track.title.clone())
                } else {
                    self.source.is_some().then(|| self.now_playing_title())
                };
                d.child(play_prompt::dialog(choice, playing, cx))
            })
            .when_some(self.insert_prompt.as_ref(), |d, media| {
                d.child(insert_prompt::dialog(media, cx))
            })
            .when(self.update_prompt && self.update_state.has_dialog(), |d| {
                d.child(update_prompt::dialog(&self.update_state, &self.install, cx))
            })
            .when_some(self.unlock.as_ref(), |d, state| {
                d.child(unlock::dialog(state, cx))
            })
            .when_some(self.disc_picker.as_ref(), |d, picker| {
                let model = PickerModel {
                    picker,
                    probes: &self.disc_probes,
                    playing: self.source.as_ref(),
                    resume: self.picker_resume_points(),
                };
                d.child(disc_picker::dialog(model, cx))
            })
            .when_some(self.add_key.as_ref(), |d, state| {
                d.child(add_key::dialog(state, cx))
            })
            .when_some(self.playlist_picker.as_ref(), |d, picker| {
                d.child(
                    overlay::backdrop(
                        "playlist-picker-backdrop",
                        false,
                        |view, cx| view.close_playlist_picker(cx),
                        cx,
                    )
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(|view, _, _, cx| {
                            view.close_playlist_picker(cx);
                            cx.stop_propagation();
                        }),
                    ),
                )
                .child(playlist_ui::picker(picker, &self.playlists, cx))
            })
            .when_some(self.playlist_item_menu.as_ref(), |d, menu| {
                let count = self.open_playlist_len();
                d.child(
                    overlay::backdrop(
                        "playlist-item-menu-backdrop",
                        false,
                        |view, cx| view.close_playlist_item_menu(cx),
                        cx,
                    )
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(|view, _, _, cx| {
                            view.close_playlist_item_menu(cx);
                            cx.stop_propagation();
                        }),
                    ),
                )
                .child(playlist_ui::item_menu(menu, count, cx))
            })
            .when_some(self.playlist_name.as_ref(), |d, state| {
                d.child(playlist_ui::name_dialog(state, cx))
            })
            .when_some(self.chapter_dialog.as_ref(), |d, state| {
                d.child(chapter_dialog::dialog(state, cx))
            })
    }
}
