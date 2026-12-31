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
mod tests;
