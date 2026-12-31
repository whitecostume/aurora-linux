use super::*;

#[test]
fn merges_large_imports_without_losing_previous_entries() {
    use std::fmt::Write as _;

    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join("aurora_user_imported.dict.yaml");
    let prefix = "\u{754c}".repeat(58);
    for batch in 0..2 {
        let mut input = String::new();
        for index in batch * 100_000..(batch + 1) * 100_000 {
            writeln!(input, "{prefix}{index:06}\tni\t1").unwrap();
        }
        assert!((input.len() as u64) < MAX_IMPORT_BYTES);
        let (entries, skipped) = parse_txt_dict(&input).unwrap();
        assert_eq!(skipped, 0);
        assert_eq!(entries.len(), 100_000);
        assert_eq!(
            merge_rime_dict(dir.path(), entries).unwrap(),
            (batch + 1) * 100_000
        );
    }
    assert!(fs::metadata(&target).unwrap().len() > MAX_IMPORT_BYTES);

    // Re-import one duplicate alongside a new word after the persisted
    // file has crossed the external input limit.
    let input = format!("{prefix}000000\tni\t9\nnew\txin\t3\n");
    let (entries, _) = parse_txt_dict(&input).unwrap();
    assert_eq!(merge_rime_dict(dir.path(), entries).unwrap(), 200_001);
    let stored = read_existing_rime_dict(&target).unwrap();
    assert_eq!(stored.len(), 200_001);
    for (index, entry) in stored[..200_000].iter().enumerate() {
        assert_eq!(entry.word, format!("{prefix}{index:06}"));
        assert_eq!(entry.pinyin, "ni");
        assert_eq!(entry.weight, 1);
    }
    assert_eq!(stored.last().unwrap().word, "new");
    assert_eq!(stored.last().unwrap().weight, 3);
}

#[test]
fn rejects_bad_stored_dictionary_without_replacing_it() {
    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join("aurora_user_imported.dict.yaml");
    let (incoming, _) = parse_txt_dict("new\txin\t3\n").unwrap();
    let partially_invalid = format!("{RIME_DICT_HEADER}old\tjiu\t2\nbad row\n");
    for original in [
        b"".as_slice(),
        b"unexpected header\nold\tjiu\t2\n",
        b"\xff",
        partially_invalid.as_bytes(),
    ] {
        fs::write(&target, original).unwrap();
        assert!(merge_rime_dict(dir.path(), incoming.clone()).is_err());
        assert_eq!(fs::read(&target).unwrap(), original);
    }

    // A legitimately empty, generated dictionary is distinct from a
    // malformed or truncated file.
    fs::write(&target, render_rime_dict_yaml(&[])).unwrap();
    assert_eq!(merge_rime_dict(dir.path(), incoming).unwrap(), 1);
}

#[test]
fn rejects_oversized_stored_file_before_reading() {
    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join("aurora_user_imported.dict.yaml");
    let file = File::create(&target).unwrap();
    file.set_len(MAX_STORED_DICT_BYTES + 1).unwrap();
    let (incoming, _) = parse_txt_dict("new\txin\t3\n").unwrap();
    let error = merge_rime_dict(dir.path(), incoming).unwrap_err();
    assert!(format!("{error:#}").contains("exceeds safety limit"));
    assert_eq!(
        fs::metadata(&target).unwrap().len(),
        MAX_STORED_DICT_BYTES + 1
    );
}

#[test]
fn full_dictionary_rejects_new_unique_rows_but_accepts_duplicates() {
    use std::fmt::Write as _;

    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join("aurora_user_imported.dict.yaml");
    let mut original = RIME_DICT_HEADER.to_owned();
    for index in 0..MAX_IMPORT_ENTRIES {
        writeln!(original, "word{index}\tni\t1").unwrap();
    }
    fs::write(&target, &original).unwrap();
    let (incoming, _) = parse_txt_dict("word0\tni\t9\nnew\txin\t3\n").unwrap();
    assert!(merge_rime_dict(dir.path(), incoming).is_err());
    assert_eq!(fs::read_to_string(&target).unwrap(), original);

    let (duplicate, _) = parse_txt_dict("word0\tni\t9\n").unwrap();
    assert_eq!(
        merge_rime_dict(dir.path(), duplicate).unwrap(),
        MAX_IMPORT_ENTRIES
    );
    assert_eq!(fs::read_to_string(&target).unwrap(), original);
}

#[test]
fn stored_rows_round_trip_without_import_normalization() {
    let entries = vec![DictEntry {
        // A SCEL word can begin with a semicolon. It is not a comment
        // in the managed TSV format and must survive subsequent merges.
        word: ";word".into(),
        pinyin: "ni hao".into(),
        weight: u32::MAX,
    }];
    assert_eq!(
        parse_existing_rime_dict(&render_rime_dict_yaml(&entries)).unwrap(),
        entries
    );
}

/// Synthesize a minimal spec-compliant Sogou `.scel` binary fixture.
fn build_test_scel(name: &str, words: &[(&[&str], &str, u16)]) -> Vec<u8> {
    let mut buf = vec![0u8; SCEL_WORD_OFFSET];
    buf[0..8].copy_from_slice(&SCEL_MAGIC_V1);

    let write_u16_str = |dst: &mut [u8], s: &str| {
        let mut off = 0;
        for u in s.encode_utf16() {
            if off + 2 > dst.len() {
                break;
            }
            dst[off..off + 2].copy_from_slice(&u.to_le_bytes());
            off += 2;
        }
    };
    write_u16_str(&mut buf[0x130..0x338], name);
    write_u16_str(&mut buf[0x338..0x540], "Tech");

    // Build unique pinyin table at 0x1540.
    buf[SCEL_PY_OFFSET..SCEL_PY_OFFSET + 4].copy_from_slice(&[0x9D, 0x01, 0x00, 0x00]);
    let mut py_index: BTreeMap<String, u16> = BTreeMap::new();
    let mut pos = SCEL_PY_OFFSET + 4;
    for (syllables, _, _) in words {
        for &syl in *syllables {
            if !py_index.contains_key(syl) {
                let idx = py_index.len() as u16;
                py_index.insert(syl.to_string(), idx);
                let u16s: Vec<u8> = syl.encode_utf16().flat_map(u16::to_le_bytes).collect();
                buf[pos..pos + 2].copy_from_slice(&idx.to_le_bytes());
                pos += 2;
                buf[pos..pos + 2].copy_from_slice(&(u16s.len() as u16).to_le_bytes());
                pos += 2;
                buf[pos..pos + u16s.len()].copy_from_slice(&u16s);
                pos += u16s.len();
            }
        }
    }

    // Append word entries at 0x2628.
    for (syllables, word, freq) in words {
        buf.extend_from_slice(&1u16.to_le_bytes()); // same_count = 1
        buf.extend_from_slice(&((syllables.len() * 2) as u16).to_le_bytes());
        for &syl in *syllables {
            let idx = py_index[syl];
            buf.extend_from_slice(&idx.to_le_bytes());
        }
        let word_bytes: Vec<u8> = word.encode_utf16().flat_map(u16::to_le_bytes).collect();
        buf.extend_from_slice(&(word_bytes.len() as u16).to_le_bytes());
        buf.extend_from_slice(&word_bytes);
        buf.extend_from_slice(&10u16.to_le_bytes()); // ext_len = 10
        buf.extend_from_slice(&freq.to_le_bytes());
        buf.extend_from_slice(&[0u8; 8]);
    }
    buf
}

#[test]
fn parses_valid_sogou_scel_and_rejects_corrupt_headers() {
    let scel = build_test_scel(
        "Aurora Test Pack",
        &[
            (&["ji", "guang"], "极光", 420),
            (&["wu", "song", "pin", "yin"], "雾凇拼音", 999),
        ],
    );
    let (meta, entries) = parse_scel(&scel).expect("valid scel");
    assert_eq!(meta.name, "Aurora Test Pack");
    assert_eq!(meta.category, "Tech");
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0].word, "极光");
    assert_eq!(entries[0].pinyin, "ji guang");
    assert_eq!(entries[0].weight, 420);
    assert_eq!(entries[1].word, "雾凇拼音");
    assert_eq!(entries[1].pinyin, "wu song pin yin");

    // Reject corrupt header & truncated input cleanly without panicking.
    assert!(parse_scel(b"not a scel file").is_err());
    let mut bad = scel;
    bad[0] = 0xFF;
    assert!(parse_scel(&bad).is_err());
}

#[test]
fn parses_all_txt_formats_and_verifies_dict_pack_hashes() {
    let txt = "\
            # comment\n\
            极光桌面\tji guang zhuo mian\t500\n\
            jiguang,1=极光\n\
            'wu'song 雾凇\n\
            invalid_single_token\n";
    let (entries, skipped) = parse_txt_dict(txt).expect("valid txt");
    assert_eq!(entries.len(), 3);
    assert_eq!(skipped, 1);
    assert_eq!(entries[0].word, "极光桌面");
    assert_eq!(entries[1].word, "极光");
    assert_eq!(entries[2].word, "雾凇");

    let dir = tempfile::tempdir().unwrap();
    let data = b"name: test\n...\n";
    fs::write(dir.path().join("test.dict.yaml"), data).unwrap();
    let digest = hex::encode(Sha256::digest(data));
    let manifest = DictPackManifest {
        id: "rime-ice-test".into(),
        version: "2026.12".into(),
        sha256: digest.clone(),
        files: vec![DictPackFile {
            name: "test.dict.yaml".into(),
            sha256: digest,
            bytes: data.len() as u64,
        }],
    };
    verify_dict_pack(dir.path(), &manifest).expect("valid pack");
    fs::write(dir.path().join("test.dict.yaml"), b"tampered").unwrap();
    assert!(verify_dict_pack(dir.path(), &manifest).is_err());
}
