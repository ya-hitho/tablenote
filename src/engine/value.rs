//! Cell values, what typed text means, and how values are written out.

use std::cmp::Ordering;
use std::rc::Rc;

use serde::{Deserialize, Serialize};

use super::date;

use crate::engine::date::DateStyle;
use crate::money::{self, Money, NumberStyle};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ErrorKind {
    Div0,
    Value,
    Ref,
    Name,
    Num,
    NA,
    Circular,
    Parse,
}

impl ErrorKind {
    pub const ALL: [Self; 8] = [
        Self::Div0,
        Self::Value,
        Self::Ref,
        Self::Name,
        Self::Num,
        Self::NA,
        Self::Circular,
        Self::Parse,
    ];

    pub fn text(self) -> &'static str {
        match self {
            Self::Div0 => "#DIV/0!",
            Self::Value => "#VALUE!",
            Self::Ref => "#REF!",
            Self::Name => "#NAME?",
            Self::Num => "#NUM!",
            Self::NA => "#N/A",
            Self::Circular => "#CIRC!",
            Self::Parse => "#ERROR!",
        }
    }

    pub fn explain(self) -> &'static str {
        match self {
            Self::Div0 => "This formula divides by zero.",
            Self::Value => "A value in this formula is the wrong type.",
            Self::Ref => "This formula refers to a cell that no longer exists.",
            Self::Name => "This formula uses a name Tables doesn’t know.",
            Self::Num => "This formula’s result isn’t a valid number.",
            Self::NA => "No match was found.",
            Self::Circular => "This formula refers to itself.",
            Self::Parse => "This formula isn’t complete.",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Empty,
    Num(f64),
    Text(Rc<str>),
    Bool(bool),
    Err(ErrorKind),
    /// Numbers drawn as a small line.
    Spark(Rc<[f64]>),
}

impl Value {
    pub fn text(s: impl Into<Rc<str>>) -> Self {
        Self::Text(s.into())
    }

    pub fn num(n: f64) -> Self {
        if n.is_finite() {
            Self::Num(n)
        } else {
            Self::Err(ErrorKind::Num)
        }
    }

    pub fn as_num(&self) -> Result<f64, ErrorKind> {
        match self {
            Self::Empty => Ok(0.0),
            Self::Num(n) => Ok(*n),
            Self::Bool(b) => Ok(f64::from(u8::from(*b))),
            Self::Err(e) => Err(*e),
            Self::Text(s) => match parse_literal(s).0 {
                Self::Num(n) => Ok(n),
                _ => Err(ErrorKind::Value),
            },
            Self::Spark(_) => Err(ErrorKind::Value),
        }
    }

    pub fn as_bool(&self) -> Result<bool, ErrorKind> {
        match self {
            Self::Empty => Ok(false),
            Self::Num(n) => Ok(*n != 0.0),
            Self::Bool(b) => Ok(*b),
            Self::Err(e) => Err(*e),
            Self::Text(s) if s.eq_ignore_ascii_case("true") => Ok(true),
            Self::Text(s) if s.eq_ignore_ascii_case("false") => Ok(false),
            Self::Text(_) | Self::Spark(_) => Err(ErrorKind::Value),
        }
    }

    pub fn as_text(&self) -> Result<Rc<str>, ErrorKind> {
        match self {
            Self::Empty => Ok("".into()),
            Self::Num(n) => Ok(general_local(*n, 15).into()),
            Self::Bool(b) => Ok(if *b { "TRUE" } else { "FALSE" }.into()),
            Self::Text(s) => Ok(s.clone()),
            Self::Spark(ns) => Ok(blocks(ns).into()),
            Self::Err(e) => Err(*e),
        }
    }

    /// Spreadsheet order: numbers, then text (ignoring case), then booleans. An empty cell
    /// compares as the other side's zero.
    pub fn compare(&self, other: &Self) -> Ordering {
        let rank = |v: &Self| match v {
            Self::Num(_) => 0,
            Self::Text(_) => 1,
            Self::Bool(_) => 2,
            Self::Spark(_) => 3,
            Self::Err(_) => 4,
            Self::Empty => 5,
        };
        match (self, other) {
            (Self::Num(a), Self::Num(b)) => {
                // 0.1 + 0.2 equals 0.3 to someone reading a table.
                if (a - b).abs() <= a.abs().max(b.abs()) * 1e-15 {
                    Ordering::Equal
                } else {
                    a.total_cmp(b)
                }
            }
            (Self::Text(a), Self::Text(b)) => a.to_lowercase().cmp(&b.to_lowercase()),
            (Self::Bool(a), Self::Bool(b)) => a.cmp(b),
            (Self::Empty, Self::Empty) => Ordering::Equal,
            (Self::Empty, Self::Num(_)) => Self::Num(0.0).compare(other),
            (Self::Empty, Self::Text(_)) => Self::text("").compare(other),
            (Self::Empty, Self::Bool(_)) => Self::Bool(false).compare(other),
            (_, Self::Empty) => other.compare(self).reverse(),
            _ => rank(self).cmp(&rank(other)),
        }
    }
}

/// How a number is shown.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Format {
    #[default]
    Auto,
    Number,
    Currency,
    Accounting,
    Percent,
    Date,
    Text,
}

/// What typed text means: `$1,200` or `Rp1.200` is a number shown as currency, `12%` is 0.12
/// as a percentage.
pub fn parse_literal(input: &str) -> (Value, Format) {
    let s = input.trim();
    if s.is_empty() {
        return (
            if input.is_empty() {
                Value::Empty
            } else {
                Value::text(input)
            },
            Format::Auto,
        );
    }
    if let Some(text) = input.strip_prefix('\'') {
        return (Value::text(text), Format::Auto);
    }
    if s.eq_ignore_ascii_case("true") || s.eq_ignore_ascii_case("false") {
        return (Value::Bool(s.eq_ignore_ascii_case("true")), Format::Auto);
    }
    if let Some(n) = parse_money(s, &Money::system()) {
        return (Value::Num(n), Format::Currency);
    }
    let (neg, rest) = match s.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, s.strip_prefix('+').unwrap_or(s)),
    };
    let (percent, digits) = match rest.strip_suffix('%') {
        Some(d) => (true, d.trim_end()),
        _ => (false, rest),
    };
    let style = NumberStyle::system();
    let number = parse_local_number(digits, style.group, style.decimal)
        .map(|n| (n, digits.contains(style.group)))
        .or_else(|| parse_number(digits).map(|n| (n, digits.contains(','))));
    if let Some((n, grouped)) = number {
        let n = if neg { -n } else { n };
        let n = if percent { n / 100.0 } else { n };
        let format = if percent {
            Format::Percent
        } else if grouped {
            Format::Number
        } else {
            Format::Auto
        };
        return (Value::Num(n), format);
    }
    if let Some(serial) = date::parse(s) {
        return (Value::Num(serial), Format::Date);
    }
    (Value::text(input), Format::Auto)
}

fn symbol_prefix<'a>(s: &'a str, symbol: &str) -> Option<&'a str> {
    if symbol.is_empty() {
        return None;
    }
    if let Some(rest) = s.strip_prefix(symbol) {
        return Some(rest);
    }
    if symbol.is_ascii() && s.len() >= symbol.len() && s.is_char_boundary(symbol.len()) {
        let (head, rest) = s.split_at(symbol.len());
        if head.eq_ignore_ascii_case(symbol) {
            return Some(rest);
        }
    }
    None
}

fn symbol_suffix<'a>(s: &'a str, symbol: &str) -> Option<&'a str> {
    if symbol.is_empty() {
        return None;
    }
    if let Some(rest) = s.strip_suffix(symbol) {
        return Some(rest);
    }
    if symbol.is_ascii() && s.len() >= symbol.len() {
        let split = s.len() - symbol.len();
        if s.is_char_boundary(split) {
            let (rest, tail) = s.split_at(split);
            if tail.eq_ignore_ascii_case(symbol) {
                return Some(rest);
            }
        }
    }
    None
}

fn trim_sign<'a>(s: &'a str, neg: &mut bool) -> &'a str {
    if let Some(rest) = s.strip_prefix('-') {
        *neg = !*neg;
        rest.trim_start()
    } else if let Some(rest) = s.strip_prefix('+') {
        rest.trim_start()
    } else {
        s
    }
}

/// A number written with a locale's grouping and decimal marks, such as `2.400,50`.
fn parse_local_number(s: &str, group: char, decimal: char) -> Option<f64> {
    let s = s.trim();
    if s.is_empty() {
        return None;
    }
    let mut parts = s.split(decimal);
    let whole = parts.next()?;
    let frac = match parts.next() {
        Some("") => return None,
        Some(frac) => frac,
        None => "",
    };
    if parts.next().is_some() || !frac.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let groups: Vec<&str> = whole.split(group).collect();
    if groups
        .iter()
        .any(|g| g.is_empty() || !g.chars().all(|c| c.is_ascii_digit()))
    {
        return None;
    }
    if groups.len() > 1 && (groups[0].len() > 3 || groups[1..].iter().any(|g| g.len() != 3)) {
        return None;
    }
    let mut number = groups.concat();
    if !frac.is_empty() {
        number.push('.');
        number.push_str(frac);
    }
    number.parse().ok()
}

/// A number with a currency symbol, in the system locale or with an explicit `Rp` or `$`.
fn parse_money(input: &str, money: &Money) -> Option<f64> {
    let mut s = input.trim();
    if s.is_empty() {
        return None;
    }
    let mut negative = false;
    s = trim_sign(s, &mut negative);
    let mut used: Option<&str> = None;
    for symbol in [money.symbol, "Rp", "$"] {
        if let Some(rest) = symbol_prefix(s, symbol) {
            s = trim_sign(rest.trim_start(), &mut negative);
            used = Some(symbol);
            break;
        }
    }
    if used.is_none() {
        for symbol in [money.symbol, "Rp", "$"] {
            if let Some(rest) = symbol_suffix(s, symbol) {
                let trimmed = rest.trim_end();
                if !trimmed.is_empty() {
                    s = trimmed;
                    used = Some(symbol);
                    break;
                }
            }
        }
    }
    let used = used?;
    let value = if used.eq_ignore_ascii_case("Rp") {
        parse_local_number(s, Money::IDR.group, Money::IDR.decimal)?
    } else if used.eq_ignore_ascii_case("$") {
        parse_number(s)?
    } else if used.eq_ignore_ascii_case(money.symbol) {
        parse_local_number(s, money.group, money.decimal)?
    } else {
        return None;
    };
    Some(if negative { -value } else { value })
}

/// A plain or comma-grouped decimal. `1,2` and `inf` are not numbers.
fn parse_number(s: &str) -> Option<f64> {
    if !s.starts_with(|c: char| c.is_ascii_digit() || c == '.')
        || !s
            .bytes()
            .all(|b| b.is_ascii_digit() || matches!(b, b'.' | b',' | b'e' | b'E' | b'+' | b'-'))
    {
        return None;
    }
    let n: f64 = if s.contains(',') {
        let whole = s.split('.').next()?;
        let mut groups = whole.split(',');
        let first = groups.next()?;
        if first.is_empty() || first.len() > 3 || groups.any(|g| g.len() != 3) {
            return None;
        }
        s.replace(',', "").parse().ok()?
    } else {
        s.parse().ok()?
    };
    n.is_finite().then_some(n)
}

/// The shortest reading of `n` in at most `digits` significant digits, hiding binary rounding
/// noise such as `0.30000000000000004`.
pub fn general(n: f64, digits: usize) -> String {
    if n == 0.0 {
        return "0".into();
    }
    let exp = n.abs().log10().floor() as i32;
    if !(-7..15).contains(&exp) {
        let s = format!("{n:.*e}", digits.min(6) - 1);
        let (mantissa, exp) = s.split_once('e').unwrap_or((&s, "0"));
        let mantissa = if mantissa.contains('.') {
            mantissa.trim_end_matches('0').trim_end_matches('.')
        } else {
            mantissa
        };
        return format!("{mantissa}E{exp}");
    }
    let places = (digits as i32 - 1 - exp).clamp(0, 15) as usize;
    let s = format!("{n:.places$}");
    let s = if s.contains('.') {
        s.trim_end_matches('0').trim_end_matches('.')
    } else {
        &s
    };
    if s == "-0" { "0".into() } else { s.into() }
}

/// `general` with the decimal mark the system's numeric locale uses.
pub fn general_local(n: f64, digits: usize) -> String {
    NumberStyle::system().localize(&general(n, digits))
}

/// `n` with exactly `places` decimals and thousands separators. Halves round away from zero, as
/// spreadsheets do.
pub fn grouped(n: f64, places: usize) -> String {
    let s = format!("{:.places$}", round_half_up(n, places as i32).abs());
    let (whole, frac) = s.split_once('.').unwrap_or((&s, ""));
    let mut out = String::with_capacity(s.len() + whole.len() / 3 + 1);
    if n < 0.0 && s.bytes().any(|b| matches!(b, b'1'..=b'9')) {
        out.push('-');
    }
    for (i, c) in whole.chars().enumerate() {
        if i > 0 && (whole.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    if !frac.is_empty() {
        out.push('.');
        out.push_str(frac);
    }
    out
}

/// Rounds halves away from zero at `places` decimals, treating `1.005` as the decimal it was
/// typed as rather than the binary fraction just below it.
pub fn round_half_up(n: f64, places: i32) -> f64 {
    let scale = 10f64.powi(places.abs());
    let scaled = if places >= 0 { n * scale } else { n / scale };
    if !scaled.is_finite() || scaled.abs() >= 1e15 {
        return n;
    }
    let nudged = scaled + scaled.signum() * scaled.abs().max(1.0) * 1e-15 * 2.0;
    let r = nudged.round();
    if places >= 0 { r / scale } else { r * scale }
}

/// How high each number is between the lowest, 0, and the highest, 1. Equal numbers are halfway.
pub fn heights(ns: &[f64]) -> Vec<f64> {
    let lo = ns.iter().copied().fold(f64::INFINITY, f64::min);
    let hi = ns.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    // Halved, since the distance between two numbers can be more than a number holds.
    let span = hi / 2.0 - lo / 2.0;
    ns.iter()
        .map(|n| {
            if span > 0.0 {
                (n / 2.0 - lo / 2.0) / span
            } else {
                0.5
            }
        })
        .collect()
}

/// A line of numbers where only text can go, such as a CSV file: `▁▃█`.
fn blocks(ns: &[f64]) -> String {
    const BLOCKS: [char; 8] = ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];
    (heights(ns).into_iter())
        .map(|h| BLOCKS[(h * 7.0).round() as usize])
        .collect()
}

/// The value without its cell format: numbers in plain dot-decimal form, formulas as their
/// calculated result.
pub fn raw(v: &Value) -> String {
    match v {
        Value::Empty => String::new(),
        Value::Num(n) => general(*n, 15),
        Value::Text(s) => s.to_string(),
        Value::Bool(b) => (if *b { "TRUE" } else { "FALSE" }).into(),
        Value::Err(e) => e.text().into(),
        Value::Spark(ns) => blocks(ns),
    }
}

/// The value as its cell shows it.
pub fn display(v: &Value, format: Format, decimals: Option<u8>) -> String {
    display_with_date(v, format, decimals, DateStyle::default())
}

/// The value as its cell shows it, with a date style when the format is a date.
pub fn display_with_date(
    v: &Value,
    format: Format,
    decimals: Option<u8>,
    date_style: DateStyle,
) -> String {
    let n = match v {
        Value::Empty => return String::new(),
        Value::Num(n) => *n,
        Value::Text(s) => return s.to_string(),
        Value::Bool(b) => return if *b { "TRUE" } else { "FALSE" }.into(),
        Value::Err(e) => return e.text().into(),
        Value::Spark(ns) => return blocks(ns),
    };
    let places = |default: usize| decimals.map_or(default, usize::from);
    let style = money::number_style();
    match format {
        Format::Auto | Format::Text => match decimals {
            Some(d) => {
                let s = style.grouped(n, usize::from(d));
                s.replace(style.group, "")
            }
            None => style.localize(&general(n, 10)),
        },
        // Typed `1,234.5` keeps its own decimals until the user picks a number of places.
        Format::Number => match decimals {
            Some(d) => style.grouped(n, usize::from(d)),
            None => {
                let g = general(n, 12);
                if g.contains('E') {
                    style.localize(&g)
                } else {
                    style.grouped(n, g.split_once('.').map_or(0, |(_, f)| f.len().min(6)))
                }
            }
        },
        Format::Currency => Money::system().format(n, places(2)),
        Format::Accounting => Money::system().accounting_text(n, places(2)),
        Format::Percent => {
            let p = n * 100.0;
            match decimals {
                Some(d) => format!("{}%", style.grouped(p, usize::from(d))),
                None => {
                    let r = round_half_up(p, 2);
                    format!("{}%", style.localize(&general(r, 12)))
                }
            }
        }
        Format::Date => {
            date::styled(n, date_style).unwrap_or_else(|| style.localize(&general(n, 10)))
        }
    }
}
