//! The shortcut editor and the skip-length fields.

use super::*;

impl PlayerView {
    pub(in crate::ui) fn open_shortcut_editor(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_select = None;
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        self.shortcut_editor = Some(ShortcutEditor {
            focus,
            recording: None,
            message: None,
        });
        cx.notify();
    }

    pub(in crate::ui) fn close_shortcut_editor(&mut self, cx: &mut Context<Self>) {
        if self.shortcut_editor.take().is_some() {
            // Recording suspends the shortcuts, so turn them back on.
            shortcuts::apply(&self.config.controls.shortcuts, cx);
            self.refocus_player = true;
            cx.notify();
        }
    }

    /// Clicking again cancels the wait.
    pub(in crate::ui) fn toggle_shortcut_recording(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(editor) = &mut self.shortcut_editor else {
            return;
        };
        if editor.recording == Some(index) {
            self.stop_shortcut_recording(cx);
            return;
        }
        editor.recording = Some(index);
        editor.message = None;
        window.focus(&editor.focus, cx);
        // Suspend shortcuts so every key, even Escape or a global shortcut, reaches the editor.
        shortcuts::suspend(cx);
        cx.notify();
    }

    pub(in crate::ui) fn stop_shortcut_recording(&mut self, cx: &mut Context<Self>) {
        if let Some(editor) = &mut self.shortcut_editor {
            editor.recording = None;
        }
        shortcuts::apply(&self.config.controls.shortcuts, cx);
        cx.notify();
    }

    /// Ignored unless the editor is waiting for a new shortcut.
    pub(in crate::ui) fn shortcut_key(&mut self, ev: &gpui::KeyDownEvent, cx: &mut Context<Self>) {
        let Some(index) = self.shortcut_editor.as_ref().and_then(|e| e.recording) else {
            return;
        };
        let Some(keys) = shortcuts::from_keystroke(&ev.keystroke) else {
            return; // a modifier on its own: wait for the rest
        };
        cx.stop_propagation();
        self.set_shortcut(index, keys, cx);
    }

    pub(in crate::ui) fn clear_shortcut(&mut self, index: usize, cx: &mut Context<Self>) {
        self.set_shortcut(index, String::new(), cx);
    }

    pub(in crate::ui) fn reset_shortcut(&mut self, index: usize, cx: &mut Context<Self>) {
        self.set_shortcut(index, shortcuts::SHORTCUTS[index].default.to_string(), cx);
    }

    /// An empty `keys` unbinds the action. Any other action using the same keys loses them. The
    /// result is applied and saved.
    pub(super) fn set_shortcut(&mut self, index: usize, keys: String, cx: &mut Context<Self>) {
        let changed = &mut self.config.controls.shortcuts;
        let target = &shortcuts::SHORTCUTS[index];
        let taken_from: Vec<usize> = shortcuts::SHORTCUTS
            .iter()
            .enumerate()
            .filter(|&(i, s)| i != index && !keys.is_empty() && s.keys(changed) == keys)
            .map(|(i, _)| i)
            .collect();
        let mut assign = |i: usize, keys: &str| {
            let s = &shortcuts::SHORTCUTS[i];
            if keys == s.default {
                changed.remove(s.id);
            } else {
                changed.insert(s.id.to_string(), keys.to_string());
            }
        };
        for &i in &taken_from {
            assign(i, "");
        }
        assign(index, &keys);
        let message = taken_from.first().map(|&i| {
            SharedString::from(t!(
                "shortcuts.taken",
                from = shortcuts::SHORTCUTS[i].label(),
                to = target.label()
            ))
        });
        if let Some(editor) = &mut self.shortcut_editor {
            editor.recording = None;
            editor.message = message;
        }
        shortcuts::apply(&self.config.controls.shortcuts, cx);
        self.save_settings();
        cx.notify();
    }

    pub(in crate::ui) fn reset_all_shortcuts(&mut self, cx: &mut Context<Self>) {
        self.config.controls.shortcuts.clear();
        shortcuts::apply(&self.config.controls.shortcuts, cx);
        self.save_settings();
        cx.notify();
    }

    /// The first key typed replaces the whole value.
    pub(in crate::ui) fn focus_skip_field(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.skip_fields.focus[index], cx);
        self.start_skip_edit(index);
        cx.notify();
    }

    pub(super) fn start_skip_edit(&mut self, index: usize) {
        if self
            .skip_fields
            .editing
            .as_ref()
            .is_some_and(|e| e.index == index)
        {
            return;
        }
        let secs = SkipLength::ALL[index].secs(&self.config.controls);
        self.skip_fields.editing = Some(SkipEdit {
            index,
            text: secs.to_string(),
            replace: true,
        });
    }

    /// Accepts digits, Backspace, and Up/Down to step. Every valid value is saved as it's typed.
    pub(in crate::ui) fn skip_field_key(
        &mut self,
        index: usize,
        ev: &gpui::KeyDownEvent,
        cx: &mut Context<Self>,
    ) {
        let k = &ev.keystroke;
        if k.modifiers.control || k.modifiers.alt || k.modifiers.platform {
            return;
        }
        match k.key.as_str() {
            "up" => {
                cx.stop_propagation();
                return self.step_skip(index, 1, cx);
            }
            "down" => {
                cx.stop_propagation();
                return self.step_skip(index, -1, cx);
            }
            _ => {}
        }
        self.start_skip_edit(index);
        let Some(edit) = &mut self.skip_fields.editing else {
            return;
        };
        match k.key.as_str() {
            "backspace" => {
                if std::mem::take(&mut edit.replace) {
                    edit.text.clear();
                } else {
                    edit.text.pop();
                }
            }
            "enter" => edit.replace = true,
            key if key.len() == 1 && key.as_bytes()[0].is_ascii_digit() => {
                if std::mem::take(&mut edit.replace) {
                    edit.text.clear();
                }
                if edit.text.len() < 4 {
                    edit.text.push_str(key);
                }
            }
            _ => return, // not ours (e.g. Esc closes settings)
        }
        cx.stop_propagation();
        if let Ok(secs) = edit.text.parse::<u32>()
            && SKIP_SECS.contains(&secs)
        {
            self.set_skip_secs(index, secs);
        }
        cx.notify();
    }

    pub(in crate::ui) fn step_skip(&mut self, index: usize, delta: i64, cx: &mut Context<Self>) {
        let length = SkipLength::ALL[index];
        let secs = i64::from(length.secs(&self.config.controls)) + delta;
        let secs = secs.clamp(i64::from(*SKIP_SECS.start()), i64::from(*SKIP_SECS.end())) as u32;
        self.set_skip_secs(index, secs);
        if let Some(edit) = &mut self.skip_fields.editing
            && edit.index == index
        {
            edit.text = secs.to_string();
            edit.replace = true;
        }
        cx.notify();
    }

    pub(super) fn set_skip_secs(&mut self, index: usize, secs: u32) {
        let field = SkipLength::ALL[index].field(&mut self.config.controls);
        if *field != secs {
            *field = secs;
            self.save_settings();
        }
    }
}
