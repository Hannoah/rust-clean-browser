//! Window and tab session persistence (`<app_data_dir>/session.json`) so open windows
//! and tabs are remembered and restored across restarts, crashes, and updates.

use crate::bookmarks::app_data_dir;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

const CLOSE_GROUP_WINDOW_SECS: u64 = 15;

fn default_zoom() -> f32 {
    1.0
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
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SavedWindow {
    pub pid: u32,
    #[serde(default)]
    pub active_tab: usize,
    #[serde(default)]
    pub tabs: Vec<SavedTab>,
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

fn session_path() -> Option<PathBuf> {
    Some(app_data_dir()?.join("session.json"))
}

fn load_state() -> SessionState {
    let Some(path) = session_path() else {
        return SessionState::default();
    };
    std::fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn save_state(state: &SessionState) {
    let Some(path) = session_path() else {
        return;
    };
    if let Ok(json) = serde_json::to_string_pretty(state) {
        let _ = crate::net::atomic_write_private(&path, json.as_bytes());
    }
}

pub fn is_restorable_tab(url: &str) -> bool {
    let u = url.trim();
    !u.is_empty() && u != "rust://home" && u != "rust://welcome"
}

fn is_restorable_window(win: &SavedWindow) -> bool {
    win.tabs.len() > 1 || win.tabs.first().is_some_and(|t| is_restorable_tab(&t.url))
}

pub fn update_window(win: SavedWindow, closing: bool) {
    let mut state = load_state();
    update_window_in_memory(&mut state, win, closing, now_unix_secs());
    save_state(&state);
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

pub fn load_restore_windows() -> Vec<SavedWindow> {
    select_restore_windows(&load_state())
}

pub fn replace_with_restored(windows: Vec<SavedWindow>) {
    save_state(&SessionState { windows });
}

pub fn load_restore_window(idx: usize) -> Option<SavedWindow> {
    load_state().windows.get(idx).cloned()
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
            }],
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
        });
        update_window_in_memory(&mut s, multi, false, 101);
        let restored = select_restore_windows(&s);
        assert_eq!(restored.len(), 1);
        assert_eq!(restored[0].tabs.len(), 2);
    }
}
