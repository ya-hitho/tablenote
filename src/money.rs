//! Currency symbols and number layout from the system locale.
//!
//! The locale comes from `LC_ALL`, then `LC_MONETARY`, then `LANG`. Locales without a known
//! currency fall back to Rupiah, the currency this port was made for.

use std::sync::OnceLock;

use crate::engine::value::round_half_up;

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
        *SYSTEM.get_or_init(|| {
            let locale = ["LC_ALL", "LC_MONETARY", "LANG"]
                .into_iter()
                .filter_map(|key| std::env::var_os(key))
                .map(|value| value.to_string_lossy().into_owned())
                .find(|value| !value.is_empty());
            locale.map_or(Self::IDR, |locale| Self::for_locale(&locale))
        })
    }

    /// Formats `n` with this locale's symbol, grouping and decimal mark.
    pub fn format(&self, n: f64, places: usize) -> String {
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
        let body = match (self.suffix, self.space) {
            (false, false) => format!("{}{}", self.symbol, digits),
            (false, true) => format!("{} {}", self.symbol, digits),
            (true, true) => format!("{} {}", digits, self.symbol),
            (true, false) => format!("{}{}", digits, self.symbol),
        };
        if n < 0.0 && s.bytes().any(|b| matches!(b, b'1'..=b'9')) {
            format!("-{body}")
        } else {
            body
        }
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
}
