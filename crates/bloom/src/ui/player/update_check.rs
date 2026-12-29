//! Checking for, installing and restarting into updates.

use super::*;

impl PlayerView {
    pub(in crate::ui) fn check_for_updates_at_start(&mut self, cx: &mut Context<Self>) {
        if self.config.general.check_for_updates {
            self.check_for_update(false, cx);
        }
    }

    /// `asked` means the user asked from Settings, so the answer is shown even over a film.
    pub(in crate::ui) fn check_for_update(&mut self, asked: bool, cx: &mut Context<Self>) {
        if !self.install.checks()
            || matches!(
                self.update_state,
                UpdateState::Checking | UpdateState::Installing(..) | UpdateState::Installed(_)
            )
        {
            return;
        }
        tracing::info!(install = ?self.install, "looking for updates");
        self.update_state = UpdateState::Checking;
        cx.notify();
        let install = self.install.clone();
        let checking = cx
            .background_executor()
            .spawn(async move { crate::updates::check(&install) });
        cx.spawn(async move |this, cx| {
            let found = checking.await;
            let _ = this.update(cx, |view, cx| {
                view.update_state = match found {
                    Ok(Some(release)) => {
                        tracing::info!(version = %release.version, file = ?release.download.as_ref().map(|d| &d.name), "update available");
                        if asked || view.source.is_none() {
                            view.update_prompt = true;
                        } else {
                            // Don't put it over what's playing; it shows in Settings.
                            view.show_notice(
                                t!("update.notice", version = release.version),
                                cx,
                            );
                        }
                        UpdateState::Available(release)
                    }
                    Ok(None) => UpdateState::UpToDate,
                    Err(e) => {
                        tracing::warn!(error = format!("{e:#}"), "couldn't check for updates");
                        UpdateState::Failed(None, format!("{e:#}"))
                    }
                };
                cx.notify();
            });
        })
        .detach();
    }

    /// Runs on its own thread.
    pub(in crate::ui) fn install_update(&mut self, cx: &mut Context<Self>) {
        let release = match &self.update_state {
            UpdateState::Available(r) | UpdateState::Failed(Some(r), _) => r.clone(),
            _ => return,
        };
        enum Progress {
            Downloaded(f32),
            Done(Result<(), String>),
        }
        self.update_state = UpdateState::Installing(release.clone(), 0.0);
        self.update_prompt = true;
        cx.notify();
        let (tx, rx) = async_channel::unbounded();
        let install = self.install.clone();
        let spawned = std::thread::Builder::new().name("update".into()).spawn({
            let release = release.clone();
            move || {
                let last = std::cell::Cell::new(u32::MAX);
                let result = crate::updates::install(&install, &release, |p| {
                    let percent = (p * 100.0) as u32;
                    if last.replace(percent) != percent {
                        let _ = tx.send_blocking(Progress::Downloaded(p));
                    }
                });
                if let Err(e) = &result {
                    tracing::warn!(error = format!("{e:#}"), "update failed");
                }
                let _ = tx.send_blocking(Progress::Done(result.map_err(|e| format!("{e:#}"))));
            }
        });
        if let Err(e) = spawned {
            self.update_state = UpdateState::Failed(Some(release), e.to_string());
            return;
        }
        cx.spawn(async move |this, cx| {
            while let Ok(progress) = rx.recv().await {
                let gone = this
                    .update(cx, |view, cx| {
                        match progress {
                            Progress::Downloaded(p) => {
                                if let UpdateState::Installing(_, at) = &mut view.update_state {
                                    *at = p;
                                }
                            }
                            Progress::Done(Ok(())) => {
                                view.update_state = UpdateState::Installed(release.clone());
                                view.update_prompt = true;
                            }
                            Progress::Done(Err(e)) => {
                                view.update_state = UpdateState::Failed(Some(release.clone()), e);
                                view.update_prompt = true;
                            }
                        }
                        cx.notify();
                    })
                    .is_err();
                if gone {
                    break;
                }
            }
        })
        .detach();
    }

    pub(in crate::ui) fn show_update(&mut self, cx: &mut Context<Self>) {
        self.update_prompt = true;
        cx.notify();
    }

    /// Any download keeps going in the background.
    pub(in crate::ui) fn dismiss_update(&mut self, cx: &mut Context<Self>) {
        self.update_prompt = false;
        cx.notify();
    }

    /// The updated Bloom starts once this one has quit.
    pub(in crate::ui) fn restart_for_update(&mut self, cx: &mut Context<Self>) {
        match crate::updates::restart(&self.install) {
            Ok(()) => cx.quit(),
            Err(e) => {
                tracing::warn!(error = %e, "couldn't restart");
                self.update_prompt = false;
                self.show_notice(t!("update.restart_failed"), cx);
            }
        }
    }
}
