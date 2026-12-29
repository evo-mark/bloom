//! Playing songs: opening them, waveforms, the song ticker, scrobbling, play counts and the song controller.

use super::*;

impl PlayerView {
    /// With `paused_at`, the song opens paused there, as it was left last time.
    pub(super) fn open_song(
        &mut self,
        choice: SongChoice,
        paused_at: Option<Duration>,
        cx: &mut Context<Self>,
    ) {
        if self.source.is_some() {
            return;
        }
        let SongChoice {
            track,
            artist,
            album,
            cover,
            album_key,
            ..
        } = choice;
        self.song_request += 1;
        let request = self.song_request;
        let path = track.path.clone();
        // The drive is needed for playback now, so stop any waveform measuring on it.
        self.cd_song_opening = bloom_media::cd::parse_track_path(&path).map(|(d, _)| d);
        self.sync_cd_waveforms(cx);
        let device = self.config.audio.device.clone();
        let gain = self.gain();
        let normalise = self.config.audio.normalise;
        let opening = cx.background_executor().spawn(async move {
            let paused = paused_at.is_some();
            let mut player = MusicPlayer::open(&path, device.as_deref(), gain, normalise, paused)?;
            if let Some(at) = paused_at.filter(|at| !at.is_zero()) {
                player.seek(at);
            }
            Ok::<_, String>(player)
        });
        cx.spawn(async move |this, cx| {
            let opened = opening.await;
            let _ = this.update(cx, |view, cx| {
                // Another track or a film was requested while this one opened.
                if view.song_request != request {
                    return;
                }
                if view.source.is_some() {
                    view.cd_song_opening = None;
                    view.sync_cd_waveforms(cx);
                    return;
                }
                match opened {
                    Ok(player) => {
                        view.song = Some(Song {
                            player,
                            track,
                            artist,
                            album,
                            album_key,
                            cover,
                            id: request as u32,
                            waveform: None,
                            listening: Listening::default(),
                            in_player: 0,
                            following: None,
                        });
                        // Once the song is playing, the drive counts as busy for as long as it
                        // plays, so clearing this doesn't restart measuring.
                        view.cd_song_opening = None;
                        view.start_song_ticker(cx);
                        view.measure_waveform(cx);
                        view.publish_to_desktop();
                        if paused_at.is_none() {
                            view.notify_song();
                            view.announce_song();
                        }
                        view.queues_changed(cx);
                    }
                    Err(e) => {
                        tracing::warn!(error = %e, file = %track.path.display(), "can't play");
                        view.cd_song_opening = None;
                        view.sync_cd_waveforms(cx);
                        view.show_notice(t!("music.cant_play", title = track.title), cx);
                        // This song came off the queue after one ended and has already finished
                        // too, so move straight on.
                        if view.song.as_ref().is_some_and(|s| s.player.finished()) {
                            view.play_next_song(cx);
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Runs in the background, and only if the waveform is wanted and hasn't been measured yet.
    pub(super) fn measure_waveform(&mut self, cx: &mut Context<Self>) {
        let Some(song) = self.song.as_ref().filter(|s| s.waveform.is_none()) else {
            return;
        };
        if !self.config.audio.waveform {
            return;
        }
        // CD tracks can't be read while they play; use the waveform measured earlier, if there is
        // one.
        if let Some((device, number)) = bloom_media::cd::parse_track_path(&song.track.path) {
            let levels = self
                .audio_cds
                .iter()
                .find(|c| c.device == device)
                .and_then(|c| self.cd_waveforms.get(&c.disc_id))
                .and_then(|w| w.get(&number))
                .cloned();
            if let (Some(levels), Some(song)) = (levels, self.song.as_mut()) {
                song.waveform = Some(levels);
                cx.notify();
            }
            return;
        }
        let (id, path) = (song.id, song.track.path.clone());
        let measuring = cx
            .background_executor()
            .spawn(async move { waveform(&path, WAVEFORM_SLICES) });
        cx.spawn(async move |this, cx| {
            let measured = measuring.await;
            let _ = this.update(cx, |view, cx| match measured {
                // Only store it if the same song is still playing.
                Ok(levels) => {
                    if let Some(song) = view.song.as_mut().filter(|s| s.id == id)
                        && !levels.is_empty()
                    {
                        song.waveform = Some(levels.into());
                        cx.notify();
                    }
                }
                Err(e) => tracing::debug!(error = %e, "no waveform"),
            });
        })
        .detach();
    }

    /// The song that's playing changes straight away.
    pub(in crate::ui) fn set_normalise(&mut self, on: bool, cx: &mut Context<Self>) {
        self.update_config(|c| c.audio.normalise = on, cx);
        if let Some(song) = &mut self.song {
            song.player.set_normalise(on);
        }
    }

    pub(in crate::ui) fn set_show_waveform(&mut self, on: bool, cx: &mut Context<Self>) {
        self.update_config(|c| c.audio.waveform = on, cx);
        self.measure_waveform(cx);
        self.sync_cd_waveforms(cx);
    }

    pub(in crate::ui) fn stop_song(&mut self, cx: &mut Context<Self>) {
        self.song_request += 1;
        // Cancel any song that's still opening, too.
        self.cd_song_opening = None;
        self.song_queue.clear();
        if self.play_prompt.as_ref().is_some_and(PlayChoice::is_song) {
            self.play_prompt = None;
        }
        if self.source.is_none() {
            self.queue_open = false;
        }
        if self.song.take().is_some() {
            self._song_ticker = None;
            self.seek_hover = None;
            self.publish_to_desktop();
            cx.notify();
        }
        self.queues_changed(cx);
    }

    /// Only acts with "Pause for other players" on and Bloom in the mini-player or the tray. With
    /// the window open the user is looking at Bloom, so leave the music alone.
    pub(super) fn other_player_started(&mut self, cx: &mut Context<Self>) {
        const FADE: Duration = Duration::from_millis(400);
        const STEPS: u32 = 20;
        if !self.config.audio.pause_for_other_players
            || !(self.pip.is_some() || self.in_tray)
            || self.fade.is_some()
            || !self.song.as_ref().is_some_and(|s| !s.player.paused())
        {
            return;
        }
        tracing::info!("another program started playing: pausing the music");
        self.fade = Some(cx.spawn(async move |this, cx| {
            for step in (0..STEPS).rev() {
                cx.background_executor().timer(FADE / STEPS).await;
                let fading = this
                    .update(cx, |view, _| {
                        let gain = view.gain();
                        match &view.song {
                            // Someone paused or stopped it while we were fading, so leave it.
                            Some(song) if !song.player.paused() => {
                                song.player.set_volume(gain * step as f32 / STEPS as f32);
                                true
                            }
                            _ => false,
                        }
                    })
                    .unwrap_or(false);
                if !fading {
                    break;
                }
            }
            let _ = this.update(cx, |view, cx| {
                if let Some(song) = &mut view.song
                    && !song.player.paused()
                {
                    song.player.set_paused(true);
                }
                view.publish_to_desktop();
                cx.notify();
            });
            // Restore the volume for when it's played again. Wait a moment first so the pause has
            // reached the speakers.
            cx.background_executor()
                .timer(Duration::from_millis(100))
                .await;
            let _ = this.update(cx, |view, _| {
                view.fade = None;
                if let Some(song) = &view.song {
                    song.player.set_volume(view.gain());
                }
            });
        }));
    }

    pub(super) fn toggle_song_pause(&mut self, cx: &mut Context<Self>) {
        if let Some(song) = &mut self.song {
            let paused = !song.player.paused();
            song.player.set_paused(paused);
            self.publish_to_desktop();
            cx.notify();
        }
    }

    pub(super) fn seek_song(&mut self, to: Duration, cx: &mut Context<Self>) {
        if let Some(song) = &mut self.song {
            song.player.seek(to);
            self.publish_to_desktop();
            cx.notify();
        }
    }

    /// Tells the player which song comes next (the front of the queue), so it can be prepared and
    /// played without a gap.
    pub(super) fn sync_next_song(&mut self) {
        let next = self.song_queue.front().cloned();
        let Some(song) = &mut self.song else {
            return;
        };
        let id = song
            .player
            .set_next(next.as_ref().map(|c| c.track.path.as_path()));
        song.following = id.zip(next);
    }

    /// The player has moved on to the next song by itself. Show that one and take it off the queue.
    pub(super) fn song_followed_on(&mut self, cx: &mut Context<Self>) {
        let Some(song) = &mut self.song else {
            return;
        };
        let audible = song.player.song();
        if audible == song.in_player {
            return;
        }
        let Some((id, choice)) = song.following.take().filter(|(id, _)| *id == audible) else {
            return;
        };
        song.in_player = id;
        song.id = song.id.wrapping_add(1);
        song.track = choice.track;
        song.artist = choice.artist;
        song.album = choice.album;
        song.album_key = choice.album_key;
        song.cover = choice.cover;
        song.waveform = None;
        song.listening = Listening::default();
        let path = song.track.path.clone();
        if let Some(i) = self.song_queue.iter().position(|c| c.track.path == path) {
            self.song_queue.remove(i);
        }
        tracing::debug!(file = %path.display(), "playing on into the next song");
        self.measure_waveform(cx);
        self.publish_to_desktop();
        self.notify_song();
        self.announce_song();
        self.queues_changed(cx);
        cx.notify();
    }

    pub(super) fn start_song_ticker(&mut self, cx: &mut Context<Self>) {
        if self._song_ticker.is_some() {
            return;
        }
        self._song_ticker = Some(cx.spawn(async move |this, cx| {
            let mut tick = SONG_TICK;
            loop {
                cx.background_executor().timer(tick).await;
                let carry_on = this.update(cx, |view, cx| {
                    if view.song.is_none() {
                        view._song_ticker = None;
                        return false;
                    }
                    view.song_followed_on(cx);
                    view.sync_next_song();
                    let Some(song) = &mut view.song else {
                        return false;
                    };
                    let heard = song
                        .listening
                        .at(song.player.position(), song.player.duration());
                    if heard {
                        view.scrobble_play();
                        view.count_play(cx);
                    }
                    let Some(song) = &view.song else {
                        return false;
                    };
                    if song.player.finished() {
                        // Leave the finished song on screen until the next one is ready.
                        view._song_ticker = None;
                        view.play_next_song(cx);
                        return false;
                    }
                    if !song.player.paused()
                        && let Some(bar) = &view.song_bar
                    {
                        // Only redraw the controller, not the page.
                        bar.update(cx, |_, cx| cx.notify());
                    }
                    tick = view.song_tick();
                    true
                });
                if !matches!(carry_on, Ok(true)) {
                    return;
                }
            }
        }));
    }

    /// Fast enough for the playhead to glide (moving at most a quarter of a pixel per redraw), but
    /// never more than once a frame.
    pub(super) fn song_tick(&self) -> Duration {
        let Some(length) = self.song.as_ref().and_then(|s| s.player.duration()) else {
            return SONG_TICK;
        };
        let pixels_per_sec = self.bar_width() / length.as_secs_f32().max(1.0);
        Duration::from_secs_f32(0.25 / pixels_per_sec).clamp(SONG_FRAME, SONG_TICK)
    }

    /// Uses the track's own artist, else the album's. Returns `None` for anything matching "Never
    /// remember items matching", or when the tags don't say enough.
    pub(super) fn scrobble_track(&self) -> Option<scrobble::Track> {
        let song = self.song.as_ref()?;
        if self
            .config
            .privacy
            .excludes(&song.track.path, Some(&song.track.title))
        {
            return None;
        }
        let album_artist = Some(song.artist.clone()).filter(|a| !a.trim().is_empty());
        let artist = song
            .track
            .artist
            .clone()
            .filter(|a| !a.trim().is_empty())
            .or_else(|| album_artist.clone())?;
        let track = scrobble::Track {
            album_artist: album_artist.filter(|a| *a != artist),
            artist,
            title: song.track.title.clone(),
            album: song.album.clone(),
            number: song.track.number,
            duration: song.track.duration_ms / 1000,
            started: scrobble::unix_time(
                song.listening
                    .began()
                    .unwrap_or_else(std::time::SystemTime::now),
            ),
        };
        track.is_complete().then_some(track)
    }

    pub(super) fn announce_song(&self) {
        if let Some(track) = self.scrobble_track() {
            self.scrobbler.now_playing(track);
        }
    }

    pub(super) fn scrobble_play(&self) {
        if let Some(track) = self.scrobble_track() {
            self.scrobbler.played(track);
        }
    }

    /// Called after the settings change.
    pub(super) fn sync_scrobbler(&self) {
        self.scrobbler
            .set_accounts(scrobble::Accounts::from_config(&self.config));
    }

    /// Skipped when "Save recently played items" is off.
    pub(super) fn count_play(&mut self, cx: &mut Context<Self>) {
        let Some(song) = &self.song else {
            return;
        };
        if !self.config.privacy.save_recent {
            return;
        }
        // The track artist can differ from the album artist on a compilation or a "feat." track, so
        // collect everyone.
        let track_artist = self
            .music
            .albums
            .iter()
            .find(|a| Some(&a.key) == song.album_key.as_ref())
            .and_then(|a| a.track_list.iter().find(|t| t.path == song.track.path))
            .and_then(|t| t.artist.clone());
        let credits =
            play_stats::credited(&song.artist, track_artist.as_deref(), &song.track.title);
        self.play_stats
            .record(&song.artist, &song.album, &song.track.title, credits);
        if !self
            .config
            .privacy
            .excludes(&song.track.path, Some(&song.track.title))
        {
            self.recent_songs.record(SavedSong {
                path: song.track.path.clone(),
                title: song.track.title.clone(),
                number: song.track.number,
                disc: song.track.disc,
                duration_ms: song.track.duration_ms,
                artist: song.artist.clone(),
                album: song.album.clone(),
                cover: song.cover.clone(),
                album_key: song.album_key.clone(),
                from_album: false,
            });
            self.save_recent_songs(cx);
        }
        self.save_play_stats(cx);
        cx.notify();
    }

    pub(super) fn save_recent_songs(&self, cx: &mut Context<Self>) {
        if let Some(path) = self.recent_songs_path.clone() {
            let text = toml::to_string_pretty(&self.recent_songs).unwrap_or_default();
            cx.background_executor()
                .spawn(async move {
                    if let Err(e) = crate::config::write_atomic(&path, &text) {
                        tracing::warn!(error = %e, "could not save recent songs");
                    }
                })
                .detach();
        }
    }

    /// Knowing whether it's the main feature depends on the disc having been read, e.g. by "Open
    /// Disc".
    pub(super) fn watched(&self, p: PlaybackPosition) -> Option<Watched> {
        let playlist = self
            .playlist
            .as_ref()
            .filter(|i| i.playlist == p.playlist)?;
        let main = self.drive.as_ref().and_then(|d| {
            let (label, Probe::Ready(summary)) = self.disc_probes.get(&d.device)? else {
                return None;
            };
            (label == &d.label)
                .then(|| summary.main.as_ref().map(|m| m.playlist == p.playlist))
                .flatten()
        });
        Some(Watched {
            length: playlist.duration.as_secs_f64(),
            main,
        })
    }

    pub(super) fn save_play_stats(&self, cx: &mut Context<Self>) {
        if let Some(path) = self.play_stats_path.clone() {
            let text = self.play_stats.to_text();
            cx.background_executor()
                .spawn(async move { play_stats::save_text(&path, &text) })
                .detach();
        }
    }

    /// Docked at the bottom of the window while a song plays.
    pub(super) fn song_controls(
        &mut self,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        let song = self.song.as_ref().filter(|_| self.source.is_none())?;
        let model = ControlsModel {
            blocked: self.disc_blocked(),
            paused: song.player.paused(),
            time: Some(song.player.position()),
            playlist: None,
            duration: song.player.duration(),
            waveform: song.waveform.clone().filter(|_| self.config.audio.waveform),
            now_playing: Some(controls::NowPlaying {
                title: song.track.title.clone().into(),
                artist: song.artist.clone().into(),
                cover: song.cover.clone(),
                in_library: self.song_in_library().is_some(),
            }),
            remaining: self.controls.remaining,
            hover: self.seek_hover,
            preview: None,
            bar_width: self.bar_width(),
            seek_bounds: self.seek_bounds.clone(),
            volume: self.config.audio.volume,
            muted: self.config.audio.muted,
            volume_dragging: self.volume_drag,
            volume_bounds: self.volume_bounds.clone(),
            subtitles_on: false,
            secondary_on: false,
            playback_on: false,
            media_menu: None,
            queued: self.queue_len(),
            queue: self.queue_model(),
            compact: false,
        };
        Some(
            div()
                .relative()
                .flex_none()
                .h(px(controls::HEIGHT))
                .border_t_1()
                .border_color(colors().border)
                .child(controls::controller(model, 1.0, cx)),
        )
    }
}
