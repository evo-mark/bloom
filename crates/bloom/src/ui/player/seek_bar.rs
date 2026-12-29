//! The seek bar and its previews, screenshots, and notices.

use super::*;

impl PlayerView {
    /// As of the last layout.
    pub(super) fn bar_width(&self) -> f32 {
        self.seek_bounds
            .get()
            .map_or(1.0, |b| f32::from(b.size.width).max(1.0))
    }

    /// Maps a window position to 0..=1 along the bar.
    pub(super) fn bar_fraction(&self, pos: gpui::Point<Pixels>) -> f32 {
        let left = self
            .seek_bounds
            .get()
            .map_or(0.0, |b| f32::from(b.origin.x));
        ((f32::from(pos.x) - left) / self.bar_width()).clamp(0.0, 1.0)
    }

    pub(in crate::ui) fn hover_seek_bar(
        &mut self,
        pos: gpui::Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        let fraction = self.bar_fraction(pos);
        self.seek_hover = Some(fraction);
        if let (Some(previews), Some(info)) = (self.previews.as_mut(), self.playlist.as_ref()) {
            previews.hover(info.duration.mul_f32(fraction));
        }
        cx.notify();
    }

    pub(in crate::ui) fn clear_seek_hover(&mut self, cx: &mut Context<Self>) {
        if let Some(p) = self.previews.as_mut() {
            p.unhover();
        }
        if self.seek_hover.take().is_some() {
            cx.notify();
        }
    }

    /// Keeps the existing worker if it's the same playlist.
    pub(super) fn start_previews(&mut self, info: &PlaylistInfo, cx: &mut Context<Self>) {
        if self
            .previews
            .as_ref()
            .is_some_and(|p| p.playlist() == info.playlist)
        {
            return;
        }
        self.stop_previews(cx);
        let Some(source) = self.source.clone() else {
            return;
        };
        let (tx, rx) = async_channel::unbounded();
        let on_result = move |time, frame| {
            let _ = tx.try_send((time, frame));
        };
        let worker = if self.playing_file() {
            Thumbnailer::start_file(&source, info.playlist, on_result)
        } else {
            Thumbnailer::start(
                &source,
                keys::active(self.config.keydb.as_deref()),
                info.playlist,
                on_result,
            )
        };
        let Some(worker) = worker else {
            return;
        };
        let results = cx.spawn(async move |this, cx| {
            while let Ok((time, frame)) = rx.recv().await {
                let image = frame.and_then(|f| {
                    RgbaImage::from_raw(f.width, f.height, f.bgra)
                        .map(|b| Arc::new(RenderImage::new(vec![Frame::new(b)])))
                });
                let alive = this.update(cx, |view, cx| {
                    let Some(previews) = view.previews.as_mut() else {
                        return;
                    };
                    if let Some(old) = previews.insert(time, image) {
                        cx.drop_image(old, None);
                    }
                    cx.notify();
                });
                if alive.is_err() {
                    return;
                }
            }
        });
        self.previews = Some(SeekPreviews::new(worker, info.duration, results));
    }

    pub(in crate::ui) fn can_screenshot(&self) -> bool {
        self.source.is_some() && self.on_screen.is_some()
    }

    /// Saves just the video frame, without subtitles or menus, as a PNG.
    pub(in crate::ui) fn take_screenshot(&mut self, cx: &mut Context<Self>) {
        let Some((image, pts)) = self.on_screen.clone().filter(|_| self.source.is_some()) else {
            return;
        };
        let control = self.video_control.clone();
        let title = self.now_playing_title();
        let at = self
            .position
            .filter(|p| {
                self.playlist
                    .as_ref()
                    .is_some_and(|i| i.playlist == p.playlist)
            })
            .map(|p| p.time);
        let Some(dir) = self.screenshot_dir() else {
            self.show_notice(t!("notice.screenshot_no_folder"), cx);
            return;
        };
        let task = cx.background_executor().spawn(async move {
            // The frame on screen may be scaled down to fit the window, so ask for the full-size
            // one.
            if let Some(full) = control.full_size_frame(pts) {
                return screenshot::save_in(&dir, &full.bgra, full.width, full.height, &title, at);
            }
            let size = image.size(0);
            let bytes = image
                .as_bytes(0)
                .ok_or_else(|| t!("screenshot.err.no_frame").into_owned())?;
            screenshot::save_in(
                &dir,
                bytes,
                size.width.0 as u32,
                size.height.0 as u32,
                &title,
                at,
            )
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |view, cx| {
                let message = match result {
                    Ok(path) => {
                        tracing::info!(path = %path.display(), "screenshot saved");
                        let shown = screenshot::tilde(&path);
                        t!("notice.screenshot_saved", path = shown)
                    }
                    Err(e) => {
                        tracing::warn!(error = %e, "screenshot failed");
                        t!("notice.screenshot_failed", error = e)
                    }
                };
                view.show_notice(message, cx);
            });
        })
        .detach();
    }

    pub(super) fn stop_previews(&mut self, cx: &mut Context<Self>) {
        if let Some(mut previews) = self.previews.take() {
            for image in previews.drain() {
                cx.drop_image(image, None);
            }
        }
    }

    /// `pos` is in window coordinates.
    pub(in crate::ui) fn seek_from_bar(
        &mut self,
        pos: gpui::Point<Pixels>,
        duration: Duration,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let fraction = self.bar_fraction(pos);
        let target = duration.mul_f32(fraction);
        if self.song.is_some() {
            self.seek_song(target, cx);
            return;
        }
        if self.refused(Uo::TimeSearch, cx) {
            return;
        }
        self.send(Command::Seek(target));
        // Move the bar straight away; the engine's next position report confirms it.
        if let Some(p) = &mut self.position {
            p.time = target;
        }
        self.controls_activity(cx);
    }
}
