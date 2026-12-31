//! A single-line text field with a cursor and a selection: click to place
//! the cursor, drag, Shift-click or Shift+arrows to select, double-click a
//! word, triple-click everything, Ctrl+A/C/X/V. Long text scrolls to keep
//! the cursor in view.
//!
//! The owner keeps the text and a [`TextField`] (the cursor, selection and
//! where it was drawn); it passes the field's key and mouse events here and
//! draws it with [`TextField::element`] (after gpui's `input` example).

use std::cell::RefCell;
use std::ops::Range;
use std::rc::Rc;

use gpui::{
    App, Bounds, ClipboardItem, ContentMask, Element, ElementId, GlobalElementId, Hsla,
    InspectorElementId, KeyDownEvent, LayoutId, MouseButton, MouseDownEvent, MouseMoveEvent,
    Pixels, Point, Rgba, ShapedLine, SharedString, Style, TextAlign, TextRun, Window, fill, point,
    px, relative, size,
};
use unicode_segmentation::UnicodeSegmentation;

use super::theme::colors;

/// What a key press did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Edit {
    /// Enter.
    Submit,
    /// The text changed.
    Changed,
    /// Only the cursor or selection moved (or something was copied).
    Moved,
    /// Not a key for the field (Tab, Escape, shortcuts).
    Ignored,
}

#[derive(Default)]
pub(super) struct TextField {
    /// Byte offsets into the text.
    selection: Range<usize>,
    /// The cursor is at the selection's start, not its end.
    reversed: bool,
    /// Selecting with the mouse held down.
    dragging: bool,
    drawn: Rc<RefCell<Drawn>>,
}

/// Where the field was last drawn, for the mouse (shared with its element).
#[derive(Default)]
struct Drawn {
    line: Option<ShapedLine>,
    bounds: Option<Bounds<Pixels>>,
    /// How far long text is scrolled left.
    scroll: Pixels,
}

impl TextField {
    /// Apply a key press to `text`.
    pub fn key(&mut self, text: &mut String, ev: &KeyDownEvent, cx: &mut App) -> Edit {
        self.fit(text);
        let k = &ev.keystroke;
        let m = k.modifiers;
        let ctrl = m.control || m.platform;
        let cursor = self.cursor();
        match k.key.as_str() {
            "enter" => return Edit::Submit,
            "left" | "right" | "home" | "end" => {
                let to = match k.key.as_str() {
                    "home" => 0,
                    "end" => text.len(),
                    "left" if m.control || m.alt => previous_word(text, cursor),
                    "right" if m.control || m.alt => next_word(text, cursor),
                    // Left/Right on a selection go to its edge.
                    "left" if !m.shift && !self.selection.is_empty() => self.selection.start,
                    "right" if !m.shift && !self.selection.is_empty() => self.selection.end,
                    "left" => previous_char(text, cursor),
                    _ => next_char(text, cursor),
                };
                if m.shift {
                    self.select_to(to);
                } else {
                    self.move_to(to);
                }
                return Edit::Moved;
            }
            "a" if ctrl => {
                self.selection = 0..text.len();
                self.reversed = false;
                return Edit::Moved;
            }
            "c" if ctrl => {
                self.copy(text, cx);
                return Edit::Moved;
            }
            "insert" if ctrl => {
                self.copy(text, cx);
                return Edit::Moved;
            }
            "x" if ctrl => {
                if self.selection.is_empty() {
                    return Edit::Moved;
                }
                self.copy(text, cx);
                self.replace(text, "");
            }
            "v" if ctrl => self.paste(text, cx),
            "insert" if m.shift => self.paste(text, cx),
            "backspace" | "delete" => {
                if self.selection.is_empty() {
                    let to = match (k.key.as_str(), m.control || m.alt) {
                        ("backspace", true) => previous_word(text, cursor),
                        ("backspace", false) => previous_char(text, cursor),
                        (_, true) => next_word(text, cursor),
                        (_, false) => next_char(text, cursor),
                    };
                    if to == cursor {
                        return Edit::Moved;
                    }
                    self.selection = to.min(cursor)..to.max(cursor);
                }
                self.replace(text, "");
            }
            _ if m.control || m.alt || m.platform => return Edit::Ignored,
            _ => match &k.key_char {
                Some(ch) if !ch.chars().any(char::is_control) => self.replace(text, ch),
                _ => return Edit::Ignored,
            },
        }
        Edit::Changed
    }

    /// The left button went down on the field: place the cursor, extend the
    /// selection (Shift), select a word (double-click) or all (triple).
    pub fn mouse_down(&mut self, text: &str, ev: &MouseDownEvent) {
        self.fit(text);
        let at = self.index_at(text, ev.position);
        self.dragging = false;
        match ev.click_count {
            2 => {
                self.selection = word_at(text, at);
                self.reversed = false;
            }
            n if n >= 3 => {
                self.selection = 0..text.len();
                self.reversed = false;
            }
            _ => {
                if ev.modifiers.shift {
                    self.select_to(at);
                } else {
                    self.move_to(at);
                }
                self.dragging = true;
            }
        }
    }

    /// The mouse moved (anywhere): drag the selection. Whether it changed.
    pub fn mouse_move(&mut self, text: &str, ev: &MouseMoveEvent) -> bool {
        if !self.dragging {
            return false;
        }
        if ev.pressed_button != Some(MouseButton::Left) {
            self.dragging = false;
            return false;
        }
        self.fit(text);
        let before = self.selection.clone();
        self.select_to(self.index_at(text, ev.position));
        self.selection != before
    }

    pub fn mouse_up(&mut self) {
        self.dragging = false;
    }

    /// Select all of it (as on focusing it with Tab).
    pub fn select_all(&mut self, text: &str) {
        self.selection = 0..text.len();
        self.reversed = false;
    }

    /// The text, cursor and selection, drawn; `focused` shows the cursor
    /// and selection.
    pub fn element(&self, text: &str, focused: bool) -> TextLine {
        let mut selection = self.selection.clone();
        selection.end = floor_char(text, selection.end);
        selection.start = floor_char(text, selection.start.min(selection.end));
        let cursor = if self.reversed {
            selection.start
        } else {
            selection.end
        };
        TextLine {
            text: SharedString::from(text.to_string()),
            selection,
            cursor,
            focused,
            drawn: self.drawn.clone(),
        }
    }

    fn cursor(&self) -> usize {
        if self.reversed {
            self.selection.start
        } else {
            self.selection.end
        }
    }

    fn move_to(&mut self, at: usize) {
        self.selection = at..at;
        self.reversed = false;
    }

    fn select_to(&mut self, at: usize) {
        let anchor = if self.reversed {
            self.selection.end
        } else {
            self.selection.start
        };
        self.reversed = at < anchor;
        self.selection = at.min(anchor)..at.max(anchor);
    }

    fn replace(&mut self, text: &mut String, with: &str) {
        let range = self.selection.clone();
        text.replace_range(range.clone(), with);
        self.move_to(range.start + with.len());
    }

    fn copy(&self, text: &str, cx: &mut App) {
        if !self.selection.is_empty() {
            cx.write_clipboard(
                gpui::ClipboardKind::Standard,
                ClipboardItem::new_string(text[self.selection.clone()].to_string()),
            );
        }
    }

    fn paste(&mut self, text: &mut String, cx: &mut App) {
        if let Some(pasted) = cx
            .read_clipboard(gpui::ClipboardKind::Standard)
            .and_then(|c| c.text())
        {
            self.replace(text, &pasted.replace(['\n', '\r'], " "));
        }
    }

    /// Keep the selection inside `text` (which its owner may have changed).
    fn fit(&mut self, text: &str) {
        let end = floor_char(text, self.selection.end);
        let start = floor_char(text, self.selection.start.min(end));
        self.selection = start..end;
    }

    /// The offset nearest `position`, as last drawn.
    fn index_at(&self, text: &str, position: Point<Pixels>) -> usize {
        let drawn = self.drawn.borrow();
        let (Some(line), Some(bounds)) = (&drawn.line, drawn.bounds) else {
            return text.len();
        };
        if line.text.as_ref() != text {
            return text.len();
        }
        line.closest_index_for_x(position.x - bounds.left() + drawn.scroll)
            .min(text.len())
    }
}

/// `at`, or the start of the character it's inside.
fn floor_char(text: &str, at: usize) -> usize {
    let mut at = at.min(text.len());
    while !text.is_char_boundary(at) {
        at -= 1;
    }
    at
}

fn previous_char(text: &str, at: usize) -> usize {
    text.grapheme_indices(true)
        .rev()
        .find_map(|(i, _)| (i < at).then_some(i))
        .unwrap_or(0)
}

fn next_char(text: &str, at: usize) -> usize {
    text.grapheme_indices(true)
        .find_map(|(i, _)| (i > at).then_some(i))
        .unwrap_or(text.len())
}

/// The start of the word before `at`.
fn previous_word(text: &str, at: usize) -> usize {
    text.unicode_word_indices()
        .rev()
        .find_map(|(i, _)| (i < at).then_some(i))
        .unwrap_or(0)
}

/// The end of the word after `at`.
fn next_word(text: &str, at: usize) -> usize {
    text.unicode_word_indices()
        .map(|(i, w)| i + w.len())
        .find(|end| *end > at)
        .unwrap_or(text.len())
}

/// The word (or run of spaces or punctuation) at `at`.
fn word_at(text: &str, at: usize) -> Range<usize> {
    text.split_word_bound_indices()
        .map(|(i, w)| i..i + w.len())
        .find(|r| r.contains(&at))
        .or_else(|| {
            // The very end: the last word.
            text.split_word_bound_indices()
                .next_back()
                .map(|(i, w)| i..i + w.len())
        })
        .unwrap_or(at..at)
}

/// A [`TextField`] drawn: one line in the current text style.
pub(super) struct TextLine {
    text: SharedString,
    selection: Range<usize>,
    cursor: usize,
    focused: bool,
    drawn: Rc<RefCell<Drawn>>,
}

pub(super) struct Prepainted {
    line: ShapedLine,
    scroll: Pixels,
}

impl Element for TextLine {
    type RequestLayoutState = ();
    type PrepaintState = Prepainted;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        style.size.height = window.line_height().into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        _cx: &mut App,
    ) -> Self::PrepaintState {
        let style = window.text_style();
        let run = TextRun {
            len: self.text.len(),
            font: style.font(),
            color: style.color,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let font_size = style.font_size.to_pixels(window.rem_size());
        let line = window
            .text_system()
            .shape_line(self.text.clone(), font_size, &[run], None);

        // Scroll just enough to keep the cursor in view (room for it at the
        // end), and no further than the text needs.
        let width = bounds.size.width;
        let cursor = line.x_for_index(self.cursor);
        let mut scroll = self.drawn.borrow().scroll;
        if cursor - scroll > width - px(2.) {
            scroll = cursor - width + px(2.);
        }
        if cursor < scroll {
            scroll = cursor;
        }
        scroll = scroll
            .min((line.width() - width + px(2.)).max(px(0.)))
            .max(px(0.));
        Prepainted { line, scroll }
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let line = &prepaint.line;
        let scroll = prepaint.scroll;
        let left = bounds.left() - scroll;
        let line_height = window.line_height();
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            if self.focused && !self.selection.is_empty() {
                let tint = Rgba {
                    a: 0.35,
                    ..colors().highlight
                };
                window.paint_quad(fill(
                    Bounds::from_corners(
                        point(left + line.x_for_index(self.selection.start), bounds.top()),
                        point(left + line.x_for_index(self.selection.end), bounds.bottom()),
                    ),
                    Hsla::from(tint),
                ));
            }
            let _ = line.paint(
                point(left, bounds.top()),
                line_height,
                TextAlign::Left,
                None,
                window,
                cx,
            );
            if self.focused && self.selection.is_empty() {
                let x = left + line.x_for_index(self.cursor);
                window.paint_quad(fill(
                    Bounds::new(point(x, bounds.top()), size(px(2.), bounds.size.height)),
                    Hsla::from(colors().text),
                ));
            }
        });
        let mut drawn = self.drawn.borrow_mut();
        drawn.line = Some(prepaint.line.clone());
        drawn.bounds = Some(bounds);
        drawn.scroll = scroll;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_and_characters() {
        let text = "Vaerisa & Car Astor";
        assert_eq!(previous_word(text, text.len()), 14);
        assert_eq!(previous_word(text, 14), 10);
        assert_eq!(next_word(text, 0), 7);
        assert_eq!(next_word(text, 7), 13);
        assert_eq!(word_at(text, 2), 0..7);
        assert_eq!(word_at(text, text.len()), 14..19);
        assert_eq!(previous_char("né", 3), 1);
        assert_eq!(next_char("né", 1), 3);
        assert_eq!(floor_char("né", 2), 1);
    }

    #[test]
    fn selecting_either_way() {
        let mut f = TextField::default();
        f.move_to(5);
        f.select_to(2);
        assert_eq!(
            (f.selection.clone(), f.reversed, f.cursor()),
            (2..5, true, 2)
        );
        f.select_to(8);
        assert_eq!(
            (f.selection.clone(), f.reversed, f.cursor()),
            (5..8, false, 8)
        );
        let mut text = String::from("abcdefghij");
        f.replace(&mut text, "X");
        assert_eq!((text.as_str(), f.selection.clone()), ("abcdeXij", 6..6));
    }
}
