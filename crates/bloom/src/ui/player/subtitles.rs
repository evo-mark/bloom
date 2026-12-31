//! Subtitles: choosing and remembering tracks, external subtitle files and OpenSubtitles.

use super::*;

impl PlayerView {
    /// Maps a subtitle pick onto the disc's operation mask: turning subtitles on or off, switching
    /// track, or nothing at all.
    pub(super) fn subtitle_uo(&self, pick: SubtitlePick) -> Option<Uo> {
        let disc_on = self.nav.pg_enabled && !self.external_active;
        match pick {
            SubtitlePick::Off | SubtitlePick::External => disc_on.then_some(Uo::PgEnableDisable),
            SubtitlePick::Disc(_) if !disc_on => Some(Uo::PgEnableDisable),
            SubtitlePick::Disc(n) => (self.nav.pg_stream != Some(n)).then_some(Uo::PgChange),
        }
    }

    pub(in crate::ui) fn subtitle_choices(&self) -> Vec<SubtitleChoice> {
        let disc_on = self.nav.pg_enabled && !self.external_active;
        let allowed = |pick| {
            self.subtitle_uo(pick)
                .is_none_or(|uo| !self.disc_blocked().blocks(uo))
        };
        let mut choices = vec![SubtitleChoice {
            label: t!("common.off").into(),
            detail: None,
            checked: !disc_on && !self.external_active,
            pick: SubtitlePick::Off,
            enabled: allowed(SubtitlePick::Off),
        }];
        choices.extend(self.streams.subtitles.iter().map(|t| SubtitleChoice {
            label: language_name(&t.language).into(),
            // Same-language tracks in a file are told apart by their own names.
            detail: Some(match &t.title {
                Some(title) => format!("#{} · {title}", t.number).into(),
                None if t.text && !self.playing_file() => {
                    format!("#{} · {}", t.number, t!("media.text")).into()
                }
                None => format!("#{}", t.number).into(),
            }),
            checked: disc_on && self.nav.pg_stream == Some(t.number),
            pick: SubtitlePick::Disc(t.number),
            enabled: allowed(SubtitlePick::Disc(t.number)),
        }));
        if let Some(ext) = &self.external_subs {
            choices.push(SubtitleChoice {
                label: ext.name.clone().into(),
                detail: Some(t!("media.file").into()),
                checked: self.external_active,
                pick: SubtitlePick::External,
                enabled: allowed(SubtitlePick::External),
            });
        }
        choices
    }

    pub(in crate::ui) fn pick_subtitle(&mut self, pick: SubtitlePick, cx: &mut Context<Self>) {
        // Commands are ignored while a popover is open, so close it first.
        self.close_media_menu(cx);
        if let Some(uo) = self.subtitle_uo(pick).filter(|&uo| self.blocked.blocks(uo))
            && self.refused(uo, cx)
        {
            return;
        }
        // Only one source shows at a time: picking an external file hides the disc's subtitles.
        let (disc, external) = match pick {
            SubtitlePick::Off => (None, false),
            SubtitlePick::Disc(n) => (Some(n), false),
            SubtitlePick::External => (None, self.external_subs.is_some()),
        };
        self.external_active = external;
        self.send(Command::SelectSubtitle(disc));
        let saved = match pick {
            SubtitlePick::Off => Some(SavedSubtitles::Off),
            SubtitlePick::Disc(n) => {
                self.streams
                    .subtitles
                    .iter()
                    .find(|t| t.number == n)
                    .map(|t| SavedSubtitles::Disc {
                        number: n,
                        language: t.language.clone(),
                    })
            }
            SubtitlePick::External => self.external_file_choice(),
        };
        if let Some(saved) = saved {
            self.remember_subtitles(saved);
        }
        cx.notify();
    }

    /// Wraps round after the last track.
    pub(super) fn cycle_audio(&mut self, cx: &mut Context<Self>) {
        self.cycled_audio = None;
        if self.source.is_none() || self.overlay_open() {
            return;
        }
        let choices = self.audio_choices();
        let current = choices.iter().position(|c| c.checked).unwrap_or(0);
        let next = (1..choices.len())
            .map(|step| &choices[(current + step) % choices.len()])
            .find(|c| c.enabled);
        let Some(next) = next else {
            // There's only one track; the toast says so.
            self.cycled_audio = Some((t!("toast.no_other_audio").into(), Instant::now()));
            return;
        };
        let name: SharedString = t!(
            "toast.audio",
            name = format!("{} ({})", next.label, next.detail)
        )
        .into();
        let number = next.number;
        self.pick_audio(number, cx);
        self.cycled_audio = Some((name, Instant::now()));
    }

    /// Goes through whatever the disc allows: off, each track, then a subtitle file, wrapping
    /// round.
    pub(super) fn cycle_subtitles(&mut self, cx: &mut Context<Self>) {
        // If this press comes before the engine confirmed the last one, carry on from what we chose
        // then.
        let recent = self.cycled_subtitles_recent();
        self.cycled_subtitles = None;
        if self.source.is_none() || self.overlay_open() {
            return;
        }
        let choices = self.subtitle_choices();
        let current = match &recent {
            Some(pick) => choices.iter().position(|c| c.pick == *pick),
            None => choices.iter().position(|c| c.checked),
        }
        .unwrap_or(0);
        let Some(next) = (1..choices.len())
            .map(|step| &choices[(current + step) % choices.len()])
            .find(|c| c.enabled)
        else {
            // Nothing else to switch to; the toast says so.
            self.cycled_subtitles = Some((
                choices.get(current).map_or(SubtitlePick::Off, |c| c.pick),
                t!("toast.no_subtitles").into(),
                Instant::now(),
            ));
            return;
        };
        let name: SharedString = match next.pick {
            SubtitlePick::Off => t!("toast.subtitles_off").into(),
            _ => match &next.detail {
                Some(detail) => t!(
                    "toast.subtitles",
                    name = format!("{} ({detail})", next.label)
                ),
                None => t!("toast.subtitles", name = next.label),
            }
            .into(),
        };
        let pick = next.pick;
        self.pick_subtitle(pick, cx);
        self.cycled_subtitles = Some((pick, name, Instant::now()));
    }

    /// Only counts if it was a moment ago.
    pub(super) fn cycled_subtitles_recent(&self) -> Option<SubtitlePick> {
        self.cycled_subtitles
            .as_ref()
            .filter(|(_, _, at)| at.elapsed() < Duration::from_secs(2))
            .map(|(pick, _, _)| *pick)
    }

    pub(super) fn external_file_choice(&self) -> Option<SavedSubtitles> {
        let path = self.external_subs.as_ref()?.path.clone()?;
        Some(SavedSubtitles::File { path })
    }

    /// Stored with the recent entry so it comes back on resume.
    pub(super) fn remember_subtitles(&mut self, saved: SavedSubtitles) {
        if let Some(source) = self.source.clone().filter(|s| self.remembers_choices(s)) {
            tracing::debug!(?saved, "subtitle choice remembered");
            self.recent.set_subtitles(&source, saved);
            self.save_session();
        }
    }

    /// A saved subtitle file is reloaded straight away. A disc track choice has to wait until the
    /// disc reports its tracks.
    pub(super) fn restore_subtitles(&mut self, source: &Path, cx: &mut Context<Self>) {
        let Some(saved) = self.recent.subtitles(source).cloned() else {
            return;
        };
        tracing::info!(?saved, "restoring subtitles");
        match saved {
            SavedSubtitles::File { path } => {
                let encoding = self.config.subtitles.file_encoding();
                let load = cx
                    .background_executor()
                    .spawn(async move { ExternalSubtitles::load(&path, encoding) });
                cx.spawn(async move |this, cx| {
                    let loaded = load.await;
                    let _ = this.update(cx, |view, cx| {
                        match loaded {
                            Ok(subs) => {
                                view.external_subs = Some(subs);
                                view.external_active = true;
                                view.send(Command::SelectSubtitle(None));
                            }
                            Err(e) => tracing::warn!(error = %e, "saved subtitle file unavailable"),
                        }
                        cx.notify();
                    });
                })
                .detach();
            }
            other => self.pending_subtitles = Some(other),
        }
    }

    /// Needs "Find subtitle files" on, and only adds the file to the menu. It's shown straight away
    /// only if `may_show` is set, subtitles show by default, and it's in a wanted language.
    pub(super) fn find_subtitles_beside(
        &mut self,
        source: &Path,
        may_show: bool,
        cx: &mut Context<Self>,
    ) {
        let subtitles = &self.config.subtitles;
        let languages = subtitles.languages();
        let encoding = subtitles.file_encoding();
        let show = may_show && subtitles.show_by_default;
        let video = source.to_path_buf();
        let load = cx.background_executor().spawn(async move {
            let found = crate::subtitles::find_beside(&video, &languages)?;
            match ExternalSubtitles::load(&found.path, encoding) {
                Ok(subs) => Some((subs, found.wanted)),
                Err(e) => {
                    tracing::warn!(error = %e, "subtitle file beside the video unreadable");
                    None
                }
            }
        });
        let source = source.to_path_buf();
        cx.spawn(async move |this, cx| {
            let Some((subs, wanted)) = load.await else {
                return;
            };
            let _ = this.update(cx, |view, cx| {
                // Give up if playback moved on or the user chose a file in the meantime.
                if view.source.as_deref() != Some(source.as_path()) || view.external_subs.is_some()
                {
                    return;
                }
                tracing::info!(file = %subs.name, wanted, "subtitle file found beside the video");
                view.external_subs = Some(subs);
                if show && wanted {
                    view.external_active = true;
                    view.send(Command::SelectSubtitle(None));
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Keeps the same stream number if its language still matches, otherwise picks the first track
    /// in that language.
    pub(super) fn apply_pending_subtitles(&mut self) {
        let Some(saved) = self.pending_subtitles.take() else {
            return;
        };
        let number = match &saved {
            SavedSubtitles::Disc { number, language } => self
                .streams
                .subtitles
                .iter()
                .find(|t| t.number == *number && &t.language == language)
                .or_else(|| {
                    self.streams
                        .subtitles
                        .iter()
                        .find(|t| &t.language == language)
                })
                .map(|t| t.number),
            _ => None,
        };
        tracing::info!(?saved, ?number, "applying saved subtitles");
        self.send_engine(Command::SelectSubtitle(number));
    }

    pub(in crate::ui) fn add_external_subtitles(&mut self, cx: &mut Context<Self>) {
        self.close_media_menu(cx);
        let paths = cx.prompt_for_paths(PathPromptOptions {
            starting_directory: None,
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(t!("media.add_subtitles_prompt").into()),
        });
        let encoding = self.config.subtitles.file_encoding();
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = paths.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let loaded = ExternalSubtitles::load(&path, encoding);
            let _ = this.update(cx, |view, cx| {
                match loaded {
                    Ok(subs) => {
                        tracing::info!(file = %subs.name, "external subtitles loaded");
                        view.external_subs = Some(subs);
                        view.external_active = true;
                        view.send(Command::SelectSubtitle(None));
                        if let Some(saved) = view.external_file_choice() {
                            view.remember_subtitles(saved);
                        }
                    }
                    Err(e) => view.error = Some(t!("error.load_subtitles", error = e).into()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Pre-filled with the disc's title.
    pub(in crate::ui) fn open_opensubtitles(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_media_menu(cx);
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let language = self
            .config
            .subtitles
            .languages()
            .first()
            .and_then(|l| os_api::search_language(l))
            .map(|code| (code, language_name(code)));
        let has_key = self.config.opensubtitles.api_key().is_some();
        let query = if self.source.is_some() {
            self.now_playing_title()
        } else {
            String::new()
        };
        // The guess from the file name is selected, so typing replaces it.
        let mut field = TextField::default();
        field.select_all(&query);
        self.os_search = Some(SearchState {
            query,
            field,
            focus,
            language_only: language.is_some(),
            language,
            status: if has_key {
                SearchStatus::Idle
            } else {
                SearchStatus::NoKey
            },
            results: Vec::new(),
            searched: false,
            task: None,
        });
        if has_key
            && self
                .os_search
                .as_ref()
                .is_some_and(|s| !s.query.trim().is_empty())
        {
            self.opensubtitles_search(cx);
        }
        cx.notify();
    }

    pub(in crate::ui) fn close_opensubtitles(&mut self, cx: &mut Context<Self>) {
        self.os_search = None; // drops any running request's UI update
        self.refocus_player = true;
        cx.notify();
    }

    pub(in crate::ui) fn opensubtitles_key(
        &mut self,
        ev: &gpui::KeyDownEvent,
        cx: &mut Context<Self>,
    ) {
        let Some(state) = &mut self.os_search else {
            return;
        };
        match state.field.key(&mut state.query, ev, cx) {
            Edit::Submit => self.opensubtitles_search(cx),
            Edit::Changed | Edit::Moved => {}
            Edit::Ignored => return, // not ours (e.g. Esc closes the dialog)
        }
        cx.stop_propagation();
        cx.notify();
    }

    pub(in crate::ui) fn opensubtitles_parts(&mut self) -> Option<(&mut TextField, &str)> {
        self.os_search
            .as_mut()
            .map(|s| (&mut s.field, s.query.as_str()))
    }

    pub(in crate::ui) fn opensubtitles_toggle_language(&mut self, cx: &mut Context<Self>) {
        if let Some(state) = &mut self.os_search {
            state.language_only = !state.language_only;
        }
        self.opensubtitles_search(cx);
    }

    pub(in crate::ui) fn opensubtitles_search(&mut self, cx: &mut Context<Self>) {
        let Some(key) = self.config.opensubtitles.api_key() else {
            return;
        };
        let Some(state) = &mut self.os_search else {
            return;
        };
        let query = state.query.trim().to_string();
        if query.is_empty() {
            return;
        }
        let languages: Vec<&'static str> = state
            .language
            .as_ref()
            .filter(|_| state.language_only)
            .map(|(code, _)| vec![*code])
            .unwrap_or_default();
        state.status = SearchStatus::Searching;
        let request = cx
            .background_executor()
            .spawn(async move { OpenSubtitles::new(key).search(&query, &languages) });
        state.task = Some(cx.spawn(async move |this, cx| {
            let result = request.await;
            let _ = this.update(cx, |view, cx| {
                let Some(state) = &mut view.os_search else {
                    return;
                };
                state.searched = true;
                match result {
                    Ok(results) => {
                        state.results = results;
                        state.status = SearchStatus::Idle;
                    }
                    Err(e) => state.status = SearchStatus::Error(e),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    pub(in crate::ui) fn opensubtitles_pick(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(key) = self.config.opensubtitles.api_key() else {
            return;
        };
        let encoding = self.config.subtitles.file_encoding();
        let Some(state) = &mut self.os_search else {
            return;
        };
        let Some(result) = state.results.get(index).cloned() else {
            return;
        };
        state.status = SearchStatus::Downloading(result.file_name.clone());
        let request = cx.background_executor().spawn(async move {
            let file = OpenSubtitles::new(key).download(result.file_id)?;
            tracing::info!(file = %file.file_name, remaining = ?file.remaining, "subtitle downloaded");
            // Cached so a resumed session can reload it without downloading again.
            ExternalSubtitles::save_to_cache(&file.file_name, &file.bytes, encoding)
        });
        state.task = Some(cx.spawn(async move |this, cx| {
            let result = request.await;
            let _ = this.update(cx, |view, cx| {
                match result {
                    Ok(subs) => {
                        view.external_subs = Some(subs);
                        view.external_active = true;
                        view.close_opensubtitles(cx);
                        view.send(Command::SelectSubtitle(None));
                        if let Some(saved) = view.external_file_choice() {
                            view.remember_subtitles(saved);
                        }
                    }
                    Err(e) => {
                        if let Some(state) = &mut view.os_search {
                            state.status = SearchStatus::Error(e);
                        }
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// Covers subtitle files and a file's own text tracks. `lift` raises the text clear of the
    /// controller; styling comes from Settings → Subtitles.
    pub(super) fn external_cue(&self, frame_h: f32, lift: f32) -> Option<impl IntoElement + use<>> {
        let text = if self.external_active {
            self.external_subs
                .as_ref()?
                .text_at(self.subtitle_time()?)?
        } else {
            self.file_subs
                .at(self.file_subtitle_stream()?, self.subtitle_time()?)
                .text?
        };
        Some(subtitle_text::cue(
            &text,
            &self.config.subtitles,
            frame_h,
            lift,
        ))
    }

    /// Index of the stream, or `None` if none is showing.
    pub(super) fn file_subtitle_stream(&self) -> Option<usize> {
        if self.external_active || !self.nav.pg_enabled || !self.playing_file() {
            return None;
        }
        let n = self.nav.pg_stream?;
        let track = self.streams.subtitles.iter().find(|t| t.number == n)?;
        Some(usize::from(track.pid))
    }

    /// `place` is in the coordinates of the visible part of the picture, which is `within` tall.
    pub(super) fn file_subtitle_pictures(
        &self,
        place: framing::Rect,
        lift: f32,
        within: f32,
    ) -> Vec<impl IntoElement + use<>> {
        let Some((stream, t)) = self.file_subtitle_stream().zip(self.subtitle_time()) else {
            return Vec::new();
        };
        let Some(((cw, ch), parts)) = self.file_subs.at(stream, t).pictures else {
            return Vec::new();
        };
        let (sx, sy) = (place.w / cw.max(1.0), place.h / ch.max(1.0));
        parts
            .iter()
            .map(|p| {
                let (w, h) = (p.w * sx, p.h * sy);
                // Keep it inside the visible part (cropping can remove a bar) and above the
                // controller.
                let y = (place.y + p.y * sy).min(within - h).max(0.0) - lift;
                img(p.image.clone())
                    .absolute()
                    .left(px(place.x + p.x * sx))
                    .top(px(y))
                    .w(px(w))
                    .h(px(h))
            })
            .collect()
    }
}
