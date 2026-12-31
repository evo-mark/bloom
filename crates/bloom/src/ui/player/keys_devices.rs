//! Audio output devices and decryption keys.

use super::*;

impl PlayerView {
    /// The music folders are set there.
    pub(in crate::ui) fn open_library_settings(&mut self, cx: &mut Context<Self>) {
        self.open_settings(cx);
        self.settings = Some(SettingsPage::Library);
        cx.notify();
    }

    /// Runs off the UI thread because it asks PipeWire.
    pub(super) fn refresh_audio_devices(&mut self, cx: &mut Context<Self>) {
        let task = cx
            .background_executor()
            .spawn(async { bloom_media::audio_devices() });
        cx.spawn(async move |this, cx| {
            let devices = task.await;
            let _ = this.update(cx, |view, cx| {
                view.audio_devices = devices;
                cx.notify();
            });
        })
        .detach();
    }

    /// `None` means the system default. Applies now and is saved.
    pub(in crate::ui) fn set_audio_device(
        &mut self,
        device: Option<AudioDevice>,
        cx: &mut Context<Self>,
    ) {
        let id = device.as_ref().map(|d| d.id.clone());
        if self.config.audio.device != id {
            self.config.audio.device = id.clone();
            self.config.audio.device_name = device.map(|d| d.name);
            self.save_settings();
            if let Some(song) = &mut self.song {
                song.player.set_device(id.as_deref());
            }
            self.send_engine(Command::SetAudioDevice(id));
        }
        cx.notify();
    }

    /// Runs off the UI thread; key files can be several megabytes.
    pub(super) fn refresh_keys(&mut self, cx: &mut Context<Self>) {
        let task = cx.background_executor().spawn(async {
            let aacs = keys::stored_path()
                .filter(|p| p.is_file())
                .and_then(|p| keys::inspect(&p).ok());
            let bdplus = bdplus::stored_path()
                .filter(|p| p.is_dir())
                .and_then(|p| bdplus::inspect(&p).ok());
            (aacs, bdplus)
        });
        cx.spawn(async move |this, cx| {
            let (aacs, bdplus) = task.await;
            let _ = this.update(cx, |view, cx| {
                view.keys.aacs.imported = aacs;
                view.keys.bdplus.imported = bdplus;
                cx.notify();
            });
        })
        .detach();
    }

    pub(in crate::ui) fn import_keys(&mut self, cx: &mut Context<Self>) {
        self.import_into(
            false,
            |view| &mut view.keys.aacs,
            |path| keys::import(&path),
            t!("keys.key_file_added").into(),
            cx,
        );
    }

    pub(in crate::ui) fn import_bdplus(&mut self, cx: &mut Context<Self>) {
        self.import_into(
            true,
            |view| &mut view.keys.bdplus,
            |path| bdplus::import(&path),
            t!("keys.bdplus_added_notice").into(),
            cx,
        );
    }

    /// The result is reported in the matching Settings → Keys section.
    pub(super) fn import_into<T: Send + 'static>(
        &mut self,
        folder: bool,
        section: fn(&mut Self) -> &mut KeySection<T>,
        import: fn(PathBuf) -> Result<T, String>,
        done: SharedString,
        cx: &mut Context<Self>,
    ) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            starting_directory: None,
            files: !folder,
            directories: folder,
            multiple: false,
            prompt: Some(t!("keys.import_prompt").into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = paths.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let Ok(task) = this.update(cx, |view, cx| {
                let s = section(view);
                s.busy = true;
                s.message = None;
                cx.notify();
                cx.background_executor().spawn(async move { import(path) })
            }) else {
                return;
            };
            let result = task.await;
            let _ = this.update(cx, |view, cx| {
                let s = section(view);
                s.busy = false;
                match result {
                    Ok(info) => {
                        s.message = Some((true, t!("keys.used_next_time", done = done).into()));
                        s.imported = Some(info);
                    }
                    Err(e) => s.message = Some((false, e.into())),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(in crate::ui) fn remove_keys(&mut self, cx: &mut Context<Self>) {
        Self::report_removal(
            &mut self.keys.aacs,
            keys::remove(),
            t!("keys.key_file_removed"),
        );
        // Keys added in Bloom are kept in the file, so re-read it.
        self.refresh_keys(cx);
        cx.notify();
    }

    pub(in crate::ui) fn remove_bdplus(&mut self, cx: &mut Context<Self>) {
        Self::report_removal(
            &mut self.keys.bdplus,
            bdplus::remove(),
            t!("keys.bdplus_removed"),
        );
        cx.notify();
    }

    pub(super) fn report_removal<T>(
        s: &mut KeySection<T>,
        result: Result<(), String>,
        done: Cow<'static, str>,
    ) {
        match result {
            Ok(()) => {
                s.imported = None;
                s.message = Some((true, done.into()));
            }
            Err(e) => s.message = Some((false, e.into())),
        }
    }
}
