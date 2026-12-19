//! The right-click menu on an album's cover or an artist's picture: pick a
//! picture of your own for it, or go back to the one Bloom found.

use gpui::{Context, Pixels, Point, SharedString, anchored, deferred, prelude::*, px};
use rust_i18n::t;

use super::PlayerView;
use super::a11y::Accessible;
use super::overlay::card;
use super::video_menu::item;
use crate::library::ArtOwner;

/// The menu, open for an album or artist.
pub(super) struct ArtMenu {
    /// Its top left corner (window coordinates).
    pub at: Point<Pixels>,
    pub owner: ArtOwner,
    /// The art shown is one the user chose.
    pub custom: bool,
}

/// The menu at `menu.at` (moved to stay in the window; drawn above its
/// backdrop).
pub(super) fn menu(menu: &ArtMenu, cx: &mut Context<PlayerView>) -> impl IntoElement {
    let choose_owner = menu.owner.clone();
    let reset_owner = menu.owner.clone();
    let choose = item(
        "art-choose",
        t!("art_menu.choose").into(),
        SharedString::default(),
        true,
        false,
    )
    .on_click(cx.listener(move |view, _, _, cx| {
        // Close first: actions are ignored while a popover is open.
        view.close_art_menu(cx);
        view.choose_custom_art(choose_owner.clone(), cx);
    }));
    let reset = item(
        "art-reset",
        t!("art_menu.reset").into(),
        SharedString::default(),
        menu.custom,
        false,
    )
    .when(menu.custom, |d| {
        d.on_click(cx.listener(move |view, _, _, cx| {
            view.close_art_menu(cx);
            view.reset_custom_art(reset_owner.clone(), cx);
        }))
    });
    deferred(
        anchored().position(menu.at).snap_to_window().child(
            card("art-menu")
                .menu(t!("a11y.menu"))
                .w(px(220.))
                .flex_col()
                .p_1()
                .child(choose)
                .child(reset),
        ),
    )
    .with_priority(1)
}
