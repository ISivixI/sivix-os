//! Month-grid arithmetic for the calendar popover (no date library needed).

pub fn is_leap(year: i32) -> bool {
    (year % 4 == 0 && year % 100 != 0) || year % 400 == 0
}

pub fn days_in_month(year: i32, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        _ if is_leap(year) => 29,
        _ => 28,
    }
}

/// Day of week, 0 = Monday … 6 = Sunday (Sakamoto's method).
pub fn weekday(year: i32, month: u32, day: u32) -> u32 {
    const T: [i32; 12] = [0, 3, 2, 5, 0, 3, 5, 1, 4, 6, 2, 4];
    let y = if month < 3 { year - 1 } else { year };
    let sunday0 =
        (y + y / 4 - y / 100 + y / 400 + T[(month - 1) as usize] + day as i32).rem_euclid(7);
    ((sunday0 + 6) % 7) as u32
}

/// (year, month) moved by `delta` months.
pub fn add_months(year: i32, month: u32, delta: i32) -> (i32, u32) {
    let idx = year * 12 + (month as i32 - 1) + delta;
    (idx.div_euclid(12), (idx.rem_euclid(12) + 1) as u32)
}

/// One cell of the 6×7 grid.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cell {
    pub year: i32,
    pub month: u32,
    pub day: u32,
    pub in_month: bool,
}

/// 42 cells starting on `first_weekday` (0 = Monday), padded with the neighbouring
/// months' days like GNOME's calendar.
pub fn month_grid(year: i32, month: u32, first_weekday: u32) -> Vec<Cell> {
    let lead = (weekday(year, month, 1) + 7 - first_weekday % 7) % 7;
    let (py, pm) = add_months(year, month, -1);
    let (ny, nm) = add_months(year, month, 1);
    let prev_days = days_in_month(py, pm);
    let days = days_in_month(year, month);
    (0..42)
        .map(|i| {
            let i = i as i64 - lead as i64;
            if i < 0 {
                Cell {
                    year: py,
                    month: pm,
                    day: (prev_days as i64 + i + 1) as u32,
                    in_month: false,
                }
            } else if i < days as i64 {
                Cell {
                    year,
                    month,
                    day: i as u32 + 1,
                    in_month: true,
                }
            } else {
                Cell {
                    year: ny,
                    month: nm,
                    day: (i - days as i64 + 1) as u32,
                    in_month: false,
                }
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn weekdays() {
        assert_eq!(weekday(2026, 12, 18), 4); // Friday
        assert_eq!(weekday(2024, 2, 29), 3); // Thursday
        assert_eq!(weekday(2000, 1, 1), 5); // Saturday
    }

    #[test]
    fn grid_starts_on_requested_weekday() {
        // December 2026 starts on a Tuesday.
        let g = month_grid(2026, 12, 0);
        assert_eq!(g.len(), 42);
        assert_eq!(
            g[0],
            Cell {
                year: 2026,
                month: 11,
                day: 30,
                in_month: false
            }
        );
        assert_eq!(
            g[1],
            Cell {
                year: 2026,
                month: 12,
                day: 1,
                in_month: true
            }
        );
        let sunday_first = month_grid(2026, 12, 6);
        assert_eq!(sunday_first[2].day, 1);
        assert_eq!(g.iter().filter(|c| c.in_month).count(), 31);
    }

    #[test]
    fn month_math() {
        assert_eq!(add_months(2026, 12, 1), (2027, 1));
        assert_eq!(add_months(2026, 1, -1), (2025, 12));
        assert_eq!(days_in_month(2100, 2), 28);
        assert_eq!(days_in_month(2000, 2), 29);
    }
}
