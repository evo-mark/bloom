//! Library settings: audio and video folders, file types, and downloads.

use super::*;

impl PlayerView {
    pub(in crate::ui) fn open_settings(&mut self, cx: &mut Context<Self>) {
        self.quick_menu = None;
        self.video_menu = None;
        self.settings.get_or_insert_default();
        self.keys.aacs.message = None;
        self.keys.bdplus.message = None;
        self.privacy.cleared = false;
        self.privacy.error = None;
        self.integrations.show_token = false;
        self.refresh_keys(cx);
        self.refresh_audio_devices(cx);
        // Files may have come and gone since the last count.
        self.count_video_types(cx);
        cx.notify();
    }

    /// Folders already listed are skipped.
    pub(in crate::ui) fn choose_audio_folders(&mut self, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            starting_directory: None,
            files: false,
            directories: true,
            multiple: true,
            prompt: Some(t!("settings.audio_folders_prompt").into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = paths.await else {
                return;
            };
            let _ = this.update(cx, |view, cx| {
                let folders = &mut view.config.audio.folders;
                let before = folders.len();
                for path in paths {
                    if path.is_dir() && !folders.contains(&path) {
                        folders.push(path);
                    }
                }
                if view.config.audio.folders.len() != before {
                    view.save_settings();
                    view.library.set_folders(view.config.audio.roots());
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(in crate::ui) fn remove_audio_folder(&mut self, index: usize, cx: &mut Context<Self>) {
        if index < self.config.audio.folders.len() {
            self.config.audio.folders.remove(index);
            self.save_settings();
            self.library.set_folders(self.config.audio.roots());
        }
        cx.notify();
    }

    /// Runs off the UI thread.
    pub(super) fn count_video_types(&mut self, cx: &mut Context<Self>) {
        self.video_types = None;
        let folders = self.config.video.roots();
        self._video_count = Some(cx.spawn(async move |this, cx| {
            let counts = cx
                .background_spawn(async move { crate::video_files::count_types(&folders) })
                .await;
            let _ = this.update(cx, |view, cx| {
                view.video_types = Some(counts);
                cx.notify();
            });
        }));
    }

    pub(in crate::ui) fn choose_video_folders(&mut self, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            starting_directory: None,
            files: false,
            directories: true,
            multiple: true,
            prompt: Some(t!("settings.video_folders_prompt").into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = paths.await else {
                return;
            };
            let _ = this.update(cx, |view, cx| {
                let folders = &mut view.config.video.folders;
                let before = folders.len();
                for path in paths {
                    if path.is_dir() && !folders.contains(&path) {
                        folders.push(path);
                    }
                }
                if view.config.video.folders.len() != before {
                    view.save_settings();
                    view.count_video_types(cx);
                    view.scan_videos(cx);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(in crate::ui) fn remove_video_folder(&mut self, index: usize, cx: &mut Context<Self>) {
        if index < self.config.video.folders.len() {
            self.config.video.folders.remove(index);
            self.save_settings();
            self.count_video_types(cx);
            self.scan_videos(cx);
        }
        cx.notify();
    }

    pub(in crate::ui) fn toggle_video_extension(&mut self, ext: &str, cx: &mut Context<Self>) {
        let hidden = &mut self.config.video.hidden_extensions;
        match hidden.iter().position(|e| e == ext) {
            Some(i) => {
                hidden.remove(i);
            }
            None => {
                hidden.push(ext.to_string());
                hidden.sort();
            }
        }
        self.save_settings();
        self.scan_videos(cx);
        cx.notify();
    }

    pub(in crate::ui) fn toggle_audio_extension(&mut self, ext: &str, cx: &mut Context<Self>) {
        let hidden = &mut self.config.audio.hidden_extensions;
        match hidden.iter().position(|e| e == ext) {
            Some(i) => {
                hidden.remove(i);
            }
            None => {
                hidden.push(ext.to_string());
                hidden.sort();
            }
        }
        self.save_settings();
        self.library
            .set_hidden_extensions(self.config.audio.hidden_extensions.clone());
        cx.notify();
    }

    pub(in crate::ui) fn set_ignore_duplicates(&mut self, on: bool, cx: &mut Context<Self>) {
        self.update_config(|c| c.audio.ignore_duplicates = on, cx);
        self.library.set_ignore_duplicates(on);
    }

    /// Turning it on looks up anything not known yet.
    pub(in crate::ui) fn set_download_video_info(&mut self, on: bool, cx: &mut Context<Self>) {
        self.update_config(|c| c.video.download_info = on, cx);
        if on {
            self.scan_videos(cx);
        }
    }

    pub(in crate::ui) fn set_download_art(&mut self, on: bool, cx: &mut Context<Self>) {
        self.update_config(|c| c.audio.download_art = on, cx);
        self.library.set_online(on);
    }

    /// Carries a new snapshot, a status update, or both.
    pub(super) fn library_changed(
        &mut self,
        snapshot: Option<Arc<Snapshot>>,
        status: Option<LibraryStatus>,
        cx: &mut Context<Self>,
    ) {
        if let Some(snapshot) = snapshot {
            self.music = snapshot;
            self.credit_plays(cx);
        }
        if let Some(status) = status {
            self.library_status = status;
        }
        cx.notify();
    }

    /// Credits plays to every artist the library lists for a song, so a compilation's plays count
    /// towards each track's own artist. This includes plays from before the library knew the song,
    /// or before Bloom kept count.
    pub(super) fn credit_plays(&mut self, cx: &mut Context<Self>) {
        let credits: HashMap<String, Vec<String>> = self
            .music
            .albums
            .iter()
            .flat_map(|album| {
                album.track_list.iter().map(move |track| {
                    (
                        play_stats::song_key(&album.artist, &album.title, &track.title),
                        play_stats::credited(&album.artist, track.artist.as_deref(), &track.title),
                    )
                })
            })
            .collect();
        if self.play_stats.set_credits(&credits) {
            self.save_play_stats(cx);
        }
    }
}
