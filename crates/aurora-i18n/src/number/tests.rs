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
