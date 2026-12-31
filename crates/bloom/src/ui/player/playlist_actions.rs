//! Playlists: opening, playing, naming and editing them.

use super::*;

impl PlayerView {
    pub(in crate::ui) fn set_playlists_tab(&mut self, kind: PlaylistKind, cx: &mut Context<Self>) {
        self.playlists_tab = kind;
        self.playlist_open = None;
        self.playlist_confirm_delete = false;
        cx.notify();
    }

    pub(in crate::ui) fn open_playlist(&mut self, id: u64, cx: &mut Context<Self>) {
        self.playlist_open = Some(id);
        self.playlist_confirm_delete = false;
        cx.notify();
    }

    /// Returns whether a playlist was open.
    pub(in crate::ui) fn close_playlist(&mut self, cx: &mut Context<Self>) -> bool {
        let open = self.playlist_open.is_some()
            && self.sidebar_item == SidebarItem::Playlists
            && self.source.is_none();
        if open {
            self.playlist_open = None;
            self.playlist_confirm_delete = false;
            cx.notify();
        }
        open
    }

    pub(super) fn open_playlist_len(&self) -> usize {
        let Some(id) = self.playlist_open else {
            return 0;
        };
        match self.playlists_tab {
            PlaylistKind::Music => self
                .playlists
                .music
                .iter()
                .find(|p| p.id == id)
                .map_or(0, |p| p.items.len()),
            PlaylistKind::Videos => self
                .playlists
                .videos
                .iter()
                .find(|p| p.id == id)
                .map_or(0, |p| p.items.len()),
        }
    }

    /// Saves off the UI thread.
    pub(super) fn playlists_changed(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self.playlists_path.clone() else {
            return;
        };
        self.playlists_changes += 1;
        let change = self.playlists_changes;
        let written = self.playlists_written.clone();
        let text = self.playlists.to_text();
        cx.background_executor()
            .spawn(async move {
                let mut last = written.lock().unwrap_or_else(|e| e.into_inner());
                if *last < change {
                    playlists::save_text(&path, &text);
                    *last = change;
                }
            })
            .detach();
    }

    /// Starts at item `index` and queues the rest the way an album would. Items whose files have
    /// gone are skipped.
    pub(in crate::ui) fn play_playlist(&mut self, id: u64, index: usize, cx: &mut Context<Self>) {
        let choice = match self.playlists_tab {
            PlaylistKind::Music => {
                let Some(list) = self.playlists.music.iter().find(|p| p.id == id) else {
                    return;
                };
                let songs: Vec<SongChoice> = list
                    .items
                    .iter()
                    .skip(index)
                    .filter(|s| s.path.exists())
                    .enumerate()
                    .map(|(i, saved)| {
                        let mut song = SongChoice::from_saved(saved.clone());
                        // Mark the rest as album-style followers, so choosing another album or
                        // playlist replaces them.
                        song.from_album = i > 0;
                        song
                    })
                    .collect();
                (!songs.is_empty()).then_some(PlayChoice::Songs(songs))
            }
            PlaylistKind::Videos => {
                let Some(list) = self.playlists.videos.iter().find(|p| p.id == id) else {
                    return;
                };
                let progress = self.video_progress();
                let videos: Vec<VideoChoice> = list
                    .items
                    .iter()
                    .skip(index)
                    .filter(|v| v.path.exists())
                    .enumerate()
                    .map(|(i, v)| VideoChoice {
                        path: v.path.clone(),
                        // The first video resumes where it was left, as it would from the Videos
                        // page.
                        start: progress
                            .get(&v.path)
                            .and_then(|p| p.resume)
                            .filter(|_| i == 0)
                            .map_or(StartMode::FirstPlay, StartMode::Resume),
                        title: v.title.clone(),
                        from_playlist: i > 0,
                    })
                    .collect();
                (!videos.is_empty()).then_some(PlayChoice::Videos(videos))
            }
        };
        let Some(choice) = choice else {
            self.show_notice(t!("playlists.missing"), cx);
            return;
        };
        let playing = if choice.is_song() {
            self.song.is_some()
        } else {
            self.source.is_some()
        };
        if playing {
            self.choose_while_playing(choice, cx);
        } else {
            self.play_choice(choice, cx);
        }
    }

    pub(in crate::ui) fn play_open_playlist(&mut self, index: usize, cx: &mut Context<Self>) {
        if let Some(id) = self.playlist_open {
            self.play_playlist(id, index, cx);
        }
    }

    /// Lists the playlists `items` could be added to.
    pub(in crate::ui) fn open_playlist_picker(
        &mut self,
        items: NewItems,
        at: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        self.song_menu = None;
        self.video_item_menu = None;
        self.playlist_item_menu = None;
        self.video_menu = None;
        self.playlist_picker = Some(PlaylistPicker { at, items });
        cx.notify();
    }

    pub(in crate::ui) fn close_playlist_picker(&mut self, cx: &mut Context<Self>) {
        self.playlist_picker = None;
        cx.notify();
    }

    /// Adds whatever the picker was opened for.
    pub(in crate::ui) fn add_to_playlist(&mut self, id: u64, cx: &mut Context<Self>) {
        if let Some(picker) = self.playlist_picker.take() {
            self.put_in_playlist(picker.items, id, cx);
        }
    }

    /// Shows a notice saying how many went in.
    pub(super) fn put_in_playlist(&mut self, items: NewItems, id: u64, cx: &mut Context<Self>) {
        let offered = items.len();
        let Some((added, name)) = items.add_to(&mut self.playlists, id) else {
            return;
        };
        let notice = match added {
            0 => t!("playlists.already_in", name = name),
            1 if offered == 1 => t!("playlists.added", name = name),
            n => t!("playlists.added_n", count = n, name = name),
        };
        self.show_notice(notice, cx);
        if added > 0 {
            self.playlists_changed(cx);
        }
        cx.notify();
    }

    /// Asks for a name first; `items`, if any, go in once it exists.
    pub(in crate::ui) fn open_new_playlist(
        &mut self,
        kind: PlaylistKind,
        items: Option<NewItems>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        self.playlist_name = Some(NameDialog {
            naming: Naming::New { kind, items },
            input: String::new(),
            field: TextField::default(),
            focus,
        });
        cx.notify();
    }

    pub(in crate::ui) fn open_rename_playlist(
        &mut self,
        kind: PlaylistKind,
        id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(name) = self.playlists.name(kind, id) else {
            return;
        };
        let input = name.to_string();
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        // Selected, so typing replaces it.
        let mut field = TextField::default();
        field.select_all(&input);
        self.playlist_name = Some(NameDialog {
            naming: Naming::Rename { kind, id },
            field,
            input,
            focus,
        });
        cx.notify();
    }

    pub(in crate::ui) fn playlist_name_parts(&mut self) -> Option<(&mut TextField, &str)> {
        self.playlist_name
            .as_mut()
            .map(|d| (&mut d.field, d.input.as_str()))
    }

    pub(in crate::ui) fn close_playlist_name(&mut self, cx: &mut Context<Self>) {
        self.playlist_name = None;
        self.refocus_player = true;
        cx.notify();
    }

    pub(in crate::ui) fn playlist_name_key(
        &mut self,
        ev: &gpui::KeyDownEvent,
        cx: &mut Context<Self>,
    ) {
        let Some(dialog) = &mut self.playlist_name else {
            return;
        };
        match dialog.key(ev, cx) {
            Some(true) => self.submit_playlist_name(cx),
            Some(false) => {}
            None => return, // not ours (e.g. Esc closes the dialog)
        }
        cx.stop_propagation();
        cx.notify();
    }

    /// Creates or renames, depending on how the dialog was opened.
    pub(in crate::ui) fn submit_playlist_name(&mut self, cx: &mut Context<Self>) {
        let Some(name) = self.playlist_name.as_ref().and_then(NameDialog::name) else {
            return;
        };
        let Some(dialog) = self.playlist_name.take() else {
            return;
        };
        self.refocus_player = true;
        match dialog.naming {
            Naming::New { kind, items } => {
                let id = match kind {
                    PlaylistKind::Music => self.playlists.new_music(name),
                    PlaylistKind::Videos => self.playlists.new_videos(name),
                };
                self.playlists_changed(cx);
                match items {
                    Some(items) => self.put_in_playlist(items, id, cx),
                    // Created from the Playlists page, so open it there.
                    None => {
                        self.playlists_tab = kind;
                        self.playlist_open = Some(id);
                    }
                }
            }
            Naming::Rename { kind, id } => {
                self.playlists.rename(kind, id, name);
                self.playlists_changed(cx);
            }
        }
        cx.notify();
    }

    /// `asking` is false when the confirmation is cancelled.
    pub(in crate::ui) fn ask_delete_playlist(&mut self, asking: bool, cx: &mut Context<Self>) {
        self.playlist_confirm_delete = asking;
        cx.notify();
    }

    pub(in crate::ui) fn delete_playlist(&mut self, id: u64, cx: &mut Context<Self>) {
        self.playlists.delete(self.playlists_tab, id);
        self.playlist_open = None;
        self.playlist_confirm_delete = false;
        self.playlists_changed(cx);
        cx.notify();
    }

    pub(in crate::ui) fn open_playlist_item_menu(
        &mut self,
        index: usize,
        at: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        self.playlist_item_menu = Some(PlaylistItemMenu { at, index });
        self.video_menu = None;
        self.quick_menu = None;
        cx.notify();
    }

    pub(in crate::ui) fn close_playlist_item_menu(&mut self, cx: &mut Context<Self>) {
        self.playlist_item_menu = None;
        cx.notify();
    }

    pub(in crate::ui) fn shift_playlist_item(
        &mut self,
        index: usize,
        by: isize,
        cx: &mut Context<Self>,
    ) {
        if let Some(id) = self.playlist_open {
            self.playlists.shift(self.playlists_tab, id, index, by);
            self.playlists_changed(cx);
            cx.notify();
        }
    }

    pub(in crate::ui) fn remove_playlist_item(&mut self, index: usize, cx: &mut Context<Self>) {
        if let Some(id) = self.playlist_open {
            self.playlists.remove(self.playlists_tab, id, index);
            self.playlists_changed(cx);
            cx.notify();
        }
    }

    pub(in crate::ui) fn open_picker_for_playlist_item(
        &mut self,
        index: usize,
        at: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        let Some(id) = self.playlist_open else {
            return;
        };
        let items = match self.playlists_tab {
            PlaylistKind::Music => self
                .playlists
                .music
                .iter()
                .find(|p| p.id == id)
                .and_then(|p| p.items.get(index).cloned())
                .map(|s| NewItems::Songs(vec![s])),
            PlaylistKind::Videos => self
                .playlists
                .videos
                .iter()
                .find(|p| p.id == id)
                .and_then(|p| p.items.get(index).cloned())
                .map(|v| NewItems::Videos(vec![v])),
        };
        if let Some(items) = items {
            self.open_playlist_picker(items, at, cx);
        }
    }
}
