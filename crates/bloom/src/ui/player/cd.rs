//! Audio CDs: reading, MusicBrainz lookup, waveforms, playing and the track menu.

use super::*;

impl PlayerView {
    /// New discs are read and looked up; removed ones are forgotten.
    pub(super) fn audio_cds_changed(&mut self, devices: &[PathBuf], cx: &mut Context<Self>) {
        let gone: Vec<PathBuf> = self
            .audio_cds
            .iter()
            .map(|c| c.device.clone())
            .filter(|d| !devices.contains(d))
            .collect();
        if !gone.is_empty() {
            self.audio_cds.retain(|c| devices.contains(&c.device));
            for device in &gone {
                self.cd_removed(device, cx);
            }
            cx.notify();
        }
        self.cds_reading.retain(|d| devices.contains(d));
        // Discs that were already in when Bloom started don't take over the screen.
        let inserted = std::mem::replace(&mut self.cds_looked, true);
        for device in devices {
            if !self.audio_cds.iter().any(|c| &c.device == device)
                && self.cds_reading.insert(device.clone())
            {
                self.read_cd(device.clone(), inserted, cx);
            }
        }
    }

    /// Each stage runs in the background and shows up as it arrives. With `show`, the page switches
    /// to the disc once it's read, unless a film is playing.
    pub(super) fn read_cd(&mut self, device: PathBuf, show: bool, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let reading = device.clone();
            let read = cx
                .background_spawn(async move {
                    AudioCd::read(&reading).map(|cd| {
                        let waveforms = crate::cd_waveforms::load(&cd.disc_id);
                        (cd, waveforms)
                    })
                })
                .await;
            let (cd, waveforms) = match read {
                Ok(read) => read,
                Err(e) => {
                    // Not retried until the disc is taken out and put back.
                    tracing::warn!(device = %device.display(), error = %e, "can't read the CD");
                    return;
                }
            };
            let _ = this.update(cx, |view, cx| {
                // The disc came out while we were reading it.
                if !view.cds_reading.remove(&device) {
                    return;
                }
                tracing::info!(device = %device.display(), disc = %cd.disc_id, tracks = cd.tracks.len(), "audio CD");
                let disc_id = cd.disc_id.clone();
                view.cd_waveforms.insert(disc_id.clone(), waveforms);
                view.cd_measure_failed.remove(&disc_id);
                view.audio_cds.push(cd);
                view.look_up_cd(disc_id.clone(), cx);
                view.sync_cd_waveforms(cx);
                if show && view.source.is_none() {
                    view.select_sidebar(SidebarItem::AudioCd, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Retries a few times while MusicBrainz is busy or unreachable.
    pub(super) fn look_up_cd(&mut self, disc_id: String, cx: &mut Context<Self>) {
        let Some(cd) = self.audio_cds.iter_mut().find(|c| c.disc_id == disc_id) else {
            return;
        };
        cd.looking_up = true;
        cd.lookup_failed = false;
        let toc = cd.toc.clone();
        cx.spawn(async move |this, cx| {
            let mut result = Err(audio_cd::LookupError::Failed(String::new()));
            for attempt in 0..CD_LOOKUP_TRIES {
                let (id, toc) = (disc_id.clone(), toc.clone());
                result = cx
                    .background_spawn(async move { audio_cd::look_up(&id, &toc) })
                    .await;
                let wait = match &result {
                    Ok(_) => break,
                    // Back off a little more each time.
                    Err(audio_cd::LookupError::Busy(after)) => {
                        *after + Duration::from_secs(attempt.into())
                    }
                    Err(audio_cd::LookupError::Failed(_)) => Duration::from_secs(2 << attempt),
                };
                if let Err(e) = &result {
                    tracing::debug!(error = %e, attempt, "CD lookup: asking again");
                }
                if attempt + 1 < CD_LOOKUP_TRIES {
                    cx.background_executor().timer(wait).await;
                }
            }
            let mut failed = result.is_err();
            let mut release = result
                .inspect_err(|e| tracing::warn!(error = %e, "can't look the CD up"))
                .ok()
                .flatten();
            // Fall back to GnuDB when MusicBrainz doesn't know the disc or can't be reached.
            if release.is_none() {
                let (id, toc) = (disc_id.clone(), toc.clone());
                match cx
                    .background_spawn(async move { audio_cd::look_up_gnudb(&id, &toc) })
                    .await
                {
                    Ok(found) => {
                        if found.is_some() {
                            tracing::info!("CD found on GnuDB");
                            failed = false;
                        }
                        release = found;
                    }
                    Err(e) => {
                        tracing::warn!(error = %e, "can't look the CD up on GnuDB");
                        failed = true;
                    }
                }
            }
            let for_cover = release.clone();
            let _ = this.update(cx, |view, cx| {
                if let Some(cd) = view.audio_cds.iter_mut().find(|c| c.disc_id == disc_id) {
                    cd.release = release;
                    cd.looking_up = false;
                    cd.lookup_failed = failed;
                    cx.notify();
                }
            });
            let Some(release) = for_cover else { return };
            let id = disc_id.clone();
            let theaudiodb = this
                .update(cx, |view, _| view.config.audio.download_art)
                .unwrap_or(false);
            let cover = cx
                .background_spawn(async move { audio_cd::cover(&id, &release, theaudiodb) })
                .await;
            let _ = this.update(cx, |view, cx| {
                if let Some(cd) = view.audio_cds.iter_mut().find(|c| c.disc_id == disc_id) {
                    cd.cover = cover;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(in crate::ui) fn retry_cd_lookup(&mut self, cx: &mut Context<Self>) {
        if let Some(disc_id) = self.audio_cds.first().map(|c| c.disc_id.clone()) {
            self.look_up_cd(disc_id, cx);
            cx.notify();
        }
    }

    /// True when something else needs the drive: a song from the disc that's playing or opening, or
    /// an import.
    pub(super) fn cd_drive_busy(&self, device: &Path) -> bool {
        let from_drive =
            |path: &Path| bloom_media::cd::parse_track_path(path).is_some_and(|(d, _)| d == device);
        self.cd_import.as_ref().is_some_and(|i| i.device == device)
            || self.cd_song_opening.as_deref() == Some(device)
            || self
                .song
                .as_ref()
                .is_some_and(|s| !s.player.finished() && from_drive(&s.track.path))
    }

    /// Only with "Show waveform" on, one disc at a time, while nothing else needs its drive.
    /// Measuring stops the moment something does and resumes with the remaining tracks once the
    /// drive is free.
    pub(super) fn sync_cd_waveforms(&mut self, cx: &mut Context<Self>) {
        if let Some(m) = &self.cd_measuring {
            let still_in = self
                .audio_cds
                .iter()
                .any(|c| c.device == m.device && c.disc_id == m.disc_id);
            if still_in && self.config.audio.waveform && !self.cd_drive_busy(&m.device) {
                return;
            }
            tracing::debug!(disc = %m.disc_id, "stopped measuring the CD's waveforms");
            m.cancel.store(true, Ordering::Relaxed);
            self.cd_measuring = None;
        }
        if !self.config.audio.waveform {
            return;
        }
        let next = self.audio_cds.iter().find_map(|cd| {
            if self.cd_drive_busy(&cd.device) || self.cd_measure_failed.contains(&cd.disc_id) {
                return None;
            }
            let known = self.cd_waveforms.get(&cd.disc_id);
            let missing: Vec<bloom_media::cd::CdTrack> = cd
                .tracks
                .iter()
                .filter(|t| !known.is_some_and(|w| w.contains_key(&t.number)))
                .copied()
                .collect();
            (!missing.is_empty()).then(|| (cd.device.clone(), cd.disc_id.clone(), missing))
        });
        let Some((device, disc_id, missing)) = next else {
            return;
        };
        tracing::info!(disc = %disc_id, tracks = missing.len(), "measuring the CD's waveforms");
        let cancel = Arc::new(AtomicBool::new(false));
        let (tx, rx) = async_channel::unbounded();
        let spawned = {
            let (device, cancel) = (device.clone(), cancel.clone());
            std::thread::Builder::new()
                .name("bloom-cd-waveforms".into())
                .spawn(move || {
                    let result = bloom_media::cd::waveforms(
                        &device,
                        &missing,
                        WAVEFORM_SLICES,
                        &mut |number, levels| {
                            let _ = tx.send_blocking(Ok((number, levels)));
                        },
                        &cancel,
                    );
                    // We cancelled it ourselves, so it isn't a failure.
                    if let Err(e) = result
                        && !cancel.load(Ordering::Relaxed)
                    {
                        let _ = tx.send_blocking(Err(e));
                    }
                })
        };
        if let Err(e) = spawned {
            tracing::warn!(error = %e, "can't measure the CD's waveforms");
            return;
        }
        let id = disc_id.clone();
        let task = cx.spawn(async move |this, cx| {
            while let Ok(measured) = rx.recv().await {
                let carry_on =
                    this.update(cx, |view, cx| view.cd_waveform_measured(&id, measured, cx));
                if !matches!(carry_on, Ok(true)) {
                    return;
                }
            }
            let _ = this.update(cx, |view, _| {
                if view.cd_measuring.as_ref().is_some_and(|m| m.disc_id == id) {
                    tracing::info!(disc = %id, "measured the CD's waveforms");
                    view.cd_measuring = None;
                }
            });
        });
        self.cd_measuring = Some(CdMeasuring {
            device,
            disc_id,
            cancel,
            _task: task,
        });
    }

    /// Returns false once no more results are coming.
    pub(super) fn cd_waveform_measured(
        &mut self,
        disc_id: &str,
        measured: Result<(u8, Vec<f32>), String>,
        cx: &mut Context<Self>,
    ) -> bool {
        let (number, levels) = match measured {
            Ok(m) => m,
            Err(e) => {
                tracing::warn!(disc = %disc_id, error = %e, "can't measure the CD's waveforms");
                self.cd_measure_failed.insert(disc_id.to_string());
                self.cd_measuring = None;
                return false;
            }
        };
        let waveforms = self.cd_waveforms.entry(disc_id.to_string()).or_default();
        waveforms.insert(number, levels.into());
        let (id, saved) = (disc_id.to_string(), waveforms.clone());
        cx.background_executor()
            .spawn(async move { crate::cd_waveforms::save(&id, &saved) })
            .detach();
        true
    }

    pub(super) fn cd_removed(&mut self, device: &Path, cx: &mut Context<Self>) {
        let from_cd =
            |path: &Path| bloom_media::cd::parse_track_path(path).is_some_and(|(d, _)| d == device);
        let queued = self.song_queue.len();
        self.song_queue.retain(|s| !from_cd(&s.track.path));
        if self.song.as_ref().is_some_and(|s| from_cd(&s.track.path)) {
            self.stop_song(cx);
        } else if self.song_queue.len() != queued {
            self.queues_changed(cx);
        }
        if let Some(import) = self.cd_import.as_ref().filter(|i| i.device == device) {
            import.cancel.store(true, Ordering::Relaxed);
        }
        self.sync_cd_waveforms(cx);
        if self.audio_cds.is_empty() {
            self.cd_folder_dialog = false;
            self.cd_menu = None;
            self.cd_selected.clear();
            self.cd_anchor = None;
            if self.sidebar_item == SidebarItem::AudioCd {
                self.sidebar_item = SidebarItem::Music;
            }
        }
    }

    /// `from` is a track index. The rest of the disc follows as an album.
    pub(in crate::ui) fn play_cd(&mut self, from: usize, cx: &mut Context<Self>) {
        let count = self.audio_cds.first().map_or(0, |cd| cd.tracks.len());
        self.play_cd_tracks((from..count).collect(), cx);
    }

    /// `tracks` are indexes, played in order as an album.
    pub(super) fn play_cd_tracks(&mut self, tracks: Vec<usize>, cx: &mut Context<Self>) {
        let Some(cd) = self.audio_cds.first() else {
            return;
        };
        if self
            .cd_import
            .as_ref()
            .is_some_and(|i| i.device == cd.device)
        {
            self.show_notice(t!("cd.busy"), cx);
            return;
        }
        let (artist, album) = (audio_cd_ui::artist_name(cd), audio_cd_ui::album_name(cd));
        let disc = cd.release.as_ref().map(|r| r.disc);
        let songs: Vec<SongChoice> = tracks
            .iter()
            .enumerate()
            .filter_map(|(k, &i)| Some((k, i, cd.tracks.get(i)?)))
            .map(|(k, i, t)| SongChoice {
                track: TrackEntry {
                    path: bloom_media::cd::track_path(&cd.device, t.number),
                    title: audio_cd_ui::track_title(cd, i),
                    number: Some(u32::from(t.number)),
                    disc,
                    duration_ms: t.duration().as_millis() as u64,
                    artist: cd.guest_artist(i).map(str::to_string),
                },
                artist: artist.clone(),
                album: album.clone(),
                cover: cd.cover.clone(),
                album_key: None,
                from_album: k > 0,
            })
            .collect();
        if songs.is_empty() {
            return;
        }
        let choice = PlayChoice::Songs(songs);
        if self.song.is_some() {
            self.choose_while_playing(choice, cx);
        } else {
            self.play_choice(choice, cx);
        }
    }

    pub(in crate::ui) fn close_cd_folder_dialog(&mut self, cx: &mut Context<Self>) {
        self.cd_folder_dialog = false;
        cx.notify();
    }

    /// Plain click selects only this track, Ctrl toggles it, Shift selects the run from the last
    /// click. Double-click or Enter plays the disc from here.
    pub(in crate::ui) fn click_cd_track(
        &mut self,
        i: usize,
        click: RowClick,
        cx: &mut Context<Self>,
    ) {
        let modifiers = match click {
            RowClick::Select(modifiers) => modifiers,
            RowClick::Activate => {
                self.cd_anchor = Some(i);
                self.play_cd(i, cx);
                cx.notify();
                return;
            }
            RowClick::Nothing => return,
        };
        if modifiers.shift {
            let from = self.cd_anchor.unwrap_or(i);
            if !modifiers.control {
                self.cd_selected.clear();
            }
            self.cd_selected.extend(from.min(i)..=from.max(i));
        } else if modifiers.control {
            if !self.cd_selected.remove(&i) {
                self.cd_selected.insert(i);
            }
            self.cd_anchor = Some(i);
        } else {
            self.cd_selected = BTreeSet::from([i]);
            self.cd_anchor = Some(i);
        }
        cx.notify();
    }

    /// The menu acts on the selection, or only this track if it isn't selected.
    pub(in crate::ui) fn open_cd_track_menu(
        &mut self,
        i: usize,
        at: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        if !self.cd_selected.contains(&i) {
            self.cd_selected = BTreeSet::from([i]);
            self.cd_anchor = Some(i);
        }
        self.cd_menu = Some(CdMenu { at });
        self.song_menu = None;
        self.video_menu = None;
        self.quick_menu = None;
        cx.notify();
    }

    pub(in crate::ui) fn close_cd_menu(&mut self, cx: &mut Context<Self>) {
        self.cd_menu = None;
        cx.notify();
    }

    pub(in crate::ui) fn play_selected_cd_tracks(&mut self, cx: &mut Context<Self>) {
        let tracks: Vec<usize> = self.cd_selected.iter().copied().collect();
        match tracks.as_slice() {
            [only] => self.play_cd(*only, cx),
            _ => self.play_cd_tracks(tracks, cx),
        }
    }

    pub(in crate::ui) fn import_selected_cd_tracks(&mut self, cx: &mut Context<Self>) {
        let tracks = self.cd_selected.iter().copied().collect();
        self.import_cd_tracks(tracks, cx);
    }

    pub(in crate::ui) fn select_all_cd_tracks(&mut self, cx: &mut Context<Self>) {
        let count = self.audio_cds.first().map_or(0, |cd| cd.tracks.len());
        self.cd_selected = (0..count).collect();
        cx.notify();
    }

    pub(in crate::ui) fn eject_cd(&mut self, cx: &mut Context<Self>) {
        let Some(device) = self.audio_cds.first().map(|c| c.device.clone()) else {
            return;
        };
        if let Some(import) = self.cd_import.as_ref().filter(|i| i.device == device) {
            import.cancel.store(true, Ordering::Relaxed);
        }
        cx.spawn(async move |this, cx| {
            let target = device.clone();
            let result = cx
                .background_spawn(async move { drives::eject(&target) })
                .await;
            if let Err(e) = result {
                tracing::warn!(device = %device.display(), error = %e, "eject failed");
                let _ = this.update(cx, |view, cx| {
                    view.show_notice(
                        t!("discs.eject_failed", device = device.display(), error = e),
                        cx,
                    );
                });
            }
        })
        .detach();
    }
}
