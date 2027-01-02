//! `data-action` clicks from the browser UI and the async `AppEvent` queue.

use super::helpers::{arg_to_url, focus_main_window, primary_modifier, requires_js_engine};
use super::{AppEvent, BrowserApp};
use crate::bookmarks::BookmarkRootKind;
use crate::chrome_ui::{DownloadItem, DownloadStatus};
use crate::favicon;
use blitz_dom::Document;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};
use url::Url;
use winit::event_loop::ActiveEventLoop;

impl BrowserApp {
    fn start_bookmark_login(&mut self) {
        let Some(lock) = crate::bookmark_sync::lock().filter(|_| self.bookmark_sync_lock.is_none()) else {
            self.bookmark_sync_note(tr!("북마크 동기화 작업이 진행 중입니다"));
            return;
        };
        self.bookmark_sync_lock = Some(lock);
        self.bookmark_sync_due = None;
        let bus = self.bus.clone();
        tokio::spawn(async move {
            bus.send(AppEvent::BookmarkLoginDone(crate::bookmark_sync::login().await));
        });
        self.bookmark_sync_note(tr!("시스템 브라우저에서 Google 로그인을 완료하세요"));
    }

    fn finish_bookmark_login(&mut self, result: Result<crate::bookmark_sync::Session, String>) {
        let lock = self.bookmark_sync_lock.take();
        let result = result.and_then(|mut session| {
            let mut previous_token = None;
            if let Some(old) = crate::bookmark_sync::load() {
                if old.account != session.account {
                    tokio::spawn(crate::bookmark_sync::revoke(session.token));
                    return Err(tr!("이 프로필에 처음 연결한 Google 계정으로 로그인하세요").into());
                }
                session.base = old.base;
                if !old.token.is_empty() {
                    previous_token = Some(old.token);
                }
            }
            crate::bookmark_sync::save(&session)?;
            if let Some(token) = previous_token {
                tokio::spawn(crate::bookmark_sync::revoke(token));
            }
            Ok(())
        });
        drop(lock);
        match result {
            Ok(()) => self.sync_bookmarks(true, false),
            Err(err) => {
                self.bookmark_sync_note(&err);
                self.bookmark_sync_due = crate::bookmark_sync::load()
                    .filter(|s| !s.token.is_empty())
                    .map(|_| std::time::Instant::now() + std::time::Duration::from_secs(45));
            }
        }
    }

    pub(super) fn sync_bookmarks(&mut self, manual: bool, merge: bool) {
        if self.incognito {
            if manual {
                self.set_status_note(tr!("시크릿 창에서는 동기화를 사용할 수 없습니다"));
            }
            return;
        }
        self.bookmark_sync_due = None;
        let Some(lock) = crate::bookmark_sync::lock().filter(|_| self.bookmark_sync_lock.is_none()) else {
            if self.bookmark_sync_lock.is_none() {
                self.bookmark_sync_due = Some(std::time::Instant::now() + std::time::Duration::from_secs(45));
            }
            if manual {
                self.bookmark_sync_note(tr!("북마크 동기화 작업이 진행 중입니다"));
            }
            return;
        };
        let Some(session) = crate::bookmark_sync::load().filter(|s| !s.token.is_empty()) else {
            if manual {
                self.bookmark_sync_note(tr!("먼저 Google 계정으로 로그인하세요"));
            }
            return;
        };
        match crate::bookmarks::BookmarkStore::read_for_sync() {
            Ok(Some(stored)) if stored.snapshot() != self.bookmarks.snapshot() => {
                self.bookmarks = stored;
                self.rebuild_chrome();
            }
            Err(err) => {
                self.bookmark_sync_note(&err);
                return;
            }
            _ => {}
        }
        self.bookmark_sync_lock = Some(lock);
        let bus = self.bus.clone();
        let sent = self.bookmarks.snapshot();
        tokio::spawn(async move {
            let result = crate::bookmark_sync::sync(session, &sent, merge).await;
            bus.send(AppEvent::BookmarkSyncDone { sent, result, manual });
        });
    }

    fn finish_bookmark_sync(
        &mut self,
        sent: serde_json::Value,
        result: Result<crate::bookmark_sync::Outcome, String>,
        manual: bool,
    ) {
        use crate::bookmark_sync::{self, Outcome};
        let _lock = self.bookmark_sync_lock.take();
        self.bookmark_sync_due = Some(std::time::Instant::now() + std::time::Duration::from_secs(45));
        let result = result.and_then(|outcome| match outcome {
            Outcome::Conflict => Err(tr!("북마크 충돌 · 명령 팔레트에서 양쪽 북마크 합치기를 선택하세요").into()),
            Outcome::Synced(doc) => {
                let mut session = bookmark_sync::load().ok_or("Bookmark sync session unavailable")?;
                if sent != self.bookmarks.snapshot() && doc != sent {
                    return Err(tr!("동기화 중 북마크가 변경되었습니다. 다시 동기화하세요").into());
                }
                if doc != sent {
                    self.bookmarks.apply_synced(&doc)?;
                    if self.tabs[self.active_tab].url.starts_with("rust://bookmarks") {
                        self.reload_active_tab();
                    }
                    self.rebuild_chrome();
                }
                if session.base.as_ref() != Some(&doc) {
                    session.base = Some(doc);
                    bookmark_sync::save(&session)?;
                }
                Ok(())
            }
        });
        match result {
            Ok(()) if manual => self.bookmark_sync_note(tr!("북마크 동기화 완료")),
            Err(err) if err == bookmark_sync::SIGN_IN_AGAIN => {
                self.bookmark_sync_note(&err);
                self.bookmark_sync_due = None;
            }
            Err(err) if manual || err == tr!("북마크 충돌 · 명령 팔레트에서 양쪽 북마크 합치기를 선택하세요") =>
            {
                self.bookmark_sync_note(&err);
                if !manual {
                    self.bookmark_sync_due = None;
                }
            }
            _ => {}
        }
    }

    fn handle_mcp_call(
        &mut self,
        tool: String,
        args: serde_json::Value,
        reply: std::sync::mpsc::Sender<crate::mcp::McpReply>,
    ) {
        use crate::mcp::McpReply;
        let send = |ok: bool, text: String| {
            let _ = reply.send(McpReply { ok, text });
        };
        let str_arg = |k: &str| args.get(k).and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
        match tool.as_str() {
            "list_tabs" => {
                let items: Vec<serde_json::Value> = self
                    .tabs
                    .iter()
                    .enumerate()
                    .map(|(i, t)| {
                        serde_json::json!({
                            "index": i,
                            "title": t.title,
                            "url": t.url,
                            "active": i == self.active_tab,
                            "pinned": t.pinned,
                            "js_mode": t.js_mode,
                        })
                    })
                    .collect();
                send(
                    true,
                    serde_json::to_string_pretty(&items).unwrap_or_else(|_| "[]".into()),
                );
            }
            "switch_tab" => {
                let Some(idx) = args.get("index").and_then(|v| v.as_u64()).map(|n| n as usize) else {
                    send(false, "missing integer 'index'".into());
                    return;
                };
                if idx >= self.tabs.len() {
                    send(false, format!("index {idx} out of range (tabs: {})", self.tabs.len()));
                    return;
                }
                self.switch_tab(idx);
                let tab = &self.tabs[self.active_tab];
                send(true, format!("switched to tab {idx}: {} ({})", tab.title, tab.url));
            }
            "open_tab" => {
                let url = str_arg("url");
                if !crate::mcp::is_allowed_url(&url) {
                    send(false, format!("blocked or invalid URL: {url}"));
                    return;
                }
                self.open_new_tab(&url);
                send(true, format!("opened tab {}: {url}", self.active_tab));
            }
            "navigate" => {
                let url = str_arg("url");
                if !crate::mcp::is_allowed_url(&url) {
                    send(false, format!("blocked or invalid URL: {url}"));
                    return;
                }
                self.navigate_current(&url);
                send(true, format!("navigating tab {} to {url}", self.active_tab));
            }
            "get_page_text" => {
                let max_chars = args
                    .get("max_chars")
                    .and_then(|v| v.as_u64())
                    .map_or(16_000usize, |n| (n as usize).clamp(200, 60_000));
                if let Some(wv) = &self.active_webview {
                    let js = format!(
                        "(function(){{var t=(document.body&&document.body.innerText)||'';return JSON.stringify({{title:document.title||'',url:location.href,text:t.slice(0,{max_chars})}});}})()"
                    );
                    let reply_cb = reply.clone();
                    if let Err(e) = wv.evaluate_script_with_callback(&js, move |raw| {
                        let parsed = serde_json::from_str::<serde_json::Value>(&raw)
                            .ok()
                            .and_then(|v| match v {
                                serde_json::Value::String(s) => serde_json::from_str(&s).ok(),
                                other => Some(other),
                            });
                        if let Some(v) = parsed {
                            let title = v["title"].as_str().unwrap_or("");
                            let url = v["url"].as_str().unwrap_or("");
                            let text = v["text"].as_str().unwrap_or("");
                            let _ = reply_cb.send(McpReply {
                                ok: true,
                                text: format!("Title: {title}\nURL: {url}\n\n{text}"),
                            });
                        } else {
                            let _ = reply_cb.send(McpReply { ok: true, text: raw });
                        }
                    }) {
                        send(false, format!("script error: {e}"));
                    }
                } else {
                    let tab = &self.tabs[self.active_tab];
                    let body = tab
                        .raw_html
                        .as_deref()
                        .map(|h| crate::chat::extract_page_context_from_html(h, &tab.title, &tab.url).text)
                        .unwrap_or_default();
                    let clipped: String = body.chars().take(max_chars).collect();
                    send(true, format!("Title: {}\nURL: {}\n\n{clipped}", tab.title, tab.url));
                }
            }
            "find_in_page" => {
                let text = str_arg("text");
                if text.is_empty() {
                    send(false, "missing 'text'".into());
                    return;
                }
                if let Some(wv) = &self.active_webview {
                    let js = crate::i18n::localize(&crate::chat::find_in_page_js(&text));
                    let reply_cb = reply.clone();
                    if let Err(e) = wv.evaluate_script_with_callback(&js, move |raw| {
                        let _ = reply_cb.send(McpReply { ok: true, text: raw });
                    }) {
                        send(false, format!("script error: {e}"));
                    }
                } else {
                    let tab = &self.tabs[self.active_tab];
                    let body = tab
                        .raw_html
                        .as_deref()
                        .map(|h| crate::chat::extract_page_context_from_html(h, &tab.title, &tab.url).text)
                        .unwrap_or_default();
                    let want = text.to_lowercase();
                    let lower = body.to_lowercase();
                    let count = lower.matches(&want).count();
                    send(
                        count > 0,
                        if count > 0 {
                            format!("{count} matches for \"{text}\"")
                        } else {
                            format!("no matches for \"{text}\"")
                        },
                    );
                }
            }
            "click_selector" => {
                let selector = str_arg("selector");
                if selector.is_empty() {
                    send(false, "missing 'selector'".into());
                    return;
                }
                let Some(wv) = &self.active_webview else {
                    send(false, "click_selector requires a JS-mode tab".into());
                    return;
                };
                let sel_js = serde_json::to_string(&selector).unwrap_or_else(|_| "\"\"".into());
                let js = format!(
                    "(function(){{try{{{hl}var el=document.querySelector({sel_js});if(!el)return JSON.stringify({{ok:false,msg:'not found'}});hi(el);el.click();return JSON.stringify({{ok:true,msg:'clicked '+(el.tagName||'element')}});}}catch(e){{return JSON.stringify({{ok:false,msg:String(e)}});}}}})()",
                    hl = crate::chat::AGENT_HIGHLIGHT_FN,
                );
                let reply_cb = reply.clone();
                if let Err(e) = wv.evaluate_script_with_callback(&js, move |raw| {
                    let _ = reply_cb.send(McpReply { ok: true, text: raw });
                }) {
                    send(false, format!("script error: {e}"));
                }
            }
            "fill_form" => {
                let Some(wv) = &self.active_webview else {
                    send(false, "fill_form requires a JS-mode tab".into());
                    return;
                };
                let Some(arr) = args.get("fields").and_then(|v| v.as_array()) else {
                    send(false, "missing array 'fields'".into());
                    return;
                };
                let pairs: Vec<(usize, String)> = arr
                    .iter()
                    .filter_map(|f| {
                        Some((
                            f.get("index")?.as_u64()? as usize,
                            f.get("value")?.as_str()?.to_string(),
                        ))
                    })
                    .collect();
                if pairs.is_empty() {
                    send(false, "fields array was empty or invalid".into());
                    return;
                }
                let js = crate::i18n::localize(&crate::chat::fill_form_js(&pairs));
                let reply_cb = reply.clone();
                if let Err(e) = wv.evaluate_script_with_callback(&js, move |raw| {
                    let _ = reply_cb.send(McpReply { ok: true, text: raw });
                }) {
                    send(false, format!("script error: {e}"));
                }
            }
            "search_bookmarks" => {
                let query = str_arg("query");
                let hits: Vec<_> = self
                    .bookmarks
                    .search(&query)
                    .into_iter()
                    .take(20)
                    .map(|b| serde_json::json!({ "title": b.title, "url": b.url, "note": b.note }))
                    .collect();
                send(
                    true,
                    serde_json::to_string_pretty(&hits).unwrap_or_else(|_| "[]".into()),
                );
            }
            "add_bookmark" => {
                let url = str_arg("url");
                let title = str_arg("title");
                let note = str_arg("note");
                match self.bookmarks.add_or_update(&title, &url, &note) {
                    Ok(added) => {
                        self.rebuild_chrome();
                        send(
                            true,
                            if added {
                                "bookmark added".into()
                            } else {
                                "bookmark updated".into()
                            },
                        );
                    }
                    Err(e) => send(false, e),
                }
            }
            "update_bookmark" => {
                let url = str_arg("url");
                let title = args.get("title").and_then(|v| v.as_str());
                let note = args.get("note").and_then(|v| v.as_str());
                match self.bookmarks.update_by_url(&url, title, note) {
                    Ok(true) => {
                        self.rebuild_chrome();
                        send(true, "bookmark updated".into());
                    }
                    Ok(false) => send(false, "bookmark not found".into()),
                    Err(e) => send(false, e),
                }
            }
            "delete_bookmark" => {
                let url = str_arg("url");
                match self.bookmarks.remove_url(&url) {
                    Ok(true) => {
                        self.rebuild_chrome();
                        send(true, "bookmark deleted".into());
                    }
                    Ok(false) => send(false, "bookmark not found".into()),
                    Err(e) => send(false, e),
                }
            }
            "get_settings" => {
                let json = self.settings_snapshot_json();
                send(
                    true,
                    serde_json::to_string_pretty(&json).unwrap_or_else(|_| "{}".into()),
                );
            }
            "update_settings" => {
                if let Some(map) = args.as_object() {
                    let applied = self.apply_settings_patch(map);
                    send(true, applied);
                } else {
                    send(false, "args must be a JSON object".into());
                }
            }
            "search_history" => {
                let query = str_arg("query");
                let hits: Vec<_> = self
                    .history
                    .search_history(&query, 20)
                    .into_iter()
                    .map(|h| serde_json::json!({ "title": h.title, "url": h.url, "count": h.count }))
                    .collect();
                send(
                    true,
                    serde_json::to_string_pretty(&hits).unwrap_or_else(|_| "[]".into()),
                );
            }
            other => send(false, format!("unknown tool: {other}")),
        }
    }

    pub(in crate::app) fn settings_snapshot_json(&self) -> serde_json::Value {
        serde_json::json!({
            "theme": match self.prefs.theme {
                crate::prefs::ThemePreference::System => "system",
                crate::prefs::ThemePreference::Light => "light",
                crate::prefs::ThemePreference::Dark => "dark",
            },
            "search_engine": self.prefs.search_engine.id(),
            "language": crate::i18n::current().code(),
            "show_bookmarks_bar": self.prefs.show_bookmarks_bar,
            "tracker_filter": self.net_provider.is_filter_enabled(),
            "https_only": self.prefs.https_only,
            "zoom": self.tabs.get(self.active_tab).map_or(1.0, |t| t.zoom),
            "reader": self.prefs.reader,
            "js_hosts": self.prefs.js_hosts,
            "popup_hosts": self.prefs.popup_hosts,
            "mcp_enabled": self.prefs.mcp_enabled,
        })
    }

    /// Applies a validated subset of non-secret browser settings from an agent (built-in or MCP).
    pub(in crate::app) fn apply_settings_patch(&mut self, map: &serde_json::Map<String, serde_json::Value>) -> String {
        use crate::cleaner::{ReaderFont, ReaderTheme, ReaderWidth};
        let mut changed: Vec<String> = Vec::new();
        let mut prefs_dirty = false;
        let mut reload_reader = false;

        if let Some(theme_s) = map.get("theme").and_then(|v| v.as_str()) {
            let t = match theme_s.to_ascii_lowercase().as_str() {
                "system" => Some(crate::prefs::ThemePreference::System),
                "light" => Some(crate::prefs::ThemePreference::Light),
                "dark" => Some(crate::prefs::ThemePreference::Dark),
                _ => None,
            };
            if let Some(t) = t {
                self.set_theme(t);
                changed.push(format!("theme={theme_s}"));
            }
        }
        if let Some(engine_s) = map.get("search_engine").and_then(|v| v.as_str())
            && let Some(e) = crate::prefs::SearchEngine::from_id(&engine_s.to_ascii_lowercase())
        {
            self.prefs.search_engine = e;
            prefs_dirty = true;
            changed.push(format!("search_engine={}", e.id()));
        }
        if let Some(lang_s) = map.get("language").and_then(|v| v.as_str())
            && let Some(l) = crate::i18n::Lang::from_code(lang_s)
        {
            self.set_language(l);
            changed.push(format!("language={}", l.code()));
        }
        if let Some(on) = map.get("show_bookmarks_bar").and_then(|v| v.as_bool()) {
            self.prefs.show_bookmarks_bar = on;
            prefs_dirty = true;
            self.sync_viewports();
            changed.push(format!("show_bookmarks_bar={on}"));
        }
        if let Some(on) = map.get("tracker_filter").and_then(|v| v.as_bool()) {
            if self.net_provider.is_filter_enabled() != on {
                self.net_provider.toggle_filter();
            }
            changed.push(format!("tracker_filter={on}"));
        }
        if let Some(on) = map.get("https_only").and_then(|v| v.as_bool()) {
            self.prefs.https_only = on;
            prefs_dirty = true;
            changed.push(format!("https_only={on}"));
        }
        if let Some(z) = map.get("zoom").and_then(|v| v.as_f64())
            && z.is_finite()
        {
            self.set_zoom(z as f32);
            changed.push(format!("zoom={:.1}", z.clamp(0.3, 3.0)));
        }
        if let Some(rt) = map.get("reader_theme").and_then(|v| v.as_str()) {
            let v = match rt.to_ascii_lowercase().as_str() {
                "auto" => Some(ReaderTheme::Auto),
                "light" => Some(ReaderTheme::Light),
                "sepia" => Some(ReaderTheme::Sepia),
                "dark" => Some(ReaderTheme::Dark),
                _ => None,
            };
            if let Some(v) = v {
                self.prefs.reader.theme = v;
                prefs_dirty = true;
                reload_reader = true;
                changed.push(format!("reader_theme={rt}"));
            }
        }
        if let Some(rf) = map.get("reader_font").and_then(|v| v.as_str()) {
            let v = match rf.to_ascii_lowercase().as_str() {
                "sans" => Some(ReaderFont::Sans),
                "serif" => Some(ReaderFont::Serif),
                _ => None,
            };
            if let Some(v) = v {
                self.prefs.reader.font = v;
                prefs_dirty = true;
                reload_reader = true;
                changed.push(format!("reader_font={rf}"));
            }
        }
        if let Some(rw) = map.get("reader_width").and_then(|v| v.as_str()) {
            let v = match rw.to_ascii_lowercase().as_str() {
                "narrow" => Some(ReaderWidth::Narrow),
                "medium" => Some(ReaderWidth::Medium),
                "wide" => Some(ReaderWidth::Wide),
                _ => None,
            };
            if let Some(v) = v {
                self.prefs.reader.width = v;
                prefs_dirty = true;
                reload_reader = true;
                changed.push(format!("reader_width={rw}"));
            }
        }
        if let Some(rs) = map.get("reader_size").and_then(|v| v.as_u64()) {
            let sz = (rs as u32).clamp(13, 28);
            self.prefs.reader.font_size = sz;
            prefs_dirty = true;
            reload_reader = true;
            changed.push(format!("reader_size={sz}"));
        }
        if !self.incognito {
            if let Some(h) = map.get("add_js_host").and_then(|v| v.as_str())
                && let Some(key) = crate::prefs::UiPrefs::host_key(h)
            {
                self.prefs.js_hosts.insert(key.clone());
                prefs_dirty = true;
                changed.push(format!("add_js_host={key}"));
            }
            if let Some(h) = map.get("remove_js_host").and_then(|v| v.as_str())
                && let Some(key) = crate::prefs::UiPrefs::host_key(h)
            {
                self.prefs.js_hosts.remove(&key);
                prefs_dirty = true;
                changed.push(format!("remove_js_host={key}"));
            }
        }
        if prefs_dirty && !self.incognito {
            self.prefs.save();
        }
        if reload_reader && self.tabs.get(self.active_tab).is_some_and(|t| t.reader_mode) {
            self.load_active_tab(false, None);
        } else {
            self.rebuild_chrome();
        }
        if changed.is_empty() {
            "no recognized settings changed".to_string()
        } else {
            format!("updated: {}", changed.join(", "))
        }
    }

    fn logout_bookmark_sync(&mut self) {
        let Some(_lock) = crate::bookmark_sync::lock().filter(|_| self.bookmark_sync_lock.is_none()) else {
            self.bookmark_sync_note(tr!("북마크 동기화 작업이 진행 중입니다"));
            return;
        };
        if let Some(mut session) = crate::bookmark_sync::load() {
            let token = std::mem::take(&mut session.token);
            if let Err(err) = crate::bookmark_sync::save(&session) {
                self.bookmark_sync_note(&err);
                return;
            }
            if !token.is_empty() {
                tokio::spawn(crate::bookmark_sync::revoke(token));
            }
        }
        self.bookmark_sync_due = None;
        self.bookmark_sync_note(tr!("북마크 동기화 연결 해제됨"));
    }

    fn bookmark_sync_note(&mut self, message: &str) {
        self.set_status_note(message);
        self.rebuild_chrome();
    }

    /// Translate the page (Korean <-> English, direction auto-detected) or restore the original.
    pub(super) fn print_active_tab(&mut self) {
        if let Some(wv) = &self.active_webview {
            if let Err(err) = wv.print() {
                self.set_status_note(&format!("{} ({err})", tr!("인쇄할 수 없습니다")));
            }
        } else {
            self.set_status_note(tr!("인쇄는 JS 모드 페이지에서 사용할 수 있습니다"));
        }
    }

    pub(super) fn toggle_translate(&mut self) {
        self.ensure_active_valid();
        let idx = self.active_tab;
        let tab_id = self.tabs[idx].id;
        // JS-mode page: translate the live DOM's text (or restore it).
        if self.tabs[idx].js_mode
            && let Some(wv) = &self.active_webview
        {
            let bus = self.bus.clone();
            let _ = wv.evaluate_script_with_callback(crate::translate::WEB_TOGGLE_JS, move |json| {
                bus.send(AppEvent::WebTranslateTexts { tab_id, json });
            });
            return;
        }
        let tab = &mut self.tabs[idx];
        if tab.translated.take().is_some() {
            if let Some(raw) = tab.raw_html.clone() {
                let url = tab.url.clone();
                let scroll = self.current_scroll_y();
                self.apply_html_to_tab(idx, url, raw, Some(scroll));
            }
            self.set_status_note(tr!("원문으로 복원됨"));
            return self.rebuild_chrome();
        }
        let Some(raw) = tab
            .raw_html
            .clone()
            .filter(|_| !tab.js_mode && !tab.url.starts_with("rust://") && !tab.url.starts_with("file://"))
        else {
            self.set_status_note(tr!(
                "번역은 Clean 모드의 http(s) 웹 페이지에서만 가능 (JS/로컬 파일 제외)"
            ));
            return self.rebuild_chrome();
        };
        let segs = crate::translate::segments(&raw);
        let blocks = crate::translate::html_blocks(&raw);
        if segs.is_empty() || blocks.is_empty() {
            self.set_status_note(tr!("번역할 텍스트가 없음"));
            return self.rebuild_chrome();
        }
        let Some(tl) = crate::translate::target_lang(&segs, crate::i18n::current()) else {
            self.set_status_note(tr!("이미 사용 중인 언어로 된 페이지입니다"));
            return self.rebuild_chrome();
        };
        let sl = crate::translate::source_lang(&segs);
        let use_haiku = self.prefs.ai_translate;
        self.set_status_note(&tr!("{lang}로 번역 중…", lang = crate::translate::lang_name(tl)));
        self.rebuild_chrome();
        let bus = self.bus.clone();
        let payloads = blocks.iter().map(|b| b.payload.clone()).collect();
        tokio::spawn(async move {
            let result = crate::translate::translate_with_engine(payloads, sl, tl, true, use_haiku)
                .await
                .map(|tr| Arc::<str>::from(crate::translate::apply_html_blocks(&raw, &blocks, &tr)));
            bus.send(AppEvent::Translated {
                tab_id,
                source: raw,
                tl,
                result,
            });
        });
    }

    /// Checks GitHub Releases for a newer build (`manual` toasts every outcome,
    /// automatic checks only announce an actual update). Throttled to once a day.
    pub(super) fn maybe_check_for_updates(&mut self, manual: bool) {
        if self.update_busy || self.update_info.is_some() {
            return;
        }
        let now = crate::update::now_secs();
        if !manual && !crate::update::should_check(self.prefs.update_last_check, now) {
            return;
        }
        self.update_busy = true;
        if manual {
            self.set_status_note(tr!("업데이트 확인 중…"));
            self.rebuild_chrome();
        }
        let bus = self.bus.clone();
        tokio::spawn(async move {
            let outcome = crate::update::fetch_latest(env!("CARGO_PKG_VERSION")).await;
            bus.send(AppEvent::UpdateCheckDone { manual, outcome });
        });
    }

    pub(super) fn on_update_check_done(
        &mut self,
        manual: bool,
        outcome: Result<Option<crate::update::UpdateInfo>, String>,
    ) {
        self.update_busy = false;
        self.prefs.update_last_check = crate::update::now_secs();
        self.prefs.save();
        match outcome {
            Ok(Some(info)) => {
                if self.prefs.update_skipped == info.version {
                    return;
                }
                self.update_info = Some(info.clone());
                self.set_status_note(&tr!(
                    "새 버전 {ver} 나옴 · 상단 업데이트 버튼으로 설치",
                    ver = info.version
                ));
                self.rebuild_chrome();
            }
            Ok(None) => {
                if manual {
                    self.set_status_note(tr!("최신 버전입니다"));
                    self.rebuild_chrome();
                }
            }
            Err(e) => {
                if manual {
                    let short: String = e.chars().take(120).collect();
                    self.set_status_note(&short);
                    self.rebuild_chrome();
                }
            }
        }
    }

    /// Download and prepare the update off the UI thread.
    pub(super) fn apply_update(&mut self) {
        let Some(info) = self.update_info.clone() else {
            self.set_status_note(tr!("설치할 업데이트가 없습니다"));
            return self.rebuild_chrome();
        };
        if self.update_busy {
            return;
        }
        self.update_busy = true;
        self.set_status_note(tr!("업데이트 다운로드 중…"));
        self.rebuild_chrome();
        let bus = self.bus.clone();
        tokio::spawn(async move {
            let result = crate::update::download_setup(&info).await;
            bus.send(AppEvent::UpdateDownloadDone(result));
        });
    }

    fn on_update_download_done(
        &mut self,
        result: Result<std::path::PathBuf, String>,
        event_loop: &dyn ActiveEventLoop,
    ) {
        self.update_busy = false;
        match result {
            Ok(path) => match crate::update::launch_installer(&path) {
                Ok(()) if cfg!(target_os = "macos") => return self.exit_app(event_loop),
                Ok(()) => self.set_status_note(tr!("설치 프로그램을 실행했습니다")),
                Err(e) => self.set_status_note(&e),
            },
            Err(e) => self.set_status_note(&e),
        }
        self.rebuild_chrome();
    }

    /// Runs a minimal 1-token request against the active API provider to prove the
    /// endpoint, key, and model work end to end. The result shows in the settings
    /// card; it never touches CLI binaries.
    pub(super) fn test_api_connection(&mut self) {
        if self.chat_config.provider.is_cli() {
            return;
        }
        if self.api_test_busy {
            return;
        }
        self.api_test_busy = true;
        self.set_status_note(tr!("연결 테스트 중…"));
        self.rebuild_chrome();
        self.last_sidebar_html.clear();
        self.rebuild_sidebar_now(false);
        let config = self.chat_config.clone();
        let bus = self.bus.clone();
        tokio::spawn(async move {
            let flag = std::sync::atomic::AtomicBool::new(false);
            let result = crate::chat::test_api_connection(&config, &flag).await;
            let (ok, detail) = match result {
                Ok(summary) => (true, summary),
                Err(e) => (false, e),
            };
            bus.send(AppEvent::ApiTestDone {
                provider: config.provider.id().to_string(),
                ok,
                detail,
            });
        });
    }

    pub(super) fn on_api_test_done(&mut self, provider: String, ok: bool, detail: String) {
        self.api_test_busy = false;
        self.api_conn = Some((provider, ok, detail.clone()));
        let short: String = detail.chars().take(120).collect();
        self.set_status_note(&short);
        self.rebuild_chrome();
        self.last_sidebar_html.clear();
        self.rebuild_sidebar_now(false);
    }

    /// Hides the pending update until its version is superseded by a newer one.
    pub(super) fn skip_update(&mut self) {
        if let Some(info) = self.update_info.take() {
            self.prefs.update_skipped = info.version;
            self.prefs.save();
            self.set_status_note(tr!("이 버전 건너뛰기"));
        }
        self.rebuild_chrome();
    }

    /// Copy the active page's citation (`ieee`/`apa`/`slide`/`mla`) to the clipboard.
    fn copy_citation(&mut self, style: &str) {
        self.ensure_active_valid();
        let tab = &self.tabs[self.active_tab];
        let msg = match crate::cite::citation(style, &tab.title, &tab.url, tab.raw_html.as_deref()) {
            Some(text) => match arboard::Clipboard::new().and_then(|mut c| c.set_text(text)) {
                Ok(()) => tr!("출처가 클립보드에 복사됨"),
                Err(_) => tr!("클립보드 접근 실패"),
            },
            None => tr!("웹 페이지에서만 출처를 만들 수 있음"),
        };
        self.set_status_note(msg);
        self.rebuild_chrome();
    }

    pub(super) fn handle_chrome_action(&mut self, action: &str, event_loop: &dyn ActiveEventLoop) {
        if let Some(rest) = action.strip_prefix("tab:") {
            if let Ok(idx) = rest.parse() {
                self.switch_tab(idx);
            }
        } else if let Some(rest) = action.strip_prefix("close-tab:") {
            if let Ok(idx) = rest.parse() {
                self.close_tab(idx, Some(event_loop));
            }
        } else if let Some(rest) = action.strip_prefix("toggle-mute:") {
            if let Ok(idx) = rest.parse() {
                self.toggle_tab_mute(idx);
            }
        } else if let Some(rest) = action.strip_prefix("tab-group-toggle:") {
            if let Ok(gid) = rest.parse() {
                self.toggle_tab_group_collapse(gid);
            }
        } else if let Some(rest) = action.strip_prefix("tab-group-new:") {
            if let Ok(idx) = rest.parse() {
                self.create_tab_group_for(idx);
            }
        } else if let Some(rest) = action.strip_prefix("tab-group-ungroup:") {
            if let Ok(idx) = rest.parse() {
                self.move_tab_to_group(idx, None);
            }
        } else if let Some(rest) = action.strip_prefix("tab-group-move:") {
            if let Some((i, g)) = rest.split_once(':')
                && let (Ok(idx), Ok(gid)) = (i.parse(), g.parse())
            {
                self.move_tab_to_group(idx, Some(gid));
            }
        } else if let Some(rest) = action.strip_prefix("tab-group-add-tab:") {
            if let Ok(gid) = rest.parse() {
                self.add_tab_to_group(gid);
            }
        } else if let Some(rest) = action.strip_prefix("tab-group-delete:") {
            if let Ok(gid) = rest.parse() {
                self.ungroup_tab_group(gid);
            }
        } else if let Some(rest) = action.strip_prefix("tab-group-close:") {
            if let Ok(gid) = rest.parse() {
                self.close_tab_group(gid, event_loop);
            }
        } else if let Some(rest) = action.strip_prefix("tab-group-color:") {
            if let Some((g, c)) = rest.split_once(':')
                && let (Ok(gid), Some(color)) = (g.parse::<u64>(), crate::tabs::TabGroupColor::from_key(c))
                && let Some(grp) = self.tab_groups.iter_mut().find(|x| x.id == gid)
            {
                grp.color = color;
                self.rebuild_chrome();
            }
        } else if let Some(style) = action.strip_prefix("cite:") {
            self.copy_citation(style);
        } else if let Some(code) = action.strip_prefix("lang:") {
            if let Some(lang) = crate::i18n::Lang::from_code(code) {
                self.set_language(lang);
            }
        } else if let Some(mode) = action.strip_prefix("theme:") {
            let theme = match mode {
                "light" => Some(crate::prefs::ThemePreference::Light),
                "dark" => Some(crate::prefs::ThemePreference::Dark),
                "system" => Some(crate::prefs::ThemePreference::System),
                _ => None,
            };
            if let Some(t) = theme {
                self.set_theme(t);
            }
        } else if let Some(url) = action.strip_prefix("nav-bg:") {
            self.open_background_tab(url);
        } else if let Some(url) = action.strip_prefix("nav:") {
            self.navigate_current(url);
        } else if let Some(rest) = action.strip_prefix("bm-popup:bar:") {
            if let Ok(idx) = rest.parse::<usize>() {
                let title = self
                    .bookmarks
                    .resolve_folder(BookmarkRootKind::Bar, &[idx])
                    .map_or_else(|| "Folder".to_string(), |(t, _)| t);
                self.queue_popup(action, BookmarkRootKind::Bar, vec![idx], 0, title);
            }
        } else if let Some(rest) = action.strip_prefix("bm-popup:overflow:") {
            if let Ok(offset) = rest.parse() {
                self.queue_popup(
                    action,
                    BookmarkRootKind::Bar,
                    Vec::new(),
                    offset,
                    tr!("북마크 더보기").into(),
                );
            }
        } else {
            match action {
                "new-tab" => {
                    self.open_new_tab("rust://home");
                    self.focus_url_bar();
                }
                "new-window" => self.open_new_window(None),
                "new-incognito" => self.open_new_incognito_window(None),
                "toggle-fullscreen" => self.toggle_user_fullscreen(),
                "open-clear-data" => self.open_clear_data_popup(event_loop),
                "copy-url" => {
                    let u = self.tabs[self.active_tab].url.clone();
                    if arboard::Clipboard::new().and_then(|mut c| c.set_text(u)).is_ok() {
                        self.url_copied_until =
                            Some(std::time::Instant::now() + std::time::Duration::from_millis(1400));
                        self.set_status_note(tr!("주소가 복사되었습니다"));
                    } else {
                        self.set_status_note(tr!("클립보드 복사 실패"));
                    }
                    self.rebuild_chrome();
                }
                "add-reading-list" => {
                    self.ensure_active_valid();
                    let (url, title) = (
                        self.tabs[self.active_tab].url.clone(),
                        self.tabs[self.active_tab].title.clone(),
                    );
                    if self.incognito {
                        self.set_status_note(tr!("시크릿 창에서는 저장할 수 없습니다"));
                    } else if !(url.starts_with("http://") || url.starts_with("https://")) {
                        self.set_status_note(tr!("웹 페이지에서만 추가할 수 있습니다"));
                    } else if self.reading_list.add(&url, &title) {
                        self.set_status_note(tr!("읽기 목록에 추가됨"));
                    } else {
                        self.set_status_note(tr!("읽기 목록에 업데이트됨"));
                    }
                    self.rebuild_chrome();
                }
                "toggle-mute-active" => self.toggle_tab_mute(self.active_tab),
                "tab-group-new-active" => self.create_tab_group_for(self.active_tab),
                "back" => self.history_step(false),
                "forward" => self.history_step(true),
                "reload" => self.reload_active_tab(),
                "toggle-bookmark" => {
                    self.ensure_active_valid();
                    let tab = &self.tabs[self.active_tab];
                    match self.bookmarks.toggle_custom(&tab.title, &tab.url) {
                        Ok(true) => self.set_status_note(tr!("북마크 추가됨")),
                        Ok(false) => self.set_status_note(tr!("북마크 해제됨")),
                        Err(err) => self.set_status_note(&err),
                    }
                    self.rebuild_chrome();
                }
                "translate" => self.toggle_translate(),
                "print-page" => self.print_active_tab(),
                "duplicate-tab" => self.duplicate_tab(self.active_tab),
                "toggle-pin-tab" => self.toggle_pin_tab(self.active_tab),
                "tab-reopen" => self.reopen_closed_tab(),
                "apply-update" => self.apply_update(),
                "toggle-popups" => {
                    let url = self.tabs[self.active_tab].url.clone();
                    match self.prefs.toggle_popup_host(&url) {
                        Some(allowed) => {
                            if let Ok(mut s) = self.popup_hosts.lock() {
                                s.clone_from(&self.prefs.popup_hosts);
                            }
                            self.set_status_note(if allowed {
                                tr!("이 사이트의 팝업을 허용했습니다")
                            } else {
                                tr!("이 사이트의 팝업 허용을 해제했습니다")
                            });
                        }
                        None => self.set_status_note(tr!("웹 페이지에서만 설정할 수 있습니다")),
                    }
                    self.rebuild_chrome();
                }
                "open-blocked-popup" => {
                    if let Some(url) = self.blocked_popup.take() {
                        self.open_popup_window(&url, None);
                    }
                    self.rebuild_chrome();
                }
                "check-updates" => self.maybe_check_for_updates(true),
                "bookmark-sync-login" => self.start_bookmark_login(),
                "bookmark-sync-now" => self.sync_bookmarks(true, false),
                "bookmark-sync-merge" => self.sync_bookmarks(true, true),
                "bookmark-sync-logout" => self.logout_bookmark_sync(),
                "skip-update" => self.skip_update(),
                "chat-test-connection" => self.test_api_connection(),
                "toggle-js" => self.toggle_js_mode(),
                "toggle-reader" => self.toggle_reader_mode(),
                "toggle-filter" => {
                    self.net_provider.toggle_filter();
                    let on = self.net_provider.is_filter_enabled();
                    self.set_status_note(if on {
                        tr!("트래커 차단 켜짐")
                    } else {
                        tr!("트래커 차단 꺼짐")
                    });
                    self.rebuild_chrome();
                }
                "toggle-https-only" => {
                    self.prefs.https_only = !self.prefs.https_only;
                    self.prefs.save();
                    let on = self.prefs.https_only;
                    self.set_status_note(if on {
                        tr!("HTTPS-Only 켜짐")
                    } else {
                        tr!("HTTPS-Only 꺼짐")
                    });
                    self.rebuild_chrome();
                }
                "toggle-ai-translate" => {
                    self.prefs.ai_translate = !self.prefs.ai_translate;
                    self.prefs.save();
                    let on = self.prefs.ai_translate;
                    self.set_status_note(if on {
                        tr!("AI 번역 (Haiku) 켜짐")
                    } else {
                        tr!("기본 번역 (Google)으로 전환됨")
                    });
                    self.rebuild_chrome();
                }
                "toggle-mcp" => {
                    self.prefs.mcp_enabled = !self.prefs.mcp_enabled;
                    self.prefs.save();
                    if self.prefs.mcp_enabled {
                        let mcp_bus = self.bus.clone();
                        let started = crate::mcp::start(move |tool, args, reply| {
                            mcp_bus.send(AppEvent::McpCall { tool, args, reply });
                        });
                        if !started {
                            self.prefs.mcp_enabled = false;
                            self.prefs.save();
                        }
                        self.set_status_note(if started {
                            tr!("MCP 브리지 켜짐 (로컬 전용)")
                        } else {
                            tr!("MCP 브리지를 시작하지 못했습니다")
                        });
                    } else {
                        crate::mcp::stop();
                        self.set_status_note(tr!("MCP 브리지 꺼짐"));
                    }
                    self.rebuild_chrome();
                }
                "open-settings" => self.toggle_settings_popup(event_loop),
                "open-palette" => self.open_command_palette(event_loop),
                "open-find" => self.open_find_bar(event_loop),
                "open-downloads" => self.toggle_downloads_popup(event_loop),
                "cycle-theme" => self.cycle_theme(),
                "toggle-bm-bar" => self.toggle_bookmarks_bar(),
                "toggle-sidebar" => self.toggle_sidebar(),
                "chat-summarize-page" => self.open_sidebar_and_summarize(),
                "trim-memory" => {
                    crate::memory::trim_process_working_set();
                    self.cached_ram_at = None;
                    let mb = self.cached_working_set_mb();
                    #[cfg(any(target_os = "windows", target_os = "macos"))]
                    let msg = tr!("메모리 정리됨 · {mb} MB", mb = format!("{mb:.0}"));
                    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
                    let msg = tr!("메모리 측정됨 · {mb} MB (Linux 자동 회수)", mb = format!("{mb:.0}"));
                    self.set_status_note(&msg);
                    self.rebuild_chrome();
                }
                other if other.starts_with("search-engine:") => {
                    if let Some(id) = other.strip_prefix("search-engine:")
                        && let Some(engine) = crate::prefs::SearchEngine::from_id(id)
                    {
                        self.prefs.search_engine = engine;
                        self.prefs.save();
                        self.set_status_note(&tr!("검색 엔진: {engine}", engine = engine.label()));
                        self.rebuild_chrome();
                    }
                }
                "dismiss-toast" => {
                    self.status_note = None;
                    self.status_note_until = None;
                    self.rebuild_chrome();
                }
                "reopen-tab" => self.reopen_closed_tab(),
                "close-current-tab" => {
                    self.ensure_active_valid();
                    self.close_tab(self.active_tab, Some(event_loop))
                }
                "sync-chrome" => {
                    let msg = match self.bookmarks.import_from_chrome() {
                        Ok(n) => tr!("Chrome 북마크 {n}개 가져옴", n = n),
                        Err(e) => e,
                    };
                    self.set_status_note(&msg);
                    self.ensure_active_valid();
                    let url = &self.tabs[self.active_tab].url;
                    if url.starts_with("rust://bookmarks") || url == "rust://home" {
                        self.load_active_tab(false, None);
                    } else {
                        self.rebuild_chrome();
                    }
                }
                "bm-popup:other" => {
                    self.queue_popup(
                        action,
                        BookmarkRootKind::Other,
                        Vec::new(),
                        0,
                        tr!("기타 북마크").into(),
                    );
                }
                "win-min" => {
                    if let Some(win) = &self.window {
                        win.set_minimized(true);
                    }
                }
                "win-max" => self.toggle_maximize(),
                "win-close" => self.exit_app(event_loop),
                "zoom-reset" => self.set_zoom(1.0),
                _ => {}
            }
        }
    }

    /// Popups need the `ActiveEventLoop` to create their window, so they open via the queue.
    /// Records a download at the top of the Downloads list (newest first, at most 50 kept).
    fn push_download(
        &mut self,
        url: String,
        filename: String,
        path: Option<std::path::PathBuf>,
        status: DownloadStatus,
        size_bytes: Option<u64>,
    ) {
        let started_at = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
        let id = self.next_download_id;
        self.next_download_id += 1;
        let item = DownloadItem {
            id,
            url,
            filename,
            path,
            status,
            size_bytes,
            started_at,
        };
        self.downloads.insert(0, item);
        self.downloads.truncate(50);
    }

    fn queue_popup(&self, key: &str, root: BookmarkRootKind, path: Vec<usize>, index_offset: usize, title: String) {
        self.bus.send(AppEvent::OpenBookmarkPopup {
            key: key.to_string(),
            root,
            path,
            index_offset,
            title,
        });
    }

    pub(super) fn process_app_events(&mut self, event_loop: &dyn ActiveEventLoop) {
        let mut favicons_changed = false;
        while let Ok(ev) = self.rx.try_recv() {
            match ev {
                AppEvent::Favicon { id, next } => {
                    self.favicon_inflight.remove(&id);
                    match next {
                        favicon::Next::Done { changed } => favicons_changed |= changed,
                        favicon::Next::Then(job) => self.favicon_queue.push_front(job),
                    }
                }
                AppEvent::WebViewFavicon { page_url, data_url } => {
                    if !self.incognito {
                        let changed = favicon::store_from_webview(&page_url, &data_url);
                        favicons_changed |= changed;
                        if !changed && favicon::cached_icon_url(&page_url).is_none() {
                            self.request_favicon(&page_url);
                        }
                    }
                }
                AppEvent::WebViewIcons { page_url, links } => {
                    self.request_favicon_known(&page_url, &links);
                }
                AppEvent::RedrawDoc { doc_id } => {
                    self.ensure_active_valid();
                    if let Some(doc) = &mut self.tabs[self.active_tab].doc
                        && doc.id() == doc_id
                    {
                        doc.poll(None);
                        self.request_redraw();
                    }
                    if self.chrome_doc.id() == doc_id {
                        self.chrome_doc.poll(None);
                        self.request_redraw();
                    }
                    if let Some(sdoc) = &mut self.sidebar_doc
                        && sdoc.id() == doc_id
                    {
                        sdoc.poll(None);
                        self.request_redraw();
                    }
                    if let Some(popup) = &mut self.popup
                        && popup.doc.id() == doc_id
                    {
                        popup.doc.poll(None);
                        popup.window.request_redraw();
                    }
                }
                AppEvent::PageLoaded {
                    tab_id,
                    load_seq,
                    requested_url,
                    cacheable,
                    final_url,
                    clean_html,
                    is_spa_shell,
                    restore_scroll_y,
                } => {
                    if !self.incognito && cacheable && !is_spa_shell && !requires_js_engine(&final_url) {
                        let req_key = requested_url.split('#').next().unwrap_or(&requested_url);
                        let final_key = final_url.split('#').next().unwrap_or(&final_url);
                        self.page_cache.put(req_key, &final_url, &clean_html);
                        if final_key != req_key {
                            self.page_cache.put(final_key, &final_url, &clean_html);
                        }
                    }
                    #[cfg(debug_assertions)]
                    eprintln!("[event] PageLoaded tab={tab_id} seq={load_seq} spa={is_spa_shell} url={final_url}");
                    let Some(idx) = self.tabs.iter().position(|t| t.id == tab_id) else {
                        continue;
                    };
                    if self.tabs[idx].load_seq != load_seq {
                        continue;
                    }
                    if (is_spa_shell || requires_js_engine(&final_url))
                        && !self.tabs[idx].force_blitz
                        && !self.tabs[idx].reader_mode
                    {
                        self.tabs[idx].url = auto_js_target_url(requested_url, final_url, cacheable);
                        self.tabs[idx].is_loading = false;
                        self.set_status_note("Auto JS Mode (SPA)");
                        self.mount_or_navigate_webview(idx);
                        self.sync_find_bar_after_doc_change();
                        self.rebuild_chrome();
                    } else if self.tabs[idx].revalidating {
                        // Background revalidation of a disk-cached page: only swap in
                        // the fresh copy if it changed, keeping the reading position.
                        self.tabs[idx].revalidating = false;
                        self.tabs[idx].is_loading = false;
                        if self.tabs[idx].raw_html.as_deref() == Some(&*clean_html) {
                            self.rebuild_chrome();
                        } else {
                            let scroll = self.tabs[idx].doc.as_ref().map(|d| d.viewport_scroll().y);
                            let shown = match self.tabs[idx].url.split_once('#') {
                                Some((_, f)) if !final_url.contains('#') => format!("{final_url}#{f}"),
                                _ => final_url,
                            };
                            self.apply_html_to_tab(idx, shown, clean_html, scroll);
                        }
                    } else {
                        self.apply_html_to_tab(idx, final_url, clean_html, restore_scroll_y);
                    }
                    if !self.incognito && !self.tabs[idx].js_mode {
                        self.history.record(&self.tabs[idx].url, &self.tabs[idx].title);
                    }
                    // Persist any login cookies set during this navigation.
                    if !self.incognito {
                        self.net_provider.cookies.save();
                    }
                }
                AppEvent::PageLoadFailed {
                    retry_in_js,
                    tab_id,
                    load_seq,
                    url,
                    error,
                } => {
                    #[cfg(debug_assertions)]
                    eprintln!("[event] PageLoadFailed tab={tab_id} url={url} err={error}");
                    let Some(idx) = self.tabs.iter().position(|t| t.id == tab_id) else {
                        continue;
                    };
                    if self.tabs[idx].load_seq != load_seq {
                        continue;
                    }
                    // PDF / image / media without a telltale extension: let WebView2's viewers render it.
                    let is_pdf_resp = error == crate::cleaner::PDF_RESPONSE_ERR;
                    if (is_pdf_resp || error.starts_with(crate::cleaner::NOT_HTML_ERR))
                        && !self.tabs[idx].js_mode
                        && !self.tabs[idx].force_blitz
                        && (url.starts_with("http://") || url.starts_with("https://") || url.starts_with("file://"))
                    {
                        if is_pdf_resp {
                            self.tabs[idx].pdf_hint = Some(url.clone());
                        }
                        self.tabs[idx].url = url;
                        self.tabs[idx].is_loading = false;
                        self.set_status_note(tr!("PDF 필기 모드로 열기"));
                        self.mount_or_navigate_webview(idx);
                        self.rebuild_chrome();
                        continue;
                    }
                    if self.tabs[idx].revalidating {
                        // Offline / server error: keep showing the cached copy.
                        self.tabs[idx].revalidating = false;
                        self.tabs[idx].is_loading = false;
                        self.set_status_note(tr!("오프라인 캐시 표시 중"));
                    } else if retry_in_js
                        && !self.tabs[idx].js_mode
                        && !self.tabs[idx].force_blitz
                        && (url.starts_with("http://") || url.starts_with("https://"))
                    {
                        self.tabs[idx].url = url;
                        self.tabs[idx].is_loading = false;
                        self.set_status_note(tr!("JS 모드로 자동 전환"));
                        self.mount_or_navigate_webview(idx);
                        self.sync_find_bar_after_doc_change();
                    } else {
                        self.show_error(idx, &url, &error, Some("Load Error"));
                    }
                    self.rebuild_chrome();
                }
                AppEvent::Navigate {
                    source_doc_id,
                    url,
                    request,
                } => {
                    self.ensure_active_valid();
                    let from_active = self.tabs[self.active_tab]
                        .doc
                        .as_ref()
                        .is_some_and(|d| d.id() == source_doc_id);
                    if from_active {
                        let url_str = url.as_str();
                        // Page-initiated `file://` navigation is restricted to our app-data dir
                        // or files inside/under the current `file://` page's directory.
                        if url.scheme() == "file" && !is_page_file_nav_allowed(&self.tabs[self.active_tab].url, &url) {
                            self.set_status_note(tr!("차단됨: 페이지의 로컬 파일 접근"));
                            self.rebuild_chrome();
                            continue;
                        }
                        if url.scheme() == "rust" {
                            let tab = &self.tabs[self.active_tab];
                            if !is_page_rust_nav_allowed(&tab.url, tab.is_error_page, tab.reader_mode, url_str) {
                                self.set_status_note(tr!("차단됨: 페이지의 내부 주소 접근"));
                                self.rebuild_chrome();
                                continue;
                            }
                        }
                        let is_builtin_action = url_str.starts_with("rust://reader-opt")
                            || url_str.starts_with("rust://open-js")
                            || (url_str.starts_with("rust://bookmarks?")
                                && (crate::chrome_ui::parse_query_param(url_str, "del").is_some()
                                    || crate::chrome_ui::parse_query_param(url_str, "sync").as_deref() == Some("1")))
                            || (url_str.starts_with("rust://history?")
                                && (crate::chrome_ui::parse_query_param(url_str, "del").is_some()
                                    || crate::chrome_ui::parse_query_param(url_str, "clear").as_deref() == Some("1")));
                        // Ctrl+click opens a sleeping background tab (zero DOM memory until visited).
                        if request.is_none() && !is_builtin_action && primary_modifier(self.keyboard_modifiers.state())
                        {
                            self.open_background_tab(url_str);
                        } else {
                            self.navigate_with_request(url_str, request);
                        }
                    }
                }
                AppEvent::Translated {
                    tab_id,
                    source,
                    tl,
                    result,
                } => {
                    let Some(idx) = self.tabs.iter().position(|t| t.id == tab_id) else {
                        continue;
                    };
                    // Ignore if the tab navigated away (or unloaded) while translating.
                    if !self.tabs[idx]
                        .raw_html
                        .as_ref()
                        .is_some_and(|r| Arc::ptr_eq(r, &source))
                    {
                        continue;
                    }
                    match result {
                        Ok(html) => {
                            let url = self.tabs[idx].url.clone();
                            let scroll = self.current_scroll_y();
                            self.tabs[idx].translated = Some(Arc::clone(&html));
                            self.apply_html_to_tab(idx, url, html, Some(scroll));
                            let to = crate::translate::lang_name(tl);
                            self.set_status_note(&tr!("{to}로 번역됨 · Alt+T로 원문 보기", to = to));
                        }
                        Err(e) => self.set_status_note(&e),
                    }
                    self.rebuild_chrome();
                }
                AppEvent::AdoptTab {
                    url,
                    js_mode,
                    reader_mode,
                    zoom,
                    screen_x,
                } => self.adopt_tab(&url, js_mode, reader_mode, zoom, screen_x),
                AppEvent::WindowFollowEnded => self.on_window_follow_ended(event_loop),
                AppEvent::OpenUrl(arg) => {
                    self.open_new_tab(&arg_to_url(&arg));
                    if let Some(win) = &self.window {
                        win.set_minimized(false);
                        focus_main_window(&**win, true);
                    }
                }
                AppEvent::ChatDroppedFile { tab_id, name, b64 } => {
                    // Only the page the user is looking at can hand over a dropped file.
                    if self.tabs.get(self.active_tab).is_some_and(|t| t.id == tab_id) {
                        // The 20MB check in the page script is advisory: any page script can post
                        // `chatdrop:`, so reject oversized base64 before decoding it.
                        let att = if b64.is_empty() || b64.len() as u64 / 4 * 3 > crate::chat::MAX_FILE_BYTES {
                            Err(tr!("{name}: 20MB보다 큰 파일은 첨부할 수 없습니다", name = name))
                        } else {
                            crate::chat::decode_base64(&b64)
                                .ok_or_else(|| tr!("{name}: 파일을 읽지 못했습니다", name = name))
                                .and_then(|bytes| crate::chat::attachment_from_bytes(&name, bytes))
                        };
                        self.attach_to_chat(vec![att]);
                    }
                }
                AppEvent::TranslateTab { tab_id } => {
                    if self.tabs.get(self.active_tab).is_some_and(|t| t.id == tab_id) {
                        self.toggle_translate();
                    }
                }
                AppEvent::WebTranslateTexts { tab_id, json } => {
                    let Some(idx) = self.tabs.iter().position(|t| t.id == tab_id) else {
                        continue;
                    };
                    match serde_json::from_str::<serde_json::Value>(&json) {
                        Ok(serde_json::Value::String(s)) if s == "restored" => {
                            self.tabs[idx]
                                .web_translated
                                .store(false, std::sync::atomic::Ordering::Relaxed);
                            self.set_status_note(tr!("원문으로 복원됨"));
                        }
                        Ok(v) => {
                            let texts: Vec<String> = serde_json::from_value(v).unwrap_or_default();
                            if texts.is_empty() {
                                self.set_status_note(tr!("번역할 텍스트가 없음"));
                            } else if let Some(tl) =
                                crate::translate::target_lang_for_texts(&texts, crate::i18n::current())
                            {
                                let sl = crate::translate::source_lang_for_texts(&texts);
                                let use_haiku = self.prefs.ai_translate;
                                self.set_status_note(&tr!("{lang}로 번역 중…", lang = crate::translate::lang_name(tl)));
                                let bus = self.bus.clone();
                                tokio::spawn(async move {
                                    let result =
                                        crate::translate::translate_with_engine(texts, sl, tl, true, use_haiku).await;
                                    bus.send(AppEvent::WebTranslated {
                                        tab_id,
                                        tl,
                                        incremental: false,
                                        result,
                                    });
                                });
                            } else {
                                self.set_status_note(tr!("이미 사용 중인 언어로 된 페이지입니다"));
                            }
                        }
                        Err(_) => self.set_status_note(tr!("번역할 텍스트가 없음")),
                    }
                    self.rebuild_chrome();
                }
                AppEvent::WebTranslateMore { tab_id, json } => {
                    // Ignore unsolicited IPC from pages the user did not translate.
                    let Some(idx) = self.tabs.iter().position(|t| t.id == tab_id) else {
                        continue;
                    };
                    if !self.tabs[idx].web_translated.load(std::sync::atomic::Ordering::Relaxed)
                        || json.len() > 64 * 1024
                    {
                        continue;
                    }
                    let Ok(texts) = serde_json::from_str::<Vec<String>>(&json) else {
                        continue;
                    };
                    if texts.is_empty() {
                        continue;
                    }
                    if let Some(tl) = crate::translate::target_lang_for_texts(&texts, crate::i18n::current()) {
                        let sl = crate::translate::source_lang_for_texts(&texts);
                        let use_haiku = self.prefs.ai_translate;
                        let bus = self.bus.clone();
                        tokio::spawn(async move {
                            let result = crate::translate::translate_with_engine(texts, sl, tl, true, use_haiku).await;
                            bus.send(AppEvent::WebTranslated {
                                tab_id,
                                tl,
                                incremental: true,
                                result,
                            });
                        });
                    } else if let Some(wv) = self
                        .active_webview
                        .as_ref()
                        .filter(|_| self.tabs.get(self.active_tab).is_some_and(|t| t.id == tab_id))
                    {
                        let _ = wv.evaluate_script(
                            "if (window.__rbTr) { window.__rbTr.inFlight = false; if (window.__rbTr.queued) { window.__rbTr.queued = false; setTimeout(function(){ window.__rbTr.collectMore(); }, 100); } }",
                        );
                    }
                }
                AppEvent::WebTranslated {
                    tab_id,
                    tl,
                    incremental,
                    result,
                } => {
                    // Only the WebView on screen still holds the collected nodes.
                    let Some(wv) = self
                        .active_webview
                        .as_ref()
                        .filter(|_| self.tabs.get(self.active_tab).is_some_and(|t| t.id == tab_id))
                    else {
                        continue;
                    };
                    match result {
                        Ok(texts) => {
                            let js = if incremental {
                                crate::translate::web_apply_more_js(&texts)
                            } else {
                                crate::translate::web_apply_js(&texts)
                            };
                            let _ = wv.evaluate_script(&js);
                            if !incremental {
                                self.tabs[self.active_tab]
                                    .web_translated
                                    .store(true, std::sync::atomic::Ordering::Relaxed);
                                let to = crate::translate::lang_name(tl);
                                self.set_status_note(&tr!("{to}로 번역됨 · Alt+T로 원문 보기", to = to));
                            }
                        }
                        Err(e) if !incremental => self.set_status_note(&e),
                        Err(_) => {
                            let _ = wv.evaluate_script(
                                "if (window.__rbTr) { window.__rbTr.inFlight = false; if (window.__rbTr.queued) { window.__rbTr.queued = false; setTimeout(function(){ window.__rbTr.collectMore(); }, 100); } }",
                            );
                        }
                    }
                    if !incremental {
                        self.rebuild_chrome();
                    }
                }
                AppEvent::WebViewFullscreen { tab_id, on } => {
                    // Only the WebView on screen may take over the window.
                    let active = self.tabs.get(self.active_tab).is_some_and(|t| t.id == tab_id);
                    if active && self.active_webview.is_some() {
                        self.set_page_fullscreen(on);
                    }
                }
                AppEvent::WebViewMedia { tab_id, active } => {
                    if let Some(idx) = self.tabs.iter().position(|t| t.id == tab_id)
                        && self.tabs[idx].media_active != active
                    {
                        self.tabs[idx].media_active = active;
                        // A parked tab whose call just ended can now be frozen like any other.
                        if !active && let Some((_, wv)) = self.parked_webviews.iter().find(|(id, _)| *id == tab_id) {
                            super::helpers::suspend_webview(wv);
                        }
                        self.rebuild_chrome();
                    }
                }
                AppEvent::WebViewTitleChanged { tab_id, title } => {
                    if let Some(idx) = self.tabs.iter().position(|t| t.id == tab_id)
                        && !title.trim().is_empty()
                        && self.tabs[idx].title != title
                    {
                        if !self.incognito {
                            self.history.set_title(&self.tabs[idx].url, &title);
                        }
                        self.tabs[idx].title = title;
                        if idx == self.active_tab {
                            self.query_webview_icons();
                            self.rebuild_sidebar(false);
                        }
                        self.rebuild_chrome();
                    }
                }
                AppEvent::WebViewPageLoad { tab_id, url, finished } => {
                    if let Some(idx) = self.tabs.iter().position(|t| t.id == tab_id) {
                        self.tabs[idx].is_loading = !finished;
                        if !finished {
                            // A new document: its text is the original again.
                            self.tabs[idx]
                                .web_translated
                                .store(false, std::sync::atomic::Ordering::Relaxed);
                        }
                        // The annotator's own viewer URL must not replace the PDF's real URL.
                        if !url.is_empty()
                            && url != "about:blank"
                            && self.tabs[idx].url != url
                            && !self.tabs[idx].editing_pdf()
                        {
                            self.tabs[idx].url = url;
                            if !finished {
                                self.tabs[idx].title = crate::tabs::short_title_for_url(&self.tabs[idx].url);
                            }
                        }
                        if finished {
                            if !self.incognito {
                                self.history.record(&self.tabs[idx].url, &self.tabs[idx].title);
                            }
                            if self.tabs[idx].muted {
                                self.apply_mute_to_tab(tab_id, true);
                            }
                            if idx == self.active_tab {
                                self.query_webview_icons();
                                self.rebuild_sidebar(false);
                                if self.tabs[idx].editing_pdf()
                                    && self.popup.is_none()
                                    && self.focus_region == super::UiRegion::Content
                                    && let Some(wv) = &self.active_webview
                                {
                                    let _ = wv.focus();
                                }
                            }
                            self.on_agent_webview_loaded(tab_id);
                        }
                        self.rebuild_chrome();
                    }
                }
                // A denied `about:blank` popup has nothing to show; untrusted JS pages must never
                // open `rust://` or `file://` tabs via `window.open` / `target="_blank"`.
                AppEvent::OpenPopupWindow { url, size } => self.open_popup_window(&url, size),
                AppEvent::PopupBlocked(url) => {
                    // An `about:blank` popup is filled by its opener's script; there is nothing to reopen.
                    self.blocked_popup = super::helpers::is_web_http_url(&url).then_some(url);
                    self.set_status_note(tr!("팝업 차단됨 · Ctrl+K → 이 사이트 팝업 허용"));
                    self.rebuild_chrome();
                }
                AppEvent::OpenInNewTab(url) if url == "about:blank" => {}
                AppEvent::OpenInNewTab(url) => {
                    if super::helpers::is_web_http_url(&url) {
                        self.open_new_tab_inheriting_js(&url);
                    } else {
                        self.set_status_note(tr!("차단됨: 허용되지 않은 새 탭 주소"));
                        self.rebuild_chrome();
                    }
                }
                AppEvent::ZoomBy(notches) => self.zoom_by_notches(notches),
                AppEvent::ZoomWheelPx(dy) => {
                    let zoom = self.tabs[self.active_tab].zoom;
                    self.zoom_by_notches(-dy * zoom / 100.0);
                }
                AppEvent::ZoomReset => self.set_zoom(1.0),
                AppEvent::Reload { hard } => self.reload_active_tab_mode(hard),
                AppEvent::WebViewShortcut { code, shift } => {
                    let pdf_code = match code {
                        winit::keyboard::KeyCode::KeyS => Some("KeyS"),
                        winit::keyboard::KeyCode::KeyF => Some("KeyF"),
                        winit::keyboard::KeyCode::KeyZ => Some("KeyZ"),
                        winit::keyboard::KeyCode::KeyY => Some("KeyY"),
                        winit::keyboard::KeyCode::Equal => Some("Equal"),
                        winit::keyboard::KeyCode::Minus => Some("Minus"),
                        winit::keyboard::KeyCode::Digit0 => Some("Digit0"),
                        _ => None,
                    };
                    if let Some(js_code) = pdf_code
                        && self.tabs.get(self.active_tab).is_some_and(|t| t.editing_pdf())
                        && let Some(wv) = &self.active_webview
                    {
                        let js = format!(
                            "window.__rcbPdfShortcut && window.__rcbPdfShortcut('{js_code}', {})",
                            if shift { "true" } else { "false" }
                        );
                        let _ = wv.evaluate_script(&js);
                    } else {
                        self.ctrl_shortcut(code, shift, event_loop);
                    }
                }
                AppEvent::DownloadStarted { url, path } => {
                    let filename = super::helpers::download_display_name(Some(path.as_path()), &url);
                    self.push_download(url, filename.clone(), Some(path), DownloadStatus::InProgress, None);
                    self.set_status_note(&tr!("다운로드 중: {filename}", filename = filename));
                    self.rebuild_chrome();
                    self.open_downloads_popup(event_loop, false);
                }
                AppEvent::DownloadDone { url, path, success } => {
                    // `wry` attaches WebView2's `StateChanged` listener before invoking
                    // `download_started_handler`; cancelling a blocked download therefore fires
                    // a spurious `DownloadDone { success: false }` right after `DownloadBlocked`.
                    if !success
                        && self
                            .downloads
                            .iter()
                            .take(4)
                            .any(|d| d.status == DownloadStatus::Blocked && d.url == url)
                    {
                        continue;
                    }
                    let existing = self.downloads.iter_mut().find(|d| {
                        d.status == DownloadStatus::InProgress && ((path.is_some() && d.path == path) || d.url == url)
                    });
                    let filename = if let Some(item) = existing {
                        if let Some(p) = path {
                            item.filename = super::helpers::download_display_name(Some(p.as_path()), &item.url);
                            item.path = Some(p);
                        }
                        item.status = if success {
                            DownloadStatus::Completed
                        } else {
                            DownloadStatus::Failed
                        };
                        item.size_bytes = item
                            .path
                            .as_deref()
                            .filter(|_| success)
                            .and_then(|p| std::fs::metadata(p).ok().map(|m| m.len()));
                        item.filename.clone()
                    } else {
                        let size_bytes = path
                            .as_deref()
                            .filter(|_| success)
                            .and_then(|p| std::fs::metadata(p).ok().map(|m| m.len()));
                        let filename = super::helpers::download_display_name(path.as_deref(), &url);
                        let status = if success {
                            DownloadStatus::Completed
                        } else {
                            DownloadStatus::Failed
                        };
                        self.push_download(url, filename.clone(), path, status, size_bytes);
                        filename
                    };
                    if success && !self.has_downloads_popup() {
                        self.unseen_downloads = self.unseen_downloads.saturating_add(1);
                    }
                    let msg = if success {
                        tr!("다운로드 완료: {filename}", filename = filename)
                    } else {
                        tr!("저장 실패: {filename}", filename = filename)
                    };
                    self.set_status_note(&msg);
                    self.rebuild_chrome();
                    self.open_downloads_popup(event_loop, false);
                }
                AppEvent::DownloadBlocked { url, filename } => {
                    self.push_download(url, filename.clone(), None, DownloadStatus::Blocked, None);
                    self.set_status_note(&tr!("실행 파일 다운로드 차단됨: {filename}", filename = filename));
                    self.rebuild_chrome();
                    self.open_downloads_popup(event_loop, false);
                }
                AppEvent::ChromeAction(action) => self.handle_chrome_action(&action, event_loop),
                AppEvent::SidebarAction(action) => self.handle_sidebar_action(&action),
                AppEvent::ChatPageContext { req_id, prompt, page } => self.start_chat_task(req_id, prompt, page),
                AppEvent::ChatPdfDetected {
                    req_id,
                    prompt,
                    title,
                    url,
                } => {
                    if let Some(tab) = self.tabs.get_mut(self.active_tab)
                        && tab.url == url
                    {
                        tab.pdf_hint = Some(url.clone());
                    }
                    self.spawn_pdf_context_extraction(req_id, prompt, title, url);
                }
                AppEvent::AgentPdfSnapshot {
                    req_id,
                    title,
                    url,
                    extracted,
                } => self.on_agent_pdf_snapshot(req_id, title, url, extracted),
                AppEvent::ChatFinished {
                    req_id,
                    provider_label,
                    result,
                } => {
                    self.on_chat_finished(req_id, provider_label, result);
                    self.finish_live(req_id);
                }
                AppEvent::ChatStreamChunk {
                    req_id,
                    provider_label,
                    delta,
                } => self.on_chat_stream_chunk(req_id, provider_label, delta),
                AppEvent::UpdateCheckDone { manual, outcome } => self.on_update_check_done(manual, outcome),
                AppEvent::UpdateDownloadDone(result) => self.on_update_download_done(result, event_loop),
                AppEvent::BookmarkLoginDone(result) => self.finish_bookmark_login(result),
                AppEvent::BookmarkSyncDone { sent, result, manual } => self.finish_bookmark_sync(sent, result, manual),
                AppEvent::ApiTestDone { provider, ok, detail } => self.on_api_test_done(provider, ok, detail),
                AppEvent::AgentStepReady { req_id } => self.on_agent_step_ready(req_id),
                AppEvent::AgentLoadSettled { req_id, wait_gen } => self.on_agent_load_settled(req_id, wait_gen),
                AppEvent::AgentWaitCheck {
                    req_id,
                    wait_gen,
                    found,
                } => {
                    self.on_agent_wait_check(req_id, wait_gen, found);
                }
                AppEvent::AgentActionDone {
                    req_id,
                    ok,
                    summary,
                    need_delay_ms,
                } => self.on_agent_action_done(req_id, ok, summary, need_delay_ms),
                AppEvent::AgentExtractDone {
                    req_id,
                    ok,
                    summary,
                    extracted,
                    copy,
                } => self.on_agent_extract_done(req_id, ok, summary, extracted, copy),
                AppEvent::AgyModelsLoaded(models) => self.on_agy_models_loaded(models),
                AppEvent::CliLoginFinished { provider, result } => self.on_cli_login_finished(provider, result),
                AppEvent::ChatCompactDone(result) => self.on_chat_compact_done(result),
                AppEvent::ChatProgress { req_id, progress } => self.on_chat_progress(req_id, progress),
                AppEvent::ChatLiveTick(req_id) => self.on_chat_live_tick(req_id),
                AppEvent::AgentToolPending {
                    req_id,
                    js,
                    desc,
                    deadline,
                } => self.on_agent_tool_pending(req_id, js, desc, deadline),
                AppEvent::AgentToolRerun {
                    req_id,
                    js,
                    desc,
                    deadline,
                } => {
                    if self.chat_inflight.as_ref().is_some_and(|(id, _, _)| *id == req_id) {
                        self.run_agent_data_js(req_id, js, desc, deadline);
                    }
                }
                AppEvent::ApiModelsLoaded { provider, result } => self.on_api_models_loaded(provider, result),
                AppEvent::ChatRevealTick(reveal_gen) => self.on_chat_reveal_tick(reveal_gen),
                AppEvent::ChatScriptTimeout { req_id, script_seq } => self.on_chat_script_timeout(req_id, script_seq),
                AppEvent::RefreshChrome => {
                    self.chrome_motion_timer_armed = false;
                    self.rebuild_chrome();
                }
                AppEvent::McpCall { tool, args, reply } => {
                    self.handle_mcp_call(tool, args, reply);
                }
                AppEvent::OpenBookmarkPopup {
                    key,
                    root,
                    path,
                    index_offset,
                    title,
                } => self.open_bookmark_popup(event_loop, key, root, path, index_offset, title),
                AppEvent::OpenBookmarkEditor { spec, add_folder } => {
                    let mode = if add_folder {
                        super::popup::BookmarkEditorMode::AddFolder { parent_spec: spec }
                    } else if self.bookmarks.peek_spec(&spec).is_some_and(|(_, u)| u.is_some()) {
                        super::popup::BookmarkEditorMode::EditUrl { spec }
                    } else {
                        super::popup::BookmarkEditorMode::EditFolder { spec }
                    };
                    self.open_bookmark_editor(event_loop, mode, None);
                }
                AppEvent::PopupAction { action, new_tab } => {
                    self.handle_popup_action(&action, new_tab, event_loop);
                }
            }
        }
        // Coalesce a burst of icon downloads into one chrome/popup refresh.
        if favicons_changed {
            self.rebuild_chrome();
            self.refresh_popup();
        }
        self.pump_favicons();
    }
}

/// URL to open in WebView2 when a Clean-mode load auto-switches to JS mode.
///
/// For GET navigations (`cacheable == true`), always hand WebView2 the originally requested URL
/// rather than a mid-redirect `final_url`: `blitz-net` and WebView2 have separate cookie jars,
/// so sending WebView2 directly to an IdP/OAuth redirect URL leaves behind the SP's session and
/// OAuth `state` cookies (causing 500 errors on the OAuth callback) and bypasses existing logins.
fn auto_js_target_url(requested_url: String, final_url: String, cacheable: bool) -> String {
    if cacheable { requested_url } else { final_url }
}

/// Only built-in `rust://` documents (or the built-in error page / reader toolbar) may navigate
/// to internal `rust://` action URLs. External web pages must never clear history, delete
/// bookmarks, or bounce `file://` URLs through `rust://open-js`.
fn is_page_rust_nav_allowed(page_url: &str, is_error_page: bool, reader_mode: bool, target: &str) -> bool {
    if page_url.starts_with("rust://") {
        return true;
    }
    if is_error_page && (target.starts_with("rust://open-js") || target == "rust://home") {
        return true;
    }
    reader_mode && target.starts_with("rust://reader-opt")
}

pub(super) fn is_page_file_nav_allowed(current_page_url: &str, target: &Url) -> bool {
    if crate::net::is_app_data_file_url(target) {
        return true;
    }
    let Ok(cur) = Url::parse(current_page_url) else {
        return false;
    };
    if cur.scheme() != "file" || target.scheme() != "file" {
        return false;
    }
    if target.path().split('/').any(|s| s == "..") {
        return false;
    }
    let (Ok(cur_path), Ok(target_path)) = (cur.to_file_path(), target.to_file_path()) else {
        return false;
    };
    if target_path
        .components()
        .any(|c| matches!(c, std::path::Component::ParentDir))
    {
        return false;
    }
    let Some(base_dir) = cur_path.parent() else {
        return false;
    };
    let (Ok(canon_base), Ok(canon_target)) = (std::fs::canonicalize(base_dir), std::fs::canonicalize(&target_path))
    else {
        return false;
    };
    canon_target.starts_with(&canon_base)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_file_navigation_allows_only_same_or_subdir_files() {
        let root = std::env::temp_dir().join(format!("rcb_file_nav_{}", std::process::id()));
        let sub = root.join("sub");
        let deep = sub.join("nested");
        let _ = std::fs::create_dir_all(&deep);
        let cur_sub = sub.join("index.html");
        let sibling = sub.join("next.html");
        let child = deep.join("detail.html");
        let outside = root.join("secret.txt");
        for p in [&cur_sub, &sibling, &child, &outside] {
            let _ = std::fs::write(p, b"ok");
        }
        let cur_url = Url::from_file_path(&cur_sub).unwrap().to_string();
        assert!(is_page_file_nav_allowed(
            &cur_url,
            &Url::from_file_path(&sibling).unwrap()
        ));
        assert!(is_page_file_nav_allowed(
            &cur_url,
            &Url::from_file_path(&child).unwrap()
        ));
        assert!(!is_page_file_nav_allowed(
            &cur_url,
            &Url::from_file_path(&outside).unwrap()
        ));
        assert!(!is_page_file_nav_allowed(
            "https://example.com/",
            &Url::from_file_path(&sibling).unwrap()
        ));
        let traversal = Url::parse(&format!("{}../secret.txt", Url::from_directory_path(&sub).unwrap())).unwrap();
        assert!(!is_page_file_nav_allowed(&cur_url, &traversal));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn auto_js_prefers_requested_url_for_get_redirects() {
        let req = "https://sas-demos.engage.sas.com/SASLanding/".to_string();
        let idp = "https://auth.sas.com/login/login.htm?fromURI=%2Foauth2%2Fv1%2Fauthorize%3Fokta_key%3Dx".to_string();
        assert_eq!(auto_js_target_url(req.clone(), idp.clone(), true), req);
        assert_eq!(auto_js_target_url(req, idp.clone(), false), idp);
    }

    #[test]
    fn blocks_external_pages_from_invoking_rust_internal_routes() {
        assert!(!is_page_rust_nav_allowed(
            "https://evil.test/",
            false,
            false,
            "rust://history?clear=1"
        ));
        assert!(!is_page_rust_nav_allowed(
            "https://evil.test/",
            false,
            false,
            "rust://open-js?url=file:///C:/Windows/win.ini"
        ));
        assert!(!is_page_rust_nav_allowed(
            "https://article.test/",
            false,
            true,
            "rust://history?clear=1"
        ));
        assert!(is_page_rust_nav_allowed(
            "https://article.test/",
            false,
            true,
            "rust://reader-opt?theme=dark"
        ));
        assert!(is_page_rust_nav_allowed(
            "https://down.test/",
            true,
            false,
            "rust://open-js?url=https%3A%2F%2Fdown.test%2F"
        ));
        assert!(is_page_rust_nav_allowed(
            "rust://history",
            false,
            false,
            "rust://history?clear=1"
        ));
    }
}
