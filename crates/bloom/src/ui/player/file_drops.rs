//! Opening files: drag and drop, adding to the library and the open prompt.

use super::*;

impl PlayerView {
    /// Works out what the paths are off the UI thread, then asks whether to play or queue them.
    pub(super) fn files_dropped(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        if paths.is_empty() {
            return;
        }
        let sorting = cx
            .background_executor()
            .spawn(async move { Dropped::sort_out(paths) });
        cx.spawn(async move |this, cx| {
            let dropped = sorting.await;
            let _ = this.update(cx, |view, cx| view.ask_about_drop(dropped, cx));
        })
        .detach();
    }

    pub(super) fn ask_about_drop(&mut self, dropped: Dropped, cx: &mut Context<Self>) {
        let Some(media) = dropped.first_media() else {
            self.show_notice(t!("drop.nothing"), cx);
            return;
        };
        let outside = dropped
            .items
            .iter()
            .filter(|i| i.media == media)
            .filter(|i| match media {
                Media::Video => !self.config.video.holds(&i.path),
                Media::Audio => !self.config.audio.holds(&i.path),
            })
            .cloned()
            .collect();
        self.drop_prompt = Some(DropPrompt {
            dropped,
            media,
            outside,
            add_to_library: false,
        });
        cx.notify();
    }

    pub(in crate::ui) fn toggle_drop_library(&mut self, cx: &mut Context<Self>) {
        if let Some(prompt) = &mut self.drop_prompt {
            prompt.add_to_library = !prompt.add_to_library;
            cx.notify();
        }
    }

    pub(in crate::ui) fn answer_drop(&mut self, answer: DropAnswer, cx: &mut Context<Self>) {
        let Some(prompt) = self.drop_prompt.take() else {
            return;
        };
        cx.notify();
        if answer == DropAnswer::Cancel {
            return;
        }
        if prompt.add_to_library {
            self.add_to_library(&prompt.outside, cx);
        }
        let play = answer == DropAnswer::Play;
        match prompt.media {
            Media::Video => {
                let mut videos = prompt.dropped.videos.into_iter();
                let Some(first) = videos.next() else {
                    return;
                };
                let mut rest: Vec<VideoChoice> = videos
                    .map(|path| VideoChoice {
                        title: self.video_name(&path),
                        path,
                        start: StartMode::FirstPlay,
                        from_playlist: false,
                    })
                    .collect();
                if play || self.source.is_none() {
                    self.open(first, StartMode::FirstPlay, cx);
                    // Put them at the front, ahead of what was already queued.
                    for video in rest.into_iter().rev() {
                        self.video_queue.push_front(video);
                    }
                } else {
                    let title = self.video_name(&first);
                    self.show_notice(t!("queue.added", title = title), cx);
                    rest.insert(
                        0,
                        VideoChoice {
                            path: first,
                            start: StartMode::FirstPlay,
                            title,
                            from_playlist: false,
                        },
                    );
                    self.video_queue.extend(rest);
                }
                self.queues_changed(cx);
            }
            Media::Audio => {
                let in_library: HashMap<&Path, (usize, usize)> = music::all_songs(&self.music)
                    .into_iter()
                    .map(|(a, t)| (self.music.albums[a].track_list[t].path.as_path(), (a, t)))
                    .collect();
                let songs: Vec<SongChoice> = prompt
                    .dropped
                    .songs
                    .into_iter()
                    .map(|(path, tags)| match in_library.get(path.as_path()) {
                        Some(&song) => self.song_choices(std::iter::once(song)).remove(0),
                        None => song_for_file(path, tags),
                    })
                    .collect();
                if play {
                    // Playing these stops any film.
                    if self.source.is_some() {
                        self.stop_by_user(cx);
                    }
                    self.play_now(songs, cx);
                } else if self.source.is_some() {
                    self.show_notice(t!("drop.songs_while_video"), cx);
                } else {
                    self.queue_songs(songs, cx);
                }
            }
        }
    }

    /// They're listed under Settings → Library → Manually added.
    pub(super) fn add_to_library(
        &mut self,
        items: &[drop_prompt::DroppedItem],
        cx: &mut Context<Self>,
    ) {
        let (mut music, mut videos) = (false, false);
        for item in items {
            let added = match item.media {
                Media::Video => &mut self.config.video.added,
                Media::Audio => &mut self.config.audio.added,
            };
            if added.contains(&item.path) {
                continue;
            }
            added.push(item.path.clone());
            match item.media {
                Media::Video => videos = true,
                Media::Audio => music = true,
            }
        }
        if !music && !videos {
            return;
        }
        self.save_settings();
        if music {
            self.library.set_folders(self.config.audio.roots());
        }
        if videos {
            self.count_video_types(cx);
            self.scan_videos(cx);
        }
        self.show_notice(t!("drop.added_to_library"), cx);
    }

    /// The first chosen file plays and any others are queued after it.
    pub(in crate::ui) fn prompt_open_file(&mut self, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            starting_directory: None,
            files: true,
            directories: false,
            multiple: true,
            prompt: Some(t!("start.open_file_prompt").into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = paths.await else {
                return;
            };
            this.update(cx, |view, cx| {
                let mut paths = paths.into_iter();
                let Some(first) = paths.next() else {
                    return;
                };
                let rest: Vec<VideoChoice> = paths
                    .map(|path| VideoChoice {
                        title: view.video_name(&path),
                        path,
                        start: StartMode::FirstPlay,
                        from_playlist: false,
                    })
                    .collect();
                view.choose_video(first, StartMode::FirstPlay, cx);
                if !rest.is_empty() {
                    view.video_queue.extend(rest);
                    view.queues_changed(cx);
                }
            })
            .ok();
        })
        .detach();
    }

    pub(in crate::ui) fn prompt_open(&mut self, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            starting_directory: None,
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(t!("start.open_folder_prompt").into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = paths.await {
                if let Some(path) = paths.into_iter().next() {
                    this.update(cx, |view, cx| {
                        view.choose_video(path, StartMode::FirstPlay, cx)
                    })
                    .ok();
                }
            }
        })
        .detach();
    }
}
