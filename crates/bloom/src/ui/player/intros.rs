//! "Skip Intro": finding a TV episode's intro when it starts playing
//! ([`crate::intros`]), the button shown while it plays, and skipping it
//! automatically if that's chosen.

use super::*;
use crate::ui::a11y::Accessible;

/// Where the playing episode's intro is.
pub(super) struct EpisodeIntro {
    pub source: PathBuf,
    pub span: IntroSpan,
    /// It's been skipped automatically once (coming back to it plays it).
    pub auto_skipped: bool,
}

/// The button goes this long before the intro ends: too late to be worth
/// pressing.
const BUTTON_TAIL: Duration = Duration::from_secs(2);

impl PlayerView {
    /// Looks for the intro of `source`, if it's an episode in the library,
    /// in the background.
    pub(super) fn find_intro(&mut self, source: &Path, cx: &mut Context<Self>) {
        self.intro = None;
        self._intro_search = None;
        if self.config.video.skip_intros == SkipIntros::Off {
            return;
        }
        let Some((episodes, index)) = self.videos.shows.iter().find_map(|show| {
            let episodes: Vec<PathBuf> = show
                .seasons
                .iter()
                .flat_map(|s| &s.episodes)
                .map(|e| e.path.clone())
                .collect();
            let index = episodes.iter().position(|p| p == source)?;
            Some((episodes, index))
        }) else {
            return;
        };
        let source = source.to_path_buf();
        let searching = cx.background_executor().spawn({
            let source = source.clone();
            async move { crate::intros::find(&source, &crate::intros::neighbours(&episodes, index)) }
        });
        self._intro_search = Some(cx.spawn(async move |this, cx| {
            let found = searching.await;
            let _ = this.update(cx, |view, cx| {
                if view.source.as_deref() != Some(source.as_path()) {
                    return;
                }
                if let Some(span) = found {
                    tracing::debug!(?span, file = %source.display(), "found the intro");
                    view.intro = Some(EpisodeIntro {
                        source,
                        span,
                        auto_skipped: false,
                    });
                    view.watch_intro(cx);
                    cx.notify();
                }
            });
        }));
    }

    /// The intro playing now, if there's one (and it's not nearly over).
    pub(super) fn intro_playing(&self) -> Option<IntroSpan> {
        let intro = self.intro.as_ref()?;
        if self.source.as_deref() != Some(intro.source.as_path())
            || self.config.video.skip_intros == SkipIntros::Off
            || self.in_menu()
        {
            return None;
        }
        let now = self.title_time()?;
        (intro.span.start <= now && now + BUTTON_TAIL < intro.span.end).then_some(intro.span)
    }

    /// Jumps to the end of the intro playing.
    pub(in crate::ui) fn skip_intro(&mut self, cx: &mut Context<Self>) {
        if let Some(span) = self.intro_playing() {
            self.seek_to(span.end, cx);
            self.intro_button = false;
            self.intro_skipped = Some(Instant::now());
            cx.notify();
        }
    }

    /// With each position report: skips the intro if that's chosen, and
    /// says whether the button has come or gone (to be drawn even while the
    /// controls are hidden).
    pub(super) fn watch_intro(&mut self, cx: &mut Context<Self>) -> bool {
        let playing = self.intro_playing();
        if let Some(span) = playing
            && self.config.video.skip_intros == SkipIntros::Auto
            && let Some(intro) = &mut self.intro
            && !intro.auto_skipped
        {
            intro.auto_skipped = true;
            self.seek_to(span.end, cx);
            self.show_notice(t!("player.intro_skipped"), cx);
            self.intro_button = false;
            return true;
        }
        let shown = playing.is_some() && self.config.video.skip_intros == SkipIntros::Button;
        std::mem::replace(&mut self.intro_button, shown) != shown
    }

    /// "Skip Intro", bottom right, above the controls (`raised`: how far
    /// they've slid up).
    pub(super) fn skip_intro_button(
        &self,
        raised: f32,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        if !self.intro_button || self.intro_playing().is_none() {
            return None;
        }
        let label: SharedString = t!("player.skip_intro").into();
        Some(
            div()
                .id("skip-intro")
                .button(label.clone())
                .absolute()
                .right(px(32.))
                .bottom(px(raised + 24.))
                .flex()
                .items_center()
                .gap_2()
                .px_4()
                .py_2()
                .rounded_md()
                .bg(colors().popover)
                .border_1()
                .border_color(colors().popover_border)
                .text_color(colors().on_video)
                .cursor_pointer()
                .hover(|s| s.bg(colors().video_button_hover))
                .child(label)
                .child(
                    svg()
                        .path("icons/skip-forward.svg")
                        .size(px(16.))
                        .text_color(colors().on_video),
                )
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(|view, _, _, cx| {
                    cx.stop_propagation();
                    view.skip_intro(cx);
                })),
        )
    }
}
