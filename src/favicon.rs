//! Site favicons, cached on disk as `<app data>/favicons3/<key>.png|.svg` (raster icons are
//! shrunk to 64px; SVG is kept as-is and rendered by Blitz). UI code only renders `<img>` for
//! cached keys and falls back to the monogram badge otherwise.
//!
//! The icon is always the one the service declares (`<link rel=icon>`), like Chrome does:
//! - JS-mode WebView2 pages capture the rendered icon to a 64px PNG (`store_from_webview`) so
//!   authenticated icons, `data:` URIs and styled SVGs work cleanly;
//! - Clean-mode rendered pages hand over their links (`begin_fetch_known`), which also refreshes
//!   stale icons and supports inline `data:` URIs;
//! - unvisited URLs (bookmarks) fetch the page first to read its links (`begin_fetch`), ignoring
//!   cross-site or same-site login/SSO redirects;
//! - `/favicon.ico` is only the last resort.

use serde::Deserialize;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};
use url::Url;

const ICON_PX: u32 = 64;
/// Hosts without a usable icon are not retried for this long (`<key>.none` marker files).
const RETRY_AFTER: std::time::Duration = std::time::Duration::from_secs(6 * 3600);
/// Hosts serving several products with different icons under one domain: the first path
/// segment becomes part of the cache key (`/wiki` = Confluence, `/jira` = Jira, ...).
// ponytail: explicit list; add hosts here as mismatches show up.
const MULTI_APP_HOSTS: &[&str] = &[
    "atlassian.net",
    "docs.google.com",
    "google.com",
    "microsoft.com",
    "office.com",
    "live.com",
    "sharepoint.com",
    "azure.com",
    "cloud.google.com",
    "aws.amazon.com",
    "naver.com",
    "kakao.com",
    "daum.net",
    "github.io",
    "sas.com",
];

/// One `<link>` element (from page HTML, or from a WebView via JSON).
#[derive(Debug, Default, Deserialize)]
pub struct Link {
    #[serde(default)]
    pub rel: String,
    #[serde(default)]
    pub href: String,
    #[serde(default)]
    pub sizes: String,
    #[serde(default, rename = "type")]
    pub ty: String,
}

#[derive(Debug)]
pub enum Job {
    /// Fetch the page and read its declared icon (see `discover`).
    Page { key: String, url: Url },
    /// Fetch an icon. `fallback` is tried if it fails; `guess` jobs mark the key as icon-less on failure.
    Icon {
        key: String,
        url: Url,
        fallback: Option<Url>,
        guess: bool,
    },
    /// Store an already-decoded inline (`data:` URI) icon without network I/O.
    Inline {
        key: String,
        bytes: Vec<u8>,
        fallback: Option<Url>,
        guess: bool,
    },
}

/// What to do after a fetch: done (`changed`: the cached icon changed), or run another job.
#[derive(Debug)]
// ponytail: one short-lived value per fetch; Box<Job> is not worth the churn.
#[allow(clippy::large_enum_variant)]
pub enum Next {
    Done { changed: bool },
    Then(Job),
}

struct State {
    dir: Option<PathBuf>,
    /// Keys with an icon file on disk -> file extension.
    ready: HashMap<String, &'static str>,
    /// Keys whose icon fetch failed recently (persisted as `<key>.none`).
    failed: HashSet<String>,
    /// Keys (or `key icon-url` pairs) already fetched this session; avoids retry storms.
    attempted: HashSet<String>,
    /// In-memory bytes for cached icon files so chrome rebuilds never re-read or flicker.
    bytes: HashMap<PathBuf, Vec<u8>>,
}

fn state() -> &'static Mutex<State> {
    static STATE: OnceLock<Mutex<State>> = OnceLock::new();
    STATE.get_or_init(|| {
        let base = crate::bookmarks::app_data_dir();
        // Older caches held host-only `/favicon.ico` files or stale SVG/SSO entries: drop them.
        for legacy in ["favicons", "favicons2"] {
            if let Some(old) = base.as_ref().map(|d| d.join(legacy)) {
                let _ = std::fs::remove_dir_all(old);
            }
        }
        let dir = base.map(|d| d.join("favicons3"));
        let mut ready = HashMap::new();
        let mut failed = HashSet::new();
        for entry in dir
            .as_ref()
            .and_then(|d| std::fs::read_dir(d).ok())
            .into_iter()
            .flatten()
            .flatten()
        {
            let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            let Some((key, ext)) = name.rsplit_once('.') else {
                continue;
            };
            match ext {
                "png" => drop(ready.insert(key.to_owned(), "png")),
                "svg" => drop(ready.insert(key.to_owned(), "svg")),
                "none" => {
                    let fresh = entry
                        .metadata()
                        .and_then(|m| m.modified())
                        .is_ok_and(|t| t.elapsed().unwrap_or_default() < RETRY_AFTER);
                    if fresh {
                        failed.insert(key.to_owned());
                    } else {
                        let _ = std::fs::remove_file(entry.path());
                    }
                }
                _ => {}
            }
        }
        Mutex::new(State {
            dir,
            ready,
            failed,
            attempted: HashSet::new(),
            bytes: HashMap::new(),
        })
    })
}

/// Cache key for a page URL: lowercase host without `www.` (plus the first path segment for
/// `MULTI_APP_HOSTS`), restricted to filename-safe characters.
fn cache_key(page: &Url) -> Option<String> {
    if !matches!(page.scheme(), "http" | "https") {
        return None;
    }
    let host = page.host_str()?.to_ascii_lowercase();
    let host = host.strip_prefix("www.").unwrap_or(&host).trim_matches('.');
    if host.is_empty()
        || host == ".."
        || !host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-')
    {
        return None;
    }
    let multi = MULTI_APP_HOSTS
        .iter()
        .any(|d| host == *d || host.ends_with(&format!(".{d}")));
    let segment = page
        .path_segments()
        .and_then(|mut s| s.next())
        .filter(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'));
    let host_with_port = match page.port() {
        Some(port) => format!("{host}_{port}"),
        None => host.to_string(),
    };
    let mut key = match segment {
        Some(seg) if multi => format!("{host_with_port}~{seg}"),
        _ => host_with_port,
    };
    let reserved = matches!(
        key.as_str(),
        "con"
            | "prn"
            | "aux"
            | "nul"
            | "com1"
            | "com2"
            | "com3"
            | "com4"
            | "com5"
            | "com6"
            | "com7"
            | "com8"
            | "com9"
            | "lpt1"
            | "lpt2"
            | "lpt3"
            | "lpt4"
            | "lpt5"
            | "lpt6"
            | "lpt7"
            | "lpt8"
            | "lpt9"
    );
    if reserved {
        key.insert(0, '_');
    }
    if key.len() > 80 {
        let mut h = 0xcbf2_9ce4_8422_2325u64;
        for b in key.as_bytes() {
            h ^= u64::from(*b);
            h = h.wrapping_mul(0x0100_0000_01b3);
        }
        key = format!("{}~{h:016x}", &key[..60]);
    }
    Some(key)
}

/// `file://` URL of the cached icon for this page, if any.
pub fn cached_icon_url(page_url: &str) -> Option<String> {
    let key = cache_key(&Url::parse(page_url).ok()?)?;
    let st = state().lock().ok()?;
    let ext = st.ready.get(&key)?;
    let path = st.dir.as_ref()?.join(format!("{key}.{ext}"));
    Url::from_file_path(path).ok().map(String::from)
}

/// Reads a cached favicon file with an in-memory cache so chrome rebuilds serve bytes
/// immediately without async disk fetches (which made bookmark bar favicons blink).
pub(crate) fn read_cached_bytes(path: &std::path::Path) -> Option<Vec<u8>> {
    if let Ok(st) = state().lock()
        && let Some(cached) = st.bytes.get(path)
    {
        return Some(cached.clone());
    }
    let data = std::fs::read(path).ok()?;
    if data.len() > MAX_ICON_BYTES {
        return None;
    }
    if let Ok(mut st) = state().lock() {
        if st.bytes.len() > 1024 {
            st.bytes.clear();
        }
        st.bytes.insert(path.to_path_buf(), data.clone());
    }
    Some(data)
}

/// For a URL whose content we don't have (e.g. a bookmark): the first time a key without a
/// cached icon is seen, fetch the page to find its declared icon.
pub fn begin_fetch(page_url: &str) -> Option<Job> {
    let url = Url::parse(page_url).ok()?;
    let key = cache_key(&url)?;
    let mut st = state().lock().ok()?;
    if st.ready.contains_key(&key) || st.failed.contains(&key) || !st.attempted.insert(key.clone()) {
        return None;
    }
    Some(Job::Page { key, url })
}

/// For a rendered page whose `<link>`s we know: fetch its declared icon once per session
/// (refreshing whatever is cached), or guess `/favicon.ico` if it declares none.
pub fn begin_fetch_known(page_url: &str, links: &[Link]) -> Option<Job> {
    let page = Url::parse(page_url).ok()?;
    let key = cache_key(&page)?;
    let ico = page.join("/favicon.ico").ok()?;
    let mut st = state().lock().ok()?;
    // Actively visiting a page clears any previous failed-guess lockout so its icon can retry.
    if st.failed.remove(&key)
        && let Some(dir) = st.dir.as_ref()
    {
        let _ = std::fs::remove_file(dir.join(format!("{key}.none")));
    }
    let have_icon = st.ready.contains_key(&key);
    match pick_icon(links, &page) {
        Some(icon) if icon.scheme() == "data" => {
            if !st.attempted.insert(format!("{key} {icon}")) {
                return None;
            }
            st.attempted.insert(key.clone());
            let fallback = (!have_icon).then_some(ico);
            if let Some(bytes) = decode_data_uri(icon.as_str()) {
                Some(Job::Inline {
                    key,
                    bytes,
                    fallback,
                    guess: !have_icon,
                })
            } else {
                fallback.map(|url| Job::Icon {
                    key,
                    url,
                    fallback: None,
                    guess: !have_icon,
                })
            }
        }
        Some(icon) => {
            if !st.attempted.insert(format!("{key} {icon}")) {
                return None;
            }
            st.attempted.insert(key.clone());
            let fallback = (!have_icon && icon != ico).then_some(ico);
            Some(Job::Icon {
                key,
                url: icon,
                fallback,
                guess: !have_icon,
            })
        }
        None => {
            if have_icon || !st.attempted.insert(key.clone()) {
                return None;
            }
            Some(Job::Icon {
                key,
                url: ico,
                fallback: None,
                guess: true,
            })
        }
    }
}

/// Stores a rasterized PNG `data:` URI captured directly from a JS-mode WebView2 canvas
/// (works for authenticated/SSO icons and styled SVGs). Returns `true` if the cached icon changed.
pub fn store_from_webview(page_url: &str, data_url: &str) -> bool {
    let Some(page) = Url::parse(page_url).ok() else {
        return false;
    };
    let Some(key) = cache_key(&page) else {
        return false;
    };
    let Some(bytes) = decode_data_uri(data_url) else {
        return false;
    };
    // Sites like GitHub swap `<link rel="icon">` to an all-white transparent PNG when the OS
    // is in dark mode; caching it makes the icon invisible on light chrome. Let static HTML
    // fetch (`begin_fetch`) grab the standard dark icon instead.
    if is_white_silhouette_bytes(&bytes) {
        return false;
    }
    if let Ok(mut st) = state().lock() {
        st.attempted.insert(key.clone());
        st.failed.remove(&key);
    }
    store(&key, &bytes).unwrap_or(false)
}

fn is_white_silhouette_bytes(bytes: &[u8]) -> bool {
    let Ok(mut reader) = image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format() else {
        return false;
    };
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(2048);
    limits.max_image_height = Some(2048);
    limits.max_alloc = Some(16 * 1024 * 1024);
    reader.limits(limits);
    reader.decode().is_ok_and(|img| is_white_silhouette(&img))
}

/// True when a raster icon is mostly transparent and its visible pixels are nearly pure white
/// (typical of dark-mode-only `<link rel="icon">` swaps like GitHub's `favicon-dark.png`).
fn is_white_silhouette(img: &image::DynamicImage) -> bool {
    let rgba = img.to_rgba8();
    let total = (rgba.width() as usize) * (rgba.height() as usize);
    if total == 0 {
        return false;
    }
    let mut transparent = 0usize;
    let mut opaque = 0usize;
    let mut luma_sum = 0.0f64;
    for p in rgba.pixels() {
        if p[3] < 64 {
            transparent += 1;
        } else {
            opaque += 1;
            luma_sum += 0.299 * f64::from(p[0]) + 0.587 * f64::from(p[1]) + 0.114 * f64::from(p[2]);
        }
    }
    opaque > 0 && (transparent as f64 / total as f64) >= 0.20 && (luma_sum / opaque as f64) >= 240.0
}

/// Decodes a `data:image/...` URI (either `;base64,` or percent-encoded text like SVG).
fn decode_data_uri(uri: &str) -> Option<Vec<u8>> {
    let rest = uri.strip_prefix("data:")?;
    let (meta, payload) = rest.split_once(',')?;
    let meta_lower = meta.trim().to_ascii_lowercase();
    let is_base64 = meta_lower.ends_with(";base64");
    let mime = meta_lower.split(';').next().unwrap_or("").trim();
    if !mime.starts_with("image/") {
        return None;
    }
    let bytes = if is_base64 {
        let cleaned: String = payload.chars().filter(|c| !c.is_ascii_whitespace()).collect();
        if cleaned.len() > MAX_ICON_BYTES * 2 {
            return None;
        }
        crate::chat::decode_base64(&cleaned)?
    } else {
        percent_decode_bytes(payload.as_bytes())
    };
    if bytes.is_empty() || bytes.len() > MAX_ICON_BYTES {
        return None;
    }
    Some(bytes)
}

fn percent_decode_bytes(input: &[u8]) -> Vec<u8> {
    let hex = |b: u8| match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    };
    let mut out = Vec::with_capacity(input.len());
    let mut i = 0;
    while i < input.len() {
        if input[i] == b'%'
            && i + 2 < input.len()
            && let (Some(hi), Some(lo)) = (hex(input[i + 1]), hex(input[i + 2]))
        {
            out.push((hi << 4) | lo);
            i += 3;
            continue;
        }
        out.push(input[i]);
        i += 1;
    }
    out
}

/// Result of a `Job::Page` fetch: pick the page's declared icon, else `/favicon.ico`.
/// `bytes` is `None` when the page could not be fetched.
pub fn page_fetched(key: String, requested: &Url, final_url: &str, bytes: Option<&[u8]>) -> Job {
    let ico = requested.join("/favicon.ico").expect("http(s) URL");
    let declared = bytes.zip(Url::parse(final_url).ok()).and_then(|(bytes, page)| {
        // A sign-in/SSO redirect lands on a login page whose icon isn't this service's.
        if is_login_redirect(requested, &page) {
            return None;
        }
        let html = String::from_utf8_lossy(&bytes[..bytes.len().min(512 * 1024)]);
        pick_icon(&links_in_html(&html), &page)
    });
    match declared {
        Some(url) if url.scheme() == "data" => match decode_data_uri(url.as_str()) {
            Some(bytes) => Job::Inline {
                key,
                bytes,
                fallback: Some(ico),
                guess: true,
            },
            None => Job::Icon {
                key,
                url: ico,
                fallback: None,
                guess: true,
            },
        },
        Some(url) => {
            let fallback = (url != ico).then_some(ico);
            Job::Icon {
                key,
                url,
                fallback,
                guess: true,
            }
        }
        None => Job::Icon {
            key,
            url: ico,
            fallback: None,
            guess: true,
        },
    }
}

fn is_login_redirect(requested: &Url, final_url: &Url) -> bool {
    if !same_site(requested, final_url) {
        return true;
    }
    let req_host = requested.host_str().unwrap_or("").to_ascii_lowercase();
    let fin_host = final_url.host_str().unwrap_or("").to_ascii_lowercase();
    if req_host != fin_host {
        const LOGIN_PREFIXES: &[&str] = &["login.", "auth.", "sso.", "signin.", "id.", "accounts.", "oauth."];
        if LOGIN_PREFIXES.iter().any(|p| fin_host.starts_with(p))
            && !LOGIN_PREFIXES.iter().any(|p| req_host.starts_with(p))
        {
            return true;
        }
    }
    let req_path = requested.path().to_ascii_lowercase();
    let fin_path = final_url.path().to_ascii_lowercase();
    if req_path != fin_path {
        const LOGIN_PATHS: &[&str] = &["/login", "/signin", "/sign-in", "/sso", "/oauth", "/saml", "/auth/"];
        if LOGIN_PATHS.iter().any(|p| fin_path.contains(p)) && !LOGIN_PATHS.iter().any(|p| req_path.contains(p)) {
            return true;
        }
    }
    false
}

/// Result of a `Job::Icon` fetch (`bytes`: `None` on network/HTTP failure).
pub fn icon_fetched(key: String, fallback: Option<Url>, guess: bool, bytes: Option<&[u8]>) -> Next {
    if let Some(changed) = bytes.and_then(|b| store(&key, b)) {
        return Next::Done { changed };
    }
    match fallback {
        Some(url) => Next::Then(Job::Icon {
            key,
            url,
            fallback: None,
            guess,
        }),
        None => {
            if guess {
                mark_failed(&key);
            }
            Next::Done { changed: false }
        }
    }
}

// ponytail: compares the last two host labels; wrong for `co.kr`-style suffixes, where it is
// merely permissive. Use a public-suffix list if that ever matters.
fn same_site(a: &Url, b: &Url) -> bool {
    // ponytail: heuristic registrable domain (2-letter ccTLD + short SLD like `co.kr` keeps 3 labels);
    // swap for a public-suffix list if icons ever pick the wrong site.
    fn site(u: &Url) -> String {
        if matches!(u.host(), Some(url::Host::Ipv4(_) | url::Host::Ipv6(_))) {
            return u.host_str().unwrap_or("").to_string();
        }
        let host = u.host_str().unwrap_or("");
        let labels: Vec<&str> = host.rsplit('.').collect();
        let n = match labels.as_slice() {
            [tld, sld, _, ..] if tld.len() == 2 && sld.len() <= 3 => 3,
            _ => 2,
        };
        labels.iter().take(n).rev().copied().collect::<Vec<_>>().join(".")
    }
    site(a) == site(b)
}

/// Best icon among `links`, resolved against `page`: `rel=icon` over `apple-touch-icon`;
/// raster icons beat SVG (Blitz strips `<style>` from remote SVGs), with 32–96px preferred first,
/// then >96px, unsized, <32px, and SVG last. Ties keep document order.
pub fn pick_icon(links: &[Link], page: &Url) -> Option<Url> {
    let mut best: Option<(u32, Url)> = None;
    for link in links {
        let rel = link.rel.to_ascii_lowercase();
        let is_icon = rel.split_ascii_whitespace().any(|r| r == "icon");
        let touch = rel.split_ascii_whitespace().any(|r| r.starts_with("apple-touch-icon"));
        let href = link.href.trim().replace("&amp;", "&");
        if !(is_icon || touch) || href.is_empty() {
            continue;
        }
        let Ok(url) = page.join(&href) else {
            continue;
        };
        // Allow http(s) and inline `data:image/...` URIs only (no javascript:/blob:/file:).
        match url.scheme() {
            "http" | "https" => {}
            "data" => {
                if !url
                    .as_str()
                    .get(5..)
                    .is_some_and(|rest| rest.trim_start().to_ascii_lowercase().starts_with("image/"))
                {
                    continue;
                }
            }
            _ => continue,
        }
        let is_svg = link.ty.to_ascii_lowercase().contains("svg")
            || url.path().to_ascii_lowercase().ends_with(".svg")
            || (url.scheme() == "data"
                && url
                    .as_str()
                    .get(5..)
                    .is_some_and(|rest| rest.trim_start().to_ascii_lowercase().starts_with("image/svg+xml")));
        let size = link
            .sizes
            .split_ascii_whitespace()
            .filter_map(|s| s.to_ascii_lowercase().split_once('x')?.0.parse::<u32>().ok())
            .max();
        let fit = if is_svg {
            1
        } else {
            match size {
                Some(n) if (32..=96).contains(&n) => 5,
                Some(n) if n > 96 => 4,
                Some(_) => 2,
                None => 3,
            }
        };
        let score = if is_icon { 10 } else { 0 } + fit;
        if best.as_ref().is_none_or(|(s, _)| score > *s) {
            best = Some((score, url));
        }
    }
    best.map(|(_, url)| url)
}

/// All `<link ...>` tags in `html` (attribute values are not entity-decoded beyond `&amp;`).
pub fn links_in_html(html: &str) -> Vec<Link> {
    // ASCII lowercasing keeps byte offsets, so indices into `lower` are valid for `html`.
    let lower = html.to_ascii_lowercase();
    let mut out = Vec::new();
    let mut pos = 0;
    while let Some(i) = lower[pos..].find("<link") {
        let start = pos + i + 5;
        let end = lower[start..].find('>').map_or(lower.len(), |e| start + e);
        pos = end;
        if !html[start..].starts_with(|c: char| c.is_ascii_whitespace()) {
            continue;
        }
        let mut link = Link::default();
        for (name, value) in parse_attrs(&html[start..end]) {
            match name.as_str() {
                "rel" => link.rel = value,
                "href" => link.href = value,
                "sizes" => link.sizes = value,
                "type" => link.ty = value,
                _ => {}
            }
        }
        out.push(link);
    }
    out
}

/// `name=value` pairs of a tag body (names lowercased; values quoted, unquoted or empty).
fn parse_attrs(tag: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut rest = tag;
    loop {
        rest = rest.trim_start_matches(|c: char| c.is_ascii_whitespace() || c == '/');
        let name_len = rest
            .find(|c: char| c.is_ascii_whitespace() || c == '=' || c == '/')
            .unwrap_or(rest.len());
        if name_len == 0 {
            return out;
        }
        let name = rest[..name_len].to_ascii_lowercase();
        rest = rest[name_len..].trim_start();
        let mut value = String::new();
        if let Some(after) = rest.strip_prefix('=') {
            let after = after.trim_start();
            let (v, remaining) = match after.chars().next() {
                Some(q @ ('"' | '\'')) => {
                    let body = &after[1..];
                    let close = body.find(q).unwrap_or(body.len());
                    (&body[..close], body.get(close + 1..).unwrap_or(""))
                }
                _ => {
                    let end = after.find(|c: char| c.is_ascii_whitespace()).unwrap_or(after.len());
                    (&after[..end], &after[end..])
                }
            };
            value = v.to_string();
            rest = remaining;
        }
        out.push((name, value));
    }
}

/// Remembers (on disk) that `key` has no usable icon, so it isn't refetched every launch.
fn mark_failed(key: &str) {
    let Ok(mut st) = state().lock() else {
        return;
    };
    if st.ready.contains_key(key) {
        return;
    }
    if let Some(dir) = st.dir.clone() {
        let _ = std::fs::create_dir_all(&dir);
        let _ = std::fs::write(dir.join(format!("{key}.none")), b"");
    }
    st.failed.insert(key.to_string());
}

fn looks_like_svg(bytes: &[u8]) -> bool {
    let head = String::from_utf8_lossy(&bytes[..bytes.len().min(1024)]).to_ascii_lowercase();
    let head = head.trim_start_matches('\u{feff}').trim_start();
    (head.starts_with("<svg")
        || head.starts_with("<?xml")
        || head.starts_with("<!--")
        || head.starts_with("<!doctype svg"))
        && head.contains("<svg")
}

/// Maximum icon download accepted (decompression-bomb guard).
const MAX_ICON_BYTES: usize = 512 * 1024;

/// Stores an icon (sanitized SVG; ICO/PNG/JPEG/GIF/WebP/BMP resized to 64px PNG).
/// Returns `Some(changed)` on success, `None` if the bytes aren't a usable image.
fn store(key: &str, bytes: &[u8]) -> Option<bool> {
    if bytes.len() > MAX_ICON_BYTES {
        return None;
    }
    let (data, ext) = if looks_like_svg(bytes) {
        if bytes.len() > 128 * 1024 {
            return None;
        }
        let text = std::str::from_utf8(bytes).ok()?;
        (crate::cleaner::sanitize_svg(text).into_bytes(), "svg")
    } else {
        let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes))
            .with_guessed_format()
            .ok()?;
        let mut limits = image::Limits::default();
        limits.max_image_width = Some(2048);
        limits.max_image_height = Some(2048);
        limits.max_alloc = Some(16 * 1024 * 1024);
        reader.limits(limits);
        let img = reader.decode().ok()?;
        let img = if img.width() > ICON_PX || img.height() > ICON_PX {
            img.resize(ICON_PX, ICON_PX, image::imageops::FilterType::Triangle)
        } else {
            img
        };
        let mut png = std::io::Cursor::new(Vec::new());
        img.write_to(&mut png, image::ImageFormat::Png).ok()?;
        (png.into_inner(), "png")
    };
    let (dir, already_cached) = {
        let st = state().lock().ok()?;
        (st.dir.clone()?, st.ready.get(key) == Some(&ext))
    };
    let path = dir.join(format!("{key}.{ext}"));
    if already_cached && std::fs::read(&path).is_ok_and(|old| old == data) {
        return Some(false);
    }
    crate::net::atomic_write_private(&path, &data).ok()?;
    let other = if ext == "svg" { "png" } else { "svg" };
    let other_path = dir.join(format!("{key}.{other}"));
    let _ = std::fs::remove_file(&other_path);
    let _ = std::fs::remove_file(dir.join(format!("{key}.none")));
    if let Ok(mut st) = state().lock() {
        st.failed.remove(key);
        st.ready.insert(key.to_string(), ext);
        st.bytes.remove(&other_path);
        st.bytes.insert(path, data);
    }
    Some(true)
}

/// Clears all cached favicons in memory and on disk.
pub fn clear_cache() {
    let mut st = state().lock().unwrap_or_else(|e| e.into_inner());
    st.ready.clear();
    st.failed.clear();
    st.attempted.clear();
    st.bytes.clear();
    if let Some(dir) = &st.dir
        && let Ok(entries) = std::fs::read_dir(dir)
    {
        for e in entries.flatten() {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn url(s: &str) -> Url {
        Url::parse(s).unwrap()
    }

    #[test]
    fn cache_keys_per_service() {
        assert_eq!(
            cache_key(&url("https://WWW.Example.com/a?b")).as_deref(),
            Some("example.com")
        );
        assert_eq!(
            cache_key(&url("https://x.atlassian.net/wiki/spaces/A")).as_deref(),
            Some("x.atlassian.net~wiki")
        );
        assert_eq!(
            cache_key(&url("https://x.atlassian.net/jira/")).as_deref(),
            Some("x.atlassian.net~jira")
        );
        assert_eq!(
            cache_key(&url("https://docs.google.com/spreadsheets/d/1")).as_deref(),
            Some("docs.google.com~spreadsheets")
        );
        assert_eq!(
            cache_key(&url("https://github.com/sassoftware")).as_deref(),
            Some("github.com")
        );
        assert_eq!(
            cache_key(&url("http://localhost:3000/app")).as_deref(),
            Some("localhost_3000")
        );
        assert_eq!(
            cache_key(&url("http://localhost:8080/app")).as_deref(),
            Some("localhost_8080")
        );
        assert_eq!(
            cache_key(&url("https://www.google.com/maps")).as_deref(),
            Some("google.com~maps")
        );
        assert_eq!(cache_key(&url("rust://home")), None);
        assert_eq!(cache_key(&url("file:///C:/x.html")), None);
        assert_eq!(cache_key(&url("https://www./")), None);
        assert_eq!(cache_key(&url("https://con/")), Some("_con".into()));
        let long = format!("https://{}.example.com/", "a".repeat(90));
        assert!(cache_key(&url(&long)).unwrap().len() <= 80);
    }

    #[test]
    fn parses_links_and_picks_the_declared_icon() {
        let html = r#"<head><LINK rel="stylesheet" href="a.css"><link rel=icon href="/fav16.png" sizes="16x16">
            <link rel="mask-icon" href="/mask.svg"><link rel='icon' type='image/png' sizes='32x32' href='/fav32.png?v=1&amp;x=2'/>
            <link rel="apple-touch-icon" href="/touch.png" sizes="180x180"><linkfoo rel=icon href=/no.png></head>"#;
        let links = links_in_html(html);
        assert_eq!(links.len(), 5);
        let page = url("https://a.test/dir/page");
        assert_eq!(
            pick_icon(&links, &page).unwrap().as_str(),
            "https://a.test/fav32.png?v=1&x=2"
        );
        // Raster rel=icon wins over SVG rel=icon; SVG wins when it's the only rel=icon.
        let both = links_in_html(
            r#"<link rel="icon" href="logo.svg" type="image/svg+xml"><link rel="icon" href="icon.png" sizes="32x32">"#,
        );
        assert_eq!(pick_icon(&both, &page).unwrap().as_str(), "https://a.test/dir/icon.png");
        let svg = links_in_html(r#"<link rel="apple-touch-icon" href="t.png"><link rel="icon" href="logo.svg">"#);
        assert_eq!(pick_icon(&svg, &page).unwrap().as_str(), "https://a.test/dir/logo.svg");
        // Inline data:image/* URIs are allowed; non-image data: and javascript:/file: are rejected.
        let data = pick_icon(
            &links_in_html(r#"<link rel="icon" href="data:image/png;base64,AA==">"#),
            &page,
        )
        .unwrap();
        assert_eq!(data.scheme(), "data");
        assert!(
            pick_icon(
                &links_in_html(r#"<link rel="icon" href="data:text/html;base64,AA==">"#),
                &page
            )
            .is_none()
        );
        assert!(pick_icon(&links_in_html(r#"<link rel="icon" href="javascript:alert(1)">"#), &page).is_none());
    }

    #[test]
    fn page_discovery_ignores_sign_in_redirects() {
        let html = br#"<link rel="icon" href="https://cdn.test/app.png">"#;
        let req = url("https://app.example.com/home");
        let Job::Icon {
            url: icon, fallback, ..
        } = page_fetched("k".into(), &req, "https://www.example.com/x", Some(html))
        else {
            panic!()
        };
        assert_eq!(icon.as_str(), "https://cdn.test/app.png");
        assert_eq!(fallback.unwrap().as_str(), "https://app.example.com/favicon.ico");
        let Job::Icon { url: icon, .. } = page_fetched("k".into(), &req, "https://login.other.test/", Some(html))
        else {
            panic!()
        };
        assert_eq!(icon.as_str(), "https://app.example.com/favicon.ico");
        // Same-site login subdomains & login paths are also ignored.
        let Job::Icon { url: icon, .. } = page_fetched("k".into(), &req, "https://login.example.com/", Some(html))
        else {
            panic!()
        };
        assert_eq!(icon.as_str(), "https://app.example.com/favicon.ico");
        let Job::Icon { url: icon, .. } =
            page_fetched("k".into(), &req, "https://app.example.com/sso/callback", Some(html))
        else {
            panic!()
        };
        assert_eq!(icon.as_str(), "https://app.example.com/favicon.ico");
        assert!(same_site(
            &url("https://a.naver.co.kr/"),
            &url("https://www.naver.co.kr/")
        ));
        assert!(!same_site(&url("https://naver.co.kr/"), &url("https://evil.co.kr/")));
        assert!(same_site(
            &url("https://login.example.com/"),
            &url("https://example.com/")
        ));
    }

    #[test]
    fn decodes_data_uris_and_stores_from_webview() {
        let mut png = std::io::Cursor::new(Vec::new());
        image::RgbaImage::from_pixel(16, 16, image::Rgba([20, 100, 220, 255]))
            .write_to(&mut png, image::ImageFormat::Png)
            .unwrap();
        let b64 = crate::screenshot::base64(png.get_ref());
        let data_url = format!("data:image/png;base64,{b64}");
        assert_eq!(decode_data_uri(&data_url).as_deref(), Some(png.get_ref().as_slice()));

        let svg_uri = "data:image/svg+xml,%3Csvg%20xmlns%3D%22http%3A%2F%2Fwww.w3.org%2F2000%2Fsvg%22%3E%3C%2Fsvg%3E";
        let decoded_svg = String::from_utf8(decode_data_uri(svg_uri).unwrap()).unwrap();
        assert!(decoded_svg.contains("<svg"));
        assert!(decode_data_uri("data:text/plain;base64,QQ==").is_none());

        let key_host = format!("wv-icon-{}.test", std::process::id());
        let page_url = format!("https://{key_host}/dashboard");
        assert!(store_from_webview(&page_url, &data_url));
        let cached = cached_icon_url(&page_url).unwrap();
        assert!(cached.ends_with(".png"));
        let path = Url::parse(&cached).unwrap().to_file_path().unwrap();
        let _ = std::fs::remove_file(path);

        // Transparent pure-white dark-mode silhouette (e.g. GitHub's favicon-dark.png) is rejected.
        let mut white_img = image::RgbaImage::new(16, 16);
        for y in 4..12 {
            for x in 4..12 {
                white_img.put_pixel(x, y, image::Rgba([255, 255, 255, 255]));
            }
        }
        let mut white_png = std::io::Cursor::new(Vec::new());
        white_img.write_to(&mut white_png, image::ImageFormat::Png).unwrap();
        let white_url = format!(
            "data:image/png;base64,{}",
            crate::screenshot::base64(white_png.get_ref())
        );
        let dark_key_url = format!("https://white-icon-{}.test/", std::process::id());
        assert!(is_white_silhouette_bytes(white_png.get_ref()));
        assert!(!store_from_webview(&dark_key_url, &white_url));
        assert!(cached_icon_url(&dark_key_url).is_none());
    }

    #[test]
    fn stores_png_and_svg_and_dedupes() {
        let mut png = std::io::Cursor::new(Vec::new());
        image::RgbaImage::from_pixel(128, 128, image::Rgba([10, 20, 30, 255]))
            .write_to(&mut png, image::ImageFormat::Png)
            .unwrap();
        let key = format!("store-test-{}.test", std::process::id());
        assert_eq!(store(&key, png.get_ref()), Some(true));
        assert_eq!(
            store(&key, png.get_ref()),
            Some(false),
            "identical icon is not a change"
        );
        let path = Url::parse(&cached_icon_url(&format!("https://{key}/")).unwrap())
            .unwrap()
            .to_file_path()
            .unwrap();
        let saved = image::open(&path).unwrap();
        assert_eq!((saved.width(), saved.height()), (64, 64));

        let svg = br#"<?xml version="1.0"?><svg xmlns="http://www.w3.org/2000/svg" onload="alert(1)" viewBox="0 0 1 1"><script>alert(2)</script><rect width="1" height="1"/></svg>"#;
        assert_eq!(store(&key, svg), Some(true));
        let svg_url = cached_icon_url(&format!("https://{key}/")).unwrap();
        assert!(svg_url.ends_with(".svg") && !path.exists(), "svg replaces png");
        let svg_path = Url::parse(&svg_url).unwrap().to_file_path().unwrap();
        let saved_svg = std::fs::read_to_string(&svg_path).unwrap();
        assert!(!saved_svg.contains("<script") && !saved_svg.contains("onload") && saved_svg.contains("<rect"));
        let _ = std::fs::remove_file(svg_path);
        assert_eq!(store("bad.test", b"not an image"), None);
        assert!(looks_like_svg(
            br#"<!DOCTYPE svg PUBLIC "-//W3C//DTD SVG 1.1//EN" ""><svg/>"#
        ));
        assert!(!same_site(&url("http://192.168.1.1/"), &url("http://10.0.1.1/")));
    }

    #[test]
    fn failed_guesses_are_not_refetched() {
        let key = format!("fail-test-{}.test", std::process::id());
        let page = format!("https://{key}/");
        let job = begin_fetch(&page).unwrap();
        assert!(matches!(job, Job::Page { .. }));
        assert!(begin_fetch(&page).is_none(), "deduplicated per key");
        assert!(matches!(
            icon_fetched(key.clone(), None, true, None),
            Next::Done { changed: false }
        ));
        assert!(state().lock().unwrap().failed.contains(&key));
        if let Some(dir) = state().lock().unwrap().dir.clone() {
            let _ = std::fs::remove_file(dir.join(format!("{key}.none")));
        }
    }
}
