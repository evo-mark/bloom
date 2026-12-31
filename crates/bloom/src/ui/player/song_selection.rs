//! Choosing songs: selection, the song and artwork menus, and queueing what's chosen.

use super::*;

impl PlayerView {
    /// If a song is already playing, "When a song is playing" decides what happens.
    pub(in crate::ui) fn choose_song(&mut self, choice: SongChoice, cx: &mut Context<Self>) {
        if self.song.is_none() {
            self.start_song(choice, cx);
        } else {
            self.choose_while_playing(PlayChoice::Song(choice), cx);
        }
    }

    /// Plain click selects only this song, Ctrl toggles it, Shift selects the run from the last
    /// click (Ctrl+Shift adds that run). Double-click or Enter plays it.
    pub(in crate::ui) fn click_song(
        &mut self,
        choice: SongChoice,
        click: RowClick,
        cx: &mut Context<Self>,
    ) {
        let path = choice.track.path.clone();
        let modifiers = match click {
            RowClick::Select(modifiers) => modifiers,
            RowClick::Activate => {
                self.song_anchor = Some(path);
                self.choose_song(choice, cx);
                cx.notify();
                return;
            }
            RowClick::Nothing => return,
        };
        if modifiers.shift {
            let shown: Vec<PathBuf> = self
                .shown_songs()
                .into_iter()
                .map(|s| s.track.path)
                .collect();
            let anchor = self.song_anchor.clone().unwrap_or_else(|| path.clone());
            let ends = (
                shown.iter().position(|p| *p == anchor),
                shown.iter().position(|p| *p == path),
            );
            let selected = Arc::make_mut(&mut self.song_selected);
            if !modifiers.control {
                selected.clear();
            }
            match ends {
                (Some(a), Some(b)) => selected.extend(shown[a.min(b)..=a.max(b)].iter().cloned()),
                _ => {
                    selected.insert(path.clone());
                }
            }
            if self.song_anchor.is_none() {
                self.song_anchor = Some(path);
            }
        } else if modifiers.control {
            let selected = Arc::make_mut(&mut self.song_selected);
            if !selected.remove(&path) {
                selected.insert(path.clone());
            }
            self.song_anchor = Some(path);
        } else {
            self.song_selected = Arc::new([path.clone()].into());
            self.song_anchor = Some(path);
        }
        cx.notify();
    }

    pub(in crate::ui) fn select_all_songs(&mut self, cx: &mut Context<Self>) {
        let all = self
            .shown_songs()
            .into_iter()
            .map(|s| s.track.path)
            .collect();
        self.song_selected = Arc::new(all);
        cx.notify();
    }

    pub(in crate::ui) fn clear_song_selection(&mut self, cx: &mut Context<Self>) {
        self.song_selected = Default::default();
        self.song_anchor = None;
        cx.notify();
    }

    /// On an artist page these come album by album. The other views, apart from Songs, show none.
    pub(super) fn shown_songs(&mut self) -> Vec<SongChoice> {
        let artist = self
            .music_nav
            .artist
            .as_ref()
            .map(|(key, _)| key.clone())
            .filter(|key| self.music.artists.iter().any(|a| &a.key == key));
        if let Some(artist) = artist {
            return music::artist_albums(&self.music, &artist)
                .into_iter()
                .flat_map(|album| {
                    album.track_list.iter().map(move |t| SongChoice {
                        track: t.clone(),
                        artist: album.artist.clone(),
                        album: album.title.clone(),
                        cover: album.cover.clone(),
                        album_key: Some(album.key.clone()),
                        from_album: false,
                    })
                })
                .collect();
        }
        if self.config.music.view != MusicView::Songs {
            return Vec::new();
        }
        let (songs, order) = (self.music_songs(), self.music_order());
        self.song_choices(order.iter().map(|&i| songs[i]))
    }

    /// If the song is part of the selection, the menu covers every selected song.
    pub(in crate::ui) fn open_song_menu(
        &mut self,
        song: SongChoice,
        at: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        let path = &song.track.path;
        let songs = if self.song_selected.contains(path) && self.song_selected.len() > 1 {
            let selected = self.song_selected.clone();
            self.shown_songs()
                .into_iter()
                .filter(|s| selected.contains(&s.track.path))
                .collect()
        } else {
            self.song_selected = Default::default();
            self.song_anchor = Some(path.clone());
            Vec::new()
        };
        self.song_menu = Some(SongMenu { at, song, songs });
        self.video_menu = None;
        self.quick_menu = None;
        cx.notify();
    }

    pub(in crate::ui) fn close_song_menu(&mut self, cx: &mut Context<Self>) {
        self.song_menu = None;
        cx.notify();
    }

    /// `custom` is set when the user picked the picture themselves.
    pub(in crate::ui) fn open_art_menu(
        &mut self,
        owner: crate::library::ArtOwner,
        custom: bool,
        at: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        self.art_menu = Some(ArtMenu { at, owner, custom });
        self.song_menu = None;
        self.video_menu = None;
        self.quick_menu = None;
        cx.notify();
    }

    pub(in crate::ui) fn close_art_menu(&mut self, cx: &mut Context<Self>) {
        self.art_menu = None;
        cx.notify();
    }

    /// Replaces the found artwork with a picture the user picks.
    pub(in crate::ui) fn choose_custom_art(
        &mut self,
        owner: crate::library::ArtOwner,
        cx: &mut Context<Self>,
    ) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            starting_directory: None,
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(t!("art_menu.prompt").into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = paths.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let kept = cx
                .background_spawn(async move { crate::album_art::keep_custom(&path) })
                .await;
            let _ = this.update(cx, |view, cx| match kept {
                Some(art) => view.library.set_custom_art(owner, Some(art)),
                None => view.show_notice(t!("art_menu.not_a_picture"), cx),
            });
        })
        .detach();
    }

    /// Goes back to the artwork Bloom found.
    pub(in crate::ui) fn reset_custom_art(
        &mut self,
        owner: crate::library::ArtOwner,
        _cx: &mut Context<Self>,
    ) {
        self.library.set_custom_art(owner, None);
    }

    pub(in crate::ui) fn song_menu_path(&self) -> Option<&Path> {
        self.song_menu.as_ref().map(|m| m.song.track.path.as_path())
    }

    /// Just `song` if its album isn't in the library. With `from_album`, the later tracks are
    /// marked as coming from the album.
    pub(in crate::ui) fn album_from(&self, song: &SongChoice, from_album: bool) -> Vec<SongChoice> {
        let album = song
            .album_key
            .as_ref()
            .and_then(|key| self.music.albums.iter().find(|a| &a.key == key));
        let Some(album) = album else {
            return vec![song.clone()];
        };
        let mut rest: Vec<SongChoice> = album_queue(album, &song.track.path, Default::default())
            .into_iter()
            .map(|mut s| {
                s.from_album = from_album;
                s
            })
            .collect();
        rest.insert(0, song.clone());
        rest
    }

    /// Just `song` if its album isn't in the library.
    pub(in crate::ui) fn whole_album(&self, song: &SongChoice) -> Vec<SongChoice> {
        let album = song
            .album_key
            .as_ref()
            .and_then(|key| self.music.albums.iter().find(|a| &a.key == key));
        let Some(album) = album else {
            return vec![song.clone()];
        };
        album
            .track_list
            .iter()
            .map(|t| SongChoice {
                track: t.clone(),
                artist: album.artist.clone(),
                album: album.title.clone(),
                cover: album.cover.clone(),
                album_key: Some(album.key.clone()),
                from_album: false,
            })
            .collect()
    }

    /// The first song plays straight away if nothing is playing.
    pub(in crate::ui) fn queue_songs(&mut self, songs: Vec<SongChoice>, cx: &mut Context<Self>) {
        if self.source.is_some() || songs.is_empty() {
            return;
        }
        let mut songs = songs.into_iter();
        if self.song.is_none()
            && let Some(first) = songs.next()
        {
            self.play_track(first, cx);
        }
        let songs: Vec<SongChoice> = songs.collect();
        let one_album = songs.windows(2).all(|w| w[0].album_key == w[1].album_key);
        match songs.as_slice() {
            [] => {}
            [song] => self.show_notice(t!("queue.added", title = song.track.title), cx),
            _ if !one_album => self.show_notice(t!("queue.added_mixed", count = songs.len()), cx),
            [first, ..] => self.show_notice(
                t!(
                    "queue.added_songs",
                    count = songs.len(),
                    album = first.album
                ),
                cx,
            ),
        }
        self.song_queue.extend(songs);
        self.queues_changed(cx);
        cx.notify();
    }

    /// Clears the queue first.
    pub(in crate::ui) fn play_now(&mut self, songs: Vec<SongChoice>, cx: &mut Context<Self>) {
        if self.source.is_some() {
            return;
        }
        let mut songs = songs.into_iter();
        let Some(first) = songs.next() else {
            return;
        };
        self.song_queue = songs.collect();
        self.play_track(first, cx);
        self.queues_changed(cx);
        cx.notify();
    }

    pub(in crate::ui) fn forget_song_plays(&mut self, song: &SongChoice, cx: &mut Context<Self>) {
        self.play_stats
            .forget(&song.artist, &song.album, &song.track.title);
        self.save_play_stats(cx);
        self.show_notice(t!("music.plays_forgotten", title = song.track.title), cx);
    }
}
