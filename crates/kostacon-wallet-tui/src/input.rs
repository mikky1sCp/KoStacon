//! Text input fields used by every form in the TUI.
//!
//! Values live in [`Zeroizing<String>`] and the `Debug` implementation never
//! prints field contents, so passwords, seed phrases and backup passwords
//! cannot leak through logs or panic messages. Rendering of secret fields is
//! done by the view layer (masked bullets); this module only holds state.
#![forbid(unsafe_code)]

use console::Key;
use std::fmt;
use zeroize::Zeroizing;

/// Upper bound for ordinary text fields. Password fields set the core policy
/// limit explicitly.
pub const DEFAULT_MAX_CHARS: usize = 512;

/// One editable text field.
pub struct TextField {
    label_key: &'static str,
    value: Zeroizing<String>,
    secret: bool,
    cursor: usize,
    placeholder: String,
    max_chars: usize,
}

impl fmt::Debug for TextField {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Never print the value, not even for non-secret fields: this struct is
        // also used for seed phrases and passwords.
        f.debug_struct("TextField")
            .field("label_key", &self.label_key)
            .field("chars", &self.char_count())
            .field("secret", &self.secret)
            .finish_non_exhaustive()
    }
}

impl TextField {
    pub fn new(label_key: &'static str, secret: bool) -> Self {
        Self {
            label_key,
            value: Zeroizing::new(String::new()),
            secret,
            cursor: 0,
            placeholder: String::new(),
            max_chars: DEFAULT_MAX_CHARS,
        }
    }

    pub fn placeholder(mut self, text: impl Into<String>) -> Self {
        self.placeholder = text.into();
        self
    }

    pub fn max_chars(mut self, limit: usize) -> Self {
        self.max_chars = limit.max(1);
        self
    }

    pub fn label_key(&self) -> &'static str {
        self.label_key
    }

    pub fn placeholder_text(&self) -> &str {
        &self.placeholder
    }

    pub fn secret(&self) -> bool {
        self.secret
    }

    pub fn value(&self) -> &str {
        self.value.as_str()
    }

    pub fn is_empty(&self) -> bool {
        self.value.is_empty()
    }

    pub fn char_count(&self) -> usize {
        self.value.chars().count()
    }

    pub fn cursor(&self) -> usize {
        self.cursor
    }

    pub fn set_value(&mut self, value: &str) {
        let clamped: String = value.chars().take(self.max_chars).collect();
        self.value = Zeroizing::new(clamped);
        self.cursor = self.char_count();
    }

    /// Wipe and clear the field.
    pub fn clear(&mut self) {
        use zeroize::Zeroize;
        self.value.zeroize();
        self.value = Zeroizing::new(String::new());
        self.cursor = 0;
    }

    fn byte_index(&self, char_index: usize) -> usize {
        self.value
            .char_indices()
            .nth(char_index)
            .map(|(byte, _)| byte)
            .unwrap_or(self.value.len())
    }

    /// Insert one printable character at the cursor.
    pub fn insert_char(&mut self, ch: char) {
        if ch.is_control() || self.char_count() >= self.max_chars {
            return;
        }
        let byte = self.byte_index(self.cursor);
        self.value.insert(byte, ch);
        self.cursor += 1;
    }

    pub fn backspace(&mut self) {
        if self.cursor == 0 {
            return;
        }
        let start = self.byte_index(self.cursor - 1);
        let end = self.byte_index(self.cursor);
        self.value.replace_range(start..end, "");
        self.cursor -= 1;
    }

    pub fn delete(&mut self) {
        if self.cursor >= self.char_count() {
            return;
        }
        let start = self.byte_index(self.cursor);
        let end = self.byte_index(self.cursor + 1);
        self.value.replace_range(start..end, "");
    }

    pub fn move_left(&mut self) {
        self.cursor = self.cursor.saturating_sub(1);
    }

    pub fn move_right(&mut self) {
        if self.cursor < self.char_count() {
            self.cursor += 1;
        }
    }

    pub fn home(&mut self) {
        self.cursor = 0;
    }

    pub fn end(&mut self) {
        self.cursor = self.char_count();
    }

    /// Handle a text-editing key. Returns `true` when the key was consumed.
    /// Tab, BackTab, Enter and Escape are form-level keys and are not consumed
    /// here.
    pub fn handle_key(&mut self, key: &Key) -> bool {
        match key {
            Key::Char(ch) => {
                if ch.is_control() {
                    false
                } else {
                    self.insert_char(*ch);
                    true
                }
            }
            Key::Backspace => {
                self.backspace();
                true
            }
            Key::Del => {
                self.delete();
                true
            }
            Key::ArrowLeft => {
                self.move_left();
                true
            }
            Key::ArrowRight => {
                self.move_right();
                true
            }
            Key::Home => {
                self.home();
                true
            }
            Key::End => {
                self.end();
                true
            }
            _ => false,
        }
    }

    /// The visible value: bullets for secret fields, the raw value otherwise.
    /// Placeholder display is handled by the view when the field is empty.
    pub fn display_value(&self) -> String {
        if self.secret {
            "•".repeat(self.char_count())
        } else {
            self.value.to_string()
        }
    }
}

/// What a form-level key did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FormEvent {
    /// Text changed or the cursor moved.
    Changed,
    /// Keyboard focus moved to another field.
    FocusChanged,
    /// Enter was pressed.
    Submit,
    /// Escape was pressed.
    Cancel,
    /// The key is not used by the form.
    Ignored,
}

/// A focusable group of fields.
#[derive(Debug)]
pub struct Form {
    pub fields: Vec<TextField>,
    pub focus: usize,
}

impl Form {
    pub fn new(fields: Vec<TextField>) -> Self {
        Self { fields, focus: 0 }
    }

    pub fn len(&self) -> usize {
        self.fields.len()
    }

    pub fn is_empty(&self) -> bool {
        self.fields.is_empty()
    }

    pub fn focused(&self) -> &TextField {
        &self.fields[self.focus.min(self.fields.len().saturating_sub(1))]
    }

    pub fn focused_mut(&mut self) -> &mut TextField {
        let index = self.focus.min(self.fields.len().saturating_sub(1));
        &mut self.fields[index]
    }

    pub fn next_focus(&mut self) {
        if !self.fields.is_empty() {
            self.focus = (self.focus + 1) % self.fields.len();
        }
    }

    pub fn prev_focus(&mut self) {
        if !self.fields.is_empty() {
            self.focus = (self.focus + self.fields.len() - 1) % self.fields.len();
        }
    }

    pub fn set_focus(&mut self, index: usize) {
        if index < self.fields.len() {
            self.focus = index;
        }
    }

    pub fn clear_all(&mut self) {
        for field in &mut self.fields {
            field.clear();
        }
        self.focus = 0;
    }

    /// Route a key through the focus model: Tab/BackTab/Up/Down move focus,
    /// Enter submits, Escape cancels, everything else edits the focused field.
    pub fn handle_key(&mut self, key: &Key) -> FormEvent {
        match key {
            Key::Tab | Key::ArrowDown => {
                self.next_focus();
                FormEvent::FocusChanged
            }
            Key::BackTab | Key::ArrowUp => {
                self.prev_focus();
                FormEvent::FocusChanged
            }
            Key::Enter => FormEvent::Submit,
            Key::Escape => FormEvent::Cancel,
            other => {
                if self.focused_mut().handle_key(other) {
                    FormEvent::Changed
                } else {
                    FormEvent::Ignored
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn editing_handles_unicode_and_cursor_movement() {
        let mut field = TextField::new("test", false);
        for ch in "héllo".chars() {
            field.insert_char(ch);
        }
        assert_eq!(field.value(), "héllo");
        assert_eq!(field.cursor(), 5);
        field.move_left();
        field.move_left();
        field.backspace();
        assert_eq!(field.value(), "hélo");
        field.insert_char('Ж');
        assert_eq!(field.value(), "héЖlo");
        field.move_left();
        field.delete();
        assert_eq!(field.value(), "hélo");
        field.home();
        field.insert_char('!');
        assert_eq!(field.value(), "!hélo");
        field.end();
        field.backspace();
        assert_eq!(field.value(), "!hél");
        assert_eq!(field.cursor(), 4);
    }

    #[test]
    fn newlines_controls_and_length_limits_are_rejected() {
        let mut field = TextField::new("test", false).max_chars(3);
        for ch in ['a', '\n', '\t', 'b', 'c', 'd'] {
            field.insert_char(ch);
        }
        assert_eq!(field.value(), "abc");
        field.clear();
        assert_eq!(field.value(), "");
        assert_eq!(field.cursor(), 0);
    }

    #[test]
    fn form_tab_and_arrow_navigation_wraps() {
        let mut form = Form::new(vec![
            TextField::new("a", false),
            TextField::new("b", true),
            TextField::new("c", false),
        ]);
        assert_eq!(form.focused().label_key(), "a");
        assert_eq!(form.handle_key(&Key::Tab), FormEvent::FocusChanged);
        assert_eq!(form.focused().label_key(), "b");
        assert_eq!(form.handle_key(&Key::BackTab), FormEvent::FocusChanged);
        assert_eq!(form.focused().label_key(), "a");
        assert_eq!(form.handle_key(&Key::ArrowUp), FormEvent::FocusChanged);
        assert_eq!(form.focused().label_key(), "c");
        assert_eq!(form.handle_key(&Key::Enter), FormEvent::Submit);
        assert_eq!(form.handle_key(&Key::Escape), FormEvent::Cancel);
    }

    #[test]
    fn secret_fields_are_masked_and_redacted_in_debug() {
        let mut field = TextField::new("onboarding.password", true);
        for ch in "SuperSecret123!".chars() {
            field.insert_char(ch);
        }
        assert_eq!(field.display_value(), "•".repeat(15));
        assert!(!field.display_value().contains("SuperSecret"));
        let debug = format!("{field:?}");
        assert!(!debug.contains("SuperSecret"));
        assert!(debug.contains("chars: 15"));
    }

    #[test]
    fn clearing_wipes_the_value() {
        let mut field = TextField::new("secret", true);
        field.set_value("hunter2");
        field.clear();
        assert!(field.is_empty());
        assert_eq!(field.display_value(), "");
    }
}
