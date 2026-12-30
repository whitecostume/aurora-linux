//! Bounded, zero-unsafe Sogou `.scel` cell dictionary and `.txt` personal
//! dictionary parser & atomic importer for Rime (`aurora_user_imported.dict.yaml`)
//! and Fcitx5 (`customphrase`), plus dictionary package manifest verification.

use std::{
    collections::{BTreeMap, HashSet},
    fs::{self, File, OpenOptions},
    io::{ErrorKind, Read, Write},
    os::{fd::AsRawFd, unix::fs::OpenOptionsExt},
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, bail, ensure};
use aurora_appd::{AppId, AppSpace};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tempfile::NamedTempFile;

/// Maximum `.scel` or `.txt` input dictionary file size (32 MiB).
pub const MAX_IMPORT_BYTES: u64 = 32 * 1024 * 1024;
/// Maximum number of entries imported in a single operation.
pub const MAX_IMPORT_ENTRIES: usize = 500_000;
/// Maximum word length in Unicode scalar values.
pub const MAX_WORD_CHARS: usize = 64;
/// Maximum pinyin code length in ASCII bytes.
pub const MAX_CODE_BYTES: usize = 128;

const RIME_DICT_HEADER: &str = "# Aurora user-imported dictionary (Sogou .scel / .txt)\n\
    ---\n\
    name: aurora_user_imported\n\
    version: \"1\"\n\
    sort: by_weight\n\
    ...\n";

// The accumulated dictionary can exceed the limit for a single imported file.
// Each rendered row has at most 4 bytes per word scalar, ASCII pinyin,
// a 10-digit u32 weight, two tabs and a newline.
const MAX_STORED_DICT_BYTES: u64 = (RIME_DICT_HEADER.len()
    + MAX_IMPORT_ENTRIES * (MAX_WORD_CHARS * 4 + MAX_CODE_BYTES + 10 + 3))
    as u64;

const SCEL_MAGIC_V1: [u8; 8] = [0x40, 0x15, 0x00, 0x00, 0x44, 0x43, 0x53, 0x01];
const SCEL_MAGIC_V2: [u8; 8] = [0x40, 0x15, 0x00, 0x00, 0x45, 0x43, 0x53, 0x01];
const SCEL_PY_OFFSET: usize = 0x1540;
const SCEL_WORD_OFFSET: usize = 0x2628;

/// One normalized dictionary entry `(word, space-separated pinyin, weight)`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DictEntry {
    pub word: String,
    pub pinyin: String,
    pub weight: u32,
}

/// Metadata extracted from a Sogou `.scel` cell dictionary header.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScelMeta {
    pub name: String,
    pub category: String,
    pub description: String,
    pub example: String,
}

/// Result of parsing or importing a dictionary file.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportReport {
    pub format: String,
    pub meta: Option<ScelMeta>,
    pub entries_parsed: usize,
    pub entries_written: usize,
    pub skipped: usize,
    pub rime_dict_path: Option<PathBuf>,
}

/// Manifest describing an independently updatable offline dictionary / LM pack.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DictPackManifest {
    pub id: String,
    pub version: String,
    pub sha256: String,
    pub files: Vec<DictPackFile>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DictPackFile {
    pub name: String,
    pub sha256: String,
    pub bytes: u64,
}

fn decode_utf16le_trimmed(bytes: &[u8]) -> String {
    let mut units = Vec::with_capacity(bytes.len() / 2);
    for chunk in bytes.as_chunks::<2>().0 {
        let u = u16::from_le_bytes([chunk[0], chunk[1]]);
        if u == 0 {
            break;
        }
        units.push(u);
    }
    String::from_utf16_lossy(&units).trim().to_string()
}

fn read_u16_le(bytes: &[u8], pos: &mut usize) -> Result<u16> {
    ensure!(
        pos.checked_add(2).is_some_and(|e| e <= bytes.len()),
        "truncated .scel u16"
    );
    let v = u16::from_le_bytes([bytes[*pos], bytes[*pos + 1]]);
    *pos += 2;
    Ok(v)
}

fn sanitize_word(raw: &str) -> Option<String> {
    let cleaned: String = raw
        .trim()
        .chars()
        .filter(|&c| {
            !c.is_control()
                && !matches!(c, '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}')
                && c != '\t'
        })
        .take(MAX_WORD_CHARS)
        .collect();
    if cleaned.is_empty() || cleaned.starts_with(['#', '"']) {
        return None;
    }
    Some(cleaned)
}

fn sanitize_pinyin(raw: &str) -> Option<String> {
    let mut out = String::new();
    for syllable in raw.split(|c: char| c.is_ascii_whitespace() || c == '\'') {
        let clean: String = syllable
            .chars()
            .filter(|c| c.is_ascii_alphabetic())
            .map(|c| c.to_ascii_lowercase())
            .collect();
        if clean.is_empty() {
            continue;
        }
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(&clean);
        if out.len() > MAX_CODE_BYTES {
            return None;
        }
    }
    (!out.is_empty()).then_some(out)
}

/// Parse a Sogou `.scel` cell dictionary from raw bytes.
pub fn parse_scel(bytes: &[u8]) -> Result<(ScelMeta, Vec<DictEntry>)> {
    ensure!(
        bytes.len() as u64 <= MAX_IMPORT_BYTES,
        ".scel file exceeds 32 MiB safety limit"
    );
    ensure!(
        bytes.len() >= SCEL_WORD_OFFSET + 4,
        "file too small to be a valid Sogou .scel dictionary"
    );
    ensure!(
        bytes.starts_with(&SCEL_MAGIC_V1) || bytes.starts_with(&SCEL_MAGIC_V2),
        "invalid Sogou .scel magic header"
    );

    let meta = ScelMeta {
        name: decode_utf16le_trimmed(&bytes[0x130..0x338]),
        category: decode_utf16le_trimmed(&bytes[0x338..0x540]),
        description: decode_utf16le_trimmed(&bytes[0x540..0xD40]),
        example: decode_utf16le_trimmed(&bytes[0xD40..SCEL_PY_OFFSET]),
    };

    // Parse pinyin table starting at 0x1540 (4-byte header 0x9D 0x01 0x00 0x00).
    let mut py_table: BTreeMap<u16, String> = BTreeMap::new();
    let mut pos = SCEL_PY_OFFSET + 4;
    while pos + 4 <= SCEL_WORD_OFFSET {
        let index = read_u16_le(bytes, &mut pos)?;
        let len = read_u16_le(bytes, &mut pos)? as usize;
        if len == 0 || pos + len > SCEL_WORD_OFFSET {
            break;
        }
        let syllable = decode_utf16le_trimmed(&bytes[pos..pos + len]);
        pos += len;
        if let Some(clean) = sanitize_pinyin(&syllable) {
            py_table.insert(index, clean);
        }
    }
    ensure!(
        !py_table.is_empty(),
        "Sogou .scel dictionary has an empty pinyin table"
    );

    // Parse Chinese word groups starting at 0x2628.
    let mut entries = Vec::new();
    let mut wpos = SCEL_WORD_OFFSET;
    while wpos + 4 <= bytes.len() && entries.len() < MAX_IMPORT_ENTRIES {
        let same_count = read_u16_le(bytes, &mut wpos)? as usize;
        let py_byte_len = read_u16_le(bytes, &mut wpos)? as usize;
        if same_count == 0 || py_byte_len == 0 || !py_byte_len.is_multiple_of(2) {
            break;
        }
        if wpos + py_byte_len > bytes.len() {
            break;
        }
        let mut syllables = Vec::with_capacity(py_byte_len / 2);
        let mut valid_py = true;
        for chunk in bytes[wpos..wpos + py_byte_len].as_chunks::<2>().0 {
            let idx = u16::from_le_bytes([chunk[0], chunk[1]]);
            match py_table.get(&idx) {
                Some(syl) => syllables.push(syl.as_str()),
                None => {
                    valid_py = false;
                    break;
                }
            }
        }
        wpos += py_byte_len;
        let joined_py = if valid_py {
            sanitize_pinyin(&syllables.join(" "))
        } else {
            None
        };

        for _ in 0..same_count {
            if wpos + 2 > bytes.len() {
                break;
            }
            let word_len = read_u16_le(bytes, &mut wpos)? as usize;
            if word_len == 0 || wpos + word_len + 2 > bytes.len() {
                wpos = bytes.len();
                break;
            }
            let word_raw = decode_utf16le_trimmed(&bytes[wpos..wpos + word_len]);
            wpos += word_len;
            let ext_len = read_u16_le(bytes, &mut wpos)? as usize;
            if wpos + ext_len > bytes.len() {
                wpos = bytes.len();
                break;
            }
            let freq = if ext_len >= 2 {
                u16::from_le_bytes([bytes[wpos], bytes[wpos + 1]]) as u32
            } else {
                1
            };
            wpos += ext_len;

            if let (Some(word), Some(pinyin)) = (sanitize_word(&word_raw), &joined_py) {
                entries.push(DictEntry {
                    word,
                    pinyin: pinyin.clone(),
                    weight: freq.max(1),
                });
                if entries.len() >= MAX_IMPORT_ENTRIES {
                    break;
                }
            }
        }
    }

    ensure!(
        !entries.is_empty(),
        "no valid word entries found in .scel dictionary"
    );
    Ok((meta, entries))
}

/// Parse a `.txt` personal dictionary supporting:
/// * Rime / tab-separated: `word\tpinyin[\tweight]`
/// * Fcitx customphrase: `pinyin,rank=word`
/// * Space-separated Sogou text export: `'ni'hao 你好` or `ni hao 你好`
pub fn parse_txt_dict(text: &str) -> Result<(Vec<DictEntry>, usize)> {
    ensure!(
        text.len() as u64 <= MAX_IMPORT_BYTES,
        ".txt dictionary exceeds 32 MiB safety limit"
    );
    let mut entries = Vec::new();
    let mut skipped = 0usize;

    for raw_line in text.lines() {
        if entries.len() >= MAX_IMPORT_ENTRIES {
            break;
        }
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with(['#', ';']) {
            continue;
        }
        // Format 1: Fcitx customphrase (`key,rank=word`)
        if let Some((lhs, rhs)) = line.split_once('=')
            && let Some((code, rank)) = lhs.split_once(',')
            && let Ok(rank_num) = rank.trim().parse::<u32>()
            && rank_num > 0
        {
            if let (Some(word), Some(pinyin)) = (sanitize_word(rhs), sanitize_pinyin(code)) {
                entries.push(DictEntry {
                    word,
                    pinyin,
                    weight: (1000u32).saturating_sub(rank_num.min(999)).max(1),
                });
            } else {
                skipped += 1;
            }
            continue;
        }
        // Format 2: Rime TSV (`word\tpinyin[\tweight]`)
        if line.contains('\t') {
            let mut parts = line.split('\t');
            let word_raw = parts.next().unwrap_or_default();
            let py_raw = parts.next().unwrap_or_default();
            let weight = parts
                .next()
                .and_then(|s| s.trim().parse::<u32>().ok())
                .unwrap_or(1)
                .max(1);
            if let (Some(word), Some(pinyin)) = (sanitize_word(word_raw), sanitize_pinyin(py_raw)) {
                entries.push(DictEntry {
                    word,
                    pinyin,
                    weight,
                });
            } else {
                skipped += 1;
            }
            continue;
        }
        // Format 3: Sogou text export (`'ni'hao 你好` or `nihao 你好`)
        let tokens: Vec<&str> = line.split_whitespace().collect();
        if tokens.len() >= 2 {
            let word_raw = tokens[tokens.len() - 1];
            let py_raw = tokens[..tokens.len() - 1].join(" ");
            if let (Some(word), Some(pinyin)) = (sanitize_word(word_raw), sanitize_pinyin(&py_raw))
            {
                entries.push(DictEntry {
                    word,
                    pinyin,
                    weight: 1,
                });
            } else {
                skipped += 1;
            }
            continue;
        }
        skipped += 1;
    }

    ensure!(
        !entries.is_empty(),
        "no valid dictionary entries found in text file"
    );
    Ok((entries, skipped))
}

/// Read a bounded regular file without following symlinks.
fn read_bounded_file(path: &Path) -> Result<Vec<u8>> {
    ensure!(path.is_absolute(), "expected absolute path");
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .with_context(|| format!("opening {}", path.display()))?;
    ensure!(file.metadata()?.is_file(), "expected a regular file");
    let mut buf = Vec::new();
    file.take(MAX_IMPORT_BYTES + 1).read_to_end(&mut buf)?;
    ensure!(
        buf.len() as u64 <= MAX_IMPORT_BYTES,
        "dictionary file exceeds 32 MiB limit"
    );
    Ok(buf)
}

fn open_dir_nofollow(path: &Path) -> Result<File> {
    match fs::create_dir(path) {
        Err(e) if e.kind() != ErrorKind::AlreadyExists => return Err(e.into()),
        _ => {}
    }
    Ok(OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(path)?)
}

fn fd_path(dir: &File) -> PathBuf {
    PathBuf::from(format!("/proc/self/fd/{}", dir.as_raw_fd()))
}

/// Render a Rime `aurora_user_imported.dict.yaml` document from deduplicated entries.
pub fn render_rime_dict_yaml(entries: &[DictEntry]) -> String {
    let mut out = String::from(RIME_DICT_HEADER);
    for entry in entries {
        out.push_str(&entry.word);
        out.push('\t');
        out.push_str(&entry.pinyin);
        out.push('\t');
        out.push_str(&entry.weight.to_string());
        out.push('\n');
    }
    out
}

/// Read the managed format without the external importer's size limit or
/// permissive skipping/normalization: any bad stored row must prevent a rewrite.
fn parse_existing_rime_dict(text: &str) -> Result<Vec<DictEntry>> {
    ensure!(
        text.len() as u64 <= MAX_STORED_DICT_BYTES,
        "stored Rime dictionary exceeds safety limit"
    );
    let body = text
        .strip_prefix(RIME_DICT_HEADER)
        .context("invalid imported Rime dictionary header")?;
    let mut entries = Vec::new();
    for (index, line) in body.lines().enumerate() {
        ensure!(
            entries.len() < MAX_IMPORT_ENTRIES,
            "stored Rime dictionary has too many entries"
        );
        let mut fields = line.split('\t');
        let word = fields.next().unwrap_or_default();
        let pinyin = fields.next().unwrap_or_default();
        let weight = fields.next().and_then(|value| value.parse::<u32>().ok());
        ensure!(
            !word.is_empty()
                && word.chars().count() <= MAX_WORD_CHARS
                && !word.starts_with(['#', '"'])
                && !word.chars().any(|c| {
                    c.is_control() || matches!(c, '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}')
                })
                && pinyin.len() <= MAX_CODE_BYTES
                && sanitize_pinyin(pinyin).as_deref() == Some(pinyin)
                && weight.is_some_and(|value| value > 0)
                && fields.next().is_none(),
            "invalid stored Rime dictionary row {}",
            index + 1
        );
        entries.push(DictEntry {
            word: word.to_owned(),
            pinyin: pinyin.to_owned(),
            weight: weight.context("missing stored Rime dictionary weight")?,
        });
    }
    Ok(entries)
}

fn read_existing_rime_dict(target: &Path) -> Result<Vec<DictEntry>> {
    let file = match OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(target)
    {
        Ok(file) => file,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e.into()),
    };
    let metadata = file.metadata()?;
    ensure!(
        metadata.is_file(),
        "expected a regular stored Rime dictionary"
    );
    ensure!(
        metadata.len() <= MAX_STORED_DICT_BYTES,
        "stored Rime dictionary exceeds safety limit"
    );
    let mut text = String::new();
    file.take(MAX_STORED_DICT_BYTES + 1)
        .read_to_string(&mut text)?;
    parse_existing_rime_dict(&text)
}

/// Import a Sogou `.scel` or `.txt` dictionary file into the user's Rime
/// directory inside the Fcitx5 IME app space (`aurora_user_imported.dict.yaml`),
/// merging and deduplicating with existing user-imported entries.
pub fn import_dictionary_file(path: &Path) -> Result<ImportReport> {
    let bytes = read_bounded_file(path)?;
    let is_scel = path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("scel"))
        || bytes.starts_with(&SCEL_MAGIC_V1)
        || bytes.starts_with(&SCEL_MAGIC_V2);

    let (format, meta, parsed, skipped) = if is_scel {
        let (meta, entries) = parse_scel(&bytes)?;
        ("scel".to_string(), Some(meta), entries, 0)
    } else {
        let text =
            std::str::from_utf8(&bytes).context("dictionary text file must be valid UTF-8")?;
        let (entries, skipped) = parse_txt_dict(text)?;
        ("txt".to_string(), None, entries, skipped)
    };

    let entries_parsed = parsed.len();
    let space = AppSpace::for_current_user(&AppId::parse("org.freedesktop.fcitx5")?)?;
    space.ensure()?;
    let data = space.data();
    let root = open_dir_nofollow(&data)?;
    let fc = open_dir_nofollow(&fd_path(&root).join("fcitx5"))?;
    let rime_dir = open_dir_nofollow(&fd_path(&fc).join("rime"))?;
    rime_dir.lock()?;

    let entries_written = merge_rime_dict(&fd_path(&rime_dir), parsed)?;

    Ok(ImportReport {
        format,
        meta,
        entries_parsed,
        entries_written,
        skipped,
        rime_dict_path: Some(data.join("fcitx5/rime/aurora_user_imported.dict.yaml")),
    })
}

// The caller holds the Rime directory lock for the entire read/merge/write.
fn merge_rime_dict(dir: &Path, parsed: Vec<DictEntry>) -> Result<usize> {
    let target = dir.join("aurora_user_imported.dict.yaml");
    let mut merged = read_existing_rime_dict(&target)
        .context("reading existing Rime dictionary; original file kept")?;

    let mut seen: HashSet<(String, String)> = merged
        .iter()
        .map(|e| (e.word.clone(), e.pinyin.clone()))
        .collect();
    for entry in parsed {
        if seen.insert((entry.word.clone(), entry.pinyin.clone())) {
            ensure!(
                merged.len() < MAX_IMPORT_ENTRIES,
                "merged Rime dictionary exceeds entry limit; original file kept"
            );
            merged.push(entry);
        }
    }

    let rendered = render_rime_dict_yaml(&merged);
    ensure!(
        rendered.len() as u64 <= MAX_STORED_DICT_BYTES,
        "merged Rime dictionary exceeds safety limit; original file kept"
    );
    let mut tmp = NamedTempFile::new_in(dir)?;
    tmp.write_all(rendered.as_bytes())?;
    tmp.as_file().sync_all()?;
    tmp.persist(&target)
        .map_err(|e| anyhow::anyhow!("persisting imported Rime dict: {}", e.error))?;

    Ok(merged.len())
}

/// Verify an independently distributed offline dictionary / language-model
/// package directory against its SHA-256 [`DictPackManifest`] before staging.
pub fn verify_dict_pack(dir: &Path, manifest: &DictPackManifest) -> Result<()> {
    ensure!(!manifest.id.is_empty(), "empty dict pack id");
    ensure!(!manifest.files.is_empty(), "dict pack has no files");
    let root = fs::canonicalize(dir)?;
    for file in &manifest.files {
        ensure!(
            !file.name.is_empty()
                && !file.name.contains('/')
                && !file.name.contains('\\')
                && !file.name.contains(".."),
            "invalid file name in dict pack: {}",
            file.name
        );
        let path = root.join(&file.name);
        let meta = fs::symlink_metadata(&path)?;
        ensure!(
            meta.file_type().is_file(),
            "dict pack entry must be a regular file: {}",
            file.name
        );
        ensure!(
            meta.len() == file.bytes,
            "dict pack size mismatch for {}: expected {}, got {}",
            file.name,
            file.bytes,
            meta.len()
        );
        let mut f = File::open(&path)?;
        let mut hasher = Sha256::new();
        let mut chunk = [0u8; 64 * 1024];
        loop {
            let n = f.read(&mut chunk)?;
            if n == 0 {
                break;
            }
            hasher.update(&chunk[..n]);
        }
        let actual = hex::encode(hasher.finalize());
        if !actual.eq_ignore_ascii_case(&file.sha256) {
            bail!(
                "dict pack SHA-256 mismatch for {}: expected {}, got {}",
                file.name,
                file.sha256,
                actual
            );
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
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
}
