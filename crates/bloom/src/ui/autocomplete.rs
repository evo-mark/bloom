//! An autocomplete field: a text field that shows what's chosen, and when
//! clicked becomes a search over its options, listed below it as you type.
//! ↑ and ↓ move through the suggestions, Enter or a click picks one, Esc or
//! a click elsewhere leaves it as it was.
//!
//! The owner keeps an [`AutocompleteState`] and says how to reach it, fill
//! its options and act on a pick ([`Autocomplete`]); everything else is
//! handled here.

use gpui::{
    AnyElement, Context, FocusHandle, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent,
    SharedString, anchored, deferred, div, point, prelude::*, px,
};

use super::PlayerView;
use super::a11y::Accessible;
use super::inertia::{Inertial, ScrollArea, Scrollers};
use super::text_field::{self, Edit, TextField};
use super::theme::colors;

/// The most suggestions listed at once (the rest are a few letters away).
const MAX_SUGGESTIONS: usize = 200;
/// The tallest the suggestions grow before they scroll.
const LIST_MAX_H: f32 = 320.;

/// One autocomplete field's state, kept by its owner.
pub(super) struct AutocompleteState {
    pub focus: FocusHandle,
    /// What's typed, while searching; `None` shows the chosen value.
    query: Option<String>,
    /// Its cursor and selection.
    field: TextField,
    /// The suggestion ↑ and ↓ have reached (into [`Self::matches`]).
    highlighted: usize,
    /// Everything that can be picked.
    options: Vec<SharedString>,
}

impl AutocompleteState {
    pub fn new(focus: FocusHandle) -> Self {
        Self {
            focus,
            query: None,
            field: TextField::default(),
            highlighted: 0,
            options: Vec::new(),
        }
    }

    /// What can be picked (see [`Autocomplete::on_open`]).
    pub fn set_options(&mut self, options: Vec<SharedString>) {
        self.options = options;
        self.highlighted = 0;
    }

    pub fn options(&self) -> &[SharedString] {
        &self.options
    }

    /// Being typed in, with its suggestions showing.
    pub fn searching(&self) -> bool {
        self.query.is_some()
    }

    /// The options matching what's typed (indexes into the options), best
    /// first: those starting with it, then those with a word starting with
    /// it, then those containing it, ignoring case. Everything before
    /// anything's typed.
    pub fn matches(&self) -> Vec<usize> {
        let query = self
            .query
            .as_deref()
            .unwrap_or_default()
            .trim()
            .to_lowercase();
        let mut ranked: Vec<(u8, usize)> = self
            .options
            .iter()
            .enumerate()
            .filter_map(|(i, option)| match_rank(option, &query).map(|rank| (rank, i)))
            .collect();
        // Stable: options keep their order within a rank.
        ranked.sort_by_key(|&(rank, _)| rank);
        ranked
            .into_iter()
            .map(|(_, i)| i)
            .take(MAX_SUGGESTIONS)
            .collect()
    }

    fn begin(&mut self) {
        self.query = Some(String::new());
        self.field = TextField::default();
        self.highlighted = 0;
    }

    fn end(&mut self) {
        self.query = None;
        self.highlighted = 0;
    }
}

/// How well `option` matches `query` (lowercase): lower is better.
fn match_rank(option: &str, query: &str) -> Option<u8> {
    if query.is_empty() {
        return Some(0);
    }
    let option = option.to_lowercase();
    if option.starts_with(query) {
        Some(0)
    } else if option
        .split(|c: char| !c.is_alphanumeric())
        .any(|word| word.starts_with(query))
    {
        Some(1)
    } else {
        option.contains(query).then_some(2)
    }
}

/// What an autocomplete field shows and how it reaches its owner.
pub(super) struct Autocomplete {
    /// Stable name, for element ids.
    pub id: &'static str,
    pub width: f32,
    /// What's chosen, shown while not searching.
    pub value: SharedString,
    /// Shown in the empty field while searching.
    pub placeholder: SharedString,
    /// The field's state, in its owner.
    pub state: fn(&mut PlayerView) -> &mut AutocompleteState,
    /// The field's been opened: fill in its options (late, so a long list
    /// is only gathered when it's wanted).
    pub on_open: fn(&mut PlayerView, &mut Context<PlayerView>),
    /// Option `index` (into the options) was picked.
    pub on_pick: fn(&mut PlayerView, usize, &mut Context<PlayerView>),
}

/// An autocomplete field drawn from `state`; `focused` if it has the
/// keyboard.
pub(super) fn autocomplete(
    field: Autocomplete,
    state: &AutocompleteState,
    focused: bool,
    cx: &mut Context<PlayerView>,
) -> AnyElement {
    let Autocomplete {
        id,
        width,
        value,
        placeholder,
        state: reach,
        on_open,
        on_pick,
    } = field;
    let searching = focused && state.searching();
    let query = state.query.clone().unwrap_or_default();
    let to_focus = state.focus.clone();

    let input = div()
        .id(id)
        .key_context("TextInput")
        .field_stop(&state.focus, placeholder.clone())
        .w(px(width))
        .h(px(30.))
        .px_3()
        .flex()
        .items_center()
        .gap_2()
        .rounded_md()
        .bg(colors().field)
        .border_1()
        .border_color(if focused {
            colors().highlight
        } else {
            colors().border
        })
        .hover(|s| s.border_color(colors().highlight))
        .cursor_text()
        .map(|d| {
            if searching {
                d.child(text_field::content(
                    &state.field,
                    &query,
                    Some(placeholder),
                    true,
                ))
            } else {
                d.child(div().flex_1().min_w(px(0.)).truncate().child(value))
            }
        })
        .child(div().flex_none().text_color(colors().muted).child("▾"))
        .on_click(cx.listener(move |view, _, window, cx| {
            window.focus(&to_focus, cx);
            // Fresh each time it's come back to (a search left behind when
            // settings closed is forgotten).
            if !focused || !reach(view).searching() {
                reach(view).begin();
                on_open(view, cx);
            }
            cx.notify();
        }))
        // While searching, the mouse places the cursor and selects.
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |view, ev: &MouseDownEvent, _, cx| {
                let state = reach(view);
                if let Some(query) = &state.query {
                    state.field.mouse_down(query, ev);
                    cx.notify();
                }
            }),
        )
        .on_mouse_move(cx.listener(move |view, ev: &MouseMoveEvent, _, cx| {
            let state = reach(view);
            if let Some(query) = &state.query
                && state.field.mouse_move(query, ev)
            {
                cx.notify();
            }
        }))
        .on_mouse_up(
            MouseButton::Left,
            cx.listener(move |view, _, _, _| reach(view).field.mouse_up()),
        )
        .on_mouse_up_out(
            MouseButton::Left,
            cx.listener(move |view, _, _, _| reach(view).field.mouse_up()),
        )
        .on_key_down(cx.listener(move |view, ev: &KeyDownEvent, window, cx| {
            if key(view, reach, on_open, on_pick, ev, window, cx) {
                cx.stop_propagation();
                cx.notify();
            }
        }))
        // A click anywhere else leaves it as it was. (A click on a
        // suggestion picks it after this, as it's on mouse down.)
        .on_mouse_down_out(cx.listener(move |view, _, window, cx| {
            if reach(view).searching() {
                reach(view).end();
                window.blur(cx);
                cx.notify();
            }
        }));

    let list = searching.then(|| {
        let matches = state.matches();
        let items: Vec<_> = matches
            .iter()
            .enumerate()
            .map(|(row, &index)| {
                let label = state.options[index].clone();
                div()
                    .id((id, row))
                    .px_3()
                    .py_1p5()
                    .rounded_md()
                    .cursor_pointer()
                    // Rows keep their height: the list scrolls instead of
                    // squeezing them (a clipped flex item may shrink to nothing).
                    .flex_none()
                    .when(row == state.highlighted, |d| d.bg(colors().hover))
                    .hover(|s| s.bg(colors().hover))
                    .child(div().truncate().child(label))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |view, _, window, cx| {
                            cx.stop_propagation();
                            reach(view).end();
                            window.blur(cx);
                            on_pick(view, index, cx);
                            cx.notify();
                        }),
                    )
            })
            .collect();
        let empty = items.is_empty().then(|| {
            div()
                .px_3()
                .py_1p5()
                .text_color(colors().muted)
                .child(rust_i18n::t!("common.no_matches"))
        });
        deferred(
            anchored()
                .offset(point(px(0.), px(4.)))
                .snap_to_window()
                .child(
                    div()
                        .id((id, usize::MAX))
                        .occlude()
                        .w(px(width))
                        .max_h(px(LIST_MAX_H))
                        .overflow_y_scroll()
                        .p_1()
                        .flex()
                        .flex_col()
                        .rounded_md()
                        .bg(colors().surface)
                        .border_1()
                        .border_color(colors().border)
                        .shadow_lg()
                        .text_color(colors().text)
                        .children(items)
                        .children(empty)
                        .inertial(ScrollArea::Autocomplete, cx),
                ),
        )
        .with_priority(1)
    });

    div()
        .flex()
        .flex_col()
        .items_end()
        .child(input)
        .children(list)
        .into_any_element()
}

/// A key pressed in the field. True if it was the field's.
fn key(
    view: &mut PlayerView,
    reach: fn(&mut PlayerView) -> &mut AutocompleteState,
    on_open: fn(&mut PlayerView, &mut Context<PlayerView>),
    on_pick: fn(&mut PlayerView, usize, &mut Context<PlayerView>),
    ev: &KeyDownEvent,
    window: &mut gpui::Window,
    cx: &mut Context<PlayerView>,
) -> bool {
    let k = &ev.keystroke;
    let searching = reach(view).searching();
    match k.key.as_str() {
        // Not searching: Esc is the settings panel's, to close it.
        "escape" if !searching => false,
        "escape" => {
            reach(view).end();
            true
        }
        "down" | "up" if !searching => {
            reach(view).begin();
            on_open(view, cx);
            true
        }
        "down" | "up" => {
            let state = reach(view);
            let count = state.matches().len();
            if count > 0 {
                state.highlighted = if k.key == "down" {
                    (state.highlighted + 1).min(count - 1)
                } else {
                    state.highlighted.saturating_sub(1)
                };
                let row = state.highlighted;
                cx.default_global::<Scrollers>()
                    .reveal(ScrollArea::Autocomplete, row);
            }
            true
        }
        "enter" if searching => {
            let state = reach(view);
            let picked = state.matches().get(state.highlighted).copied();
            if let Some(index) = picked {
                state.end();
                window.blur(cx);
                on_pick(view, index, cx);
            }
            true
        }
        "enter" => {
            reach(view).begin();
            on_open(view, cx);
            true
        }
        _ => {
            let state = reach(view);
            let mut query = state.query.clone().unwrap_or_default();
            match state.field.key(&mut query, ev, cx) {
                Edit::Ignored => return false, // not ours (shortcuts)
                // Moving the cursor only means something while searching.
                Edit::Moved | Edit::Submit if !searching => return false,
                Edit::Moved | Edit::Submit => return true,
                Edit::Changed => {}
            }
            if !searching {
                on_open(view, cx);
            }
            let state = reach(view);
            state.query = Some(query);
            state.highlighted = 0;
            cx.default_global::<Scrollers>()
                .reveal(ScrollArea::Autocomplete, 0);
            true
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranks_matches() {
        assert_eq!(match_rank("Noto Sans", ""), Some(0));
        assert_eq!(match_rank("Noto Sans", "noto"), Some(0));
        assert_eq!(match_rank("Noto Sans Mono", "mono"), Some(1));
        assert_eq!(match_rank("DejaVuSans", "sans"), Some(2));
        assert_eq!(match_rank("Cantarell", "sans"), None);
    }
}
