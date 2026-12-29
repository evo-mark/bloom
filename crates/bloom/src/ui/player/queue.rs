//! The play queue: its panel, reordering, and saving and restoring queues between sessions.

use super::*;

impl PlayerView {
    pub(in crate::ui) fn toggle_queue(&mut self, cx: &mut Context<Self>) {
        self.queue_open = !self.queue_open;
        if self.queue_open {
            self.media_menu = None;
            // Reopening starts back at the top.
            self.queue_scroll = QueueScroll::default();
        }
        self.controls.pinned = self.queue_open;
        self.controls_activity(cx);
        cx.notify();
    }

    pub(in crate::ui) fn close_queue(&mut self, cx: &mut Context<Self>) {
        self.queue_open = false;
        self.controls.pinned = false;
        self.controls_activity(cx);
        cx.notify();
    }

    pub(super) fn queue_model(&self) -> Option<QueueModel> {
        let kind = self.queue_kind().filter(|_| self.queue_open)?;
        let (now, count) = match kind {
            QueueKind::Music => {
                let now = self.song.as_ref().map(|s| QueueEntry {
                    title: s.track.title.clone().into(),
                    detail: Some(s.artist.clone().into()),
                    cover: s.cover.clone(),
                });
                (now, self.song_queue.len())
            }
            QueueKind::Videos => {
                let now = Some(QueueEntry {
                    title: self.now_playing_title().into(),
                    detail: None,
                    cover: None,
                });
                (now, self.video_queue.len())
            }
        };
        // Songs with an unknown length add nothing to the total.
        let length_ms = (kind == QueueKind::Music)
            .then(|| self.song_queue.iter().map(|s| s.track.duration_ms).sum());
        Some(QueueModel {
            kind,
            now,
            count,
            length_ms,
            scroll: self.queue_scroll.handle.clone(),
            bar: self.queue_scroll.bar.clone(),
        })
    }

    /// Only the rows on screen are built, since a queue can hold a whole library.
    pub(in crate::ui) fn queue_entries(&self, range: std::ops::Range<usize>) -> Vec<QueueEntry> {
        match self.queue_kind() {
            Some(QueueKind::Music) => self
                .song_queue
                .range(range.start.min(self.song_queue.len())..range.end.min(self.song_queue.len()))
                .map(|s| QueueEntry {
                    title: s.track.title.clone().into(),
                    detail: Some(s.artist.clone().into()),
                    cover: s.cover.clone(),
                })
                .collect(),
            Some(QueueKind::Videos) => self
                .video_queue
                .range(
                    range.start.min(self.video_queue.len())..range.end.min(self.video_queue.len()),
                )
                .map(|v| QueueEntry {
                    title: v.title.clone().into(),
                    detail: None,
                    cover: None,
                })
                .collect(),
            None => Vec::new(),
        }
    }

    /// The rest of the queue stays as it is.
    pub(in crate::ui) fn play_from_queue(&mut self, i: usize, cx: &mut Context<Self>) {
        match self.queue_kind() {
            Some(QueueKind::Music) => {
                if let Some(song) = self.song_queue.remove(i) {
                    self.close_queue(cx);
                    // It came from the queue, so don't queue its album again.
                    self.play_track(song, cx);
                }
            }
            Some(QueueKind::Videos) => {
                if let Some(video) = self.video_queue.remove(i) {
                    self.close_queue(cx);
                    self.open(video.path, video.start, cx);
                    self.queues_changed(cx);
                }
            }
            None => {}
        }
    }

    /// `by` is -1 for up, 1 for down.
    pub(in crate::ui) fn move_in_queue(&mut self, i: usize, by: isize, cx: &mut Context<Self>) {
        fn shift<T>(queue: &mut std::collections::VecDeque<T>, i: usize, by: isize) {
            let j = i.checked_add_signed(by).filter(|&j| j < queue.len());
            if let Some(j) = j.filter(|_| i < queue.len()) {
                queue.swap(i, j);
            }
        }
        match self.queue_kind() {
            Some(QueueKind::Music) => shift(&mut self.song_queue, i, by),
            Some(QueueKind::Videos) => shift(&mut self.video_queue, i, by),
            None => {}
        }
        self.queues_changed(cx);
        cx.notify();
    }

    pub(in crate::ui) fn remove_from_queue(&mut self, i: usize, cx: &mut Context<Self>) {
        match self.queue_kind() {
            Some(QueueKind::Music) => {
                self.song_queue.remove(i);
            }
            Some(QueueKind::Videos) => {
                self.video_queue.remove(i);
            }
            None => {}
        }
        self.queues_changed(cx);
        cx.notify();
    }

    pub(in crate::ui) fn shuffle_queue(&mut self, cx: &mut Context<Self>) {
        fastrand::shuffle(self.song_queue.make_contiguous());
        // Once shuffled, these songs are no longer "the rest of the album".
        for song in &mut self.song_queue {
            song.from_album = false;
        }
        self.queues_changed(cx);
        cx.notify();
    }

    pub(in crate::ui) fn clear_queue(&mut self, cx: &mut Context<Self>) {
        match self.queue_kind() {
            Some(QueueKind::Music) => self.song_queue.clear(),
            Some(QueueKind::Videos) => self.video_queue.clear(),
            None => {}
        }
        self.queues_changed(cx);
        cx.notify();
    }

    /// Opens off the UI thread; the current song keeps playing until this one is ready.
    pub(super) fn play_track(&mut self, choice: SongChoice, cx: &mut Context<Self>) {
        self.open_song(choice, None, cx);
    }

    /// Queues persist between runs only with "Restart playback" on and "Save recently played items"
    /// (Settings → Privacy) on.
    pub(super) fn keeps_queues(&self) -> bool {
        self.config.privacy.save_recent
            && self.config.general.restart_playback != RestartPlayback::Never
    }

    pub(super) fn saved_queues(&self) -> SavedQueues {
        if !self.keeps_queues() {
            return SavedQueues::default();
        }
        let song = self.song.as_ref().filter(|_| self.source.is_none());
        let privacy = &self.config.privacy;
        SavedQueues {
            song: song.map(|s| {
                SongChoice {
                    track: s.track.clone(),
                    artist: s.artist.clone(),
                    album: s.album.clone(),
                    cover: s.cover.clone(),
                    album_key: s.album_key.clone(),
                    from_album: false,
                }
                .to_saved()
            }),
            position: song
                .filter(|_| privacy.remember_position)
                .map_or(0., |s| s.player.position().as_secs_f64()),
            songs: self.song_queue.iter().map(SongChoice::to_saved).collect(),
            videos: self
                .video_queue
                .iter()
                .filter(|v| !privacy.excludes(&v.path, None))
                .map(VideoChoice::to_saved)
                .collect(),
        }
    }

    /// Written off the UI thread.
    pub(super) fn queues_changed(&mut self, cx: &mut Context<Self>) {
        // What's playing has changed, so the CD drive may have become free or be needed.
        self.sync_cd_waveforms(cx);
        let Some(path) = self.queues_path.clone() else {
            return;
        };
        let mut saved = self.saved_queues();
        // The position changes constantly, so it alone doesn't trigger a write; it's saved with
        // other changes and on quit.
        let position = std::mem::take(&mut saved.position);
        let unchanged = saved.to_text();
        if unchanged == self.queues_saved {
            return;
        }
        self.queues_saved = unchanged;
        saved.position = position;
        let text = if saved.is_empty() {
            String::new()
        } else {
            saved.to_text()
        };
        cx.background_executor()
            .spawn(async move { queues::save_text(&path, &text) })
            .detach();
    }

    /// Includes the song's current position.
    pub(super) fn save_queues_now(&mut self) {
        if let Some(path) = &self.queues_path {
            let saved = self.saved_queues();
            let text = if saved.is_empty() {
                String::new()
            } else {
                saved.to_text()
            };
            queues::save_text(path, &text);
        }
    }

    /// A song comes back paused where it was, unless a film (`film`) is starting, in which case the
    /// song goes to the front of the queue. The film queue only comes back along with last time's
    /// film (`restored_film`).
    pub(in crate::ui) fn restore_queues(
        &mut self,
        film: bool,
        restored_film: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(path) = &self.queues_path else {
            return;
        };
        if !self.keeps_queues() {
            return;
        }
        let saved = SavedQueues::load(path).without_missing();
        let privacy = &self.config.privacy;
        if restored_film {
            self.video_queue = saved
                .videos
                .into_iter()
                .filter(|v| !privacy.excludes(&v.path, None))
                .map(VideoChoice::from_saved)
                .collect();
        }
        self.song_queue = saved
            .songs
            .into_iter()
            .map(SongChoice::from_saved)
            .collect();
        if let Some(song) = saved.song.map(SongChoice::from_saved) {
            if film {
                self.song_queue.push_front(song);
            } else {
                let at = Duration::try_from_secs_f64(saved.position).unwrap_or_default();
                self.open_song(song, Some(at), cx);
            }
        }
        tracing::info!(
            songs = self.song_queue.len(),
            videos = self.video_queue.len(),
            "queues from last time"
        );
    }
}
