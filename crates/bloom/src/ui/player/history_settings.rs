//! Privacy: history exclusions and clearing history.

use super::*;

impl PlayerView {
    pub(in crate::ui) fn exclusion_key(&mut self, ev: &gpui::KeyDownEvent, cx: &mut Context<Self>) {
        let privacy = &mut self.privacy;
        match privacy.field.key(&mut privacy.text, ev, cx) {
            Edit::Submit => self.add_exclusion(cx),
            Edit::Changed => self.privacy.error = None,
            Edit::Moved => {}
            Edit::Ignored => return, // not ours (e.g. Esc closes settings)
        }
        cx.stop_propagation();
        cx.notify();
    }

    pub(in crate::ui) fn exclusion_parts(&mut self) -> (&mut TextField, &str) {
        (&mut self.privacy.field, &self.privacy.text)
    }

    pub(in crate::ui) fn set_exclusion_regex(&mut self, regex: bool, cx: &mut Context<Self>) {
        self.privacy.regex = regex;
        self.privacy.error = None;
        cx.notify();
    }

    /// Also forgets anything the new pattern matches.
    pub(in crate::ui) fn add_exclusion(&mut self, cx: &mut Context<Self>) {
        let text = self.privacy.text.trim();
        if text.is_empty() {
            return;
        }
        match HistoryExclusion::new(text, self.privacy.regex) {
            Ok(pattern) => {
                if !self.config.privacy.never_remember.contains(&pattern) {
                    self.config.privacy.never_remember.push(pattern);
                    self.save_settings();
                }
                self.privacy.text.clear();
                self.privacy.error = None;
                self.apply_exclusions();
            }
            Err(e) => {
                tracing::debug!(error = %e, "invalid history pattern");
                self.privacy.error = Some(t!("settings.never_remember_bad_regex").into());
            }
        }
        cx.notify();
    }

    pub(in crate::ui) fn remove_exclusion(&mut self, index: usize, cx: &mut Context<Self>) {
        let patterns = &mut self.config.privacy.never_remember;
        if index < patterns.len() {
            patterns.remove(index);
            self.save_settings();
        }
        cx.notify();
    }

    /// Also clears the session if it matches.
    pub(super) fn apply_exclusions(&mut self) {
        let privacy = &self.config.privacy;
        self.recent
            .forget(|e| privacy.excludes(&e.source, e.name.as_deref()));
        self.recent_songs
            .forget(|s| privacy.excludes(&s.song.path, Some(&s.song.title)));
        if let Some(path) = &self.recent_path {
            self.recent.save(path);
        }
        if let Some(path) = &self.recent_songs_path {
            self.recent_songs.save(path);
        }
        if let Some(path) = &self.session_path {
            let playing_excluded = self.source.as_ref().is_some_and(|s| !self.remembers(s));
            let saved_excluded =
                Session::load(path).is_some_and(|s| privacy.excludes(&s.source, None));
            if playing_excluded || saved_excluded {
                Session::clear(path);
            }
        }
    }

    /// Clears the recent list (with its positions and track choices), the "Restart playback"
    /// session, learned disc regions, song play counts and downloaded subtitles.
    pub(in crate::ui) fn clear_history(&mut self, cx: &mut Context<Self>) {
        self.recent.clear();
        self.forget_frames(cx);
        self.disc_regions.clear();
        if let Some(path) = &self.disc_regions_path {
            self.disc_regions.save(path);
        }
        self.play_stats.clear();
        self.save_play_stats(cx);
        self.recent_songs.clear();
        self.save_recent_songs(cx);
        if let Some(path) = &self.recent_path {
            self.recent.save(path);
        }
        if let Some(path) = &self.session_path {
            Session::clear(path);
        }
        if let Some(path) = &self.queues_path {
            queues::clear(path);
            self.queues_saved.clear();
        }
        crate::subtitles::clear_cache();
        self.privacy.cleared = true;
        cx.notify();
    }
}
