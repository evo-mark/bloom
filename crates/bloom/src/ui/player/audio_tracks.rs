//! Audio tracks: the media menu, choosing and remembering audio streams, and secondary audio.

use super::*;

impl PlayerView {
    pub(super) fn media_menu_model(&self, tab: MediaTab) -> MediaMenuModel {
        let video = self
            .streams
            .video
            .first()
            .map(|v| {
                let mut rows = vec![(t!("media.codec").into(), v.codec().into())];
                if let Some(r) = v.resolution() {
                    rows.push((t!("media.resolution").into(), r.into()));
                }
                if let Some(f) = v.frame_rate() {
                    rows.push((t!("media.frame_rate").into(), f.into()));
                }
                rows
            })
            .unwrap_or_default();
        let audio = self.audio_choices();
        let secondary = self.secondary.as_ref().map(|s| SecondaryView {
            name: s.name.clone().into(),
            gain: s.gain,
            offset_ms: s.offset_ms,
        });
        MediaMenuModel {
            tab,
            playback: self.playback_view(),
            transition: self.media_transition.filter(|(from, _)| *from != tab),
            video,
            audio,
            secondary,
            subtitles: self.subtitle_choices(),
        }
    }

    /// Shared by the media panel's Audio tab and the video menu's Audio submenu, with the playing
    /// track ticked.
    pub(super) fn audio_choices(&self) -> Vec<AudioChoice> {
        self.streams
            .audio
            .iter()
            .map(|a| {
                let mut detail = a.codec().to_string();
                if let Some(ch) = a.channels() {
                    detail.push_str(&format!(" · {ch}"));
                }
                AudioChoice {
                    number: a.number,
                    label: language_name(&a.language).into(),
                    detail: detail.into(),
                    checked: self.nav.audio_stream == Some(a.number),
                    enabled: !self.disc_blocked().blocks(Uo::PrimaryAudioChange),
                }
            })
            .collect()
    }

    pub(in crate::ui) fn pick_audio(&mut self, number: u32, cx: &mut Context<Self>) {
        if self.refused(Uo::PrimaryAudioChange, cx) {
            return;
        }
        self.send_engine(Command::SelectAudio(number));
        self.nav.audio_stream = Some(number); // the disc confirms with an event
        if let (Some(source), Some(track)) = (
            self.source.clone().filter(|s| self.remembers_choices(s)),
            self.streams.audio.iter().find(|t| t.number == number),
        ) {
            let saved = SavedAudio {
                number,
                language: track.language.clone(),
            };
            self.recent.set_audio(&source, saved);
            self.save_session();
        }
        cx.notify();
    }

    /// The secondary audio file reopens straight away. The disc's own audio track has to wait until
    /// the disc reports its tracks.
    pub(super) fn restore_audio(&mut self, source: &Path) {
        let Some(entry) = self.recent.entry(source) else {
            return;
        };
        self.pending_audio = entry.audio.clone();
        if let Some(sec) = entry.secondary.clone() {
            if sec.path.is_file() {
                tracing::info!(path = %sec.path.display(), "restoring secondary audio");
                // The engine applies the mix once the file has opened.
                self.send_engine(Command::SetSecondaryMix {
                    gain: sec.gain,
                    offset_ms: sec.offset_ms,
                });
                self.send_engine(Command::SetSecondaryAudio(Some(sec.path.clone())));
                self.loading_secondary = Some(sec);
            } else {
                tracing::warn!(path = %sec.path.display(), "saved secondary audio missing");
            }
        }
    }

    /// Keeps the same stream number if its language still matches, otherwise picks the first track
    /// in that language.
    pub(super) fn apply_pending_audio(&mut self) {
        let Some(saved) = self.pending_audio.take() else {
            return;
        };
        let tracks = &self.streams.audio;
        let number = tracks
            .iter()
            .find(|t| t.number == saved.number && t.language == saved.language)
            .or_else(|| tracks.iter().find(|t| t.language == saved.language))
            .map(|t| t.number);
        tracing::info!(?saved, ?number, "applying saved audio track");
        if let Some(n) = number {
            self.send_engine(Command::SelectAudio(n));
            self.nav.audio_stream = Some(n);
        }
    }

    /// Records its absence too, so a removed secondary track stays removed.
    pub(super) fn remember_secondary(&mut self) {
        let Some(source) = self.source.clone() else {
            return;
        };
        let saved = self.secondary.as_ref().map(|s| SavedSecondary {
            path: s.path.clone(),
            gain: s.gain,
            offset_ms: s.offset_ms,
        });
        self.recent.set_secondary(&source, saved);
        self.save_session();
    }

    pub(in crate::ui) fn add_secondary_audio(&mut self, cx: &mut Context<Self>) {
        self.close_media_menu(cx);
        let paths = cx.prompt_for_paths(PathPromptOptions {
            starting_directory: None,
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(t!("media.add_audio_prompt").into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = paths.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let _ = this.update(cx, |view, _| {
                let (gain, offset_ms) = view
                    .secondary
                    .as_ref()
                    .map_or((1.0, 0), |s| (s.gain, s.offset_ms));
                // Send the mix before the file: the engine applies it to whatever opens next.
                view.send_engine(Command::SetSecondaryMix { gain, offset_ms });
                view.send_engine(Command::SetSecondaryAudio(Some(path.clone())));
                view.loading_secondary = Some(SavedSecondary {
                    path,
                    gain,
                    offset_ms,
                });
            });
        })
        .detach();
    }

    pub(in crate::ui) fn remove_secondary_audio(&mut self, cx: &mut Context<Self>) {
        self.send_engine(Command::SetSecondaryAudio(None));
        self.secondary = None;
        self.loading_secondary = None;
        self.remember_secondary();
        cx.notify();
    }

    pub(in crate::ui) fn nudge_secondary_offset(&mut self, delta_ms: i64, cx: &mut Context<Self>) {
        if let Some(s) = &mut self.secondary {
            s.offset_ms += delta_ms;
        }
        self.apply_secondary_mix(cx);
    }

    /// `delta` is in percent.
    pub(in crate::ui) fn nudge_secondary_volume(&mut self, delta: i64, cx: &mut Context<Self>) {
        if let Some(s) = &mut self.secondary {
            s.gain = ((s.gain * 100.0).round() + delta as f32).clamp(0.0, 200.0) / 100.0;
        }
        self.apply_secondary_mix(cx);
    }

    pub(super) fn apply_secondary_mix(&mut self, cx: &mut Context<Self>) {
        if let Some(s) = &self.secondary {
            self.send_engine(Command::SetSecondaryMix {
                gain: s.gain,
                offset_ms: s.offset_ms,
            });
        }
        self.remember_secondary();
        self.controls_activity(cx);
        cx.notify();
    }

    /// The chosen volume, scaled down by any sleep-timer fade.
    pub(super) fn gain(&self) -> f32 {
        self.config.audio.gain() * self.sleep_fade
    }

    /// Closes it instead if it's already open on that tab.
    pub(in crate::ui) fn toggle_media_menu(
        &mut self,
        anchor: MediaAnchor,
        tab: MediaTab,
        cx: &mut Context<Self>,
    ) {
        self.media_menu = match self.media_menu {
            Some((a, _)) if a == anchor => None,
            _ => Some((anchor, tab)),
        };
        self.queue_open = false;
        // Opening shows the tab immediately; only switching tabs slides. The counter is kept so a
        // later switch never reuses a finished animation's id.
        self.media_transition = self.media_transition.map(|(_, g)| (tab, g));
        self.controls.pinned = self.media_menu.is_some();
        self.controls_activity(cx);
        cx.notify();
    }

    pub(in crate::ui) fn set_media_tab(&mut self, tab: MediaTab, cx: &mut Context<Self>) {
        if let Some((_, t)) = &mut self.media_menu
            && *t != tab
        {
            let generation = self.media_transition.map_or(0, |(_, g)| g + 1);
            self.media_transition = Some((*t, generation));
            *t = tab;
        }
        cx.notify();
    }

    pub(in crate::ui) fn close_media_menu(&mut self, cx: &mut Context<Self>) {
        self.media_menu = None;
        if self.open_select == Some(media_menu::SLEEP_SELECT) {
            self.open_select = None;
        }
        self.controls.pinned = false;
        self.controls_activity(cx);
        cx.notify();
    }
}
