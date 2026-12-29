//! Hiding library files and moving them to the Trash.

use super::*;

impl PlayerView {
    /// Settings → Library lists hidden files so they can be shown again.
    pub(in crate::ui) fn hide_file(&mut self, media: Media, path: PathBuf, cx: &mut Context<Self>) {
        self.hide_files(media, vec![path], cx);
    }

    pub(in crate::ui) fn hide_files(
        &mut self,
        media: Media,
        paths: Vec<PathBuf>,
        cx: &mut Context<Self>,
    ) {
        let count = paths.len();
        let hidden = self.hidden_files(media);
        hidden.extend(paths);
        hidden.sort();
        hidden.dedup();
        self.save_settings();
        self.apply_hidden_files(media, cx);
        self.clear_song_selection(cx);
        let notice = if count == 1 {
            t!("files.hidden")
        } else {
            t!("files.hidden_many", count = count)
        };
        self.show_notice(notice, cx);
    }

    pub(in crate::ui) fn unhide_file(
        &mut self,
        media: Media,
        index: usize,
        cx: &mut Context<Self>,
    ) {
        let hidden = self.hidden_files(media);
        if index >= hidden.len() {
            return;
        }
        hidden.remove(index);
        self.save_settings();
        self.apply_hidden_files(media, cx);
        cx.notify();
    }

    pub(super) fn hidden_files(&mut self, media: Media) -> &mut Vec<PathBuf> {
        match media {
            Media::Video => &mut self.config.video.hidden_files,
            Media::Audio => &mut self.config.audio.hidden_files,
        }
    }

    pub(super) fn apply_hidden_files(&mut self, media: Media, cx: &mut Context<Self>) {
        match media {
            Media::Audio => self
                .library
                .set_hidden_files(self.config.audio.hidden_files.clone()),
            Media::Video => self.scan_videos(cx),
        }
    }

    /// Asks for confirmation first.
    pub(in crate::ui) fn ask_trash_file(
        &mut self,
        media: Media,
        path: PathBuf,
        name: String,
        cx: &mut Context<Self>,
    ) {
        self.trash_confirm = Some(file_actions::TrashConfirm {
            paths: vec![path],
            name,
            media,
        });
        cx.notify();
    }

    /// Asks for confirmation first.
    pub(in crate::ui) fn ask_trash_files(
        &mut self,
        media: Media,
        paths: Vec<PathBuf>,
        cx: &mut Context<Self>,
    ) {
        let name = t!("files.n_songs", count = paths.len()).into_owned();
        self.trash_confirm = Some(file_actions::TrashConfirm { paths, name, media });
        cx.notify();
    }

    pub(in crate::ui) fn cancel_trash_file(&mut self, cx: &mut Context<Self>) {
        self.trash_confirm = None;
        cx.notify();
    }

    /// Moves the file off the UI thread, then removes it from the library.
    pub(in crate::ui) fn trash_file(&mut self, cx: &mut Context<Self>) {
        let Some(confirm) = self.trash_confirm.take() else {
            return;
        };
        cx.notify();
        cx.spawn(async move |this, cx| {
            let paths = confirm.paths.clone();
            let results = cx
                .background_spawn(async move {
                    paths
                        .iter()
                        .map(|p| crate::file_trash::move_to_trash(p))
                        .collect::<Vec<_>>()
                })
                .await;
            let _ = this.update(cx, |view, cx| {
                let mut error = None;
                let mut gone = Vec::new();
                for (path, result) in confirm.paths.iter().zip(results) {
                    match result {
                        Ok(()) => {
                            tracing::info!(path = %path.display(), "moved to the Trash");
                            gone.push(path.clone());
                        }
                        Err(e) => {
                            tracing::warn!(path = %path.display(), error = %e, "can't move to the Trash");
                            error.get_or_insert(e);
                        }
                    }
                }
                view.forget_trashed(confirm.media, &gone, cx);
                view.clear_song_selection(cx);
                let total = confirm.paths.len();
                let notice = match error {
                    None if total == 1 => t!("files.trashed", name = confirm.name),
                    None => t!("files.trashed_many", count = total),
                    Some(e) if total == 1 => t!("files.trash_failed", error = e),
                    Some(e) => t!(
                        "files.trash_failed_some",
                        n = total - gone.len(),
                        count = total,
                        error = e
                    ),
                };
                view.show_notice(notice, cx);
            });
        })
        .detach();
    }

    /// The music library's watcher notices files leaving its folders, but not files added by hand,
    /// so those are removed here. Also drops `path` from the hidden and added lists.
    pub(super) fn forget_trashed(
        &mut self,
        media: Media,
        paths: &[PathBuf],
        cx: &mut Context<Self>,
    ) {
        if paths.is_empty() {
            return;
        }
        let (hidden, added) = match media {
            Media::Video => (
                &mut self.config.video.hidden_files,
                &mut self.config.video.added,
            ),
            Media::Audio => (
                &mut self.config.audio.hidden_files,
                &mut self.config.audio.added,
            ),
        };
        hidden.retain(|p| !paths.contains(p));
        let was_added = added.iter().any(|p| paths.contains(p));
        added.retain(|p| !paths.contains(p));
        self.save_settings();
        match media {
            Media::Audio if was_added => self.library.set_folders(self.config.audio.roots()),
            Media::Audio => {}
            Media::Video => self.scan_videos(cx),
        }
    }

    /// Settings → Library → Manually added → Remove.
    pub(in crate::ui) fn remove_added(
        &mut self,
        media: Media,
        index: usize,
        cx: &mut Context<Self>,
    ) {
        let added = match media {
            Media::Video => &mut self.config.video.added,
            Media::Audio => &mut self.config.audio.added,
        };
        if index >= added.len() {
            return;
        }
        added.remove(index);
        self.save_settings();
        match media {
            Media::Audio => self.library.set_folders(self.config.audio.roots()),
            Media::Video => {
                self.count_video_types(cx);
                self.scan_videos(cx);
            }
        }
        cx.notify();
    }
}
