//! Dates as spreadsheet serial numbers: whole days since 30 December 1899, time as the fraction.
//!
//! Month and day names, date order and clock style follow `LC_TIME`.

use std::sync::OnceLock;

use serde::{Deserialize, Serialize};

const EN_MONTHS_SHORT: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];
const EN_MONTHS_LONG: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];
const ID_MONTHS_SHORT: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "Mei", "Jun", "Jul", "Agu", "Sep", "Okt", "Nov", "Des",
];
const ID_MONTHS_LONG: [&str; 12] = [
    "Januari",
    "Februari",
    "Maret",
    "April",
    "Mei",
    "Juni",
    "Juli",
    "Agustus",
    "September",
    "Oktober",
    "November",
    "Desember",
];
const EN_DAYS_LONG: [&str; 7] = [
    "Sunday",
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
];
const EN_DAYS_SHORT: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
const ID_DAYS_LONG: [&str; 7] = [
    "Minggu", "Senin", "Selasa", "Rabu", "Kamis", "Jumat", "Sabtu",
];
const ID_DAYS_SHORT: [&str; 7] = ["Min", "Sen", "Sel", "Rab", "Kam", "Jum", "Sab"];
const EN_WEEKDAYS_SHORT: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
const EN_WEEKDAYS_LONG: [&str; 7] = [
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
    "Sunday",
];
const ID_WEEKDAYS_SHORT: [&str; 7] = ["Sen", "Sel", "Rab", "Kam", "Jum", "Sab", "Min"];
const ID_WEEKDAYS_LONG: [&str; 7] = [
    "Senin", "Selasa", "Rabu", "Kamis", "Jumat", "Sabtu", "Minggu",
];

/// Serial of the Unix epoch.
pub const UNIX_EPOCH: f64 = 25_569.0;

/// How a date is written in a cell. Medium matches the long-standing locale-aware rendering.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum DateStyle {
    Short,
    #[default]
    Medium,
    Long,
    Iso,
    DayMonthYear,
    MonthYear,
}

impl DateStyle {
    pub const ALL: [Self; 6] = [
        Self::Short,
        Self::Medium,
        Self::Long,
        Self::Iso,
        Self::DayMonthYear,
        Self::MonthYear,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Short => "Short Date",
            Self::Medium => "Medium Date",
            Self::Long => "Long Date",
            Self::Iso => "ISO Date",
            Self::DayMonthYear => "Day/Month/Year",
            Self::MonthYear => "Month and Year",
        }
    }

    /// The spreadsheet date pattern this style uses for its hint.
    pub fn pattern(self) -> &'static str {
        match self {
            Self::Short => "dd-mm-yy",
            Self::Medium if day_first() => "d mmm yyyy",
            Self::Medium => "mmm d, yyyy",
            Self::Long => "dddd, dd mmmm yyyy",
            Self::Iso => "yyyy-mm-dd",
            Self::DayMonthYear => "dd/mm/yyyy",
            Self::MonthYear => "mmmm yyyy",
        }
    }

    pub fn format(self, serial: f64) -> Option<String> {
        if self == Self::Medium {
            display(serial)
        } else {
            pattern(serial, self.pattern())
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct DateLocale {
    indonesian: bool,
    day_first: bool,
    time_24: bool,
}

fn locale() -> &'static DateLocale {
    static LOCALE: OnceLock<DateLocale> = OnceLock::new();
    LOCALE.get_or_init(|| {
        let tag = crate::money::locale_for("LC_TIME");
        let lower = tag.trim().to_ascii_lowercase();
        let stem = lower.split(['.', '@']).next().unwrap_or("");
        let (language, region) = match stem.split_once(['_', '-']) {
            Some((language, region)) => (language, Some(region)),
            None => (stem, None),
        };
        let indonesian = matches!(language, "id" | "in");
        let month_first = matches!(stem, "c" | "posix")
            || (language == "en"
                && matches!(
                    region,
                    None | Some("us" | "pr" | "vi" | "gu" | "as" | "mp" | "fm" | "mh" | "pw")
                ));
        DateLocale {
            indonesian,
            day_first: !month_first,
            time_24: !month_first,
        }
    })
}

fn month_short(m: i64) -> &'static str {
    let list = if locale().indonesian {
        &ID_MONTHS_SHORT
    } else {
        &EN_MONTHS_SHORT
    };
    list[(m - 1) as usize]
}

fn month_long(m: i64) -> &'static str {
    let list = if locale().indonesian {
        &ID_MONTHS_LONG
    } else {
        &EN_MONTHS_LONG
    };
    list[(m - 1) as usize]
}

fn day_long(i: usize) -> &'static str {
    if locale().indonesian {
        ID_DAYS_LONG[i]
    } else {
        EN_DAYS_LONG[i]
    }
}

fn day_short(i: usize) -> &'static str {
    if locale().indonesian {
        ID_DAYS_SHORT[i]
    } else {
        EN_DAYS_SHORT[i]
    }
}

/// Month names in calendar order, long or three letters, in the system's date locale.
pub fn month_names(short: bool) -> &'static [&'static str] {
    match (locale().indonesian, short) {
        (true, true) => &ID_MONTHS_SHORT,
        (true, false) => &ID_MONTHS_LONG,
        (false, true) => &EN_MONTHS_SHORT,
        (false, false) => &EN_MONTHS_LONG,
    }
}

/// Weekday names from Monday to Sunday, long or three letters, in the system's date locale.
pub fn weekday_names(short: bool) -> &'static [&'static str] {
    match (locale().indonesian, short) {
        (true, true) => &ID_WEEKDAYS_SHORT,
        (true, false) => &ID_WEEKDAYS_LONG,
        (false, true) => &EN_WEEKDAYS_SHORT,
        (false, false) => &EN_WEEKDAYS_LONG,
    }
}

/// Whether the locale writes dates day first, as `21/12/2026`.
pub fn day_first() -> bool {
    locale().day_first
}

/// Days since 1970-01-01 for a proleptic Gregorian date (Howard Hinnant's `days_from_civil`).
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// The serial of a date. Months and days past their end roll over, as `DATE` allows.
pub fn serial(y: i64, m: i64, d: i64) -> f64 {
    let y = y + (m - 1).div_euclid(12);
    let m = (m - 1).rem_euclid(12) + 1;
    (days_from_civil(y, m, 1) + d - 1) as f64 + UNIX_EPOCH
}

/// `(year, month, day)` of a serial, or `None` outside years 1 to 9999.
pub fn civil(serial: f64) -> Option<(i64, i64, i64)> {
    if !(-693_593.0..2_958_466.0).contains(&serial) {
        return None;
    }
    let z = serial.floor() as i64 - UNIX_EPOCH as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    Some((yoe + era * 400 + i64::from(m <= 2), m, d))
}

pub fn days_in_month(y: i64, m: i64) -> i64 {
    (serial(y, m + 1, 1) - serial(y, m, 1)) as i64
}

/// 0 is Sunday.
pub fn weekday(serial: f64) -> i64 {
    (serial.floor() as i64 - 1).rem_euclid(7)
}

fn valid(y: i64, m: i64, d: i64) -> Option<f64> {
    ((1..=9999).contains(&y) && (1..=12).contains(&m) && d >= 1 && d <= days_in_month(y, m))
        .then(|| serial(y, m, d))
}

fn month_number(word: &str) -> Option<i64> {
    for list in [
        &EN_MONTHS_SHORT[..],
        &EN_MONTHS_LONG[..],
        &ID_MONTHS_SHORT[..],
        &ID_MONTHS_LONG[..],
    ] {
        if let Some(i) = list.iter().position(|n| word.eq_ignore_ascii_case(n)) {
            return Some(i as i64 + 1);
        }
    }
    None
}

fn digits(s: &str) -> Option<i64> {
    (!s.is_empty() && s.len() <= 4 && s.bytes().all(|b| b.is_ascii_digit()))
        .then(|| s.parse::<i64>().ok())?
}

fn numeric_date(s: &str) -> Option<f64> {
    for sep in ['/', '.', '-'] {
        let parts: Vec<&str> = s.split(sep).collect();
        if parts.len() != 3
            || parts
                .iter()
                .any(|p| p.is_empty() || !p.bytes().all(|b| b.is_ascii_digit()))
        {
            continue;
        }
        let Some(a) = digits(parts[0]) else {
            continue;
        };
        let Some(b) = digits(parts[1]) else {
            continue;
        };
        if parts[0].len() == 4 {
            if let Some(day) = digits(parts[2]) {
                return valid(a, b, day);
            }
            return None;
        }
        let year = match parts[2].len() {
            4 => digits(parts[2])?,
            2 => {
                let y = digits(parts[2])?;
                if y < 50 { 2000 + y } else { 1900 + y }
            }
            _ => continue,
        };
        let (month, day) = if locale().day_first { (b, a) } else { (a, b) };
        if let Some(date) = valid(year, month, day) {
            return Some(date);
        }
        // An unambiguous date in the other order is still accepted.
        let (month, day) = if locale().day_first { (a, b) } else { (b, a) };
        return valid(year, month, day);
    }
    None
}

/// Reads `2026-12-21`, locale-ordered `21/12/2026` or `12/21/2026`, dot-separated dates,
/// English or Indonesian month names (`Dec 21, 2026`, `21 Des 2026`, `21 December 2026`),
/// and years written with two digits.
pub fn parse(s: &str) -> Option<f64> {
    if let Some(date) = numeric_date(s) {
        return Some(date);
    }
    let words: Vec<&str> = s
        .split([' ', ','])
        .filter(|w| !w.is_empty())
        .collect();
    if words.len() != 3 || words[2].len() != 4 {
        return None;
    }
    let y = digits(words[2])?;
    let (a, b) = (digits(words[0]), digits(words[1]));
    let (ma, mb) = (month_number(words[0]), month_number(words[1]));
    match (ma, mb, a, b) {
        (Some(m), None, None, Some(d)) => valid(y, m, d),
        (None, Some(m), Some(d), None) => valid(y, m, d),
        _ => None,
    }
}

/// Today's serial formatted as a date and, when it has a time, a clock.
pub fn display(serial: f64) -> Option<String> {
    let (y, m, d) = civil(serial)?;
    let cls = locale();
    let date = if cls.day_first {
        format!("{} {} {}", d, month_short(m), y)
    } else {
        format!("{} {}, {}", month_short(m), d, y)
    };
    let minutes = (serial.rem_euclid(1.0) * 1440.0).floor() as i64;
    if minutes == 0 {
        return Some(date);
    }
    let (h, min) = (minutes / 60, minutes % 60);
    if cls.time_24 {
        Some(format!("{date} {h:02}:{min:02}"))
    } else {
        Some(format!(
            "{date} {}:{min:02} {}",
            (h + 11) % 12 + 1,
            if h < 12 { "AM" } else { "PM" }
        ))
    }
}

/// A date written in `style`.
pub fn styled(serial: f64, style: DateStyle) -> Option<String> {
    style.format(serial)
}

/// The time of day as the locale writes it.
pub fn time_of_day(hour: i64, minute: i64) -> String {
    if locale().time_24 {
        format!("{hour:02}:{minute:02}")
    } else {
        format!(
            "{}:{minute:02} {}",
            (hour + 11) % 12 + 1,
            if hour < 12 { "AM" } else { "PM" }
        )
    }
}

/// The list's word for the day before today.
pub fn yesterday() -> &'static str {
    if locale().indonesian {
        "Kemarin"
    } else {
        "Yesterday"
    }
}

/// Formats with a `TEXT` date pattern: `yyyy`, `yy`, `mmmm`, `mmm`, `mm`, `m`, `dddd`, `ddd`,
/// `dd`, `d`, with names from the system's date locale.
pub fn pattern(serial: f64, pat: &str) -> Option<String> {
    let (y, m, d) = civil(serial)?;
    let mut out = String::new();
    let chars: Vec<char> = pat.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i].to_ascii_lowercase();
        let n = chars[i..]
            .iter()
            .take_while(|x| x.to_ascii_lowercase() == c)
            .count();
        match (c, n) {
            ('y', 1..=2) => out.push_str(&format!("{:02}", y.rem_euclid(100))),
            ('y', _) => out.push_str(&format!("{y:04}")),
            ('m', 1) => out.push_str(&m.to_string()),
            ('m', 2) => out.push_str(&format!("{m:02}")),
            ('m', 3) => out.push_str(month_short(m)),
            ('m', _) => out.push_str(month_long(m)),
            ('d', 1) => out.push_str(&d.to_string()),
            ('d', 2) => out.push_str(&format!("{d:02}")),
            ('d', 3) => out.push_str(day_short(weekday(serial) as usize)),
            ('d', _) => out.push_str(day_long(weekday(serial) as usize)),
            _ => out.extend(&chars[i..i + n]),
        }
        i += n;
    }
    Some(out)
}
