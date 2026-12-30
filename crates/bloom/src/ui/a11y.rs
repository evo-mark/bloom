//! Accessibility: what screen readers (Orca, through AccessKit) are told
//! about the interface, and reaching it from the keyboard.
//!
//! An element is described with one of [`Accessible`]'s methods: its role
//! (button, switch, slider…), its name (from the interface's translated
//! text) and its state. Those that do something are also Tab stops: Tab
//! and Shift+Tab move between them, Enter or Space presses the one focused
//! (gpui turns that into its click), and it's ringed while focused from the
//! keyboard. Shift+F10 or the Menu key opens the right-click menu of what's
//! focused ([`with_menu_key`]).

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    App, Bounds, BoxShadow, Div, Hsla, InteractiveElement, KeyDownEvent, Keystroke, ParentElement,
    Pixels, Point, Role, SharedString, Stateful, StatefulInteractiveElement, Styled, Toggled,
    Window, canvas, point, px,
};

use super::theme::{colors, high_contrast};

/// The ring around what has the keyboard's focus.
///
/// gpui paints a shadow under the whole element, not only outside it, so
/// a ring alone would fill an element with no background of its own (a
/// row, a tile) and hide its text. A second shadow, painted over the
/// first, fills the inside with the hover colour; an element's own
/// background still covers that.
fn ring() -> Vec<BoxShadow> {
    let width = if high_contrast() { 3. } else { 2. };
    let shadow = |color, spread| BoxShadow {
        color,
        offset: point(px(0.), px(0.)),
        blur_radius: px(0.),
        spread_radius: px(spread),
        inset: false,
    };
    vec![
        shadow(Hsla::from(colors().highlight), width),
        shadow(Hsla::from(colors().hover), 0.),
    ]
}

pub(super) trait Accessible: StatefulInteractiveElement + Styled + Sized {
    /// A Tab stop, ringed while focused from the keyboard.
    fn tab_stop_ringed(self) -> Self {
        self.tab_index(0).focus_visible(|s| s.shadow(ring()))
    }

    /// A push button named `label`.
    fn button(self, label: impl Into<SharedString>) -> Self {
        self.role(Role::Button).aria_label(label).tab_stop_ringed()
    }

    /// A button that's on or off (e.g. Shuffle, Mute), named `label`.
    fn toggle_button(self, label: impl Into<SharedString>, on: bool) -> Self {
        self.role(Role::Button)
            .aria_label(label)
            .aria_toggled(toggled(on))
            .tab_stop_ringed()
    }

    /// A tick box.
    fn checkbox(self, label: impl Into<SharedString>, on: bool) -> Self {
        self.role(Role::CheckBox)
            .aria_label(label)
            .aria_toggled(toggled(on))
            .tab_stop_ringed()
    }

    /// A list of choices (a drop-down's).
    fn list_box(self, label: impl Into<SharedString>) -> Self {
        self.role(Role::ListBox).aria_label(label)
    }

    /// One of a list's choices.
    fn option(self, label: impl Into<SharedString>, selected: bool) -> Self {
        self.role(Role::ListBoxOption)
            .aria_label(label)
            .aria_selected(selected)
            .tab_stop_ringed()
    }

    /// A menu (a right-click menu, the app menu).
    fn menu(self, label: impl Into<SharedString>) -> Self {
        self.role(Role::Menu).aria_label(label)
    }

    /// An item in a menu.
    fn menu_item(self, label: impl Into<SharedString>) -> Self {
        self.role(Role::MenuItem)
            .aria_label(label)
            .tab_stop_ringed()
    }

    /// An item in a menu that's ticked or not.
    fn menu_item_check(self, label: impl Into<SharedString>, on: bool) -> Self {
        self.role(Role::MenuItemCheckBox)
            .aria_label(label)
            .aria_toggled(toggled(on))
            .tab_stop_ringed()
    }

    /// A tab (of a set: one shows at a time).
    fn tab(self, label: impl Into<SharedString>, selected: bool) -> Self {
        self.role(Role::Tab)
            .aria_label(label)
            .aria_selected(selected)
            .tab_stop_ringed()
    }

    /// A set of tabs.
    fn tab_list(self, label: impl Into<SharedString>) -> Self {
        self.role(Role::TabList).aria_label(label)
    }

    /// Something in a list or grid that opens or plays when pressed (an
    /// album, a song, a film).
    fn list_item(self, label: impl Into<SharedString>) -> Self {
        self.role(Role::ListItem)
            .aria_label(label)
            .tab_stop_ringed()
    }

    /// A slider at `value`, from `min` to `max`, named `label`; `text` is
    /// the value as spoken ("50%", "1:23 of 4:56").
    fn slider(
        self,
        label: impl Into<SharedString>,
        value: f64,
        (min, max): (f64, f64),
        text: impl Into<SharedString>,
    ) -> Self {
        self.role(Role::Slider)
            .aria_label(label)
            .aria_numeric_value(value)
            .aria_min_numeric_value(min)
            .aria_max_numeric_value(max)
            .aria_value(text)
            .tab_stop_ringed()
    }

    /// A dialog, named by its title.
    fn dialog(self, label: impl Into<SharedString>) -> Self {
        self.role(Role::Dialog).aria_label(label)
    }

    /// A region of the window (the sidebar, the player controls).
    fn region(self, label: impl Into<SharedString>) -> Self {
        self.role(Role::Group).aria_label(label)
    }

    /// A heading, at `level` (1: a page's title).
    fn heading(self, label: impl Into<SharedString>, level: usize) -> Self {
        self.role(Role::Heading).aria_label(label).aria_level(level)
    }

    /// A one-line text field named `label`, holding `value`.
    fn text_input(self, label: impl Into<SharedString>, value: impl Into<SharedString>) -> Self {
        self.role(Role::TextInput)
            .aria_label(label)
            .aria_value(value)
    }

    /// A text field taking the keyboard through `focus`, named `label`: a
    /// Tab stop, its border lit while focused from the keyboard.
    fn field_stop(self, focus: &gpui::FocusHandle, label: impl Into<SharedString>) -> Self {
        self.track_focus(&focus.clone().tab_stop(true))
            .role(Role::TextInput)
            .aria_label(label)
            .focus_visible(|s| s.shadow(ring()))
    }
}

impl Accessible for Stateful<Div> {}

fn toggled(on: bool) -> Toggled {
    if on { Toggled::True } else { Toggled::False }
}

/// The dialogs and popovers drawn (their backdrops), topmost last: Tab
/// keeps to the topmost, and one that's just opened takes the focus.
#[derive(Default)]
pub(super) struct Scopes {
    handles: std::collections::HashMap<gpui::ElementId, gpui::FocusHandle>,
    /// Drawn in the frame being drawn, and the one before.
    drawn: Vec<gpui::ElementId>,
    last: Vec<gpui::ElementId>,
    /// Those already given the focus once (while they stay open).
    entered: std::collections::HashSet<gpui::ElementId>,
    /// What had the focus as each opened, to give it back as it closes.
    returns: Vec<(gpui::ElementId, gpui::FocusHandle)>,
}

impl gpui::Global for Scopes {}

impl Scopes {
    /// `id`'s focus handle, for this frame.
    pub fn scope(id: gpui::ElementId, cx: &mut gpui::App) -> gpui::FocusHandle {
        if !cx.default_global::<Self>().handles.contains_key(&id) {
            let handle = cx.focus_handle();
            cx.global_mut::<Self>().handles.insert(id.clone(), handle);
        }
        let scopes = cx.global_mut::<Self>();
        scopes.drawn.push(id.clone());
        scopes.handles[&id].clone()
    }

    /// The topmost, as last drawn.
    pub fn top(cx: &gpui::App) -> Option<gpui::FocusHandle> {
        let scopes = cx.try_global::<Self>()?;
        let id = scopes.drawn.last().or(scopes.last.last())?;
        scopes.handles.get(id).cloned()
    }

    /// Before a frame: forget the closed ones, and give the focus to one
    /// opened last frame if nothing in it has it.
    pub fn begin_frame(window: &mut gpui::Window, cx: &mut gpui::App) {
        let scopes = cx.default_global::<Self>();
        scopes.last = std::mem::take(&mut scopes.drawn);
        let open = scopes.last.clone();
        // Those closing that hold the focus (as of the last frame drawn).
        let closing: Vec<gpui::FocusHandle> = scopes
            .handles
            .iter()
            .filter(|(id, _)| !open.contains(id))
            .map(|(_, h)| h.clone())
            .collect();
        let had_focus = closing.iter().any(|h| h.contains_focused(window, cx));
        let scopes = cx.global_mut::<Self>();
        scopes.handles.retain(|id, _| open.contains(id));
        scopes.entered.retain(|id| open.contains(id));
        // Closed: focus back where it was, unless it has moved on since.
        let (closed, kept): (Vec<_>, Vec<_>) = std::mem::take(&mut scopes.returns)
            .into_iter()
            .partition(|(id, _)| !open.contains(id));
        scopes.returns = kept;
        if let Some((_, back)) = closed.into_iter().next() {
            if had_focus || window.focused(cx).is_none() {
                window.focus(&back, cx);
            }
        }
        let scopes = cx.global_mut::<Self>();
        let Some(top) = open.last().cloned() else {
            return;
        };
        if scopes.entered.insert(top.clone()) {
            let handle = scopes.handles[&top].clone();
            if !handle.contains_focused(window, cx) {
                if let Some(was) = window.focused(cx) {
                    cx.global_mut::<Self>().returns.push((top, was));
                }
                window.focus(&handle, cx);
            }
        }
    }
}

/// What a click on an item of a list that can be selected (songs, CD
/// tracks) means.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum RowClick {
    /// Select it: just it, or with Ctrl toggle it in the selection, with
    /// Shift select the run to it.
    Select(gpui::Modifiers),
    /// Play it: a double-click, or Enter.
    Activate,
    /// The second click of a Ctrl- or Shift-double-click, or a third:
    /// nothing.
    Nothing,
}

/// What `ev`, on an item of a list that can be selected, means: a click
/// selects, a double-click (or Enter) plays.
pub(super) fn row_click(ev: &gpui::ClickEvent) -> RowClick {
    use gpui::ClickEvent;
    let count = match ev {
        ClickEvent::Keyboard(_) => None,
        ClickEvent::Mouse(_) => Some(ev.click_count()),
        ClickEvent::Touch(touch) => Some(touch.tap_count),
    };
    row_click_of(count, ev.modifiers())
}

/// [`row_click`] for a click that's the `count`th in a row (`None`: a key).
fn row_click_of(count: Option<usize>, modifiers: gpui::Modifiers) -> RowClick {
    let selecting = modifiers.control || modifiers.shift;
    match count {
        None if selecting => RowClick::Select(modifiers),
        None => RowClick::Activate,
        Some(0 | 1) => RowClick::Select(modifiers),
        Some(2) if !selecting => RowClick::Activate,
        Some(_) => RowClick::Nothing,
    }
}

/// The keys that open a right-click menu from the keyboard: Shift+F10, or
/// the Menu key.
pub(super) fn is_menu_key(key: &Keystroke) -> bool {
    let m = &key.modifiers;
    let plain = !m.control && !m.alt && !m.platform && !m.function;
    match key.key.as_str() {
        "menu" => plain && !m.shift,
        "f10" => plain && m.shift,
        _ => false,
    }
}

/// Where a menu opened from the keyboard goes for something drawn at
/// `bounds`: just inside its bottom-left corner (near the top of a tall
/// tile).
fn menu_point(bounds: Bounds<Pixels>) -> Point<Pixels> {
    bounds.origin
        + point(
            px(16.).min(bounds.size.width),
            bounds.size.height.min(px(48.)),
        )
}

/// `el`, whose right-click menu `open` opens at a point (window
/// coordinates), also opening it on Shift+F10 or the Menu key while it (or
/// something in it) has the keyboard: at its corner, as last drawn.
pub(super) fn with_menu_key<E>(
    el: E,
    open: impl Fn(Point<Pixels>, &mut Window, &mut App) + 'static,
) -> E
where
    E: InteractiveElement + ParentElement + Styled,
{
    let bounds = Rc::new(Cell::new(None::<Bounds<Pixels>>));
    let drawn = bounds.clone();
    el.relative()
        .child(
            canvas(move |b, _, _| drawn.set(Some(b)), |_, _, _, _| {})
                .absolute()
                .size_full(),
        )
        .on_key_down(move |ev: &KeyDownEvent, window, cx| {
            if !is_menu_key(&ev.keystroke) {
                return;
            }
            let at = bounds
                .get()
                .map_or_else(|| window.mouse_position(), menu_point);
            cx.stop_propagation();
            open(at, window, cx);
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knows_the_menu_keys() {
        let key = |s: &'static str| Keystroke::parse(s).expect("a keystroke");
        assert!(is_menu_key(&key("menu")));
        assert!(is_menu_key(&key("shift-f10")));
        assert!(!is_menu_key(&key("f10")));
        assert!(!is_menu_key(&key("ctrl-shift-f10")));
        assert!(!is_menu_key(&key("m")));
    }

    #[test]
    fn clicks_select_and_double_clicks_play() {
        let plain = gpui::Modifiers::default();
        let ctrl = gpui::Modifiers {
            control: true,
            ..plain
        };
        assert_eq!(row_click_of(Some(1), plain), RowClick::Select(plain));
        assert_eq!(row_click_of(Some(2), plain), RowClick::Activate);
        assert_eq!(row_click_of(Some(3), plain), RowClick::Nothing);
        assert_eq!(row_click_of(Some(1), ctrl), RowClick::Select(ctrl));
        assert_eq!(row_click_of(Some(2), ctrl), RowClick::Nothing);
        assert_eq!(row_click_of(None, plain), RowClick::Activate, "Enter plays");
        assert_eq!(row_click_of(None, ctrl), RowClick::Select(ctrl));
    }

    #[test]
    fn puts_the_menu_in_the_corner() {
        let row = Bounds::new(point(px(100.), px(200.)), gpui::size(px(400.), px(30.)));
        assert_eq!(menu_point(row), point(px(116.), px(230.)));
        let tile = Bounds::new(point(px(0.), px(0.)), gpui::size(px(160.), px(240.)));
        assert_eq!(menu_point(tile), point(px(16.), px(48.)));
    }
}
