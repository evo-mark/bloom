//! What happens when something is chosen to play: the play prompt, playing in order, and following on to the next song or video.

use super::*;

impl PlayerView {
    /// If a film is already playing, "When something is playing" decides what happens.
    pub(super) fn choose_video(&mut self, path: PathBuf, start: StartMode, cx: &mut Context<Self>) {
        if self.source.is_none() {
            self.open(path, start, cx);
            return;
        }
        let title = self.video_name(&path);
        let video = VideoChoice {
            path,
            start,
            title,
            from_playlist: false,
        };
        self.choose_while_playing(PlayChoice::Video(video), cx);
    }

    pub(super) fn choose_while_playing(&mut self, choice: PlayChoice, cx: &mut Context<Self>) {
        match self.config.general.while_playing {
            WhilePlaying::Play => self.play_choice(choice, cx),
            WhilePlaying::Queue => self.queue_choice(choice, cx),
            WhilePlaying::Ask => {
                self.play_prompt = Some(choice);
                cx.notify();
            }
            WhilePlaying::Ignore => {}
        }
    }

    pub(super) fn play_choice(&mut self, choice: PlayChoice, cx: &mut Context<Self>) {
        match choice {
            PlayChoice::Song(song) => self.start_song(song, cx),
            PlayChoice::Video(video) => self.open(video.path, video.start, cx),
            PlayChoice::Songs(songs) => self.play_songs_in_order(songs, cx),
            PlayChoice::Videos(videos) => self.play_videos_in_order(videos, cx),
        }
    }

    /// Replaces whatever album or playlist was due to follow. Songs the user queued by hand stay,
    /// after these.
    pub(super) fn play_songs_in_order(&mut self, songs: Vec<SongChoice>, cx: &mut Context<Self>) {
        if self.source.is_some() {
            return;
        }
        let mut songs = songs.into_iter();
        let Some(first) = songs.next() else {
            return;
        };
        let queued = std::mem::take(&mut self.song_queue);
        self.song_queue = songs
            .chain(queued.into_iter().filter(|s| !s.from_album))
            .collect();
        self.play_track(first, cx);
        self.queues_changed(cx);
        cx.notify();
    }

    /// Replaces the playlist that was due to follow.
    pub(super) fn play_videos_in_order(
        &mut self,
        videos: Vec<VideoChoice>,
        cx: &mut Context<Self>,
    ) {
        let mut videos = videos.into_iter();
        let Some(first) = videos.next() else {
            return;
        };
        self.open(first.path, first.start, cx);
        let queued = std::mem::take(&mut self.video_queue);
        self.video_queue = videos
            .chain(queued.into_iter().filter(|v| !v.from_playlist))
            .collect();
        self.queues_changed(cx);
    }

    /// With "Queue entire album" on, the rest of its album is queued after it.
    pub(super) fn start_song(&mut self, choice: SongChoice, cx: &mut Context<Self>) {
        if self.source.is_some() {
            return;
        }
        if self.config.general.queue_album {
            let album = choice
                .album_key
                .as_ref()
                .and_then(|key| self.music.albums.iter().find(|a| &a.key == key));
            if let Some(album) = album {
                let queue = std::mem::take(&mut self.song_queue);
                self.song_queue = album_queue(album, &choice.track.path, queue);
            }
        }
        self.play_track(choice, cx);
    }

    /// Plays straight away if nothing of the same kind is playing any more.
    pub(super) fn queue_choice(&mut self, choice: PlayChoice, cx: &mut Context<Self>) {
        let playing = if choice.is_song() {
            self.song.is_some()
        } else {
            self.source.is_some()
        };
        if !playing {
            self.play_choice(choice, cx);
            return;
        }
        self.show_notice(t!("queue.added", title = choice.title()), cx);
        // A song picked from a playlist is treated like one picked from an album: only that song is
        // queued.
        match choice {
            PlayChoice::Song(song) => self.song_queue.push_back(song),
            PlayChoice::Video(video) => self.video_queue.push_back(video),
            PlayChoice::Songs(songs) => {
                if let Some(mut song) = songs.into_iter().next() {
                    song.from_album = false;
                    self.song_queue.push_back(song);
                }
            }
            PlayChoice::Videos(videos) => {
                if let Some(mut video) = videos.into_iter().next() {
                    video.from_playlist = false;
                    self.video_queue.push_back(video);
                }
            }
        }
        self.queues_changed(cx);
    }

    pub(in crate::ui) fn answer_play_prompt(
        &mut self,
        answer: WhilePlaying,
        cx: &mut Context<Self>,
    ) {
        let Some(choice) = self.play_prompt.take() else {
            return;
        };
        match answer {
            WhilePlaying::Play => self.play_choice(choice, cx),
            WhilePlaying::Queue => self.queue_choice(choice, cx),
            WhilePlaying::Ask | WhilePlaying::Ignore => cx.notify(),
        }
    }

    /// The current song keeps playing until the next is ready. Stops when the queue is empty.
    pub(super) fn play_next_song(&mut self, cx: &mut Context<Self>) {
        match self.song_queue.pop_front() {
            Some(next) => self.play_track(next, cx),
            None => {
                // A prompt about another song is still waiting for an answer; keep it.
                let prompt = self.play_prompt.take();
                self.stop_song(cx);
                self.play_prompt = prompt;
            }
        }
    }

    /// If nothing is queued, the disc carries on to its menu as discs normally do.
    pub(super) fn play_next_video(&mut self, cx: &mut Context<Self>) {
        if let Some(next) = self.video_queue.pop_front() {
            tracing::info!(next = %next.path.display(), "film finished: playing the next queued");
            self.open(next.path, next.start, cx);
            self.queues_changed(cx);
        }
    }

    /// Tries the history's name first, then the label of the disc in that drive, then the folder
    /// name.
    pub(super) fn video_name(&self, path: &Path) -> String {
        self.recent
            .entries()
            .iter()
            .find(|e| e.source == path)
            .and_then(|e| e.name.clone())
            .or_else(|| {
                let (label, _) = self.disc_probes.get(path)?;
                let media = DriveMedia {
                    device: path.to_path_buf(),
                    label: label.clone(),
                };
                label.is_some().then(|| media.display_name())
            })
            .or_else(|| path.file_name().map(|n| n.to_string_lossy().into_owned()))
            .unwrap_or_else(|| path.display().to_string())
    }

    /// Once playback is near the end of a feature-length title, the disc moving on (to its menu or
    /// another title) means the film has finished.
    pub(super) fn watch_for_film_end(&mut self, at: PlaybackPosition) {
        if self
            .playlist
            .as_ref()
            .is_some_and(|p| near_film_end(p.playlist, p.duration, at))
        {
            self.film_ending = Some(at.playlist);
        }
    }

    /// `to` is the new playlist, if known.
    pub(super) fn film_moved_on(&mut self, to: Option<u32>, cx: &mut Context<Self>) {
        if self.film_ending.is_none() || to.is_some() && to == self.film_ending {
            return;
        }
        self.film_ending = None;
        if !self.video_queue.is_empty() {
            // Opening another disc tears down the engine's event handling, so don't do it from
            // inside it.
            cx.spawn(async move |this, cx| {
                let _ = this.update(cx, |view, cx| view.play_next_video(cx));
            })
            .detach();
        }
    }

    /// Songs while music plays, discs and folders while a film does.
    pub(super) fn queue_kind(&self) -> Option<QueueKind> {
        if self.source.is_some() {
            Some(QueueKind::Videos)
        } else if self.song.is_some() {
            Some(QueueKind::Music)
        } else {
            None
        }
    }

    pub(super) fn queue_len(&self) -> usize {
        match self.queue_kind() {
            Some(QueueKind::Music) => self.song_queue.len(),
            Some(QueueKind::Videos) => self.video_queue.len(),
            None => 0,
        }
    }
}
