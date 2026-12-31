//! The Videos page: scanning, films and shows, item menus and the details editor.

use super::*;

impl PlayerView {
    /// Also asks TheTVDB about anything unknown, if that's turned on. Results replace the library
    /// as they arrive.
    pub(in crate::ui) fn scan_videos(&mut self, cx: &mut Context<Self>) {
        let video = &self.config.video;
        if video.roots().is_empty() {
            self.videos = Arc::default();
            self._videos_scan = None;
            self.videos_scanning = false;
            return;
        }
        let client = video
            .download_info
            .then(|| self.config.thetvdb.api_key())
            .flatten()
            .map(crate::videos::tvdb::Client::new);
        self.video_overrides = Overrides::default_path()
            .map(|p| Overrides::load(&p))
            .unwrap_or_default();
        self.video_ratings = Arc::new(
            Ratings::default_path()
                .map(|p| Ratings::load(&p))
                .unwrap_or_default(),
        );
        let updates = crate::videos::start(
            video.roots(),
            video.hidden_extensions.clone(),
            video.hidden_files.clone(),
            client,
            self.video_overrides.clone(),
        );
        self.videos_scanning = true;
        self._videos_scan = Some(cx.spawn(async move |this, cx| {
            while let Ok(library) = updates.recv().await {
                let alive = this.update(cx, |view, cx| {
                    view.videos = library;
                    cx.notify();
                });
                if alive.is_err() {
                    return;
                }
            }
            let _ = this.update(cx, |view, cx| {
                view.videos_scanning = false;
                // Now we know what has artwork, grab frames for played files that don't.
                view.want_frames_for_recent(cx);
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// `None` if the show has since left the library.
    pub(super) fn shown_show(&self) -> Option<&crate::videos::Show> {
        let key = self.videos_show.as_ref()?;
        self.videos.shows.iter().find(|s| &s.override_key == key)
    }

    pub(super) fn videos_model(&self, window: &Window) -> VideosModel {
        let show = self.videos_show.as_ref().and_then(|key| {
            self.videos
                .shows
                .iter()
                .position(|s| &s.override_key == key)
        });
        let interface = &self.config.interface;
        let sort = match self.videos_tab {
            VideosTab::Films => interface.films_sort,
            VideosTab::Tv => interface.shows_sort,
        };
        let search = music::Search::new(&self.videos_search);
        let watched: videos::Watched = self
            .recent
            .entries()
            .iter()
            .map(|e| (e.source.clone(), e.last_played))
            .collect();
        let (mut order, hits) = match self.videos_tab {
            VideosTab::Films => (
                videos::film_order(
                    &self.videos.films,
                    sort,
                    &search,
                    &watched,
                    &self.video_ratings,
                ),
                HashMap::new(),
            ),
            VideosTab::Tv => videos::show_order(
                &self.videos.shows,
                sort,
                &search,
                &watched,
                &self.video_ratings,
            ),
        };
        let library = &self.videos;
        let genres_of = |i: usize| -> &[String] {
            match self.videos_tab {
                VideosTab::Films => &library.films[i].genres,
                VideosTab::Tv => &library.shows[i].genres,
            }
        };
        let count = match self.videos_tab {
            VideosTab::Films => library.films.len(),
            VideosTab::Tv => library.shows.len(),
        };
        let genres = videos::all_genres((0..count).map(genres_of));
        // After a rescan the chosen genre may have vanished; fall back to showing everything.
        let genre = self
            .videos_genre(self.videos_tab)
            .filter(|g| genres.contains(g))
            .cloned();
        if let Some(genre) = &genre {
            order.retain(|&i| genres_of(i).contains(genre));
        }
        VideosModel {
            order,
            hits,
            sort,
            sort_open: self.open_select == Some(videos::VIDEOS_SORT),
            genres,
            genre,
            genre_open: self.open_select == Some(videos::VIDEOS_GENRE),
            search: self.videos_search.clone().into(),
            search_focus: self.videos_search_focus.clone(),
            search_focused: self.videos_search_focus.is_focused(window),
            search_field: self.videos_search_field.clone(),
            scroll: self.videos_scroll.clone(),
            bar: self.videos_bar.clone(),
            width: f32::from(window.viewport_size().width) - self.rail_space,
            show_scroll: self.videos_show_scroll.clone(),
            show_bar: self.videos_show_bar.clone(),
            library: self.videos.clone(),
            tab: self.videos_tab,
            layout: self.config.interface.videos_layout,
            show,
            season: self.videos_season,
            scanning: self.videos_scanning,
            no_folders: self.config.video.roots().is_empty(),
            progress: self.video_progress(),
            frames: self.played_frames.clone(),
            ratings: self.video_ratings.clone(),
        }
    }

    /// Empty unless positions are remembered. A video watched to the end starts from the beginning
    /// again.
    pub(super) fn video_progress(&self) -> HashMap<PathBuf, videos::Progress> {
        let privacy = &self.config.privacy;
        if !privacy.remember_position {
            return HashMap::new();
        }
        self.recent
            .entries()
            .iter()
            .filter_map(|e| {
                let p = e.position?.to_position();
                let length = e.watched.map(|w| Duration::from_secs_f64(w.length.max(0.)));
                let finished = length.is_some_and(|l| p.time + VIDEO_FINISHED >= l);
                let fraction = length
                    .filter(|l| !l.is_zero())
                    .map(|l| p.time.as_secs_f32() / l.as_secs_f32());
                let progress = videos::Progress {
                    resume: (!finished).then_some(p),
                    fraction,
                };
                Some((e.source.clone(), progress))
            })
            .collect()
    }

    pub(in crate::ui) fn set_videos_tab(&mut self, tab: VideosTab, cx: &mut Context<Self>) {
        self.videos_tab = tab;
        self.videos_show = None;
        cx.notify();
    }

    pub(in crate::ui) fn open_video_item_menu(
        &mut self,
        target: DetailsTarget,
        name: String,
        at: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        let videos = match &target {
            DetailsTarget::Film(path) => self
                .videos
                .films
                .iter()
                .filter(|f| &f.path == path)
                .map(playlist_ui::film_item)
                .collect(),
            DetailsTarget::Show(key) => self
                .videos
                .shows
                .iter()
                .find(|s| &s.override_key == key)
                .map(playlist_ui::show_items)
                .unwrap_or_default(),
        };
        let (file, rated) = match &target {
            DetailsTarget::Film(path) => (Some(path.clone()), Rated::File(path.clone())),
            DetailsTarget::Show(key) => (None, Rated::Show(key.clone())),
        };
        self.video_item_menu = Some(ItemMenu {
            at,
            rated,
            target: Some(target),
            name,
            videos,
            file,
        });
        self.video_menu = None;
        self.quick_menu = None;
        cx.notify();
    }

    pub(in crate::ui) fn open_episode_menu(
        &mut self,
        path: PathBuf,
        at: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        let found = self.videos.shows.iter().find_map(|show| {
            show.seasons.iter().find_map(|season| {
                let e = season.episodes.iter().find(|e| e.path == path)?;
                Some(playlist_ui::episode_item(show, season.number, e))
            })
        });
        let Some(episode) = found else {
            return;
        };
        self.video_item_menu = Some(ItemMenu {
            at,
            rated: Rated::File(path.clone()),
            target: None,
            name: episode.title.clone(),
            videos: vec![episode],
            file: Some(path),
        });
        self.video_menu = None;
        self.quick_menu = None;
        cx.notify();
    }

    /// Rate it `stars` (0: not rated). The file is read again first, so
    /// hand edits made meanwhile are kept.
    pub(in crate::ui) fn rate_video(&mut self, what: Rated, stars: u8, cx: &mut Context<Self>) {
        let Some(path) = Ratings::default_path() else {
            return;
        };
        let mut ratings = Ratings::load(&path);
        ratings.set(&what, stars);
        if let Err(e) = ratings.save(&path) {
            tracing::warn!(error = %e, "can't save video rating");
        }
        self.video_ratings = Arc::new(ratings);
        cx.notify();
    }

    pub(in crate::ui) fn close_video_item_menu(&mut self, cx: &mut Context<Self>) {
        self.video_item_menu = None;
        cx.notify();
    }

    pub(in crate::ui) fn open_details_editor(
        &mut self,
        target: DetailsTarget,
        name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let library = self.videos.clone();
        let current = match &target {
            DetailsTarget::Film(path) => self.video_overrides.film(path),
            DetailsTarget::Show(key) => self.video_overrides.show(key),
        }
        .cloned();
        let year = |y: Option<u32>| y.map(|y| y.to_string()).unwrap_or_default();
        let found: Box<dyn Fn(DetailsField) -> String> = match &target {
            DetailsTarget::Film(path) => {
                let film = library.films.iter().find(|f| &f.path == path).cloned();
                Box::new(move |field| match (field, &film) {
                    (DetailsField::Title, Some(f)) => f.title.clone(),
                    (DetailsField::Year, Some(f)) => year(f.year),
                    (DetailsField::Edition, Some(f)) => f.edition.clone().unwrap_or_default(),
                    (DetailsField::TvdbId, _) => t!("details.automatic").into_owned(),
                    _ => String::new(),
                })
            }
            DetailsTarget::Show(key) => {
                let show = library
                    .shows
                    .iter()
                    .find(|s| &s.override_key == key)
                    .cloned();
                Box::new(move |field| match (field, &show) {
                    (DetailsField::Title, Some(s)) => s.name.clone(),
                    (DetailsField::Year, Some(s)) => year(s.year),
                    (DetailsField::TvdbId, _) => t!("details.automatic").into_owned(),
                    _ => String::new(),
                })
            }
        };
        let found_poster = match &target {
            DetailsTarget::Film(path) => library
                .films
                .iter()
                .find(|f| &f.path == path)
                .and_then(|f| f.poster.clone()),
            DetailsTarget::Show(key) => library
                .shows
                .iter()
                .find(|s| &s.override_key == key)
                .and_then(|s| s.poster.clone()),
        };
        let mut editor =
            DetailsEditor::new(target, name, current.as_ref(), found, found_poster, cx);
        if let Some(first) = editor.focus.first() {
            window.focus(first, cx);
            editor.text[0].select_all(&editor.values[0]);
        }
        self.details_editor = Some(editor);
        cx.notify();
    }

    pub(in crate::ui) fn close_details_editor(&mut self, cx: &mut Context<Self>) {
        self.details_editor = None;
        self.refocus_player = true;
        cx.notify();
    }

    pub(in crate::ui) fn details_field_mouse_down(
        &mut self,
        i: usize,
        ev: &gpui::MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(editor) = &mut self.details_editor {
            window.focus(&editor.focus[i], cx);
            editor.text[i].mouse_down(&editor.values[i], ev);
            cx.stop_propagation();
            cx.notify();
        }
    }

    pub(in crate::ui) fn details_field_mouse_move(
        &mut self,
        i: usize,
        ev: &gpui::MouseMoveEvent,
        cx: &mut Context<Self>,
    ) {
        if let Some(editor) = &mut self.details_editor
            && editor.text[i].mouse_move(&editor.values[i], ev)
        {
            cx.notify();
        }
    }

    pub(in crate::ui) fn details_field_mouse_up(&mut self, i: usize) {
        if let Some(editor) = &mut self.details_editor {
            editor.text[i].mouse_up();
        }
    }

    /// Typing edits field `i`, Tab moves between fields and Enter saves. Esc is handled elsewhere
    /// and closes the dialog.
    pub(in crate::ui) fn details_key(
        &mut self,
        i: usize,
        ev: &gpui::KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(editor) = &mut self.details_editor else {
            return;
        };
        if ev.keystroke.key == "tab" {
            let n = editor.fields.len();
            let next = if ev.keystroke.modifiers.shift {
                (i + n - 1) % n
            } else {
                (i + 1) % n
            };
            window.focus(&editor.focus[next], cx);
            editor.text[next].select_all(&editor.values[next]);
        } else {
            match editor.text[i].key(&mut editor.values[i], ev, cx) {
                Edit::Submit => {
                    self.save_details(cx);
                    cx.stop_propagation();
                    return;
                }
                Edit::Changed => {
                    editor.tidy(i);
                    editor.error = None;
                }
                Edit::Moved => {}
                Edit::Ignored => return,
            }
        }
        cx.stop_propagation();
        cx.notify();
    }

    pub(in crate::ui) fn choose_details_poster(&mut self, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            starting_directory: None,
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(t!("details.choose_poster_prompt").into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = paths.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let _ = this.update(cx, |view, cx| {
                let Some(editor) = &mut view.details_editor else {
                    return;
                };
                if crate::videos::is_poster_image(&path) {
                    editor.poster = Some(path);
                    editor.error = None;
                } else {
                    editor.error = Some(t!("details.not_a_picture").into());
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Drops the user's poster in favour of the one Bloom finds.
    pub(in crate::ui) fn clear_details_poster(&mut self, cx: &mut Context<Self>) {
        if let Some(editor) = &mut self.details_editor {
            editor.poster = None;
            cx.notify();
        }
    }

    /// Rescans with the corrections applied.
    pub(in crate::ui) fn save_details(&mut self, cx: &mut Context<Self>) {
        let Some(editor) = &mut self.details_editor else {
            return;
        };
        let corrections = match editor.corrections() {
            Ok(c) => c,
            Err(e) => {
                editor.error = Some(e);
                cx.notify();
                return;
            }
        };
        let target = editor.target.clone();
        self.store_details(&target, corrections, cx);
    }

    pub(in crate::ui) fn reset_details(&mut self, cx: &mut Context<Self>) {
        if let Some(target) = self.details_editor.as_ref().map(|e| e.target.clone()) {
            self.store_details(&target, Override::default(), cx);
        }
    }

    pub(super) fn store_details(
        &mut self,
        target: &DetailsTarget,
        value: Override,
        cx: &mut Context<Self>,
    ) {
        let Some(path) = Overrides::default_path() else {
            return;
        };
        // Reload from disk in case the file was edited by hand in the meantime.
        let mut overrides = Overrides::load(&path);
        match target {
            DetailsTarget::Film(film) => overrides.set_film(film, value),
            DetailsTarget::Show(key) => overrides.set_show(key, value),
        }
        if let Err(e) = overrides.save(&path) {
            tracing::warn!(error = %e, "can't save video details");
            if let Some(editor) = &mut self.details_editor {
                editor.error = Some(t!("details.cant_save", error = e).into());
            }
            cx.notify();
            return;
        }
        self.close_details_editor(cx);
        self.scan_videos(cx);
    }

    /// Built just before it's shown. None while a menu or dialog is open:
    /// gpui doesn't cancel a pending tooltip on a right-click, and only
    /// checks the card's bounds (not what covers them) when the delay ends,
    /// so it would otherwise pop up over the context menu.
    pub(in crate::ui) fn video_card(&self, target: &DetailsTarget) -> Option<VideoCard> {
        if self.overlay_open() {
            return None;
        }
        let privacy = &self.config.privacy;
        let date = |secs: u64| music::played_at(i64::try_from(secs).unwrap_or(0));
        let size_of = |path: &Path| {
            std::fs::metadata(path)
                .ok()
                .filter(|m| m.is_file())
                .map(|m| m.len())
        };
        match target {
            DetailsTarget::Film(path) => {
                let film = self.videos.films.iter().find(|f| &f.path == path)?;
                let mut subtitle: Vec<String> =
                    film.year.map(|y| y.to_string()).into_iter().collect();
                subtitle.extend(film.edition.clone());
                let mut stats = Vec::new();
                if privacy.save_recent {
                    match self.recent.entry(path) {
                        None => stats.push((
                            t!("card.played").into(),
                            t!("card.not_watched").into_owned(),
                        )),
                        Some(e) => {
                            if e.plays > 0 {
                                stats.push((t!("card.played").into(), plays_text(e.plays)));
                            }
                            if e.first_played > 0 {
                                stats.push((t!("card.first_watched").into(), date(e.first_played)));
                            }
                            stats.push((t!("card.last_watched").into(), date(e.last_played)));
                            let length =
                                e.watched.map(|w| Duration::from_secs_f64(w.length.max(0.)));
                            let at = e
                                .position
                                .filter(|_| privacy.remember_position)
                                .map(|p| p.to_position().time);
                            if let Some(at) = at {
                                let progress = match length {
                                    Some(l) if at + VIDEO_FINISHED >= l => {
                                        t!("card.finished").into_owned()
                                    }
                                    Some(l) => t!(
                                        "recent.stopped_at_of",
                                        time = short_time(at),
                                        length = short_time(l)
                                    )
                                    .into_owned(),
                                    None => t!("recent.stopped_at_time", time = short_time(at))
                                        .into_owned(),
                                };
                                stats.push((t!("card.progress").into(), progress));
                            }
                            if let Some(l) = length.filter(|l| !l.is_zero()) {
                                stats.push((t!("card.length").into(), short_time(l)));
                            }
                        }
                    }
                }
                let mut file = vec![(
                    if path.is_dir() {
                        t!("card.folder")
                    } else {
                        t!("card.file")
                    }
                    .into(),
                    screenshot::tilde(path),
                )];
                if let Some(bytes) = size_of(path) {
                    file.push((t!("card.size").into(), video_card::size(bytes)));
                }
                if film.added > 0 {
                    file.push((t!("card.added").into(), music::played_at(film.added)));
                }
                Some(VideoCard {
                    title: film.title.clone(),
                    subtitle: subtitle.join(" · "),
                    genres: film.genres.clone(),
                    overview: film.overview.clone(),
                    poster: film.poster.clone(),
                    rating: self.video_ratings.file(&film.path),
                    stats,
                    file,
                })
            }
            DetailsTarget::Show(key) => {
                let show = self.videos.shows.iter().find(|s| &s.override_key == key)?;
                let episodes: Vec<(u32, &crate::videos::Episode)> = show
                    .seasons
                    .iter()
                    .flat_map(|s| s.episodes.iter().map(move |e| (s.number, e)))
                    .collect();
                let mut subtitle: Vec<String> =
                    show.year.map(|y| y.to_string()).into_iter().collect();
                subtitle.push(videos::show_detail(show));
                let mut stats = Vec::new();
                if privacy.save_recent {
                    let played: Vec<(u32, &crate::videos::Episode, &crate::history::RecentEntry)> =
                        episodes
                            .iter()
                            .filter_map(|&(season, e)| {
                                Some((season, e, self.recent.entry(&e.path)?))
                            })
                            .collect();
                    stats.push((
                        t!("card.episodes_played").into(),
                        t!("card.of", done = played.len(), total = episodes.len()).into_owned(),
                    ));
                    let plays: u32 = played.iter().map(|(.., r)| r.plays).sum();
                    if plays > 0 {
                        stats.push((t!("card.played").into(), plays_text(plays)));
                    }
                    if let Some(first) = played
                        .iter()
                        .map(|(.., r)| r.first_played)
                        .filter(|&t| t > 0)
                        .min()
                    {
                        stats.push((t!("card.first_watched").into(), date(first)));
                    }
                    if let Some((season, episode, entry)) =
                        played.iter().max_by_key(|(.., r)| r.last_played)
                    {
                        let mut label = match episode.number {
                            Some(n) => format!("S{season} E{n}"),
                            None => format!("S{season}"),
                        };
                        if let Some(title) = &episode.title {
                            label = format!("{label} · {title}");
                        }
                        stats.push((t!("card.last_episode").into(), label));
                        stats.push((t!("card.last_watched").into(), date(entry.last_played)));
                    }
                }
                let mut file = Vec::new();
                if let Some(folder) = episodes.first().and_then(|(_, e)| e.path.parent()) {
                    file.push((t!("card.folder").into(), screenshot::tilde(folder)));
                }
                let bytes: u64 = episodes.iter().filter_map(|(_, e)| size_of(&e.path)).sum();
                if bytes > 0 {
                    file.push((t!("card.size").into(), video_card::size(bytes)));
                }
                if show.added > 0 {
                    file.push((t!("card.newest_added").into(), music::played_at(show.added)));
                }
                Some(VideoCard {
                    title: show.name.clone(),
                    subtitle: subtitle.join(" · "),
                    genres: show.genres.clone(),
                    overview: show.overview.clone(),
                    poster: show.poster.clone(),
                    rating: self.video_ratings.show(key),
                    stats,
                    file,
                })
            }
        }
    }

    pub(super) fn videos_genre(&self, tab: VideosTab) -> Option<&String> {
        match tab {
            VideosTab::Films => self.films_genre.as_ref(),
            VideosTab::Tv => self.shows_genre.as_ref(),
        }
    }

    pub(in crate::ui) fn set_videos_genre(
        &mut self,
        tab: VideosTab,
        genre: Option<String>,
        cx: &mut Context<Self>,
    ) {
        match tab {
            VideosTab::Films => self.films_genre = genre,
            VideosTab::Tv => self.shows_genre = genre,
        }
        self.open_select = None;
        self.videos_to_top();
        self.videos_inertia.stop();
        cx.notify();
    }

    pub(in crate::ui) fn set_videos_sort(
        &mut self,
        tab: VideosTab,
        sort: VideoSort,
        cx: &mut Context<Self>,
    ) {
        self.update_config(
            |c| match tab {
                VideosTab::Films => c.interface.films_sort = sort,
                VideosTab::Tv => c.interface.shows_sort = sort,
            },
            cx,
        );
        self.videos_to_top();
        self.videos_inertia.stop();
    }

    pub(in crate::ui) fn set_videos_layout(&mut self, layout: MusicLayout, cx: &mut Context<Self>) {
        self.update_config(|c| c.interface.videos_layout = layout, cx);
    }

    /// Opens at the first season.
    pub(in crate::ui) fn open_show(&mut self, key: String, cx: &mut Context<Self>) {
        self.videos_tab = VideosTab::Tv;
        // Start at the top of the page.
        self.videos_show_scroll = gpui::ScrollHandle::new();
        self.videos_show_bar = Default::default();
        self.videos_inertia.stop();
        // Keyed by the name its files use, which "Edit details…" doesn't change, so a renamed show
        // stays open.
        self.videos_show = self
            .videos
            .shows
            .iter()
            .find(|s| s.key == key)
            .map(|s| s.override_key.clone());
        self.videos_season = None;
        cx.notify();
    }

    /// Falls back to the first season.
    pub(in crate::ui) fn open_show_at(
        &mut self,
        key: String,
        season: Option<u32>,
        cx: &mut Context<Self>,
    ) {
        self.open_show(key, cx);
        self.videos_season = season;
    }

    pub(in crate::ui) fn close_show(&mut self, cx: &mut Context<Self>) {
        self.videos_show = None;
        self.videos_inertia.stop();
        cx.notify();
    }

    pub(in crate::ui) fn set_season(&mut self, number: u32, cx: &mut Context<Self>) {
        self.videos_season = Some(number);
        cx.notify();
    }

    /// Resumes where it was left, unless it was finished.
    pub(in crate::ui) fn play_video_file(
        &mut self,
        path: PathBuf,
        resume: Option<PlaybackPosition>,
        cx: &mut Context<Self>,
    ) {
        self.open_recent_source(path, resume, cx);
    }
}
