//! Disc drives: watching for discs, decryption and region problems, the disc picker and added keys.

use super::*;

impl PlayerView {
    /// Polls every couple of seconds, which is as often as the kernel checks for media changes
    /// anyway.
    pub(super) fn watch_drives(cx: &mut Context<Self>) -> Task<()> {
        cx.spawn(async move |this, cx| {
            let mut watch = cx.background_spawn(async { InsertWatch::new() }).await;
            // Audio CDs that were already in when the watch started.
            let cds = watch.audio_cds().to_vec();
            if this
                .update(cx, |view, cx| view.audio_cds_changed(&cds, cx))
                .is_err()
            {
                return;
            }
            loop {
                cx.background_executor().timer(Duration::from_secs(2)).await;
                let (inserted, removed);
                ((inserted, removed), watch) = cx
                    .background_spawn(async move {
                        let changes = watch.poll();
                        (changes, watch)
                    })
                    .await;
                let alive = this.update(cx, |view, cx| {
                    view.audio_cds_changed(watch.audio_cds(), cx);
                    if view.loaded_discs != watch.media() {
                        view.loaded_discs = watch.media().to_vec();
                        cx.notify();
                    }
                    // A newly inserted disc gets a fresh chance at unlocking.
                    view.unlock_tried.retain(|d| {
                        !removed.contains(d) && !inserted.iter().any(|m| &m.device == d)
                    });
                    if view
                        .drive
                        .as_ref()
                        .is_some_and(|d| removed.contains(&d.device))
                    {
                        view.disc_removed(cx);
                    }
                    // The disc we were offering to play has been taken out.
                    if view
                        .insert_prompt
                        .as_ref()
                        .is_some_and(|m| !watch.is_loaded(&m.device))
                    {
                        view.insert_prompt = None;
                        cx.notify();
                    }
                    if view.disc_picker.is_some() {
                        view.refresh_disc_picker(cx);
                    }
                    for media in inserted {
                        view.disc_inserted(media, cx);
                    }
                });
                if alive.is_err() {
                    return; // view closed
                }
            }
        })
    }

    /// From a drive, this usually means a 4K disc in a drive that isn't in LibreDrive mode.
    /// Depending on Settings → Playback, MakeMKV can unlock it and playback picks up again.
    pub(super) fn cannot_decrypt(&mut self, cx: &mut Context<Self>) {
        let (Some(source), Some(drive)) = (self.source.clone(), self.drive.clone()) else {
            // Folders and images have no drive to unlock, so the keys must be the problem.
            self.error = Some(t!("unlock.cannot_decrypt").into());
            return;
        };
        let device = drive.device;
        let start = self
            .position
            .filter(|p| p.is_resumable())
            .map_or(StartMode::FirstPlay, StartMode::Resume);
        self.save_session();
        self.reset(cx);
        if self.unlock_tried.contains(&device) {
            self.unlock = Some(Unlock::Failed(t!("unlock.still_encrypted").into()));
            return;
        }
        self.unlock_resume = Some((source, start));
        match self.config.player.unlock_drive {
            UnlockDrive::Never => {
                self.unlock = Some(Unlock::Failed(t!("unlock.needed").into()));
            }
            UnlockDrive::Ask => self.unlock = Some(Unlock::Asking { device }),
            UnlockDrive::Always => self.run_unlock(device, cx),
        }
        cx.notify();
    }

    /// With region set to Automatic, retry with the next untried region and remember it for this
    /// disc. With a fixed region, suggest changing it in Settings.
    pub(super) fn region_warning(&mut self, cx: &mut Context<Self>) {
        let (Some(source), Some(disc)) = (
            self.source.clone(),
            self.disc.as_ref().and_then(|d| d.key()),
        ) else {
            return;
        };
        let player = &self.config.player;
        if let Some(region) = player.fixed_region() {
            self.show_notice(t!("region.wrong", region = region.letter()), cx);
            return;
        }
        let current = self
            .disc_regions
            .get(&disc)
            .unwrap_or_else(crate::regions::from_locale);
        let tried = match &mut self.region_tries {
            Some((d, tried)) if *d == disc => tried,
            other => &mut other.insert((disc.clone(), Vec::new())).1,
        };
        if !tried.contains(&current) {
            tried.push(current);
        }
        let next = Region::ALL.into_iter().find(|r| !tried.contains(r));
        // Store it now: if the disc plays, this is its region.
        self.disc_regions.set(disc, next);
        if self.config.privacy.save_recent {
            if let Some(path) = &self.disc_regions_path {
                self.disc_regions.save(path);
            }
        }
        match next {
            Some(region) => {
                tracing::info!(?region, "region warning: trying another region");
                self.start(source, StartMode::FirstPlay, cx);
                self.show_notice(t!("region.trying", region = region.letter()), cx);
            }
            None => {
                tracing::info!("region warning in every region");
                self.region_tries = None;
                self.show_notice(t!("region.none_worked"), cx);
            }
        }
    }

    /// LibreDrive mode, via MakeMKV.
    pub(super) fn run_unlock(&mut self, device: PathBuf, cx: &mut Context<Self>) {
        if !makemkv::installed() {
            self.unlock = Some(Unlock::Failed(t!("unlock.not_installed").into()));
            cx.notify();
            return;
        }
        tracing::info!(device = %device.display(), "unlocking the drive with MakeMKV");
        self.unlock = Some(Unlock::Running);
        self.unlock_tried.insert(device.clone());
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move { makemkv::unlock(&device) })
                .await;
            this.update(cx, |view, cx| {
                match result {
                    Ok(()) => {
                        view.unlock = None;
                        if let Some((source, start)) = view.unlock_resume.take() {
                            view.open(source, start, cx);
                        }
                    }
                    Err(e) => {
                        tracing::warn!(error = ?e, "MakeMKV couldn't unlock the drive");
                        let why = match e {
                            UnlockError::NotInstalled => t!("unlock.not_installed"),
                            UnlockError::TimedOut => t!("unlock.timed_out"),
                            UnlockError::NoLibreDrive => t!("unlock.no_libredrive"),
                            UnlockError::Failed(Some(message)) => {
                                t!("unlock.makemkv_failed", message = message)
                            }
                            UnlockError::Failed(None) => t!("unlock.makemkv_failed_silent"),
                        };
                        view.unlock = Some(Unlock::Failed(why.into()));
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Ignored while MakeMKV is running. Also dismisses an explanation dialog.
    pub(in crate::ui) fn answer_unlock(&mut self, unlock: bool, cx: &mut Context<Self>) {
        match self.unlock.take() {
            Some(Unlock::Asking { device }) if unlock => self.run_unlock(device, cx),
            Some(Unlock::Running) => self.unlock = Some(Unlock::Running),
            _ => self.unlock_resume = None,
        }
        cx.notify();
    }

    /// For example via the drive's own eject button. The position is kept so the disc can resume if
    /// it goes back in.
    pub(super) fn disc_removed(&mut self, cx: &mut Context<Self>) {
        tracing::info!(drive = ?self.drive, "disc removed during playback");
        let resume_at = self
            .position
            .filter(|p| p.is_resumable() && self.config.privacy.remember_position);
        let drive = self.drive.take();
        self.save_session();
        self.reset(cx);
        self.removed = drive.zip(resume_at);
        let message = if self.removed.is_some()
            && self.config.general.play_on_insert != PlayOnInsert::Never
        {
            t!("discs.removed_resume")
        } else {
            t!("discs.removed")
        };
        self.show_notice(message, cx);
    }

    /// The same disc back in the same drive resumes where it was taken out.
    pub(super) fn start_for_inserted(&mut self, media: &DriveMedia) -> StartMode {
        match self.removed.take() {
            Some((disc, at)) if disc == *media => StartMode::Resume(at),
            _ => StartMode::FirstPlay,
        }
    }

    pub(super) fn drive_emptied(&self) -> bool {
        self.drive.as_ref().is_some_and(|playing| {
            drives::drives()
                .iter()
                .find(|d| d.device == playing.device)
                .is_none_or(|d| d.media.video_disc().is_none())
        })
    }

    /// Picks the drive that's playing, else the first with a disc, else the first drive (so its
    /// tray opens to take one).
    pub(in crate::ui) fn eject(&mut self, cx: &mut Context<Self>) {
        self.quick_menu = None;
        let target = self.drive.as_ref().map(|d| d.device.clone()).or_else(|| {
            let drives = drives::drives();
            drives
                .iter()
                .find(|d| d.media != drives::Media::Empty)
                .or(drives.first())
                .map(|d| d.device.clone())
        });
        match target {
            Some(device) => self.eject_drive(&device, cx),
            None => self.show_notice(t!("discs.no_drives"), cx),
        }
    }

    /// What happens next depends on "Play disc on insert".
    pub(super) fn disc_inserted(&mut self, media: DriveMedia, cx: &mut Context<Self>) {
        tracing::info!(?media, "disc inserted");
        match self.config.general.play_on_insert {
            PlayOnInsert::Never => {}
            PlayOnInsert::Ask => {
                self.insert_prompt = Some(media);
                cx.notify();
            }
            PlayOnInsert::Always => {
                let start = self.start_for_inserted(&media);
                self.open(media.device, start, cx);
            }
        }
    }

    pub(in crate::ui) fn answer_insert(&mut self, play: bool, cx: &mut Context<Self>) {
        let Some(media) = self.insert_prompt.take() else {
            return;
        };
        if play {
            let start = self.start_for_inserted(&media);
            self.open(media.device, start, cx);
        } else {
            cx.notify();
        }
    }

    pub fn open_disc_picker(&mut self, cx: &mut Context<Self>) {
        self.quick_menu = None;
        self.disc_picker = Some(DiscPicker::default());
        self.refresh_disc_picker(cx);
    }

    pub(in crate::ui) fn close_disc_picker(&mut self, cx: &mut Context<Self>) {
        self.disc_picker = None;
        cx.notify();
    }

    /// Also starts reading any Blu-ray or DVD that hasn't been read yet.
    pub(super) fn refresh_disc_picker(&mut self, cx: &mut Context<Self>) {
        let Some(picker) = self.disc_picker.as_mut() else {
            return;
        };
        let drives = drives::drives();
        if drives == picker.drives {
            return;
        }
        picker.drives = drives;
        let to_read: Vec<(PathBuf, Option<String>)> = picker
            .drives
            .iter()
            .filter_map(|d| Some((d.device.clone(), d.media.video_disc()?.map(str::to_owned))))
            // Skip discs we already know, and the one playing: a second reader would make the drive
            // seek back and forth under the film.
            .filter(|(device, label)| {
                self.disc_probes.get(device).is_none_or(|(l, _)| l != label)
                    && self.drive.as_ref().is_none_or(|d| &d.device != device)
            })
            .collect();
        for (device, label) in to_read {
            // A different disc is in this drive now, so free the old one's artwork.
            if let Some((_, Probe::Ready(old))) = self
                .disc_probes
                .insert(device.clone(), (label.clone(), Probe::Reading))
            {
                if let Some(image) = old.artwork.clone() {
                    cx.drop_image(image, None);
                }
            }
            let keydb = keys::active(self.config.keydb.as_deref());
            let settings = self.config.player_settings();
            cx.spawn(async move |this, cx| {
                let source = device.clone();
                let result = cx
                    .background_spawn(async move {
                        disc_probe::probe(&source, keydb.as_deref(), &settings)
                    })
                    .await;
                this.update(cx, |view, cx| {
                    let probe = match result {
                        Ok(summary) => Probe::Ready(Arc::new(summary)),
                        Err(e) => Probe::Failed(e.into()),
                    };
                    // Make sure the same disc is still there.
                    if let Some((l, slot)) = view.disc_probes.get_mut(&device) {
                        if *l == label {
                            *slot = probe;
                        }
                    }
                    cx.notify();
                })
                .ok();
            })
            .detach();
        }
        cx.notify();
    }

    /// Empty unless history and positions are being remembered.
    pub(super) fn picker_resume_points(&self) -> HashMap<PathBuf, PlaybackPosition> {
        let privacy = &self.config.privacy;
        if !privacy.save_recent || !privacy.remember_position {
            return HashMap::new();
        }
        self.disc_probes
            .iter()
            .filter_map(|(device, (_, probe))| {
                let Probe::Ready(summary) = probe else {
                    return None;
                };
                let entry = self.recent.entries().iter().find(|e| {
                    &e.source == device
                        && e.name
                            .as_ref()
                            .is_some_and(|n| summary.history_names.contains(n))
                })?;
                let p = entry.position?.to_position();
                p.is_resumable().then(|| (device.clone(), p))
            })
            .collect()
    }

    pub(in crate::ui) fn play_from_picker(
        &mut self,
        device: &Path,
        resume: Option<PlaybackPosition>,
        cx: &mut Context<Self>,
    ) {
        self.disc_picker = None;
        if self.drive.as_ref().is_some_and(|d| d.device == device) && resume.is_none() {
            cx.notify(); // already playing
            return;
        }
        let start = resume.map_or(StartMode::FirstPlay, StartMode::Resume);
        self.choose_video(device.to_path_buf(), start, cx);
    }

    /// The button says "Copied" for a moment.
    pub(in crate::ui) fn copy_disc_id(&mut self, id: &str, cx: &mut Context<Self>) {
        cx.write_clipboard(
            gpui::ClipboardKind::Standard,
            gpui::ClipboardItem::new_string(id.to_owned()),
        );
        let Some(picker) = self.disc_picker.as_mut() else {
            return;
        };
        picker.copied_id = Some(id.to_owned());
        cx.notify();
        let id = id.to_owned();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(2)).await;
            let _ = this.update(cx, |view, cx| {
                if let Some(picker) = view.disc_picker.as_mut()
                    && picker.copied_id.as_ref() == Some(&id)
                {
                    picker.copied_id = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(in crate::ui) fn open_add_key(
        &mut self,
        device: PathBuf,
        disc_id: String,
        title: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        self.add_key = Some(AddKeyState {
            device,
            disc_id,
            title,
            input: String::new(),
            field: TextField::default(),
            focus,
            error: None,
            busy: false,
        });
        cx.notify();
    }

    pub(in crate::ui) fn close_add_key(&mut self, cx: &mut Context<Self>) {
        self.add_key = None;
        self.refocus_player = true;
        cx.notify();
    }

    pub(in crate::ui) fn add_key_parts(&mut self) -> Option<(&mut TextField, &str)> {
        self.add_key
            .as_mut()
            .map(|s| (&mut s.field, s.input.as_str()))
    }

    pub(in crate::ui) fn add_key_key(&mut self, ev: &gpui::KeyDownEvent, cx: &mut Context<Self>) {
        let Some(state) = &mut self.add_key else {
            return;
        };
        if state.busy {
            return;
        }
        match state.key(ev, cx) {
            Some(true) => self.submit_add_key(cx),
            Some(false) => {}
            None => return, // not ours (e.g. Esc closes the dialog)
        }
        cx.stop_propagation();
        cx.notify();
    }

    /// The key is trimmed and checked by [`key_input::parse`], then saved in the background. The
    /// disc is read again afterwards so its card shows whether the key works.
    pub(in crate::ui) fn submit_add_key(&mut self, cx: &mut Context<Self>) {
        let explicit = self.config.keydb.clone();
        let Some(state) = &mut self.add_key else {
            return;
        };
        if state.busy {
            return;
        }
        let key = match key_input::parse(&state.input, &state.disc_id) {
            Ok(key) => key,
            Err(e) => {
                state.error = Some(e.message().into());
                cx.notify();
                return;
            }
        };
        state.busy = true;
        state.error = None;
        cx.notify();
        let (device, disc_id, title) = (
            state.device.clone(),
            state.disc_id.clone(),
            state.title.clone(),
        );
        cx.spawn(async move |this, cx| {
            let saved_title = title.clone();
            let result = cx
                .background_spawn(async move {
                    keys::add_disc_key(explicit.as_deref(), &disc_id, &saved_title, &key)
                })
                .await;
            let _ = this.update(cx, |view, cx| {
                match result {
                    Ok(added) => {
                        let notice = match &added.seeded_from {
                            Some(path) => {
                                t!("add_key.seeded", title = title, path = path.display())
                            }
                            None if added.replaced => t!("add_key.replaced", title = title),
                            None => t!("add_key.added", title = title),
                        };
                        view.add_key = None;
                        view.refocus_player = true;
                        view.keys.aacs.imported = Some(added.info);
                        if let Some(picker) = view.disc_picker.as_mut() {
                            picker.key_notice = Some((device.clone(), notice.into()));
                        }
                        view.reread_disc(&device, cx);
                    }
                    Err(e) => {
                        if let Some(state) = &mut view.add_key {
                            state.busy = false;
                            state.error = Some(e.into());
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Needed after its keys change.
    pub(super) fn reread_disc(&mut self, device: &Path, cx: &mut Context<Self>) {
        if let Some((_, Probe::Ready(old))) = self.disc_probes.remove(device) {
            if let Some(image) = old.artwork.clone() {
                cx.drop_image(image, None);
            }
        }
        if let Some(picker) = self.disc_picker.as_mut() {
            picker.drives.clear(); // so the refresh re-lists and reads it
        }
        self.refresh_disc_picker(cx);
    }

    pub(in crate::ui) fn remove_added_key(
        &mut self,
        disc_id: &str,
        title: &str,
        cx: &mut Context<Self>,
    ) {
        match keys::remove_added_key(disc_id) {
            Ok(info) => {
                self.keys.aacs.imported = info;
                self.keys.aacs.message = Some((true, t!("add_key.removed", title = title).into()));
            }
            Err(e) => self.keys.aacs.message = Some((false, e.into())),
        }
        cx.notify();
    }

    /// Stops playback first if it's from this drive.
    pub(in crate::ui) fn eject_drive(&mut self, device: &Path, cx: &mut Context<Self>) {
        if self.drive.as_ref().is_some_and(|d| d.device == device) {
            self.save_session(); // keep the place, to resume when it's back
            self.reset(cx);
        }
        if let Some(picker) = self.disc_picker.as_mut() {
            picker.ejecting.insert(device.to_path_buf());
        }
        cx.notify();
        let device = device.to_path_buf();
        cx.spawn(async move |this, cx| {
            let target = device.clone();
            let result = cx
                .background_spawn(async move { drives::eject(&target) })
                .await;
            this.update(cx, |view, cx| {
                if let Some(picker) = view.disc_picker.as_mut() {
                    picker.ejecting.remove(&device);
                }
                if let Err(e) = result {
                    tracing::warn!(device = %device.display(), error = %e, "eject failed");
                    view.show_notice(
                        t!("discs.eject_failed", device = device.display(), error = e),
                        cx,
                    );
                }
                view.refresh_disc_picker(cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }
}
