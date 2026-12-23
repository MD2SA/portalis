use gpui::{px, App, FocusHandle, TextRun, Window};

use crate::components::theme;

pub(crate) const CARET_WIDTH: f32 = 1.5;
pub(crate) const SCROLL_PAD: f32 = 2.0;
pub(crate) const FIELD_TEXT_SIZE: f32 = 11.5;
pub(crate) const FIELD_PAD_X: f32 = 10.0;

pub(crate) fn scroll_offset_for_caret(caret_x: f32, text_width: f32, viewport_width: f32) -> f32 {
    let viewport = viewport_width.max(1.0);
    if text_width + CARET_WIDTH <= viewport {
        return 0.0;
    }

    let max_offset = (text_width + CARET_WIDTH + SCROLL_PAD - viewport).max(0.0);
    let centred = caret_x + CARET_WIDTH * 0.5 - viewport * 0.5;
    centred.clamp(0.0, max_offset)
}

pub(crate) fn caret_scroll(
    window: &Window,
    value: &str,
    cursor: usize,
    text_size: f32,
    viewport_width: f32,
) -> f32 {
    if value.is_empty() {
        return 0.0;
    }
    let run = TextRun {
        len: value.len(),
        font: gpui::font(theme::FONT_UI),
        color: theme::text(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let line =
        window
            .text_system()
            .shape_line(value.to_string().into(), px(text_size), &[run], None);
    let caret_x: f32 = line.x_for_index(cursor).into();
    scroll_offset_for_caret(caret_x, line.width().into(), viewport_width)
}

pub(crate) struct TextField {
    pub(crate) value: String,
    pub(crate) cursor: usize,
    focus: Option<FocusHandle>,
}

impl TextField {
    pub(crate) fn new(value: String) -> Self {
        Self {
            cursor: value.len(),
            value,
            focus: None,
        }
    }

    pub(crate) fn set(&mut self, value: String) {
        self.cursor = value.len();
        self.value = value;
    }

    pub(crate) fn ensure_focus(&mut self, cx: &App) {
        if self.focus.is_none() {
            self.focus = Some(cx.focus_handle().tab_stop(true));
        }
    }

    pub(crate) fn focus_handle(&self) -> FocusHandle {
        self.focus
            .clone()
            .expect("text field focus handles are created before rendering")
    }

    pub(crate) fn is_focused(&self, window: &Window) -> bool {
        self.focus
            .as_ref()
            .is_some_and(|handle| handle.is_focused(window))
    }

    pub(crate) fn insert(&mut self, text: &str) {
        let text: String = text
            .chars()
            .map(|ch| if ch.is_control() { ' ' } else { ch })
            .collect();
        if text.is_empty() {
            return;
        }

        let cursor = self.cursor.min(self.value.len());
        self.value.insert_str(cursor, &text);
        self.cursor = cursor + text.len();
    }

    pub(crate) fn backspace(&mut self) {
        if self.cursor == 0 {
            return;
        }
        let start = self.previous_boundary(self.cursor);
        self.value.replace_range(start..self.cursor, "");
        self.cursor = start;
    }

    pub(crate) fn delete(&mut self) {
        let end = self.next_boundary(self.cursor);
        if end == self.cursor {
            return;
        }
        self.value.replace_range(self.cursor..end, "");
    }

    pub(crate) fn move_left(&mut self) {
        self.cursor = self.previous_boundary(self.cursor);
    }

    pub(crate) fn move_right(&mut self) {
        self.cursor = self.next_boundary(self.cursor);
    }

    fn previous_boundary(&self, offset: usize) -> usize {
        let offset = offset.min(self.value.len());
        self.value[..offset]
            .char_indices()
            .next_back()
            .map(|(index, _)| index)
            .unwrap_or(0)
    }

    fn next_boundary(&self, offset: usize) -> usize {
        let offset = offset.min(self.value.len());
        self.value[offset..]
            .chars()
            .next()
            .map(|ch| offset + ch.len_utf8())
            .unwrap_or(self.value.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_field_edits_at_the_cursor() {
        let mut field = TextField::new("ab".to_string());

        field.move_left();
        field.insert("X");
        assert_eq!(field.value, "aXb");
        assert_eq!(field.cursor, 2);

        field.backspace();
        assert_eq!(field.value, "ab");
        assert_eq!(field.cursor, 1);

        field.delete();
        assert_eq!(field.value, "a");
        assert_eq!(field.cursor, 1);

        field.move_left();
        field.backspace();
        assert_eq!(field.value, "a");
        assert_eq!(field.cursor, 0);
    }

    #[test]
    fn text_field_keeps_utf8_boundaries() {
        let mut field = TextField::new("é🙂".to_string());

        field.backspace();
        assert_eq!(field.value, "é");
        assert_eq!(field.cursor, 2);

        field.backspace();
        assert_eq!(field.value, "");
        assert_eq!(field.cursor, 0);

        field.insert("漢");
        assert_eq!(field.value, "漢");
        assert_eq!(field.cursor, 3);
    }

    #[test]
    fn text_field_paste_flattens_control_characters() {
        let mut field = TextField::new(String::new());

        field.insert("a\nb\tc\r");
        assert_eq!(field.value, "a b c ");
        assert_eq!(field.cursor, field.value.len());
    }

    #[test]
    fn text_field_edits_at_the_cursor_and_keeps_utf8_boundaries() {
        let mut field = TextField::new("ab".to_string());

        field.move_left();
        field.insert("X");
        assert_eq!(field.value, "aXb");
        assert_eq!(field.cursor, 2);

        field.backspace();
        assert_eq!(field.value, "ab");
        assert_eq!(field.cursor, 1);

        field.delete();
        assert_eq!(field.value, "a");
        assert_eq!(field.cursor, 1);

        let mut utf8 = TextField::new("é🙂".to_string());
        utf8.backspace();
        assert_eq!(utf8.value, "é");
        assert_eq!(utf8.cursor, 2);
    }

    #[test]
    fn text_field_scrolls_to_keep_the_caret_visible() {
        assert_eq!(scroll_offset_for_caret(24.0, 24.0, 100.0), 0.0);
        assert_eq!(scroll_offset_for_caret(98.0, 98.0, 100.0), 0.0);
        assert_eq!(scroll_offset_for_caret(0.0, 240.0, 100.0), 0.0);

        let end = scroll_offset_for_caret(240.0, 240.0, 100.0);
        assert!(end > 0.0, "{end}");
        let visible_caret = 240.0 - end;
        assert!((0.0..=100.0).contains(&visible_caret), "{visible_caret}");
        assert!(visible_caret + CARET_WIDTH <= 100.0, "{visible_caret}");

        let middle = scroll_offset_for_caret(120.0, 240.0, 100.0);
        assert!(middle > 0.0 && middle < end, "{middle}");
        let visible_middle = 120.0 - middle;
        assert!((0.0..=100.0).contains(&visible_middle), "{visible_middle}");
    }

    #[test]
    fn text_field_scrolls_to_keep_the_caret_visible_from_servers() {
        assert_eq!(scroll_offset_for_caret(24.0, 24.0, 100.0), 0.0);
        assert_eq!(scroll_offset_for_caret(98.0, 98.0, 100.0), 0.0);
        assert_eq!(scroll_offset_for_caret(0.0, 240.0, 100.0), 0.0);

        let end = scroll_offset_for_caret(240.0, 240.0, 100.0);
        assert!(end > 0.0, "{end}");
        let visible_caret = 240.0 - end;
        assert!((0.0..=100.0).contains(&visible_caret), "{visible_caret}");
        assert!(visible_caret + CARET_WIDTH <= 100.0, "{visible_caret}");

        let middle = scroll_offset_for_caret(120.0, 240.0, 100.0);
        assert!(middle > 0.0 && middle < end, "{middle}");
    }
}
