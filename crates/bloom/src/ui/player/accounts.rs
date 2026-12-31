//! Libre.fm and token-based scrobbling accounts.

use super::*;

impl PlayerView {
    /// The token is usually pasted. It's saved on every change, with surrounding spaces trimmed.
    pub(in crate::ui) fn token_key(&mut self, ev: &gpui::KeyDownEvent, cx: &mut Context<Self>) {
        let lb = &mut self.config.integrations.listenbrainz;
        let mut token = lb.token.clone().unwrap_or_default();
        if self.integrations.token_field.key(&mut token, ev, cx) == Edit::Ignored {
            return; // not ours (e.g. Esc closes settings)
        }
        let token = Some(token.trim().to_string()).filter(|t| !t.is_empty());
        if token != lb.token {
            lb.token = token;
            self.save_settings();
            self.sync_scrobbler();
        }
        cx.stop_propagation();
        cx.notify();
    }

    pub(in crate::ui) fn token_parts(&mut self) -> (&mut TextField, &str) {
        (
            &mut self.integrations.token_field,
            self.config
                .integrations
                .listenbrainz
                .token
                .as_deref()
                .unwrap_or_default(),
        )
    }

    /// Gets a token from Libre.fm and opens the page where the user approves Bloom, then polls
    /// every few seconds for a while until they do.
    pub(in crate::ui) fn connect_librefm(&mut self, cx: &mut Context<Self>) {
        self.integrations.librefm = LibreFmLink::Starting;
        cx.notify();
        let executor = cx.background_executor().clone();
        self._librefm_link = Some(cx.spawn(async move |this, cx| {
            let begun = executor.spawn(async { scrobble::librefm::begin() }).await;
            let (token, url) = match begun {
                Ok(b) => b,
                Err(e) => {
                    tracing::warn!(error = %e, "can't connect to Libre.fm");
                    let _ = this.update(cx, |view, cx| {
                        view.integrations.librefm =
                            LibreFmLink::Failed(t!("settings.librefm.failed", error = e).into());
                        cx.notify();
                    });
                    return;
                }
            };
            let opened = this.update(cx, |view, cx| {
                cx.open_url(&url);
                view.integrations.librefm = LibreFmLink::Waiting { url };
                cx.notify();
            });
            if opened.is_err() {
                return;
            }
            let mut tries = 0;
            let outcome = loop {
                executor.timer(LIBREFM_ASK_EVERY).await;
                tries += 1;
                let token = token.clone();
                match executor
                    .spawn(async move { scrobble::librefm::session(&token) })
                    .await
                {
                    Ok(scrobble::librefm::Session::Ready { user, key }) => break Ok((user, key)),
                    Ok(scrobble::librefm::Session::Waiting) if tries < LIBREFM_ASKS => {}
                    Ok(scrobble::librefm::Session::Waiting) => {
                        break Err(t!("settings.librefm.timed_out").into_owned());
                    }
                    Err(e) => break Err(t!("settings.librefm.failed", error = e).into_owned()),
                }
            };
            let _ = this.update(cx, |view, cx| {
                match outcome {
                    Ok((user, key)) => {
                        view.integrations.librefm = LibreFmLink::Idle;
                        view.update_config(
                            |c| {
                                let lfm = &mut c.integrations.librefm;
                                lfm.username = Some(user);
                                lfm.session = Some(key);
                                lfm.scrobble = true;
                            },
                            cx,
                        );
                    }
                    Err(e) => {
                        tracing::warn!(error = %e, "Libre.fm not connected");
                        view.integrations.librefm = LibreFmLink::Failed(e.into());
                    }
                }
                view._librefm_link = None;
                cx.notify();
            });
        }));
    }

    pub(in crate::ui) fn cancel_librefm(&mut self, cx: &mut Context<Self>) {
        self._librefm_link = None;
        self.integrations.librefm = LibreFmLink::Idle;
        cx.notify();
    }

    /// Only forgets the account locally; revoking Bloom's access happens on Libre.fm's site.
    pub(in crate::ui) fn disconnect_librefm(&mut self, cx: &mut Context<Self>) {
        self.cancel_librefm(cx);
        self.update_config(|c| c.integrations.librefm = Default::default(), cx);
    }

    pub(in crate::ui) fn toggle_token_visible(&mut self, cx: &mut Context<Self>) {
        self.integrations.show_token = !self.integrations.show_token;
        cx.notify();
    }
}
