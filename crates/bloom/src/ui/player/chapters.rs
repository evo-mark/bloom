//! Chapters: moving between them, and the user's own added and renamed chapters.

use super::*;

impl PlayerView {
    pub(in crate::ui) fn next_chapter(&mut self, cx: &mut Context<Self>) {
        if self.song.is_some() {
            // During a song, Next Chapter means the next song. With nothing queued, playback ends.
            self.play_next_song(cx);
            return;
        }
        if self.refused(Uo::SkipToNextPoint, cx) {
            return;
        }
        if self.has_added_chapters() {
            // The engine only knows the video's own chapters, so added ones have to be handled
            // here.
            let now = self.title_time().unwrap_or_default();
            let next = self.playlist.as_ref().and_then(|p| {
                p.chapters
                    .iter()
                    .copied()
                    .find(|&c| c > now + CHAPTER_SLACK)
            });
            if let Some(next) = next {
                self.seek_to(next, cx);
            }
        } else {
            self.send(Command::NextChapter);
        }
        self.controls_activity(cx);
    }

    /// Includes added chapters and any names given to them, plus which one is playing.
    pub(super) fn chapter_choices(&self) -> (Vec<ChapterChoice>, Option<usize>) {
        let Some(info) = &self.playlist else {
            return (Vec::new(), None);
        };
        let added = self.added_chapters();
        let chapters = info
            .chapters
            .iter()
            .map(|&start| ChapterChoice {
                start,
                added: user_chapters::added_at(&added, start).map(|c| c.name.clone()),
            })
            .collect();
        let current = self
            .title_time()
            .and_then(|t| controls::chapter_at(&info.chapters, t))
            .map(|n| n - 1);
        (chapters, current)
    }

    /// A file is keyed by its contents (once read), so moving or renaming it keeps its chapters. A
    /// disc is keyed by its identity; discs that can't be told apart can't have added chapters.
    pub(super) fn chapter_key(&self) -> Option<String> {
        let source = self.source.as_deref()?;
        if self.playing_file() {
            let (path, fingerprint) = self.file_fingerprint.as_ref()?;
            return (path == source).then(|| user_chapters::file_key(fingerprint));
        }
        self.disc
            .as_ref()
            .and_then(|d| d.key())
            .map(|k| user_chapters::disc_key(&k))
    }

    /// Runs in the background. Chapters stored under the file's path by older versions are moved
    /// over to the fingerprint.
    pub(super) fn fingerprint_file(&mut self, source: &Path, cx: &mut Context<Self>) {
        self.file_fingerprint = None;
        let path = source.to_path_buf();
        let reading = cx.background_executor().spawn({
            let path = path.clone();
            async move { user_chapters::fingerprint(&path) }
        });
        cx.spawn(async move |this, cx| {
            let read = reading.await;
            let _ = this.update(cx, |view, cx| {
                if view.source.as_deref() != Some(path.as_path()) {
                    return; // something else is playing now
                }
                match read {
                    Ok(fingerprint) => {
                        let key = user_chapters::file_key(&fingerprint);
                        let old = user_chapters::legacy_file_key(&path);
                        if view.user_chapters.rekey(&old, &key)
                            && let Some(store) = &view.user_chapters_path
                        {
                            view.user_chapters.save(store);
                        }
                        view.file_fingerprint = Some((path, fingerprint));
                        view.merge_user_chapters();
                        cx.notify();
                    }
                    Err(e) => {
                        tracing::warn!(error = %e, file = %path.display(), "can't read the file for its chapters");
                    }
                }
            });
        })
        .detach();
    }

    pub(super) fn added_chapters(&self) -> Vec<UserChapter> {
        match (self.chapter_key(), &self.playlist) {
            (Some(key), Some(info)) => self.user_chapters.get(&key, info.playlist),
            _ => Vec::new(),
        }
    }

    pub(super) fn has_added_chapters(&self) -> bool {
        !self.added_chapters().is_empty()
    }

    pub(super) fn merge_user_chapters(&mut self) {
        let added = self.added_chapters();
        if let Some(info) = &mut self.playlist {
            info.chapters = user_chapters::merge(&self.own_chapters, &added);
        }
    }

    /// Requires a playing title that Bloom can identify.
    pub(super) fn can_add_chapter(&self) -> bool {
        self.song.is_none()
            && self.playlist.is_some()
            && self.title_time().is_some()
            && !self.in_menu()
            && self.chapter_key().is_some()
    }

    /// The chapter starts at the moment the dialog opens, not when the name has been typed.
    pub(in crate::ui) fn open_add_chapter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_add_chapter() {
            return;
        }
        let Some(at) = self.title_time() else {
            return;
        };
        // There's already a chapter of the video's own here.
        if self
            .own_chapters
            .iter()
            .any(|&c| c.abs_diff(at) < CHAPTER_SLACK)
        {
            return;
        }
        // Its number reflects where it will sit among the others.
        let number = self
            .playlist
            .as_ref()
            .map_or(0, |p| p.chapters.iter().filter(|&&c| c < at).count())
            + 1;
        self.open_chapter_dialog(ChapterNaming::Add, at, String::new(), number, window, cx);
    }

    pub(in crate::ui) fn open_rename_chapter(
        &mut self,
        at: Duration,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let added = self.added_chapters();
        let Some(chapter) = user_chapters::added_at(&added, at) else {
            return;
        };
        let (at, input) = (chapter.at, chapter.name.clone().unwrap_or_default());
        let number = self
            .playlist
            .as_ref()
            .and_then(|p| p.chapters.iter().position(|&c| c == at))
            .map_or(1, |i| i + 1);
        self.open_chapter_dialog(ChapterNaming::Rename, at, input, number, window, cx);
    }

    pub(super) fn open_chapter_dialog(
        &mut self,
        naming: ChapterNaming,
        at: Duration,
        input: String,
        number: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        // A name being changed is selected, so typing replaces it.
        let mut field = TextField::default();
        field.select_all(&input);
        self.chapter_dialog = Some(ChapterDialog {
            naming,
            at,
            field,
            input,
            numbered: t!("controls.chapter", chapter = number).into(),
            focus,
        });
        cx.notify();
    }

    pub(in crate::ui) fn chapter_name_parts(&mut self) -> Option<(&mut TextField, &str)> {
        self.chapter_dialog
            .as_mut()
            .map(|d| (&mut d.field, d.input.as_str()))
    }

    pub(in crate::ui) fn close_chapter_dialog(&mut self, cx: &mut Context<Self>) {
        self.chapter_dialog = None;
        self.refocus_player = true;
        cx.notify();
    }

    pub(in crate::ui) fn chapter_dialog_key(
        &mut self,
        ev: &gpui::KeyDownEvent,
        cx: &mut Context<Self>,
    ) {
        let Some(dialog) = &mut self.chapter_dialog else {
            return;
        };
        match dialog.key(ev, cx) {
            DialogKey::Submit => self.submit_chapter_dialog(cx),
            DialogKey::Close => self.close_chapter_dialog(cx),
            DialogKey::Edited => {}
            DialogKey::Ignored => return,
        }
        cx.stop_propagation();
        cx.notify();
    }

    /// An empty name leaves the chapter numbered.
    pub(in crate::ui) fn submit_chapter_dialog(&mut self, cx: &mut Context<Self>) {
        let Some(dialog) = self.chapter_dialog.take() else {
            return;
        };
        self.refocus_player = true;
        let (Some(key), Some(playlist)) = (
            self.chapter_key(),
            self.playlist.as_ref().map(|p| p.playlist),
        ) else {
            cx.notify();
            return;
        };
        let name = dialog.name();
        let changed = match dialog.naming {
            ChapterNaming::Add => self.user_chapters.add(&key, playlist, dialog.at, name),
            ChapterNaming::Rename => self.user_chapters.rename(&key, playlist, dialog.at, name),
        };
        if changed {
            tracing::info!(at = ?dialog.at, naming = ?dialog.naming, "chapter saved");
            self.chapters_changed();
        }
        cx.notify();
    }

    pub(in crate::ui) fn remove_chapter(&mut self, at: Duration, cx: &mut Context<Self>) {
        let (Some(key), Some(playlist)) = (
            self.chapter_key(),
            self.playlist.as_ref().map(|p| p.playlist),
        ) else {
            return;
        };
        if self.user_chapters.remove(&key, playlist, at) {
            tracing::info!(?at, "chapter removed");
            self.chapters_changed();
        }
        cx.notify();
    }

    pub(in crate::ui) fn go_to_chapter(&mut self, at: Duration, cx: &mut Context<Self>) {
        self.seek_to(at, cx);
        self.controls_activity(cx);
    }

    pub(super) fn chapters_changed(&mut self) {
        self.merge_user_chapters();
        if let Some(path) = &self.user_chapters_path {
            self.user_chapters.save(path);
        }
    }
}
