//! Locale-aware clock and date text from Windows itself (GetTimeFormatEx /
//! GetDateFormatEx), so 12/24-hour and month names follow the user's region settings
//! with no date library in the binary.

use windows::core::{HSTRING, PCWSTR};
use windows::Win32::Foundation::SYSTEMTIME;
use windows::Win32::Globalization::{
    GetDateFormatEx, GetLocaleInfoEx, GetTimeFormatEx, ENUM_DATE_FORMATS_FLAGS,
    LOCALE_IFIRSTDAYOFWEEK, TIME_FORMAT_FLAGS, TIME_NOSECONDS,
};
use windows::Win32::System::SystemInformation::GetLocalTime;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Now {
    pub year: i32,
    pub month: u32,
    pub day: u32,
    pub hour: u32,
    pub minute: u32,
    pub second: u32,
    pub millis: u32,
}

pub fn now() -> Now {
    let t = unsafe { GetLocalTime() };
    Now {
        year: t.wYear as i32,
        month: t.wMonth as u32,
        day: t.wDay as u32,
        hour: t.wHour as u32,
        minute: t.wMinute as u32,
        second: t.wSecond as u32,
        millis: t.wMilliseconds as u32,
    }
}

/// Milliseconds until the next minute (or second) boundary, for an aligned timer.
pub fn ms_until_next(seconds_too: bool) -> u32 {
    let n = now();
    if seconds_too {
        1000 - n.millis
    } else {
        (59 - n.second) * 1000 + (1000 - n.millis)
    }
}

fn st(year: i32, month: u32, day: u32) -> SYSTEMTIME {
    SYSTEMTIME {
        wYear: year as u16,
        wMonth: month as u16,
        wDay: day as u16,
        wHour: now().hour as u16,
        wMinute: now().minute as u16,
        ..Default::default()
    }
}

fn date_fmt(t: &SYSTEMTIME, pattern: &str) -> String {
    let pat = HSTRING::from(pattern);
    let mut buf = [0u16; 128];
    let n = unsafe {
        GetDateFormatEx(
            PCWSTR::null(),
            ENUM_DATE_FORMATS_FLAGS(0),
            Some(t),
            &pat,
            Some(&mut buf),
            PCWSTR::null(),
        )
    };
    String::from_utf16_lossy(&buf[..(n.max(1) - 1) as usize])
}

/// The user's short time ("19:22" or "7:22 PM"), optionally with seconds.
pub fn time_text(seconds: bool) -> String {
    let t = unsafe { GetLocalTime() };
    let mut buf = [0u16; 64];
    let flags = if seconds {
        TIME_FORMAT_FLAGS(0)
    } else {
        TIME_NOSECONDS
    };
    let n = unsafe {
        GetTimeFormatEx(
            PCWSTR::null(),
            flags,
            Some(&t),
            PCWSTR::null(),
            Some(&mut buf),
        )
    };
    String::from_utf16_lossy(&buf[..(n.max(1) - 1) as usize])
}

/// GNOME's panel clock: "Dec 18  19:22" (or "Fri Dec 18  19:22").
pub fn panel_clock(weekday: bool, seconds: bool) -> String {
    let t = unsafe { GetLocalTime() };
    let date = date_fmt(&t, if weekday { "ddd MMM d" } else { "MMM d" });
    format!("{date}  {}", time_text(seconds))
}

/// "Friday" / "December 18 2026", the calendar header lines.
pub fn long_weekday(year: i32, month: u32, day: u32) -> String {
    date_fmt(&st(year, month, day), "dddd")
}
pub fn long_date(year: i32, month: u32, day: u32) -> String {
    date_fmt(&st(year, month, day), "MMMM d yyyy")
}
pub fn month_title(year: i32, month: u32) -> String {
    date_fmt(&st(year, month, 1), "MMMM yyyy")
}

/// Narrow weekday letter for the grid header (from a date known to be that weekday).
/// `wd` is 0 = Monday … 6 = Sunday.
pub fn weekday_letter(wd: u32) -> String {
    // 2024-01-01 was a Monday.
    let s = date_fmt(&st(2024, 1, 1 + wd), "ddd");
    s.chars()
        .next()
        .map(|c| c.to_uppercase().collect())
        .unwrap_or_default()
}

/// First day of the week from the user's region settings (0 = Monday … 6 = Sunday).
pub fn first_weekday() -> u32 {
    let mut buf = [0u16; 4];
    let n = unsafe { GetLocaleInfoEx(PCWSTR::null(), LOCALE_IFIRSTDAYOFWEEK, Some(&mut buf)) };
    if n >= 2 {
        (buf[0] as u32).saturating_sub('0' as u32).min(6)
    } else {
        0
    }
}
