use super::*;

pub(super) const FIELD_TEXT_SIZE: f32 = 11.5;
pub(super) const FIELD_PAD_X: f32 = 10.0;
pub(super) const CARET_WIDTH: f32 = 1.5;
pub(super) const SCROLL_PAD: f32 = 2.0;

pub(super) fn scroll_offset_for_caret(caret_x: f32, text_width: f32, viewport_width: f32) -> f32 {
    let viewport = viewport_width.max(1.0);
    if text_width + CARET_WIDTH <= viewport {
        return 0.0;
    }

    let max_offset = (text_width + CARET_WIDTH + SCROLL_PAD - viewport).max(0.0);
    let centred = caret_x + CARET_WIDTH * 0.5 - viewport * 0.5;
    centred.clamp(0.0, max_offset)
}

pub(super) struct TextField {
    pub(super) value: String,
    pub(super) cursor: usize,
    focus: Option<FocusHandle>,
}

impl TextField {
    pub(super) fn new(value: String) -> Self {
        Self {
            cursor: value.len(),
            value,
            focus: None,
        }
    }

    pub(super) fn set(&mut self, value: String) {
        self.cursor = value.len();
        self.value = value;
    }

    pub(super) fn ensure_focus(&mut self, cx: &App) {
        if self.focus.is_none() {
            self.focus = Some(cx.focus_handle());
        }
    }

    pub(super) fn focus_handle(&self) -> FocusHandle {
        self.focus
            .clone()
            .expect("text field focus handles are created before rendering")
    }

    pub(super) fn is_focused(&self, window: &Window) -> bool {
        self.focus
            .as_ref()
            .is_some_and(|handle| handle.is_focused(window))
    }

    pub(super) fn insert(&mut self, text: &str) {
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

    pub(super) fn backspace(&mut self) {
        if self.cursor == 0 {
            return;
        }
        let start = self.previous_boundary(self.cursor);
        self.value.replace_range(start..self.cursor, "");
        self.cursor = start;
    }

    pub(super) fn delete(&mut self) {
        let end = self.next_boundary(self.cursor);
        if end == self.cursor {
            return;
        }
        self.value.replace_range(self.cursor..end, "");
    }

    pub(super) fn move_left(&mut self) {
        self.cursor = self.previous_boundary(self.cursor);
    }

    pub(super) fn move_right(&mut self) {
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
