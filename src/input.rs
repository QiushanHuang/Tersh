//! Single-line file-workbench input. The caret is always at a grapheme boundary.
use unicode_segmentation::{GraphemeCursor, UnicodeSegmentation};

#[derive(Debug, Default)]
pub(crate) struct Input {
    value: String,
    caret: usize,
}

impl Input {
    pub fn set(&mut self, value: String) {
        self.caret = value.len();
        self.value = value;
    }
    pub fn clear(&mut self) {
        self.value.clear();
        self.caret = 0;
    }
    pub fn take(&mut self) -> String {
        self.caret = 0;
        std::mem::take(&mut self.value)
    }
    pub fn text(&self) -> &str {
        &self.value
    }
    pub fn split(&self) -> (&str, &str) {
        self.value.split_at(self.caret)
    }

    fn previous(&self) -> usize {
        self.value[..self.caret]
            .grapheme_indices(true)
            .next_back()
            .map_or(0, |(i, _)| i)
    }
    fn next(&self) -> usize {
        self.caret
            + self.value[self.caret..]
                .graphemes(true)
                .next()
                .map_or(0, str::len)
    }
    fn normalize(&mut self) {
        // Inserting a joiner or deleting a separator can combine neighbors.
        if self.caret == 0 || self.caret == self.value.len() {
            return;
        }
        let mut cursor = GraphemeCursor::new(self.caret, self.value.len(), true);
        if !cursor.is_boundary(&self.value, 0).expect("complete input") {
            self.caret = cursor
                .next_boundary(&self.value, 0)
                .expect("complete input")
                .unwrap_or(self.value.len());
        }
    }
    pub fn insert(&mut self, ch: char) {
        self.value.insert(self.caret, ch);
        self.caret += ch.len_utf8();
        self.normalize();
    }
    pub fn left(&mut self) {
        self.caret = self.previous();
    }
    pub fn right(&mut self) {
        self.caret = self.next();
    }
    pub fn home(&mut self) {
        self.caret = 0;
    }
    pub fn end(&mut self) {
        self.caret = self.value.len();
    }
    pub fn backspace(&mut self) {
        let start = self.previous();
        self.value.drain(start..self.caret);
        self.caret = start;
        self.normalize();
    }
    pub fn delete(&mut self) {
        self.value.drain(self.caret..self.next());
        self.normalize();
    }
    pub fn clear_before_cursor(&mut self) {
        self.value.drain(..self.caret);
        self.caret = 0;
    }
}
