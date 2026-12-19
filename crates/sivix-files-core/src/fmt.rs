//! Wording for sizes, counts and dates.

/// "212 KB", "8.4 MB", "1.6 KB", "512 B".
pub fn human_size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let mut v = bytes as f64;
    let mut u = 0;
    while v >= 1024.0 && u < UNITS.len() - 1 {
        v /= 1024.0;
        u += 1;
    }
    // Whole numbers read better for KB once they're past single digits.
    if u == 1 && v >= 10.0 {
        format!("{:.0} {}", v, UNITS[u])
    } else {
        format!("{:.1} {}", v, UNITS[u])
    }
}

fn thousands(n: usize) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// "1 item", "1,204 items".
pub fn item_count(n: usize) -> String {
    if n == 1 {
        "1 item".into()
    } else {
        format!("{} items", thousands(n))
    }
}

/// A wall-clock moment in the user's time zone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stamp {
    pub year: i32,
    pub month: u32,
    pub day: u32,
    pub hour: u32,
    pub minute: u32,
}

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// Days since 1970-01-01 for a civil date (Howard Hinnant's algorithm).
fn days_from_civil(y: i32, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y } as i64;
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = (m as i64 + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

fn clock(hour: u32, minute: u32) -> String {
    let (h12, ampm) = match hour {
        0 => (12, "AM"),
        1..=11 => (hour, "AM"),
        12 => (12, "PM"),
        _ => (hour - 12, "PM"),
    };
    format!("{h12}:{minute:02} {ampm}")
}

/// "Today, 9:12 PM", "Yesterday, 4:10 PM", "Dec 12, 4:10 PM", "Dec 12, 2024".
pub fn when(t: Stamp, now: Stamp) -> String {
    let diff = days_from_civil(now.year, now.month, now.day)
        - days_from_civil(t.year, t.month, t.day);
    let month = MONTHS[(t.month.clamp(1, 12) - 1) as usize];
    match diff {
        0 => format!("Today, {}", clock(t.hour, t.minute)),
        1 => format!("Yesterday, {}", clock(t.hour, t.minute)),
        _ if t.year == now.year => format!("{month} {}, {}", t.day, clock(t.hour, t.minute)),
        _ => format!("{month} {}, {}", t.day, t.year),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes() {
        assert_eq!(human_size(0), "0 B");
        assert_eq!(human_size(512), "512 B");
        assert_eq!(human_size(1638), "1.6 KB");
        assert_eq!(human_size(212 * 1024), "212 KB");
        assert_eq!(human_size(8_800_000), "8.4 MB");
        assert_eq!(human_size(1_200_000_000_000), "1.1 TB");
    }

    #[test]
    fn counts() {
        assert_eq!(item_count(0), "0 items");
        assert_eq!(item_count(1), "1 item");
        assert_eq!(item_count(1204), "1,204 items");
        assert_eq!(item_count(1_000_000), "1,000,000 items");
    }

    #[test]
    fn dates() {
        let now = Stamp { year: 2026, month: 12, day: 18, hour: 21, minute: 56 };
        let at = |y, m, d, h, mi| Stamp { year: y, month: m, day: d, hour: h, minute: mi };
        assert_eq!(when(at(2026, 12, 18, 21, 12), now), "Today, 9:12 PM");
        assert_eq!(when(at(2026, 12, 17, 0, 5), now), "Yesterday, 12:05 AM");
        assert_eq!(when(at(2026, 12, 12, 16, 10), now), "Dec 12, 4:10 PM");
        assert_eq!(when(at(2025, 3, 1, 8, 0), now), "Mar 1, 2025");
        // "Yesterday" works across a month and a year boundary.
        let jan1 = at(2027, 1, 1, 9, 0);
        assert_eq!(when(at(2026, 12, 31, 23, 59), jan1), "Yesterday, 11:59 PM");
        assert_eq!(when(at(2026, 12, 12, 12, 0), now), "Dec 12, 12:00 PM");
    }
}
