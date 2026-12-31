//! Audio and subtitle delays: moving the sound or the subtitles earlier or later than the picture.

use super::*;

/// How far one press of Earlier or Later moves the sound or the subtitles.
const DELAY_STEP_MS: i64 = 50;
/// Subtitle files can be out by far more than the sound ever is.
const MAX_SUBTITLE_DELAY_MS: i64 = 60_000;

impl PlayerView {
    /// What's playing's audio delay: the menu's, else Settings → Audio → "Audio delay".
    pub(in crate::ui) fn audio_delay_ms(&self) -> i64 {
        self.audio_delay.unwrap_or(self.config.audio.delay_ms)
    }

    /// Whether the menu's delay differs from the one in Settings.
    pub(in crate::ui) fn audio_delay_changed(&self) -> bool {
        self.audio_delay
            .is_some_and(|ms| ms != self.config.audio.delay_ms)
    }

    pub(in crate::ui) fn nudge_audio_delay(&mut self, later: bool, cx: &mut Context<Self>) {
        if self.source.is_none() {
            return;
        }
        let step = if later { DELAY_STEP_MS } else { -DELAY_STEP_MS };
        let ms = (self.audio_delay_ms() + step).clamp(
            -bloom_media::MAX_AUDIO_DELAY_MS,
            bloom_media::MAX_AUDIO_DELAY_MS,
        );
        self.audio_delay = Some(ms);
        self.apply_audio_delay();
        cx.notify();
    }

    /// Back to the delay in Settings.
    pub(in crate::ui) fn reset_audio_delay(&mut self, cx: &mut Context<Self>) {
        self.audio_delay = None;
        self.apply_audio_delay();
        cx.notify();
    }

    /// The keys for the Earlier and Later shortcuts `ids`, as the menu shows them.
    pub(super) fn delay_keys(&self, earlier: &str, later: &str) -> [SharedString; 2] {
        [earlier, later].map(|id| shortcuts::menu_keys(id, &self.config.controls.shortcuts).into())
    }

    pub(super) fn apply_audio_delay(&self) {
        self.video_control.set_audio_delay(self.audio_delay_ms());
    }

    pub(in crate::ui) fn subtitle_delay_ms(&self) -> i64 {
        self.subtitle_delay_ms
    }

    /// Only subtitles Bloom draws itself can be moved: a file's own and subtitle files. A disc's
    /// are drawn at their own times by libbluray or the DVD's subpictures.
    pub(in crate::ui) fn can_delay_subtitles(&self) -> bool {
        self.external_active || self.file_subtitle_stream().is_some()
    }

    pub(in crate::ui) fn nudge_subtitle_delay(&mut self, later: bool, cx: &mut Context<Self>) {
        if !self.can_delay_subtitles() {
            return;
        }
        let step = if later { DELAY_STEP_MS } else { -DELAY_STEP_MS };
        self.subtitle_delay_ms =
            (self.subtitle_delay_ms + step).clamp(-MAX_SUBTITLE_DELAY_MS, MAX_SUBTITLE_DELAY_MS);
        cx.notify();
    }

    pub(in crate::ui) fn reset_subtitle_delay(&mut self, cx: &mut Context<Self>) {
        self.subtitle_delay_ms = 0;
        cx.notify();
    }

    /// The time whose subtitles show now. A file's own subtitles are only decoded a little ahead
    /// of playback, so showing them much earlier finds nothing yet; subtitle files are read whole.
    pub(super) fn subtitle_time(&self) -> Option<Duration> {
        let t = self.playback_time()?;
        let by = Duration::from_millis(self.subtitle_delay_ms.unsigned_abs());
        Some(if self.subtitle_delay_ms >= 0 {
            t.saturating_sub(by)
        } else {
            t + by
        })
    }
}

/// A delay as shown: "+150 ms", "−50 ms", "0 ms".
pub(in crate::ui) fn format_delay(ms: i64) -> String {
    let n = match ms {
        0 => "0".to_string(),
        m if m > 0 => format!("+{m}"),
        m => format!("−{}", m.unsigned_abs()),
    };
    t!("media.delay_ms", n = n).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delays_have_signs() {
        assert_eq!(format_delay(0), "0 ms");
        assert_eq!(format_delay(150), "+150 ms");
        assert_eq!(format_delay(-50), "−50 ms");
    }
}
