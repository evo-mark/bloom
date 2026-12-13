//! Updating Bloom: the dialog that offers a newer version, shows it
//! downloading and installing, and offers to restart into it; and what
//! Settings → General says about updates.

use std::borrow::Cow;

use gpui::{Context, SharedString, div, prelude::*, px, relative};
use rust_i18n::t;

use super::PlayerView;
use super::overlay::{backdrop, card, text_button};
use super::theme::colors;
use crate::updates::{Install, Release};

/// Where looking for and installing an update has got to.
#[derive(Debug, Clone, Default)]
pub(super) enum UpdateState {
    #[default]
    Idle,
    Checking,
    UpToDate,
    Available(Release),
    /// Downloaded this far (0–1), then installing.
    Installing(Release, f32),
    /// Installed: used from the next start.
    Installed(Release),
    /// Looking (no release) or installing (the release) failed: why.
    Failed(Option<Release>, String),
}

impl UpdateState {
    /// The dialog has something to show.
    pub(super) fn has_dialog(&self) -> bool {
        matches!(
            self,
            Self::Available(_)
                | Self::Installing(..)
                | Self::Installed(_)
                | Self::Failed(Some(_), _)
        )
    }

    /// Settings → General's line about updates.
    pub(super) fn status(&self) -> Cow<'static, str> {
        let current = env!("CARGO_PKG_VERSION");
        match self {
            Self::Idle => t!("update.status.current", version = current),
            Self::Checking => t!("update.status.checking"),
            Self::UpToDate => t!("update.status.latest", version = current),
            Self::Available(r) => t!("update.status.available", version = r.version),
            Self::Installing(r, _) => t!("update.status.installing", version = r.version),
            Self::Installed(r) => t!("update.status.installed", version = r.version),
            Self::Failed(None, _) => t!("update.status.check_failed"),
            Self::Failed(Some(_), _) => t!("update.status.failed"),
        }
    }
}

fn primary(id: &'static str, label: Cow<'static, str>) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .px_4()
        .py_1p5()
        .rounded_md()
        .cursor_pointer()
        .bg(colors().accent)
        .text_color(colors().on_accent)
        .hover(|s| s.bg(colors().accent_hover))
        .child(label)
}

/// The dialog, for a state that [has one](UpdateState::has_dialog).
pub(super) fn dialog(
    state: &UpdateState,
    install: &Install,
    cx: &mut Context<PlayerView>,
) -> impl IntoElement {
    let later = |label| {
        text_button("update-later", label)
            .py_1p5()
            .on_click(cx.listener(|view, _, _, cx| view.dismiss_update(cx)))
    };
    let notes = |release: &Release| {
        let page = release.page.clone();
        text_button("update-notes", t!("update.release_notes"))
            .py_1p5()
            .on_click(move |_, _, cx| cx.open_url(&page))
    };
    let buttons = div().flex().justify_end().gap_2();
    let muted = |text: SharedString| div().text_sm().text_color(colors().muted).child(text);

    let (title, body, buttons): (Cow<'static, str>, gpui::Div, gpui::Div) = match state {
        UpdateState::Available(release) => {
            let how = if release.download.is_some() && install.installs() {
                match install {
                    Install::Deb { .. } => t!("update.how.deb"),
                    _ => t!("update.how.in_place"),
                }
            } else if *install == Install::Source {
                t!("update.how.source")
            } else {
                t!("update.how.download")
            };
            let body = div()
                .flex()
                .flex_col()
                .gap_1()
                .child(t!("update.you_have", version = env!("CARGO_PKG_VERSION")))
                .child(muted(how.into()));
            let action = if release.download.is_some() && install.installs() {
                primary("update-install", t!("update.install"))
                    .on_click(cx.listener(|view, _, _, cx| view.install_update(cx)))
            } else {
                let page = release.page.clone();
                primary("update-open", t!("update.open_page"))
                    .on_click(move |_, _, cx| cx.open_url(&page))
            };
            (
                t!("update.available", version = release.version),
                body,
                buttons
                    .child(notes(release))
                    .child(later(t!("update.later")))
                    .child(action),
            )
        }
        UpdateState::Installing(release, progress) => {
            let line = if *progress < 1.0 {
                t!(
                    "update.downloading",
                    version = release.version,
                    percent = (progress * 100.0).floor() as u32
                )
            } else {
                t!("update.installing", version = release.version)
            };
            let bar = div()
                .h(px(6.))
                .w_full()
                .rounded_full()
                .bg(colors().field)
                .child(
                    div()
                        .h_full()
                        .rounded_full()
                        .bg(colors().accent)
                        .w(relative(progress.clamp(0.0, 1.0))),
                );
            (
                t!("update.updating"),
                div().flex().flex_col().gap_3().child(line).child(bar),
                buttons.child(later(t!("update.hide"))),
            )
        }
        UpdateState::Installed(release) => (
            t!("update.ready", version = release.version),
            div().child(t!("update.restart_to_use")),
            buttons.child(later(t!("update.later"))).child(
                primary("update-restart", t!("update.restart"))
                    .on_click(cx.listener(|view, _, _, cx| view.restart_for_update(cx))),
            ),
        ),
        UpdateState::Failed(release, error) => {
            let body = div()
                .flex()
                .flex_col()
                .gap_1()
                .child(t!("update.failed_detail"))
                .child(muted(error.clone().into()));
            let mut buttons = buttons;
            if let Some(release) = release {
                buttons = buttons.child(notes(release));
            }
            (
                t!("update.failed"),
                body,
                buttons.child(later(t!("update.close"))).child(
                    primary("update-retry", t!("update.try_again"))
                        .on_click(cx.listener(|view, _, _, cx| view.install_update(cx))),
                ),
            )
        }
        UpdateState::Idle | UpdateState::Checking | UpdateState::UpToDate => {
            (Cow::Borrowed(""), div(), buttons)
        }
    };

    backdrop(
        "update-backdrop",
        true,
        |view, cx| view.dismiss_update(cx),
        cx,
    )
    .flex()
    .items_center()
    .justify_center()
    .child(
        card("update-card")
            .w(px(480.))
            .flex_col()
            .gap_4()
            .p_6()
            .child(div().text_lg().child(title))
            .child(body)
            .child(buttons),
    )
}
