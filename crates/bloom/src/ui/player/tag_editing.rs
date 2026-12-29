//! The tag editor: editing one or many songs' tags and saving them.

use super::*;

impl PlayerView {
    /// The dialog opens immediately and fills in once the tags have been read off the UI thread.
    pub(in crate::ui) fn open_tag_editor(
        &mut self,
        song: SongChoice,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_tag_editor_many(vec![song], window, cx);
    }

    /// Same as [`Self::open_tag_editor`], but waits for every file's tags.
    pub(in crate::ui) fn open_tag_editor_many(
        &mut self,
        songs: Vec<SongChoice>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if songs.is_empty() {
            return;
        }
        let focus: [FocusHandle; Field::ALL.len()] = std::array::from_fn(|_| cx.focus_handle());
        let paths: Vec<PathBuf> = songs.iter().map(|s| s.track.path.clone()).collect();
        let title = match songs.as_slice() {
            [one] => one.track.title.clone(),
            many => t!("files.n_songs", count = many.len()).into_owned(),
        };
        let editor = TagEditor {
            paths: paths.clone(),
            title,
            before: None,
            values: Tags::default(),
            mixed: Default::default(),
            touched: Default::default(),
            focus,
            fields: Default::default(),
            status: TagStatus::Reading,
        };
        if let Some(&first) = editor.shown().first() {
            window.focus(&editor.focus[first], cx);
        }
        self.tag_editor = Some(editor);
        cx.notify();
        let reading = cx.background_executor().spawn({
            let paths = paths.clone();
            async move {
                paths
                    .iter()
                    .map(|p| tags::read(p).map_err(|e| (p.clone(), e)))
                    .collect::<Result<Vec<Tags>, _>>()
            }
        });
        cx.spawn(async move |this, cx| {
            let read = reading.await;
            let _ = this.update(cx, |view, cx| {
                // Only fill it in if the dialog is still open for the same files.
                let Some(editor) = view.tag_editor.as_mut().filter(|e| e.paths == paths) else {
                    return;
                };
                match read {
                    Ok(tags) => editor.read(tags),
                    Err((path, e)) => {
                        tracing::warn!(error = %e, file = %path.display(), "can't read tags");
                        let e = if paths.len() > 1 {
                            let name = path.file_name().unwrap_or_default().to_string_lossy();
                            format!("{name}: {e}")
                        } else {
                            e
                        };
                        editor.status = TagStatus::CantRead(e);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(in crate::ui) fn close_tag_editor(&mut self, cx: &mut Context<Self>) {
        self.tag_editor = None;
        self.refocus_player = true;
        cx.notify();
    }

    /// Focuses the field and places the cursor. Shift, double and triple clicks select instead.
    pub(in crate::ui) fn tag_field_mouse_down(
        &mut self,
        i: usize,
        ev: &gpui::MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(editor) = &mut self.tag_editor {
            window.focus(&editor.focus[i], cx);
            if editor.before.is_some() {
                let text = editor.values.get(Field::ALL[i]);
                editor.fields[i].mouse_down(text, ev);
            }
            cx.stop_propagation();
            cx.notify();
        }
    }

    pub(in crate::ui) fn tag_field_mouse_move(
        &mut self,
        i: usize,
        ev: &gpui::MouseMoveEvent,
        cx: &mut Context<Self>,
    ) {
        if let Some(editor) = &mut self.tag_editor {
            let text = editor.values.get(Field::ALL[i]);
            if editor.fields[i].mouse_move(text, ev) {
                cx.notify();
            }
        }
    }

    pub(in crate::ui) fn tag_field_mouse_up(&mut self, i: usize) {
        if let Some(editor) = &mut self.tag_editor {
            editor.fields[i].mouse_up();
        }
    }

    /// Typing edits field `i`, Tab moves between fields and Enter saves. Esc is handled elsewhere
    /// and closes the dialog.
    pub(in crate::ui) fn tag_editor_key(
        &mut self,
        i: usize,
        ev: &gpui::KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(editor) = &mut self.tag_editor else {
            return;
        };
        if ev.keystroke.key == "tab" {
            let shown = editor.shown();
            let n = shown.len();
            let at = shown.iter().position(|&s| s == i).unwrap_or(0);
            let next = if ev.keystroke.modifiers.shift {
                shown[(at + n - 1) % n]
            } else {
                shown[(at + 1) % n]
            };
            window.focus(&editor.focus[next], cx);
            editor.fields[next].select_all(editor.values.get(Field::ALL[next]));
        } else if editor.before.is_none() {
            // Nothing can be edited until the tags have loaded.
            if ev.keystroke.key == "escape" {
                return;
            }
        } else {
            let field = Field::ALL[i];
            let value = editor.values.get_mut(field);
            match editor.fields[i].key(value, ev, cx) {
                Edit::Submit => {
                    self.save_tags(cx);
                    cx.stop_propagation();
                    return;
                }
                Edit::Changed => {
                    if field.numeric() {
                        value.retain(|c| c.is_ascii_digit());
                    }
                    editor.touched[i] = true;
                }
                Edit::Moved => {}
                Edit::Ignored => return,
            }
        }
        cx.stop_propagation();
        cx.notify();
    }

    /// Writes off the UI thread and closes the dialog once done. Stops at the first file that can't
    /// be written; files before it keep their new tags.
    pub(in crate::ui) fn save_tags(&mut self, cx: &mut Context<Self>) {
        let Some(editor) = self.tag_editor.as_mut().filter(|e| e.can_save()) else {
            return;
        };
        let Some(changes) = editor.changes() else {
            self.close_tag_editor(cx);
            return;
        };
        editor.status = TagStatus::Saving;
        let paths = editor.paths.clone();
        let many = editor.many();
        let written = changes.len();
        // Used for the notice when only one song was edited.
        let new_title = changes
            .first()
            .map(|(_, _, after)| after.title.trim().to_string())
            .unwrap_or_default();
        let saving = cx.background_executor().spawn(async move {
            for (path, before, after) in &changes {
                tags::write(path, before, after).map_err(|e| (path.clone(), e))?;
            }
            Ok::<(), (PathBuf, TagError)>(())
        });
        cx.notify();
        cx.spawn(async move |this, cx| {
            let saved = saving.await;
            let _ = this.update(cx, |view, cx| {
                let Some(editor) = view.tag_editor.as_mut().filter(|e| e.paths == paths) else {
                    return;
                };
                match saved {
                    Ok(()) => {
                        let notice = if many {
                            t!("tags.saved_many", count = written)
                        } else {
                            let title = if new_title.is_empty() {
                                editor.title.clone()
                            } else {
                                new_title
                            };
                            t!("tags.saved", title = title)
                        };
                        view.close_tag_editor(cx);
                        view.show_notice(notice, cx);
                    }
                    Err((path, e)) => {
                        let message = match e {
                            TagError::NotANumber(field) => t!(
                                "tags.not_a_number",
                                field = tag_editor::field_label(field)
                            )
                            .into_owned(),
                            TagError::File(e) => {
                                tracing::warn!(error = %e, file = %path.display(), "can't save tags");
                                let e = if many {
                                    let name =
                                        path.file_name().unwrap_or_default().to_string_lossy();
                                    format!("{name}: {e}")
                                } else {
                                    e
                                };
                                t!("tags.cant_save", error = e).into_owned()
                            }
                        };
                        editor.status = TagStatus::Error(message);
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }
}
