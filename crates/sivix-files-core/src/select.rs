//! Which items are selected: click, Ctrl-click, Shift-click ranges and arrow-key moves.

use std::collections::BTreeSet;

#[derive(Default, Debug, Clone)]
pub struct Selection {
    set: BTreeSet<usize>,
    anchor: Option<usize>,
    focus: Option<usize>,
}

impl Selection {
    pub fn contains(&self, i: usize) -> bool {
        self.set.contains(&i)
    }

    pub fn len(&self) -> usize {
        self.set.len()
    }

    pub fn is_empty(&self) -> bool {
        self.set.is_empty()
    }

    pub fn indices(&self) -> Vec<usize> {
        self.set.iter().copied().collect()
    }

    /// The item keyboard actions start from.
    pub fn focus(&self) -> Option<usize> {
        self.focus
    }

    pub fn clear(&mut self) {
        self.set.clear();
        self.anchor = None;
        self.focus = None;
    }

    pub fn select_all(&mut self, n: usize) {
        self.set = (0..n).collect();
        self.anchor = (n > 0).then_some(0);
        self.focus = n.checked_sub(1);
    }

    pub fn select_only(&mut self, i: usize) {
        self.set.clear();
        self.set.insert(i);
        self.anchor = Some(i);
        self.focus = Some(i);
    }

    pub fn click(&mut self, i: usize, ctrl: bool, shift: bool) {
        if shift {
            let a = self.anchor.unwrap_or(i);
            let (lo, hi) = (a.min(i), a.max(i));
            if !ctrl {
                self.set.clear();
            }
            self.set.extend(lo..=hi);
            self.focus = Some(i);
        } else if ctrl {
            if !self.set.remove(&i) {
                self.set.insert(i);
            }
            self.anchor = Some(i);
            self.focus = Some(i);
        } else {
            self.select_only(i);
        }
    }

    /// Keep only indices below `n` (after the list got shorter, e.g. while searching).
    pub fn retain_below(&mut self, n: usize) {
        self.set.retain(|&i| i < n);
        if self.anchor.is_some_and(|a| a >= n) {
            self.anchor = None;
        }
        if self.focus.is_some_and(|f| f >= n) {
            self.focus = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_ctrl_and_shift_clicks() {
        let mut s = Selection::default();
        s.click(2, false, false);
        assert_eq!(s.indices(), vec![2]);
        s.click(4, true, false);
        assert_eq!(s.indices(), vec![2, 4]);
        s.click(2, true, false); // toggles off
        assert_eq!(s.indices(), vec![4]);
        s.click(4, false, false);
        s.click(7, false, true); // range from the anchor (4)
        assert_eq!(s.indices(), vec![4, 5, 6, 7]);
        s.click(5, false, true); // shrinks back around the same anchor
        assert_eq!(s.indices(), vec![4, 5]);
        s.click(9, true, true); // adds a range without dropping what's there
        assert_eq!(s.indices(), vec![4, 5, 6, 7, 8, 9]);
        s.click(1, false, false);
        assert_eq!(s.indices(), vec![1]);
        assert_eq!(s.focus(), Some(1));
    }

    #[test]
    fn select_all_clear_and_shrink() {
        let mut s = Selection::default();
        s.select_all(5);
        assert_eq!(s.len(), 5);
        assert_eq!(s.focus(), Some(4));
        s.retain_below(3);
        assert_eq!(s.indices(), vec![0, 1, 2]);
        assert_eq!(s.focus(), None);
        s.clear();
        assert!(s.is_empty());
        s.select_all(0);
        assert!(s.is_empty() && s.focus().is_none());
    }
}
