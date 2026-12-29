//! Importing (ripping) audio CDs.

use super::*;

/// Runs on the import thread. It asks AccurateRip about the disc, finds the drive's read offset if
/// we don't know it yet, then rips, tags and checks each track. If the first pass read fast, any
/// track that doesn't match AccurateRip is read again carefully.
pub(super) fn import_cd(
    job: &mut CdImportJob,
    tx: &async_channel::Sender<ImportEvent>,
    cancel: &AtomicBool,
) -> Result<(), String> {
    let CdImportJob {
        device,
        toc,
        plan,
        tracks,
        secure,
        format,
        known_offset,
        silent_tracks,
        silence_title,
    } = job;
    let (device, secure, format) = (device.as_path(), *secure, *format);
    use bloom_media::{accuraterip, cd};
    let pressings = audio_cd::accuraterip(toc).unwrap_or_else(|e| {
        tracing::warn!(error = %e, "can't check the rip against AccurateRip");
        Vec::new()
    });
    let mut offset = *known_offset;
    if offset.is_none() && !pressings.is_empty() {
        let _ = tx.send_blocking(ImportEvent::Phase(ImportPhase::FindingOffset));
        match cd::find_drive_offset(device, toc, &pressings, cancel) {
            Ok(Some(found)) => {
                offset = Some(found);
                let _ = tx.send_blocking(ImportEvent::Offset(found));
            }
            Ok(None) => tracing::info!("couldn't find the CD drive's read offset"),
            Err(_) if cancel.load(Ordering::Relaxed) => return Err("cancelled".into()),
            Err(e) => tracing::warn!(error = %e, "couldn't find the CD drive's read offset"),
        }
    }
    // Group track indexes into output files, dropping or combining silent tracks as configured.
    let pieces = if *silent_tracks == crate::config::CdSilentTracks::Keep {
        tracks.iter().map(|&i| i..i + 1).collect()
    } else {
        // Scan every track, not only the chosen ones, so numbering matches the disc as it would be
        // without its silent tracks.
        let _ = tx.send_blocking(ImportEvent::Phase(ImportPhase::FindingSilence));
        let disc: Vec<cd::CdTrack> = plan.rips.iter().map(|r| r.track).collect();
        let silent = cd::silent_tracks(
            device,
            &disc,
            &mut |j, f| {
                let _ = tx.send_blocking(ImportEvent::Progress(j, f));
            },
            cancel,
        )?;
        let all: Vec<usize> = (0..disc.len()).collect();
        plan.renumber(&audio_cd::pieces(&all, &silent, *silent_tracks));
        let pieces = audio_cd::pieces(tracks, &silent, *silent_tracks);
        let quiet: Vec<usize> = tracks.iter().copied().filter(|&i| silent[i]).collect();
        if !quiet.is_empty() {
            tracing::info!(tracks = ?quiet, mode = ?silent_tracks, "silent CD tracks");
        }
        pieces
    };
    for run in pieces.iter().filter(|r| r.len() > 1) {
        plan.combine(run.clone(), silence_title);
    }
    let plan = &*plan;
    let firsts: Vec<usize> = pieces.iter().map(|r| r.start).collect();
    let _ = tx.send_blocking(ImportEvent::Planned(firsts.clone()));
    let combined = |i: usize| pieces.iter().any(|r| r.start == i && r.len() > 1);
    let check = |i: usize, sums| {
        // A combined run's checksum won't match anyone else's rip, so don't check it.
        if pressings.is_empty() || combined(i) {
            TrackCheck::Unchecked
        } else {
            accuraterip::confidence(&pressings, i, sums)
                .map_or(TrackCheck::Mismatch, TrackCheck::Accurate)
        }
    };
    let finish = |i: usize, check: TrackCheck| {
        if let Err(e) = plan.tag(i) {
            tracing::warn!(error = %e, "can't tag an imported track");
        }
        let _ = tx.send_blocking(ImportEvent::Checked(i, check));
    };
    let offset = offset.unwrap_or(0);
    let _ = tx.send_blocking(ImportEvent::Phase(ImportPhase::Ripping));
    let mut mismatched = Vec::new();
    let rips: Vec<cd::Rip> = firsts.iter().map(|&i| plan.rips[i].clone()).collect();
    cd::rip(
        device,
        cd::RipOptions {
            secure,
            offset,
            format,
        },
        &rips,
        &mut |j, f| {
            let _ = tx.send_blocking(ImportEvent::Progress(j, f));
        },
        &mut |j, sums| {
            let i = firsts[j];
            let checked = check(i, sums);
            if checked == TrackCheck::Mismatch {
                mismatched.push(i);
            }
            finish(i, checked);
        },
        cancel,
    )?;
    if secure || mismatched.is_empty() {
        return Ok(());
    }
    tracing::info!(tracks = ?mismatched, "reading tracks that don't match AccurateRip again");
    let _ = tx.send_blocking(ImportEvent::Phase(ImportPhase::Rereading(
        mismatched.clone(),
    )));
    let rips: Vec<cd::Rip> = mismatched.iter().map(|&i| plan.rips[i].clone()).collect();
    cd::rip(
        device,
        cd::RipOptions {
            secure: true,
            offset,
            format,
        },
        &rips,
        &mut |j, f| {
            let _ = tx.send_blocking(ImportEvent::Progress(j, f));
        },
        &mut |j, sums| {
            let i = mismatched[j];
            finish(i, check(i, sums));
        },
        cancel,
    )
}

impl PlayerView {
    /// Goes straight to the music folder, or asks which one if there are several.
    pub(in crate::ui) fn import_cd(&mut self, cx: &mut Context<Self>) {
        let count = self.audio_cds.first().map_or(0, |cd| cd.tracks.len());
        self.import_cd_tracks((0..count).collect(), cx);
    }

    /// `tracks` are indexes into the disc.
    pub(super) fn import_cd_tracks(&mut self, tracks: Vec<usize>, cx: &mut Context<Self>) {
        if self.cd_import.is_some() || tracks.is_empty() {
            return;
        }
        self.cd_import_tracks = tracks;
        let roots = self.config.audio.roots();
        match roots.as_slice() {
            [] => {
                self.show_notice(t!("cd.no_folders"), cx);
                self.open_library_settings(cx);
            }
            [root] => self.start_cd_import(root.clone(), cx),
            _ => {
                self.cd_folder_dialog = true;
                cx.notify();
            }
        }
    }

    /// Runs on its own thread.
    pub(in crate::ui) fn start_cd_import(&mut self, root: PathBuf, cx: &mut Context<Self>) {
        self.cd_folder_dialog = false;
        let Some(cd) = self.audio_cds.first() else {
            return;
        };
        if self.cd_import.is_some() {
            return;
        }
        let device = cd.device.clone();
        let album = audio_cd_ui::album_name(cd);
        let toc = cd.toc.clone();
        let tracks_on_disc = cd.tracks.len();
        let mut indexes = std::mem::take(&mut self.cd_import_tracks);
        indexes.retain(|&i| i < tracks_on_disc);
        if indexes.is_empty() {
            indexes = (0..tracks_on_disc).collect();
        }
        let format = self.config.audio.cd_format.audio_format();
        let plan = audio_cd::Import::plan(
            cd,
            &root,
            format.extension(),
            &t!("cd.unknown_artist"),
            &t!("cd.unknown_album"),
            |n| t!("cd.track", n = n).into_owned(),
        );
        // The drive can't play a track and rip at the same time.
        let playing_it = self
            .song
            .as_ref()
            .and_then(|s| bloom_media::cd::parse_track_path(&s.track.path))
            .is_some_and(|(d, _)| d == device);
        if playing_it {
            self.stop_song(cx);
        }
        let secure = self.config.audio.cd_import == crate::config::CdImportMode::Secure;
        // Use the drive's read offset if it's been found before.
        let model = drives::drives()
            .into_iter()
            .find(|d| d.device == device)
            .and_then(|d| d.model);
        let known_offset = model
            .as_ref()
            .and_then(|m| self.config.audio.drive_offsets.get(m).copied());
        if let Some(cd) = self.audio_cds.iter_mut().find(|c| c.device == device) {
            cd.checks.resize(tracks_on_disc, None);
            for &i in &indexes {
                cd.checks[i] = None;
            }
        }
        self.cd_selected.clear();
        self.cd_anchor = None;
        let cancel = Arc::new(AtomicBool::new(false));
        self.cd_import = Some(CdImport {
            device: device.clone(),
            folder: plan.folder.clone(),
            indexes: indexes.clone(),
            phase: ImportPhase::Preparing,
            track: 0,
            fraction: 0.,
            tracks: indexes.len(),
            tracks_on_disc,
            whole: indexes.len() == tracks_on_disc,
            cancel: cancel.clone(),
        });
        // The drive is needed for importing, so stop measuring waveforms.
        self.sync_cd_waveforms(cx);
        let job = CdImportJob {
            device,
            toc,
            plan,
            tracks: indexes,
            secure,
            format,
            known_offset,
            silent_tracks: self.config.audio.cd_silent_tracks,
            silence_title: t!("cd.silence").into_owned(),
        };
        let (tx, rx) = async_channel::unbounded();
        let spawned = std::thread::Builder::new()
            .name("bloom-cd-import".into())
            .spawn(move || {
                let mut job = job;
                let result = import_cd(&mut job, &tx, &cancel);
                if result.is_ok() {
                    job.plan.place_cover();
                }
                let _ = tx.send_blocking(ImportEvent::Done(result));
            });
        if let Err(e) = spawned {
            self.cd_import = None;
            self.show_notice(t!("cd.import_failed", error = e), cx);
            return;
        }
        cx.spawn(async move |this, cx| {
            while let Ok(event) = rx.recv().await {
                if this
                    .update(cx, |view, cx| {
                        view.cd_import_event(event, &album, model.as_deref(), cx)
                    })
                    .is_err()
                {
                    return;
                }
            }
        })
        .detach();
        cx.notify();
    }

    pub(super) fn cd_import_event(
        &mut self,
        event: ImportEvent,
        album: &str,
        drive: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        match event {
            ImportEvent::Phase(phase) => {
                if let Some(import) = &mut self.cd_import {
                    import.phase = phase;
                    import.track = 0;
                    import.fraction = 0.;
                }
            }
            ImportEvent::Progress(track, fraction) => {
                if let Some(import) = &mut self.cd_import {
                    import.track = track;
                    import.fraction = fraction;
                }
            }
            ImportEvent::Checked(i, check) => {
                let device = self.cd_import.as_ref().map(|im| im.device.clone());
                if let Some(slot) = self
                    .audio_cds
                    .iter_mut()
                    .find(|c| Some(&c.device) == device.as_ref())
                    .and_then(|c| c.checks.get_mut(i))
                {
                    *slot = Some(check);
                }
            }
            ImportEvent::Planned(firsts) => {
                if let Some(import) = &mut self.cd_import {
                    import.tracks = firsts.len();
                    import.indexes = firsts;
                }
            }
            ImportEvent::Offset(offset) => {
                tracing::info!(drive, offset, "found the CD drive's read offset");
                if let Some(drive) = drive {
                    self.config
                        .audio
                        .drive_offsets
                        .insert(drive.to_string(), offset);
                    self.save_settings();
                }
            }
            ImportEvent::Done(result) => {
                let Some(import) = self.cd_import.take() else {
                    return;
                };
                // The drive is free again, so measuring can resume.
                self.sync_cd_waveforms(cx);
                match result {
                    Ok(()) => {
                        tracing::info!(folder = %import.folder.display(), "CD imported");
                        let cd = self.audio_cds.iter().find(|c| c.device == import.device);
                        let checks: Vec<TrackCheck> = cd
                            .map(|c| {
                                import
                                    .indexes
                                    .iter()
                                    .filter_map(|&i| c.checks.get(i).copied().flatten())
                                    .collect()
                            })
                            .unwrap_or_default();
                        let some = !import.whole;
                        let count = checks.len();
                        let mismatched = checks
                            .iter()
                            .filter(|c| **c == TrackCheck::Mismatch)
                            .count();
                        let accurate = checks.iter().all(|c| matches!(c, TrackCheck::Accurate(_)));
                        let notice = if mismatched > 0 {
                            t!(
                                "cd.imported_mismatch",
                                album = album,
                                n = mismatched,
                                count = count
                            )
                        } else if accurate && count > 0 && !some {
                            t!("cd.imported_accurate", album = album)
                        } else if let (true, [only], Some(cd)) =
                            (some, import.indexes.as_slice(), cd)
                        {
                            t!(
                                "cd.imported_track",
                                title = audio_cd_ui::track_title(cd, *only)
                            )
                        } else if some {
                            t!(
                                "cd.imported_tracks",
                                album = album,
                                count = import.indexes.len()
                            )
                        } else {
                            t!("cd.imported", album = album)
                        };
                        self.show_notice(notice, cx);
                    }
                    Err(_) if import.cancel.load(Ordering::Relaxed) => {
                        self.show_notice(t!("cd.import_cancelled"), cx);
                    }
                    Err(e) => {
                        tracing::warn!(error = %e, "CD import failed");
                        self.show_notice(t!("cd.import_failed", error = e), cx);
                    }
                }
            }
        }
        cx.notify();
    }

    pub(in crate::ui) fn cancel_cd_import(&mut self, cx: &mut Context<Self>) {
        if let Some(import) = &self.cd_import {
            import.cancel.store(true, Ordering::Relaxed);
        }
        cx.notify();
    }
}
