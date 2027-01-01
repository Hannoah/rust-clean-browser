//! Command Palette (`Ctrl+K` / `Ctrl+Shift+P`): unified searchable launcher for
//! commands, open tabs, bookmarks, and history with context-aware ordering,
//! interactive category filters (`Tab`), and recent-command promotion.

use super::BrowserApp;
use super::helpers::normalize_url_input_with;
use super::popup::PopupKind;
use crate::chrome_ui::{
    PALETTE_WIDTH, PaletteEntry, PaletteFilter, PaletteIcon, TITLEBAR_HEIGHT, palette_popup_height,
    render_command_palette_filters_html, render_command_palette_list_html, render_command_palette_shell_html,
};
use blitz_dom::ScrollBehavior;
use std::collections::HashSet;
use winit::dpi::LogicalSize;
use winit::event_loop::ActiveEventLoop;
use winit::keyboard::KeyCode;

const KEY: &str = "palette";

/// Command specification before filtering and ranking.
struct CmdSpec {
    action: String,
    category: &'static str,
    title: &'static str,
    subtitle: String,
    shortcut: &'static str,
    badge: String,
    icon_kind: PaletteIcon,
    keywords: &'static str,
    /// Requires an `http(s)://` page; hidden when query is empty on `rust://` internal pages.
    page_only: bool,
    /// Core everyday command (shown first).
    priority: u8,
}

impl BrowserApp {
    pub(super) fn open_command_palette(&mut self, event_loop: &dyn ActiveEventLoop) {
        if self.popup.as_ref().is_some_and(|p| p.key == KEY) {
            self.close_popup();
            return;
        }
        let filter = PaletteFilter::All;
        let items = self.build_palette_items("", filter);
        let height = palette_height_for(&items);
        let scale = self.hidpi_scale.max(1.0) as f64;
        let win_w = (self.win_size.width as f64 / scale).max(336.0);
        let width = PALETTE_WIDTH.min((win_w - 16.0).round() as u32).max(320);
        let x = ((win_w - width as f64) * 0.5).max(8.0);
        let y = TITLEBAR_HEIGHT as f64 + 12.0;

        let kind = PopupKind::CommandPalette {
            query: String::new(),
            filter,
            items,
            selected: 0,
        };
        self.show_popup(event_loop, KEY.to_string(), kind, x, y, width, true);
        if let Some(popup) = &mut self.popup {
            if let Some(id) = popup.doc.get_element_by_id("palette-input") {
                popup.doc.set_focus_to(id);
            }
            let _ = popup
                .window
                .request_surface_size(LogicalSize::new(width as f64, height as f64).into());
            popup.window.request_redraw();
        }
    }

    pub(super) fn update_palette_from_input(&mut self) {
        let Some(popup) = &self.popup else {
            return;
        };
        if !matches!(popup.kind, PopupKind::CommandPalette { .. }) {
            return;
        }
        let Some(input_id) = popup.doc.get_element_by_id("palette-input") else {
            return;
        };
        let Some(text) = popup
            .doc
            .get_node(input_id)
            .and_then(|n| n.element_data())
            .and_then(|e| e.text_input_data())
            .map(|ti| ti.editor.raw_text().to_string())
        else {
            return;
        };

        let (cur_query, filter) = match &popup.kind {
            PopupKind::CommandPalette { query, filter, .. } => (query, *filter),
            _ => return,
        };
        if &text == cur_query {
            return;
        }

        self.apply_palette_update(text, filter, false);
    }

    pub(super) fn set_palette_filter(&mut self, next_filter: PaletteFilter) {
        let Some(query) = self.popup.as_ref().and_then(|p| match &p.kind {
            PopupKind::CommandPalette { query, filter, .. } if *filter != next_filter => Some(query.clone()),
            _ => None,
        }) else {
            // Re-focus input even if clicking the already-active filter chip.
            if let Some(popup) = &mut self.popup
                && let Some(id) = popup.doc.get_element_by_id("palette-input")
            {
                popup.doc.set_focus_to(id);
            }
            return;
        };
        self.apply_palette_update(query, next_filter, true);
    }

    fn cycle_palette_filter(&mut self, forward: bool) {
        let next = match self.popup.as_ref().map(|p| &p.kind) {
            Some(PopupKind::CommandPalette { filter, .. }) => filter.step(forward),
            _ => return,
        };
        self.set_palette_filter(next);
    }

    fn apply_palette_update(&mut self, text: String, next_filter: PaletteFilter, refocus_input: bool) {
        let items = self.build_palette_items(&text, next_filter);
        let list_html = render_command_palette_list_html(&items, 0, &text);
        let filters_html = render_command_palette_filters_html(next_filter, items.len());
        let logical_h = palette_height_for(&items);

        let Some(popup) = &mut self.popup else {
            return;
        };
        if let PopupKind::CommandPalette {
            query,
            filter,
            items: slot,
            selected,
        } = &mut popup.kind
        {
            *query = text;
            *filter = next_filter;
            *slot = items;
            *selected = 0;
        }
        if let Some(fid) = popup.doc.get_element_by_id("palette-filters") {
            popup.doc.mutate().set_inner_html(fid, &filters_html);
        }
        if let Some(list_id) = popup.doc.get_element_by_id("palette-list") {
            popup.doc.mutate().set_inner_html(list_id, &list_html);
            popup.doc.scroll_to(list_id, 0.0, 0.0, ScrollBehavior::Instant);
        }
        if refocus_input && let Some(id) = popup.doc.get_element_by_id("palette-input") {
            popup.doc.set_focus_to(id);
        }
        self.resize_popup_height(logical_h);
    }

    pub(super) fn palette_key(&mut self, code: KeyCode, event_loop: &dyn ActiveEventLoop) -> bool {
        let (len, cur) = match self.popup.as_ref().map(|p| &p.kind) {
            Some(PopupKind::CommandPalette { items, selected, .. }) => (items.len(), *selected),
            _ => return false,
        };
        match code {
            KeyCode::Escape => {
                self.close_popup();
                true
            }
            KeyCode::Tab => {
                let shift = self.keyboard_modifiers.state().shift_key();
                self.cycle_palette_filter(!shift);
                true
            }
            KeyCode::ArrowDown => {
                if len > 0 {
                    self.set_palette_selected((cur + 1) % len);
                }
                true
            }
            KeyCode::ArrowUp => {
                if len > 0 {
                    self.set_palette_selected((cur + len - 1) % len);
                }
                true
            }
            KeyCode::Enter | KeyCode::NumpadEnter => {
                if self
                    .popup
                    .as_ref()
                    .is_some_and(|p| Self::is_input_composing(&p.doc, "palette-input"))
                {
                    return false;
                }
                self.execute_palette_index(cur, event_loop);
                true
            }
            _ => false,
        }
    }

    fn set_palette_selected(&mut self, next_sel: usize) {
        let anim_time = self.anim_time();
        let Some(popup) = &mut self.popup else {
            return;
        };
        let list_html = if let PopupKind::CommandPalette {
            query, items, selected, ..
        } = &mut popup.kind
        {
            *selected = next_sel.min(items.len().saturating_sub(1));
            render_command_palette_list_html(items, *selected, query)
        } else {
            return;
        };
        if let Some(list_id) = popup.doc.get_element_by_id("palette-list") {
            popup.doc.mutate().set_inner_html(list_id, &list_html);
            popup.doc.resolve(anim_time);
            if let (Some(list_node), Some(sel_id)) =
                (popup.doc.get_node(list_id), popup.doc.get_element_by_id("palette-sel"))
            {
                let list_top = list_node.absolute_position(0.0, 0.0).y as f64;
                let list_h = list_node.final_layout().size.height as f64;
                let cur_scroll = list_node.scroll_offset().y;
                if let Some(sel_node) = popup.doc.get_node(sel_id) {
                    let sel_top = sel_node.absolute_position(0.0, 0.0).y as f64 - list_top + cur_scroll;
                    let sel_h = sel_node.final_layout().size.height as f64;
                    if sel_top < cur_scroll {
                        popup
                            .doc
                            .scroll_to(list_id, 0.0, (sel_top - 6.0).max(0.0), ScrollBehavior::Instant);
                    } else if sel_top + sel_h > cur_scroll + list_h {
                        popup.doc.scroll_to(
                            list_id,
                            0.0,
                            (sel_top + sel_h - list_h + 6.0).max(0.0),
                            ScrollBehavior::Instant,
                        );
                    }
                }
            }
        }
        popup.window.request_redraw();
    }

    pub(super) fn execute_palette_index(&mut self, idx: usize, event_loop: &dyn ActiveEventLoop) {
        let action = match self.popup.as_ref().map(|p| &p.kind) {
            Some(PopupKind::CommandPalette { items, .. }) => items.get(idx).map(|i| i.action.clone()),
            _ => None,
        };
        let Some(action) = action else {
            return;
        };
        if is_trackable_palette_action(&action) {
            self.prefs.record_palette_action(&action);
        }
        self.close_popup();
        self.handle_chrome_action(&action, event_loop);
    }

    pub(super) fn render_palette_initial(
        &self,
        query: &str,
        filter: PaletteFilter,
        items: &[PaletteEntry],
        selected: usize,
    ) -> (String, u32) {
        let list_html = render_command_palette_list_html(items, selected, query);
        let html = render_command_palette_shell_html(query, filter, items.len(), &list_html);
        (html, palette_height_for(items))
    }

    pub(super) fn build_palette_items(&self, raw_query: &str, filter: PaletteFilter) -> Vec<PaletteEntry> {
        let q = raw_query.trim().to_lowercase();
        let mut out = Vec::new();
        let active = &self.tabs[self.active_tab];
        let is_web_page = !active.url.starts_with("rust://");
        let is_mac = cfg!(target_os = "macos");

        let include_cmds = matches!(filter, PaletteFilter::All | PaletteFilter::Commands);
        let include_tabs = matches!(filter, PaletteFilter::All | PaletteFilter::Tabs);
        let include_bm = matches!(filter, PaletteFilter::All | PaletteFilter::Bookmarks);
        let include_hist = matches!(filter, PaletteFilter::All | PaletteFilter::History);

        let cmd_entries = if include_cmds {
            self.build_palette_commands(&q, is_web_page, is_mac, &self.prefs.palette_recent)
        } else {
            Vec::new()
        };

        let tab_entries = if include_tabs {
            self.build_palette_tabs(&q, filter == PaletteFilter::Tabs)
        } else {
            Vec::new()
        };

        if q.is_empty() {
            // Commands come FIRST so everyday actions aren't buried behind a long tab list.
            out.extend(cmd_entries);
            out.extend(tab_entries);
        } else {
            // When searching: surface matching open tabs and high-relevance commands first.
            out.extend(tab_entries);
            out.extend(cmd_entries);
        }

        // Bookmarks & History (also shown on empty query when user selects their filter chip).
        if include_bm || include_hist {
            let mut seen = HashSet::new();
            if include_bm && (!q.is_empty() || filter == PaletteFilter::Bookmarks) {
                let limit = if filter == PaletteFilter::Bookmarks { 12 } else { 5 };
                let bms = if q.is_empty() {
                    self.bookmarks
                        .custom
                        .iter()
                        .chain(self.bookmarks.bar.iter().filter_map(|n| match n {
                            crate::bookmarks::BookmarkNode::Url(item) => Some(item),
                            crate::bookmarks::BookmarkNode::Folder(_) => None,
                        }))
                        .take(limit)
                        .cloned()
                        .collect::<Vec<_>>()
                } else {
                    self.bookmarks.search(&q).into_iter().take(limit).collect()
                };
                for bm in bms {
                    if seen.insert(bm.url.clone()) {
                        out.push(PaletteEntry {
                            action: format!("nav:{}", bm.url),
                            category: tr!("북마크"),
                            title: bm.title,
                            subtitle: bm.url,
                            shortcut: "",
                            badge: String::new(),
                            icon_kind: PaletteIcon::Bookmark,
                        });
                    }
                }
            }
            if include_hist && (!q.is_empty() || filter == PaletteFilter::History) {
                let limit = if filter == PaletteFilter::History { 12 } else { 6 };
                let hists = if q.is_empty() {
                    self.history.recent(limit)
                } else {
                    self.history.search_history(&q, limit)
                };
                for hist in hists {
                    if seen.insert(hist.url.clone()) {
                        let title = if hist.title.trim().is_empty() {
                            hist.url.clone()
                        } else {
                            hist.title
                        };
                        out.push(PaletteEntry {
                            action: format!("nav:{}", hist.url),
                            category: tr!("방문 기록"),
                            title,
                            subtitle: hist.url,
                            shortcut: "",
                            badge: String::new(),
                            icon_kind: PaletteIcon::History,
                        });
                    }
                }
            }
        }

        if !q.is_empty() && filter == PaletteFilter::All {
            let engine = self.prefs.search_engine;
            let target = normalize_url_input_with(raw_query, engine);
            out.push(PaletteEntry {
                action: format!("nav:{target}"),
                category: tr!("웹 이동"),
                title: if crate::prefs::SearchEngine::is_search_url(&target) {
                    tr!(
                        "{engine}에서 \"{q}\" 검색",
                        engine = engine.label(),
                        q = raw_query.trim()
                    )
                } else {
                    tr!("{target} 열기", target = target)
                },
                subtitle: target,
                shortcut: "Enter",
                badge: String::new(),
                icon_kind: PaletteIcon::Search,
            });
        }

        out
    }

    fn build_palette_tabs(&self, q: &str, include_current_on_empty: bool) -> Vec<PaletteEntry> {
        let mut others = Vec::new();
        let mut current = None;
        for (idx, tab) in self.tabs.iter().enumerate() {
            let is_cur = idx == self.active_tab;
            if q.is_empty() && is_cur && !include_current_on_empty {
                continue;
            }
            if !q.is_empty() && !tab.title.to_lowercase().contains(q) && !tab.url.to_lowercase().contains(q) {
                continue;
            }
            let status = if is_cur {
                tr!("현재 탭")
            } else if !tab.is_loaded() && !tab.js_mode {
                tr!("절전 (0 MB)")
            } else {
                tr!("활성")
            };
            let entry = PaletteEntry {
                action: format!("tab:{idx}"),
                category: tr!("열린 탭"),
                title: tab.title.clone(),
                subtitle: format!("{status} · {}", tab.url),
                shortcut: "",
                badge: if is_cur {
                    tr!("현재").to_string()
                } else {
                    String::new()
                },
                icon_kind: PaletteIcon::Tab,
            };
            if is_cur {
                current = Some(entry);
            } else {
                others.push(entry);
            }
        }
        // Keep empty-query tab section compact in `All` mode so it doesn't dominate the palette.
        if q.is_empty() && !include_current_on_empty {
            others.truncate(5);
        }
        if let Some(cur) = current {
            others.push(cur);
        }
        others
    }

    fn build_palette_commands(
        &self,
        q: &str,
        is_web_page: bool,
        is_mac: bool,
        recent_actions: &[String],
    ) -> Vec<PaletteEntry> {
        let active = &self.tabs[self.active_tab];
        let has_closed = !self.closed_tabs.is_empty();
        let zoomed = (active.zoom - 1.0).abs() > 0.001;
        let zoom_pct = format!("{:.0}%", active.zoom * 100.0);
        let dl_count = self
            .downloads
            .iter()
            .filter(|d| d.status == crate::chrome_ui::DownloadStatus::InProgress)
            .count()
            + self.unseen_downloads;
        let is_bookmarked = self.bookmarks.contains_url(&active.url);
        let popup_allowed =
            crate::prefs::UiPrefs::host_key(&active.url).is_some_and(|h| self.prefs.popup_hosts.contains(&h));

        let cat_core = tr!("자주 쓰는 명령");
        let cat_tools = tr!("화면 및 도구");
        let cat_more = tr!("설정 및 기타");

        let mut specs: Vec<CmdSpec> = Vec::with_capacity(32);

        // Urgent contextual commands at the very top when relevant.
        if has_closed {
            specs.push(CmdSpec {
                action: "reopen-tab".into(),
                category: cat_core,
                title: tr!("닫은 탭 다시 열기"),
                subtitle: tr!("방금 닫은 페이지 복원").to_string(),
                shortcut: if is_mac { "⌘⇧T" } else { "Ctrl+Shift+T" },
                badge: tr!("닫힌 탭 {n}개", n = self.closed_tabs.len()),
                icon_kind: PaletteIcon::Tab,
                keywords: "reopen undo close restore tab 닫은 복원",
                page_only: false,
                priority: 0,
            });
        }
        if let Some(info) = &self.update_info {
            specs.push(CmdSpec {
                action: "apply-update".into(),
                category: cat_core,
                title: tr!("업데이트 설치"),
                subtitle: tr!("새 버전 {ver} 설치", ver = info.version),
                shortcut: "",
                badge: info.version.clone(),
                icon_kind: PaletteIcon::Zap,
                keywords: "update upgrade install 업데이트 설치",
                page_only: false,
                priority: 1,
            });
        }

        // Core everyday commands (ordered by real-world browser frequency).
        specs.push(CmdSpec {
            action: "new-tab".into(),
            category: cat_core,
            title: tr!("새 탭 열기"),
            subtitle: tr!("빈 대시보드 및 주소창 포커스").to_string(),
            shortcut: if is_mac { "⌘T" } else { "Ctrl+T" },
            badge: String::new(),
            icon_kind: PaletteIcon::Command,
            keywords: "new tab 새탭",
            page_only: false,
            priority: 2,
        });
        specs.push(CmdSpec {
            action: "open-find".into(),
            category: cat_core,
            title: tr!("페이지 내 찾기"),
            subtitle: tr!("현재 페이지에서 텍스트 검색").to_string(),
            shortcut: if is_mac { "⌘F" } else { "Ctrl+F" },
            badge: String::new(),
            icon_kind: PaletteIcon::Search,
            keywords: "find search 검색 찾기",
            page_only: false,
            priority: 3,
        });
        if zoomed {
            specs.push(CmdSpec {
                action: "zoom-reset".into(),
                category: cat_core,
                title: tr!("화면 배율 100% 초기화"),
                subtitle: tr!("현재: {zoom}%", zoom = format!("{:.0}", active.zoom * 100.0)),
                shortcut: if is_mac { "⌘0" } else { "Ctrl+0" },
                badge: zoom_pct.clone(),
                icon_kind: PaletteIcon::Command,
                keywords: "zoom reset 배율 확대 축소 초기화",
                page_only: false,
                priority: 4,
            });
        }
        specs.push(CmdSpec {
            action: "chat-summarize-page".into(),
            category: cat_core,
            title: tr!("현재 페이지 AI 요약"),
            subtitle: tr!("열린 웹페이지의 핵심 내용을 AI 어시스턴트로 요약").to_string(),
            shortcut: "",
            badge: String::new(),
            icon_kind: PaletteIcon::Zap,
            keywords: "ai summarize summary copilot 요약 정리 챗봇",
            page_only: true,
            priority: 5,
        });
        specs.push(CmdSpec {
            action: "toggle-sidebar".into(),
            category: cat_core,
            title: if self.sidebar_open {
                tr!("AI 어시스턴트 사이드바 닫기")
            } else {
                tr!("AI 어시스턴트 사이드바 열기")
            },
            subtitle: tr!("Gemini · Claude · Codex · API 챗봇 패널").to_string(),
            shortcut: if is_mac { "⌘⇧I" } else { "Ctrl+Shift+I" },
            badge: if self.sidebar_open {
                tr!("열림").to_string()
            } else {
                tr!("닫힘").to_string()
            },
            icon_kind: PaletteIcon::Zap,
            keywords: "ai chat copilot assistant claude agy gemini codex 사이드바 챗봇",
            page_only: false,
            priority: 6,
        });
        specs.push(CmdSpec {
            action: "translate".into(),
            category: cat_core,
            title: if active.translated.is_some() {
                tr!("원문 보기 (번역 끄기)")
            } else {
                tr!("페이지 번역 (자동 방향 감지)")
            },
            subtitle: tr!("화면 언어로 번역 (이미 같은 언어면 영어로) · 본문이 Google로 전송됨").to_string(),
            shortcut: "Alt+T",
            badge: if active.translated.is_some() {
                tr!("번역됨").to_string()
            } else {
                String::new()
            },
            icon_kind: PaletteIcon::Book,
            keywords: "translate 번역 영어 한국어 korean english",
            page_only: true,
            priority: 7,
        });
        specs.push(CmdSpec {
            action: "toggle-reader".into(),
            category: cat_core,
            title: if active.reader_mode {
                tr!("리더 모드 끄기")
            } else {
                tr!("리더 모드 켜기")
            },
            subtitle: tr!("방해 요소 없는 읽기 화면으로 전환").to_string(),
            shortcut: "Alt+R",
            badge: if active.reader_mode {
                "ON".to_string()
            } else {
                String::new()
            },
            icon_kind: PaletteIcon::Book,
            keywords: "reader article 리더 읽기",
            page_only: true,
            priority: 8,
        });
        specs.push(CmdSpec {
            action: "toggle-bookmark".into(),
            category: cat_core,
            title: if is_bookmarked {
                tr!("현재 페이지 북마크 해제")
            } else {
                tr!("현재 페이지 북마크 추가")
            },
            subtitle: tr!("개인 북마크에 저장/삭제").to_string(),
            shortcut: if is_mac { "⌘D" } else { "Ctrl+D" },
            badge: if is_bookmarked {
                tr!("저장됨").to_string()
            } else {
                String::new()
            },
            icon_kind: PaletteIcon::Bookmark,
            keywords: "bookmark star 북마크 즐겨찾기",
            page_only: true,
            priority: 9,
        });
        specs.push(CmdSpec {
            action: "nav:rust://history".into(),
            category: cat_core,
            title: tr!("방문 기록 보기"),
            subtitle: tr!("최근 방문한 웹 페이지 타임라인").to_string(),
            shortcut: if is_mac { "⌘H" } else { "Ctrl+H" },
            badge: String::new(),
            icon_kind: PaletteIcon::History,
            keywords: "history timeline 방문 기록 히스토리",
            page_only: false,
            priority: 10,
        });
        specs.push(CmdSpec {
            action: "nav:rust://bookmarks".into(),
            category: cat_core,
            title: tr!("북마크 관리자 열기"),
            subtitle: tr!("폴더별 북마크 탐색 및 검색").to_string(),
            shortcut: if is_mac { "⌘⇧O" } else { "Ctrl+Shift+O" },
            badge: String::new(),
            icon_kind: PaletteIcon::Bookmark,
            keywords: "bookmarks manager 북마크 관리",
            page_only: false,
            priority: 11,
        });
        specs.push(CmdSpec {
            action: "open-downloads".into(),
            category: cat_core,
            title: tr!("다운로드 목록"),
            subtitle: tr!("최근 다운로드 파일 확인 및 열기").to_string(),
            shortcut: if is_mac { "⌘J" } else { "Ctrl+J" },
            badge: if dl_count > 0 {
                dl_count.to_string()
            } else {
                String::new()
            },
            icon_kind: PaletteIcon::Command,
            keywords: "download file 다운로드 파일 저장",
            page_only: false,
            priority: 12,
        });
        if !has_closed {
            specs.push(CmdSpec {
                action: "reopen-tab".into(),
                category: cat_core,
                title: tr!("닫은 탭 다시 열기"),
                subtitle: tr!("방금 닫은 페이지 복원").to_string(),
                shortcut: if is_mac { "⌘⇧T" } else { "Ctrl+Shift+T" },
                badge: String::new(),
                icon_kind: PaletteIcon::Tab,
                keywords: "reopen undo close restore tab 닫은 복원",
                page_only: false,
                priority: 13,
            });
        }
        specs.push(CmdSpec {
            action: "close-current-tab".into(),
            category: cat_core,
            title: tr!("현재 탭 닫기"),
            subtitle: tr!("현재 보고 있는 탭 닫기").to_string(),
            shortcut: if is_mac { "⌘W" } else { "Ctrl+W" },
            badge: String::new(),
            icon_kind: PaletteIcon::Tab,
            keywords: "close tab 탭 닫기",
            page_only: false,
            priority: 14,
        });
        specs.push(CmdSpec {
            action: "duplicate-tab".into(),
            category: cat_core,
            title: tr!("탭 복제"),
            subtitle: tr!("현재 탭과 같은 페이지 열기").to_string(),
            shortcut: "",
            badge: String::new(),
            icon_kind: PaletteIcon::Tab,
            keywords: "duplicate clone tab 탭 복제",
            page_only: false,
            priority: 15,
        });
        specs.push(CmdSpec {
            action: "toggle-pin-tab".into(),
            category: cat_core,
            title: if active.pinned {
                tr!("탭 고정 해제")
            } else {
                tr!("탭 고정")
            },
            subtitle: tr!("탭을 왼쪽에 작게 고정").to_string(),
            shortcut: "",
            badge: String::new(),
            icon_kind: PaletteIcon::Tab,
            keywords: "pin unpin tab 탭 고정 해제",
            page_only: false,
            priority: 16,
        });
        specs.push(CmdSpec {
            action: "print-page".into(),
            category: cat_core,
            title: tr!("인쇄"),
            subtitle: tr!("현재 페이지 인쇄").to_string(),
            shortcut: if is_mac { "⌘P" } else { "Ctrl+P" },
            badge: String::new(),
            icon_kind: PaletteIcon::Command,
            keywords: "print pdf 인쇄 프린트",
            page_only: true,
            priority: 17,
        });

        // Secondary display & tool commands.
        specs.push(CmdSpec {
            action: "toggle-js".into(),
            category: cat_tools,
            title: if active.js_mode {
                tr!("순수 Rust Clean 모드로 전환")
            } else {
                tr!("JS 호환 모드 (WebView2)로 전환")
            },
            subtitle: tr!("현재 탭의 렌더링 엔진 전환").to_string(),
            shortcut: "",
            badge: if active.js_mode { "JS" } else { "Clean" }.to_string(),
            icon_kind: PaletteIcon::Zap,
            keywords: "js webview blitz clean 엔진 모드",
            page_only: true,
            priority: 20,
        });
        specs.push(CmdSpec {
            action: "cycle-theme".into(),
            category: cat_tools,
            title: tr!("테마 모드 전환"),
            subtitle: tr!("현재: {theme}", theme = self.prefs.theme.label()),
            shortcut: "",
            badge: self.prefs.theme.label().to_string(),
            icon_kind: PaletteIcon::Theme,
            keywords: "theme dark light mode 테마 다크 라이트",
            page_only: false,
            priority: 21,
        });
        if !zoomed {
            specs.push(CmdSpec {
                action: "zoom-reset".into(),
                category: cat_tools,
                title: tr!("화면 배율 100% 초기화"),
                subtitle: tr!("확대/축소 기본값으로 되돌리기").to_string(),
                shortcut: if is_mac { "⌘0" } else { "Ctrl+0" },
                badge: "100%".to_string(),
                icon_kind: PaletteIcon::Command,
                keywords: "zoom reset 배율 확대 축소 초기화",
                page_only: false,
                priority: 22,
            });
        }
        specs.push(CmdSpec {
            action: "toggle-bm-bar".into(),
            category: cat_tools,
            title: if self.prefs.show_bookmarks_bar {
                tr!("북마크 바 숨기기")
            } else {
                tr!("북마크 바 표시하기")
            },
            subtitle: tr!("상단 북마크 툴바 공간 전환").to_string(),
            shortcut: if is_mac { "⌘⇧B" } else { "Ctrl+Shift+B" },
            badge: if self.prefs.show_bookmarks_bar { "ON" } else { "OFF" }.to_string(),
            icon_kind: PaletteIcon::Command,
            keywords: "bookmark bar toggle 북마크 바",
            page_only: false,
            priority: 23,
        });
        specs.push(CmdSpec {
            action: "new-window".into(),
            category: cat_tools,
            title: tr!("새 창 열기"),
            subtitle: tr!("독립된 새 브라우저 창 실행").to_string(),
            shortcut: if is_mac { "⌘N" } else { "Ctrl+N" },
            badge: String::new(),
            icon_kind: PaletteIcon::Command,
            keywords: "new window 새창",
            page_only: false,
            priority: 24,
        });
        specs.push(CmdSpec {
            action: "new-incognito".into(),
            category: cat_tools,
            title: tr!("새 시크릿 창 열기"),
            subtitle: tr!("방문 기록·쿠키·세션이 저장되지 않는 창").to_string(),
            shortcut: if is_mac { "⌘⇧N" } else { "Ctrl+Shift+N" },
            badge: String::new(),
            icon_kind: PaletteIcon::Command,
            keywords: "incognito private secret 시크릿 사생활 보호",
            page_only: false,
            priority: 25,
        });
        specs.push(CmdSpec {
            action: "open-clear-data".into(),
            category: cat_tools,
            title: tr!("인터넷 사용 기록 삭제"),
            subtitle: tr!("방문 기록·캐시·쿠키 선택 삭제").to_string(),
            shortcut: if is_mac { "⌘⇧⌫" } else { "Ctrl+Shift+Del" },
            badge: String::new(),
            icon_kind: PaletteIcon::Command,
            keywords: "clear browsing data history cookies cache 삭제 기록 쿠키 캐시",
            page_only: false,
            priority: 26,
        });
        specs.push(CmdSpec {
            action: "toggle-fullscreen".into(),
            category: cat_tools,
            title: tr!("전체화면 전환"),
            subtitle: tr!("테두리 없는 전체화면 켜기/끄기").to_string(),
            shortcut: if is_mac { "⌘⌃F" } else { "F11" },
            badge: if self.user_fullscreen { "ON" } else { "OFF" }.to_string(),
            icon_kind: PaletteIcon::Command,
            keywords: "fullscreen full screen 전체화면",
            page_only: false,
            priority: 27,
        });
        specs.push(CmdSpec {
            action: "add-reading-list".into(),
            category: cat_core,
            title: tr!("읽기 목록에 추가"),
            subtitle: tr!("나중에 읽을 웹페이지 저장").to_string(),
            shortcut: "",
            badge: String::new(),
            icon_kind: PaletteIcon::Book,
            keywords: "reading list save later 읽기 목록 저장",
            page_only: true,
            priority: 9,
        });
        specs.push(CmdSpec {
            action: "nav:rust://reading-list".into(),
            category: cat_tools,
            title: tr!("읽기 목록 열기"),
            subtitle: tr!("저장된 나중에 읽기 항목 관리").to_string(),
            shortcut: "",
            badge: String::new(),
            icon_kind: PaletteIcon::Book,
            keywords: "reading list 읽기 목록",
            page_only: false,
            priority: 28,
        });
        specs.push(CmdSpec {
            action: "copy-url".into(),
            category: cat_core,
            title: tr!("현재 주소 복사"),
            subtitle: tr!("현재 탭의 URL을 클립보드에 복사").to_string(),
            shortcut: "",
            badge: String::new(),
            icon_kind: PaletteIcon::Command,
            keywords: "copy url link 주소 복사 링크",
            page_only: true,
            priority: 10,
        });
        specs.push(CmdSpec {
            action: "toggle-mute-active".into(),
            category: cat_tools,
            title: if active.muted {
                tr!("현재 탭 소리 켜기")
            } else {
                tr!("현재 탭 음소거")
            },
            subtitle: tr!("현재 탭의 오디오/비디오 소리 전환").to_string(),
            shortcut: "",
            badge: if active.muted { "MUTED" } else { "" }.to_string(),
            icon_kind: PaletteIcon::Command,
            keywords: "mute audio sound unmute 음소거 소리",
            page_only: true,
            priority: 29,
        });
        specs.push(CmdSpec {
            action: "tab-group-new-active".into(),
            category: cat_tools,
            title: tr!("새 탭 그룹 만들기"),
            subtitle: tr!("현재 탭을 새 컬러 그룹으로 묶기").to_string(),
            shortcut: "",
            badge: String::new(),
            icon_kind: PaletteIcon::Tab,
            keywords: "tab group color 탭 그룹 묶기",
            page_only: false,
            priority: 30,
        });
        let filter_on = self.net_provider.is_filter_enabled();
        specs.push(CmdSpec {
            action: "toggle-filter".into(),
            category: cat_tools,
            title: if filter_on {
                tr!("트래커 차단 끄기")
            } else {
                tr!("트래커 차단 켜기")
            },
            subtitle: tr!("광고·추적 스크립트 및 iframe 차단 전환").to_string(),
            shortcut: "",
            badge: if filter_on { "ON" } else { "OFF" }.to_string(),
            icon_kind: PaletteIcon::Shield,
            keywords: "adblock tracker shield 광고 트래커 차단",
            page_only: false,
            priority: 25,
        });

        // Niche / rare / one-time setup commands (pushed to bottom).
        specs.extend([
            CmdSpec {
                action: "cite:ieee".into(),
                category: cat_more,
                title: tr!("출처 복사 · IEEE"),
                subtitle: tr!("현재 페이지 인용문을 클립보드로 복사").to_string(),
                shortcut: "",
                badge: String::new(),
                icon_kind: PaletteIcon::Book,
                keywords: "cite citation 출처 인용 reference ieee",
                page_only: true,
                priority: 40,
            },
            CmdSpec {
                action: "cite:apa".into(),
                category: cat_more,
                title: tr!("출처 복사 · APA 7"),
                subtitle: tr!("저자. (연도, 월 일). 제목. 사이트. URL").to_string(),
                shortcut: "",
                badge: String::new(),
                icon_kind: PaletteIcon::Book,
                keywords: "cite citation 출처 인용 reference apa",
                page_only: true,
                priority: 41,
            },
            CmdSpec {
                action: "cite:slide".into(),
                category: cat_more,
                title: tr!("출처 복사 · 발표자료"),
                subtitle: tr!("출처: 사이트, \"제목\", URL (접속일)").to_string(),
                shortcut: "",
                badge: String::new(),
                icon_kind: PaletteIcon::Book,
                keywords: "cite citation 출처 인용 reference slide ppt 발표",
                page_only: true,
                priority: 42,
            },
            CmdSpec {
                action: "cite:mla".into(),
                category: cat_more,
                title: tr!("출처 복사 · MLA 9"),
                subtitle: tr!("저자. \"제목.\" 사이트, 날짜, URL.").to_string(),
                shortcut: "",
                badge: String::new(),
                icon_kind: PaletteIcon::Book,
                keywords: "cite citation 출처 인용 reference mla",
                page_only: true,
                priority: 43,
            },
            CmdSpec {
                action: "toggle-popups".into(),
                category: cat_more,
                title: if popup_allowed {
                    tr!("이 사이트 팝업 허용 해제")
                } else {
                    tr!("이 사이트 팝업 허용")
                },
                subtitle: tr!("이 사이트가 여는 팝업을 차단하지 않고 팝업 창으로 열기").to_string(),
                shortcut: "",
                badge: if popup_allowed {
                    tr!("허용").to_string()
                } else {
                    tr!("차단").to_string()
                },
                icon_kind: PaletteIcon::Command,
                keywords: "popup pop-up allow block window 팝업 허용 차단 새창",
                page_only: true,
                priority: 44,
            },
            CmdSpec {
                action: "trim-memory".into(),
                category: cat_more,
                title: tr!("메모리 즉시 회수 (Trim Working Set)"),
                subtitle: tr!("OS에 유휴 힙 메모리 반환").to_string(),
                shortcut: "",
                badge: String::new(),
                icon_kind: PaletteIcon::Memory,
                keywords: "memory ram trim gc 메모리 회수 정리",
                page_only: false,
                priority: 45,
            },
            CmdSpec {
                action: "toggle-https-only".into(),
                category: cat_more,
                title: if self.prefs.https_only {
                    tr!("HTTPS-Only 끄기")
                } else {
                    tr!("HTTPS-Only 켜기")
                },
                subtitle: tr!("http 주소를 https로 자동 업그레이드").to_string(),
                shortcut: "",
                badge: if self.prefs.https_only { "ON" } else { "OFF" }.to_string(),
                icon_kind: PaletteIcon::Shield,
                keywords: "https tls secure upgrade 보안",
                page_only: false,
                priority: 46,
            },
            CmdSpec {
                action: "sync-chrome".into(),
                category: cat_more,
                title: tr!("Chrome에서 가져오기"),
                subtitle: tr!("로컬 Chrome 프로필 북마크 가져오기").to_string(),
                shortcut: "",
                badge: String::new(),
                icon_kind: PaletteIcon::Command,
                keywords: "chrome sync import 크롬 가져오기",
                page_only: false,
                priority: 47,
            },
            CmdSpec {
                action: "check-updates".into(),
                category: cat_more,
                title: tr!("업데이트 확인"),
                subtitle: tr!("새 버전이 있으면 상단에 설치 버튼 표시").to_string(),
                shortcut: "",
                badge: String::new(),
                icon_kind: PaletteIcon::Command,
                keywords: "update upgrade version 최신 업데이트",
                page_only: false,
                priority: 48,
            },
        ]);

        if self.update_info.is_some() {
            specs.push(CmdSpec {
                action: "skip-update".into(),
                category: cat_more,
                title: tr!("이 업데이트 건너뛰기"),
                subtitle: tr!("다음 버전이 나올 때까지 알림 숨기기").to_string(),
                shortcut: "",
                badge: String::new(),
                icon_kind: PaletteIcon::Command,
                keywords: "update skip later 건너뛰기",
                page_only: false,
                priority: 49,
            });
        }

        if crate::bookmark_sync::configured() {
            specs.push(CmdSpec {
                action: "bookmark-sync-login".into(),
                category: cat_more,
                title: tr!("북마크 동기화 로그인"),
                subtitle: tr!("다른 기기의 Rust Clean Browser와만 동기화 · Google은 로그인용").to_string(),
                shortcut: "",
                badge: String::new(),
                icon_kind: PaletteIcon::Command,
                keywords: "bookmark sync google sign in 동기화 로그인",
                page_only: false,
                priority: 50,
            });
            if crate::bookmark_sync::load().is_some_and(|s| !s.token.is_empty()) {
                specs.extend([
                    CmdSpec {
                        action: "bookmark-sync-now".into(),
                        category: cat_more,
                        title: tr!("지금 북마크 동기화"),
                        subtitle: String::new(),
                        shortcut: "",
                        badge: String::new(),
                        icon_kind: PaletteIcon::Command,
                        keywords: "bookmark sync 동기화",
                        page_only: false,
                        priority: 51,
                    },
                    CmdSpec {
                        action: "bookmark-sync-merge".into(),
                        category: cat_more,
                        title: tr!("양쪽 북마크 합치기"),
                        subtitle: tr!("충돌 시 양쪽에 남은 북마크 보존").to_string(),
                        shortcut: "",
                        badge: String::new(),
                        icon_kind: PaletteIcon::Command,
                        keywords: "bookmark sync merge conflict 합치기 충돌",
                        page_only: false,
                        priority: 52,
                    },
                    CmdSpec {
                        action: "bookmark-sync-logout".into(),
                        category: cat_more,
                        title: tr!("북마크 동기화 로그아웃"),
                        subtitle: String::new(),
                        shortcut: "",
                        badge: String::new(),
                        icon_kind: PaletteIcon::Command,
                        keywords: "bookmark sync logout 로그아웃",
                        page_only: false,
                        priority: 53,
                    },
                ]);
            }
        }

        for lang in crate::i18n::Lang::ALL {
            if lang != crate::i18n::current() {
                specs.push(CmdSpec {
                    action: format!("lang:{}", lang.code()),
                    category: cat_more,
                    title: lang.native_name(),
                    subtitle: tr!("화면 언어 변경").to_string(),
                    shortcut: "",
                    badge: String::new(),
                    icon_kind: PaletteIcon::Command,
                    keywords: "language lang 언어 语言 言語 english chinese japanese korean 中文 日本語 한국어",
                    page_only: false,
                    priority: 60,
                });
            }
        }

        if q.is_empty() {
            // Hide page-only actions on `rust://` internal pages when browsing commands.
            let applicable: Vec<CmdSpec> = specs.into_iter().filter(|c| is_web_page || !c.page_only).collect();

            // Promote up to 3 most recently executed commands into `최근 사용`, deduplicating below.
            let mut promoted_actions = HashSet::new();
            let mut recent_entries = Vec::new();
            for act in recent_actions {
                if recent_entries.len() >= 3 {
                    break;
                }
                if let Some(spec) = applicable.iter().find(|c| &c.action == act) {
                    promoted_actions.insert(spec.action.clone());
                    recent_entries.push(PaletteEntry {
                        action: spec.action.clone(),
                        category: tr!("최근 사용"),
                        title: spec.title.to_string(),
                        subtitle: spec.subtitle.clone(),
                        shortcut: spec.shortcut,
                        badge: if spec.badge.is_empty() {
                            tr!("최근").to_string()
                        } else {
                            spec.badge.clone()
                        },
                        icon_kind: spec.icon_kind,
                    });
                }
            }

            let mut rest: Vec<CmdSpec> = applicable
                .into_iter()
                .filter(|c| !promoted_actions.contains(&c.action))
                .collect();
            rest.sort_by_key(|c| c.priority);

            let mut out = recent_entries;
            for c in rest {
                out.push(spec_to_entry(c));
            }
            out
        } else {
            let mut scored: Vec<(u8, u8, CmdSpec)> = specs
                .into_iter()
                .filter_map(|c| {
                    let score = match_score(q, c.title, &c.subtitle, c.keywords)?;
                    Some((score, c.priority, c))
                })
                .collect();
            scored.sort_by_key(|(score, prio, _)| (*score, *prio));
            scored.into_iter().map(|(_, _, c)| spec_to_entry(c)).collect()
        }
    }
}

fn spec_to_entry(c: CmdSpec) -> PaletteEntry {
    PaletteEntry {
        action: c.action,
        category: c.category,
        title: c.title.to_string(),
        subtitle: c.subtitle,
        shortcut: c.shortcut,
        badge: c.badge,
        icon_kind: c.icon_kind,
    }
}

/// Lower score = better match (`None` = no match).
fn match_score(q: &str, title: &str, subtitle: &str, keywords: &str) -> Option<u8> {
    let tl = title.to_lowercase();
    if tl.starts_with(q) {
        Some(0)
    } else if tl.contains(q) {
        Some(1)
    } else if subtitle.to_lowercase().contains(q) {
        Some(2)
    } else if keywords.to_lowercase().contains(q) {
        Some(3)
    } else {
        None
    }
}

fn is_trackable_palette_action(action: &str) -> bool {
    if action.starts_with("tab:") {
        return false;
    }
    if action.starts_with("nav:") && action != "nav:rust://history" && action != "nav:rust://bookmarks" {
        return false;
    }
    true
}

fn palette_height_for(items: &[PaletteEntry]) -> u32 {
    let mut cats = 0usize;
    let mut prev = "";
    for it in items {
        if it.category != prev {
            cats += 1;
            prev = it.category;
        }
    }
    palette_popup_height(items.len(), cats)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn match_score_prefers_title_prefix_over_keywords() {
        assert_eq!(match_score("새 탭", "새 탭 열기", "", ""), Some(0));
        assert_eq!(match_score("탭", "닫은 탭 다시 열기", "", ""), Some(1));
        assert_eq!(match_score("클립", "출처 복사", "클립보드로 복사", ""), Some(2));
        assert_eq!(match_score("adblock", "트래커 차단", "", "adblock tracker"), Some(3));
        assert_eq!(match_score("xyz", "새 탭 열기", "", ""), None);
    }

    #[test]
    fn trackable_actions_skip_tabs_and_web_urls() {
        assert!(!is_trackable_palette_action("tab:2"));
        assert!(!is_trackable_palette_action("nav:https://example.com"));
        assert!(is_trackable_palette_action("nav:rust://history"));
        assert!(is_trackable_palette_action("nav:rust://bookmarks"));
        assert!(is_trackable_palette_action("translate"));
    }

    #[test]
    fn palette_filter_cycles_forward_and_backward() {
        assert_eq!(PaletteFilter::All.step(true), PaletteFilter::Commands);
        assert_eq!(PaletteFilter::History.step(true), PaletteFilter::All);
        assert_eq!(PaletteFilter::All.step(false), PaletteFilter::History);
        assert_eq!(PaletteFilter::from_id("bm"), Some(PaletteFilter::Bookmarks));
    }
}
