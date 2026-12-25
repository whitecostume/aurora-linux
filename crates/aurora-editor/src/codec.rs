//! Strict file codecs. Never substitute replacement characters or HTML entities.
use super::editor::{Key, t};
use anyhow::{Result, ensure};
use encoding_rs::{GB18030, GBK};
use std::borrow::Cow;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Encoding {
    #[default]
    Utf8,
    Bom,
    Gbk,
    Gb18030,
    Le,
    Be,
}
pub const ENCODINGS: [Encoding; 6] = [
    Encoding::Utf8,
    Encoding::Bom,
    Encoding::Gbk,
    Encoding::Gb18030,
    Encoding::Le,
    Encoding::Be,
];
impl Encoding {
    pub fn label(self) -> &'static str {
        match self {
            Self::Utf8 => "UTF-8",
            Self::Bom => "UTF-8 BOM",
            Self::Gbk => "GBK",
            Self::Gb18030 => "GB18030",
            Self::Le => "UTF-16 LE",
            Self::Be => "UTF-16 BE",
        }
    }
    fn prefix(self) -> &'static [u8] {
        match self {
            Self::Bom => b"\xef\xbb\xbf",
            Self::Le => b"\xff\xfe",
            Self::Be => b"\xfe\xff",
            _ => &[],
        }
    }
    pub fn detect(bytes: &[u8]) -> Self {
        for enc in [Self::Bom, Self::Le, Self::Be] {
            if bytes.starts_with(enc.prefix()) {
                return enc;
            }
        }
        // Without a BOM, only infer UTF-16 for a consistent alternating NUL lane.
        if bytes.len() >= 4 && bytes.len().is_multiple_of(2) {
            let pairs = bytes.as_chunks::<2>().0;
            for (i, enc) in [(0, Self::Be), (1, Self::Le)] {
                if pairs.iter().take(1024).all(|p| p[i] == 0 && p[1 - i] != 0) {
                    return enc;
                }
            }
        }
        if std::str::from_utf8(bytes).is_ok() {
            return Self::Utf8;
        }
        if bytes
            .windows(4)
            .any(|x| x[0] >= 129 && x[1].is_ascii_digit() && x[2] >= 129 && x[3].is_ascii_digit())
        {
            Self::Gb18030
        } else {
            Self::Gbk
        }
    }
    pub fn decode(self, bytes: &[u8]) -> Result<Cow<'_, str>> {
        let data = bytes.strip_prefix(self.prefix()).unwrap_or(bytes);
        let s = match self {
            Self::Utf8 | Self::Bom => Cow::Borrowed(std::str::from_utf8(data)?),
            Self::Le | Self::Be => {
                ensure!(data.len().is_multiple_of(2), "{}", t(Key::InvalidText));
                let words = data.as_chunks::<2>().0.iter().map(|p| {
                    if self == Self::Le {
                        u16::from_le_bytes([p[0], p[1]])
                    } else {
                        u16::from_be_bytes([p[0], p[1]])
                    }
                });
                Cow::Owned(char::decode_utf16(words).collect::<Result<String, _>>()?)
            }
            Self::Gbk | Self::Gb18030 => {
                let enc = if self == Self::Gbk { GBK } else { GB18030 };
                let text = enc
                    .decode_without_bom_handling_and_without_replacement(data)
                    .ok_or_else(|| anyhow::anyhow!(t(Key::InvalidText)))?;
                ensure!(self.encode(&text)? == data, "{}", t(Key::InvalidText));
                text
            }
        };
        ensure!(!s.contains('\0'), "{}", t(Key::InvalidText));
        Ok(s)
    }
    pub fn encode(self, text: &str) -> Result<Vec<u8>> {
        let mut bytes = self.prefix().to_vec();
        match self {
            Self::Utf8 | Self::Bom => bytes.extend_from_slice(text.as_bytes()),
            Self::Le | Self::Be => {
                for u in text.encode_utf16() {
                    bytes.extend(if self == Self::Le {
                        u.to_le_bytes()
                    } else {
                        u.to_be_bytes()
                    })
                }
            }
            Self::Gbk | Self::Gb18030 => {
                let enc = if self == Self::Gbk { GBK } else { GB18030 };
                let (encoded, _, lossy) = enc.encode(text);
                ensure!(
                    !lossy
                        && enc
                            .decode_without_bom_handling_and_without_replacement(&encoded)
                            .as_deref()
                            == Some(text),
                    "{}",
                    t(Key::InvalidText)
                );
                bytes.extend_from_slice(&encoded)
            }
        }
        Ok(bytes)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn round_trip() {
        for enc in ENCODINGS {
            let text = if enc == Encoding::Gbk {
                "中文\r\n"
            } else {
                "中文🙂\r\n"
            };
            let bytes = enc.encode(text).unwrap();
            assert_eq!(Encoding::detect(&bytes), enc);
            assert_eq!(enc.decode(&bytes).unwrap(), text)
        }
    }
    #[test]
    fn rejects_loss() {
        assert!(Encoding::Gbk.encode("🙂").is_err());
        assert!(Encoding::Le.decode(&[0, 216]).is_err());
        assert!(Encoding::Utf8.decode(&[0xff]).is_err())
    }
}
