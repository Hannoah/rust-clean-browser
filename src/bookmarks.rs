use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BookmarkItem {
    pub title: String,
    pub url: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub note: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BookmarkFolder {
    pub title: String,
    pub children: Vec<BookmarkNode>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum BookmarkNode {
    Url(BookmarkItem),
    Folder(BookmarkFolder),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BookmarkRootKind {
    Bar,
    Other,
    Custom,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct BookmarkStore {
    pub source_label: String,
    pub bar: Vec<BookmarkNode>,
    pub other: Vec<BookmarkNode>,
    pub custom: Vec<BookmarkItem>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(untagged)]
enum PersistedBookmarks {
    Tree {
        #[serde(default)]
        source_label: String,
        #[serde(default)]
        bar: Vec<BookmarkNode>,
        #[serde(default)]
        other: Vec<BookmarkNode>,
        #[serde(default)]
        custom: Vec<BookmarkItem>,
    },
    LegacyCustom(Vec<BookmarkItem>),
}

#[derive(Debug, Deserialize)]
struct ChromeBookmarksFile {
    roots: ChromeRoots,
}

#[derive(Debug, Deserialize)]
struct ChromeRoots {
    bookmark_bar: Option<ChromeNode>,
    other: Option<ChromeNode>,
    synced: Option<ChromeNode>,
}

#[derive(Debug, Deserialize)]
struct ChromeNode {
    #[serde(default)]
    name: String,
    #[serde(rename = "type", default)]
    node_type: String,
    url: Option<String>,
    #[serde(default)]
    children: Vec<ChromeNode>,
}

impl BookmarkStore {
    pub fn load() -> Self {
        Self::load_inner(true)
    }

    /// Loads saved bookmarks without touching other browsers: used on first run
    /// so the welcome page can ask before importing anything.
    pub fn load_without_auto_import() -> Self {
        Self::load_inner(false)
    }

    fn load_inner(auto_import: bool) -> Self {
        if let Some(loaded) = Self::load_persisted_file() {
            match loaded {
                PersistedBookmarks::Tree {
                    source_label,
                    bar,
                    other,
                    custom,
                } if !bar.is_empty() || !other.is_empty() || crate::bookmark_sync::load().is_some() => {
                    return Self {
                        source_label: if source_label.is_empty() {
                            "Chrome".to_string()
                        } else {
                            source_label
                        },
                        bar,
                        other,
                        custom,
                    };
                }
                PersistedBookmarks::Tree { custom, .. } | PersistedBookmarks::LegacyCustom(custom) => {
                    let mut store = Self {
                        source_label: "Empty".to_string(),
                        bar: Vec::new(),
                        other: Vec::new(),
                        custom,
                    };
                    if auto_import && crate::bookmark_sync::load().is_none() {
                        let _ = store.import_from_chrome();
                    }
                    return store;
                }
            }
        }
        let mut store = Self {
            source_label: "Empty".to_string(),
            bar: Vec::new(),
            other: Vec::new(),
            custom: Vec::new(),
        };
        if auto_import {
            let _ = store.import_from_chrome();
        }
        store
    }

    /// `true` once the user has their own `bookmarks.json` (imported or added before).
    pub fn has_personal_bookmarks() -> bool {
        Self::custom_file_path().is_some_and(|p| p.is_file())
    }

    pub fn import_from_chrome(&mut self) -> Result<usize, String> {
        let candidates = find_chrome_bookmark_files();
        for (profile_label, path) in candidates {
            if let Ok((mut bar, mut other)) = parse_chrome_bookmarks(&path) {
                let total = count_urls(&bar) + count_urls(&other);
                if total > 0 || self.bar.is_empty() {
                    merge_extra_urls(&self.bar, &mut bar);
                    merge_extra_urls(&self.other, &mut other);
                    self.commit(|next| {
                        next.bar = bar;
                        next.other = other;
                        next.source_label = format!("Chrome ({profile_label})");
                        Ok(())
                    })?;
                    if total > 0 {
                        return Ok(total);
                    }
                }
            }
        }
        Err(tr!("Chrome 북마크 파일을 찾지 못했습니다.").to_string())
    }

    /// Imports one chosen browser bookmark file (first-run welcome page).
    pub fn import_from_path(&mut self, path: &Path, label: &str) -> Result<usize, String> {
        let (mut bar, mut other) =
            parse_chrome_bookmarks(path).map_err(|_| tr!("{label} 북마크를 읽지 못했습니다.", label = label))?;
        let total = count_urls(&bar) + count_urls(&other);
        if total == 0 {
            return Err(tr!("{label}에 가져올 북마크가 없습니다.", label = label));
        }
        merge_extra_urls(&self.bar, &mut bar);
        merge_extra_urls(&self.other, &mut other);
        self.commit(|next| {
            next.bar = bar;
            next.other = other;
            next.source_label = label.to_string();
            Ok(())
        })?;
        Ok(total)
    }

    pub fn total_count(&self) -> usize {
        count_urls(&self.bar) + count_urls(&self.other) + self.custom.len()
    }

    /// Borrows the folder contents instead of cloning the whole bookmark tree.
    pub fn resolve_folder(&self, kind: BookmarkRootKind, path: &[usize]) -> Option<(String, Cow<'_, [BookmarkNode]>)> {
        let (root_title, mut cur): (&str, Cow<'_, [BookmarkNode]>) = match kind {
            BookmarkRootKind::Bar => (tr!("북마크바"), Cow::Borrowed(&self.bar[..])),
            BookmarkRootKind::Other => (tr!("기타 북마크"), Cow::Borrowed(&self.other[..])),
            BookmarkRootKind::Custom => (
                tr!("이 브라우저에서 추가"),
                Cow::Owned(self.custom.iter().cloned().map(BookmarkNode::Url).collect()),
            ),
        };
        let mut cur_title = root_title.to_string();
        for &idx in path {
            let next = match cur.get(idx) {
                Some(BookmarkNode::Folder(folder)) => folder,
                _ => return None,
            };
            cur_title = next.title.clone();
            // Folders only exist under the borrowed Bar/Other roots.
            cur = match cur {
                Cow::Borrowed(nodes) => match &nodes[idx] {
                    BookmarkNode::Folder(f) => Cow::Borrowed(&f.children[..]),
                    _ => unreachable!(),
                },
                Cow::Owned(_) => return None,
            };
        }
        Some((cur_title, cur))
    }

    pub fn search(&self, query: &str) -> Vec<BookmarkItem> {
        let q = query.trim().to_lowercase();
        let mut out: Vec<BookmarkItem> = self.custom.iter().filter(|i| item_matches(i, &q)).cloned().collect();
        collect_matching(&self.bar, &q, &mut out);
        collect_matching(&self.other, &q, &mut out);
        out
    }

    pub fn contains_url(&self, url: &str) -> bool {
        self.custom.iter().any(|b| b.url == url)
            || tree_contains_url(&self.bar, url)
            || tree_contains_url(&self.other, url)
    }

    pub fn remove_url(&mut self, url: &str) -> Result<bool, String> {
        self.commit(|next| {
            let before = next.custom.len();
            next.custom.retain(|b| b.url != url);
            let removed = (next.custom.len() != before)
                | remove_url_from_tree(&mut next.bar, url)
                | remove_url_from_tree(&mut next.other, url);
            Ok(removed)
        })
    }

    /// Returns `(title, Some(url))` for a bookmark URL or `(title, None)` for a folder.
    pub fn peek_spec(&self, spec: &str) -> Option<(String, Option<String>)> {
        let (kind, path) = parse_folder_spec(spec);
        if path.is_empty() {
            return None;
        }
        match kind {
            BookmarkRootKind::Custom => {
                if path.len() != 1 {
                    return None;
                }
                self.custom.get(path[0]).map(|b| (b.title.clone(), Some(b.url.clone())))
            }
            BookmarkRootKind::Bar | BookmarkRootKind::Other => {
                let (parent, idx) = (&path[..path.len() - 1], path[path.len() - 1]);
                let (_, nodes) = self.resolve_folder(kind, parent)?;
                match nodes.get(idx)? {
                    BookmarkNode::Url(item) => Some((item.title.clone(), Some(item.url.clone()))),
                    BookmarkNode::Folder(folder) => Some((folder.title.clone(), None)),
                }
            }
        }
    }

    /// Returns the note/comment for a URL bookmark identified by `spec`.
    pub fn peek_note_spec(&self, spec: &str) -> String {
        let (kind, path) = parse_folder_spec(spec);
        if path.is_empty() {
            return String::new();
        }
        match kind {
            BookmarkRootKind::Custom if path.len() == 1 => {
                self.custom.get(path[0]).map(|b| b.note.clone()).unwrap_or_default()
            }
            BookmarkRootKind::Bar | BookmarkRootKind::Other => {
                let (parent, idx) = (&path[..path.len() - 1], path[path.len() - 1]);
                self.resolve_folder(kind, parent)
                    .and_then(|(_, nodes)| match nodes.get(idx)? {
                        BookmarkNode::Url(item) => Some(item.note.clone()),
                        BookmarkNode::Folder(_) => None,
                    })
                    .unwrap_or_default()
            }
            _ => String::new(),
        }
    }

    /// Adds a bookmark (or updates title/note if the URL already exists). Returns `true` if newly added.
    pub fn add_or_update(&mut self, title: &str, url: &str, note: &str) -> Result<bool, String> {
        let trimmed = url.trim();
        let normalized = if !trimmed.is_empty() && !trimmed.contains("://") {
            format!("https://{trimmed}")
        } else {
            trimmed.to_string()
        };
        if !is_allowed_bookmark_url(&normalized) {
            return Err(tr!("허용되지 않은 북마크 주소 형식입니다.").to_string());
        }
        let clean_title = if title.trim().is_empty() {
            normalized.clone()
        } else {
            title.trim().to_string()
        };
        let clean_note = note.trim().to_string();
        self.commit(|next| {
            if let Some(item) = next.custom.iter_mut().find(|b| b.url == normalized) {
                item.title = clean_title;
                if !clean_note.is_empty() {
                    item.note = clean_note;
                }
                return Ok(false);
            }
            if update_url_in_tree(&mut next.bar, &normalized, Some(&clean_title), Some(&clean_note))
                || update_url_in_tree(&mut next.other, &normalized, Some(&clean_title), Some(&clean_note))
            {
                return Ok(false);
            }
            let item = BookmarkItem {
                title: clean_title,
                url: normalized,
                note: clean_note,
            };
            if next.bar.is_empty() {
                next.custom.push(item);
            } else {
                next.bar.push(BookmarkNode::Url(item));
            }
            Ok(true)
        })
    }

    /// Updates a bookmark's title and/or note by URL. Returns `true` if found.
    pub fn update_by_url(
        &mut self,
        url: &str,
        new_title: Option<&str>,
        new_note: Option<&str>,
    ) -> Result<bool, String> {
        let target = url.trim();
        let title_opt = new_title.map(|t| t.trim()).filter(|t| !t.is_empty());
        let note_opt = new_note.map(|n| n.trim());
        self.commit(|next| {
            if let Some(item) = next.custom.iter_mut().find(|b| b.url == target) {
                if let Some(t) = title_opt {
                    item.title = t.to_string();
                }
                if let Some(n) = note_opt {
                    item.note = n.to_string();
                }
                return Ok(true);
            }
            Ok(update_url_in_tree(&mut next.bar, target, title_opt, note_opt)
                || update_url_in_tree(&mut next.other, target, title_opt, note_opt))
        })
    }

    /// Updates a bookmark URL (title, optional URL, and optional note) or renames a folder identified by `spec`.
    pub fn update_spec(&mut self, spec: &str, new_title: &str, new_url: Option<&str>) -> Result<(), String> {
        self.update_spec_with_note(spec, new_title, new_url, None)
    }

    pub fn update_spec_with_note(
        &mut self,
        spec: &str,
        new_title: &str,
        new_url: Option<&str>,
        new_note: Option<&str>,
    ) -> Result<(), String> {
        self.commit(|next| next.update_spec_in_memory_with_note(spec, new_title, new_url, new_note))
    }

    #[cfg(test)]
    pub fn update_spec_in_memory(&mut self, spec: &str, new_title: &str, new_url: Option<&str>) -> Result<(), String> {
        self.update_spec_in_memory_with_note(spec, new_title, new_url, None)
    }

    pub fn update_spec_in_memory_with_note(
        &mut self,
        spec: &str,
        new_title: &str,
        new_url: Option<&str>,
        new_note: Option<&str>,
    ) -> Result<(), String> {
        let (kind, path) = parse_folder_spec(spec);
        if path.is_empty() {
            return Err(tr!("북마크를 찾을 수 없습니다.").to_string());
        }
        match kind {
            BookmarkRootKind::Custom => {
                if path.len() != 1 || path[0] >= self.custom.len() {
                    return Err(tr!("북마크를 찾을 수 없습니다.").to_string());
                }
                let item = &mut self.custom[path[0]];
                apply_url_update(item, new_title, new_url, new_note)
            }
            BookmarkRootKind::Bar | BookmarkRootKind::Other => {
                let (parent, idx) = (&path[..path.len() - 1], path[path.len() - 1]);
                let root = if kind == BookmarkRootKind::Bar {
                    &mut self.bar
                } else {
                    &mut self.other
                };
                let list = folder_children_mut(root, parent)?;
                let Some(node) = list.get_mut(idx) else {
                    return Err(tr!("북마크 인덱스가 범위를 벗어났습니다.").to_string());
                };
                match node {
                    BookmarkNode::Url(item) => apply_url_update(item, new_title, new_url, new_note),
                    BookmarkNode::Folder(folder) => {
                        let t = new_title.trim();
                        if t.is_empty() {
                            return Err(tr!("이름을 입력하세요.").to_string());
                        }
                        folder.title = t.to_string();
                        Ok(())
                    }
                }
            }
        }
    }

    /// Creates a new empty folder under `parent_spec` (`"bar"`, `"bar-0"`, `"other"`, etc.).
    pub fn add_folder(&mut self, parent_spec: &str, title: &str) -> Result<(), String> {
        self.commit(|next| next.add_folder_in_memory(parent_spec, title))
    }

    pub fn add_folder_in_memory(&mut self, parent_spec: &str, title: &str) -> Result<(), String> {
        let t = title.trim();
        if t.is_empty() {
            return Err(tr!("이름을 입력하세요.").to_string());
        }
        let (kind, path) = parse_folder_spec(parent_spec);
        let root = match kind {
            BookmarkRootKind::Custom => return Err(tr!("잘못된 대상 폴더입니다.").to_string()),
            BookmarkRootKind::Bar => &mut self.bar,
            BookmarkRootKind::Other => &mut self.other,
        };
        let list = folder_children_mut(root, &path)?;
        list.push(BookmarkNode::Folder(BookmarkFolder {
            title: t.to_string(),
            children: Vec::new(),
        }));
        Ok(())
    }

    /// Removes a bookmark URL or folder identified by spec (`"custom-0"`, `"bar-1"`, `"bar-1-0"`, `"other-0"`).
    /// Returns the removed node's title.
    pub fn remove_spec(&mut self, spec: &str) -> Result<String, String> {
        self.commit(|next| next.remove_spec_in_memory(spec))
    }

    pub fn remove_spec_in_memory(&mut self, spec: &str) -> Result<String, String> {
        let (kind, path) = parse_folder_spec(spec);
        if path.is_empty() {
            return Err(tr!("북마크를 찾을 수 없습니다.").to_string());
        }
        match kind {
            BookmarkRootKind::Custom => {
                if path.len() != 1 || path[0] >= self.custom.len() {
                    return Err(tr!("북마크를 찾을 수 없습니다.").to_string());
                }
                Ok(self.custom.remove(path[0]).title)
            }
            BookmarkRootKind::Bar | BookmarkRootKind::Other => {
                let (parent, idx) = (&path[..path.len() - 1], path[path.len() - 1]);
                let root = if kind == BookmarkRootKind::Bar {
                    &mut self.bar
                } else {
                    &mut self.other
                };
                let list = folder_children_mut(root, parent)?;
                if idx >= list.len() {
                    return Err(tr!("북마크 인덱스가 범위를 벗어났습니다.").to_string());
                }
                Ok(match list.remove(idx) {
                    BookmarkNode::Url(item) => item.title,
                    BookmarkNode::Folder(folder) => folder.title,
                })
            }
        }
    }

    pub fn toggle_custom(&mut self, title: &str, url: &str) -> Result<bool, String> {
        self.commit(|next| Ok(next.toggle_custom_in_memory(title, url)))
    }

    fn toggle_custom_in_memory(&mut self, title: &str, url: &str) -> bool {
        if let Some(pos) = self.custom.iter().position(|b| b.url == url) {
            self.custom.remove(pos);
            false
        } else if remove_url_from_tree(&mut self.bar, url) | remove_url_from_tree(&mut self.other, url) {
            false
        } else {
            let clean_title = if title.trim().is_empty() {
                url.to_string()
            } else {
                title.trim().to_string()
            };
            let item = BookmarkItem {
                title: clean_title,
                url: url.to_string(),
                note: String::new(),
            };
            if self.bar.is_empty() {
                self.custom.push(item);
            } else {
                self.bar.push(BookmarkNode::Url(item));
            }
            true
        }
    }

    /// Moves or registers a bookmark (`src_spec`: `"custom-0"`, `"bar-0-1"`, or `"url:<url>"`)
    /// into a destination folder (`dst_folder_spec`: `"bar"`, `"bar-0"`, `"other-1"`, `"custom"`).
    /// Returns `(bookmark_title, folder_title)`.
    pub fn move_to_folder(
        &mut self,
        src_spec: &str,
        fallback_title: &str,
        dst_folder_spec: &str,
    ) -> Result<(String, String), String> {
        self.commit(|next| next.move_to_folder_in_memory(src_spec, fallback_title, dst_folder_spec))
    }

    pub fn move_to_folder_in_memory(
        &mut self,
        src_spec: &str,
        fallback_title: &str,
        dst_folder_spec: &str,
    ) -> Result<(String, String), String> {
        let (dst_kind, dst_path) = parse_folder_spec(dst_folder_spec);
        if dst_kind == BookmarkRootKind::Custom && !dst_path.is_empty() {
            return Err(tr!("잘못된 대상 폴더입니다.").to_string());
        }
        let folder_title = self
            .resolve_folder(dst_kind, &dst_path)
            .map(|(t, _)| t)
            .ok_or_else(|| tr!("대상 폴더를 찾을 수 없습니다.").to_string())?;

        if let Some(url) = src_spec.strip_prefix("url:") {
            if !is_allowed_bookmark_url(url) {
                return Err(tr!("허용되지 않은 북마크 주소 형식입니다.").to_string());
            }
            let clean_title = if fallback_title.trim().is_empty() {
                url
            } else {
                fallback_title.trim()
            };
            let item = BookmarkItem {
                title: clean_title.to_string(),
                url: url.to_string(),
                note: String::new(),
            };
            // If it was in `custom`, move it out of `custom` when placing into a folder.
            if dst_kind != BookmarkRootKind::Custom {
                self.custom.retain(|b| b.url != item.url);
            }
            let bm_title = item.title.clone();
            self.insert_into_folder(dst_kind, &dst_path, item)?;
            return Ok((bm_title, folder_title));
        }

        let (src_kind, src_path) = parse_folder_spec(src_spec);
        if src_path.is_empty() {
            return Err(tr!("이동할 북마크 항목이 아닙니다.").to_string());
        }
        let src_parent = &src_path[..src_path.len() - 1];
        let src_idx = src_path[src_path.len() - 1];

        if src_kind == dst_kind && src_parent == dst_path.as_slice() {
            let item = self.peek_item(src_kind, src_parent, src_idx)?;
            return Ok((item.title, folder_title));
        }

        let item = self.peek_item(src_kind, src_parent, src_idx)?;
        let bm_title = item.title.clone();

        if src_kind == dst_kind && src_parent.len() < dst_path.len() {
            self.insert_into_folder(dst_kind, &dst_path, item.clone())?;
            if let Err(e) = self.remove_item(src_kind, src_parent, src_idx) {
                // Roll back the insert so a failed move can't duplicate the item.
                let _ = self.remove_item(
                    dst_kind,
                    &dst_path,
                    self.resolve_folder(dst_kind, &dst_path)
                        .map(|(_, n)| n.len().saturating_sub(1))
                        .unwrap_or(0),
                );
                let _ = item;
                return Err(e);
            }
        } else {
            let _ = self.remove_item(src_kind, src_parent, src_idx)?;
            self.insert_into_folder(dst_kind, &dst_path, item)?;
        }

        Ok((bm_title, folder_title))
    }

    /// Drops a bookmark (or a dragged tab's `url:` spec) onto the bookmarks bar before chip `gap`.
    /// The bar shows `custom` items first, then `bar` nodes; `gap` counts across both.
    /// Left of that boundary an item stays a `custom` one. Folders always land on the `bar` side.
    pub fn move_to_bar_slot(&mut self, src_spec: &str, fallback_title: &str, gap: usize) -> Result<(), String> {
        self.commit(|next| next.move_to_bar_slot_in_memory(src_spec, fallback_title, gap))
    }

    pub fn move_to_bar_slot_in_memory(
        &mut self,
        src_spec: &str,
        fallback_title: &str,
        gap: usize,
    ) -> Result<(), String> {
        let n_custom = self.custom.len();
        let not_found = || tr!("북마크를 찾을 수 없습니다.").to_string();
        // (node, its old position in the bar's chip order if it was already on the bar)
        let (node, from): (BookmarkNode, Option<usize>) = if let Some(url) = src_spec.strip_prefix("url:") {
            if !is_allowed_bookmark_url(url) {
                return Err(tr!("허용되지 않은 북마크 주소 형식입니다.").to_string());
            }
            if let Some(i) = self.custom.iter().position(|b| b.url == url) {
                (BookmarkNode::Url(self.custom.remove(i)), Some(i))
            } else if let Some(i) = self
                .bar
                .iter()
                .position(|n| matches!(n, BookmarkNode::Url(u) if u.url == url))
            {
                (self.bar.remove(i), Some(n_custom + i))
            } else {
                let title = fallback_title.trim();
                let title = if title.is_empty() { url } else { title };
                let item = BookmarkItem {
                    title: title.to_string(),
                    url: url.to_string(),
                    note: String::new(),
                };
                (BookmarkNode::Url(item), None)
            }
        } else {
            let (kind, path) = parse_folder_spec(src_spec);
            match (kind, path.as_slice()) {
                (BookmarkRootKind::Custom, &[i]) if i < n_custom => (BookmarkNode::Url(self.custom.remove(i)), Some(i)),
                (BookmarkRootKind::Bar, &[i]) if i < self.bar.len() => (self.bar.remove(i), Some(n_custom + i)),
                (kind, [parent @ .., idx]) if kind != BookmarkRootKind::Custom => {
                    (BookmarkNode::Url(self.remove_item(kind, parent, *idx)?), None)
                }
                _ => return Err(not_found()),
            }
        };
        let was_custom = from.is_some_and(|f| f < n_custom);
        let gap = match from {
            Some(f) if f < gap => gap - 1,
            _ => gap,
        };
        let n_custom = self.custom.len();
        match node {
            BookmarkNode::Url(item) if gap < n_custom || (gap == n_custom && was_custom) => {
                self.custom.insert(gap, item);
            }
            node => {
                let at = gap.saturating_sub(n_custom).min(self.bar.len());
                self.bar.insert(at, node);
            }
        }
        Ok(())
    }

    fn peek_item(&self, kind: BookmarkRootKind, parent: &[usize], idx: usize) -> Result<BookmarkItem, String> {
        match kind {
            BookmarkRootKind::Custom => self
                .custom
                .get(idx)
                .cloned()
                .ok_or_else(|| tr!("북마크를 찾을 수 없습니다.").to_string()),
            BookmarkRootKind::Bar | BookmarkRootKind::Other => {
                let (_, nodes) = self
                    .resolve_folder(kind, parent)
                    .ok_or_else(|| tr!("원본 폴더를 찾을 수 없습니다.").to_string())?;
                match nodes.get(idx) {
                    Some(BookmarkNode::Url(item)) => Ok(item.clone()),
                    _ => Err(tr!("북마크 URL 항목이 아닙니다.").to_string()),
                }
            }
        }
    }

    fn remove_item(&mut self, kind: BookmarkRootKind, parent: &[usize], idx: usize) -> Result<BookmarkItem, String> {
        match kind {
            BookmarkRootKind::Custom => {
                if idx < self.custom.len() {
                    Ok(self.custom.remove(idx))
                } else {
                    Err(tr!("북마크를 찾을 수 없습니다.").to_string())
                }
            }
            BookmarkRootKind::Bar => remove_node_at(&mut self.bar, parent, idx),
            BookmarkRootKind::Other => remove_node_at(&mut self.other, parent, idx),
        }
    }

    fn insert_into_folder(&mut self, kind: BookmarkRootKind, path: &[usize], item: BookmarkItem) -> Result<(), String> {
        match kind {
            BookmarkRootKind::Custom => {
                self.custom.retain(|b| b.url != item.url);
                self.custom.push(item);
                Ok(())
            }
            BookmarkRootKind::Bar => insert_node_at(&mut self.bar, path, item),
            BookmarkRootKind::Other => insert_node_at(&mut self.other, path, item),
        }
    }

    pub(crate) fn snapshot(&self) -> serde_json::Value {
        serde_json::to_value(self).expect("bookmark tree is serializable")
    }

    pub(crate) fn from_sync(doc: &serde_json::Value) -> Result<Self, String> {
        fn valid(nodes: &[BookmarkNode], depth: u8) -> bool {
            depth <= 32
                && nodes.iter().all(|node| match node {
                    BookmarkNode::Url(item) => is_allowed_bookmark_url(&item.url),
                    BookmarkNode::Folder(folder) => valid(&folder.children, depth + 1),
                })
        }
        let store: Self = serde_json::from_value(doc.clone()).map_err(|_| "Invalid synced bookmark data")?;
        if !valid(&store.bar, 0)
            || !valid(&store.other, 0)
            || !store.custom.iter().all(|item| is_allowed_bookmark_url(&item.url))
        {
            return Err("Invalid synced bookmark data".into());
        }
        Ok(store)
    }

    pub(crate) fn apply_synced(&mut self, doc: &serde_json::Value) -> Result<(), String> {
        let next = Self::from_sync(doc)?;
        self.commit(|bookmarks| {
            *bookmarks = next;
            Ok(())
        })
    }

    pub(crate) fn read_for_sync() -> Result<Option<Self>, String> {
        let path = Self::custom_file_path().ok_or("Bookmark storage unavailable")?;
        let raw = match fs::read_to_string(path) {
            Ok(raw) => raw,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e.to_string()),
        };
        let stored: PersistedBookmarks = serde_json::from_str(&raw).map_err(|_| "Could not read local bookmarks")?;
        Ok(Some(match stored {
            PersistedBookmarks::Tree {
                source_label,
                bar,
                other,
                custom,
            } => Self {
                source_label: if source_label.is_empty() {
                    "Chrome".into()
                } else {
                    source_label
                },
                bar,
                other,
                custom,
            },
            PersistedBookmarks::LegacyCustom(custom) => Self {
                source_label: "Empty".into(),
                custom,
                ..Self::default()
            },
        }))
    }

    fn custom_file_path() -> Option<PathBuf> {
        Some(app_data_dir()?.join("bookmarks.json"))
    }

    fn load_persisted_file() -> Option<PersistedBookmarks> {
        let path = Self::custom_file_path()?;
        let raw = fs::read_to_string(path).ok()?;
        serde_json::from_str(&raw).ok()
    }

    fn commit<T>(&mut self, edit: impl FnOnce(&mut Self) -> Result<T, String>) -> Result<T, String> {
        let path = Self::custom_file_path().ok_or_else(|| tr!("북마크 저장 실패").to_string())?;
        if crate::bookmark_sync::load().is_none() {
            return self.commit_at(&path, edit);
        }
        let failed = |e: std::io::Error| format!("{}: {e}", tr!("북마크 저장 실패"));
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(failed)?;
        }
        let lock = fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .open(path.with_extension("lock"))
            .map_err(failed)?;
        lock.lock().map_err(failed)?;
        if let Some(stored) = Self::read_for_sync()?.filter(|store| store.snapshot() != self.snapshot()) {
            *self = stored;
            return Err(tr!("다른 창에서 북마크를 변경했습니다. 다시 시도하세요").to_string());
        }
        self.commit_at(&path, edit)
    }

    fn commit_at<T>(&mut self, path: &Path, edit: impl FnOnce(&mut Self) -> Result<T, String>) -> Result<T, String> {
        let mut next = self.clone();
        let value = edit(&mut next)?;
        let json = serde_json::to_vec_pretty(&next).map_err(|e| format!("{}: {e}", tr!("북마크 저장 실패")))?;
        crate::net::atomic_write_private(path, &json).map_err(|e| format!("{}: {e}", tr!("북마크 저장 실패")))?;
        *self = next;
        Ok(value)
    }
}

pub fn format_spec(root: BookmarkRootKind, path: &[usize]) -> String {
    let mut s = match root {
        BookmarkRootKind::Bar => "bar",
        BookmarkRootKind::Other => "other",
        BookmarkRootKind::Custom => "custom",
    }
    .to_string();
    for &idx in path {
        s.push('-');
        s.push_str(&idx.to_string());
    }
    s
}

pub fn parse_folder_spec(spec: &str) -> (BookmarkRootKind, Vec<usize>) {
    let mut parts = spec.split('-');
    let kind = match parts.next() {
        Some("other") => BookmarkRootKind::Other,
        Some("custom") => BookmarkRootKind::Custom,
        _ => BookmarkRootKind::Bar,
    };
    let path = parts.filter_map(|p| p.parse::<usize>().ok()).collect();
    (kind, path)
}

fn folder_children_mut<'a>(
    root: &'a mut Vec<BookmarkNode>,
    path: &[usize],
) -> Result<&'a mut Vec<BookmarkNode>, String> {
    let mut cur = root;
    for &idx in path {
        cur = match cur.get_mut(idx) {
            Some(BookmarkNode::Folder(f)) => &mut f.children,
            _ => return Err(tr!("폴더 경로가 올바르지 않습니다.").to_string()),
        };
    }
    Ok(cur)
}

fn remove_node_at(root: &mut Vec<BookmarkNode>, parent: &[usize], idx: usize) -> Result<BookmarkItem, String> {
    let list = folder_children_mut(root, parent)?;
    if idx >= list.len() {
        return Err(tr!("북마크 인덱스가 범위를 벗어났습니다.").to_string());
    }
    match list.remove(idx) {
        BookmarkNode::Url(item) => Ok(item),
        other => {
            list.insert(idx, other);
            Err(tr!("폴더는 이동할 수 없습니다.").to_string())
        }
    }
}

fn insert_node_at(root: &mut Vec<BookmarkNode>, path: &[usize], item: BookmarkItem) -> Result<(), String> {
    let list = folder_children_mut(root, path)?;
    list.retain(|n| !matches!(n, BookmarkNode::Url(u) if u.url == item.url));
    list.push(BookmarkNode::Url(item));
    Ok(())
}

fn remove_url_from_tree(nodes: &mut Vec<BookmarkNode>, url: &str) -> bool {
    let before = nodes.len();
    nodes.retain(|n| !matches!(n, BookmarkNode::Url(u) if u.url == url));
    let mut removed = nodes.len() != before;
    for node in nodes {
        if let BookmarkNode::Folder(f) = node {
            removed |= remove_url_from_tree(&mut f.children, url);
        }
    }
    removed
}

/// Preserves user-added URLs inside matching folders when re-importing Chrome's bookmark tree.
fn merge_extra_urls(old_nodes: &[BookmarkNode], new_nodes: &mut Vec<BookmarkNode>) {
    for old in old_nodes {
        match old {
            BookmarkNode::Url(item) => {
                if !new_nodes
                    .iter()
                    .any(|n| matches!(n, BookmarkNode::Url(u) if u.url == item.url))
                {
                    new_nodes.push(BookmarkNode::Url(item.clone()));
                }
            }
            BookmarkNode::Folder(old_f) => {
                if let Some(BookmarkNode::Folder(new_f)) = new_nodes
                    .iter_mut()
                    .find(|n| matches!(n, BookmarkNode::Folder(f) if f.title == old_f.title))
                {
                    merge_extra_urls(&old_f.children, &mut new_f.children);
                }
            }
        }
    }
}

/// Per-user app data directory:
/// Windows `%LOCALAPPDATA%/rust-browser`, macOS `~/Library/Application Support/rust-browser`,
/// Linux `$XDG_DATA_HOME/rust-browser` (or `~/.local/share/rust-browser`).
pub fn app_data_dir() -> Option<PathBuf> {
    let base = if cfg!(target_os = "windows") {
        std::env::var_os("LOCALAPPDATA").map(PathBuf::from)?
    } else if cfg!(target_os = "macos") {
        std::env::home_dir()?.join("Library").join("Application Support")
    } else {
        std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .or_else(|| Some(std::env::home_dir()?.join(".local").join("share")))?
    };
    Some(base.join("rust-browser"))
}

/// Chromium "User Data" directories per browser and platform.
fn chromium_user_data_dirs() -> Vec<(&'static str, PathBuf)> {
    let mut out = Vec::new();
    #[cfg(target_os = "windows")]
    {
        if let Some(local) = std::env::var_os("LOCALAPPDATA").map(PathBuf::from) {
            out.push(("Chrome", local.join("Google/Chrome/User Data")));
            out.push(("Edge", local.join("Microsoft/Edge/User Data")));
            out.push(("Whale", local.join("Naver/Naver Whale/User Data")));
        }
    }
    #[cfg(target_os = "macos")]
    {
        if let Some(home) = std::env::home_dir() {
            out.push(("Chrome", home.join("Library/Application Support/Google/Chrome")));
            out.push(("Edge", home.join("Library/Application Support/Microsoft Edge")));
            out.push(("Whale", home.join("Library/Application Support/Naver/Naver Whale")));
        }
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        if let Some(home) = std::env::home_dir() {
            out.push(("Chrome", home.join(".config/google-chrome")));
            out.push(("Edge", home.join(".config/microsoft-edge")));
            out.push(("Whale", home.join(".config/naver-whale")));
        }
    }
    out.into_iter().filter(|(_, dir)| dir.is_dir()).collect()
}

/// Bookmark files inside one Chromium profile directory: Default + `Profile N`.
fn scan_chromium_dir(user_data: &Path, label: &str) -> Vec<(String, PathBuf)> {
    // Chrome's own profile names ("Work", the user's name…) from `Local State`, so the
    // welcome page shows what people recognise instead of "Profile 3".
    let names: std::collections::HashMap<String, String> = fs::read_to_string(user_data.join("Local State"))
        .ok()
        .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
        .and_then(|v| {
            let cache = v.pointer("/profile/info_cache")?.as_object()?;
            Some(
                cache
                    .iter()
                    .filter_map(|(dir, p)| Some((dir.clone(), p.get("name")?.as_str()?.trim().to_string())))
                    .filter(|(_, name)| !name.is_empty())
                    .collect(),
            )
        })
        .unwrap_or_default();
    let display = |dir: &str| names.get(dir).map_or(dir, String::as_str).to_string();
    let mut results = Vec::new();
    let default_path = user_data.join("Default").join("Bookmarks");
    if default_path.is_file() {
        results.push((format!("{label} ({})", display("Default")), default_path));
    }
    if let Ok(entries) = fs::read_dir(user_data) {
        let mut profiles: Vec<(String, PathBuf)> = entries
            .flatten()
            .filter_map(|entry| {
                let name = entry.file_name().to_string_lossy().into_owned();
                if name.starts_with("Profile ") {
                    let bm = entry.path().join("Bookmarks");
                    if bm.is_file() {
                        return Some((format!("{label} ({})", display(&name)), bm));
                    }
                }
                None
            })
            .collect();
        profiles.sort_by(|a, b| a.0.cmp(&b.0));
        results.extend(profiles);
    }
    results
}

/// Installer hook (`--import-bookmarks`): on a fresh install, imports the Chrome profile
/// with the most bookmarks and skips the first-run welcome. Never touches an existing setup.
pub fn import_on_install() {
    let mut prefs = crate::prefs::UiPrefs::load();
    if prefs.onboarded || BookmarkStore::has_personal_bookmarks() {
        return;
    }
    let best = chrome_user_data_dir()
        .map(|dir| scan_chromium_dir(&dir, "Chrome"))
        .unwrap_or_default()
        .into_iter()
        .filter_map(|(label, path)| {
            let (bar, other) = parse_chrome_bookmarks(&path).ok()?;
            Some((count_urls(&bar) + count_urls(&other), label, path))
        })
        .max_by_key(|(n, _, _)| *n);
    if let Some((n, label, path)) = best
        && n > 0
    {
        let mut store = BookmarkStore::load_without_auto_import();
        if store.import_from_path(&path, &label).is_ok() {
            prefs.onboarded = true;
            prefs.save();
        }
    }
}

/// Chrome's "User Data" directory for the current platform.
fn chrome_user_data_dir() -> Option<PathBuf> {
    chromium_user_data_dirs()
        .into_iter()
        .find(|(label, _)| *label == "Chrome")
        .map(|(_, dir)| dir)
}

/// Installed Chromium browsers with readable bookmark files: `(label, path)`,
/// offered on the first-run welcome page.
pub fn available_browser_sources() -> Vec<(String, PathBuf)> {
    let mut out = Vec::new();
    for (label, dir) in chromium_user_data_dirs() {
        out.extend(scan_chromium_dir(&dir, label));
    }
    out
}

fn find_chrome_bookmark_files() -> Vec<(String, PathBuf)> {
    let Some(chrome_user_data) = chrome_user_data_dir() else {
        return Vec::new();
    };
    scan_chromium_dir(&chrome_user_data, "Chrome")
        .into_iter()
        .map(|(label, path)| {
            let profile = label
                .strip_prefix("Chrome (")
                .and_then(|s| s.strip_suffix(')'))
                .unwrap_or("Default");
            (profile.to_string(), path)
        })
        .collect()
}

fn parse_chrome_bookmarks(path: &Path) -> Result<(Vec<BookmarkNode>, Vec<BookmarkNode>), String> {
    let raw = fs::read_to_string(path).map_err(|e| e.to_string())?;
    let parsed: ChromeBookmarksFile = serde_json::from_str(&raw).map_err(|e| e.to_string())?;

    let bar = parsed
        .roots
        .bookmark_bar
        .map(|n| convert_chrome_children(&n.children))
        .unwrap_or_default();

    let mut other = Vec::new();
    if let Some(o) = parsed.roots.other {
        other.extend(convert_chrome_children(&o.children));
    }
    if let Some(s) = parsed.roots.synced {
        let synced = convert_chrome_children(&s.children);
        if !synced.is_empty() {
            other.push(BookmarkNode::Folder(BookmarkFolder {
                title: "Synced Bookmarks".to_string(),
                children: synced,
            }));
        }
    }

    Ok((bar, other))
}

fn update_url_in_tree(
    nodes: &mut [BookmarkNode],
    target: &str,
    new_title: Option<&str>,
    new_note: Option<&str>,
) -> bool {
    for node in nodes {
        match node {
            BookmarkNode::Url(item) if item.url == target => {
                if let Some(t) = new_title {
                    item.title = t.to_string();
                }
                if let Some(n) = new_note {
                    item.note = n.to_string();
                }
                return true;
            }
            BookmarkNode::Url(_) => {}
            BookmarkNode::Folder(f) => {
                if update_url_in_tree(&mut f.children, target, new_title, new_note) {
                    return true;
                }
            }
        }
    }
    false
}

fn apply_url_update(
    item: &mut BookmarkItem,
    new_title: &str,
    new_url: Option<&str>,
    new_note: Option<&str>,
) -> Result<(), String> {
    if let Some(raw) = new_url {
        let trimmed = raw.trim();
        let normalized = if !trimmed.is_empty() && !trimmed.contains("://") {
            format!("https://{trimmed}")
        } else {
            trimmed.to_string()
        };
        if !is_allowed_bookmark_url(&normalized) {
            return Err(tr!("허용되지 않은 북마크 주소 형식입니다.").to_string());
        }
        item.url = normalized;
    }
    let t = new_title.trim();
    item.title = if t.is_empty() { item.url.clone() } else { t.to_string() };
    if let Some(n) = new_note {
        item.note = n.trim().to_string();
    }
    Ok(())
}

fn is_allowed_bookmark_url(url: &str) -> bool {
    let trimmed = url.trim();
    let lower = trimmed.to_ascii_lowercase();
    (lower.starts_with("http://") || lower.starts_with("https://"))
        && url::Url::parse(trimmed).is_ok_and(|u| u.host_str().is_some())
}

fn convert_chrome_children(nodes: &[ChromeNode]) -> Vec<BookmarkNode> {
    let mut out = Vec::with_capacity(nodes.len());
    for node in nodes {
        match node.node_type.as_str() {
            "url" => {
                if let Some(url) = &node.url
                    && is_allowed_bookmark_url(url)
                {
                    out.push(BookmarkNode::Url(BookmarkItem {
                        title: if node.name.trim().is_empty() {
                            url.clone()
                        } else {
                            node.name.clone()
                        },
                        url: url.clone(),
                        note: String::new(),
                    }));
                }
            }
            "folder" => {
                let children = convert_chrome_children(&node.children);
                if !children.is_empty() {
                    out.push(BookmarkNode::Folder(BookmarkFolder {
                        title: if node.name.trim().is_empty() {
                            "Folder".to_string()
                        } else {
                            node.name.clone()
                        },
                        children,
                    }));
                }
            }
            _ => {}
        }
    }
    out
}

pub fn count_urls(nodes: &[BookmarkNode]) -> usize {
    nodes
        .iter()
        .map(|n| match n {
            BookmarkNode::Url(_) => 1,
            BookmarkNode::Folder(f) => count_urls(&f.children),
        })
        .sum()
}

fn tree_contains_url(nodes: &[BookmarkNode], target: &str) -> bool {
    nodes.iter().any(|n| match n {
        BookmarkNode::Url(item) => item.url == target,
        BookmarkNode::Folder(f) => tree_contains_url(&f.children, target),
    })
}

fn item_matches(item: &BookmarkItem, q_lower: &str) -> bool {
    q_lower.is_empty()
        || item.title.to_lowercase().contains(q_lower)
        || item.url.to_lowercase().contains(q_lower)
        || item.note.to_lowercase().contains(q_lower)
}

fn collect_matching(nodes: &[BookmarkNode], q_lower: &str, out: &mut Vec<BookmarkItem>) {
    for node in nodes {
        match node {
            BookmarkNode::Url(item) if item_matches(item, q_lower) => out.push(item.clone()),
            BookmarkNode::Url(_) => {}
            BookmarkNode::Folder(folder) => collect_matching(&folder.children, q_lower, out),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_bookmarks_follow_existing_items_and_folders() {
        let mut store = BookmarkStore::default();
        let url = "https://example.com/";
        assert!(store.toggle_custom_in_memory("First", url));
        assert!(store.toggle_custom_in_memory("Second", "https://second.example/"));
        assert_eq!(store.custom[0].title, "First");

        store.add_folder_in_memory("bar", "Folder").unwrap();
        assert!(store.toggle_custom_in_memory("Last", "https://last.example/"));
        assert!(matches!(store.bar.last(), Some(BookmarkNode::Url(item)) if item.title == "Last"));
        assert!(!store.toggle_custom_in_memory("Last", "https://last.example/"));
        assert_eq!(store.bar.len(), 1);
    }

    #[test]
    fn failed_write_keeps_original_bookmarks() {
        let mut store = BookmarkStore::default();
        let invalid = Path::new(file!()).join("bookmarks.json");
        let result = store.commit_at(&invalid, |next| next.add_folder_in_memory("bar", "New"));
        assert!(result.is_err());
        assert!(store.bar.is_empty());
    }

    #[test]
    fn bar_slot_reorders_across_custom_and_bar() {
        let it = |t: &str| BookmarkItem {
            title: t.into(),
            url: format!("https://{t}.test/"),
            note: String::new(),
        };
        let mut s = BookmarkStore {
            custom: vec![it("c0"), it("c1")],
            bar: vec![
                BookmarkNode::Url(it("b0")),
                BookmarkNode::Folder(BookmarkFolder {
                    title: "F".into(),
                    children: vec![BookmarkNode::Url(it("n0"))],
                }),
            ],
            ..Default::default()
        };
        let order = |s: &BookmarkStore| {
            let mut v: Vec<String> = s.custom.iter().map(|b| format!("c:{}", b.title)).collect();
            v.extend(s.bar.iter().map(|n| match n {
                BookmarkNode::Url(u) => format!("b:{}", u.title),
                BookmarkNode::Folder(f) => format!("f:{}", f.title),
            }));
            v
        };
        // custom-0 to the end of the custom group stays custom.
        s.move_to_bar_slot_in_memory("custom-0", "", 2).unwrap();
        assert_eq!(order(&s), ["c:c1", "c:c0", "b:b0", "f:F"]);
        // Folder dragged left of the boundary lands at bar 0.
        s.move_to_bar_slot_in_memory("bar-1", "", 0).unwrap();
        assert_eq!(order(&s), ["c:c1", "c:c0", "f:F", "b:b0"]);
        // A bar item past the end goes last.
        s.move_to_bar_slot_in_memory("bar-0", "", 4).unwrap();
        assert_eq!(order(&s), ["c:c1", "c:c0", "b:b0", "f:F"]);
        // Nested item comes out of its folder; a new tab URL is inserted.
        s.move_to_bar_slot_in_memory("bar-1-0", "", 2).unwrap();
        s.move_to_bar_slot_in_memory("url:https://new.test/", "New", 0).unwrap();
        assert_eq!(order(&s), ["c:New", "c:c1", "c:c0", "b:n0", "b:b0", "f:F"]);
        // Dragging an existing URL again moves it instead of duplicating.
        s.move_to_bar_slot_in_memory("url:https://b0.test/", "", 0).unwrap();
        assert_eq!(order(&s), ["c:b0", "c:New", "c:c1", "c:c0", "b:n0", "f:F"]);
    }

    #[test]
    fn parses_chrome_bookmarks_json_tree() {
        let sample = r#"{
            "roots": {
                "bookmark_bar": {
                    "type": "folder",
                    "name": "Bookmarks bar",
                    "children": [
                        { "type": "url", "name": "Rust", "url": "https://www.rust-lang.org/" },
                        {
                            "type": "folder",
                            "name": "Docs",
                            "children": [
                                { "type": "url", "name": "Docs.rs", "url": "https://docs.rs/" }
                            ]
                        }
                    ]
                },
                "other": { "type": "folder", "name": "Other", "children": [] },
                "synced": { "type": "folder", "name": "Mobile", "children": [] }
            }
        }"#;

        let parsed: ChromeBookmarksFile = serde_json::from_str(sample).unwrap();
        let bar = convert_chrome_children(&parsed.roots.bookmark_bar.unwrap().children);
        assert_eq!(count_urls(&bar), 2);
        assert!(tree_contains_url(&bar, "https://docs.rs/"));
        assert!(!tree_contains_url(&bar, "https://missing.test/"));

        let store = BookmarkStore {
            source_label: "Test".into(),
            bar,
            other: Vec::new(),
            custom: Vec::new(),
        };
        let (title, nodes) = store.resolve_folder(BookmarkRootKind::Bar, &[1]).unwrap();
        assert_eq!(title, "Docs");
        assert_eq!(nodes.len(), 1);
        assert_eq!(store.search("docs.rs").len(), 1);

        let mut store = store;
        store.custom.push(BookmarkItem {
            title: "Astryx".into(),
            url: "https://github.com/meta/astryx".into(),
            note: String::new(),
        });
        let (bm_t, folder_t) = store.move_to_folder_in_memory("custom-0", "Astryx", "bar-1").unwrap();
        assert_eq!(bm_t, "Astryx");
        assert_eq!(folder_t, "Docs");
        assert!(store.custom.is_empty());
        let (_, docs_nodes) = store.resolve_folder(BookmarkRootKind::Bar, &[1]).unwrap();
        assert_eq!(docs_nodes.len(), 2);

        // Moving a top-level bar item ("bar-0") into its sibling folder ("bar-1") handles index shift.
        let (bm_t2, folder_t2) = store.move_to_folder_in_memory("bar-0", "Rust", "bar-1").unwrap();
        assert_eq!(bm_t2, "Rust");
        assert_eq!(folder_t2, "Docs");
        let (_, docs_nodes2) = store.resolve_folder(BookmarkRootKind::Bar, &[0]).unwrap();
        assert_eq!(docs_nodes2.len(), 3);

        // Chrome import filters out non-http(s) schemes (e.g., rust://, javascript:, file://).
        let mixed = r#"{
            "roots": {
                "bookmark_bar": {
                    "type": "folder",
                    "name": "Bar",
                    "children": [
                        { "type": "url", "name": "Clear", "url": "rust://history?clear=1" },
                        { "type": "url", "name": "XSS", "url": "javascript:alert(1)" },
                        { "type": "url", "name": "Local", "url": "file:///C:/Windows/win.ini" },
                        { "type": "url", "name": "Safe", "url": "https://example.org/" }
                    ]
                }
            }
        }"#;
        let parsed_mixed: ChromeBookmarksFile = serde_json::from_str(mixed).unwrap();
        let filtered = convert_chrome_children(&parsed_mixed.roots.bookmark_bar.unwrap().children);
        assert_eq!(count_urls(&filtered), 1);
        assert!(tree_contains_url(&filtered, "https://example.org/"));
    }

    #[test]
    fn scans_chromium_profiles_and_imports_one_file() {
        // Fake a Chromium "User Data" tree in the temp dir (no app-data writes).
        let root = std::env::temp_dir().join(format!(
            "rb-bm-src-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        let write_bookmarks = |profile: &str, body: &str| {
            let dir = root.join(profile);
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("Bookmarks"), body).unwrap();
        };
        let sample = r#"{"roots": {
            "bookmark_bar": {"type": "folder", "name": "Bar", "children": [
                { "type": "url", "name": "Rust", "url": "https://www.rust-lang.org/" }
            ]},
            "other": {"type": "folder", "name": "Other", "children": []}
        }}"#;
        write_bookmarks("Default", sample);
        write_bookmarks("Profile 1", sample);
        std::fs::create_dir_all(root.join("ShaderCache")).unwrap();
        // Chrome's profile display names come from `Local State`.
        std::fs::write(
            root.join("Local State"),
            r#"{"profile":{"info_cache":{"Profile 1":{"name":"Work"},"Default":{"name":" "}}}}"#,
        )
        .unwrap();

        let found = scan_chromium_dir(&root, "Edge");
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].0, "Edge (Default)");
        assert_eq!(found[1].0, "Edge (Work)");

        // Parsing + merging work without touching the real bookmarks file.
        let (bar, other) = parse_chrome_bookmarks(&found[0].1).unwrap();
        assert_eq!(count_urls(&bar) + count_urls(&other), 1);
        let mut store = BookmarkStore::default();
        let mut bar = bar;
        merge_extra_urls(&store.bar, &mut bar);
        store.bar = bar;
        assert!(tree_contains_url(&store.bar, "https://www.rust-lang.org/"));

        // Error paths never reach the save step.
        let mut empty = BookmarkStore::default();
        assert!(empty.import_from_path(&root.join("ShaderCache"), "Edge").is_err());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn remove_spec_deletes_custom_url_and_folder() {
        let mut store = BookmarkStore {
            source_label: "Test".into(),
            custom: vec![BookmarkItem {
                title: "Custom".into(),
                url: "https://custom.example/".into(),
                note: String::new(),
            }],
            bar: vec![
                BookmarkNode::Url(BookmarkItem {
                    title: "Top".into(),
                    url: "https://top.example/".into(),
                    note: String::new(),
                }),
                BookmarkNode::Folder(BookmarkFolder {
                    title: "Folder".into(),
                    children: vec![BookmarkNode::Url(BookmarkItem {
                        title: "Nested".into(),
                        url: "https://nested.example/".into(),
                        note: String::new(),
                    })],
                }),
            ],
            other: Vec::new(),
        };

        assert!(store.remove_spec_in_memory("bar").is_err());
        assert!(store.remove_spec_in_memory("custom").is_err());
        assert!(store.remove_spec_in_memory("custom-0-0").is_err());
        assert!(store.remove_spec_in_memory("bar-9").is_err());

        assert_eq!(store.remove_spec_in_memory("custom-0").unwrap(), "Custom");
        assert!(store.custom.is_empty());

        assert_eq!(store.remove_spec_in_memory("bar-1-0").unwrap(), "Nested");
        let (_, children) = store.resolve_folder(BookmarkRootKind::Bar, &[1]).unwrap();
        assert!(children.is_empty());

        assert_eq!(store.remove_spec_in_memory("bar-0").unwrap(), "Top");
        assert_eq!(store.remove_spec_in_memory("bar-0").unwrap(), "Folder");
        assert!(store.bar.is_empty());
    }

    #[test]
    fn format_peek_update_and_add_folder() {
        assert_eq!(format_spec(BookmarkRootKind::Bar, &[]), "bar");
        assert_eq!(format_spec(BookmarkRootKind::Bar, &[0, 2]), "bar-0-2");
        assert_eq!(format_spec(BookmarkRootKind::Other, &[1]), "other-1");
        assert_eq!(format_spec(BookmarkRootKind::Custom, &[0]), "custom-0");

        let mut store = BookmarkStore {
            source_label: "Test".into(),
            custom: vec![BookmarkItem {
                title: "Custom".into(),
                url: "https://custom.example/".into(),
                note: String::new(),
            }],
            bar: vec![
                BookmarkNode::Url(BookmarkItem {
                    title: "Top".into(),
                    url: "https://top.example/".into(),
                    note: String::new(),
                }),
                BookmarkNode::Folder(BookmarkFolder {
                    title: "Docs".into(),
                    children: vec![BookmarkNode::Url(BookmarkItem {
                        title: "Nested".into(),
                        url: "https://nested.example/".into(),
                        note: String::new(),
                    })],
                }),
            ],
            other: Vec::new(),
        };

        assert_eq!(store.peek_spec("bar"), None);
        assert_eq!(store.peek_spec("custom-0-0"), None);
        assert_eq!(
            store.peek_spec("custom-0"),
            Some(("Custom".into(), Some("https://custom.example/".into())))
        );
        // Updating with a note stores and matches the comment in search().
        store
            .update_spec_in_memory_with_note("custom-0", "Custom", None, Some("important project ref"))
            .unwrap();
        assert_eq!(store.peek_note_spec("custom-0"), "important project ref");
        assert_eq!(store.search("project ref").len(), 1);
        assert_eq!(store.search("project ref")[0].note, "important project ref");
        assert_eq!(
            store.peek_spec("bar-1-0"),
            Some(("Nested".into(), Some("https://nested.example/".into())))
        );
        assert_eq!(store.peek_spec("bar-1"), Some(("Docs".into(), None)));

        // Custom URL update with auto https:// prefix.
        store
            .update_spec_in_memory("custom-0", "  New Custom  ", Some("example.org/path"))
            .unwrap();
        assert_eq!(
            store.peek_spec("custom-0"),
            Some(("New Custom".into(), Some("https://example.org/path".into())))
        );

        // Bar URL update with empty title falls back to URL.
        store
            .update_spec_in_memory("bar-0", "   ", Some("https://updated.example/"))
            .unwrap();
        assert_eq!(
            store.peek_spec("bar-0"),
            Some((
                "https://updated.example/".into(),
                Some("https://updated.example/".into())
            ))
        );

        // Nested URL update rejects invalid URL scheme.
        assert!(
            store
                .update_spec_in_memory("bar-1-0", "Bad", Some("javascript:alert(1)"))
                .is_err()
        );
        assert!(store.update_spec_in_memory("bar-1-0", "Bad", Some("")).is_err());
        store.update_spec_in_memory("bar-1-0", "Renamed Nested", None).unwrap();
        assert_eq!(
            store.peek_spec("bar-1-0"),
            Some(("Renamed Nested".into(), Some("https://nested.example/".into())))
        );

        // Folder rename & empty name rejection.
        assert!(store.update_spec_in_memory("bar-1", "   ", None).is_err());
        store.update_spec_in_memory("bar-1", "  Guides  ", None).unwrap();
        assert_eq!(store.peek_spec("bar-1"), Some(("Guides".into(), None)));

        // Add folder: bar root, nested, other root, custom rejection, empty rejection.
        assert!(store.add_folder_in_memory("custom", "Nope").is_err());
        assert!(store.add_folder_in_memory("bar", "   ").is_err());
        store.add_folder_in_memory("bar", "Tools").unwrap();
        assert_eq!(store.peek_spec("bar-2"), Some(("Tools".into(), None)));
        store.add_folder_in_memory("bar-1", "Sub").unwrap();
        assert_eq!(store.peek_spec("bar-1-1"), Some(("Sub".into(), None)));
        store.add_folder_in_memory("other", "Archive").unwrap();
        assert_eq!(store.peek_spec("other-0"), Some(("Archive".into(), None)));
    }
}
