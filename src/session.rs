//! Window and tab session persistence (`<app_data_dir>/session.json`) so open windows
//! and tabs are remembered and restored across restarts, crashes, and updates.

use crate::bookmarks::app_data_dir;
use serde::{Deserialize, Serialize};
use std::time::{SystemTime, UNIX_EPOCH};
use std::{fs, io, path::Path};

const CLOSE_GROUP_WINDOW_SECS: u64 = 15;

fn default_zoom() -> f32 {
    1.0
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SavedTabGroup {
    pub id: u64,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub color: crate::tabs::TabGroupColor,
    #[serde(default)]
    pub collapsed: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SavedTab {
    pub url: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub js_mode: bool,
    #[serde(default)]
    pub reader_mode: bool,
    #[serde(default = "default_zoom")]
    pub zoom: f32,
    #[serde(default)]
    pub pinned: bool,
    #[serde(default)]
    pub group_id: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SavedWindow {
    pub pid: u32,
    #[serde(default)]
    pub active_tab: usize,
    #[serde(default)]
    pub tabs: Vec<SavedTab>,
    #[serde(default)]
    pub tab_groups: Vec<SavedTabGroup>,
    #[serde(default)]
    pub position: Option<(i32, i32)>,
    #[serde(default)]
    pub size: Option<(u32, u32)>,
    #[serde(default)]
    pub updated_at: u64,
    #[serde(default)]
    pub closed_at: Option<u64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SessionState {
    #[serde(default)]
    pub windows: Vec<SavedWindow>,
}

pub fn now_unix_secs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

// Lock a stable sidecar because atomic replacement changes the session file itself.
fn transact<T>(edit: impl FnOnce(&mut SessionState) -> T) -> io::Result<T> {
    let dir = app_data_dir().ok_or_else(|| io::Error::other("Missing session directory"))?;
    transact_at(&dir, edit)
}

fn transact_at<T>(dir: &Path, edit: impl FnOnce(&mut SessionState) -> T) -> io::Result<T> {
    fs::create_dir_all(dir)?;
    let lock = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(dir.join("session.lock"))?;
    lock.lock()?;
    let path = dir.join("session.json");
    let mut state = match fs::read(&path) {
        Ok(bytes) => serde_json::from_slice(&bytes)?,
        Err(e) if e.kind() == io::ErrorKind::NotFound => SessionState::default(),
        Err(e) => return Err(e),
    };
    let result = edit(&mut state);
    crate::net::atomic_write_private(&path, &serde_json::to_vec_pretty(&state)?)?;
    Ok(result)
}

pub fn is_restorable_tab(url: &str) -> bool {
    let u = url.trim();
    !u.is_empty() && u != "rust://home" && u != "rust://welcome"
}

fn is_restorable_window(win: &SavedWindow) -> bool {
    win.tabs.len() > 1 || win.tabs.first().is_some_and(|t| is_restorable_tab(&t.url))
}

pub fn update_window(win: SavedWindow, closing: bool) -> io::Result<()> {
    transact(|state| update_window_in_memory(state, win, closing, now_unix_secs()))
}

pub fn update_window_in_memory(state: &mut SessionState, mut win: SavedWindow, closing: bool, now: u64) {
    win.updated_at = now;
    win.closed_at = closing.then_some(now);
    let pid = win.pid;
    if let Some(slot) = state.windows.iter_mut().find(|w| w.pid == pid) {
        *slot = win;
    } else {
        state.windows.push(win);
    }
    if closing {
        let any_other_open = state.windows.iter().any(|w| w.pid != pid && w.closed_at.is_none());
        if !any_other_open {
            state.windows.retain(|w| {
                w.pid == pid
                    || w.closed_at
                        .is_some_and(|t| now.saturating_sub(t) <= CLOSE_GROUP_WINDOW_SECS)
            });
        }
    }
}

pub fn select_restore_windows(state: &SessionState) -> Vec<SavedWindow> {
    let candidates: Vec<&SavedWindow> = state.windows.iter().filter(|w| is_restorable_window(w)).collect();
    if candidates.is_empty() {
        return Vec::new();
    }
    let max_t = candidates
        .iter()
        .map(|w| w.closed_at.unwrap_or(w.updated_at))
        .max()
        .unwrap_or(0);
    candidates
        .into_iter()
        .filter(|w| match w.closed_at {
            None => true,
            Some(t) => max_t.saturating_sub(t) <= CLOSE_GROUP_WINDOW_SECS,
        })
        .cloned()
        .collect()
}

pub fn restore_window(index: Option<usize>) -> io::Result<(Option<SavedWindow>, usize)> {
    transact(|state| claim_window(state, index, std::process::id()))
}

fn claim_window(state: &mut SessionState, index: Option<usize>, pid: u32) -> (Option<SavedWindow>, usize) {
    if index.is_none() {
        state.windows = select_restore_windows(state);
        // Keep pending children in place even if the parent exits before they start.
        for window in &mut state.windows {
            window.closed_at = None;
            window.pid = 0; // Reserved until the child claims its slot.
        }
    }
    let count = state.windows.len();
    let Some(window) = state.windows.get_mut(index.unwrap_or(0)) else {
        return (None, count);
    };
    if window.pid != 0 {
        return (None, count);
    }
    window.pid = pid;
    (Some(window.clone()), count)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn win(pid: u32, url: &str) -> SavedWindow {
        SavedWindow {
            pid,
            active_tab: 0,
            tabs: vec![SavedTab {
                url: url.to_string(),
                title: String::new(),
                js_mode: false,
                reader_mode: false,
                zoom: 1.0,
                pinned: false,
                group_id: None,
            }],
            tab_groups: Vec::new(),
            position: None,
            size: None,
            updated_at: 0,
            closed_at: None,
        }
    }

    #[test]
    fn multi_window_save_and_close_group_restore() {
        let mut s = SessionState::default();
        update_window_in_memory(&mut s, win(1, "https://a.example/"), false, 100);
        update_window_in_memory(&mut s, win(2, "https://b.example/"), false, 101);
        assert_eq!(s.windows.len(), 2);

        // Updating pid 1 preserves pid 2.
        update_window_in_memory(&mut s, win(1, "https://a2.example/"), false, 105);
        assert_eq!(s.windows[0].tabs[0].url, "https://a2.example/");
        assert_eq!(s.windows[1].tabs[0].url, "https://b.example/");

        // Both closed within 15s (e.g. update/reinstall): both restore.
        update_window_in_memory(&mut s, win(1, "https://a2.example/"), true, 200);
        update_window_in_memory(&mut s, win(2, "https://b.example/"), true, 208);
        let restored = select_restore_windows(&s);
        assert_eq!(restored.len(), 2);

        // Window 1 closed 60s before Window 2: only Window 2 restores.
        let mut s2 = SessionState::default();
        update_window_in_memory(&mut s2, win(1, "https://old.example/"), true, 100);
        update_window_in_memory(&mut s2, win(2, "https://last.example/"), true, 160);
        let restored2 = select_restore_windows(&s2);
        assert_eq!(restored2.len(), 1);
        assert_eq!(restored2[0].tabs[0].url, "https://last.example/");

        // Force-close / crash (`closed_at: None`): all open windows restore.
        let mut s3 = SessionState::default();
        update_window_in_memory(&mut s3, win(1, "https://c1.example/"), false, 100);
        update_window_in_memory(&mut s3, win(2, "https://c2.example/"), false, 150);
        assert_eq!(select_restore_windows(&s3).len(), 2);
    }

    #[test]
    fn skips_empty_home_only_windows() {
        let mut s = SessionState::default();
        update_window_in_memory(&mut s, win(1, "rust://home"), false, 100);
        update_window_in_memory(&mut s, win(2, "rust://welcome"), false, 100);
        assert!(select_restore_windows(&s).is_empty());

        let mut multi = win(3, "rust://home");
        multi.tabs.push(SavedTab {
            url: "https://keep.example/".into(),
            title: "Keep".into(),
            js_mode: false,
            reader_mode: false,
            zoom: 1.0,
            pinned: false,
            group_id: None,
        });
        update_window_in_memory(&mut s, multi, false, 101);
        let restored = select_restore_windows(&s);
        assert_eq!(restored.len(), 1);
        assert_eq!(restored[0].tabs.len(), 2);
    }

    #[test]
    fn restore_replaces_crashed_pids_and_preserves_pending_children() {
        let mut s = SessionState::default();
        update_window_in_memory(&mut s, win(1, "https://a.example"), false, 100);
        update_window_in_memory(&mut s, win(2, "https://b.example"), false, 101);
        let (first, count) = claim_window(&mut s, None, 2);
        assert_eq!(count, 2);
        update_window_in_memory(&mut s, first.unwrap(), true, 200);
        let second = claim_window(&mut s, Some(1), 3).0.unwrap();
        assert_eq!(second.tabs[0].url, "https://b.example");
        update_window_in_memory(&mut s, second, true, 250);
        assert_eq!(select_restore_windows(&s), vec![s.windows[0].clone()]);
        assert_eq!(s.windows[0].pid, 3);
    }

    #[test]
    fn concurrent_writers_preserve_all_windows() {
        let dir = std::env::temp_dir().join(format!(
            "rust-browser-session-{}-{}",
            std::process::id(),
            now_unix_secs()
        ));
        fs::create_dir(&dir).unwrap();
        std::thread::scope(|scope| {
            for pid in 1..=8 {
                let dir = &dir;
                scope.spawn(move || {
                    transact_at(dir, |s| {
                        update_window_in_memory(s, win(pid, "https://example.org"), false, 100)
                    })
                    .unwrap()
                });
            }
        });
        assert_eq!(transact_at(&dir, |s| s.windows.len()).unwrap(), 8);
        fs::remove_file(dir.join("session.json")).unwrap();
        fs::remove_file(dir.join("session.lock")).unwrap();
        fs::remove_dir(dir).unwrap();
    }
}
