//! The header's breadcrumbs: where you are (Music › Artists › The Hives,
//! Home › a film's name), each step before the last going back there.

use std::rc::Rc;

use gpui::{Context, ElementId, SharedString, div, prelude::*, px, svg};

use super::PlayerView;
use super::theme::colors;

/// Going back to a step.
pub(super) type Go = Rc<dyn Fn(&mut PlayerView, &mut Context<PlayerView>)>;

/// One step: its name, and how to go back there (if that leads anywhere).
pub(super) struct Crumb {
    pub label: SharedString,
    pub go: Option<Go>,
}

impl Crumb {
    pub(super) fn plain(label: impl Into<SharedString>) -> Self {
        Self {
            label: label.into(),
            go: None,
        }
    }

    pub(super) fn back(
        label: impl Into<SharedString>,
        go: impl Fn(&mut PlayerView, &mut Context<PlayerView>) + 'static,
    ) -> Self {
        Self {
            label: label.into(),
            go: Some(Rc::new(go)),
        }
    }
}

/// The steps, separated by chevrons. Long names are cut short.
pub(super) fn bar(crumbs: Vec<Crumb>, cx: &mut Context<PlayerView>) -> impl IntoElement {
    let last = crumbs.len().saturating_sub(1);
    let steps = crumbs.into_iter().enumerate().map(|(i, crumb)| {
        let step = div()
            .id(ElementId::NamedInteger("breadcrumb".into(), i as u64))
            .flex_shrink(1.)
            .min_w(px(0.))
            .max_w(px(320.))
            .truncate()
            .px_1p5()
            .py_0p5()
            .rounded_md()
            .child(crumb.label);
        // Where you are stands out; the steps before can be gone back to.
        let step = step.text_color(if i == last {
            colors().text
        } else {
            colors().muted
        });
        let step = match crumb.go {
            Some(go) => step
                .cursor_pointer()
                .hover(|s| s.bg(colors().hover).text_color(colors().text))
                .on_click(cx.listener(move |view, _, _, cx| go(view, cx))),
            None => step,
        };
        div()
            .flex()
            .items_center()
            .min_w(px(0.))
            .when(i > 0, |d| {
                d.child(
                    svg()
                        .path("icons/chevron-right.svg")
                        .flex_none()
                        .size(px(12.))
                        .text_color(colors().muted),
                )
            })
            .child(step)
            // The step you're on keeps its name longest.
            .when(i == last, |d| d.flex_shrink_0())
    });
    div()
        .flex()
        .items_center()
        .min_w(px(0.))
        .gap_0p5()
        .children(steps)
}
