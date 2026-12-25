//! Viewport lexer. Colour roles correspond to .ev-key, .ev-val, .ev-heading and .ev-note.
use std::path::Path;
pub const LANGUAGES: [&str; 18] = [
    "Text",
    "Markdown",
    "JSON",
    "YAML",
    "TOML",
    "INI",
    "Shell",
    "Rust",
    "Python",
    "JavaScript",
    "TypeScript",
    "HTML",
    "CSS",
    "C",
    "C++",
    "SQL",
    "Diff",
    "Log",
];
pub fn document_language(path: Option<&Path>) -> &'static str {
    match path
        .and_then(Path::extension)
        .and_then(|s| s.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase()
        .as_str()
    {
        "md" | "markdown" => "Markdown",
        "rs" => "Rust",
        "json" => "JSON",
        "yaml" | "yml" => "YAML",
        "toml" => "TOML",
        "ini" | "cfg" => "INI",
        "sh" | "bash" => "Shell",
        "py" => "Python",
        "js" | "jsx" | "mjs" => "JavaScript",
        "ts" | "tsx" => "TypeScript",
        "html" | "htm" => "HTML",
        "css" => "CSS",
        "c" | "h" => "C",
        "cc" | "cpp" | "hpp" => "C++",
        "sql" => "SQL",
        "patch" | "diff" => "Diff",
        "log" => "Log",
        _ => "Text",
    }
}
pub fn mark(lang: &str) -> &'static str {
    match lang {
        "Markdown" => "M↓",
        "Text" => "T",
        "Rust" => "Rs",
        "JSON" => "{}",
        "TOML" => "≡",
        _ => "<>",
    }
}
pub fn comment(lang: &str) -> &'static str {
    match lang {
        "Python" | "Shell" | "TOML" | "YAML" => "# ",
        "INI" => "; ",
        "SQL" => "-- ",
        _ => "// ",
    }
}
pub type Color = [u8; 4];
pub fn roles(dark: bool) -> [Color; 4] {
    let colors = if dark {
        [0xc6a8ffu32, 0xf3bc82, 0x86caff, 0x8ea69d]
    } else {
        [0x7742b2, 0x975319, 0x1764a1, 0x54756a]
    };
    colors.map(|rgb| [(rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8, 255])
}
pub fn tokens<'a>(
    line: &'a str,
    lang: &str,
    t: &aurora_common::theme::Theme,
) -> Vec<(&'a str, Color)> {
    let [key, value, ty, note] = roles(t.dark);
    let plain = t.text;
    let trimmed = line.trim_start();
    if lang == "Text" || t.high_contrast {
        return vec![(line, plain)];
    }
    if lang == "Markdown" && trimmed.starts_with('#') {
        return vec![(line, ty)];
    }
    if lang == "Markdown" && !trimmed.starts_with('>') {
        let mut runs = vec![];
        let mut rest = line;
        if let Some(tail) = rest.strip_prefix("- ") {
            runs.push(("- ", t.accent));
            rest = tail;
        }
        while let Some(i) = rest.find(['*', '\x60']) {
            let marker = if rest[i..].starts_with("**") {
                "**"
            } else if rest.as_bytes()[i] == 96 {
                "\x60"
            } else {
                break;
            };
            let Some(n) = rest[i + marker.len()..].find(marker) else {
                break;
            };
            let end = i + n + marker.len() * 2;
            if i > 0 {
                runs.push((&rest[..i], plain))
            }
            runs.push((&rest[i..end], if marker == "**" { t.accent } else { value }));
            rest = &rest[end..]
        }
        if !rest.is_empty() {
            runs.push((rest, plain))
        }
        return runs;
    }
    if lang == "Diff" {
        return vec![(
            line,
            if line.starts_with('+') {
                t.accent
            } else if line.starts_with('-') {
                t.danger
            } else {
                ty
            },
        )];
    }
    if lang == "Log" {
        return vec![(
            line,
            if line.contains("ERROR") {
                t.danger
            } else if line.contains("WARN") {
                t.warning
            } else {
                note
            },
        )];
    }
    let mut rest = line;
    let mut runs: Vec<(&str, Color)> = vec![];
    let mut start = 0;
    let mut last = plain;
    let marker = if lang == "Markdown" {
        ">"
    } else {
        comment(lang).trim()
    };
    while let Some(ch) = rest.chars().next() {
        let (len, color) =
            if rest.starts_with(marker) || rest.starts_with("/*") || rest.starts_with("<!--") {
                (rest.len(), note)
            } else if matches!(ch, '"' | '\'' | '`') {
                let mut escape = false;
                let mut len = rest.len();
                for (i, c) in rest.char_indices().skip(1) {
                    if !escape && c == ch {
                        len = i + c.len_utf8();
                        break;
                    }
                    escape = c == '\\' && !escape;
                }
                (len, value)
            } else if ch.is_alphanumeric() || ch == '_' {
                let len = rest
                    .find(|c: char| !c.is_alphanumeric() && c != '_')
                    .unwrap_or(rest.len());
                let word = &rest[..len];
                let tail = &rest[len..];
                let color = if ch.is_ascii_digit() {
                    value
                } else if matches!(
                    word.to_ascii_lowercase().as_str(),
                    "pub"
                        | "fn"
                        | "let"
                        | "mut"
                        | "use"
                        | "crate"
                        | "match"
                        | "if"
                        | "else"
                        | "true"
                        | "false"
                        | "mod"
                        | "struct"
                        | "enum"
                        | "impl"
                        | "self"
                        | "return"
                        | "null"
                        | "const"
                        | "while"
                        | "for"
                        | "in"
                        | "import"
                        | "def"
                        | "class"
                        | "function"
                        | "from"
                        | "async"
                        | "await"
                        | "int"
                        | "void"
                        | "static"
                        | "include"
                        | "export"
                        | "select"
                        | "where"
                        | "update"
                        | "as"
                        | "insert"
                        | "into"
                        | "join"
                        | "then"
                        | "fi"
                        | "do"
                        | "done"
                ) {
                    key
                } else if ch.is_uppercase()
                    || tail.starts_with('(')
                    || tail.starts_with(':')
                    || tail.starts_with('=')
                    || lang == "HTML"
                {
                    ty
                } else {
                    plain
                };
                (len, color)
            } else {
                (
                    ch.len_utf8(),
                    if matches!(ch, '*' | '-' | '[' | ']' | '$') {
                        t.accent
                    } else {
                        plain
                    },
                )
            };
        let at = line.len() - rest.len();
        if color != last {
            if at > start {
                runs.push((&line[start..at], last))
            }
            start = at;
            last = color
        }
        rest = &rest[len..]
    }
    if start < line.len() {
        runs.push((&line[start..], last))
    }
    runs
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn language_by_extension() {
        assert_eq!(
            document_language(Some(Path::new("NOTES.MARKDOWN"))),
            "Markdown"
        );
        assert_eq!(document_language(None), "Text");
        assert_eq!(document_language(Some(Path::new("lib.rs"))), "Rust")
    }
}
