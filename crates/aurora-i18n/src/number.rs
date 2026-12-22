//! Locale-aware decimal number formatting via ICU4X (`icu_decimal`).
//!
//! Only the CLDR decimal symbols for Aurora's nine 1.0 interface languages are
//! baked here (`default-features = false` on `icu_decimal`), avoiding ~270+
//! unused world locales and the full locale-fallback tables in release builds.
//! Unit tests cross-check every language against upstream ICU4X CLDR data.

use std::sync::OnceLock;

use aurora_common::i18n::{Language, language};
use fixed_decimal::{Decimal, FloatPrecision};
use icu_decimal::DecimalFormatter;
use icu_decimal::options::DecimalFormatterOptions;
use icu_decimal::provider::{
    DecimalDigitsV1, DecimalSymbolStrsBuilder, DecimalSymbols, DecimalSymbolsV1, GroupingSizes,
};
use icu_locale_core::Locale;
use icu_provider::prelude::*;
use writeable::Writeable;
use zerovec::VarZeroCow;

const LATIN_DIGITS: [char; 10] = ['0', '1', '2', '3', '4', '5', '6', '7', '8', '9'];

struct BakedNineProvider;

fn symbols_for_locale(tag: &str) -> Option<DecimalSymbols<'static>> {
    // CLDR 48 decimal symbols for Aurora's 9 supported 1.0 languages.
    // Verified byte-for-byte against `icu_decimal` compiled CLDR data in tests.
    let (decimal, group, min_grouping) = match tag {
        "zh-CN" | "zh-Hans" | "zh" | "en" | "ja" => (".", ",", 1u8),
        "de" | "pt-BR" | "pt" => (",", ".", 1u8),
        "es" | "it" => (",", ".", 2u8),
        "fr" => (",", "\u{202f}", 1u8),
        "ru" => (",", "\u{00a0}", 1u8),
        _ => return None,
    };
    let builder = DecimalSymbolStrsBuilder {
        minus_sign_prefix: VarZeroCow::new_borrowed("-"),
        minus_sign_suffix: VarZeroCow::new_borrowed(""),
        plus_sign_prefix: VarZeroCow::new_borrowed("+"),
        plus_sign_suffix: VarZeroCow::new_borrowed(""),
        decimal_separator: VarZeroCow::new_borrowed(decimal),
        grouping_separator: VarZeroCow::new_borrowed(group),
        numsys: VarZeroCow::new_borrowed("latn"),
    };
    Some(DecimalSymbols {
        strings: VarZeroCow::from_encodeable(&builder),
        grouping_sizes: GroupingSizes {
            primary: 3,
            secondary: 3,
            min_grouping,
        },
    })
}

impl DataProvider<DecimalSymbolsV1> for BakedNineProvider {
    fn load(&self, req: DataRequest) -> Result<DataResponse<DecimalSymbolsV1>, DataError> {
        let tag = req.id.locale.to_string();
        let symbols = symbols_for_locale(&tag).ok_or_else(|| {
            DataErrorKind::IdentifierNotFound.with_req(DecimalSymbolsV1::INFO, req)
        })?;
        Ok(DataResponse {
            payload: DataPayload::from_owned(symbols),
            metadata: DataResponseMetadata::default(),
        })
    }
}

impl DataProvider<DecimalDigitsV1> for BakedNineProvider {
    fn load(&self, req: DataRequest) -> Result<DataResponse<DecimalDigitsV1>, DataError> {
        if req.id.marker_attributes.as_str() == "latn" {
            Ok(DataResponse {
                payload: DataPayload::from_owned(LATIN_DIGITS),
                metadata: DataResponseMetadata::default(),
            })
        } else {
            Err(DataErrorKind::IdentifierNotFound.with_req(DecimalDigitsV1::INFO, req))
        }
    }
}

fn formatter_for(lang: Language) -> &'static DecimalFormatter {
    static FORMATTERS: OnceLock<[DecimalFormatter; 9]> = OnceLock::new();
    let table = FORMATTERS.get_or_init(|| {
        Language::ALL.map(|l| {
            let locale: Locale = l
                .code()
                .parse()
                .expect("Language::code() is a valid BCP-47 locale");
            DecimalFormatter::try_new_unstable(
                &BakedNineProvider,
                locale.into(),
                DecimalFormatterOptions::default(),
            )
            .expect("baked 9-language CLDR decimal data must load")
        })
    });
    &table[lang.index()]
}

/// Format an arbitrary ICU4X [`Decimal`] for `lang`.
pub fn format_decimal(lang: Language, decimal: &Decimal) -> String {
    formatter_for(lang)
        .format(decimal)
        .write_to_string()
        .into_owned()
}

/// Format an arbitrary ICU4X [`Decimal`] for the current process language.
pub fn format_decimal_current(decimal: &Decimal) -> String {
    format_decimal(language(), decimal)
}

/// Format a signed integer with locale grouping separators.
pub fn format_int(lang: Language, value: i64) -> String {
    let dec = Decimal::from(value);
    format_decimal(lang, &dec)
}

/// Format a signed integer in the current process language.
pub fn format_int_current(value: i64) -> String {
    format_int(language(), value)
}

/// Format an unsigned 64-bit integer with locale grouping separators.
pub fn format_u64(lang: Language, value: u64) -> String {
    let dec = Decimal::from(value);
    format_decimal(lang, &dec)
}

/// Format an unsigned 64-bit integer in the current process language.
pub fn format_u64_current(value: u64) -> String {
    format_u64(language(), value)
}

/// Format a floating-point value rounded to `fraction_digits` fractional digits.
pub fn format_fixed(lang: Language, value: f64, fraction_digits: u8) -> String {
    if !value.is_finite() {
        return value.to_string();
    }
    let scale = 10_f64.powi(i32::from(fraction_digits));
    let rounded = (value * scale).round() / scale;
    let Ok(mut dec) = Decimal::try_from_f64(rounded, FloatPrecision::RoundTrip) else {
        return value.to_string();
    };
    dec.pad_end(-i16::from(fraction_digits));
    dec.round(-i16::from(fraction_digits));
    format_decimal(lang, &dec)
}

/// Format a fixed-precision float in the current process language.
pub fn format_fixed_current(value: f64, fraction_digits: u8) -> String {
    format_fixed(language(), value, fraction_digits)
}

/// Format a byte count with binary IEC units (`B`, `KiB`, `MiB`, `GiB`, `TiB`)
/// using ICU4X locale decimal/grouping separators.
pub fn format_bytes_binary(lang: Language, bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit + 1 < UNITS.len() {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{} B", format_u64(lang, bytes))
    } else {
        format!("{} {}", format_fixed(lang, value, 1), UNITS[unit])
    }
}

/// Format a byte count with binary IEC units in the current process language.
pub fn format_bytes_binary_current(bytes: u64) -> String {
    format_bytes_binary(language(), bytes)
}

/// Format a byte count with decimal SI units (`B`, `KB`, `MB`, `GB`)
/// using ICU4X locale decimal/grouping separators.
pub fn format_bytes_decimal(lang: Language, bytes: u64) -> String {
    if bytes >= 1_000_000_000 {
        format!(
            "{} GB",
            format_fixed(lang, bytes as f64 / 1_000_000_000.0, 1)
        )
    } else if bytes >= 1_000_000 {
        format!("{} MB", format_fixed(lang, bytes as f64 / 1_000_000.0, 1))
    } else if bytes >= 1_000 {
        format!("{} KB", format_fixed(lang, bytes as f64 / 1_000.0, 1))
    } else {
        format!("{} B", format_u64(lang, bytes))
    }
}

/// Format a byte count with decimal SI units in the current process language.
pub fn format_bytes_decimal_current(bytes: u64) -> String {
    format_bytes_decimal(language(), bytes)
}

/// Format a Store package download size (`MB` / `GB`) using ICU4X.
pub fn format_store_size(lang: Language, bytes: u64) -> String {
    let megabytes = bytes as f64 / (1024.0 * 1024.0);
    if megabytes >= 1024.0 {
        format!("{} GB", format_fixed(lang, megabytes / 1024.0, 1))
    } else if megabytes >= 10.0 {
        format!("{} MB", format_int(lang, megabytes.round() as i64))
    } else {
        format!("{} MB", format_fixed(lang, megabytes, 1))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decimal_separator_matches_design_spec() {
        // German, Russian, Portuguese, French, Italian, Spanish use decimal comma.
        for lang in [
            Language::De,
            Language::Ru,
            Language::PtBr,
            Language::Fr,
            Language::It,
            Language::Es,
        ] {
            assert_eq!(format_fixed(lang, 1.8, 1), "1,8", "{lang:?}");
        }
        // Chinese, English, Japanese use decimal point.
        for lang in [Language::ZhCn, Language::En, Language::Ja] {
            assert_eq!(format_fixed(lang, 1.8, 1), "1.8", "{lang:?}");
        }
    }

    #[test]
    fn file_and_store_sizes_use_locale_decimal_commas() {
        for lang in [Language::De, Language::Ru, Language::PtBr] {
            assert_eq!(format_bytes_binary(lang, 1536), "1,5 KiB", "{lang:?}");
            assert_eq!(
                format_bytes_decimal(lang, 1_800_000_000),
                "1,8 GB",
                "{lang:?}"
            );
            assert_eq!(
                format_store_size(lang, 2 * 1024 * 1024 * 1024),
                "2,0 GB",
                "{lang:?}"
            );
        }
        for lang in [Language::ZhCn, Language::En, Language::Ja] {
            assert_eq!(format_bytes_binary(lang, 1536), "1.5 KiB", "{lang:?}");
            assert_eq!(
                format_bytes_decimal(lang, 1_800_000_000),
                "1.8 GB",
                "{lang:?}"
            );
            assert_eq!(
                format_store_size(lang, 2 * 1024 * 1024 * 1024),
                "2.0 GB",
                "{lang:?}"
            );
        }
    }

    #[test]
    fn baked_nine_languages_match_upstream_icu4x_cldr_byte_for_byte() {
        let samples = [
            0.0,
            -1.0,
            1.8,
            999.0,
            1000.0,
            9999.5,
            10_000.0,
            1_234_567.89,
        ];
        for lang in Language::ALL {
            let locale: Locale = lang.code().parse().unwrap();
            let upstream = DecimalFormatter::try_new(locale.into(), Default::default()).unwrap();

            for &n in &[0i64, -42, 999, 1000, 10_000, 1_234_567] {
                let dec = Decimal::from(n);
                let expected = upstream.format(&dec).write_to_string().into_owned();
                let actual = format_int(lang, n);
                assert_eq!(actual, expected, "int {n} for {lang:?}");
            }

            for &f in &samples {
                let mut dec = Decimal::try_from_f64(f, FloatPrecision::RoundTrip).unwrap();
                dec.pad_end(-2);
                dec.round(-2);
                let expected = upstream.format(&dec).write_to_string().into_owned();
                let actual = format_decimal(lang, &dec);
                assert_eq!(actual, expected, "float {f} for {lang:?}");
            }
        }
    }
}
