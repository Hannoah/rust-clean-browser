//! Page translation. Groups inline tags inside each prose block so sentences stay whole when
//! sent to Google's public `translate_a/t` endpoint (`format=html` + explicit `sl`), then restores
//! the original tags (Clean mode) or live DOM nodes & event listeners (JS mode).
//! Respects `translate="no"`, `.notranslate`, and `contenteditable`. Direction is automatic:
//! pages go into the UI language; pages already in it go to English.

use crate::i18n::Lang;
use serde_json::Value;
use std::collections::HashMap;
use std::ops::Range;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

/// Elements whose text is code/data, never prose (or hidden templates).
const SKIP: [&str; 11] = [
    "script", "style", "pre", "code", "textarea", "svg", "noscript", "template", "kbd", "samp", "var",
];
/// Inline tags kept inside a translated block so word order and particles stay natural.
const INLINE: [&str; 19] = [
    "a", "b", "strong", "em", "i", "u", "s", "del", "ins", "mark", "small", "sub", "sup", "span", "abbr", "cite", "q",
    "time", "label",
];
/// Void / self-contained inline elements preserved verbatim as atomic placeholders inside a block.
const ATOMIC_INLINE: [&str; 5] = ["code", "kbd", "samp", "var", "br"];

const CHUNK_CHARS: usize = 4500;
// ~144k unique chars per page; longer pages stay partly original.
const MAX_CHUNKS: usize = 32;
const MAX_RESP_BYTES: usize = 2 * 1024 * 1024;
const MAX_CACHE_ENTRIES: usize = 3000;

fn should_skip_text(t: &str) -> bool {
    let trimmed = t.trim();
    if trimmed.is_empty() || trimmed.contains(char::is_whitespace) {
        return false;
    }
    let lower = trimmed.to_ascii_lowercase();
    lower.starts_with("http://") || lower.starts_with("https://") || lower.starts_with("www.") || trimmed.contains('@')
}

type CacheKey = (bool, &'static str, &'static str, bool, String);

const HAIKU_CHUNK_CHARS: usize = 3000;
const HAIKU_MAX_ITEMS: usize = 40;
const HAIKU_MAX_CHUNKS: usize = 24;

fn haiku_model_override() -> &'static Mutex<Option<String>> {
    static OVERRIDE: OnceLock<Mutex<Option<String>>> = OnceLock::new();
    OVERRIDE.get_or_init(|| Mutex::new(None))
}

fn cache() -> &'static Mutex<HashMap<CacheKey, String>> {
    static CACHE: OnceLock<Mutex<HashMap<CacheKey, String>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

pub struct Seg {
    #[cfg_attr(not(test), allow(dead_code))]
    pub range: Range<usize>,
    pub text: String,
}

/// One translatable HTML block with inline tags replaced by `<span data-t="K">`.
pub struct HtmlBlock {
    pub range: Range<usize>,
    pub payload: String,
    /// `(original open tag, original close tag)` indexed by `data-t="K"`.
    pub tags: Vec<(String, String)>,
    /// Verbatim non-translatable inline HTML indexed by `data-t="K"` (`translate="no"`).
    pub atomic: Vec<String>,
}

fn tag_name(lower_tag: &str) -> &str {
    let s = lower_tag.trim_start_matches('<').trim_start_matches('/');
    let end = s
        .find(|c: char| !c.is_ascii_alphanumeric() && c != '-')
        .unwrap_or(s.len());
    &s[..end]
}

fn is_self_closing(html: &str, lt: usize, gt: usize) -> bool {
    let b = html.as_bytes();
    let mut end = gt;
    while end > lt + 1 && b[end - 1].is_ascii_whitespace() {
        end -= 1;
    }
    end > lt + 1
        && b[end - 1] == b'/'
        && (end - 1 == lt + 1 || b[end - 2].is_ascii_whitespace() || matches!(b[end - 2], b'"' | b'\''))
}

fn attr_value<'a>(tag_body: &'a str, target: &str) -> Option<&'a str> {
    let mut rest = tag_body;
    loop {
        rest = rest.trim_start_matches(|c: char| c.is_ascii_whitespace() || c == '/');
        let name_len = rest
            .find(|c: char| c.is_ascii_whitespace() || c == '=' || c == '/')
            .unwrap_or(rest.len());
        if name_len == 0 {
            return None;
        }
        let name = &rest[..name_len];
        rest = rest[name_len..].trim_start();
        let val = if let Some(after) = rest.strip_prefix('=') {
            let after = after.trim_start();
            match after.chars().next() {
                Some(q @ ('"' | '\'')) => {
                    let body = &after[1..];
                    let close = body.find(q).unwrap_or(body.len());
                    rest = body.get(close + 1..).unwrap_or("");
                    &body[..close]
                }
                _ => {
                    let end = after.find(|c: char| c.is_ascii_whitespace()).unwrap_or(after.len());
                    rest = &after[end..];
                    &after[..end]
                }
            }
        } else {
            ""
        };
        if name.eq_ignore_ascii_case(target) {
            return Some(val);
        }
    }
}

/// True when an opening tag disables translation (`translate="no"`, `.notranslate`, `contenteditable`).
fn has_notranslate(tag_body: &str) -> bool {
    if attr_value(tag_body, "translate").is_some_and(|v| v.eq_ignore_ascii_case("no")) {
        return true;
    }
    if attr_value(tag_body, "class").is_some_and(|c| {
        c.split_ascii_whitespace()
            .any(|w| w.eq_ignore_ascii_case("notranslate"))
    }) {
        return true;
    }
    if let Some(ce) = attr_value(tag_body, "contenteditable")
        && (ce.is_empty() || ce.eq_ignore_ascii_case("true") || ce.eq_ignore_ascii_case("plaintext-only"))
    {
        return true;
    }
    false
}

fn find_matching_close(lower: &str, name: &str, start: usize) -> Option<(usize, usize)> {
    let b = lower.as_bytes();
    let open_pat = format!("<{name}");
    let close_pat = format!("</{name}");
    let mut depth = 1usize;
    let mut i = start;
    while i < lower.len() {
        let Some(lt) = lower[i..].find('<').map(|p| p + i) else {
            return None;
        };
        if lower[lt..].starts_with("<!--") {
            i = crate::cleaner::comment_end(lower, lt);
            continue;
        }
        let Some(gt) = crate::cleaner::tag_end(b, lt + 1) else {
            return None;
        };
        if lower[lt..].starts_with(&close_pat)
            && b.get(lt + close_pat.len())
                .is_some_and(|c| c.is_ascii_whitespace() || *c == b'>' || *c == b'/')
        {
            depth -= 1;
            if depth == 0 {
                return Some((lt, gt + 1));
            }
        } else if lower[lt..].starts_with(&open_pat)
            && b.get(lt + open_pat.len())
                .is_some_and(|c| c.is_ascii_whitespace() || *c == b'>' || *c == b'/')
            && !is_self_closing(lower, lt, gt)
        {
            depth += 1;
        }
        i = gt + 1;
    }
    None
}

fn escape_text(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

/// Translatable text runs (trimmed byte range in `html` + whitespace-collapsed, entity-decoded text).
/// Skips `SKIP` tags as well as `translate="no"`, `.notranslate`, and `contenteditable` subtrees.
pub fn segments(html: &str) -> Vec<Seg> {
    let lower = html.to_ascii_lowercase();
    let b = html.as_bytes();
    let mut out = Vec::new();
    let mut push = |a: usize, z: usize| {
        let raw = &html[a..z];
        let t = raw.trim();
        if t.chars().any(char::is_alphabetic) {
            let start = a + raw.len() - raw.trim_start().len();
            let text = crate::cleaner::decode_basic_entities(t)
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ");
            out.push(Seg {
                range: start..start + t.len(),
                text,
            });
        }
    };
    let mut i = 0;
    while i < html.len() {
        let Some(lt) = lower[i..].find('<').map(|p| p + i) else {
            push(i, html.len());
            break;
        };
        if lower[lt..].starts_with("<!--") {
            push(i, lt);
            i = crate::cleaner::comment_end(&lower, lt);
            continue;
        }
        if !b
            .get(lt + 1)
            .is_some_and(|c| c.is_ascii_alphabetic() || matches!(c, b'/' | b'!' | b'?'))
        {
            let mut scan = lt + 1;
            let next_real = loop {
                let Some(next) = lower[scan..].find('<').map(|p| scan + p) else {
                    break html.len();
                };
                if lower[next..].starts_with("<!--")
                    || b.get(next + 1)
                        .is_some_and(|c| c.is_ascii_alphabetic() || matches!(c, b'/' | b'!' | b'?'))
                {
                    break next;
                }
                scan = next + 1;
            };
            push(i, next_real);
            i = next_real;
            continue;
        }
        push(i, lt);
        let Some(gt) = crate::cleaner::tag_end(b, lt + 1) else {
            break;
        };
        let is_close = b.get(lt + 1) == Some(&b'/');
        let is_decl = matches!(b.get(lt + 1), Some(b'!' | b'?'));
        let name = tag_name(&lower[lt..gt]);
        let self_close = is_self_closing(html, lt, gt);
        let body = if !is_close && !is_decl {
            let after_name = (lt + 1 + name.len()).min(gt);
            &html[after_name..gt]
        } else {
            ""
        };
        i = gt + 1;
        if !is_close && !is_decl && !self_close && (SKIP.contains(&name) || has_notranslate(body)) {
            if let Some((_, close_end)) = find_matching_close(&lower, name, i) {
                i = close_end;
            } else {
                i = html.len();
            }
        }
    }
    out
}

/// Groups consecutive prose text and inline tags (`a`, `b`, `strong`, `em`, `span`, etc.) into
/// whole-sentence [`HtmlBlock`]s for `format=html` translation. Atomic inline tags (`code`, `kbd`,
/// `samp`, `var`, `br`, `translate="no"`, `.notranslate`) stay verbatim inside the sentence.
pub fn html_blocks(html: &str) -> Vec<HtmlBlock> {
    let lower = html.to_ascii_lowercase();
    let b = html.as_bytes();
    let mut blocks: Vec<HtmlBlock> = Vec::new();
    let mut i = 0usize;

    // Active block accumulator
    let mut blk_start: Option<usize> = None;
    let mut blk_end: usize = 0;
    let mut payload = String::new();
    let mut plain_text = String::new();
    let mut tags: Vec<(String, String)> = Vec::new();
    let mut atomic: Vec<String> = Vec::new();
    // Stack of open translatable inline tags: `(tag_name, tag_idx)`
    let mut open_inline: Vec<(String, usize)> = Vec::new();

    let flush = |blocks: &mut Vec<HtmlBlock>,
                 blk_start: &mut Option<usize>,
                 blk_end: usize,
                 payload: &mut String,
                 plain_text: &mut String,
                 tags: &mut Vec<(String, String)>,
                 atomic: &mut Vec<String>,
                 open_inline: &mut Vec<(String, usize)>| {
        // Close any unclosed inline tags at block boundary so payload is balanced.
        while let Some((_, idx)) = open_inline.pop() {
            payload.push_str("</span>");
            let _ = idx;
        }
        if let Some(start) = blk_start.take() {
            let trimmed_plain = plain_text.trim();
            if trimmed_plain.chars().any(char::is_alphabetic) && !should_skip_text(trimmed_plain) {
                blocks.push(HtmlBlock {
                    range: start..blk_end,
                    payload: std::mem::take(payload),
                    tags: std::mem::take(tags),
                    atomic: std::mem::take(atomic),
                });
            }
        }
        payload.clear();
        plain_text.clear();
        tags.clear();
        atomic.clear();
        open_inline.clear();
    };

    let push_text = |a: usize,
                     z: usize,
                     blk_start: &mut Option<usize>,
                     blk_end: &mut usize,
                     payload: &mut String,
                     plain_text: &mut String| {
        if a >= z {
            return;
        }
        let raw = &html[a..z];
        let has_word = raw.trim().chars().any(char::is_alphabetic);
        if blk_start.is_none() {
            if !has_word {
                return;
            }
            let lead = raw.len() - raw.trim_start().len();
            *blk_start = Some(a + lead);
            let trimmed = raw[lead..].trim_end();
            *blk_end = a + lead + trimmed.len();
            let decoded = crate::cleaner::decode_basic_entities(trimmed);
            let collapsed = decoded.split_whitespace().collect::<Vec<_>>().join(" ");
            payload.push_str(&escape_text(&collapsed));
            plain_text.push_str(&collapsed);
        } else {
            // Preserve inter-token single space if whitespace was present.
            let decoded = crate::cleaner::decode_basic_entities(raw);
            let mut normalized = String::with_capacity(decoded.len());
            let mut last_ws = false;
            for ch in decoded.chars() {
                if ch.is_whitespace() {
                    if !last_ws {
                        normalized.push(' ');
                        last_ws = true;
                    }
                } else {
                    normalized.push(ch);
                    last_ws = false;
                }
            }
            payload.push_str(&escape_text(&normalized));
            plain_text.push_str(&normalized);
            if !raw.trim().is_empty() {
                *blk_end = z - (raw.len() - raw.trim_end().len());
            }
        }
    };

    while i < html.len() {
        let Some(lt) = lower[i..].find('<').map(|p| p + i) else {
            push_text(
                i,
                html.len(),
                &mut blk_start,
                &mut blk_end,
                &mut payload,
                &mut plain_text,
            );
            break;
        };
        if lower[lt..].starts_with("<!--") {
            push_text(i, lt, &mut blk_start, &mut blk_end, &mut payload, &mut plain_text);
            flush(
                &mut blocks,
                &mut blk_start,
                blk_end,
                &mut payload,
                &mut plain_text,
                &mut tags,
                &mut atomic,
                &mut open_inline,
            );
            i = crate::cleaner::comment_end(&lower, lt);
            continue;
        }
        if !b
            .get(lt + 1)
            .is_some_and(|c| c.is_ascii_alphabetic() || matches!(c, b'/' | b'!' | b'?'))
        {
            let mut scan = lt + 1;
            let next_real = loop {
                let Some(next) = lower[scan..].find('<').map(|p| scan + p) else {
                    break html.len();
                };
                if lower[next..].starts_with("<!--")
                    || b.get(next + 1)
                        .is_some_and(|c| c.is_ascii_alphabetic() || matches!(c, b'/' | b'!' | b'?'))
                {
                    break next;
                }
                scan = next + 1;
            };
            push_text(
                i,
                next_real,
                &mut blk_start,
                &mut blk_end,
                &mut payload,
                &mut plain_text,
            );
            i = next_real;
            continue;
        }

        push_text(i, lt, &mut blk_start, &mut blk_end, &mut payload, &mut plain_text);
        let Some(gt) = crate::cleaner::tag_end(b, lt + 1) else {
            break;
        };
        let is_close = b.get(lt + 1) == Some(&b'/');
        let is_decl = matches!(b.get(lt + 1), Some(b'!' | b'?'));
        let name = tag_name(&lower[lt..gt]);
        let self_close = is_self_closing(html, lt, gt);
        let raw_tag = &html[lt..=gt];
        let body = if !is_close && !is_decl {
            &html[(lt + 1 + name.len()).min(gt)..gt]
        } else {
            ""
        };
        let next_i = gt + 1;

        // Non-translatable inline/block subtrees
        if !is_close && !is_decl && (SKIP.contains(&name) || ATOMIC_INLINE.contains(&name) || has_notranslate(body)) {
            let end_pos = if name == "br" || self_close {
                next_i
            } else {
                find_matching_close(&lower, name, next_i)
                    .map(|(_, e)| e)
                    .unwrap_or(html.len())
            };
            if blk_start.is_some() && (ATOMIC_INLINE.contains(&name) || INLINE.contains(&name)) {
                let idx = atomic.len();
                atomic.push(html[lt..end_pos].to_string());
                payload.push_str(&format!(r#"<span translate="no" data-a="{idx}"></span>"#));
                blk_end = end_pos;
            } else {
                flush(
                    &mut blocks,
                    &mut blk_start,
                    blk_end,
                    &mut payload,
                    &mut plain_text,
                    &mut tags,
                    &mut atomic,
                    &mut open_inline,
                );
            }
            i = end_pos;
            continue;
        }

        // Inline translatable open tag inside an active block (or starting one if it looks worth keeping).
        if !is_decl && INLINE.contains(&name) {
            if !is_close && !self_close {
                if blk_start.is_some() {
                    let idx = tags.len();
                    tags.push((raw_tag.to_string(), format!("</{name}>")));
                    open_inline.push((name.to_string(), idx));
                    payload.push_str(&format!(r#"<span data-t="{idx}">"#));
                    blk_end = next_i;
                    i = next_i;
                    continue;
                } else {
                    // Start a block only if there's an upcoming close tag containing letters before a block boundary.
                    i = next_i;
                    continue;
                }
            } else if is_close && let Some(pos) = open_inline.iter().rposition(|(n, _)| n == name) {
                let (_, idx) = open_inline.remove(pos);
                tags[idx].1 = raw_tag.to_string();
                payload.push_str("</span>");
                blk_end = next_i;
                i = next_i;
                continue;
            }
        }

        // Block boundary: flush current block cleanly.
        flush(
            &mut blocks,
            &mut blk_start,
            blk_end,
            &mut payload,
            &mut plain_text,
            &mut tags,
            &mut atomic,
            &mut open_inline,
        );
        i = next_i;
    }

    flush(
        &mut blocks,
        &mut blk_start,
        blk_end,
        &mut payload,
        &mut plain_text,
        &mut tags,
        &mut atomic,
        &mut open_inline,
    );
    blocks
}

/// Rebuilds original HTML tags inside a translated `HtmlBlock` payload. Strips any unexpected tags
/// returned by the server and falls back to the original block slice if placeholder tags don't match.
fn restore_html_block(translated: &str, block: &HtmlBlock, original: &str) -> String {
    if block.tags.is_empty() && block.atomic.is_empty() {
        return escape_text(&crate::cleaner::decode_basic_entities(translated.trim()));
    }
    let lower = translated.to_ascii_lowercase();
    let b = translated.as_bytes();
    let mut out = String::with_capacity(translated.len() + 32);
    let mut stack: Vec<Option<usize>> = Vec::new();
    let mut used_tags = vec![false; block.tags.len()];
    let mut used_atomic = vec![false; block.atomic.len()];
    let mut i = 0usize;

    while i < translated.len() {
        let Some(lt) = lower[i..].find('<').map(|p| p + i) else {
            out.push_str(&escape_text(&crate::cleaner::decode_basic_entities(&translated[i..])));
            break;
        };
        if lt > i {
            out.push_str(&escape_text(&crate::cleaner::decode_basic_entities(&translated[i..lt])));
        }
        let Some(gt) = crate::cleaner::tag_end(b, lt + 1) else {
            out.push_str(&escape_text(&crate::cleaner::decode_basic_entities(&translated[lt..])));
            break;
        };
        let is_close = b.get(lt + 1) == Some(&b'/');
        let name = tag_name(&lower[lt..gt]);
        let body = if !is_close {
            &translated[(lt + 1 + name.len()).min(gt)..gt]
        } else {
            ""
        };
        if name == "span" && !is_close {
            if let Some(a_idx) = attr_value(body, "data-a").and_then(|v| v.parse::<usize>().ok())
                && a_idx < block.atomic.len()
            {
                out.push_str(&block.atomic[a_idx]);
                used_atomic[a_idx] = true;
                // Skip through the matching `</span>` if present.
                if let Some((_, close_end)) = find_matching_close(&lower, "span", gt + 1) {
                    i = close_end;
                } else {
                    i = gt + 1;
                }
                continue;
            }
            if let Some(t_idx) = attr_value(body, "data-t").and_then(|v| v.parse::<usize>().ok())
                && t_idx < block.tags.len()
            {
                out.push_str(&block.tags[t_idx].0);
                used_tags[t_idx] = true;
                stack.push(Some(t_idx));
                i = gt + 1;
                continue;
            }
            stack.push(None);
        } else if name == "span" && is_close {
            if let Some(Some(t_idx)) = stack.pop() {
                out.push_str(&block.tags[t_idx].1);
            }
        }
        i = gt + 1;
    }
    while let Some(Some(t_idx)) = stack.pop() {
        out.push_str(&block.tags[t_idx].1);
    }
    if used_tags.iter().all(|&u| u) && used_atomic.iter().all(|&u| u) {
        out
    } else {
        original.to_string()
    }
}

/// Applies translated [`HtmlBlock`] payloads back into `html`.
pub fn apply_html_blocks(html: &str, blocks: &[HtmlBlock], translated: &[String]) -> String {
    let mut out = String::with_capacity(html.len());
    let mut last = 0usize;
    for (blk, tr) in blocks.iter().zip(translated) {
        if blk.range.start < last || blk.range.end > html.len() {
            continue;
        }
        out.push_str(&html[last..blk.range.start]);
        let restored = restore_html_block(tr, blk, &html[blk.range.clone()]);
        out.push_str(&restored);
        last = blk.range.end;
    }
    out.push_str(&html[last..]);
    out
}

/// Rough page language from its script mix (Hangul / Kana / Han share of letters).
fn page_lang(segs: &[Seg]) -> Lang {
    let (mut ko, mut kana, mut han, mut all) = (0usize, 0usize, 0usize, 0usize);
    for c in segs.iter().flat_map(|s| s.text.chars()).filter(|c| c.is_alphabetic()) {
        all += 1;
        ko += ('\u{AC00}'..='\u{D7A3}').contains(&c) as usize;
        kana += ('\u{3040}'..='\u{30FF}').contains(&c) as usize;
        han += ('\u{4E00}'..='\u{9FFF}').contains(&c) as usize;
    }
    if ko * 10 >= all * 3 {
        Lang::Ko
    } else if kana * 10 >= all {
        Lang::Ja
    } else if han * 10 >= all * 3 {
        Lang::Zh
    } else {
        Lang::En
    }
}

/// Detected source language code (`"ko"`, `"ja"`, `"zh-CN"`, `"en"`).
pub fn source_lang(segs: &[Seg]) -> &'static str {
    page_lang(segs).code()
}

/// Detected source language code for plain or HTML snippets (strips tags before sampling script mix).
pub fn source_lang_for_texts(texts: &[String]) -> &'static str {
    let segs: Vec<Seg> = texts
        .iter()
        .map(|t| Seg {
            range: 0..0,
            text: strip_tags_for_detect(t),
        })
        .collect();
    source_lang(&segs)
}

fn strip_tags_for_detect(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut in_tag = false;
    for ch in s.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    out
}

/// Google target code: the UI language, or English when the page is already in it.
/// `None` when both are English (nothing to do).
pub fn target_lang(segs: &[Seg], ui: Lang) -> Option<&'static str> {
    match (page_lang(segs), ui) {
        (Lang::En, Lang::En) => None,
        (page, ui) if page == ui => Some("en"),
        (_, ui) => Some(ui.code()),
    }
}

/// JS-mode pages (WebView): block-level HTML translation that keeps inline tags together for
/// natural word order, preserves live DOM elements & event listeners on both apply and restore,
/// respects `translate="no"` / `.notranslate` / `contenteditable` / `<meta name="google" content="notranslate">`,
/// and attaches a debounced `MutationObserver` for infinite-scroll / dynamically added content.
pub const WEB_TOGGLE_JS: &str = r#"(function () {
  var s = window.__rbTr;
  if (s && s.on) {
    if (s.obs) { try { s.obs.disconnect(); } catch (e) {} }
    if (s.timer) { clearTimeout(s.timer); }
    for (var i = s.blocks.length - 1; i >= 0; i--) {
      var b = s.blocks[i];
      if (b.textNode) {
        if (b.textNode.isConnected) b.textNode.nodeValue = b.origText;
        continue;
      }
      if (!b.el || !b.el.isConnected) continue;
      for (var t = 0; t < b.tags.length; t++) {
        var tn = b.tags[t];
        if (!tn.el) continue;
        while (tn.el.firstChild) tn.el.removeChild(tn.el.firstChild);
        for (var j = 0; j < tn.orig.length; j++) tn.el.appendChild(tn.orig[j]);
      }
      while (b.el.firstChild) b.el.removeChild(b.el.firstChild);
      for (var k = 0; k < b.orig.length; k++) b.el.appendChild(b.orig[k]);
    }
    window.__rbTr = null;
    return 'restored';
  }
  var meta = document.querySelector('meta[name="google" i]');
  if (meta && /notranslate/i.test(meta.getAttribute('content') || '')) return [];

  var SKIP = { SCRIPT: 1, STYLE: 1, NOSCRIPT: 1, TEXTAREA: 1, PRE: 1, SVG: 1, TEMPLATE: 1, INPUT: 1, SELECT: 1 };
  var ATOMIC = { CODE: 1, KBD: 1, SAMP: 1, VAR: 1, BR: 1, IMG: 1, SVG: 1, INPUT: 1, SELECT: 1, TEXTAREA: 1 };
  var INLINE = { A: 1, B: 1, STRONG: 1, EM: 1, I: 1, U: 1, S: 1, DEL: 1, INS: 1, MARK: 1, SMALL: 1, SUB: 1, SUP: 1, SPAN: 1, ABBR: 1, CITE: 1, Q: 1, TIME: 1, LABEL: 1, BDI: 1, BDO: 1 };
  var BLOCK = { P: 1, H1: 1, H2: 1, H3: 1, H4: 1, H5: 1, H6: 1, LI: 1, BLOCKQUOTE: 1, DT: 1, DD: 1, FIGCAPTION: 1, SUMMARY: 1, TD: 1, TH: 1, CAPTION: 1, DIV: 1, SECTION: 1, ARTICLE: 1, HEADER: 1, FOOTER: 1, MAIN: 1, NAV: 1, ASIDE: 1, BUTTON: 1, A: 1, LABEL: 1 };

  function noTr(el) {
    if (!el || el.nodeType !== 1) return false;
    var tag = el.tagName.toUpperCase();
    if (SKIP[tag]) return true;
    var tr = el.getAttribute('translate');
    if (tr && tr.toLowerCase() === 'no') return true;
    if (el.classList && el.classList.contains('notranslate')) return true;
    if (el.isContentEditable) return true;
    return false;
  }
  function esc(str) {
    return str.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;');
  }
  function isLeafBlock(el) {
    if (!BLOCK[el.tagName.toUpperCase()] || noTr(el)) return false;
    var hasText = false;
    for (var i = 0; i < el.childNodes.length; i++) {
      var c = el.childNodes[i];
      if (c.nodeType === 3) {
        if (/\p{L}/u.test(c.nodeValue)) hasText = true;
      } else if (c.nodeType === 1) {
        var ct = c.tagName.toUpperCase();
        if (ATOMIC[ct] || noTr(c)) continue;
        if (!INLINE[ct]) return false;
        if (!isInlineOnly(c)) return false;
        if (/\p{L}/u.test(c.textContent || '')) hasText = true;
      }
    }
    return hasText;
  }
  function isInlineOnly(el) {
    for (var i = 0; i < el.childNodes.length; i++) {
      var c = el.childNodes[i];
      if (c.nodeType === 1) {
        var ct = c.tagName.toUpperCase();
        if (ATOMIC[ct] || noTr(c)) continue;
        if (!INLINE[ct] || !isInlineOnly(c)) return false;
      }
    }
    return true;
  }
  function serializeBlock(el) {
    var tags = [], atomic = [], plain = '';
    function ser(node) {
      if (node.nodeType === 3) {
        var v = node.nodeValue;
        plain += v;
        return esc(v);
      }
      if (node.nodeType !== 1) return '';
      var tag = node.tagName.toUpperCase();
      if (ATOMIC[tag] || noTr(node)) {
        var ai = atomic.length;
        atomic.push(node);
        return '<span translate="no" data-a="' + ai + '"></span>';
      }
      if (INLINE[tag]) {
        // Check before recursing so nested icons/punctuation never leak orphan atomic/tag indices.
        if (!/\p{L}/u.test(node.textContent || '')) {
          var ai2 = atomic.length;
          atomic.push(node);
          return '<span translate="no" data-a="' + ai2 + '"></span>';
        }
        var inner = '';
        for (var j = 0; j < node.childNodes.length; j++) inner += ser(node.childNodes[j]);
        var ti = tags.length;
        tags.push({ el: node, orig: Array.prototype.slice.call(node.childNodes) });
        return '<span data-t="' + ti + '">' + inner + '</span>';
      }
      return '';
    }
    var html = '';
    for (var i = 0; i < el.childNodes.length; i++) html += ser(el.childNodes[i]);
    var pt = plain.replace(/\s+/g, ' ').trim();
    if (!/\p{L}/u.test(pt)) return null;
    if (!/\s/.test(pt) && (/^(https?:\/\/|www\.)/i.test(pt) || pt.indexOf('@') !== -1)) return null;
    return {
      el: el,
      orig: Array.prototype.slice.call(el.childNodes),
      tags: tags,
      atomic: atomic,
      payload: html.replace(/\s+/g, ' ').trim()
    };
  }
  function collect(root, seen, limit, maxChars) {
    var blocks = [], out = [], total = 0;
    function walk(el) {
      if (!el || el.nodeType !== 1 || blocks.length >= limit || total >= maxChars) return;
      if (seen.has(el) || noTr(el)) return;
      if (isLeafBlock(el)) {
        var b = serializeBlock(el);
        if (b && total + b.payload.length <= maxChars) {
          seen.add(el);
          total += b.payload.length;
          blocks.push(b);
          out.push(b.payload);
        }
        return;
      }
      // For mixed containers (e.g. <div>Intro<div>child</div></div>), also collect direct text nodes
      // and standalone inline elements without mutating layout wrappers.
      for (var i = 0; i < el.childNodes.length; i++) {
        var c = el.childNodes[i];
        if (blocks.length >= limit || total >= maxChars) break;
        if (c.nodeType === 3) {
          if (seen.has(c)) continue;
          var tv = c.nodeValue || '';
          var tt = tv.replace(/\s+/g, ' ').trim();
          if (/\p{L}/u.test(tt) && !(!/\s/.test(tt) && (/^(https?:\/\/|www\.)/i.test(tt) || tt.indexOf('@') !== -1))) {
            if (total + tt.length <= maxChars) {
              seen.add(c);
              total += tt.length;
              blocks.push({ textNode: c, origText: tv, lead: /^\s/.test(tv) ? ' ' : '', trail: /\s$/.test(tv) ? ' ' : '' });
              out.push(tt);
            }
          }
        } else if (c.nodeType === 1) {
          if (INLINE[c.tagName.toUpperCase()] && !BLOCK[c.tagName.toUpperCase()] && !noTr(c) && !seen.has(c) && isInlineOnly(c)) {
            var ib = serializeBlock(c);
            if (ib && total + ib.payload.length <= maxChars) {
              seen.add(c);
              total += ib.payload.length;
              blocks.push(ib);
              out.push(ib.payload);
            }
          } else {
            walk(c);
          }
        }
      }
    }
    walk(root);
    return { blocks: blocks, out: out };
  }

  var seen = new WeakSet();
  var res = collect(document.body || document.documentElement, seen, 1500, 120000);
  var state = {
    blocks: res.blocks,
    seen: seen,
    on: false,
    applying: false,
    inFlight: false,
    queued: false,
    pendingStart: 0,
    obs: null,
    timer: null
  };
  state.collectMore = function () {
    if (!state.on || state.applying) return;
    if (state.inFlight) { state.queued = true; return; }
    var more = collect(document.body || document.documentElement, state.seen, 400, 20000);
    if (!more.out.length) return;
    state.inFlight = true;
    state.pendingStart = state.blocks.length;
    for (var i = 0; i < more.blocks.length; i++) state.blocks.push(more.blocks[i]);
    try { window.ipc.postMessage('webtr_more:' + JSON.stringify(more.out)); } catch (e) { state.inFlight = false; }
  };
  window.__rbTr = state;
  return res.out;
})()"#;

/// Rebuilds live DOM nodes from translated HTML fragments returned by `format=html`.
/// Never assigns untrusted `innerHTML` to the page; re-attaches original inline elements so
/// event listeners and `translate="no"` / `<code>` nodes remain untouched.
pub fn web_apply_js(translated: &[String]) -> String {
    web_apply_range_js(translated, false)
}

/// Same as [`web_apply_js`], for incremental `MutationObserver` batches appended to `window.__rbTr`.
pub fn web_apply_more_js(translated: &[String]) -> String {
    web_apply_range_js(translated, true)
}

fn web_apply_range_js(translated: &[String], incremental: bool) -> String {
    let json = serde_json::to_string(translated).unwrap_or_else(|_| "[]".into());
    let inc = if incremental { "true" } else { "false" };
    format!(
        r#"(function (t, incremental) {{
  var s = window.__rbTr;
  if (!s) return;
  s.applying = true;
  function decodeEnt(str) {{
    return str.replace(/&(?:lt|gt|quot|#39|amp|#x([0-9a-fA-F]+)|#([0-9]+));/g, function (ent, hex, dec) {{
      if (hex) return String.fromCharCode(parseInt(hex, 16));
      if (dec) return String.fromCharCode(parseInt(dec, 10));
      return ent === '&lt;' ? '<' : ent === '&gt;' ? '>' : ent === '&quot;' ? '"' : ent === '&#39;' ? "'" : '&';
    }});
  }}
  function getAttr(attrs, name) {{
    var re = new RegExp('\\b' + name + '\\s*=\\s*(?:"([^"]*)"|\'([^\']*)\'|([^\\s>]+))', 'i');
    var m = re.exec(attrs || '');
    return m ? (m[1] !== undefined ? m[1] : m[2] !== undefined ? m[2] : m[3]) : null;
  }}
  // Pure DOM tokenizer: avoids Trusted Types CSP rejections on strict sites.
  // Live nodes are only mutated/moved once every tag and atomic placeholder is accounted for.
  function parseBlock(html, b) {{
    var root = document.createDocumentFragment();
    var stack = [root];
    var moves = [];
    var skipDepth = 0;
    var usedT = new Array(b.tags.length).fill(false);
    var usedA = new Array(b.atomic.length).fill(false);
    var re = /<(\/?)span\b([^>]*)>|<\/?[a-zA-Z][^>]*>|([^<]+|<)/gi;
    var m;
    while ((m = re.exec(html)) !== null) {{
      if (m[3] !== undefined) {{
        if (!skipDepth) stack[stack.length - 1].appendChild(document.createTextNode(decodeEnt(m[3])));
        continue;
      }}
      if (m[1] === undefined) continue; // ignore unexpected non-span tags safely
      var isClose = m[1] === '/';
      var attrs = m[2] || '';
      var selfClose = /\/\s*$/.test(attrs);
      if (isClose) {{
        if (skipDepth > 0) {{
          skipDepth--;
        }} else if (stack.length > 1) {{
          stack.pop();
        }}
        continue;
      }}
      if (skipDepth > 0) {{
        if (!selfClose) skipDepth++;
        continue;
      }}
      var ai = getAttr(attrs, 'data-a');
      if (ai !== null) {{
        var aIdx = parseInt(ai, 10);
        if (b.atomic[aIdx]) {{
          usedA[aIdx] = true;
          var aPh = document.createComment('');
          stack[stack.length - 1].appendChild(aPh);
          moves.push({{ ph: aPh, node: b.atomic[aIdx], frag: null }});
        }}
        if (!selfClose) skipDepth = 1;
        continue;
      }}
      var ti = getAttr(attrs, 'data-t');
      if (ti !== null) {{
        var tIdx = parseInt(ti, 10);
        var live = b.tags[tIdx] && b.tags[tIdx].el;
        if (live) {{
          usedT[tIdx] = true;
          var tPh = document.createComment('');
          var tFrag = document.createDocumentFragment();
          stack[stack.length - 1].appendChild(tPh);
          moves.push({{ ph: tPh, node: live, frag: tFrag }});
          if (!selfClose) stack.push(tFrag);
          continue;
        }}
      }}
      // Unknown <span> wrapper: keep descending without pushing a live node.
      if (!selfClose) stack.push(stack[stack.length - 1]);
    }}
    if (!usedT.every(Boolean) || !usedA.every(Boolean)) {{
      return {{ frag: null, ok: false }};
    }}
    for (var k = moves.length - 1; k >= 0; k--) {{
      var mv = moves[k];
      if (mv.frag) {{
        while (mv.node.firstChild) mv.node.removeChild(mv.node.firstChild);
        mv.node.appendChild(mv.frag);
      }}
      mv.ph.parentNode.replaceChild(mv.node, mv.ph);
    }}
    return {{ frag: root, ok: true }};
  }}
  try {{
    var start = incremental ? (s.pendingStart || 0) : 0;
    for (var i = 0; i < t.length && (start + i) < s.blocks.length; i++) {{
      var b = s.blocks[start + i];
      if (!b) continue;
      if (b.textNode) {{
        if (!b.textNode.isConnected) continue;
        var pt = decodeEnt(String(t[i] || '').replace(/<[^>]*>/g, '')).trim();
        if (pt) b.textNode.nodeValue = b.lead + pt + b.trail;
        continue;
      }}
      if (!b.el || !b.el.isConnected) continue;
      if (b.tags.length === 0 && b.atomic.length === 0) {{
        var plain = decodeEnt(String(t[i] || '').replace(/<[^>]*>/g, ''));
        if (plain) {{
          while (b.el.firstChild) b.el.removeChild(b.el.firstChild);
          b.el.appendChild(document.createTextNode(plain));
        }}
        continue;
      }}
      var parsed = parseBlock(String(t[i] || ''), b);
      if (parsed.ok) {{
        while (b.el.firstChild) b.el.removeChild(b.el.firstChild);
        b.el.appendChild(parsed.frag);
      }}
    }}
    s.on = true;
    if (!incremental && !s.obs && typeof MutationObserver !== 'undefined') {{
      s.obs = new MutationObserver(function () {{
        if (!s.on || s.applying) return;
        clearTimeout(s.timer);
        s.timer = setTimeout(function () {{ s.collectMore(); }}, 450);
      }});
      s.obs.observe(document.body || document.documentElement, {{ childList: true, subtree: true }});
    }}
  }} finally {{
    s.applying = false;
    if (incremental) {{
      s.inFlight = false;
      if (s.queued) {{
        s.queued = false;
        setTimeout(function () {{ s.collectMore(); }}, 100);
      }}
    }}
  }}
}})({json}, {inc})"#
    )
}

/// [`target_lang`] for plain or HTML texts (a JS-mode page's collected blocks).
pub fn target_lang_for_texts(texts: &[String], ui: Lang) -> Option<&'static str> {
    let segs: Vec<Seg> = texts
        .iter()
        .map(|t| Seg {
            range: 0..0,
            text: strip_tags_for_detect(t),
        })
        .collect();
    target_lang(&segs, ui)
}

/// Name of a target code in the UI language.
pub fn lang_name(code: &str) -> &'static str {
    match code {
        "ko" => tr!("한국어"),
        "ja" => tr!("일본어"),
        "zh-CN" => tr!("중국어"),
        _ => tr!("영어"),
    }
}

/// Substitute `translated[i]` for each segment (HTML-escaped).
#[cfg(test)]
pub fn apply(html: &str, segs: &[Seg], translated: &[String]) -> String {
    let mut out = String::with_capacity(html.len());
    let mut last = 0;
    for (s, t) in segs.iter().zip(translated) {
        out.push_str(&html[last..s.range.start]);
        out.push_str(&escape_text(t));
        last = s.range.end;
    }
    out.push_str(&html[last..]);
    out
}

/// Greedy batches of consecutive segment indices, each at most `CHUNK_CHARS` characters.
fn chunk(texts: &[String]) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    let (mut start, mut len) = (0, 0usize);
    for (i, t) in texts.iter().enumerate() {
        let n = t.chars().count().min(CHUNK_CHARS);
        if len + n > CHUNK_CHARS && i > start {
            out.push(start..i);
            (start, len) = (i, 0);
        }
        len += n;
    }
    if start < texts.len() {
        out.push(start..texts.len());
    }
    out
}

/// Parses either `[["translated","src-lang"], ..]` (`sl=auto`) or `["translated", ..]` (explicit `sl`).
fn parse_chunk(v: &Value, expected: usize) -> Result<Vec<String>, String> {
    let arr = v
        .as_array()
        .ok_or_else(|| tr!("번역 응답 형식이 올바르지 않습니다.").to_string())?;
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        let txt = match item {
            Value::String(s) => s.as_str(),
            _ => item
                .get(0)
                .and_then(Value::as_str)
                .ok_or_else(|| tr!("번역 응답 항목이 비정상입니다.").to_string())?,
        };
        out.push(txt.trim().to_string());
    }
    if out.len() == expected {
        Ok(out)
    } else {
        Err(tr!(
            "응답 항목 수 불일치 ({n}/{expected})",
            n = out.len(),
            expected = expected
        ))
    }
}

static TRANSLATE_CLIENT: OnceLock<Result<reqwest::Client, String>> = OnceLock::new();

fn translate_client() -> Result<&'static reqwest::Client, String> {
    match TRANSLATE_CLIENT.get_or_init(|| {
        reqwest::Client::builder()
            .timeout(Duration::from_secs(20))
            .user_agent("Mozilla/5.0")
            .build()
            .map_err(|e| e.to_string())
    }) {
        Ok(c) => Ok(c),
        Err(e) => Err(e.clone()),
    }
}

async fn post(
    client: reqwest::Client,
    texts: Vec<String>,
    sl: &str,
    tl: &str,
    html_mode: bool,
) -> Result<Vec<String>, String> {
    // Built in its own scope: the serializer is not `Send` and must not live across `.await`.
    let body = {
        let mut form = url::form_urlencoded::Serializer::new(String::new());
        for t in &texts {
            form.append_pair("q", &t.chars().take(CHUNK_CHARS).collect::<String>());
        }
        form.finish()
    };
    let sl_enc: String = url::form_urlencoded::byte_serialize(sl.as_bytes()).collect();
    let tl_enc: String = url::form_urlencoded::byte_serialize(tl.as_bytes()).collect();
    let fmt = if html_mode { "&format=html" } else { "" };
    let url = format!("https://clients5.google.com/translate_a/t?client=dict-chrome-ex&sl={sl_enc}&tl={tl_enc}{fmt}");
    let mut resp = client
        .post(url)
        .header("content-type", "application/x-www-form-urlencoded")
        .body(body)
        .send()
        .await
        .and_then(|r| r.error_for_status())
        .map_err(|e| e.to_string())?;
    let mut bytes = Vec::new();
    while let Some(chunk) = resp.chunk().await.map_err(|e| e.to_string())? {
        if bytes.len().saturating_add(chunk.len()) > MAX_RESP_BYTES {
            return Err(tr!("번역 응답이 너무 큽니다.").to_string());
        }
        bytes.extend_from_slice(&chunk);
    }
    let json = serde_json::from_slice(&bytes)
        .map_err(|_| tr!("번역 서버가 요청을 거부함(차단 또는 요청 제한)").to_string())?;
    parse_chunk(&json, texts.len())
}

/// Translate plain texts with `sl=auto`.
#[cfg(test)]
pub async fn translate(texts: Vec<String>, tl: &'static str) -> Result<Vec<String>, String> {
    translate_with_engine(texts, "auto", tl, false, false).await
}

/// Translate texts using Google (`use_haiku = false`) with explicit `sl` and optional `format=html`.
#[cfg(test)]
pub async fn translate_with_opts(
    texts: Vec<String>,
    sl: &'static str,
    tl: &'static str,
    html_mode: bool,
) -> Result<Vec<String>, String> {
    translate_with_engine(texts, sl, tl, html_mode, false).await
}

fn haiku_chunks(texts: &[String]) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    let (mut start, mut len) = (0usize, 0usize);
    for (i, t) in texts.iter().enumerate() {
        let n = t.chars().count().min(HAIKU_CHUNK_CHARS);
        if i > start && (len + n > HAIKU_CHUNK_CHARS || i - start >= HAIKU_MAX_ITEMS) {
            out.push(start..i);
            (start, len) = (i, 0);
        }
        len += n;
    }
    if start < texts.len() {
        out.push(start..texts.len());
    }
    out
}

fn haiku_prompt(batch: &[String], sl: &str, tl: &str, html_mode: bool) -> String {
    let tag_rule = if html_mode {
        "Preserve every <span data-t=\"N\">...</span> and <span translate=\"no\" data-a=\"N\"></span> tag and its exact attribute index; reorder tags naturally for target-language grammar. Do not add or remove tags. Do not translate text inside translate=\"no\" spans."
    } else {
        "Translate every element into natural, idiomatic target prose while keeping brand names, URLs, and code identifiers unchanged."
    };
    let input = serde_json::to_string(batch).unwrap_or_else(|_| "[]".into());
    format!(
        "You are a fast, accurate web page translator. Translate every string in the JSON array below from {sl} to {tl}. \
Use natural, idiomatic phrasing suitable for reading (translate common UI labels like Click, Save, Home, Actions, and Issues too). \
{tag_rule} \
Return ONLY a valid JSON array of strings with the EXACT same length ({len}) — no markdown code fences, no explanation.\n\n{input}",
        len = batch.len()
    )
}

fn parse_haiku_json(raw: &str, expected: usize) -> Result<Vec<String>, String> {
    let trimmed = raw.trim();
    let stripped = trimmed
        .strip_prefix("```json")
        .or_else(|| trimmed.strip_prefix("```"))
        .map(str::trim_start)
        .and_then(|s| s.strip_suffix("```"))
        .map(str::trim)
        .unwrap_or(trimmed);
    let slice = match (stripped.find('['), stripped.rfind(']')) {
        (Some(a), Some(b)) if b > a => &stripped[a..=b],
        _ => stripped,
    };
    let arr: Vec<String> =
        serde_json::from_str(slice).map_err(|_| tr!("AI 번역 응답 형식이 올바르지 않습니다.").to_string())?;
    if arr.len() == expected {
        Ok(arr.into_iter().map(|s| s.trim().to_string()).collect())
    } else {
        Err(tr!(
            "응답 항목 수 불일치 ({n}/{expected})",
            n = arr.len(),
            expected = expected
        ))
    }
}

async fn send_haiku_api(
    client: &reqwest::Client,
    endpoint: &str,
    api_key: &str,
    model: &str,
    prompt: &str,
) -> Result<Vec<u8>, (Option<u16>, String)> {
    let body = serde_json::json!({
        "model": model,
        "max_tokens": 4096,
        "messages": [{ "role": "user", "content": prompt }],
    });
    let bytes = serde_json::to_vec(&body).map_err(|e| (None, e.to_string()))?;
    let mut resp = client
        .post(endpoint)
        .header("content-type", "application/json")
        .header("x-api-key", api_key)
        .header("anthropic-version", "2023-06-01")
        .body(bytes)
        .send()
        .await
        .map_err(|e| (e.status().map(|s| s.as_u16()), e.to_string()))?;
    let status = resp.status();
    let mut out_bytes = Vec::new();
    while let Some(chunk) = resp.chunk().await.map_err(|e| (Some(status.as_u16()), e.to_string()))? {
        if out_bytes.len().saturating_add(chunk.len()) > MAX_RESP_BYTES {
            return Err((Some(status.as_u16()), tr!("번역 응답이 너무 큽니다.").to_string()));
        }
        out_bytes.extend_from_slice(&chunk);
    }
    if !status.is_success() {
        let msg = String::from_utf8_lossy(&out_bytes).to_string();
        return Err((Some(status.as_u16()), msg));
    }
    Ok(out_bytes)
}

async fn post_haiku_api(
    client: reqwest::Client,
    endpoint: String,
    api_key: String,
    model: String,
    batch: Vec<String>,
    sl: &str,
    tl: &str,
    html_mode: bool,
) -> Result<Vec<String>, String> {
    let prompt = haiku_prompt(&batch, sl, tl, html_mode);
    let active_model = haiku_model_override()
        .lock()
        .ok()
        .and_then(|g| g.clone())
        .unwrap_or(model);
    let out_bytes = match send_haiku_api(&client, &endpoint, &api_key, &active_model, &prompt).await {
        Ok(b) => b,
        // If a Haiku version is deprecated/removed, query `/v1/models` once and retry with the newest Haiku.
        Err((Some(code), msg)) if code == 404 || (code == 400 && msg.to_ascii_lowercase().contains("model")) => {
            if let Some(latest) = crate::chat::refresh_haiku_api_model(&endpoint, &api_key).await
                && latest != active_model
            {
                if let Ok(mut g) = haiku_model_override().lock() {
                    *g = Some(latest.clone());
                }
                send_haiku_api(&client, &endpoint, &api_key, &latest, &prompt)
                    .await
                    .map_err(|(_, e)| e)?
            } else {
                return Err(msg);
            }
        }
        Err((_, msg)) => return Err(msg),
    };
    let json: Value = serde_json::from_slice(&out_bytes).map_err(|e| e.to_string())?;
    let text = json
        .get("content")
        .and_then(Value::as_array)
        .and_then(|arr| {
            arr.iter()
                .find(|c| c.get("type").and_then(Value::as_str) == Some("text"))
                .and_then(|c| c.get("text"))
                .and_then(Value::as_str)
        })
        .ok_or_else(|| tr!("AI 번역 응답이 비어 있습니다.").to_string())?;
    parse_haiku_json(text, batch.len())
}

async fn run_haiku_cli(
    bin: std::path::PathBuf,
    batch: Vec<String>,
    sl: &str,
    tl: &str,
    html_mode: bool,
) -> Result<Vec<String>, String> {
    use std::io::Write as _;
    use std::process::{Command, Stdio};
    let prompt = haiku_prompt(&batch, sl, tl, html_mode);
    let expected = batch.len();
    tokio::task::spawn_blocking(move || {
        let mut cmd = Command::new(&bin);
        cmd.args([
            "-p",
            "--model",
            "haiku",
            "--no-session-persistence",
            "--tools",
            "",
            "--output-format",
            "text",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        }
        let mut child = cmd.spawn().map_err(|e| format!("Claude CLI 실행 실패: {e}"))?;
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(prompt.as_bytes());
        }
        let output = child.wait_with_output().map_err(|e| e.to_string())?;
        if !output.status.success() {
            let err = String::from_utf8_lossy(&output.stderr);
            return Err(format!("Claude CLI 오류: {}", err.trim()));
        }
        let text = String::from_utf8_lossy(&output.stdout);
        parse_haiku_json(&text, expected)
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Translate texts with either Google (`use_haiku = false`) or Claude Haiku (`use_haiku = true`:
/// prefers configured Anthropic API key, else local `claude` CLI).
/// Deduplicated and cached in memory by `(use_haiku, sl, tl, html_mode, text)`.
pub async fn translate_with_engine(
    texts: Vec<String>,
    sl: &'static str,
    tl: &'static str,
    html_mode: bool,
    use_haiku: bool,
) -> Result<Vec<String>, String> {
    if texts.is_empty() {
        return Ok(texts);
    }
    let mut out = texts;
    let mut hits = 0usize;
    let mut unique: Vec<String> = Vec::new();
    let mut unique_positions: Vec<Vec<usize>> = Vec::new();
    let mut index_of: HashMap<String, usize> = HashMap::new();
    {
        let guard = cache().lock().ok();
        for (i, slot) in out.iter_mut().enumerate() {
            if !html_mode && should_skip_text(slot) {
                continue;
            }
            if let Some(hit) = guard
                .as_ref()
                .and_then(|c| c.get(&(use_haiku, sl, tl, html_mode, slot.clone())))
            {
                *slot = hit.clone();
                hits += 1;
                continue;
            }
            if let Some(&uidx) = index_of.get(slot.as_str()) {
                unique_positions[uidx].push(i);
            } else {
                let uidx = unique.len();
                index_of.insert(slot.clone(), uidx);
                unique.push(slot.clone());
                unique_positions.push(vec![i]);
            }
        }
    }
    if unique.is_empty() {
        return Ok(out);
    }

    let jobs: Vec<_> = if use_haiku {
        let api = crate::chat::haiku_api_credentials();
        let cli_bin = if api.is_none() {
            crate::chat::claude_cli_binary()
        } else {
            None
        };
        if api.is_none() && cli_bin.is_none() {
            return Err(tr!("AI 번역(Haiku)을 쓰려면 Anthropic API 키 또는 Claude CLI가 필요합니다").to_string());
        }
        let client = api.as_ref().map(|_| translate_client().cloned()).transpose()?;
        let cli_sem = Arc::new(tokio::sync::Semaphore::new(3));
        haiku_chunks(&unique)
            .into_iter()
            .take(HAIKU_MAX_CHUNKS)
            .map(|range| {
                let batch = unique[range.clone()].to_vec();
                let api_c = api.clone();
                let client_c = client.clone();
                let cli_c = cli_bin.clone();
                let sem_c = cli_sem.clone();
                tokio::spawn(async move {
                    let res = match (api_c, client_c, cli_c) {
                        (Some((ep, key, model)), Some(c), _) => {
                            post_haiku_api(c, ep, key, model, batch, sl, tl, html_mode).await
                        }
                        (_, _, Some(bin)) => {
                            let _permit = sem_c.acquire().await.map_err(|e| e.to_string());
                            match _permit {
                                Ok(_) => run_haiku_cli(bin, batch, sl, tl, html_mode).await,
                                Err(e) => Err(e),
                            }
                        }
                        _ => Err(
                            tr!("AI 번역(Haiku)을 쓰려면 Anthropic API 키 또는 Claude CLI가 필요합니다").to_string(),
                        ),
                    };
                    (range, res)
                })
            })
            .collect()
    } else {
        let client = translate_client()?.clone();
        chunk(&unique)
            .into_iter()
            .take(MAX_CHUNKS)
            .map(|range| {
                let (c, batch) = (client.clone(), unique[range.clone()].to_vec());
                tokio::spawn(async move { (range, post(c, batch, sl, tl, html_mode).await) })
            })
            .collect()
    };

    let (mut ok, mut last_err) = (0, String::new());
    let mut new_entries: Vec<(String, String)> = Vec::new();
    for job in jobs {
        match job.await {
            Ok((range, Ok(tr))) => {
                ok += 1;
                for (uidx, t) in range.zip(tr).filter(|(_, t)| !t.is_empty()) {
                    let src = unique[uidx].clone();
                    for &pos in &unique_positions[uidx] {
                        out[pos] = t.clone();
                    }
                    new_entries.push((src, t));
                }
            }
            Ok((_, Err(e))) => last_err = e,
            Err(e) => last_err = e.to_string(),
        }
    }
    if !new_entries.is_empty()
        && let Ok(mut guard) = cache().lock()
    {
        if guard.len() + new_entries.len() > MAX_CACHE_ENTRIES {
            guard.clear();
        }
        for (src, dst) in new_entries {
            guard.insert((use_haiku, sl, tl, html_mode, src), dst);
        }
    }
    if ok == 0 && hits == 0 {
        Err(tr!("번역 실패: {last_err}", last_err = last_err))
    } else {
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn web_translation_escapes_and_detects() {
        let js = web_apply_js(&["a\"b');alert(1)//</script>".into()]);
        assert!(js.contains(r#"["a\"b');alert(1)//</script>"]"#), "{js}");
        assert!(!js.contains("a\"b'"));
        assert!(WEB_TOGGLE_JS.contains("notranslate"));
        assert!(js.contains("MutationObserver"));
        assert!(!js.contains("innerHTML") && !js.contains("DOMParser"), "{js}");
        assert!(
            WEB_TOGGLE_JS.find("!/\\p{L}/u.test(node.textContent")
                < WEB_TOGGLE_JS.find("for (var j = 0; j < node.childNodes.length")
        );
        assert!(web_apply_more_js(&["hi".into()]).contains(", true)"));
        assert_eq!(
            target_lang_for_texts(&["안녕하세요 반갑습니다".into()], Lang::Ko),
            Some("en")
        );
        assert_eq!(target_lang_for_texts(&["Hello there".into()], Lang::Ko), Some("ko"));
        assert_eq!(target_lang_for_texts(&["Hello there".into()], Lang::En), None);
        assert_eq!(
            source_lang_for_texts(&[r#"<span data-t="0">Hello world</span>"#.into()]),
            "en"
        );
        assert_eq!(source_lang_for_texts(&["こんにちは世界".into()]), "ja");
    }

    #[test]
    fn segments_skip_code_and_notranslate() {
        let html = r#"<html><title>Hello</title><body><p class="a>b">Hi &amp; bye</p><span class="notranslate">KeepCode</span><div translate="no"><span>NoTrans</span></div><pre>let x = 1;</pre><script>var a = "t";</script><p>  42 </p><p>World</p></body>"#;
        let segs = segments(html);
        let texts: Vec<_> = segs.iter().map(|s| s.text.as_str()).collect();
        assert_eq!(texts, ["Hello", "Hi & bye", "World"]);
        let tr: Vec<String> = ["안녕", "안녕 & 잘가", "세계 <3"].map(String::from).into();
        let out = apply(html, &segs, &tr);
        assert!(out.contains("<title>안녕</title>") && out.contains("세계 &lt;3"));
        assert!(out.contains("KeepCode") && out.contains("NoTrans"));
        assert!(out.contains("<pre>let x = 1;</pre>") && out.contains(r#"class="a>b""#));
        assert_eq!(target_lang(&segs, Lang::Ko), Some("ko"));
        let korean = segments("<p>안녕하세요 반갑습니다</p>");
        assert_eq!(target_lang(&korean, Lang::Ko), Some("en"));
        assert_eq!(target_lang(&korean, Lang::Ja), Some("ja"));
        assert_eq!(target_lang(&segs, Lang::En), None);
        assert_eq!(
            target_lang(&segments("<p>これは日本語の文章です</p>"), Lang::Zh),
            Some("zh-CN")
        );
        assert_eq!(target_lang(&segments("<p>这是中文网页内容</p>"), Lang::Zh), Some("en"));
    }

    #[test]
    fn html_blocks_preserve_inline_tags_and_reorder() {
        let html = r#"<p>Click <a href="https://e.test">here</a> to read <b>more</b> about <code>Rust</code>.</p>"#;
        let blocks = html_blocks(html);
        assert_eq!(blocks.len(), 1);
        assert!(
            blocks[0].payload.contains(r#"<span data-t="0">here</span>"#),
            "{}",
            blocks[0].payload
        );
        assert!(
            blocks[0].payload.contains(r#"<span data-t="1">more</span>"#),
            "{}",
            blocks[0].payload
        );
        assert!(
            blocks[0].payload.contains(r#"<span translate="no" data-a="0"></span>"#),
            "{}",
            blocks[0].payload
        );

        let simulated = r#"<span translate="no" data-a="0"></span>에 대한 <span data-t="1">자세한 내용</span>을 보려면 <span data-t="0">여기를</span> 클릭하세요."#.to_string();
        let out = apply_html_blocks(html, &blocks, &[simulated]);
        assert_eq!(
            out,
            r#"<p><code>Rust</code>에 대한 <b>자세한 내용</b>을 보려면 <a href="https://e.test">여기를</a> 클릭하세요.</p>"#
        );

        // Missing placeholder falls back to original slice safely.
        let broken = apply_html_blocks(html, &blocks, &["깨진 응답".into()]);
        assert_eq!(broken, html);
    }

    #[test]
    fn chunks_and_parses_both_shapes() {
        let texts: Vec<String> = vec!["a".repeat(3000), "b".repeat(3000), "c".into()];
        assert_eq!(chunk(&texts), [0..1, 1..3]);
        let resp: Value = serde_json::from_str(r#"[["하나 ","en"],["둘","en"]]"#).unwrap();
        assert_eq!(parse_chunk(&resp, 2).unwrap(), ["하나", "둘"]);
        assert!(parse_chunk(&resp, 3).is_err());
        let flat: Value = serde_json::from_str(r#"["하나","둘"]"#).unwrap();
        assert_eq!(parse_chunk(&flat, 2).unwrap(), ["하나", "둘"]);

        let lone = r#"<p>a < b < c</p><pre-formatted>Keep me</pre-formatted><template>Hidden</template><kbd>Ctrl+K</kbd><samp>ok</samp><var>x</var>"#;
        let segs = segments(lone);
        let texts: Vec<_> = segs.iter().map(|s| s.text.as_str()).collect();
        assert_eq!(texts, ["a < b < c", "Keep me"]);
        assert!(should_skip_text("https://example.com/path"));
        assert!(should_skip_text("user@example.com"));
        assert!(!should_skip_text("Visit https://example.com today"));

        let rt = tokio::runtime::Runtime::new().unwrap();
        cache()
            .lock()
            .unwrap()
            .insert((false, "auto", "ko", false, "CachedHi".into()), "캐시안녕".into());
        let res = rt
            .block_on(translate(vec!["CachedHi".into(), "https://example.com".into()], "ko"))
            .unwrap();
        assert_eq!(res, ["캐시안녕", "https://example.com"]);

        // Haiku JSON parsing handles markdown fences and enforces exact length.
        let fenced = "```json\n[\"안녕\", \"세계\"]\n```";
        assert_eq!(parse_haiku_json(fenced, 2).unwrap(), ["안녕", "세계"]);
        assert!(parse_haiku_json(fenced, 3).is_err());
        let prompt = haiku_prompt(&["Hi".into()], "en", "ko", true);
        assert!(prompt.contains("data-t") && prompt.contains("data-a"));
        assert_eq!(haiku_chunks(&vec!["x".into(); 45]).len(), 2);
        assert_eq!(
            crate::chat::pick_haiku_model([
                "claude-sonnet-6-0".into(),
                "claude-haiku-5-5".into(),
                "claude-haiku-10-0".into(),
                "claude-3-5-haiku-20241022".into(),
            ])
            .as_deref(),
            Some("claude-haiku-10-0")
        );
    }

    /// Hits the real endpoint: `cargo test live_translate -- --ignored`.
    #[tokio::test]
    #[ignore]
    async fn live_translate() {
        let out = translate_with_opts(
            vec![
                r#"Click <span data-t="0">here</span> to read <span data-t="1">more</span> about <span translate="no" data-a="0"></span>."#
                    .into(),
                "Save".into(),
            ],
            "en",
            "ko",
            true,
        )
        .await
        .unwrap();
        assert!(
            out[0].contains("data-t=\"0\"") && out[0].contains("data-a=\"0\""),
            "{out:?}"
        );
        let back = translate_with_opts(vec!["안녕하세요 세상".into()], "ko", "en", false)
            .await
            .unwrap();
        assert!(back[0].to_lowercase().contains("hello"), "{back:?}");
    }
}
