//! Events from the playback engine.

use super::*;

impl PlayerView {
    pub(super) fn on_engine_event(&mut self, ev: EngineEvent, cx: &mut Context<Self>) {
        self.engine_heard = Instant::now();
        match ev {
            EngineEvent::Opened(mut info) => {
                // DVDs are named from their volume label, so "DARK_CITY" becomes "Dark City".
                if info.dvd && info.disc_name.is_none() {
                    info.disc_name = info.udf_volume_id.as_deref().map(drives::title_case);
                }
                // Something played from the Videos page uses its name there, not the file name.
                if let Some(title) = self.source.as_deref().and_then(|p| self.videos.title_of(p)) {
                    info.disc_name = Some(title);
                }
                let name = info
                    .disc_name
                    .clone()
                    .or_else(|| info.udf_volume_id.clone());
                self.disc = Some(info);
                if let Some(source) = self.source.clone() {
                    self.recent.set_name(&source, name);
                    // The disc's name is only known now, so this is the first chance to check it
                    // against "Never remember".
                    if !self.remembers(&source) {
                        self.forget_history_of(&source);
                    }
                }
            }
            EngineEvent::Navigation(nav) => {
                if matches!(nav, Event::Title(_) | Event::EndOfTitle) {
                    self.film_moved_on(None, cx);
                }
                match nav {
                    Event::Title(t) => {
                        self.nav.title = Some(t);
                        // BD-J menus never report closing, so switching title is our only sign. A
                        // title that opens its own menu reports that after this event.
                        self.nav.menu_active = false;
                    }
                    Event::Chapter(c) => self.nav.chapter = Some(c),
                    Event::MenuActive(on) => self.nav.menu_active = on,
                    Event::PopupAvailable(on) => self.nav.popup_available = on,
                    Event::PgTextStStream(n) => self.nav.pg_stream = n,
                    Event::AudioStream(n) => self.nav.audio_stream = n,
                    Event::PgTextStEnabled(on) => self.nav.pg_enabled = on,
                    Event::Angle(a) => self.nav.angle = Some(a),
                    _ => return, // nothing visible changed
                }
                // Fade the controller out so it doesn't cover the menu's buttons.
                if self.in_menu() {
                    self.controls.start_hiding();
                }
            }
            EngineEvent::Overlay(OverlayUpdate::Frame(image)) => self.set_overlay(image, cx),
            EngineEvent::Overlay(OverlayUpdate::Closed { plane, .. }) => {
                tracing::debug!(?plane, "overlay removed");
                if let Some(old) = self.overlays[plane_index(plane)].take() {
                    cx.drop_image(old.image, None);
                }
            }
            // Once the disc is out every read fails; report the removal rather than the error.
            EngineEvent::Error(_) if self.drive_emptied() => self.disc_removed(cx),
            EngineEvent::Error(message) => self.error = Some(message.into()),
            EngineEvent::CannotDecrypt => self.cannot_decrypt(cx),
            EngineEvent::MissingLibrary(library) => {
                self.error = Some(match library {
                    "libdvdcss" => t!("dvd.needs_libdvdcss").into(),
                    _ => t!("dvd.needs_libdvdnav").into(),
                });
            }
            EngineEvent::Blocked(mask) => self.blocked = mask,
            EngineEvent::RegionWarning => self.region_warning(cx),
            EngineEvent::Titles(titles) => self.disc_titles = Some(titles),
            EngineEvent::Playlist(info) => {
                if self.playlist.as_ref().map(|p| p.playlist) != Some(info.playlist) {
                    self.nav.angle = None;
                }
                self.film_moved_on(Some(info.playlist), cx);
                self.start_previews(&info, cx);
                self.own_chapters = info.chapters.clone();
                self.playlist = Some(info);
                self.merge_user_chapters();
            }
            EngineEvent::SecondaryAudio(result) => match result {
                Ok(Some(name)) => {
                    if let Some(l) = self.loading_secondary.take() {
                        self.secondary = Some(SecondaryAudio {
                            name,
                            path: l.path,
                            gain: l.gain,
                            offset_ms: l.offset_ms,
                        });
                        self.remember_secondary();
                    }
                }
                Ok(None) => self.secondary = None,
                Err(e) => {
                    self.loading_secondary = None;
                    self.error = Some(t!("error.play_audio_file", error = e).into());
                }
            },
            EngineEvent::Streams(streams) => {
                self.streams = streams;
                self.apply_pending_subtitles();
                self.apply_pending_audio();
            }
            EngineEvent::Paused(p) => {
                // Restart the interpolated clock from now, frozen or running.
                self.clock = self.playback_time().map(|t| (t, Instant::now()));
                self.paused = p;
            }
            EngineEvent::Position(p) => {
                self.watch_for_film_end(p);
                self.watch_for_reverse_start(p);
                self.position = Some(p);
                self.clock = Some((p.time, Instant::now()));
                if let Some(source) = self.source.clone()
                    && self.config.privacy.remember_position
                {
                    self.recent.set_position(&source, p);
                    if p.is_resumable()
                        && let Some(watched) = self.watched(p)
                    {
                        self.recent.set_watched(&source, watched);
                    }
                }
                if self.session_saved.elapsed() >= SESSION_SAVE_INTERVAL {
                    self.save_session();
                }
                let intro_changed = self.watch_intro(cx);
                if !intro_changed && self.controls.visibility_at(Instant::now()) <= 0.0 {
                    return; // nothing visible changed
                }
            }
            EngineEvent::Stopped => {
                self.engine = None;
                self._events = None;
                if self.playing_file() && self.error.is_none() {
                    // The file has ended. Move on to the next queued item, or back to where it was
                    // chosen from. Either way the engine's event handling ends, so don't do it from
                    // inside it.
                    cx.spawn(async move |this, cx| {
                        let _ = this.update(cx, |view, cx| {
                            if view.video_queue.is_empty() {
                                view.stop_by_user(cx);
                            } else {
                                view.play_next_video(cx);
                            }
                        });
                    })
                    .detach();
                }
            }
        }
        cx.notify();
    }

    pub(super) fn set_overlay(&mut self, plane: PlaneImage, cx: &mut Context<Self>) {
        if tracing::enabled!(tracing::Level::DEBUG) {
            let visible = plane.pixels.iter().filter(|p| *p >> 24 != 0).count();
            tracing::debug!(plane = ?plane.plane, visible, pts = plane.pts, "overlay shown");
        }
        // libbluray pixels are 0xAARRGGBB words. Written as little-endian bytes that's B, G, R, A,
        // the BGRA layout gpui expects.
        let bytes: Vec<u8> = plane.pixels.iter().flat_map(|p| p.to_le_bytes()).collect();
        let Some(buffer) = RgbaImage::from_raw(plane.width.into(), plane.height.into(), bytes)
        else {
            return;
        };
        let layer = OverlayLayer {
            image: Arc::new(RenderImage::new(vec![Frame::new(buffer)])),
            x: plane.x,
            y: plane.y,
            w: plane.shown_width,
            h: plane.shown_height,
        };
        if let Some(old) = self.overlays[plane_index(plane.plane)].replace(layer) {
            cx.drop_image(old.image, None);
        }
    }
}
