use blitz_html::HtmlDocument;
use blitz_traits::net::{AbortController, Request};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TabGroupColor {
    #[default]
    Blue,
    Green,
    Amber,
    Red,
    Purple,
    Slate,
}

impl TabGroupColor {
    pub const ALL: [TabGroupColor; 6] = [
        TabGroupColor::Blue,
        TabGroupColor::Green,
        TabGroupColor::Amber,
        TabGroupColor::Red,
        TabGroupColor::Purple,
        TabGroupColor::Slate,
    ];

    pub fn css_key(self) -> &'static str {
        match self {
            TabGroupColor::Blue => "blue",
            TabGroupColor::Green => "green",
            TabGroupColor::Amber => "amber",
            TabGroupColor::Red => "red",
            TabGroupColor::Purple => "purple",
            TabGroupColor::Slate => "slate",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        match key {
            "blue" => Some(TabGroupColor::Blue),
            "green" => Some(TabGroupColor::Green),
            "amber" => Some(TabGroupColor::Amber),
            "red" => Some(TabGroupColor::Red),
            "purple" => Some(TabGroupColor::Purple),
            "slate" => Some(TabGroupColor::Slate),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TabGroup {
    pub id: u64,
    pub name: String,
    pub color: TabGroupColor,
    pub collapsed: bool,
}

/// Drops any group that no longer owns a tab.
pub fn prune_empty_groups(groups: &mut Vec<TabGroup>, tabs: &[Tab]) {
    groups.retain(|g| tabs.iter().any(|t| !t.pinned && t.group_id == Some(g.id)));
}

/// Moves tabs of the same group together right after the pinned section while preserving
/// relative order within each group and among ungrouped tabs.
pub fn ensure_groups_contiguous(tabs: &mut [Tab], groups: &[TabGroup]) {
    let pinned_end = tabs.iter().take_while(|t| t.pinned).count();
    let tail = &mut tabs[pinned_end..];
    if tail.len() <= 1 || groups.is_empty() {
        return;
    }
    let mut order: Vec<usize> = Vec::with_capacity(tail.len());
    let mut emitted_groups: Vec<u64> = Vec::new();
    for i in 0..tail.len() {
        match tail[i].group_id {
            Some(gid) if groups.iter().any(|g| g.id == gid) => {
                if !emitted_groups.contains(&gid) {
                    emitted_groups.push(gid);
                    for (j, t) in tail.iter().enumerate() {
                        if t.group_id == Some(gid) {
                            order.push(j);
                        }
                    }
                }
            }
            _ => order.push(i),
        }
    }
    // Stable permutation in place via a temporary index cycle.
    let mut pos: Vec<usize> = (0..tail.len()).collect();
    for (dest, &want) in order.iter().enumerate() {
        let src = pos.iter().position(|&p| p == want).unwrap_or(dest);
        if src != dest {
            tail.swap(dest, src);
            pos.swap(dest, src);
        }
    }
}

#[derive(Debug, Clone)]
pub struct HistoryEntry {
    pub url: String,
    pub scroll_y: f64,
    pub js_mode: bool,
    pub force_blitz: bool,
}

pub struct Tab {
    pub id: u64,
    pub load_seq: u64,
    pub title: String,
    pub url: String,
    pub scroll_y: f64,
    pub is_loading: bool,
    pub reader_mode: bool,
    pub js_mode: bool,
    pub force_blitz: bool,
    /// Page zoom, kept on the tab so it survives unload/reload.
    pub zoom: f32,
    /// Showing a disk-cached copy while the fresh page is fetched in the background.
    pub revalidating: bool,
    /// Pending non-GET navigation (form POST) consumed by the next load.
    pub pending_request: Option<Request>,
    pub history_back: Vec<HistoryEntry>,
    pub history_forward: Vec<HistoryEntry>,
    pub abort_controller: Option<AbortController>,
    /// Only the active tab holds a live `HtmlDocument`.
    /// Inactive tabs drop their DOM/layout/images immediately to minimize RAM.
    pub doc: Option<HtmlDocument>,
    /// Retained only while this tab is active (for instant Reader Mode toggle).
    pub raw_html: Option<Arc<str>>,
    /// Translated copy of `raw_html` while page translation is on (display only; never cached).
    pub translated: Option<Arc<str>>,
    /// URL known to be a PDF even though its path doesn't say so (detected from the response).
    pub pdf_hint: Option<String>,
    /// URL being shown in the pdf.js annotator; only valid while it equals `url`.
    pub pdf_editor: Option<String>,
    /// True while `doc` is the built-in `rust://error` page (allows its `rust://open-js` button).
    pub is_error_page: bool,
    /// The JS-mode page is using the camera/mic or playing audible media (video call, music):
    /// its WebView must never be suspended or evicted while parked, or the call drops.
    pub media_active: bool,
    /// The JS-mode page's text is translated (`translate::WEB_TOGGLE_JS`). Shared with the
    /// WebView's right-click menu, which labels its item "translate" / "show original".
    pub web_translated: Arc<std::sync::atomic::AtomicBool>,
    /// Pinned tab: stays leftmost, compact icon-only width, protected from close-others/right.
    pub pinned: bool,
    /// Tab-level mute toggle (JS-mode `<video>`/`<audio>`).
    pub muted: bool,
    /// Optional color tab group id (`None` for ungrouped or pinned tabs).
    pub group_id: Option<u64>,
}

impl Tab {
    pub fn new(id: u64, url: String) -> Self {
        Self {
            id,
            load_seq: 0,
            title: short_title_for_url(&url),
            url,
            scroll_y: 0.0,
            is_loading: false,
            reader_mode: false,
            js_mode: false,
            force_blitz: false,
            zoom: 1.0,
            revalidating: false,
            pending_request: None,
            history_back: Vec::new(),
            history_forward: Vec::new(),
            abort_controller: None,
            doc: None,
            raw_html: None,
            translated: None,
            pdf_hint: None,
            pdf_editor: None,
            is_error_page: false,
            media_active: false,
            web_translated: Arc::default(),
            pinned: false,
            muted: false,
            group_id: None,
        }
    }

    pub fn cancel_inflight(&mut self) {
        self.load_seq = self.load_seq.wrapping_add(1);
        if let Some(ctrl) = self.abort_controller.take() {
            ctrl.abort();
        }
        self.is_loading = false;
        self.revalidating = false;
        self.pending_request = None;
    }

    /// Release DOM, layout trees, and raw HTML when this tab becomes inactive.
    /// Returns `true` if a live document was actually dropped.
    pub fn unload(&mut self) -> bool {
        let had_doc = self.doc.is_some();
        if let Some(doc) = &self.doc {
            self.scroll_y = doc.viewport_scroll().y;
        }
        self.cancel_inflight();
        self.doc = None;
        self.raw_html = None;
        self.translated = None;
        self.is_error_page = false;
        had_doc
    }

    /// HTML to rebuild the document from: the translation when active, else the original.
    pub fn shown_html(&self) -> Option<Arc<str>> {
        self.translated.clone().or_else(|| self.raw_html.clone())
    }

    /// A PDF shown by WebView2 (always in the pdf.js annotator).
    pub fn is_pdf(&self) -> bool {
        self.js_mode && (crate::pdfjs::is_pdf_url(&self.url) || self.pdf_hint.as_deref() == Some(&self.url))
    }

    /// Showing this tab's PDF in the pdf.js annotator (always true for PDF tabs).
    pub fn editing_pdf(&self) -> bool {
        self.pdf_editor.as_deref() == Some(&self.url)
    }

    pub fn is_loaded(&self) -> bool {
        self.doc.is_some()
    }
}

pub fn short_title_for_url(url: &str) -> String {
    match url {
        "rust://home" => tr!("새 탭").to_string(),
        u if u.starts_with("rust://welcome") => tr!("환영합니다").to_string(),
        u if u.starts_with("rust://bookmarks") => tr!("북마크").to_string(),
        u if u.starts_with("rust://history") => tr!("방문 기록").to_string(),
        _ => url
            .strip_prefix("https://")
            .or_else(|| url.strip_prefix("http://"))
            .unwrap_or(url)
            .split('/')
            .next()
            .filter(|s| !s.is_empty())
            .unwrap_or(url)
            .to_string(),
    }
}

#[derive(Clone)]
pub struct CachedPage {
    pub url: String,
    pub raw_html: Arc<str>,
}

/// Small bounded LRU cache of raw HTML strings so tab switching & Back/Forward
/// stay instant without keeping parsed DOM/layout/image memory allocated.
pub struct HtmlCache {
    entries: VecDeque<CachedPage>,
    max_entries: usize,
    max_total_bytes: usize,
}

impl HtmlCache {
    pub fn new(max_entries: usize, max_total_bytes: usize) -> Self {
        Self {
            entries: VecDeque::with_capacity(max_entries),
            max_entries,
            max_total_bytes,
        }
    }

    pub fn get(&mut self, url: &str) -> Option<CachedPage> {
        let pos = self.entries.iter().position(|e| e.url == url)?;
        let item = self.entries.remove(pos)?;
        self.entries.push_back(item.clone());
        Some(item)
    }

    pub fn insert(&mut self, url: String, raw_html: Arc<str>) {
        if raw_html.len() > self.max_total_bytes / 2 {
            return;
        }
        if let Some(pos) = self.entries.iter().position(|e| e.url == url) {
            self.entries.remove(pos);
        }
        self.entries.push_back(CachedPage { url, raw_html });
        while self.entries.len() > self.max_entries || self.total_bytes() > self.max_total_bytes {
            self.entries.pop_front();
        }
    }

    pub fn remove(&mut self, url: &str) {
        if let Some(pos) = self.entries.iter().position(|e| e.url == url) {
            self.entries.remove(pos);
        }
    }

    pub fn clear(&mut self) {
        self.entries.clear();
    }

    fn total_bytes(&self) -> usize {
        self.entries.iter().map(|e| e.raw_html.len() + e.url.len()).sum()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn html_cache_evicts_oldest_by_entry_and_bytes() {
        let mut cache = HtmlCache::new(2, 100);
        cache.insert("https://a.test".into(), Arc::from("1234"));
        cache.insert("https://b.test".into(), Arc::from("5678"));
        assert!(cache.get("https://a.test").is_some());
        assert!(cache.get("https://b.test").is_some());

        cache.insert("https://c.test".into(), Arc::from("9012"));
        assert!(cache.get("https://a.test").is_none());
        assert!(cache.get("https://c.test").is_some());
    }

    #[test]
    fn groups_stay_contiguous_and_prune_when_empty() {
        let mut t1 = Tab::new(1, "https://1.test".into());
        let t2 = Tab::new(2, "https://2.test".into());
        let mut t3 = Tab::new(3, "https://3.test".into());
        t1.group_id = Some(10);
        t3.group_id = Some(10);
        let mut tabs = vec![t1, t2, t3];
        let mut groups = vec![
            TabGroup {
                id: 10,
                name: "Work".into(),
                color: TabGroupColor::Blue,
                collapsed: false,
            },
            TabGroup {
                id: 20,
                name: "Empty".into(),
                color: TabGroupColor::Red,
                collapsed: false,
            },
        ];
        ensure_groups_contiguous(&mut tabs, &groups);
        let ids: Vec<u64> = tabs.iter().map(|t| t.id).collect();
        assert_eq!(ids, vec![1, 3, 2]);
        prune_empty_groups(&mut groups, &tabs);
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].id, 10);
    }
}
