//! Updating Bloom: the dialog that offers a newer version, shows it
//! downloading and installing, and offers to restart into it; and what
//! Settings → General says about updates.

use std::borrow::Cow;

use gpui::{Context, SharedString, div, prelude::*, px, relative};
use rust_i18n::t;

use super::PlayerView;
use super::a11y::Accessible;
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

/// A release's notes, as `packaging/release-notes.sh` writes them: list
/// items (`- `, nested by two spaces each) and paragraphs, with Markdown's
/// emphasis markers dropped. Scrolls when long.
fn notes(text: &str) -> impl IntoElement {
    let lines = text.lines().filter_map(|line| {
        let content = line.trim_start();
        if content.is_empty() {
            return None;
        }
        let depth = (line.len() - content.len()) / 2;
        let plain = content.replace("**", "").replace('`', "");
        let (bullet, text) = match plain.strip_prefix("- ").or(plain.strip_prefix("* ")) {
            Some(item) => (true, item.to_owned()),
            None => (false, plain),
        };
        Some(
            div()
                .flex()
                .gap_1p5()
                .pl(px(14. * depth as f32))
                .when(bullet, |d| {
                    d.child(div().flex_none().text_color(colors().muted).child("•"))
                })
                .child(div().flex_1().min_w(px(0.)).child(text)),
        )
    });
    div()
        .id("update-notes-text")
        .max_h(px(240.))
        .overflow_y_scroll()
        .mt_1()
        .p_3()
        .rounded_md()
        .bg(colors().field)
        .border_1()
        .border_color(colors().border)
        .text_sm()
        .flex()
        .flex_col()
        .gap_1()
        .children(lines)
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
    let page_button = |release: &Release| {
        let page = release.page.clone();
        text_button("update-notes", t!("update.release_page"))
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
                .when(!release.notes.is_empty(), |d| {
                    d.child(div().mt_3().text_sm().child(t!("update.whats_new")))
                        .child(notes(&release.notes))
                })
                .child(div().mt_2().child(muted(how.into())));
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
                    .child(page_button(release))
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
                buttons = buttons.child(page_button(release));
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
            .dialog(title.clone())
            .w(px(480.))
            .flex_col()
            .gap_4()
            .p_6()
            .child(div().text_lg().child(title))
            .child(body)
            .child(buttons),
    )
}
