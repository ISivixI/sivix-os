//! A tiny single-line text editor for the search box, the path box and inline rename.
//! It only edits text and tracks the caret/selection; drawing is the app's job.

#[derive(Clone, Debug, Default)]
pub struct TextEdit {
    chars: Vec<char>,
    caret: usize,
    /// The other end of the selection (the caret is one end), if any.
    anchor: Option<usize>,
}

impl TextEdit {
    pub fn new(text: &str) -> Self {
        let chars: Vec<char> = text.chars().collect();
        Self {
            caret: chars.len(),
            chars,
            anchor: None,
        }
    }

    pub fn text(&self) -> String {
        self.chars.iter().collect()
    }

    pub fn is_empty(&self) -> bool {
        self.chars.is_empty()
    }

    pub fn len(&self) -> usize {
        self.chars.len()
    }

    pub fn caret(&self) -> usize {
        self.caret
    }

    /// Selected range as (start, end) in characters.
    pub fn selection(&self) -> Option<(usize, usize)> {
        self.anchor
            .filter(|&a| a != self.caret)
            .map(|a| (a.min(self.caret), a.max(self.caret)))
    }

    pub fn selected_text(&self) -> String {
        self.selection()
            .map(|(a, b)| self.chars[a..b].iter().collect())
            .unwrap_or_default()
    }

    /// Text before the caret, for measuring where to draw it.
    pub fn before_caret(&self) -> String {
        self.chars[..self.caret].iter().collect()
    }

    pub fn select_all(&mut self) {
        self.anchor = Some(0);
        self.caret = self.chars.len();
    }

    /// Select everything before the last dot, like Explorer does when renaming a file.
    pub fn select_stem(&mut self) {
        let end = self
            .chars
            .iter()
            .rposition(|&c| c == '.')
            .filter(|&i| i > 0)
            .unwrap_or(self.chars.len());
        self.anchor = Some(0);
        self.caret = end;
    }

    pub fn set_text(&mut self, text: &str) {
        self.chars = text.chars().collect();
        self.caret = self.chars.len();
        self.anchor = None;
    }

    fn delete_selection(&mut self) -> bool {
        if let Some((a, b)) = self.selection() {
            self.chars.drain(a..b);
            self.caret = a;
            self.anchor = None;
            true
        } else {
            self.anchor = None;
            false
        }
    }

    /// Typed text replaces the selection. Control characters are ignored.
    pub fn insert(&mut self, s: &str) {
        self.delete_selection();
        for c in s.chars().filter(|c| !c.is_control()) {
            self.chars.insert(self.caret, c);
            self.caret += 1;
        }
    }

    pub fn backspace(&mut self) {
        if !self.delete_selection() && self.caret > 0 {
            self.caret -= 1;
            self.chars.remove(self.caret);
        }
    }

    pub fn delete(&mut self) {
        if !self.delete_selection() && self.caret < self.chars.len() {
            self.chars.remove(self.caret);
        }
    }

    fn move_to(&mut self, to: usize, extend: bool) {
        if extend {
            if self.anchor.is_none() {
                self.anchor = Some(self.caret);
            }
        } else if let Some((a, b)) = self.selection() {
            // Plain arrows collapse a selection towards the direction of travel.
            self.anchor = None;
            if to < self.caret {
                self.caret = a;
            } else if to > self.caret {
                self.caret = b;
            }
            return;
        } else {
            self.anchor = None;
        }
        self.caret = to.min(self.chars.len());
    }

    pub fn left(&mut self, extend: bool) {
        self.move_to(self.caret.saturating_sub(1), extend);
    }

    pub fn right(&mut self, extend: bool) {
        self.move_to((self.caret + 1).min(self.chars.len()), extend);
    }

    pub fn home(&mut self, extend: bool) {
        self.move_to(0, extend);
    }

    pub fn end(&mut self, extend: bool) {
        self.move_to(self.chars.len(), extend);
    }

    /// Caret position (in characters) closest to an x offset, given each prefix's width.
    pub fn index_at(&self, x: f32, prefix_width: impl Fn(&str) -> f32) -> usize {
        let mut best = (0usize, f32::MAX);
        let mut prefix = String::new();
        for i in 0..=self.chars.len() {
            if i > 0 {
                prefix.push(self.chars[i - 1]);
            }
            let d = (prefix_width(&prefix) - x).abs();
            if d < best.1 {
                best = (i, d);
            }
        }
        best.0
    }

    pub fn place_caret(&mut self, at: usize, extend: bool) {
        self.move_to(at.min(self.chars.len()), extend);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typing_and_deleting() {
        let mut t = TextEdit::new("abc");
        assert_eq!(t.caret(), 3);
        t.insert("d");
        t.left(false);
        t.left(false);
        t.insert("X");
        assert_eq!(t.text(), "abXcd");
        t.backspace();
        t.delete();
        assert_eq!(t.text(), "abd");
        t.home(false);
        t.backspace(); // nothing before the caret
        t.end(false);
        t.delete(); // nothing after
        assert_eq!(t.text(), "abd");
        t.insert("é✓\n"); // control chars dropped, any Unicode kept
        assert_eq!(t.text(), "abdé✓");
    }

    #[test]
    fn selection_replace_and_collapse() {
        let mut t = TextEdit::new("hello world");
        t.home(false);
        for _ in 0..5 {
            t.right(true);
        }
        assert_eq!(t.selected_text(), "hello");
        t.insert("Howdy");
        assert_eq!(t.text(), "Howdy world");
        t.select_all();
        assert_eq!(t.selection(), Some((0, 11)));
        t.backspace();
        assert!(t.is_empty());
        let mut t = TextEdit::new("abcd");
        t.home(false);
        t.right(true);
        t.right(true);
        t.right(false); // collapses to the right end of the selection
        assert_eq!((t.selection(), t.caret()), (None, 2));
        t.left(true);
        t.left(false); // collapses to the left end of the selection
        assert_eq!(t.caret(), 1);
        t.left(false);
        assert_eq!(t.caret(), 0);
    }

    #[test]
    fn rename_selects_the_stem() {
        let mut t = TextEdit::new("report.final.pdf");
        t.select_stem();
        assert_eq!(t.selected_text(), "report.final");
        let mut t = TextEdit::new(".gitignore");
        t.select_stem();
        assert_eq!(t.selected_text(), ".gitignore");
        let mut t = TextEdit::new("Makefile");
        t.select_stem();
        assert_eq!(t.selected_text(), "Makefile");
    }

    #[test]
    fn clicking_places_the_caret() {
        let t = TextEdit::new("abcd");
        let w = |s: &str| s.chars().count() as f32 * 10.0;
        assert_eq!(t.index_at(0.0, w), 0);
        assert_eq!(t.index_at(14.0, w), 1);
        assert_eq!(t.index_at(16.0, w), 2);
        assert_eq!(t.index_at(500.0, w), 4);
        let mut t = t;
        t.place_caret(2, false);
        t.place_caret(4, true);
        assert_eq!(t.selected_text(), "cd");
    }
}
