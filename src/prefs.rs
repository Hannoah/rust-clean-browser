//! Persistent user interface preferences (`<app data>/prefs.json`):
//! theme mode override, bookmark bar visibility, and Reader Mode typography.

use crate::bookmarks::app_data_dir;
use crate::cleaner::ReaderOptions;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThemePreference {
    #[default]
    System,
    Light,
    Dark,
}

impl ThemePreference {
    pub fn next(self) -> Self {
        match self {
            Self::System => Self::Light,
            Self::Light => Self::Dark,
            Self::Dark => Self::System,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::System => tr!("시스템"),
            Self::Light => tr!("라이트"),
            Self::Dark => tr!("다크"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SearchEngine {
    #[default]
    Google,
    Naver,
    DuckDuckGo,
    Bing,
}

impl SearchEngine {
    pub const ALL: [Self; 4] = [Self::Google, Self::Naver, Self::DuckDuckGo, Self::Bing];

    pub fn id(self) -> &'static str {
        match self {
            Self::Google => "google",
            Self::Naver => "naver",
            Self::DuckDuckGo => "duckduckgo",
            Self::Bing => "bing",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        match id {
            "google" => Some(Self::Google),
            "naver" => Some(Self::Naver),
            "duckduckgo" => Some(Self::DuckDuckGo),
            "bing" => Some(Self::Bing),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Google => "Google",
            Self::Naver => "Naver",
            Self::DuckDuckGo => "DuckDuckGo",
            Self::Bing => "Bing",
        }
    }

    pub fn search_url(self, encoded_query: &str) -> String {
        match self {
            Self::Google => format!("https://www.google.com/search?q={encoded_query}"),
            Self::Naver => format!("https://search.naver.com/search.naver?query={encoded_query}"),
            Self::DuckDuckGo => format!("https://duckduckgo.com/?q={encoded_query}"),
            Self::Bing => format!("https://www.bing.com/search?q={encoded_query}"),
        }
    }

    pub fn is_search_url(url: &str) -> bool {
        url.starts_with("https://www.google.com/search?")
            || url.starts_with("https://search.naver.com/search.naver?")
            || url.starts_with("https://duckduckgo.com/?q=")
            || url.starts_with("https://www.bing.com/search?")
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct UiPrefs {
    pub theme: ThemePreference,
    pub search_engine: SearchEngine,
    pub show_bookmarks_bar: bool,
    pub reader: ReaderOptions,
    /// Upgrade `http://` navigations to `https://` automatically.
    pub https_only: bool,
    /// Width (logical px) of the docked AI assistant sidebar.
    pub sidebar_width: u32,
    /// Hosts remembered to always load in JS mode (WebView2).
    pub js_hosts: BTreeSet<String>,
    /// AI assistant message font size (px).
    pub chat_font_size: u32,
    /// Last automatic update check (Unix seconds, 0 = never).
    pub update_last_check: u64,
    /// Release tag the user chose to skip ("" = none).
    pub update_skipped: String,
    /// First-run welcome (browser import offer) was shown.
    pub onboarded: bool,
    /// UI language; `None` follows the OS language.
    pub language: Option<crate::i18n::Lang>,
    /// Hosts whose popups open as real popup windows, without the rate limit.
    pub popup_hosts: BTreeSet<String>,
    /// Most recently executed Command Palette actions (newest first, capped).
    pub palette_recent: Vec<String>,
    /// Enable the local loopback MCP bridge for external AI agents (default OFF).
    pub mcp_enabled: bool,
    /// Use Claude Haiku (Anthropic API if configured, else local `claude` CLI) for page translation.
    pub ai_translate: bool,
}

pub const DEFAULT_CHAT_FONT: u32 = 13;

impl Default for UiPrefs {
    fn default() -> Self {
        Self {
            theme: ThemePreference::System,
            search_engine: SearchEngine::Google,
            show_bookmarks_bar: true,
            reader: ReaderOptions::default(),
            https_only: false,
            sidebar_width: 380,
            js_hosts: BTreeSet::new(),
            chat_font_size: DEFAULT_CHAT_FONT,
            update_last_check: 0,
            update_skipped: String::new(),
            onboarded: false,
            language: None,
            popup_hosts: BTreeSet::new(),
            palette_recent: Vec::new(),
            mcp_enabled: false,
            ai_translate: false,
        }
    }
}

impl UiPrefs {
    pub fn host_key(url: &str) -> Option<String> {
        let parsed = url::Url::parse(url).ok()?;
        if !matches!(parsed.scheme(), "http" | "https") {
            return None;
        }
        parsed.host_str().map(|h| h.to_ascii_lowercase())
    }

    pub fn host_prefers_js(&self, url: &str) -> bool {
        Self::host_key(url).is_some_and(|h| self.js_hosts.contains(&h))
    }

    pub fn remember_js_host(&mut self, url: &str) {
        if let Some(host) = Self::host_key(url)
            && self.js_hosts.len() < 200
            && self.js_hosts.insert(host)
        {
            self.save();
        }
    }

    pub fn forget_js_host(&mut self, url: &str) {
        if let Some(host) = Self::host_key(url)
            && self.js_hosts.remove(&host)
        {
            self.save();
        }
    }

    /// Flips "allow popups" for the URL's host; returns the new state (`None` for non-web URLs).
    pub fn toggle_popup_host(&mut self, url: &str) -> Option<bool> {
        let host = Self::host_key(url)?;
        let allowed = if self.popup_hosts.remove(&host) {
            false
        } else {
            self.popup_hosts.insert(host)
        };
        self.save();
        Some(allowed)
    }

    /// Moves `action` to the front of recent Command Palette actions (max 6 saved).
    pub fn record_palette_action(&mut self, action: &str) {
        self.palette_recent.retain(|a| a != action);
        self.palette_recent.insert(0, action.to_string());
        self.palette_recent.truncate(6);
        self.save();
    }

    fn path() -> Option<PathBuf> {
        Some(app_data_dir()?.join("prefs.json"))
    }

    pub fn load() -> Self {
        let Some(path) = Self::path() else {
            return Self::default();
        };
        std::fs::read_to_string(path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) {
        let Some(path) = Self::path() else {
            return;
        };
        if let Ok(json) = serde_json::to_string_pretty(self) {
            let _ = crate::net::atomic_write_private(&path, json.as_bytes());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn js_hosts_remember_forget_and_ignore_non_http() {
        let mut prefs = UiPrefs::default();
        assert!(!prefs.host_prefers_js("https://Example.COM/a"));
        assert_eq!(
            UiPrefs::host_key("https://Example.COM/a").as_deref(),
            Some("example.com")
        );
        assert_eq!(UiPrefs::host_key("file:///C:/a.html"), None);
        assert_eq!(UiPrefs::host_key("rust://home"), None);
        prefs.js_hosts.insert("example.com".into());
        assert!(prefs.host_prefers_js("https://EXAMPLE.COM/b"));
    }
}
