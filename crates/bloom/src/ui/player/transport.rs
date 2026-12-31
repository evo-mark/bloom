//! Playback controls: pause, seeking, skipping, volume, speed, reverse play, the sleep timer and desktop media keys.

use super::*;

impl PlayerView {
    pub(in crate::ui) fn toggle_pause(&mut self, cx: &mut Context<Self>) {
        if self.song.is_some() {
            if !self.overlay_open() {
                self.toggle_song_pause(cx);
            }
            return;
        }
        if self.refused(self.pause_uo(), cx) {
            return;
        }
        self.send(Command::SetPaused(!self.paused));
        self.controls_activity(cx);
    }

    /// Discs mask pause and resume as separate operations, so pick the one this press would be.
    pub(super) fn pause_uo(&self) -> Uo {
        if self.paused {
            Uo::PauseOff
        } else {
            Uo::PauseOn
        }
    }

    /// Returns true if the disc forbids `uo` right now, after telling the user. Only shortcuts and
    /// media keys get this far; the on-screen controls are already greyed out.
    pub(super) fn refused(&mut self, uo: Uo, cx: &mut Context<Self>) -> bool {
        if self.song.is_some() || !self.blocked.blocks(uo) {
            return false;
        }
        self.show_notice(t!("playback.not_allowed"), cx);
        true
    }

    /// Nothing is blocked while a song plays, since the mask belongs to the disc.
    pub(super) fn disc_blocked(&self) -> UoMask {
        if self.song.is_some() {
            UoMask::NONE
        } else {
            self.blocked
        }
    }

    /// Called from [`PageView`]'s render.
    pub(super) fn page(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        // End the flings of whichever pages were drawn last frame.
        if cx.default_global::<Scrollers>().end_frame(true) {
            window.request_animation_frame();
        }
        let playing = self.source.is_some();
        let music_showing = self.sidebar_item == SidebarItem::Music && !playing;
        // Skip the artist page if they've since vanished from the library.
        let artist = music_showing
            .then(|| {
                let (key, _) = self.music_nav.artist.as_ref()?;
                self.music.artists.iter().find(|a| &a.key == key).cloned()
            })
            .flatten();
        let mut music_model = (music_showing && artist.is_none()).then(|| music::MusicModel {
            config: self.config.music.clone(),
            snapshot: self.music.clone(),
            order: self.music_order(),
            songs: self.music_songs(),
            playing: self.song_path().map(Path::to_path_buf),
            menu_for: self.song_menu_path().map(Path::to_path_buf),
            selected: self.song_selected.clone(),
            status: self.library_status,
            no_folders: self.config.audio.roots().is_empty(),
            sort_open: self.open_select == Some(music::MUSIC_SORT),
            search: self.music_search.clone().into(),
            search_focus: self.music_search_focus.clone(),
            search_focused: self.music_search_focus.is_focused(window),
            search_field: self.music_search_field.clone(),
            width: f32::from(window.viewport_size().width) - self.rail_space,
        });
        let page = div()
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .map(|d| {
                if playing {
                    d.child(self.video(window, cx))
                } else if let Some(artist) = &artist {
                    d.child(music::artist_page(
                        artist,
                        &self.music,
                        &self.music_nav,
                        self.song_path(),
                        self.song_menu_path(),
                        &self.song_selected,
                        &self.play_stats,
                        cx,
                    ))
                } else if let Some(model) = music_model.take() {
                    d.child(music::view(model, self.music_nav.items_nav(), cx))
                } else if let Some(choice) = &self.choice {
                    d.child(self.disc_chooser(choice, cx).into_any_element())
                } else if self.sidebar_item == SidebarItem::AudioCd
                    && let Some(cd) = self.audio_cds.first()
                {
                    let model = audio_cd_ui::CdModel {
                        cd,
                        playing: self.song_path(),
                        import: self.cd_import.as_ref().filter(|i| i.device == cd.device),
                        selected: &self.cd_selected,
                    };
                    d.child(audio_cd_ui::page(model, cx))
                } else if self.sidebar_item == SidebarItem::Recent {
                    d.child(recent::page(self.recent_model(), cx))
                } else if self.sidebar_item == SidebarItem::Playlists {
                    let model = playlist_ui::PageModel {
                        tab: self.playlists_tab,
                        lists: &self.playlists,
                        open: self.playlist_open,
                        playing: self.song_path().or(self.source.as_deref()),
                        menu_for: self.playlist_item_menu.as_ref().map(|m| m.index),
                        confirm_delete: self.playlist_confirm_delete,
                        frames: &self.played_frames,
                    };
                    d.child(playlist_ui::page(model, cx))
                } else if self.sidebar_item == SidebarItem::Videos {
                    d.child(videos::page(self.videos_model(window), cx))
                } else {
                    d.child(home::page(self.home_model(window), cx))
                }
            })
            .into_any_element();
        self.check_presence(cx);
        page
    }

    pub(super) fn song_path(&self) -> Option<&Path> {
        self.song.as_ref().map(|s| s.track.path.as_path())
    }

    pub(super) fn skip_by(&mut self, length: SkipLength, forward: bool, cx: &mut Context<Self>) {
        let secs = i64::from(length.secs(&self.config.controls));
        self.skip(if forward { secs } else { -secs }, cx);
    }

    /// Negative `secs` goes back.
    pub(in crate::ui) fn skip(&mut self, secs: i64, cx: &mut Context<Self>) {
        if let Some(song) = &self.song {
            let now = song.player.position();
            let step = Duration::from_secs(secs.unsigned_abs());
            let to = if secs < 0 {
                now.saturating_sub(step)
            } else {
                now + step
            };
            self.seek_song(to, cx);
            return;
        }
        self.controls_activity(cx);
        let Some(info) = &self.playlist else { return };
        let Some(now) = self
            .position
            .filter(|p| p.playlist == info.playlist)
            .map(|p| p.time)
        else {
            return;
        };
        let step = Duration::from_secs(secs.unsigned_abs());
        let target = if secs < 0 {
            now.saturating_sub(step)
        } else {
            now + step
        };
        self.seek_to(target, cx);
    }

    /// As of the engine's last position report.
    pub(super) fn title_time(&self) -> Option<Duration> {
        let info = self.playlist.as_ref()?;
        self.position
            .filter(|p| p.playlist == info.playlist)
            .map(|p| p.time)
    }

    pub(super) fn seek_to(&mut self, target: Duration, cx: &mut Context<Self>) {
        if self.refused(Uo::TimeSearch, cx) {
            return;
        }
        let Some(info) = &self.playlist else { return };
        // Seeking right to the end would finish the title, so stop a second short.
        let target = target.min(info.duration.saturating_sub(Duration::from_secs(1)));
        self.send(Command::Seek(target));
        // Move the bar straight away so repeated clicks accumulate. The engine's next position
        // report confirms it.
        if let Some(p) = &mut self.position {
            p.time = target;
        }
        self.publish_to_desktop();
    }

    /// Media keys and the panel's media controls end up here.
    pub(super) fn media_command(&mut self, command: MediaCommand, cx: &mut Context<Self>) {
        let playing = self.engine.is_some() || self.song.is_some();
        match command {
            MediaCommand::Play if playing && self.paused => self.toggle_pause_any(cx),
            MediaCommand::Pause if playing && !self.paused => self.toggle_pause_any(cx),
            MediaCommand::PlayPause if playing => self.toggle_pause_any(cx),
            MediaCommand::Stop if playing => self.stop_by_user(cx),
            MediaCommand::Next if playing => self.next_chapter(cx),
            MediaCommand::Previous if playing => self.previous_chapter(cx),
            MediaCommand::SeekBy(micros) => {
                let song_time = self.song.as_ref().map(|s| s.player.position());
                if let Some(now) = self.title_time().or(song_time) {
                    let step = Duration::from_micros(micros.unsigned_abs());
                    self.seek_to(
                        if micros < 0 {
                            now.saturating_sub(step)
                        } else {
                            now + step
                        },
                        cx,
                    );
                }
            }
            MediaCommand::SeekTo(target) => {
                if self.song.is_some() {
                    self.seek_song(target, cx);
                } else {
                    self.seek_to(target, cx);
                }
            }
            MediaCommand::SetVolume(v) => {
                self.config.audio.volume = v as f32;
                self.config.audio.muted = false;
                self.apply_volume(cx);
                self.save_settings();
            }
            MediaCommand::Raise => self.show_window(cx),
            MediaCommand::Launch(launch) => {
                self.show_window(cx);
                if launch.open_disc {
                    self.open_disc_picker(cx);
                } else if let Some(source) = launch.source {
                    let start = match launch.title {
                        None => StartMode::FirstPlay,
                        Some(0) => StartMode::TopMenu,
                        Some(t) => StartMode::Title(t),
                    };
                    self.open(source, start, cx);
                }
            }
            MediaCommand::Quit => cx.quit(),
            _ => {}
        }
    }

    /// Also keeps the screen awake while a film is actually playing (not paused, not in a disc
    /// menu). Only changes are sent.
    pub(super) fn publish_to_desktop(&mut self) {
        self.update_tray();
        if self.source.is_none()
            && let Some(song) = &self.song
        {
            let audio = &self.config.audio;
            let state = MediaState {
                status: if song.player.paused() {
                    desktop::Status::Paused
                } else {
                    desktop::Status::Playing
                },
                title: Some(format!("{} – {}", song.track.title, song.artist)),
                length: song.player.duration(),
                position: song.player.position(),
                track: song.id,
                volume: if audio.muted {
                    0.0
                } else {
                    f64::from(audio.volume)
                },
                can_seek: song.player.duration().is_some(),
            };
            self.desktop.keep_awake(false);
            self.desktop.update(state);
            return;
        }
        let playing = self.source.is_some() && self.engine.is_some();
        let film = playing && !self.in_menu();
        let status = match (playing, self.paused) {
            (false, _) => desktop::Status::Stopped,
            (true, true) => desktop::Status::Paused,
            (true, false) => desktop::Status::Playing,
        };
        let audio = &self.config.audio;
        let state = MediaState {
            status,
            title: playing.then(|| self.now_playing_title()),
            length: self.playlist.as_ref().filter(|_| film).map(|p| p.duration),
            position: self.title_time().unwrap_or_default(),
            track: self.position.map_or(0, |p| p.playlist),
            volume: if audio.muted {
                0.0
            } else {
                f64::from(audio.volume)
            },
            can_seek: film && self.playlist.is_some(),
        };
        self.desktop
            .keep_awake(film && status == desktop::Status::Playing);
        self.desktop.update(state);
    }

    pub(in crate::ui) fn previous_chapter(&mut self, cx: &mut Context<Self>) {
        if let Some(song) = &mut self.song {
            // Nothing earlier is queued, so go back to this song's start. Resetting `listening`
            // lets the replay count as a new play.
            song.listening = Listening::default();
            self.seek_song(Duration::ZERO, cx);
            return;
        }
        if self.refused(Uo::SkipToPrevPoint, cx) {
            return;
        }
        if self.has_added_chapters() {
            // Like the engine: back to the start of this chapter if it's been playing a while,
            // otherwise to the previous one.
            let now = self.title_time().unwrap_or_default();
            let chapters = self
                .playlist
                .as_ref()
                .map(|p| p.chapters.clone())
                .unwrap_or_default();
            let mut before = chapters.iter().copied().filter(|&c| c <= now).rev();
            let target = match before.next() {
                Some(c) if now.saturating_sub(c) > RESTART_CHAPTER_AFTER => c,
                Some(_) => before.next().unwrap_or(Duration::ZERO),
                None => Duration::ZERO,
            };
            self.seek_to(target, cx);
        } else {
            self.send(Command::PreviousChapter);
        }
        self.controls_activity(cx);
    }

    /// `delta` is on the slider's 0..=1 scale.
    pub(in crate::ui) fn nudge_volume(&mut self, delta: f32, cx: &mut Context<Self>) {
        let audio = &mut self.config.audio;
        audio.volume = (audio.volume + delta).clamp(0.0, 1.0);
        if delta > 0.0 {
            audio.muted = false;
        }
        self.apply_volume(cx);
        self.save_settings();
    }

    pub(super) fn apply_volume(&mut self, cx: &mut Context<Self>) {
        if let Some(song) = &self.song {
            song.player.set_volume(self.gain());
        }
        self.send(Command::SetVolume(self.gain()));
        self.publish_to_desktop();
        self.controls_activity(cx);
        cx.notify();
    }

    pub(in crate::ui) fn toggle_mute(&mut self, cx: &mut Context<Self>) {
        let audio = &mut self.config.audio;
        if audio.muted || audio.volume <= 0.0 {
            audio.muted = false;
            if audio.volume <= 0.0 {
                audio.volume = 0.5; // unmuting a zeroed slider: somewhere audible
            }
        } else {
            audio.muted = true;
        }
        self.apply_volume(cx);
        self.save_settings();
    }

    pub(in crate::ui) fn begin_volume_drag(
        &mut self,
        pos: gpui::Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        self.volume_drag = true;
        self.drag_volume(pos, cx);
    }

    pub(super) fn drag_volume(&mut self, pos: gpui::Point<Pixels>, cx: &mut Context<Self>) {
        let Some(b) = self.volume_bounds.get() else {
            return;
        };
        let width = f32::from(b.size.width).max(1.0);
        let v = (f32::from(pos.x - b.origin.x) / width).clamp(0.0, 1.0);
        self.config.audio.volume = v;
        self.config.audio.muted = false;
        self.apply_volume(cx);
    }

    /// The volume is only saved here, once, rather than on every drag step.
    pub(super) fn end_volume_drag(&mut self, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.volume_drag) {
            self.save_settings();
            cx.notify(); // hide the % bubble
        }
    }

    pub(in crate::ui) fn set_speed(&mut self, speed: f32, cx: &mut Context<Self>) {
        let speed = snap_speed(speed);
        if speed != self.speed {
            // Snapshot the clock at the old speed; time at the new speed counts from here.
            self.clock = self.playback_time().map(|t| (t, Instant::now()));
            self.speed = speed;
            self.send_engine(Command::SetSpeed(speed));
        }
        self.controls_activity(cx);
        cx.notify();
    }

    pub(in crate::ui) fn begin_speed_drag(
        &mut self,
        pos: gpui::Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        self.speed_drag = true;
        self.drag_speed(pos, cx);
    }

    pub(super) fn drag_speed(&mut self, pos: gpui::Point<Pixels>, cx: &mut Context<Self>) {
        let Some(b) = self.speed_bounds.get() else {
            return;
        };
        let width = f32::from(b.size.width).max(1.0);
        let fraction = (f32::from(pos.x - b.origin.x) / width).clamp(0.0, 1.0);
        self.set_speed(media_menu::speed_at(fraction), cx);
    }

    pub(super) fn end_speed_drag(&mut self, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.speed_drag) {
            cx.notify();
        }
    }

    /// Only files can play backwards. A disc has to be read forwards, through its menus.
    pub(super) fn can_reverse(&self) -> bool {
        self.song.is_none() && self.playing_file() && self.engine.is_some()
    }

    pub(in crate::ui) fn set_reverse(&mut self, on: bool, cx: &mut Context<Self>) {
        if on == self.reverse || (on && !self.can_reverse()) {
            return;
        }
        self.clock = self.playback_time().map(|t| (t, Instant::now()));
        self.reverse = on;
        self.send_engine(Command::SetReverse(on));
        self.controls_activity(cx);
        cx.notify();
    }

    /// Stops paused at the start, ready to play forwards.
    pub(super) fn watch_for_reverse_start(&mut self, p: PlaybackPosition) {
        if self.reverse && p.time < REVERSE_START {
            tracing::info!("played back to the start");
            self.reverse = false;
            self.send_engine(Command::SetReverse(false));
            self.send_engine(Command::SetPaused(true));
        }
    }

    /// `None` turns the timer off. The sound fades out before playback stops.
    pub(in crate::ui) fn set_sleep_timer(&mut self, minutes: Option<u32>, cx: &mut Context<Self>) {
        self.sleep_generation += 1;
        self.sleep = minutes.map(|minutes| SleepTimer {
            minutes,
            ends: Instant::now() + Duration::from_secs(u64::from(minutes) * 60),
        });
        if self.sleep_fade < 1.0 {
            self.sleep_fade = 1.0;
            self.restore_volume();
        }
        if self.sleep.is_some() {
            let generation = self.sleep_generation;
            cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor().timer(SLEEP_TICK).await;
                    let going = this
                        .update(cx, |view, cx| view.sleep_tick(generation, cx))
                        .unwrap_or(false);
                    if !going {
                        break;
                    }
                }
            })
            .detach();
        }
        cx.notify();
    }

    /// Returns false once this timer has finished or been replaced.
    pub(super) fn sleep_tick(&mut self, generation: u64, cx: &mut Context<Self>) -> bool {
        if generation != self.sleep_generation {
            return false;
        }
        let Some(timer) = self.sleep else {
            return false;
        };
        let left = timer.ends.saturating_duration_since(Instant::now());
        if left.is_zero() {
            tracing::info!(minutes = timer.minutes, "sleep timer: stopping");
            self.sleep = None;
            self.sleep_generation += 1;
            if self.source.is_some() || self.song.is_some() {
                self.stop_by_user(cx);
            }
            // Put the volume back for whatever plays next.
            self.sleep_fade = 1.0;
            self.restore_volume();
            cx.notify();
            return false;
        }
        let fade = (left.as_secs_f32() / SLEEP_FADE.as_secs_f32()).min(1.0);
        if (fade - self.sleep_fade).abs() > f32::EPSILON {
            self.sleep_fade = fade;
            self.restore_volume();
        }
        // Keep the Playback tab's countdown moving.
        if self
            .media_menu
            .is_some_and(|(_, tab)| tab == MediaTab::Playback)
        {
            cx.notify();
        }
        true
    }

    /// Applies [`Self::gain`] to the output directly. The volume setting itself isn't changed, so
    /// nothing is saved or shown.
    pub(super) fn restore_volume(&self) {
        if let Some(song) = &self.song {
            song.player.set_volume(self.gain());
        }
        self.send_engine(Command::SetVolume(self.gain()));
    }

    pub(super) fn playback_view(&self) -> PlaybackView {
        PlaybackView {
            reverse: self.reverse,
            can_reverse: self.can_reverse(),
            speed: self.speed,
            speed_dragging: self.speed_drag,
            speed_bounds: self.speed_bounds.clone(),
            sleep: self.sleep.map(|s| s.minutes),
            sleep_left: self
                .sleep
                .map(|s| s.ends.saturating_duration_since(Instant::now())),
            sleep_open: self.open_select == Some(media_menu::SLEEP_SELECT),
        }
    }

    /// Interpolated between engine position updates.
    pub(super) fn playback_time(&self) -> Option<Duration> {
        let (t, at) = self.clock?;
        if self.paused {
            return Some(t);
        }
        let passed = at.elapsed().mul_f32(self.speed);
        Some(if self.reverse {
            t.saturating_sub(passed)
        } else {
            t + passed
        })
    }

    pub(in crate::ui) fn is_paused(&self) -> bool {
        self.paused
    }

    /// Used by the mini-player, which popovers in the main window shouldn't block.
    pub(in crate::ui) fn toggle_pause_any(&mut self, cx: &mut Context<Self>) {
        if self.song.is_some() {
            self.toggle_song_pause(cx);
            return;
        }
        if self.refused(self.pause_uo(), cx) {
            return;
        }
        self.send_engine(Command::SetPaused(!self.paused));
        cx.notify();
    }
}
