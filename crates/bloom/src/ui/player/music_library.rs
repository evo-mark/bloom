//! The Music page: ordering, search, scrolling, artists, albums and breadcrumbs.

use super::*;

impl PlayerView {
    /// Only re-sorted when the view, its sort or the library changes.
    pub(super) fn music_order(&mut self) -> Arc<[usize]> {
        let music = &self.config.music;
        let sort = match music.view {
            MusicView::Albums => music.album_sort as u8,
            MusicView::Artists => music.artist_sort as u8,
            MusicView::Songs => music.song_sort as u8,
        };
        // A most-played sort has to be redone whenever play counts change.
        let by_plays = match music.view {
            MusicView::Albums => music.album_sort == AlbumSort::MostPlayed,
            MusicView::Artists => music.artist_sort == ArtistSort::MostPlayed,
            MusicView::Songs => matches!(
                music.song_sort,
                SongSort::MostPlayed | SongSort::RecentlyPlayed
            ),
        };
        let key = (
            music.view,
            sort,
            Arc::as_ptr(&self.music) as usize,
            self.music_search.clone(),
            by_plays.then(|| self.play_stats.version()),
        );
        if let Some((k, order)) = &self.music_order {
            if *k == key {
                return order.clone();
            }
        }
        let search = music::Search::new(&self.music_search);
        let songs = (music.view == MusicView::Songs).then(|| self.music_songs());
        let music = &self.config.music;
        let order: Arc<[usize]> = match music.view {
            MusicView::Songs => {
                let songs = songs.unwrap_or_default();
                let snapshot = &self.music;
                music::song_order(snapshot, &songs, music.song_sort, &self.play_stats)
                    .into_iter()
                    .filter(|&i| {
                        let (a, t) = songs[i];
                        let album = &snapshot.albums[a];
                        music::song_matches(&search, album, &album.track_list[t])
                    })
                    .collect()
            }
            MusicView::Albums => {
                music::album_order(&self.music.albums, music.album_sort, &self.play_stats)
                    .into_iter()
                    .filter(|&i| search.matches(&self.music.albums[i].title))
                    .collect()
            }
            MusicView::Artists => {
                music::artist_order(&self.music.artists, music.artist_sort, &self.play_stats)
                    .into_iter()
                    .filter(|&i| search.matches(&self.music.artists[i].name))
                    .collect()
            }
        };
        self.music_order = Some((key, order.clone()));
        order
    }

    /// Cached against the snapshot pointer, so it's only rebuilt when the library changes.
    pub(super) fn music_songs(&mut self) -> Arc<[music::SongRef]> {
        let at = Arc::as_ptr(&self.music) as usize;
        if let Some((of, songs)) = &self.music_songs
            && *of == at
        {
            return songs.clone();
        }
        let songs: Arc<[music::SongRef]> = music::all_songs(&self.music).into();
        self.music_songs = Some((at, songs.clone()));
        songs
    }

    /// Plays what the Songs view is showing (everything, or the search results), in order or
    /// shuffled, replacing the queue.
    pub(in crate::ui) fn play_shown_songs(&mut self, shuffle: bool, cx: &mut Context<Self>) {
        let (songs, order) = (self.music_songs(), self.music_order());
        let mut choices = self.song_choices(order.iter().map(|&i| songs[i]));
        if shuffle {
            fastrand::shuffle(&mut choices);
        }
        self.play_now(choices, cx);
    }

    pub(super) fn song_choices(
        &self,
        songs: impl Iterator<Item = music::SongRef>,
    ) -> Vec<SongChoice> {
        songs
            .map(|(a, t)| {
                let album = &self.music.albums[a];
                SongChoice {
                    track: album.track_list[t].clone(),
                    artist: album.artist.clone(),
                    album: album.title.clone(),
                    cover: album.cover.clone(),
                    album_key: Some(album.key.clone()),
                    from_album: false,
                }
            })
            .collect()
    }

    pub(super) fn search_text(&mut self, which: SearchBox) -> &mut String {
        match which {
            SearchBox::Music => &mut self.music_search,
            SearchBox::Videos => &mut self.videos_search,
        }
    }

    /// A search box's cursor and text.
    pub(in crate::ui) fn search_parts(&mut self, which: SearchBox) -> (&mut TextField, &str) {
        match which {
            SearchBox::Music => (&mut self.music_search_field, &self.music_search),
            SearchBox::Videos => (&mut self.videos_search_field, &self.videos_search),
        }
    }

    /// Scrolls back to the top of the results.
    pub(super) fn search_changed(&mut self, which: SearchBox) {
        match which {
            SearchBox::Music => self.music_nav.scroll_to_top(),
            SearchBox::Videos => self.videos_to_top(),
        }
    }

    /// Esc clears the field, or leaves it if it's already empty. Enter leaves it.
    pub(in crate::ui) fn search_key(
        &mut self,
        which: SearchBox,
        ev: &gpui::KeyDownEvent,
        cx: &mut Context<Self>,
    ) {
        let before = self.search_text(which).clone();
        if ev.keystroke.key == "escape" {
            if before.is_empty() {
                self.refocus_player = true;
            } else {
                self.search_text(which).clear();
            }
        } else {
            let (field, text) = match which {
                SearchBox::Music => (&mut self.music_search_field, &mut self.music_search),
                SearchBox::Videos => (&mut self.videos_search_field, &mut self.videos_search),
            };
            match field.key(text, ev, cx) {
                Edit::Submit => self.refocus_player = true,
                Edit::Changed | Edit::Moved => {}
                Edit::Ignored => return,
            }
        }
        if *self.search_text(which) != before {
            self.search_changed(which);
        }
        cx.stop_propagation();
        cx.notify();
    }

    pub(in crate::ui) fn clear_search(&mut self, which: SearchBox, cx: &mut Context<Self>) {
        self.search_text(which).clear();
        self.search_changed(which);
        cx.notify();
    }

    /// Covers the artist page and the Music grid or list. With "Inertial scrolling" on, a touchpad
    /// swipe carries on after the fingers lift.
    pub(in crate::ui) fn music_scrolled(&mut self, ev: &ScrollEvent, cx: &mut Context<Self>) {
        if self.config.controls.inertial_scrolling && self.music_nav.scrolled(ev) {
            cx.notify();
        }
    }

    pub(in crate::ui) fn videos_scrolled(&mut self, ev: &ScrollEvent, cx: &mut Context<Self>) {
        if self.config.controls.inertial_scrolling && self.videos_inertia.scroll(ev, Instant::now())
        {
            cx.notify();
        }
    }

    pub(super) fn videos_to_top(&self) {
        self.videos_scroll
            .0
            .borrow()
            .base_handle
            .set_offset(gpui::Point::default());
    }

    pub(in crate::ui) fn stop_videos_fling(&mut self) {
        self.videos_inertia.stop();
    }

    pub(in crate::ui) fn inertial_scrolling(&self) -> bool {
        self.config.controls.inertial_scrolling
    }

    pub(in crate::ui) fn queue_scrolled(&mut self, ev: &ScrollEvent, cx: &mut Context<Self>) {
        if self.config.controls.inertial_scrolling && self.queue_scroll.scrolled(ev) {
            cx.notify();
        }
    }

    pub(in crate::ui) fn stop_queue_fling(&mut self) {
        self.queue_scroll.stop_fling();
    }

    pub(in crate::ui) fn stop_music_fling(&mut self) {
        self.music_nav.stop_fling();
    }

    pub(in crate::ui) fn set_music_view(&mut self, view: MusicView, cx: &mut Context<Self>) {
        self.music_nav.close(false);
        self.update_config(|c| c.music.view = view, cx);
    }

    /// Their picture animates across to the page.
    pub(in crate::ui) fn open_artist(
        &mut self,
        key: String,
        picture: Option<PathBuf>,
        cx: &mut Context<Self>,
    ) {
        self.music_nav.open(key, picture, None, true);
        cx.notify();
    }

    /// Opens the artist's page scrolled to the album's section.
    pub(in crate::ui) fn open_album(
        &mut self,
        key: String,
        artist_key: String,
        cx: &mut Context<Self>,
    ) {
        let Some(artist) = self.music.artists.iter().find(|a| a.key == artist_key) else {
            tracing::debug!(
                album = key,
                artist = artist_key,
                "album's artist not in the library"
            );
            return;
        };
        let picture = artist.picture.clone();
        // The grid or list is showing albums, not artists, so there's no picture to animate.
        self.music_nav.open(artist_key, picture, Some(key), false);
        cx.notify();
    }

    pub(super) fn song_in_library(&self) -> Option<(&AlbumEntry, &ArtistEntry)> {
        let key = self.song.as_ref()?.album_key.as_ref()?;
        let album = self.music.albums.iter().find(|a| &a.key == key)?;
        let artist = self
            .music
            .artists
            .iter()
            .find(|a| a.key == album.artist_key)?;
        Some((album, artist))
    }

    /// With `at_album`, scrolls to the album's section.
    pub(in crate::ui) fn show_song_page(&mut self, at_album: bool, cx: &mut Context<Self>) {
        let Some((album, artist)) = self.song_in_library() else {
            return;
        };
        let (key, picture) = (artist.key.clone(), artist.picture.clone());
        let album = at_album.then(|| album.key.clone());
        // Only animate the picture if the grid or list is what's on screen.
        let from_grid = self.sidebar_item == SidebarItem::Music && self.music_nav.artist.is_none();
        self.close_popovers();
        self.sidebar_item = SidebarItem::Music;
        self.music_nav.close(false);
        self.music_nav.open(key, picture, album, from_grid);
        cx.notify();
    }

    /// Returns whether an artist page was open.
    pub(in crate::ui) fn close_artist(&mut self, cx: &mut Context<Self>) -> bool {
        let open = self.music_nav.artist.is_some()
            && self.sidebar_item == SidebarItem::Music
            && self.source.is_none();
        if open {
            self.music_nav.close(true);
            cx.notify();
        }
        open
    }

    /// Leaves a film the same way the sidebar does for Home and Music, keeping the page's place.
    pub(super) fn go_to_section(&mut self, item: SidebarItem, cx: &mut Context<Self>) {
        let playing = self.source.is_some();
        if playing {
            self.save_session();
            self.reset(cx);
        }
        // Leaving a film picked from this page: return to the page as it was, with any show still
        // open.
        if playing && item == self.sidebar_item {
            cx.notify();
            return;
        }
        self.select_sidebar(item, cx);
    }

    pub(super) fn breadcrumbs(&self) -> Vec<Crumb> {
        let item = self.sidebar_item;
        if self.source.is_some() {
            return vec![
                Crumb::back(item.label(), move |view, cx| view.go_to_section(item, cx)),
                Crumb::plain(self.now_playing_title()),
            ];
        }
        if item == SidebarItem::Videos {
            let tab = match self.videos_tab {
                VideosTab::Films => t!("videos.films"),
                VideosTab::Tv => t!("videos.tv"),
            };
            return match self.shown_show() {
                Some(show) => vec![
                    Crumb::back(item.label(), |view, cx| view.close_show(cx)),
                    Crumb::back(tab, |view, cx| view.close_show(cx)),
                    Crumb::plain(show.name.clone()),
                ],
                None => vec![Crumb::plain(item.label()), Crumb::plain(tab)],
            };
        }
        if item == SidebarItem::Playlists {
            let tab = match self.playlists_tab {
                PlaylistKind::Music => t!("playlists.music"),
                PlaylistKind::Videos => t!("playlists.videos"),
            };
            let open = self
                .playlist_open
                .and_then(|id| self.playlists.name(self.playlists_tab, id));
            return match open {
                Some(name) => vec![
                    Crumb::back(item.label(), |view, cx| {
                        view.close_playlist(cx);
                    }),
                    Crumb::back(tab, |view, cx| {
                        view.close_playlist(cx);
                    }),
                    Crumb::plain(name.to_string()),
                ],
                None => vec![Crumb::plain(item.label()), Crumb::plain(tab)],
            };
        }
        if item != SidebarItem::Music {
            return vec![Crumb::plain(item.label())];
        }
        let view = match self.config.music.view {
            MusicView::Albums => t!("music.albums"),
            MusicView::Artists => t!("music.artists"),
            MusicView::Songs => t!("music.songs"),
        };
        let artist = self
            .music_nav
            .artist
            .as_ref()
            .and_then(|(key, _)| self.music.artists.iter().find(|a| &a.key == key));
        match artist {
            Some(artist) => vec![
                Crumb::back(item.label(), |view, cx| {
                    view.close_artist(cx);
                }),
                Crumb::back(view, |view, cx| {
                    view.close_artist(cx);
                }),
                Crumb::plain(artist.name.clone()),
            ],
            None => vec![Crumb::plain(item.label()), Crumb::plain(view)],
        }
    }

    pub(in crate::ui) fn set_music_layout(&mut self, layout: MusicLayout, cx: &mut Context<Self>) {
        self.update_config(|c| c.music.layout = layout, cx);
    }

    pub(in crate::ui) fn set_album_sort(&mut self, sort: AlbumSort, cx: &mut Context<Self>) {
        self.update_config(|c| c.music.album_sort = sort, cx);
    }

    pub(in crate::ui) fn set_artist_sort(&mut self, sort: ArtistSort, cx: &mut Context<Self>) {
        self.update_config(|c| c.music.artist_sort = sort, cx);
    }

    pub(in crate::ui) fn set_song_sort(&mut self, sort: SongSort, cx: &mut Context<Self>) {
        self.update_config(|c| c.music.song_sort = sort, cx);
    }
}
