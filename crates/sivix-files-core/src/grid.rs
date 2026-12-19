//! Where every item sits in the content area, in logical pixels, for both views.
//!
//! Grid view has two headed sections (Folders, then Files); list view is one stream of
//! rows. The positions are plain arithmetic, so a folder with 50,000 files still costs
//! nothing: only the visible rows are ever asked for.


#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }
    pub fn contains(&self, px: f32, py: f32) -> bool {
        px >= self.x && px < self.x + self.w && py >= self.y && py < self.y + self.h
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ViewMode {
    Grid,
    List,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dir {
    Left,
    Right,
    Up,
    Down,
}

pub const PAD: f32 = 24.0;
pub const GAP: f32 = 8.0;
pub const TOP: f32 = 6.0;
pub const SECTION_H: f32 = 30.0;
pub const SECTION_GAP: f32 = 12.0;
pub const MIN_CELL_W: f32 = 148.0;
pub const CELL_H: f32 = 156.0;
pub const ROW_H: f32 = 44.0;
/// List rows sit a little inside the padding so the highlight has air around it.
pub const LIST_INSET: f32 = 14.0;

#[derive(Clone, Copy, Debug)]
pub struct Layout {
    pub mode: ViewMode,
    pub width: f32,
    pub folders: usize,
    pub files: usize,
    cols: usize,
    cell_w: f32,
}

impl Layout {
    pub fn new(mode: ViewMode, width: f32, folders: usize, files: usize) -> Self {
        let avail = (width - 2.0 * PAD).max(MIN_CELL_W);
        let cols = (((avail + GAP) / (MIN_CELL_W + GAP)).floor() as usize).max(1);
        let cell_w = (avail - GAP * (cols as f32 - 1.0)) / cols as f32;
        Self {
            mode,
            width,
            folders,
            files,
            cols,
            cell_w,
        }
    }

    pub fn len(&self) -> usize {
        self.folders + self.files
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn cols(&self) -> usize {
        match self.mode {
            ViewMode::Grid => self.cols,
            ViewMode::List => 1,
        }
    }

    fn rows_of(&self, count: usize) -> usize {
        count.div_ceil(self.cols)
    }

    /// Top of the section heading and of its first row (grid view). `s`: 0 folders, 1 files.
    fn section_tops(&self, s: usize) -> (f32, f32) {
        let mut top = TOP;
        if s == 1 && self.folders > 0 {
            let rows = self.rows_of(self.folders) as f32;
            top += SECTION_H + rows * (CELL_H + GAP) - GAP + SECTION_GAP;
        }
        (top, top + SECTION_H)
    }

    /// Section headings to draw: (title, y).
    pub fn headings(&self) -> Vec<(&'static str, f32)> {
        if self.mode == ViewMode::List {
            return Vec::new();
        }
        let mut v = Vec::new();
        if self.folders > 0 {
            v.push(("Folders", self.section_tops(0).0));
        }
        if self.files > 0 {
            v.push(("Files", self.section_tops(1).0));
        }
        v
    }

    pub fn content_height(&self) -> f32 {
        match self.mode {
            ViewMode::List => TOP + self.len() as f32 * ROW_H + PAD,
            ViewMode::Grid => {
                let s = if self.files > 0 { 1 } else { 0 };
                let (count, any) = if s == 1 {
                    (self.files, true)
                } else {
                    (self.folders, self.folders > 0)
                };
                if !any {
                    return 0.0;
                }
                let rows = self.rows_of(count) as f32;
                self.section_tops(s).1 + rows * (CELL_H + GAP) - GAP + PAD
            }
        }
    }

    /// (section, index within the section)
    fn split(&self, i: usize) -> (usize, usize) {
        if i < self.folders {
            (0, i)
        } else {
            (1, i - self.folders)
        }
    }

    pub fn rect(&self, i: usize) -> Rect {
        match self.mode {
            ViewMode::List => Rect::new(
                LIST_INSET,
                TOP + i as f32 * ROW_H,
                self.width - 2.0 * LIST_INSET,
                ROW_H,
            ),
            ViewMode::Grid => {
                let (s, k) = self.split(i);
                let (_, items) = self.section_tops(s);
                let (row, col) = (k / self.cols, k % self.cols);
                Rect::new(
                    PAD + col as f32 * (self.cell_w + GAP),
                    items + row as f32 * (CELL_H + GAP),
                    self.cell_w,
                    CELL_H,
                )
            }
        }
    }

    /// Which item is under (x, y), in content coordinates (scroll already applied).
    pub fn hit(&self, x: f32, y: f32) -> Option<usize> {
        match self.mode {
            ViewMode::List => {
                let k = ((y - TOP) / ROW_H).floor();
                if k < 0.0 || x < LIST_INSET || x > self.width - LIST_INSET {
                    return None;
                }
                let k = k as usize;
                (k < self.len()).then_some(k)
            }
            ViewMode::Grid => {
                for s in 0..2 {
                    let count = if s == 0 { self.folders } else { self.files };
                    if count == 0 {
                        continue;
                    }
                    let (_, items) = self.section_tops(s);
                    let rows = self.rows_of(count);
                    let bottom = items + rows as f32 * (CELL_H + GAP) - GAP;
                    if y < items || y >= bottom {
                        continue;
                    }
                    let row = ((y - items) / (CELL_H + GAP)).floor() as usize;
                    let col = (((x - PAD) / (self.cell_w + GAP)).floor()).max(0.0) as usize;
                    let k = row * self.cols + col;
                    if col >= self.cols || k >= count {
                        return None;
                    }
                    let i = if s == 0 { k } else { self.folders + k };
                    return self.rect(i).contains(x, y).then_some(i);
                }
                None
            }
        }
    }

    /// Items that intersect the vertical span [y0, y1).
    pub fn visible(&self, y0: f32, y1: f32) -> Vec<usize> {
        let mut out = Vec::new();
        match self.mode {
            ViewMode::List => {
                let first = (((y0 - TOP) / ROW_H).floor().max(0.0)) as usize;
                let last = (((y1 - TOP) / ROW_H).ceil().max(0.0)) as usize;
                out.extend(first..last.min(self.len()));
            }
            ViewMode::Grid => {
                for s in 0..2 {
                    let count = if s == 0 { self.folders } else { self.files };
                    if count == 0 {
                        continue;
                    }
                    let (_, items) = self.section_tops(s);
                    let rows = self.rows_of(count);
                    let step = CELL_H + GAP;
                    let first = (((y0 - items) / step).floor().max(0.0)) as usize;
                    let last = (((y1 - items) / step).ceil().max(0.0)) as usize;
                    let base = if s == 0 { 0 } else { self.folders };
                    for row in first..last.min(rows) {
                        for col in 0..self.cols {
                            let k = row * self.cols + col;
                            if k < count {
                                out.push(base + k);
                            }
                        }
                    }
                }
            }
        }
        out
    }

    /// Where an arrow key takes you from `i`.
    pub fn neighbor(&self, i: usize, dir: Dir) -> usize {
        let n = self.len();
        if n == 0 {
            return 0;
        }
        let i = i.min(n - 1);
        match (self.mode, dir) {
            (_, Dir::Left) | (ViewMode::List, Dir::Up) => i.saturating_sub(1),
            (_, Dir::Right) | (ViewMode::List, Dir::Down) => (i + 1).min(n - 1),
            (ViewMode::Grid, Dir::Down) => {
                let (s, k) = self.split(i);
                let count = if s == 0 { self.folders } else { self.files };
                let (row, col) = (k / self.cols, k % self.cols);
                if row + 1 < self.rows_of(count) {
                    let nk = ((row + 1) * self.cols + col).min(count - 1);
                    if s == 0 { nk } else { self.folders + nk }
                } else if s == 0 && self.files > 0 {
                    self.folders + col.min(self.files - 1)
                } else {
                    i
                }
            }
            (ViewMode::Grid, Dir::Up) => {
                let (s, k) = self.split(i);
                let (row, col) = (k / self.cols, k % self.cols);
                if row > 0 {
                    let nk = (row - 1) * self.cols + col;
                    if s == 0 { nk } else { self.folders + nk }
                } else if s == 1 && self.folders > 0 {
                    // Last row of the folders, same column (or its last item).
                    let last_row = self.rows_of(self.folders) - 1;
                    (last_row * self.cols + col).min(self.folders - 1)
                } else {
                    i
                }
            }
        }
    }

    /// The scroll offset that brings item `i` fully into a viewport of height `view_h`.
    pub fn scroll_to_show(&self, i: usize, current: f32, view_h: f32) -> f32 {
        let r = self.rect(i);
        let margin = 12.0;
        if r.y - margin < current {
            (r.y - margin).max(0.0)
        } else if r.y + r.h + margin > current + view_h {
            r.y + r.h + margin - view_h
        } else {
            current
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grid(folders: usize, files: usize) -> Layout {
        // 1100 wide: avail 1052 → 6 columns of ~ 168px.
        Layout::new(ViewMode::Grid, 1100.0, folders, files)
    }

    #[test]
    fn columns_adapt_to_width() {
        assert_eq!(Layout::new(ViewMode::Grid, 1100.0, 1, 0).cols(), 6);
        assert_eq!(Layout::new(ViewMode::Grid, 300.0, 1, 0).cols(), 1);
        assert_eq!(Layout::new(ViewMode::Grid, 20.0, 1, 0).cols(), 1);
        assert_eq!(Layout::new(ViewMode::List, 1100.0, 1, 0).cols(), 1);
        let l = grid(8, 6);
        let last = l.rect(5);
        assert!((last.x + last.w - (1100.0 - PAD)).abs() < 0.5, "cells fill the row");
    }

    #[test]
    fn sections_stack_and_height_adds_up() {
        let l = grid(8, 6);
        let h = l.headings();
        assert_eq!(h.len(), 2);
        assert_eq!(h[0].0, "Folders");
        // 8 folders in 6 columns = 2 rows, then the Files heading.
        let folder_bottom = l.rect(7).y + CELL_H;
        assert!(h[1].1 > folder_bottom);
        let file_row = l.rect(8);
        assert!((file_row.y - (h[1].1 + SECTION_H)).abs() < 0.01);
        let last = l.rect(13);
        assert!((l.content_height() - (last.y + CELL_H + PAD)).abs() < 0.01);
        // Only files: no Folders heading.
        assert_eq!(grid(0, 3).headings().len(), 1);
        assert_eq!(grid(0, 0).content_height(), 0.0);
    }

    #[test]
    fn hit_test_matches_rects() {
        let l = grid(8, 6);
        for i in 0..l.len() {
            let r = l.rect(i);
            assert_eq!(l.hit(r.x + r.w / 2.0, r.y + r.h / 2.0), Some(i), "item {i}");
        }
        let a = l.rect(0);
        let b = l.rect(1);
        // The gap between two cells and the area right of a short row hit nothing.
        assert_eq!(l.hit((a.x + a.w + b.x) / 2.0, a.y + 10.0), None);
        let r7 = l.rect(7);
        assert_eq!(l.hit(r7.x + 2.0 * (r7.w + GAP), r7.y + 20.0), None);
        assert_eq!(l.hit(5.0, 5.0), None);
    }

    #[test]
    fn visible_range_follows_the_viewport() {
        let l = grid(0, 60); // 10 rows
        let all = l.visible(0.0, 100000.0);
        assert_eq!(all.len(), 60);
        let top = l.visible(0.0, 100.0);
        assert!(top.contains(&0) && top.len() <= 12);
        let row5 = l.rect(30);
        let mid = l.visible(row5.y + 1.0, row5.y + 20.0);
        assert!(mid.contains(&30) && !mid.contains(&0));
    }

    #[test]
    fn arrows_cross_sections() {
        let l = grid(8, 6); // folders: rows of 6 + 2; files: one row of 6
        assert_eq!(l.neighbor(0, Dir::Right), 1);
        assert_eq!(l.neighbor(0, Dir::Left), 0);
        assert_eq!(l.neighbor(0, Dir::Down), 6); // folder row 2
        assert_eq!(l.neighbor(6, Dir::Down), 8 + 0); // into files, column 0
        assert_eq!(l.neighbor(7, Dir::Down), 8 + 1);
        assert_eq!(l.neighbor(2, Dir::Down), 7); // row 2 only has 2 items → last one
        assert_eq!(l.neighbor(8 + 1, Dir::Up), 7);
        assert_eq!(l.neighbor(8 + 5, Dir::Up), 7); // column 5 doesn't exist in row 2 → last
        assert_eq!(l.neighbor(13, Dir::Down), 13);
        assert_eq!(l.neighbor(13, Dir::Right), 13);
        assert_eq!(grid(0, 0).neighbor(0, Dir::Down), 0);
    }

    #[test]
    fn list_view() {
        let l = Layout::new(ViewMode::List, 900.0, 2, 3);
        assert!(l.headings().is_empty());
        assert_eq!(l.rect(2).y, TOP + 2.0 * ROW_H);
        assert_eq!(l.hit(100.0, TOP + 2.5 * ROW_H), Some(2));
        assert_eq!(l.hit(100.0, TOP + 5.5 * ROW_H), None);
        assert_eq!(l.hit(2.0, TOP + 10.0), None);
        assert_eq!(l.visible(0.0, 100.0), vec![0, 1, 2]);
        assert_eq!(l.neighbor(1, Dir::Down), 2);
        assert_eq!(l.neighbor(0, Dir::Up), 0);
        assert!((l.content_height() - (TOP + 5.0 * ROW_H + PAD)).abs() < 0.01);
    }

    #[test]
    fn scrolling_to_an_item() {
        let l = grid(0, 60);
        let r = l.rect(54);
        let s = l.scroll_to_show(54, 0.0, 500.0);
        assert!(r.y + r.h <= s + 500.0 && r.y >= s);
        assert_eq!(l.scroll_to_show(0, 0.0, 500.0), 0.0);
        let back = l.scroll_to_show(0, s, 500.0);
        assert!(back < s);
        let visible_already = l.scroll_to_show(3, 0.0, 500.0);
        assert_eq!(visible_already, 0.0);
    }
}
