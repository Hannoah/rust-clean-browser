//! UI language (Korean, English, Simplified Chinese, Japanese).
//!
//! Korean source strings are the keys: `tr!("새 탭")` returns the translation for the
//! current language, falling back to the key. Named placeholders are filled in one pass:
//! `tr!("{label} 북마크 {n}개 가져옴", label = label, n = n)`.
//! Translations live in `i18n_table.rs`; a test checks every `tr!` key has a row.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU8, Ordering};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Lang {
    Ko,
    En,
    Zh,
    Ja,
}

impl Lang {
    pub const ALL: [Lang; 4] = [Lang::En, Lang::Zh, Lang::Ja, Lang::Ko];

    /// The language's own name, shown in the language picker.
    pub fn native_name(self) -> &'static str {
        match self {
            Lang::Ko => "한국어",
            Lang::En => "English",
            Lang::Zh => "简体中文",
            Lang::Ja => "日本語",
        }
    }

    /// BCP-47 code (`<html lang>`, translation target).
    pub fn code(self) -> &'static str {
        match self {
            Lang::Ko => "ko",
            Lang::En => "en",
            Lang::Zh => "zh-CN",
            Lang::Ja => "ja",
        }
    }

    pub fn from_code(code: &str) -> Option<Lang> {
        let c = code.trim().to_ascii_lowercase();
        let primary = c.split(['-', '_', '.']).next().unwrap_or("");
        match primary {
            "ko" => Some(Lang::Ko),
            "en" => Some(Lang::En),
            "zh" => Some(Lang::Zh),
            "ja" => Some(Lang::Ja),
            _ => None,
        }
    }
}

// ponytail: Korean by default so tests (which assert Korean text) need no setup; main() sets the real one.
static CURRENT: AtomicU8 = AtomicU8::new(0);

pub fn set(lang: Lang) {
    CURRENT.store(lang as u8, Ordering::Relaxed);
}

pub fn current() -> Lang {
    match CURRENT.load(Ordering::Relaxed) {
        1 => Lang::En,
        2 => Lang::Zh,
        3 => Lang::Ja,
        _ => Lang::Ko,
    }
}

/// The user's choice, or the OS language when unset (unsupported OS languages → English).
pub fn resolve(pref: Option<Lang>) -> Lang {
    pref.or_else(|| system_lang_code().as_deref().and_then(Lang::from_code))
        .unwrap_or(Lang::En)
}

fn table() -> &'static HashMap<&'static str, [&'static str; 3]> {
    static MAP: OnceLock<HashMap<&'static str, [&'static str; 3]>> = OnceLock::new();
    MAP.get_or_init(|| {
        crate::i18n_table::ROWS
            .iter()
            .map(|(ko, en, zh, ja)| (*ko, [*en, *zh, *ja]))
            .collect()
    })
}

/// Translation of Korean source string `ko` into the current language.
pub fn t(ko: &str) -> &str {
    lookup(ko, current())
}

fn lookup(ko: &str, lang: Lang) -> &str {
    let col = match lang {
        Lang::Ko => return ko,
        Lang::En => 0,
        Lang::Zh => 1,
        Lang::Ja => 2,
    };
    table().get(ko).map_or(ko, |row| row[col])
}

/// Translates every `⟦한국어⟧` marker in rendered HTML (static text in big templates).
// ponytail: user text that itself contains ⟦…⟧ loses the brackets; mark templates differently if that ever matters.
pub fn localize(html: &str) -> String {
    let mut out = String::with_capacity(html.len() + html.len() / 8);
    let mut rest = html;
    while let Some(i) = rest.find('⟦') {
        out.push_str(&rest[..i]);
        let after = &rest[i + '⟦'.len_utf8()..];
        let Some(j) = after.find('⟧') else {
            out.push_str(&rest[i..]);
            return out;
        };
        out.push_str(match &after[..j] {
            // Fonts for the UI language first, so Han characters get Chinese/Japanese glyph shapes.
            "@font" => match current() {
                Lang::Zh => r#""Microsoft YaHei UI", "PingFang SC", "Noto Sans CJK SC", "#,
                Lang::Ja => r#""Yu Gothic UI", "Hiragino Sans", "Noto Sans CJK JP", "#,
                Lang::Ko | Lang::En => "",
            },
            key => t(key),
        });
        rest = &after[j + '⟧'.len_utf8()..];
    }
    out.push_str(rest);
    out
}

/// Replaces `{name}` placeholders in one pass (values are never re-scanned).
pub fn fill(template: &str, args: &[(&str, String)]) -> String {
    let mut out = String::with_capacity(template.len() + 16);
    let mut rest = template;
    while let Some(start) = rest.find('{') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        match after.find('}').and_then(|end| {
            let name = &after[..end];
            args.iter().find(|(n, _)| *n == name).map(|(_, v)| (end, v))
        }) {
            Some((end, value)) => {
                out.push_str(value);
                rest = &after[end + 1..];
            }
            None => {
                out.push('{');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

#[macro_export]
macro_rules! tr {
    ($k:literal) => {
        $crate::i18n::t($k)
    };
    ($k:literal, $($n:ident = $v:expr),+ $(,)?) => {
        $crate::i18n::fill($crate::i18n::t($k), &[$((stringify!($n), ($v).to_string())),+])
    };
}

#[cfg(target_os = "windows")]
fn system_lang_code() -> Option<String> {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetUserDefaultUILanguage() -> u16;
    }
    // SAFETY: no arguments, returns a LANGID.
    let primary = unsafe { GetUserDefaultUILanguage() } & 0x3ff;
    Some(
        match primary {
            0x12 => "ko",
            0x04 => "zh",
            0x11 => "ja",
            _ => "en",
        }
        .to_string(),
    )
}

#[cfg(target_os = "macos")]
fn system_lang_code() -> Option<String> {
    // GUI apps get no LANG; the first preferred language is in the global defaults.
    let out = std::process::Command::new("/usr/bin/defaults")
        .args(["read", "-g", "AppleLanguages"])
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    let first = text.split('"').nth(1).or_else(|| {
        text.lines()
            .map(|l| l.trim().trim_end_matches(','))
            .find(|l| l.chars().next().is_some_and(|c| c.is_ascii_alphabetic()))
    })?;
    Some(first.to_string())
}

#[cfg(not(any(target_os = "windows", target_os = "macos")))]
fn system_lang_code() -> Option<String> {
    ["LC_ALL", "LC_MESSAGES", "LANG"]
        .iter()
        .filter_map(|k| std::env::var(k).ok())
        .find(|v| !v.is_empty() && v != "C" && v != "POSIX")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fill_replaces_once_and_keeps_unknown_braces() {
        let s = fill("{a} and {b} {x}", &[("a", "{b}".into()), ("b", "B".into())]);
        assert_eq!(s, "{b} and B {x}");
        assert_eq!(Lang::from_code("zh_CN.UTF-8"), Some(Lang::Zh));
        assert_eq!(Lang::from_code("ja-JP"), Some(Lang::Ja));
        assert_eq!(Lang::from_code("fr"), None);
        assert_eq!(localize("<b>⟦새 탭⟧</b> ⟦unknown⟧ ⟦open"), "<b>새 탭</b> unknown ⟦open");
    }

    /// `cli.rs` restarts a broken worker by matching these fragments inside full error
    /// messages, so every language must keep each fragment inside its full message.
    #[test]
    fn cli_error_fragments_stay_consistent() {
        // Explicit language (no `set`): tests run in parallel and others expect Korean.
        for lang in Lang::ALL {
            for (fragment, full) in [
                ("입력 전송 실패", "Gemini CLI 입력 전송 실패: {e}"),
                ("입력 전송 실패", "Claude CLI 입력 전송 실패: {e}"),
                ("세션이 종료되었습니다", "Gemini CLI 세션이 종료되었습니다."),
                ("세션이 종료되었습니다", "Claude CLI 세션이 종료되었습니다.\n\n{hint}"),
                (
                    "세션이 종료되었습니다",
                    "Claude CLI 세션이 종료되었습니다: {preview}\n\n{hint}",
                ),
                ("응답 작성 중", "응답 작성 중"),
            ] {
                assert!(lookup(full, lang).contains(lookup(fragment, lang)), "{lang:?}: {full}");
            }
        }
    }

    /// Every `tr!("…")` key in the sources has a row in the table (compared as raw source
    /// text, so escapes need no decoding), and no row is duplicated.
    #[test]
    fn every_key_is_translated() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let table_src = std::fs::read_to_string(root.join("i18n_table.rs")).unwrap();
        let mut missing = Vec::new();
        let mut stack = vec![root];
        while let Some(dir) = stack.pop() {
            for entry in std::fs::read_dir(dir).unwrap().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    stack.push(path);
                    continue;
                }
                if path.extension().is_none_or(|e| e != "rs") || path.ends_with("i18n.rs") {
                    continue;
                }
                let src = std::fs::read_to_string(&path).unwrap();
                for marked in src.split('⟦').skip(1) {
                    let key = marked.split('⟧').next().unwrap_or("");
                    if !key.contains('"') && !key.starts_with('@') && !table_src.contains(&format!("(\"{key}\",")) {
                        missing.push(format!("{}: ⟦{key}⟧", path.display()));
                    }
                }
                for (pos, _) in src.match_indices("tr!(\"") {
                    // Ignore longer macro names such as include_str!.
                    if src[..pos].ends_with(|c: char| c.is_alphanumeric() || c == '_') {
                        continue;
                    }
                    let lit = &src[pos + 5..];
                    let mut end = 0;
                    let bytes = lit.as_bytes();
                    while end < bytes.len() && bytes[end] != b'"' {
                        end += if bytes[end] == b'\\' { 2 } else { 1 };
                    }
                    let key = &lit[..end];
                    if !table_src.contains(&format!("(\"{key}\",")) {
                        missing.push(format!("{}: {key}", path.display()));
                    }
                }
            }
        }
        assert!(missing.is_empty(), "untranslated keys:\n{}", missing.join("\n"));
        assert_eq!(
            table().len(),
            crate::i18n_table::ROWS.len(),
            "duplicate keys in i18n_table.rs"
        );
    }
}
