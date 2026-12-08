//! Clock formatting (strftime subset) and wake-up scheduling.
//!
//! The formatting core is pure (testable); day/month names come from a
//! `Names` provider, which in production asks Windows for the user's locale.
//! The clock wakes the process once per minute (once per second only if the
//! format contains `%S`), aligned to the boundary, never more often.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Tm {
    pub year: u16,
    pub month: u16, // 1..=12
    pub day: u16,   // 1..=31
    pub hour: u16,
    pub minute: u16,
    pub second: u16,
    pub millis: u16,
    pub weekday: u16, // 0 = Sunday
}

pub trait Names {
    fn weekday_short(&self, t: &Tm) -> String;
    fn weekday_long(&self, t: &Tm) -> String;
    fn month_short(&self, t: &Tm) -> String;
    fn month_long(&self, t: &Tm) -> String;
}

const SPECIFIERS: &str = "HMSIpdmyYaAbBej%";

pub fn validate_format(fmt: &str) -> Result<(), String> {
    if fmt.is_empty() {
        return Err("empty clock format".into());
    }
    let mut it = fmt.chars();
    while let Some(c) = it.next() {
        if c == '%' {
            match it.next() {
                Some(s) if SPECIFIERS.contains(s) => {}
                Some(s) => return Err(format!("unsupported specifier %{s}")),
                None => return Err("format ends with '%'".into()),
            }
        }
    }
    Ok(())
}

pub fn has_seconds(fmt: &str) -> bool {
    let mut it = fmt.chars();
    while let Some(c) = it.next() {
        if c == '%' && it.next() == Some('S') {
            return true;
        }
    }
    false
}

fn day_of_year(t: &Tm) -> u16 {
    const CUM: [u16; 12] = [0, 31, 59, 90, 120, 151, 181, 212, 243, 273, 304, 334];
    let leap = (t.year % 4 == 0 && t.year % 100 != 0) || t.year % 400 == 0;
    let m = (t.month.clamp(1, 12) - 1) as usize;
    CUM[m] + t.day + u16::from(leap && m >= 2)
}

pub fn format(fmt: &str, t: &Tm, names: &dyn Names) -> String {
    let mut out = String::with_capacity(fmt.len() + 8);
    let mut it = fmt.chars();
    while let Some(c) = it.next() {
        if c != '%' {
            out.push(c);
            continue;
        }
        match it.next() {
            Some('H') => out.push_str(&format!("{:02}", t.hour)),
            Some('M') => out.push_str(&format!("{:02}", t.minute)),
            Some('S') => out.push_str(&format!("{:02}", t.second)),
            Some('I') => {
                let h = t.hour % 12;
                out.push_str(&format!("{:02}", if h == 0 { 12 } else { h }))
            }
            Some('p') => out.push_str(if t.hour < 12 { "AM" } else { "PM" }),
            Some('d') => out.push_str(&format!("{:02}", t.day)),
            Some('e') => out.push_str(&format!("{:>2}", t.day)),
            Some('m') => out.push_str(&format!("{:02}", t.month)),
            Some('y') => out.push_str(&format!("{:02}", t.year % 100)),
            Some('Y') => out.push_str(&t.year.to_string()),
            Some('j') => out.push_str(&format!("{:03}", day_of_year(t))),
            Some('a') => out.push_str(&names.weekday_short(t)),
            Some('A') => out.push_str(&names.weekday_long(t)),
            Some('b') => out.push_str(&names.month_short(t)),
            Some('B') => out.push_str(&names.month_long(t)),
            Some('%') => out.push('%'),
            Some(o) => {
                out.push('%');
                out.push(o);
            }
            None => out.push('%'),
        }
    }
    out
}

/// Milliseconds until the next visible change of the clock, plus a small
/// margin so that the wake-up lands just *after* the boundary.
pub fn ms_until_next_tick(t: &Tm, seconds: bool) -> u32 {
    const MARGIN: u32 = 15;
    let ms_into_second = t.millis as u32;
    if seconds {
        1000 - ms_into_second + MARGIN
    } else {
        let ms_into_minute = t.second as u32 * 1000 + ms_into_second;
        60_000 - ms_into_minute + MARGIN
    }
}

/// Locale-aware names via GetDateFormatEx (user default locale).
pub struct LocaleNames;

impl LocaleNames {
    fn date_fmt(t: &Tm, picture: &str) -> String {
        use windows::Win32::Foundation::SYSTEMTIME;
        use windows::Win32::Globalization::{GetDateFormatEx, ENUM_DATE_FORMATS_FLAGS};
        let st = SYSTEMTIME {
            wYear: t.year,
            wMonth: t.month,
            wDayOfWeek: t.weekday,
            wDay: t.day,
            wHour: t.hour,
            wMinute: t.minute,
            wSecond: t.second,
            wMilliseconds: 0,
        };
        let pic = crate::win::wide(picture);
        let mut buf = [0u16; 64];
        // SAFETY: valid SYSTEMTIME, NUL-terminated picture string, bounded buffer.
        let n = unsafe {
            GetDateFormatEx(
                windows::core::PCWSTR::null(), // LOCALE_NAME_USER_DEFAULT
                ENUM_DATE_FORMATS_FLAGS(0),
                Some(&st),
                windows::core::PCWSTR(pic.as_ptr()),
                Some(&mut buf),
                windows::core::PCWSTR::null(),
            )
        };
        if n <= 1 {
            return String::new();
        }
        String::from_utf16_lossy(&buf[..(n - 1) as usize])
    }
}

impl Names for LocaleNames {
    fn weekday_short(&self, t: &Tm) -> String {
        Self::date_fmt(t, "ddd")
    }
    fn weekday_long(&self, t: &Tm) -> String {
        Self::date_fmt(t, "dddd")
    }
    fn month_short(&self, t: &Tm) -> String {
        Self::date_fmt(t, "MMM")
    }
    fn month_long(&self, t: &Tm) -> String {
        Self::date_fmt(t, "MMMM")
    }
}

pub fn now() -> Tm {
    // SAFETY: GetLocalTime has no preconditions.
    let st = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    Tm {
        year: st.wYear,
        month: st.wMonth,
        day: st.wDay,
        hour: st.wHour,
        minute: st.wMinute,
        second: st.wSecond,
        millis: st.wMilliseconds,
        weekday: st.wDayOfWeek,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct En;
    impl Names for En {
        fn weekday_short(&self, _: &Tm) -> String {
            "Tue".into()
        }
        fn weekday_long(&self, _: &Tm) -> String {
            "Tuesday".into()
        }
        fn month_short(&self, _: &Tm) -> String {
            "Dec".into()
        }
        fn month_long(&self, _: &Tm) -> String {
            "December".into()
        }
    }

    fn tm() -> Tm {
        Tm { year: 2026, month: 12, day: 8, hour: 0, minute: 5, second: 9, millis: 250, weekday: 2 }
    }

    #[test]
    fn formats() {
        let t = tm();
        assert_eq!(format("%H:%M", &t, &En), "00:05");
        assert_eq!(format("%I:%M %p", &t, &En), "12:05 AM");
        assert_eq!(format("%a %e %b %Y", &t, &En), "Tue  8 Dec 2026");
        assert_eq!(format("%A %d/%m/%y %S%%", &t, &En), "Tuesday 08/12/26 09%");
        assert_eq!(format("%j", &t, &En), "342");
        assert_eq!(format("100%", &t, &En), "100%");
        let pm = Tm { hour: 13, ..t };
        assert_eq!(format("%I %p", &pm, &En), "01 PM");
    }

    #[test]
    fn day_of_year_leap() {
        let t = Tm { year: 2024, month: 3, day: 1, ..tm() };
        assert_eq!(day_of_year(&t), 61);
        let t = Tm { year: 2100, month: 3, day: 1, ..tm() };
        assert_eq!(day_of_year(&t), 60);
    }

    #[test]
    fn validation() {
        assert!(validate_format("%H:%M").is_ok());
        assert!(validate_format("%Q").is_err());
        assert!(validate_format("abc%").is_err());
        assert!(validate_format("").is_err());
        assert!(has_seconds("%H:%M:%S"));
        assert!(!has_seconds("%H:%M %%S"));
    }

    #[test]
    fn tick_scheduling() {
        let t = tm(); // 00:05:09.250
        assert_eq!(ms_until_next_tick(&t, false), 60_000 - 9_250 + 15);
        assert_eq!(ms_until_next_tick(&t, true), 750 + 15);
        let t = Tm { second: 59, millis: 999, ..tm() };
        assert_eq!(ms_until_next_tick(&t, false), 1 + 15);
    }
}
