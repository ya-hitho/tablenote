//! Locale data for currency, numbers and dates, read from the POSIX category variables.
//!
//! Each category comes from `LC_ALL`, then its own variable (`LC_MONETARY`, `LC_NUMERIC`,
//! `LC_TIME`), then `LANG`. Locales without a known currency fall back to Rupiah.

use std::sync::OnceLock;

use crate::engine::value::round_half_up;

fn env_locale(category: &str) -> Option<String> {
    ["LC_ALL", category, "LANG"]
        .into_iter()
        .filter_map(std::env::var_os)
        .map(|value| value.to_string_lossy().into_owned())
        .find(|value| !value.is_empty())
}

/// The locale tag for one POSIX category, such as `LC_NUMERIC` or `LC_TIME`.
pub fn locale_for(category: &str) -> String {
    env_locale(category).unwrap_or_else(|| "id_ID.UTF-8".into())
}

/// Grouping and decimal marks for ordinary numbers in a locale.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NumberStyle {
    pub group: char,
    pub decimal: char,
}

impl NumberStyle {
    pub const INVARIANT: Self = Self {
        group: ',',
        decimal: '.',
    };

    pub fn for_locale(locale: &str) -> Self {
        let normalized = locale.trim().to_ascii_lowercase();
        let stem = normalized.split(['.', '@']).next().unwrap_or("");
        if matches!(stem, "c" | "posix") {
            return Self::INVARIANT;
        }
        let money = Money::for_locale(locale);
        Self {
            group: money.group,
            decimal: money.decimal,
        }
    }

    /// The running process's numeric locale.
    pub fn system() -> Self {
        static SYSTEM: OnceLock<NumberStyle> = OnceLock::new();
        *SYSTEM.get_or_init(|| Self::for_locale(&locale_for("LC_NUMERIC")))
    }

    /// `n` with `places` decimals, grouped and separated as this locale writes numbers.
    pub fn grouped(&self, n: f64, places: usize) -> String {
        let rounded = round_half_up(n, places as i32);
        let s = format!("{:.*}", places, rounded.abs());
        let (whole, frac) = s.split_once('.').unwrap_or((&s, ""));
        let mut digits = String::with_capacity(s.len() + whole.len() / 3 + 1);
        for (i, c) in whole.chars().enumerate() {
            if i > 0 && (whole.len() - i).is_multiple_of(3) {
                digits.push(self.group);
            }
            digits.push(c);
        }
        if !frac.is_empty() {
            digits.push(self.decimal);
            digits.push_str(frac);
        }
        if rounded < 0.0 && digits.bytes().any(|b| matches!(b, b'1'..=b'9')) {
            format!("-{digits}")
        } else {
            digits
        }
    }

    /// Rewrites the decimal point of a plain number such as `general` makes.
    pub fn localize(&self, plain: &str) -> String {
        if self.decimal == '.' {
            plain.to_string()
        } else {
            plain.replace('.', &self.decimal.to_string())
        }
    }
}

/// The grouping and decimal marks of the system's numeric locale.
pub fn number_style() -> NumberStyle {
    NumberStyle::system()
}

/// How money is written in a locale.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Money {
    pub symbol: &'static str,
    pub group: char,
    pub decimal: char,
    /// The symbol comes after the number.
    pub suffix: bool,
    /// A space separates the symbol from the number.
    pub space: bool,
}

impl Money {
    pub const IDR: Self = Self {
        symbol: "Rp",
        group: '.',
        decimal: ',',
        suffix: false,
        space: false,
    };
    const USD: Self = Self {
        symbol: "$",
        group: ',',
        decimal: '.',
        suffix: false,
        space: false,
    };
    const GBP: Self = Self {
        symbol: "£",
        ..Self::USD
    };
    const EUR: Self = Self {
        symbol: "€",
        group: '.',
        decimal: ',',
        suffix: true,
        space: true,
    };
    const JPY: Self = Self {
        symbol: "¥",
        ..Self::USD
    };
    const CNY: Self = Self {
        symbol: "¥",
        ..Self::USD
    };
    const KRW: Self = Self {
        symbol: "₩",
        ..Self::USD
    };
    const INR: Self = Self {
        symbol: "₹",
        group: ',',
        decimal: '.',
        suffix: false,
        space: false,
    };
    const BRL: Self = Self {
        symbol: "R$",
        group: '.',
        decimal: ',',
        suffix: false,
        space: true,
    };
    const CHF: Self = Self {
        symbol: "CHF",
        group: '.',
        decimal: '.',
        suffix: false,
        space: true,
    };
    const SEK: Self = Self {
        symbol: "kr",
        group: ' ',
        decimal: ',',
        suffix: true,
        space: true,
    };
    const NOK: Self = Self {
        symbol: "kr",
        ..Self::SEK
    };
    const DKK: Self = Self {
        symbol: "kr",
        ..Self::SEK
    };
    const PLN: Self = Self {
        symbol: "zł",
        group: ' ',
        decimal: ',',
        suffix: true,
        space: true,
    };
    const CZK: Self = Self {
        symbol: "Kč",
        group: ' ',
        decimal: ',',
        suffix: true,
        space: true,
    };
    const TRY: Self = Self {
        symbol: "₺",
        group: '.',
        decimal: ',',
        suffix: false,
        space: false,
    };
    const RUB: Self = Self {
        symbol: "₽",
        group: ' ',
        decimal: ',',
        suffix: true,
        space: true,
    };
    const ZAR: Self = Self {
        symbol: "R",
        ..Self::USD
    };
    const NGN: Self = Self {
        symbol: "₦",
        ..Self::USD
    };
    const PHP: Self = Self {
        symbol: "₱",
        ..Self::USD
    };
    const THB: Self = Self {
        symbol: "฿",
        ..Self::USD
    };
    const VND: Self = Self {
        symbol: "₫",
        group: '.',
        decimal: ',',
        suffix: true,
        space: true,
    };
    const MYR: Self = Self {
        symbol: "RM",
        ..Self::USD
    };
    const UAH: Self = Self {
        symbol: "₴",
        group: ' ',
        decimal: ',',
        suffix: true,
        space: true,
    };
    const ILS: Self = Self {
        symbol: "₪",
        ..Self::USD
    };

    /// The currency a POSIX locale name uses, such as `id_ID.UTF-8` or `en_US`.
    pub fn for_locale(locale: &str) -> Self {
        let normalized = locale.trim().to_ascii_lowercase();
        let stem = normalized.split(['.', '@']).next().unwrap_or("");
        let (language, region) = match stem.split_once(['_', '-']) {
            Some((language, region)) => (language, Some(region)),
            None => (stem, None),
        };
        if let Some(region) = region {
            match region {
                "id" => return Self::IDR,
                "us" | "pr" | "ec" | "sv" | "pa" | "bs" | "bz" | "gu" | "vi" => {
                    return Self::USD;
                }
                "gb" | "gg" | "im" | "je" => return Self::GBP,
                "ca" | "au" | "nz" | "sg" | "hk" | "tw" | "mx" | "co" | "cl" | "ar" => {
                    return Self::USD;
                }
                "de" | "fr" | "es" | "it" | "nl" | "be" | "at" | "pt" | "fi" | "ie" | "gr"
                | "sk" | "si" | "lv" | "lt" | "ee" | "lu" | "cy" | "mt" => return Self::EUR,
                "jp" => return Self::JPY,
                "cn" => return Self::CNY,
                "kr" => return Self::KRW,
                "in" => return Self::INR,
                "br" => return Self::BRL,
                "ch" => return Self::CHF,
                "se" => return Self::SEK,
                "no" | "sj" => return Self::NOK,
                "dk" => return Self::DKK,
                "pl" => return Self::PLN,
                "cz" => return Self::CZK,
                "tr" => return Self::TRY,
                "ru" => return Self::RUB,
                "za" => return Self::ZAR,
                "ng" => return Self::NGN,
                "ph" => return Self::PHP,
                "th" => return Self::THB,
                "vn" => return Self::VND,
                "my" => return Self::MYR,
                "ua" => return Self::UAH,
                "il" => return Self::ILS,
                _ => {}
            }
        }
        match language {
            "id" | "in" => Self::IDR,
            "en" => Self::USD,
            "ja" => Self::JPY,
            "zh" => Self::CNY,
            "ko" => Self::KRW,
            "hi" | "mr" | "ta" | "te" | "bn" | "gu" | "kn" | "ml" | "pa" | "ur" => Self::INR,
            "pt" => Self::BRL,
            "de" | "fr" | "es" | "it" | "nl" | "fi" | "el" | "sk" | "sl" | "et" | "lv"
            | "lt" => Self::EUR,
            "sv" => Self::SEK,
            "nb" | "nn" | "no" => Self::NOK,
            "da" => Self::DKK,
            "pl" => Self::PLN,
            "cs" => Self::CZK,
            "tr" => Self::TRY,
            "ru" => Self::RUB,
            "uk" => Self::UAH,
            "th" => Self::THB,
            "vi" => Self::VND,
            "ms" => Self::MYR,
            "tl" | "fil" => Self::PHP,
            "he" => Self::ILS,
            "af" | "zu" | "xh" => Self::ZAR,
            _ => Self::IDR,
        }
    }

    /// The currency for the running process's locale.
    pub fn system() -> Self {
        static SYSTEM: OnceLock<Money> = OnceLock::new();
        *SYSTEM.get_or_init(|| Self::for_locale(&locale_for("LC_MONETARY")))
    }

    /// Formats `n` with this locale's symbol, grouping and decimal mark.
    pub fn format(&self, n: f64, places: usize) -> String {
        let rounded = round_half_up(n, places as i32);
        let digits = self.grouped_abs(rounded, places);
        let body = match (self.suffix, self.space) {
            (false, false) => format!("{}{}", self.symbol, digits),
            (false, true) => format!("{} {}", self.symbol, digits),
            (true, true) => format!("{} {}", digits, self.symbol),
            (true, false) => format!("{}{}", digits, self.symbol),
        };
        if rounded < 0.0 && digits.bytes().any(|b| matches!(b, b'1'..=b'9')) {
            format!("-{body}")
        } else {
            body
        }
    }

    /// The symbol and number separately, for accounting format: the symbol stays at the left
    /// edge of the cell, the number is right-aligned, negatives use parentheses and zero is `-`.
    pub fn accounting_parts(&self, n: f64, places: usize) -> (&'static str, String) {
        let rounded = round_half_up(n, places as i32);
        if rounded == 0.0 {
            return (self.symbol, "-".into());
        }
        let digits = self.grouped_abs(rounded, places);
        let amount = if rounded < 0.0 {
            format!("({digits})")
        } else {
            digits
        };
        (self.symbol, amount)
    }

    /// Accounting format as plain text, for reads, summaries and the formula bar.
    pub fn accounting_text(&self, n: f64, places: usize) -> String {
        let (symbol, amount) = self.accounting_parts(n, places);
        format!("{symbol} {amount}")
    }

    fn grouped_abs(&self, n: f64, places: usize) -> String {
        let rounded = round_half_up(n, places as i32).abs();
        let s = format!("{rounded:.places$}");
        let (whole, frac) = s.split_once('.').unwrap_or((&s, ""));
        let mut digits = String::with_capacity(s.len() + whole.len() / 3 + 1);
        for (i, c) in whole.chars().enumerate() {
            if i > 0 && (whole.len() - i).is_multiple_of(3) {
                digits.push(self.group);
            }
            digits.push(c);
        }
        if !frac.is_empty() {
            digits.push(self.decimal);
            digits.push_str(frac);
        }
        digits
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locales_choose_their_currency() {
        assert_eq!(Money::for_locale("id_ID.UTF-8"), Money::IDR);
        assert_eq!(Money::for_locale("en_US.UTF-8"), Money::USD);
        assert_eq!(Money::for_locale("en_GB"), Money::GBP);
        assert_eq!(Money::for_locale("de_DE.UTF-8"), Money::EUR);
        assert_eq!(Money::for_locale("ja_JP.UTF-8"), Money::JPY);
        assert_eq!(Money::for_locale("C.UTF-8"), Money::IDR);
        assert_eq!(Money::for_locale("id"), Money::IDR);
    }

    #[test]
    fn money_uses_locale_symbols_and_separators() {
        assert_eq!(Money::IDR.format(2400.0, 2), "Rp2.400,00");
        assert_eq!(Money::IDR.format(-5.5, 2), "-Rp5,50");
        assert_eq!(Money::USD.format(1234.5, 2), "$1,234.50");
        assert_eq!(Money::EUR.format(1234.5, 2), "1.234,50 €");
        assert_eq!(Money::GBP.format(-100.0, 2), "-£100.00");
        assert_eq!(Money::IDR.format(-0.001, 2), "Rp0,00");
    }

    #[test]
    fn number_styles_follow_the_locale() {
        assert_eq!(
            NumberStyle::for_locale("id_ID.UTF-8"),
            NumberStyle {
                group: '.',
                decimal: ','
            }
        );
        assert_eq!(NumberStyle::for_locale("en_US.UTF-8"), NumberStyle::INVARIANT);
        assert_eq!(NumberStyle::for_locale("C.UTF-8"), NumberStyle::INVARIANT);
        assert_eq!(
            NumberStyle::for_locale("id_ID").grouped(1234.5, 2),
            "1.234,50"
        );
        assert_eq!(
            NumberStyle::for_locale("en_US").grouped(-1234.5, 1),
            "-1,234.5"
        );
    }

    #[test]
    fn accounting_keeps_the_symbol_left_and_amount_right() {
        assert_eq!(
            Money::IDR.accounting_parts(2400.0, 2),
            ("Rp", "2.400,00".into())
        );
        assert_eq!(
            Money::IDR.accounting_parts(-52.8, 2),
            ("Rp", "(52,80)".into())
        );
        assert_eq!(Money::IDR.accounting_parts(0.0, 2), ("Rp", "-".into()));
        assert_eq!(
            Money::IDR.accounting_parts(-0.001, 2),
            ("Rp", "-".into())
        );
        assert_eq!(
            Money::IDR.accounting_text(1200.5, 2),
            "Rp 1.200,50"
        );
    }
}
