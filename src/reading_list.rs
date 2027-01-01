//! Local reading list (`<app_data_dir>/reading_list.json`).

use crate::bookmarks::app_data_dir;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

const MAX_ITEMS: usize = 500;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReadingListItem {
    pub url: String,
    pub title: String,
    #[serde(default)]
    pub added_at: u64,
    #[serde(default)]
    pub read: bool,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct ReadingListFile {
    #[serde(default)]
    items: Vec<ReadingListItem>,
}

pub struct ReadingList {
    items: Vec<ReadingListItem>,
    path: Option<PathBuf>,
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

impl ReadingList {
    pub fn load(path: Option<PathBuf>) -> Self {
        let items = path
            .as_deref()
            .and_then(|p| fs::read(p).ok())
            .and_then(|bytes| serde_json::from_slice::<ReadingListFile>(&bytes).ok())
            .map(|f| f.items)
            .unwrap_or_default();
        Self { items, path }
    }

    pub fn load_default() -> Self {
        Self::load(app_data_dir().map(|d| d.join("reading_list.json")))
    }

    pub fn items(&self) -> &[ReadingListItem] {
        &self.items
    }

    pub fn unread_count(&self) -> usize {
        self.items.iter().filter(|i| !i.read).count()
    }

    /// Adds a URL (or refreshes its title and marks it unread when already present).
    /// Returns `true` if the entry was newly inserted.
    pub fn add(&mut self, url: &str, title: &str) -> bool {
        let url = url.trim();
        if url.is_empty() || !(url.starts_with("http://") || url.starts_with("https://")) {
            return false;
        }
        let title = if title.trim().is_empty() { url } else { title.trim() };
        let ts = now();
        if let Some(pos) = self.items.iter().position(|i| i.url == url) {
            let mut item = self.items.remove(pos);
            item.title = title.to_string();
            item.read = false;
            item.added_at = ts;
            self.items.insert(0, item);
            self.save();
            return false;
        }
        self.items.insert(
            0,
            ReadingListItem {
                url: url.to_string(),
                title: title.to_string(),
                added_at: ts,
                read: false,
            },
        );
        self.items.truncate(MAX_ITEMS);
        self.save();
        true
    }

    pub fn toggle_read(&mut self, url: &str) -> Option<bool> {
        let item = self.items.iter_mut().find(|i| i.url == url)?;
        item.read = !item.read;
        let state = item.read;
        self.save();
        Some(state)
    }

    pub fn remove(&mut self, url: &str) -> bool {
        let before = self.items.len();
        self.items.retain(|i| i.url != url);
        let removed = self.items.len() != before;
        if removed {
            self.save();
        }
        removed
    }

    pub fn save(&self) {
        let Some(path) = &self.path else { return };
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if let Ok(bytes) = serde_json::to_vec_pretty(&ReadingListFile {
            items: self.items.clone(),
        }) {
            let _ = crate::net::atomic_write_private(path, &bytes);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn add_toggle_remove_and_roundtrip() {
        let dir = std::env::temp_dir().join(format!("rcb-rl-{}-{}", std::process::id(), now()));
        let _ = fs::create_dir_all(&dir);
        let path = dir.join("reading_list.json");

        let mut rl = ReadingList::load(Some(path.clone()));
        assert!(!rl.add("rust://home", "Home"));
        assert!(rl.add("https://example.com/a", "Article A"));
        assert!(rl.add("https://example.com/b", "Article B"));
        assert_eq!(rl.unread_count(), 2);

        assert_eq!(rl.toggle_read("https://example.com/a"), Some(true));
        assert_eq!(rl.unread_count(), 1);

        // Re-adding marks unread and refreshes title at front.
        assert!(!rl.add("https://example.com/a", "Article A (updated)"));
        assert_eq!(rl.items()[0].title, "Article A (updated)");
        assert!(!rl.items()[0].read);
        assert_eq!(rl.unread_count(), 2);

        let reloaded = ReadingList::load(Some(path.clone()));
        assert_eq!(reloaded.items().len(), 2);
        assert_eq!(reloaded.items()[0].url, "https://example.com/a");

        assert!(rl.remove("https://example.com/b"));
        assert!(!rl.remove("https://missing.example/"));
        assert_eq!(ReadingList::load(Some(path.clone())).items().len(), 1);

        // Corrupt JSON gracefully loads empty.
        fs::write(&path, b"{not json").unwrap();
        assert!(ReadingList::load(Some(path)).items().is_empty());
        let _ = fs::remove_dir_all(&dir);
    }
}
