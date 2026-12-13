//! Page-shaped loading placeholders (see `render_page_skeleton_html`).

use super::THEME_CSS;
use std::fmt::Write;

/// Rough shape of the page being loaded, guessed from its URL, so the placeholder looks like
/// what is coming (a result list, a player, a card grid or an article) instead of one fixed page.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SkeletonKind {
    Article,
    Search,
    Video,
    Grid,
}

pub fn skeleton_kind(url: &str) -> SkeletonKind {
    let Ok(u) = url::Url::parse(url) else {
        return SkeletonKind::Article;
    };
    let host = u
        .host_str()
        .unwrap_or("")
        .trim_start_matches("www.")
        .trim_start_matches("m.");
    let path = u.path();
    let has_q = u
        .query_pairs()
        .any(|(k, _)| matches!(&*k, "q" | "query" | "search_query" | "wd" | "p"));
    if (host.ends_with("youtube.com") && (path.starts_with("/watch") || path.starts_with("/shorts/")))
        || host == "youtu.be"
        || (host.ends_with("vimeo.com") && path.len() > 1)
        || (host == "tv.naver.com" && path.starts_with("/v/"))
    {
        SkeletonKind::Video
    } else if path.contains("/search") || path.starts_with("/results") || host.starts_with("search.") || has_q {
        SkeletonKind::Search
    } else if path == "/" || path.is_empty() || path.starts_with("/feed") || path.starts_with("/@") {
        SkeletonKind::Grid
    } else {
        SkeletonKind::Article
    }
}

/// Cache key for the skeleton of `url`: same kind on the same host → same picture.
pub fn page_skeleton_key(url: &str) -> u64 {
    let host = url::Url::parse(url)
        .ok()
        .and_then(|u| u.host_str().map(str::to_string))
        .unwrap_or_default();
    fnv(&host) ^ (skeleton_kind(url) as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15)
}

fn fnv(s: &str) -> u64 {
    s.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| {
        (h ^ b as u64).wrapping_mul(0x100_0000_01b3)
    })
}

/// Neutral page placeholder painted while a page loads into an empty content area, shaped by
/// [`skeleton_kind`] and varied per host (line lengths, hero image).
/// `animated`: Clean-mode loads fade it in after 120 ms (fast loads never flash it) and a soft
/// shimmer sweeps across it. The static variant is painted once under a WebView that hasn't drawn
/// yet: the child window clips our surface there, so it can't animate, and it must be visible from
/// the first frame.
pub fn render_page_skeleton_html(animated: bool, url: &str) -> String {
    let mut seed = page_skeleton_key(url) | 1;
    // xorshift: deterministic per host, so reloading a site shows the same placeholder.
    let mut rnd = move |lo: u32, hi: u32| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        lo + (seed % u64::from(hi - lo + 1)) as u32
    };
    let mut h = String::with_capacity(8192);
    h.push_str("<!DOCTYPE html><html><head><meta charset=\"utf-8\"><style>");
    h.push_str(THEME_CSS);
    h.push_str(
        r#"
:root { --sk: var(--surface-3); --sk-2: var(--surface-2); --sk-shine: rgba(255,255,255,0.55); }
@media (prefers-color-scheme: dark) { :root { --sk-shine: rgba(255,255,255,0.045); } }
@keyframes rb-shine { from { transform: translateX(-60%); } to { transform: translateX(160%); } }
html, body { width: 100%; height: 100%; overflow: hidden; background: var(--surface); }
body { position: relative; }
.shine {
  position: absolute; top: 0; left: 0; width: 60%; height: 100%; pointer-events: none;
  background: linear-gradient(100deg, transparent 0%, var(--sk-shine) 50%, transparent 100%);
  animation: rb-shine 1.6s cubic-bezier(0.4, 0, 0.2, 1) 300ms infinite;
}
.sk { animation: rb-fade 180ms ease-out 120ms both; }
.b { border-radius: 6px; background: var(--sk); flex-shrink: 0; }
.c { border-radius: 50%; background: var(--sk); flex-shrink: 0; }
.p { border-radius: 999px; background: var(--sk); flex-shrink: 0; }
.row { display: flex; align-items: center; gap: 10px; }
.col { display: flex; flex-direction: column; gap: 8px; min-width: 0; }
.grow { flex: 1 1 0; min-width: 0; }
.nav { display: flex; align-items: center; gap: 14px; height: 56px; padding: 0 28px; border-bottom: 1px solid var(--divider); }
.ratio { position: relative; width: 100%; height: 0; padding-top: 56.25%; border-radius: 12px; background: var(--sk); }
.l { height: 12px; }
.wrap { margin: 0 auto; padding: 32px; display: flex; flex-direction: column; gap: 14px; }
.card { flex: 1 1 260px; max-width: 420px; display: flex; flex-direction: column; gap: 10px; }
</style>"#,
    );
    if !animated {
        h.push_str("<style>.sk { animation: none !important; }</style>");
    }
    h.push_str("</head><body><div class=\"sk\">");
    let kind = skeleton_kind(url);
    // Site header: logo, (search box), nav links.
    let _ = write!(
        h,
        r#"<div class="nav"><div class="c" style="width:28px;height:28px"></div><div class="b" style="width:{}px;height:14px"></div>"#,
        rnd(70, 120)
    );
    if kind == SkeletonKind::Search || kind == SkeletonKind::Video || kind == SkeletonKind::Grid {
        h.push_str(r#"<div class="grow"></div><div class="p" style="width:44%;max-width:560px;height:38px"></div><div class="grow"></div>"#);
    } else {
        h.push_str(r#"<div class="grow"></div>"#);
        for _ in 0..rnd(3, 5) {
            let _ = write!(
                h,
                r#"<div class="b" style="width:{}px;height:10px"></div>"#,
                rnd(44, 72)
            );
        }
    }
    h.push_str(r#"<div class="c" style="width:30px;height:30px"></div></div>"#);
    let line = |h: &mut String, w: u32| {
        let _ = write!(h, r#"<div class="b l" style="width:{w}%"></div>"#);
    };
    match kind {
        SkeletonKind::Search => {
            h.push_str(r#"<div class="wrap" style="max-width:720px;margin:0;padding-left:max(32px, 12%)"><div class="row" style="gap:18px;margin-bottom:10px">"#);
            for _ in 0..5 {
                let _ = write!(
                    h,
                    r#"<div class="b" style="width:{}px;height:10px"></div>"#,
                    rnd(36, 60)
                );
            }
            h.push_str("</div>");
            for _ in 0..6 {
                let _ = write!(
                    h,
                    r#"<div class="col" style="gap:9px;margin-bottom:16px"><div class="row"><div class="c" style="width:22px;height:22px"></div><div class="col" style="gap:5px"><div class="b" style="width:{}px;height:9px"></div><div class="b" style="width:{}px;height:8px;background:var(--sk-2)"></div></div></div><div class="b" style="width:{}%;height:17px"></div>"#,
                    rnd(80, 140),
                    rnd(140, 260),
                    rnd(48, 82)
                );
                line(&mut h, rnd(88, 100));
                line(&mut h, rnd(40, 75));
                h.push_str("</div>");
            }
            h.push_str("</div>");
        }
        SkeletonKind::Video => {
            h.push_str(r#"<div class="wrap" style="max-width:1400px;flex-direction:row;flex-wrap:wrap;gap:24px;align-items:flex-start"><div class="col grow" style="flex-basis:560px;gap:12px"><div class="ratio"></div>"#);
            let _ = write!(
                h,
                r#"<div class="b" style="width:{}%;height:20px;margin-top:4px"></div>"#,
                rnd(55, 85)
            );
            h.push_str(r#"<div class="row"><div class="c" style="width:40px;height:40px"></div><div class="col" style="gap:6px"><div class="b" style="width:120px;height:12px"></div><div class="b" style="width:80px;height:9px;background:var(--sk-2)"></div></div><div class="p" style="width:84px;height:34px;margin-left:8px"></div><div class="grow"></div><div class="p" style="width:120px;height:34px"></div><div class="p" style="width:70px;height:34px"></div></div>"#);
            h.push_str(r#"<div class="b" style="width:100%;height:88px;border-radius:12px;background:var(--sk-2)"></div></div><div class="col" style="flex:0 1 380px;gap:12px">"#);
            for _ in 0..8 {
                let _ = write!(
                    h,
                    r#"<div class="row" style="align-items:flex-start"><div class="b" style="width:160px;height:90px;border-radius:8px"></div><div class="col grow" style="gap:7px;padding-top:2px"><div class="b" style="width:{}%;height:12px"></div><div class="b" style="width:{}%;height:12px"></div><div class="b" style="width:{}%;height:9px;background:var(--sk-2)"></div></div></div>"#,
                    rnd(80, 98),
                    rnd(40, 70),
                    rnd(35, 55)
                );
            }
            h.push_str("</div></div>");
        }
        SkeletonKind::Grid => {
            h.push_str(
                r#"<div class="wrap" style="max-width:1500px"><div class="row" style="gap:10px;margin-bottom:6px">"#,
            );
            for _ in 0..rnd(5, 8) {
                let _ = write!(
                    h,
                    r#"<div class="p" style="width:{}px;height:30px"></div>"#,
                    rnd(56, 96)
                );
            }
            h.push_str(r#"</div><div class="row" style="flex-wrap:wrap;align-items:flex-start;gap:28px 18px">"#);
            for _ in 0..12 {
                let _ = write!(
                    h,
                    r#"<div class="card"><div class="ratio"></div><div class="row" style="align-items:flex-start"><div class="c" style="width:34px;height:34px"></div><div class="col grow" style="gap:7px;padding-top:2px"><div class="b" style="width:{}%;height:12px"></div><div class="b" style="width:{}%;height:12px"></div><div class="b" style="width:{}%;height:9px;background:var(--sk-2)"></div></div></div></div>"#,
                    rnd(82, 98),
                    rnd(45, 75),
                    rnd(30, 55)
                );
            }
            h.push_str("</div></div>");
        }
        SkeletonKind::Article => {
            h.push_str(r#"<div class="wrap" style="max-width:740px;padding-top:44px">"#);
            let _ = write!(
                h,
                r#"<div class="b" style="width:{}px;height:11px;background:var(--sk-2)"></div>"#,
                rnd(60, 110)
            );
            let _ = write!(h, r#"<div class="b" style="width:{}%;height:30px"></div>"#, rnd(70, 96));
            if rnd(0, 1) == 1 {
                let _ = write!(h, r#"<div class="b" style="width:{}%;height:30px"></div>"#, rnd(30, 60));
            }
            let _ = write!(
                h,
                r#"<div class="row" style="margin:6px 0 10px"><div class="c" style="width:36px;height:36px"></div><div class="col" style="gap:6px"><div class="b" style="width:{}px;height:11px"></div><div class="b" style="width:{}px;height:9px;background:var(--sk-2)"></div></div></div>"#,
                rnd(90, 140),
                rnd(110, 170)
            );
            if rnd(0, 2) > 0 {
                h.push_str(r#"<div class="ratio" style="margin-bottom:12px"></div>"#);
            }
            for p in 0..3 {
                let n = rnd(3, 5);
                for i in 0..n {
                    line(&mut h, if i + 1 == n { rnd(35, 75) } else { rnd(90, 100) });
                }
                if p < 2 {
                    h.push_str(r#"<div style="height:12px"></div>"#);
                }
            }
            h.push_str("</div>");
        }
    }
    h.push_str(if animated {
        "</div><div class=\"shine\"></div></body></html>"
    } else {
        "</div></body></html>"
    });
    crate::i18n::localize(&h)
}
