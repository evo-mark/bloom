//! Drawing the video: the header, frames, overlays, crop and the controller.

use super::*;

impl PlayerView {
    pub(super) fn header(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut badges: Vec<Cow<'static, str>> = Vec::new();
        if let Some(d) = &self.disc {
            if d.uhd {
                badges.push("UHD".into());
            }
            if d.bdj_detected {
                badges.push(if d.bdj_handled {
                    "BD-J".into()
                } else {
                    t!("header.no_jvm")
                });
            }
            if d.aacs.detected {
                badges.push(
                    if d.aacs.handled {
                        "AACS ✓"
                    } else {
                        "AACS ✗"
                    }
                    .into(),
                );
            }
            if d.bdplus.detected {
                badges.push(
                    if d.bdplus.handled {
                        "BD+ ✓"
                    } else {
                        "BD+ ✗"
                    }
                    .into(),
                );
            }
        }

        div()
            .id("header")
            .h(px(HEADER_H))
            .w_full()
            // Keep the header and controller up while the pointer is over them.
            .on_hover(cx.listener(|view, hovered: &bool, _, cx| {
                view.controls.hovered = *hovered;
                if !*hovered {
                    view.controls_activity(cx);
                }
            }))
            // In fullscreen the bar floats over the video, so stop clicks on it reaching the video
            // (play/pause, disc menu presses). Its own buttons have already handled them.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .px_2()
            .flex()
            .flex_row()
            .items_center()
            .gap_1()
            .bg(colors().header)
            .text_sm()
            .child(
                svg()
                    .path("logo.svg")
                    .flex_none()
                    .size(px(20.))
                    .mx_1()
                    .text_color(colors().logo),
            )
            .child(
                // A column, so the anchored menu opens directly under the button.
                div()
                    .flex()
                    .flex_col()
                    .child(
                        title_bar::more_button(self.quick_menu.is_some())
                            .when(self.quick_menu.is_some(), |d| d.bg(colors().hover))
                            .on_click(cx.listener(|this, _, _, cx| this.toggle_quick_menu(cx))),
                    )
                    .when_some(self.quick_menu, |d, state| {
                        d.child(quick_menu::menu(state, self.recent_items(), cx))
                    }),
            )
            .child(
                title_bar::sidebar_button(self.sidebar).on_click(cx.listener(|this, _, _, cx| {
                    this.sidebar.toggle();
                    cx.notify();
                })),
            )
            .child(title_bar::divider())
            .child(breadcrumbs::bar(self.breadcrumbs(), cx))
            .child(div().flex_1())
            .children(badges.into_iter().map(|b| {
                div()
                    .px_2()
                    .rounded_sm()
                    .bg(colors().control)
                    .text_xs()
                    .child(b)
            }))
            .when(self.pip_supported, |d| {
                d.child(
                    title_bar::pip_button(self.pip.is_some())
                        .on_click(cx.listener(|this, _, window, cx| this.toggle_pip(window, cx))),
                )
            })
            .child(
                title_bar::fullscreen_button(window.is_fullscreen()).on_click(
                    cx.listener(|this, _, window, cx| this.toggle_fullscreen(window, cx)),
                ),
            )
    }

    pub(super) fn disc_chooser(
        &self,
        choice: &DiscChoice,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let heading = t!(
            "start.many_discs",
            folder = display_name(&choice.root),
            count = choice.discs.len()
        );
        let start = choice.start;
        let buttons = choice.discs.iter().enumerate().map(|(i, disc)| {
            let label = disc
                .strip_prefix(&choice.root)
                .map(|p| p.display().to_string())
                .unwrap_or_else(|_| disc.display().to_string());
            let disc = disc.clone();
            div()
                .id(("disc", i))
                .w(px(480.))
                .px_4()
                .py_2()
                .rounded_md()
                .bg(colors().control)
                .hover(|s| s.bg(colors().accent).text_color(colors().on_accent))
                .cursor_pointer()
                .truncate()
                .child(label)
                .on_click(cx.listener(move |this, _, _, cx| this.start(disc.clone(), start, cx)))
        });

        div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap_2()
            .child(div().text_xl().mb_2().child(heading))
            .children(buttons)
            .child(
                div()
                    .id("cancel-choice")
                    .mt_2()
                    .text_sm()
                    .text_color(colors().muted)
                    .hover(|s| s.text_color(colors().text))
                    .cursor_pointer()
                    .child(t!("common.cancel"))
                    .on_click(cx.listener(|this, _, _, cx| this.reset(cx))),
            )
    }

    /// Zero in fullscreen, where the header floats.
    pub(super) fn header_space(&self) -> f32 {
        if self.fullscreen { 0.0 } else { HEADER_H }
    }

    pub(super) fn fullscreen_header_opacity(&self) -> f32 {
        let pinned = self.source.is_none() || self.pointer_at_top || self.quick_menu.is_some();
        if pinned {
            1.0
        } else {
            self.controls.visibility_at(Instant::now())
        }
    }

    /// Keeps requesting redraws every refresh while frames are queued and playing.
    pub(super) fn shown_frames(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Shown<VideoImage>> {
        self.refresh.frame(Instant::now(), self.animating);
        let vsync = self.refresh.ticks();
        // The frame we pick now actually reaches the screen at the next refresh.
        let t0 = self.pts_clock.as_ref().and_then(|c| c()).map(|t| t + vsync);
        let (shown, done) = self
            .frames
            .pick(t0, vsync, self.config.video.frame_blending);
        for old in done {
            cx.drop_image(old.image, Some(window));
        }
        self.animating = !self.paused && self.frames.len() > 1;
        if self.animating {
            window.request_animation_frame();
        }
        shown
    }

    pub(super) fn video(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        // Letterbox the 16:9 frame into the space below the header and beside the rail. `frame`
        // stays in window coordinates so pointer positions can be mapped onto disc menus.
        let vp = window.viewport_size();
        let top = self.header_space();
        let left = self.rail_space;
        let (aw, ah) = (
            (f32::from(vp.width) - left).max(0.0),
            (f32::from(vp.height) - top).max(0.0),
        );
        self.ease_crop(window);
        let layout = framing::layout(
            (aw, ah),
            FRAME_W / FRAME_H,
            self.last_aspect,
            self.aspect_ratio.value(),
            self.shown_crop,
        );
        let (frame, visible, picture) = (layout.frame, layout.visible, layout.picture);
        self.frame = FrameRect {
            x: left + frame.x,
            y: top + frame.y,
            w: frame.w,
            h: frame.h,
        };

        if self.pip.is_some() {
            return self.pip_placeholder(cx).into_any_element();
        }
        // Don't decode frames bigger than the visible area needs.
        self.show_video_at(picture.w.min(aw * 2.0), picture.h.min(ah * 2.0), window);
        let has_picture = self.has_picture();
        // Position relative to the visible part's top-left corner.
        let place = framing::Rect {
            x: picture.x - visible.x,
            y: picture.y - visible.y,
            ..picture
        };
        let video = self.current_frame((visible.w, visible.h), Some(place), window, cx);
        // Rather than hiding under the controller, PG subtitles rise with it as it slides in. The
        // controller is at the bottom of the window, so only the part of it that reaches above the
        // space below the picture gets in the way.
        let raised = controls::HEIGHT * controls::ease(self.controls.visibility_at(Instant::now()));
        let lift = (raised - (ah - visible.bottom())).max(0.0);
        let menus_and_subtitles = OverlayPlacement {
            frame: framing::Rect {
                x: frame.x - visible.x,
                y: frame.y - visible.y,
                ..frame
            },
            lift,
            // If cropping removed the bar a subtitle sat in, bring it up into the picture.
            keep_within: Some(visible.h),
        };
        let layers = self.overlay_layers(menus_and_subtitles);
        let pictures = self.file_subtitle_pictures(place, lift, visible.h);
        let cue = self.external_cue(visible.h, lift);

        div()
            .relative()
            .flex_1()
            .child(
                div()
                    .absolute()
                    .left(px(frame.x))
                    .top(px(frame.y))
                    .w(px(frame.w))
                    .h(px(frame.h))
                    .bg(colors().video)
                    .when(!has_picture, |d| {
                        d.flex()
                            .items_center()
                            .justify_center()
                            .text_color(colors().faint)
                            .child(t!("common.loading"))
                    }),
            )
            .child(
                // Only the uncropped part of the picture is shown.
                div()
                    .absolute()
                    .left(px(visible.x))
                    .top(px(visible.y))
                    .w(px(visible.w))
                    .h(px(visible.h))
                    .overflow_hidden()
                    .children(video)
                    .children(layers)
                    .children(pictures),
            )
            .child(
                div()
                    .absolute()
                    .left(px(visible.x))
                    .top(px(visible.y))
                    .w(px(visible.w))
                    .h(px(visible.h))
                    .children(cue),
            )
            // Spans the bottom of the window beside the rail, not the letterboxed picture, and
            // clips while sliding.
            .overflow_hidden()
            .children(self.skip_intro_button(raised, cx))
            .children(self.controller(window, cx))
            .into_any_element()
    }

    /// Asks for frames no bigger than `w` × `h` logical pixels so large video stays cheap to draw.
    /// The size is rounded up so resizing the window only rebuilds the scaler occasionally.
    pub(super) fn show_video_at(&mut self, w: f32, h: f32, window: &Window) {
        const STEP: u32 = 128;
        let device = |v: f32| ((v * window.scale_factor()).ceil() as u32).div_ceil(STEP) * STEP;
        let (w, h) = (device(w), device(h));
        if w > 0 && h > 0 {
            self.video_control.set_output_size(Some((w, h)));
        }
    }

    /// Blends with the next frame if frame blending is on. Without `place`, the frame fills `area`
    /// at its own shape: non-square-pixel SD is stretched to 16:9 or 4:3, and anything else is
    /// centred. With `place`, the picture goes there instead, cropped or reshaped. Also advances
    /// the frame queue.
    pub(super) fn current_frame(
        &mut self,
        area: (f32, f32),
        place: Option<framing::Rect>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let shown = self.shown_frames(window, cx)?;
        self.on_screen = Some((shown.base.image.clone(), shown.base_pts));
        self.last_aspect = shown.base.aspect;
        let (x, y, w, h) = match place {
            Some(r) => (r.x, r.y, r.w, r.h),
            None => fit_shape(area, shown.base.aspect),
        };
        // Both images are positioned absolutely at identical bounds. Left in the flow, an image
        // takes its height from its own pixel aspect, which made a blended 3:2 SD frame draw
        // enlarged and offset, like a ghost.
        let picture = |image: Arc<RenderImage>| {
            img(image)
                .absolute()
                .left(px(x))
                .top(px(y))
                .w(px(w))
                .h(px(h))
                .object_fit(ObjectFit::Fill)
        };
        Some(
            div()
                .absolute()
                .size_full()
                .child(picture(shown.base.image))
                .children(shown.next.map(|(next, alpha)| {
                    div()
                        .absolute()
                        .size_full()
                        .opacity(alpha)
                        .child(picture(next.image))
                })),
        )
    }

    pub(super) fn overlay_layers(&self, place: OverlayPlacement) -> Vec<impl IntoElement + use<>> {
        let frame = place.frame;
        let (sx, sy) = (frame.w / FRAME_W, frame.h / FRAME_H);
        self.overlays
            .iter()
            .enumerate()
            .filter_map(|(i, l)| l.as_ref().map(|l| (i, l)))
            .map(|(i, l)| {
                let (w, h) = (f32::from(l.w) * sx, f32::from(l.h) * sy);
                let mut y = frame.y + f32::from(l.y) * sy;
                if i == plane_index(Plane::Pg) {
                    if let Some(bottom) = place.keep_within {
                        y = y.min(bottom - h).max(0.0);
                    }
                    y -= place.lift;
                }
                img(l.image.clone())
                    .absolute()
                    .left(px(frame.x + f32::from(l.x) * sx))
                    .top(px(y))
                    .w(px(w))
                    .h(px(h))
            })
            .collect()
    }

    /// Either Video → Crop's fixed shape or the bars Auto found. Never crops in disc menus.
    pub(super) fn target_crop(&self) -> Crop {
        match self.crop_mode {
            CropMode::Auto if self.in_menu() => Crop::NONE,
            CropMode::Auto => self.auto_crop.crop(),
            mode => mode.fixed_crop(self.aspect_ratio.value().unwrap_or(self.last_aspect)),
        }
    }

    pub(super) fn ease_crop(&mut self, window: &mut Window) {
        let target = self.target_crop();
        let now = Instant::now();
        if self.shown_crop.is_close(target) || super::motion::reduced() {
            self.shown_crop = target;
            self.crop_moved = None;
            return;
        }
        let dt = self
            .crop_moved
            .map_or(0.016, |t| now.duration_since(t).as_secs_f32().min(0.1));
        self.shown_crop = self
            .shown_crop
            .toward(target, 1.0 - (-dt / CROP_EASE).exp());
        self.crop_moved = Some(now);
        window.request_animation_frame();
    }

    /// Handles its own fade.
    pub(super) fn controller(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement> {
        let now = Instant::now();
        self.controls.settle(now);
        if self.controls.animating(now) {
            window.request_animation_frame();
        }
        let visibility = self.controls.visibility_at(now);
        if visibility <= 0.0 {
            // The controller hid without a hover-out event, so clear the seek bar hover ourselves.
            self.seek_hover = None;
            if let Some(p) = self.previews.as_mut() {
                p.unhover();
            }
            return None;
        }
        let playlist = self.playlist.as_ref();
        let time = self
            .position
            .filter(|p| playlist.is_some_and(|i| i.playlist == p.playlist))
            .map(|p| p.time);
        let model = ControlsModel {
            blocked: self.disc_blocked(),
            paused: self.paused,
            time,
            playlist,
            duration: None,
            waveform: None,
            now_playing: None,
            remaining: self.controls.remaining,
            hover: self.seek_hover,
            preview: self.previews.as_ref().map(SeekPreviews::shown),
            bar_width: self.bar_width(),
            seek_bounds: self.seek_bounds.clone(),
            volume: self.config.audio.volume,
            muted: self.config.audio.muted,
            volume_dragging: self.volume_drag,
            volume_bounds: self.volume_bounds.clone(),
            subtitles_on: self.external_active || self.nav.pg_enabled,
            secondary_on: self.secondary.is_some(),
            playback_on: !media_menu::is_normal_speed(self.speed)
                || self.reverse
                || self.sleep.is_some(),
            media_menu: self
                .media_menu
                .map(|(anchor, tab)| (anchor, self.media_menu_model(tab))),
            queued: self.queue_len(),
            queue: self.queue_model(),
            compact: self.compact_controls,
        };
        Some(controls::controller(model, visibility, cx))
    }
}
