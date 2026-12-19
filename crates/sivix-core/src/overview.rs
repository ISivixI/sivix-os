//! Layout and search maths for the Activities overview. Pure, so it is tested on any host.

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cell {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

/// Places `n` window cards in `area` = [x, y, w, h]. Every cell has the same size and
/// the cards are as big as they can be (never bigger than `max`), the last row is
/// centred. `aspect` is the width over height of a card including its caption.
pub fn window_cells(n: usize, area: [f32; 4], aspect: f32, gap: f32, max: [f32; 2]) -> Vec<Cell> {
    if n == 0 {
        return Vec::new();
    }
    let [ax, ay, aw, ah] = area;
    let mut best = (1usize, 0.0f32, 0.0f32, 0.0f32);
    for cols in 1..=n {
        let rows = n.div_ceil(cols);
        let cw = ((aw - gap * (cols as f32 - 1.0)) / cols as f32).min(max[0]);
        let ch = ((ah - gap * (rows as f32 - 1.0)) / rows as f32).min(max[1]);
        // The card's real size inside the cell.
        let w = cw.min(ch * aspect);
        if w > best.1 {
            best = (cols, w, cw, ch);
        }
    }
    let (cols, _, cw, ch) = best;
    let rows = n.div_ceil(cols);
    let total_h = rows as f32 * ch + gap * (rows as f32 - 1.0);
    let top = ay + ((ah - total_h) / 2.0).max(0.0);
    (0..n)
        .map(|i| {
            let (r, c) = (i / cols, i % cols);
            let in_row = if r + 1 == rows { n - r * cols } else { cols };
            let row_w = in_row as f32 * cw + gap * (in_row as f32 - 1.0);
            let left = ax + (aw - row_w) / 2.0;
            Cell {
                x: left + c as f32 * (cw + gap),
                y: top + r as f32 * (ch + gap),
                w: cw,
                h: ch,
            }
        })
        .collect()
}

/// Columns for the app grid: as many `tile`-wide columns as fit, between 3 and `max`.
pub fn app_columns(width: f32, tile: f32, max: usize) -> usize {
    ((width / tile).floor() as usize).clamp(3, max.max(3))
}

/// Indices of `names` that match `query`, best first: names that start with it, then
/// names with a word that starts with it, then names that contain it. Empty query: all.
pub fn filter_apps(names: &[&str], query: &str) -> Vec<usize> {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return (0..names.len()).collect();
    }
    let mut ranked: Vec<(u8, usize)> = Vec::new();
    for (i, n) in names.iter().enumerate() {
        let l = n.to_lowercase();
        let rank = if l.starts_with(&q) {
            0
        } else if l.split(|c: char| !c.is_alphanumeric()).any(|w| w.starts_with(&q)) {
            1
        } else if l.contains(&q) {
            2
        } else {
            continue;
        };
        ranked.push((rank, i));
    }
    ranked.sort_by_key(|&(r, i)| (r, names[i].to_lowercase()));
    ranked.into_iter().map(|(_, i)| i).collect()
}

/// Windows whose title or app name contains the query (empty: all).
pub fn window_matches(title: &str, app: &str, query: &str) -> bool {
    let q = query.trim().to_lowercase();
    q.is_empty() || title.to_lowercase().contains(&q) || app.to_lowercase().contains(&q)
}

#[cfg(test)]
mod tests {
    use super::*;

    const AREA: [f32; 4] = [0.0, 0.0, 1600.0, 800.0];

    #[test]
    fn cells_stay_inside_the_area_and_do_not_overlap() {
        for n in 1..=20 {
            let cells = window_cells(n, AREA, 1.5, 24.0, [480.0, 360.0]);
            assert_eq!(cells.len(), n);
            for c in &cells {
                assert!(c.x >= -0.01 && c.y >= -0.01, "{n}: {c:?}");
                assert!(c.x + c.w <= 1600.01 && c.y + c.h <= 800.01, "{n}: {c:?}");
            }
            for (i, a) in cells.iter().enumerate() {
                for b in &cells[i + 1..] {
                    let apart = a.x + a.w <= b.x + 0.01
                        || b.x + b.w <= a.x + 0.01
                        || a.y + a.h <= b.y + 0.01
                        || b.y + b.h <= a.y + 0.01;
                    assert!(apart, "{n}: {a:?} overlaps {b:?}");
                }
            }
        }
    }

    #[test]
    fn one_window_is_centred_and_capped() {
        let c = window_cells(1, AREA, 1.5, 24.0, [480.0, 360.0]);
        assert_eq!(c[0].w, 480.0);
        assert!((c[0].x + c[0].w / 2.0 - 800.0).abs() < 0.01);
        assert!((c[0].y + c[0].h / 2.0 - 400.0).abs() < 0.01);
    }

    #[test]
    fn more_windows_means_smaller_cards() {
        let two = window_cells(2, AREA, 1.5, 24.0, [2000.0, 2000.0]);
        let nine = window_cells(9, AREA, 1.5, 24.0, [2000.0, 2000.0]);
        assert!(nine[0].w < two[0].w);
        assert!(window_cells(0, AREA, 1.5, 24.0, [480.0, 360.0]).is_empty());
    }

    #[test]
    fn app_search_ranks_prefix_then_word_then_substring() {
        let names = ["Notepad", "Windows Terminal", "Terminal Services", "Paint", "Interterm"];
        let r = filter_apps(&names, "term");
        assert_eq!(r, vec![2, 1, 4]);
        assert_eq!(filter_apps(&names, "  PAINT "), vec![3]);
        assert_eq!(filter_apps(&names, "").len(), 5);
        assert!(filter_apps(&names, "zzz").is_empty());
    }

    #[test]
    fn columns_are_clamped() {
        assert_eq!(app_columns(300.0, 160.0, 8), 3);
        assert_eq!(app_columns(1000.0, 160.0, 8), 6);
        assert_eq!(app_columns(5000.0, 160.0, 8), 8);
    }

    #[test]
    fn window_search_matches_title_or_app() {
        assert!(window_matches("Budget.xlsx - Excel", "Excel", "budget"));
        assert!(window_matches("Untitled", "Notepad", "pad"));
        assert!(!window_matches("Untitled", "Notepad", "excel"));
        assert!(window_matches("x", "y", ""));
    }
}
