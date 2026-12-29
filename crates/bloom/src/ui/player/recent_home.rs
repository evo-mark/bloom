//! The home page and Recent: session saving, recent videos and songs, and their artwork and frames.

use super::*;

impl PlayerView {
    pub(super) fn save_session(&mut self) {
        if let (Some(path), Some(source)) = (&self.session_path, &self.source) {
            if self.remembers(source) {
                let position = self
                    .position
                    .filter(|_| self.config.privacy.remember_position);
                Session::new(source.clone(), position).save(path);
            } else {
                // "Never remember" covers this too, so don't even keep it as the last thing played.
                Session::clear(path);
            }
        }
        if let Some(path) = &self.recent_path {
            self.recent.save(path);
        }
        self.session_saved = Instant::now();
    }

    pub(super) fn recent_model(&self) -> RecentModel {
        let saving = self.config.privacy.save_recent;
        let (videos, latest_video) = if saving {
            self.recent_videos()
        } else {
            (Vec::new(), None)
        };
        let (songs, latest_song) = if saving {
            self.recent_song_items()
        } else {
            (Vec::new(), None)
        };
        let tabs = if latest_song > latest_video {
            [RecentTab::Audio, RecentTab::Video]
        } else {
            [RecentTab::Video, RecentTab::Audio]
        };
        RecentModel {
            tabs,
            tab: self.recent_tab.unwrap_or(tabs[0]),
            layout: self.config.interface.recent_layout,
            saving,
            videos,
            songs,
            confirm_clear: self.recent_confirm,
        }
    }

    /// Only items that can be played right now: a disc while it's in its drive, a file while it
    /// exists.
    pub(super) fn recent_videos(&self) -> (Vec<VideoItem>, Option<u64>) {
        self.recent_video_items(|_| true, usize::MAX)
    }

    /// `keep` runs before any file checks, so it's the cheap filter.
    pub(super) fn recent_video_items(
        &self,
        keep: impl Fn(&crate::history::RecentEntry) -> bool,
        limit: usize,
    ) -> (Vec<VideoItem>, Option<u64>) {
        let privacy = &self.config.privacy;
        let entries: Vec<_> = self
            .recent
            .entries()
            .iter()
            .filter(|e| !privacy.excludes(&e.source, e.name.as_deref()))
            .filter(|e| keep(e))
            .filter_map(|e| {
                let kind = SourceKind::of(&e.source);
                let disc = match kind {
                    SourceKind::Disc => Some(self.loaded_discs.iter().find(|m| {
                        m.device == e.source
                            && m.label.as_deref().is_some_and(|l| e.is_disc_labelled(l))
                    })?),
                    SourceKind::Stream => None,
                    SourceKind::File | SourceKind::Folder => {
                        self.presence.exists(&e.source).then_some(())?;
                        None
                    }
                };
                Some((e, kind, disc))
            })
            .take(limit)
            .collect();
        let latest = entries.iter().map(|(e, ..)| e.last_played).max();
        let items = entries
            .into_iter()
            .map(|(e, kind, disc)| {
                let resume = e
                    .position
                    .filter(|_| privacy.remember_position)
                    .map(|p| p.to_position());
                let length = e.watched.map(|w| Duration::from_secs_f64(w.length.max(0.)));
                // Only available if "Open Disc" has already probed it.
                let artwork = disc.and_then(|m| match self.disc_probes.get(&m.device)? {
                    (label, Probe::Ready(summary)) if label == &m.label => summary.artwork.clone(),
                    _ => None,
                });
                let name = match (&e.name, disc.and_then(|m| m.label.as_deref())) {
                    (None, Some(label)) => drives::title_case(label),
                    _ => e.display_name(),
                };
                let detail = match resume {
                    _ if !privacy.remember_position => screenshot::tilde(&e.source),
                    None => t!("recent.not_started").into_owned(),
                    Some(p) => {
                        let at = match length {
                            Some(l) => t!(
                                "recent.stopped_at_of",
                                time = short_time(p.time),
                                length = short_time(l)
                            ),
                            None => t!("recent.stopped_at_time", time = short_time(p.time)),
                        };
                        if kind == SourceKind::Disc {
                            let what = match e.watched.and_then(|w| w.main) {
                                Some(true) => t!("recent.main_feature"),
                                _ => t!("recent.title_n", n = p.title),
                            };
                            format!("{what} · {at}")
                        } else {
                            at.into_owned()
                        }
                    }
                };
                let progress = resume.zip(length).and_then(|(p, l)| {
                    (!l.is_zero()).then(|| p.time.as_secs_f32() / l.as_secs_f32())
                });
                VideoItem {
                    source: e.source.clone(),
                    resume,
                    name: name.into(),
                    detail: detail.into(),
                    when: played_when(e.last_played).into(),
                    icon: kind.icon(),
                    artwork,
                    picture: self.video_art(&e.source),
                    progress,
                }
            })
            .collect();
        (items, latest)
    }

    /// Prefers library art, falling back to a frame grabbed from a previous play.
    pub(super) fn video_art(&self, path: &Path) -> Option<VideoArt> {
        self.library_art(path, |p| self.presence.exists(p))
            .or_else(|| self.played_frames.get(path).cloned().map(VideoArt::Still))
    }

    pub(super) fn want_frames_for_recent(&mut self, cx: &mut Context<Self>) {
        if !self.config.privacy.save_recent {
            return;
        }
        let sources = self
            .recent
            .entries()
            .iter()
            .map(|e| e.source.clone())
            .filter(|s| is_media_file(s))
            .collect();
        self.want_frames(sources, cx);
    }

    /// Reuses frames grabbed earlier; anything missing is grabbed in the background, one file at a
    /// time.
    pub(super) fn want_frames(&mut self, sources: Vec<PathBuf>, cx: &mut Context<Self>) {
        let mut todo = Vec::new();
        for source in sources {
            if !is_media_file(&source)
                || self.played_frames.contains_key(&source)
                || self.library_art(&source, Path::is_file).is_some()
            {
                continue;
            }
            if let Some(frame) = video_frames::cached(&source) {
                self.played_frames.insert(source, frame);
            } else if self.frames_tried.insert(source.clone()) && source.is_file() {
                todo.push(source);
            }
        }
        if todo.is_empty() {
            return;
        }
        let era = self.frames_era;
        cx.spawn(async move |this, cx| {
            for source in todo {
                let video = source.clone();
                let frame = cx
                    .background_executor()
                    .spawn(async move { video_frames::capture(&video) })
                    .await;
                let Some(frame) = frame else {
                    tracing::debug!(file = %source.display(), "no frame for its picture");
                    continue;
                };
                let alive = this.update(cx, |view, cx| {
                    // History was cleared while this frame was being grabbed, so throw it away.
                    if view.frames_era != era {
                        let _ = std::fs::remove_file(&frame);
                        return false;
                    }
                    view.played_frames.insert(source, frame);
                    cx.notify();
                    true
                });
                if !matches!(alive, Ok(true)) {
                    return;
                }
            }
        })
        .detach();
    }

    /// Called when history is cleared.
    pub(super) fn forget_frames(&mut self, cx: &mut Context<Self>) {
        self.played_frames.clear();
        self.frames_tried.clear();
        self.frames_era += 1;
        cx.background_executor()
            .spawn(async { video_frames::clear() })
            .detach();
    }

    /// Episodes use their still, falling back to the show's poster; films use their poster. `there`
    /// reports whether a picture file still exists.
    pub(super) fn library_art(
        &self,
        path: &Path,
        there: impl Fn(&Path) -> bool,
    ) -> Option<VideoArt> {
        let mut index = self.art_index.borrow_mut();
        if index
            .as_ref()
            .is_none_or(|i| !Arc::ptr_eq(&i.library, &self.videos))
        {
            *index = Some(ArtIndex::of(self.videos.clone()));
        }
        let (still, poster) = index.as_ref()?.art.get(path)?;
        let there = |p: &Option<PathBuf>| p.clone().filter(|p| there(p));
        there(still)
            .map(VideoArt::Still)
            .or_else(|| there(poster).map(VideoArt::Poster))
    }

    /// Checks, in the background, the files the last drawn page asked about.
    pub(super) fn check_presence(&mut self, cx: &mut Context<Self>) {
        let due = self.presence.due(Instant::now());
        if due.is_empty() {
            return;
        }
        cx.spawn(async move |this, cx| {
            let results = cx
                .background_executor()
                .spawn(async move { Presence::check(due) })
                .await;
            let _ = this.update(cx, |view, cx| {
                if view.presence.checked(results) {
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(super) fn recent_song_items(&self) -> (Vec<SongItem>, Option<u64>) {
        self.recent_song_items_up_to(usize::MAX)
    }

    pub(super) fn recent_song_items_up_to(&self, limit: usize) -> (Vec<SongItem>, Option<u64>) {
        let privacy = &self.config.privacy;
        let songs: Vec<_> = self
            .recent_songs
            .songs()
            .iter()
            .filter(|s| !privacy.excludes(&s.song.path, Some(&s.song.title)))
            .filter(|s| self.presence.exists(&s.song.path))
            .take(limit)
            .collect();
        let latest = songs.iter().map(|s| s.played).max();
        let items = songs
            .into_iter()
            .map(|s| {
                let mut song = s.song.clone();
                // Covers that have disappeared fall back to the placeholder.
                song.cover = song.cover.filter(|c| self.presence.exists(c));
                SongItem {
                    song,
                    when: played_when(s.played).into(),
                }
            })
            .collect();
        (items, latest)
    }

    pub(super) fn home_model(&self, window: &Window) -> HomeModel {
        let keys = |id: &str| {
            shortcuts::SHORTCUTS
                .iter()
                .find(|s| s.id == id)
                .map(|s| shortcuts::key_caps(s.keys(&self.config.controls.shortcuts)))
                .filter(|caps| caps.iter().any(|k| !k.is_empty()))
                .unwrap_or_default()
        };
        let saving = self.config.privacy.save_recent;
        // Partly watched, and not close to the end.
        let watching = if saving && self.config.privacy.remember_position {
            self.recent_video_items(
                |e| {
                    let Some(at) = e.position else {
                        return false;
                    };
                    e.watched
                        .is_none_or(|w| w.length <= 0. || at.seconds / w.length < 0.95)
                },
                HOME_ITEMS,
            )
            .0
        } else {
            Vec::new()
        };
        let songs = if saving {
            self.recent_song_items_up_to(HOME_ITEMS).0
        } else {
            Vec::new()
        };
        let music = (!self.config.audio.roots().is_empty()).then(|| {
            let albums = &self.music.albums;
            home::MusicSummary {
                albums: albums.len(),
                artists: self.music.artists.len(),
                songs: albums.iter().map(|a| a.track_list.len()).sum(),
                length_ms: albums
                    .iter()
                    .flat_map(|a| &a.track_list)
                    .map(|t| t.duration_ms)
                    .sum(),
                busy: self.library_status.busy(),
            }
        });
        let videos = (!self.config.video.roots().is_empty()).then(|| home::VideoSummary {
            films: self.videos.films.len(),
            shows: self.videos.shows.len(),
            episodes: self.videos.shows.iter().map(|s| s.episode_count()).sum(),
            busy: self.videos_scanning,
        });
        let plays = self.play_stats.total_plays();
        let listening = (plays > 0).then(|| {
            let artists = &self.music.artists;
            // This is redrawn often while a song plays, so find the top artist in a single pass.
            let top_artist = artists
                .iter()
                .filter_map(|a| Some((self.play_stats.artist(&a.name)?, a)))
                .max_by_key(|(p, _)| (p.count, p.last_played))
                .map(|(p, a)| home::TopArtist {
                    key: a.key.clone(),
                    name: a.name.clone(),
                    picture: a.picture.clone(),
                    plays: p.count,
                });
            home::ListeningSummary {
                plays,
                songs_played: self.play_stats.songs_played(),
                top_artist,
            }
        });
        HomeModel {
            open_disc_keys: keys("open_disc"),
            open_file_keys: keys("open_file"),
            open_folder_keys: keys("open_folder"),
            watching,
            songs,
            music,
            videos,
            listening,
            width: f32::from(window.viewport_size().width) - self.rail_space,
        }
    }

    pub(in crate::ui) fn shuffle_all_songs(&mut self, cx: &mut Context<Self>) {
        let songs = self.music_songs();
        let mut choices = self.song_choices(songs.iter().copied());
        fastrand::shuffle(&mut choices);
        self.play_now(choices, cx);
    }

    pub(in crate::ui) fn open_artist_from_home(
        &mut self,
        key: String,
        picture: Option<PathBuf>,
        cx: &mut Context<Self>,
    ) {
        self.select_sidebar(SidebarItem::Music, cx);
        // There's no picture on screen to animate from.
        self.music_nav.open(key, picture, None, false);
        cx.notify();
    }

    pub(in crate::ui) fn open_recent_tab(&mut self, tab: RecentTab, cx: &mut Context<Self>) {
        self.select_sidebar(SidebarItem::Recent, cx);
        self.set_recent_tab(tab, cx);
    }

    pub(in crate::ui) fn set_recent_tab(&mut self, tab: RecentTab, cx: &mut Context<Self>) {
        self.recent_tab = Some(tab);
        self.recent_confirm = false;
        cx.notify();
    }

    pub(in crate::ui) fn set_recent_layout(&mut self, layout: MusicLayout, cx: &mut Context<Self>) {
        self.update_config(|c| c.interface.recent_layout = layout, cx);
    }

    /// `asking` is false when the confirmation is cancelled.
    pub(in crate::ui) fn ask_clear_recent(&mut self, asking: bool, cx: &mut Context<Self>) {
        self.recent_confirm = asking;
        cx.notify();
    }

    /// Clearing videos also forgets where the last one was left. Clearing songs keeps their play
    /// counts.
    pub(in crate::ui) fn clear_recent(&mut self, tab: RecentTab, cx: &mut Context<Self>) {
        match tab {
            RecentTab::Video => {
                self.recent.clear();
                if let Some(path) = &self.recent_path {
                    self.recent.save(path);
                }
                self.forget_frames(cx);
                if let Some(path) = &self.session_path {
                    Session::clear(path);
                }
            }
            RecentTab::Audio => {
                self.recent_songs.clear();
                self.save_recent_songs(cx);
            }
        }
        self.recent_confirm = false;
        cx.notify();
    }

    /// Reached from the Recent page when saving is off.
    pub(in crate::ui) fn open_privacy_settings(&mut self, cx: &mut Context<Self>) {
        self.open_settings(cx);
        self.settings = Some(SettingsPage::Privacy);
        cx.notify();
    }

    /// Resumes where it was left, if known.
    pub(in crate::ui) fn open_recent_source(
        &mut self,
        source: PathBuf,
        resume: Option<PlaybackPosition>,
        cx: &mut Context<Self>,
    ) {
        let start = resume.map_or(StartMode::FirstPlay, StartMode::Resume);
        self.choose_video(source, start, cx);
    }

    /// Replaces the queue.
    pub(in crate::ui) fn play_recent_song(&mut self, song: SavedSong, cx: &mut Context<Self>) {
        self.play_now(vec![SongChoice::from_saved(song)], cx);
    }

    pub(in crate::ui) fn open_recent(&mut self, item: &RecentItem, cx: &mut Context<Self>) {
        self.quick_menu = None;
        let start = item.resume.map_or(StartMode::FirstPlay, StartMode::Resume);
        self.choose_video(item.source.clone(), start, cx);
    }

    /// At most five, excluding what's playing. Empty when "Save recently played items" is off.
    pub(super) fn recent_items(&self) -> Vec<RecentItem> {
        let privacy = &self.config.privacy;
        if !privacy.save_recent {
            return Vec::new();
        }
        self.recent
            .entries()
            .iter()
            .filter(|e| Some(&e.source) != self.source.as_ref())
            .filter(|e| !privacy.excludes(&e.source, e.name.as_deref()))
            .take(5)
            .map(|e| {
                let resume = e
                    .position
                    .filter(|_| privacy.remember_position)
                    .map(|p| p.to_position());
                RecentItem {
                    source: e.source.clone(),
                    name: e.display_name().into(),
                    detail: match resume {
                        Some(p) => t!(
                            "recent.stopped_at",
                            time = format_time(p.time),
                            title = p.title
                        )
                        .into_owned(),
                        None if !privacy.remember_position => screenshot::tilde(&e.source),
                        None => t!("recent.not_started").into_owned(),
                    }
                    .into(),
                    icon: SourceKind::of(&e.source).icon(),
                    resume,
                }
            })
            .collect()
    }

    /// A deliberate stop leaves nothing for "Restart playback" to pick up.
    pub(in crate::ui) fn stop_by_user(&mut self, cx: &mut Context<Self>) {
        if self.source.is_none() && self.song.is_some() {
            self.stop_song(cx);
            return;
        }
        self.video_queue.clear();
        self.queues_changed(cx);
        if self.play_prompt.as_ref().is_some_and(|c| !c.is_song()) {
            self.play_prompt = None;
        }
        self.reset(cx);
        if let Some(path) = &self.session_path {
            Session::clear(path);
        }
    }
}
