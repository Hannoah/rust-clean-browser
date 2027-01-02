//! Popup windows: bookmark folder popups, address-bar suggestions, Command Palette (`Ctrl+K`),
//! and Find-in-Page bar (`Ctrl+F`). Each is a borderless always-on-top window so it renders
//! cleanly above both Blitz documents and JS-mode WebViews.

use super::BrowserApp;
use super::bus::{BrowserShellProvider, PopupEventHandler};
use super::find::FindMatch;
use super::helpers::{mouse_button, plain_coords, pointer_event, popup_window_style, primary_modifier, wheel_delta};
use crate::bookmarks::{BookmarkNode, BookmarkRootKind, format_spec};
use crate::chrome_ui::{
    BOOKMARK_EDITOR_WIDTH, BookmarkMenuKind, DOWNLOADS_POPUP_WIDTH, POPUP_WIDTH, PaletteEntry, PaletteFilter,
    SETTINGS_POPUP_WIDTH, SettingsPopupState, bookmark_editor_height, downloads_popup_height, estimate_popup_height,
    render_bookmark_editor_html, render_downloads_popup_html, render_settings_popup_html, render_suggest_popup_html,
    settings_popup_height, suggest_popup_height,
};
use crate::events::{winit_ime_to_blitz, winit_key_event_to_blitz};
use crate::history::Suggestion;
use anyrender::WindowRenderer;
use anyrender_vello_cpu::VelloCpuWindowRenderer;
use blitz_dom::{Document, EventDriver};
use blitz_html::HtmlDocument;
use blitz_paint::paint_scene;
use blitz_traits::events::{
    BlitzWheelDelta, BlitzWheelEvent, MouseEventButtons, PointerCoords, PointerDetails, UiEvent,
};
use blitz_traits::shell::{ShellProvider, Viewport};
use std::borrow::Cow;
use std::sync::Arc;
use std::time::Instant;
use winit::dpi::{LogicalPosition, LogicalSize, PhysicalPosition, PhysicalSize};
use winit::event::{ElementState, WindowEvent};
use winit::event_loop::ActiveEventLoop;
use winit::keyboard::{KeyCode, PhysicalKey};
use winit::window::{Window, WindowAttributes, WindowId, WindowLevel};

#[derive(Clone)]
pub(super) struct BookmarkFolderReturn {
    key: String,
    root: BookmarkRootKind,
    path: Vec<usize>,
    base_depth: usize,
    root_title: String,
    index_offset: usize,
    anchor_x: f64,
}

#[derive(Clone)]
pub(super) enum BookmarkEditorMode {
    EditUrl { spec: String },
    EditFolder { spec: String },
    AddFolder { parent_spec: String },
}

pub(super) enum PopupKind {
    Bookmarks {
        root: BookmarkRootKind,
        path: Vec<usize>,
        base_depth: usize,
        root_title: String,
        index_offset: usize,
        selected: Option<usize>,
        anchor_x: f64,
    },
    /// Address-bar suggestions; `selected` is what Enter opens.
    Suggest {
        rows: Vec<Suggestion>,
        selected: usize,
        query: String,
    },
    /// Searchable launcher for open tabs, commands, bookmarks, and history (`Ctrl+K`).
    CommandPalette {
        query: String,
        filter: PaletteFilter,
        items: Vec<PaletteEntry>,
        selected: usize,
    },
    /// Floating Find-in-Page bar (`Ctrl+F`).
    FindBar {
        query: String,
        matches: Vec<FindMatch>,
        current: usize,
    },
    /// Recent downloads flyout (`Ctrl+J` or auto-opened on download start/finish).
    Downloads,
    /// Browser settings flyout (titlebar gear button).
    Settings { toggled_action: Option<String> },
    /// Right-click menu on a Clean-mode page (back/forward/reload/translate).
    PageMenu {
        translated: bool,
        can_back: bool,
        can_forward: bool,
    },
    /// Right-click menu on a tab (reload/duplicate/pin/mute/group/close others/close right).
    TabMenu {
        tab_id: u64,
        pinned: bool,
        muted: bool,
        has_group: bool,
        other_groups: Vec<(u64, String)>,
        can_close_others: bool,
        can_close_right: bool,
        has_closed: bool,
    },
    /// Right-click menu on a tab group pill chip.
    TabGroupMenu {
        group_id: u64,
        color: crate::tabs::TabGroupColor,
        collapsed: bool,
    },
    /// Selective browsing-data clearing dialog (`Cmd+Shift+Delete` / Settings / Palette).
    ClearData {
        history: bool,
        cache: bool,
        cookies: bool,
        downloads: bool,
    },
    /// Right-click menu on a bookmark chip, folder row, or empty bookmark bar.
    BookmarkMenu {
        spec: String,
        url: Option<String>,
        menu_kind: BookmarkMenuKind,
        return_folder: Option<BookmarkFolderReturn>,
    },
    /// Dialog popup for editing a bookmark URL, renaming a folder, or creating a new folder.
    BookmarkEditor {
        mode: BookmarkEditorMode,
        title: String,
        url: Option<String>,
        note: Option<String>,
        error: Option<String>,
        focused_url: bool,
        return_folder: Option<BookmarkFolderReturn>,
    },
}

pub(super) struct Popup {
    pub(super) key: String,
    pub(super) kind: PopupKind,
    /// Logical width.
    width: u32,
    pub(super) window: Arc<dyn Window>,
    renderer: VelloCpuWindowRenderer,
    pub(super) doc: HtmlDocument,
    win_size: PhysicalSize<u32>,
    hidpi_scale: f32,
    pointer_pos: PhysicalPosition<f64>,
    buttons: MouseEventButtons,
    pub(super) next_anim_frame: Option<Instant>,
}

impl Popup {
    fn coords(&self, pos: PhysicalPosition<f64>) -> PointerCoords {
        let logical: LogicalPosition<f32> = pos.to_logical(self.hidpi_scale as f64);
        let scroll = self.doc.viewport_scroll();
        plain_coords(logical.x, logical.y, scroll.x as f32, scroll.y as f32)
    }
}

/// Folder view data: (title, nodes, can_go_back, index_offset).
type PopupView<'a> = (String, Cow<'a, [BookmarkNode]>, bool, usize);

impl BrowserApp {
    pub(super) fn popup_owns(&self, window_id: WindowId) -> bool {
        self.popup.as_ref().is_some_and(|p| p.window.id() == window_id)
    }

    pub(super) fn context_popup_owns(&self, window_id: WindowId) -> bool {
        self.context_popup.as_ref().is_some_and(|p| p.window.id() == window_id)
    }

    pub(super) fn close_context_popup(&mut self, refocus_parent: bool) {
        if let Some(mut ctx) = self.context_popup.take() {
            ctx.renderer.suspend();
            drop(ctx);
            if refocus_parent && let Some(parent) = &self.popup {
                parent.window.focus_window();
            }
        }
    }

    pub(super) fn has_find_bar(&self) -> bool {
        matches!(self.popup.as_ref().map(|p| &p.kind), Some(PopupKind::FindBar { .. }))
    }

    pub(super) fn has_downloads_popup(&self) -> bool {
        matches!(self.popup.as_ref().map(|p| &p.kind), Some(PopupKind::Downloads))
    }

    pub(super) fn has_settings_popup(&self) -> bool {
        matches!(self.popup.as_ref().map(|p| &p.kind), Some(PopupKind::Settings { .. }))
    }

    pub(super) fn close_popup(&mut self) {
        self.hide_tooltip();
        self.close_context_popup(false);
        if let Some(mut popup) = self.popup.take() {
            let had_focus = matches!(
                popup.kind,
                PopupKind::Bookmarks { .. }
                    | PopupKind::CommandPalette { .. }
                    | PopupKind::FindBar { .. }
                    | PopupKind::Downloads
                    | PopupKind::Settings { .. }
                    | PopupKind::BookmarkEditor { .. }
            );
            if matches!(popup.kind, PopupKind::FindBar { .. }) {
                if let Some(wv) = &self.active_webview {
                    let _ = wv.evaluate_script("window.getSelection()?.removeAllRanges();");
                }
                if let Some(doc) = &mut self.tabs[self.active_tab].doc {
                    doc.clear_text_selection();
                }
            }
            self.recently_closed_popup = Some((popup.key.clone(), Instant::now()));
            popup.renderer.suspend();
            drop(popup);
            if had_focus && let Some(win) = &self.window {
                super::helpers::focus_main_window(&**win, false);
            }
        }
    }

    fn build_popup_view_data(
        &self,
        root: BookmarkRootKind,
        path: &[usize],
        base_depth: usize,
        index_offset: usize,
        root_title: &str,
    ) -> Option<PopupView<'_>> {
        let (folder_title, nodes) = self.bookmarks.resolve_folder(root, path)?;
        let at_base = path.len() <= base_depth;
        if at_base && index_offset > 0 {
            let sliced = match nodes {
                Cow::Borrowed(n) => Cow::Borrowed(&n[index_offset.min(n.len())..]),
                Cow::Owned(v) => Cow::Owned(v.into_iter().skip(index_offset).collect()),
            };
            Some((root_title.to_string(), sliced, false, index_offset))
        } else {
            let title = if path.is_empty() {
                root_title.to_string()
            } else {
                folder_title
            };
            Some((title, nodes, !at_base, 0))
        }
    }

    fn popup_doc(&self, html: &str, window: &Arc<dyn Window>, w: u32, h: u32, scale: f32) -> HtmlDocument {
        let shell: Arc<dyn ShellProvider> = Arc::new(BrowserShellProvider {
            window: Arc::clone(window),
            ime_transform: Arc::new(std::sync::Mutex::new((0.0, 0.0, 1.0))),
        });
        let vp = Viewport::new(w, h, scale, self.color_scheme);
        let mut doc = HtmlDocument::from_html(html, self.doc_config(vp, Some(shell)));
        // Resolve layout immediately so `set_focus_to` on `#find-input` / `#palette-input`
        // finds an initialized `TextInputData` and sets the OS IME cursor area accurately.
        doc.resolve(self.anim_time());
        doc
    }

    /// HTML and logical height for a popup's current content.
    fn popup_content(&self, kind: &PopupKind) -> Option<(String, u32)> {
        match kind {
            PopupKind::Bookmarks {
                root,
                path,
                base_depth,
                root_title,
                index_offset,
                selected,
                ..
            } => {
                let win_w_logical = (self.win_size.width as f32 / self.hidpi_scale.max(1.0)).max(340.0);
                let max_cols = ((win_w_logical - 16.0) / crate::chrome_ui::WATERFALL_COL_WIDTH as f32)
                    .floor()
                    .max(1.0) as usize;
                let total_depth = path.len().saturating_sub(*base_depth) + 1;
                let start_col = total_depth.saturating_sub(max_cols);
                let can_add_folder = *root != BookmarkRootKind::Custom;

                struct OwnedCol<'a> {
                    title: String,
                    nodes: std::borrow::Cow<'a, [BookmarkNode]>,
                    offset: usize,
                    selected: Option<usize>,
                    expanded: Option<usize>,
                    spec: String,
                }
                let mut owned_cols: Vec<OwnedCol<'_>> = Vec::new();
                for d in start_col..total_depth {
                    let abs_len = *base_depth + d;
                    let sub_path = &path[..abs_len];
                    let Some((title, nodes, _, eff_offset)) =
                        self.build_popup_view_data(*root, sub_path, *base_depth, *index_offset, root_title)
                    else {
                        break;
                    };
                    let expanded = path.get(abs_len).copied();
                    let col_sel = if d + 1 == total_depth { *selected } else { None };
                    let spec = format_spec(*root, sub_path);
                    owned_cols.push(OwnedCol {
                        title,
                        nodes,
                        offset: eff_offset,
                        selected: col_sel,
                        expanded,
                        spec,
                    });
                }
                if owned_cols.is_empty() {
                    return None;
                }
                let max_h = owned_cols
                    .iter()
                    .map(|c| estimate_popup_height(c.nodes.len(), false))
                    .max()
                    .unwrap_or(140);
                let cols: Vec<crate::chrome_ui::BookmarkPopupColumn<'_>> = owned_cols
                    .iter()
                    .map(|c| crate::chrome_ui::BookmarkPopupColumn {
                        title: &c.title,
                        nodes: &c.nodes,
                        index_offset: c.offset,
                        selected: c.selected,
                        expanded_idx: c.expanded,
                        parent_spec: &c.spec,
                        can_add_folder,
                    })
                    .collect();
                Some((crate::chrome_ui::render_bookmark_waterfall_html(&cols), max_h))
            }
            PopupKind::Suggest { rows, selected, query } => Some((
                render_suggest_popup_html(rows, *selected, query),
                suggest_popup_height(rows.len()),
            )),
            PopupKind::CommandPalette {
                query,
                filter,
                items,
                selected,
            } => Some(self.render_palette_initial(query, *filter, items, *selected)),
            PopupKind::FindBar {
                query,
                matches,
                current,
            } => Some(self.find_bar_popup_html(query, matches, *current)),
            PopupKind::Downloads => Some((
                render_downloads_popup_html(&self.downloads),
                downloads_popup_height(self.downloads.len()),
            )),
            PopupKind::Settings { toggled_action } => {
                let active = &self.tabs[self.active_tab];
                let is_web_page = !active.url.starts_with("rust://");
                let popup_allowed =
                    crate::prefs::UiPrefs::host_key(&active.url).is_some_and(|h| self.prefs.popup_hosts.contains(&h));
                let sleeping_count = self
                    .tabs
                    .iter()
                    .enumerate()
                    .filter(|(i, t)| *i != self.active_tab && !t.is_loaded() && !t.js_mode)
                    .count();
                let sync_configured = crate::bookmark_sync::configured();
                let sync_signed_in =
                    sync_configured && crate::bookmark_sync::load().is_some_and(|s| !s.token.is_empty());
                let update_version = self.update_info.as_ref().map(|u| u.version.as_str());
                let html = render_settings_popup_html(&SettingsPopupState {
                    theme: self.prefs.theme,
                    search_engine: self.prefs.search_engine,
                    mcp_enabled: self.prefs.mcp_enabled,
                    ai_translate: self.prefs.ai_translate,
                    lang: crate::i18n::current(),
                    show_bookmarks_bar: self.prefs.show_bookmarks_bar,
                    filter_enabled: self.net_provider.is_filter_enabled(),
                    blocked_count: self.net_provider.blocked_total(),
                    https_only: self.prefs.https_only,
                    is_web_page,
                    translated: active.translated.is_some(),
                    popup_allowed,
                    js_mode: active.js_mode,
                    working_set_mb: self.cached_ram_mb,
                    sleeping_count,
                    toggled_action: toggled_action.as_deref(),
                    update_version,
                    sync_configured,
                    sync_signed_in,
                });
                Some((html, settings_popup_height(sync_configured, update_version.is_some())))
            }
            PopupKind::PageMenu {
                translated,
                can_back,
                can_forward,
            } => Some((
                crate::chrome_ui::render_page_menu_html(*translated, *can_back, *can_forward),
                crate::chrome_ui::page_menu_height(),
            )),
            PopupKind::TabMenu {
                pinned,
                muted,
                has_group,
                other_groups,
                can_close_others,
                can_close_right,
                has_closed,
                ..
            } => Some((
                crate::chrome_ui::render_tab_menu_html(
                    *pinned,
                    *muted,
                    *has_group,
                    other_groups,
                    *can_close_others,
                    *can_close_right,
                    *has_closed,
                ),
                crate::chrome_ui::tab_menu_height(*pinned, *has_closed, *has_group, other_groups.len()),
            )),
            PopupKind::TabGroupMenu {
                group_id,
                color,
                collapsed,
            } => Some((
                crate::chrome_ui::render_tab_group_menu_html(*group_id, *color, *collapsed),
                crate::chrome_ui::tab_group_menu_height(),
            )),
            PopupKind::ClearData {
                history,
                cache,
                cookies,
                downloads,
            } => Some((
                crate::chrome_ui::render_clear_data_html(*history, *cache, *cookies, *downloads),
                crate::chrome_ui::clear_data_height(),
            )),
            PopupKind::BookmarkMenu { menu_kind, .. } => Some((
                crate::chrome_ui::render_bookmark_menu_html(*menu_kind),
                crate::chrome_ui::bookmark_menu_height(*menu_kind),
            )),
            PopupKind::BookmarkEditor {
                mode,
                title,
                url,
                note,
                error,
                ..
            } => {
                let (heading, submit_label) = match mode {
                    BookmarkEditorMode::EditUrl { .. } => (tr!("북마크 수정"), tr!("저장")),
                    BookmarkEditorMode::EditFolder { .. } => (tr!("폴더 이름 변경"), tr!("저장")),
                    BookmarkEditorMode::AddFolder { .. } => (tr!("새 폴더 추가"), tr!("추가")),
                };
                Some((
                    render_bookmark_editor_html(
                        heading,
                        title,
                        url.as_deref(),
                        note.as_deref(),
                        submit_label,
                        error.as_deref(),
                    ),
                    bookmark_editor_height(url.is_some(), error.is_some()),
                ))
            }
        }
    }

    /// Opens a popup window at main-window logical (`x`, `y`). `focus`: take keyboard focus
    /// (the suggestion dropdown must leave it in the address bar).
    #[allow(clippy::too_many_arguments)]
    fn build_popup_window(
        &self,
        event_loop: &dyn ActiveEventLoop,
        key: String,
        kind: PopupKind,
        x: f64,
        y: f64,
        width: u32,
        focus: bool,
    ) -> Option<Popup> {
        let (html, logical_h) = self.popup_content(&kind)?;
        let main_win = self.window.as_ref()?;
        let scale = main_win.scale_factor().max(1.0);
        let surf_pos = super::helpers::client_origin_on_screen(&**main_win);
        let attrs = WindowAttributes::default()
            .with_title("Popup")
            .with_decorations(false)
            .with_resizable(false)
            .with_active(focus)
            .with_window_level(WindowLevel::AlwaysOnTop)
            .with_surface_size(LogicalSize::new(width as f64, logical_h as f64))
            .with_position(PhysicalPosition::new(
                surf_pos.x + (x * scale).round() as i32,
                surf_pos.y + (y * scale).round() as i32,
            ));
        let popup_box = event_loop.create_window(popup_window_style(attrs)).ok()?;
        let popup_win: Arc<dyn Window> = Arc::from(popup_box);
        if focus {
            super::bus::enable_window_ime(&*popup_win);
        }
        let popup_scale = popup_win.scale_factor() as f32;
        let popup_size = popup_win.surface_size();
        let w = popup_size.width.max(1);
        let h = popup_size.height.max(1);
        // Entrance animation only when the popup opens; `refresh_popup` re-renders without it.
        let html = html.replacen("<body>", r#"<body class="rb-enter">"#, 1);
        let doc = self.popup_doc(&html, &popup_win, w, h, popup_scale);

        let mut renderer = VelloCpuWindowRenderer::new();
        renderer.resume(Arc::new(Arc::clone(&popup_win)), w, h, || {});
        renderer.complete_resume();
        renderer.set_size(w, h);

        popup_win.request_redraw();
        if focus {
            popup_win.focus_window();
        }

        Some(Popup {
            key,
            kind,
            width,
            window: popup_win,
            renderer,
            doc,
            win_size: popup_size,
            hidpi_scale: popup_scale,
            pointer_pos: PhysicalPosition::new(0.0, 0.0),
            buttons: MouseEventButtons::None,
            next_anim_frame: None,
        })
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn show_popup(
        &mut self,
        event_loop: &dyn ActiveEventLoop,
        key: String,
        kind: PopupKind,
        x: f64,
        y: f64,
        width: u32,
        focus: bool,
    ) {
        self.close_popup();
        self.popup = self.build_popup_window(event_loop, key, kind, x, y, width, focus);
    }

    /// Repositions the active popup relative to the main window after a resize, or closes
    /// click-anchored bookmark popups whose trigger chip may have moved.
    pub(super) fn reposition_popup(&mut self) {
        let url_rect = self.url_bar_rect();
        let chrome_h = self.chrome_height() as f64;
        let scale = self.hidpi_scale.max(1.0) as f64;
        let win_w = self.win_size.width as f64 / scale;
        let Some(main_win) = &self.window else {
            return;
        };
        let surf_pos = super::helpers::client_origin_on_screen(&**main_win);
        let Some(popup) = &self.popup else {
            return;
        };
        let (x, y) = match &popup.kind {
            PopupKind::Bookmarks { .. }
            | PopupKind::PageMenu { .. }
            | PopupKind::TabMenu { .. }
            | PopupKind::TabGroupMenu { .. }
            | PopupKind::BookmarkMenu { .. } => {
                self.close_popup();
                return;
            }
            PopupKind::ClearData { .. } => (
                ((win_w.max(400.0) - popup.width as f64) * 0.5).max(8.0),
                chrome_h + 24.0,
            ),
            PopupKind::Downloads => (
                (win_w.max(DOWNLOADS_POPUP_WIDTH as f64 + 16.0) - DOWNLOADS_POPUP_WIDTH as f64 - 14.0).max(8.0),
                chrome_h + 2.0,
            ),
            PopupKind::Settings { .. } => (
                (win_w.max(SETTINGS_POPUP_WIDTH as f64 + 16.0) - SETTINGS_POPUP_WIDTH as f64 - 10.0).max(8.0),
                chrome_h + 2.0,
            ),
            PopupKind::FindBar { .. } => (
                (win_w.max(crate::chrome_ui::FIND_BAR_WIDTH as f64 + 16.0)
                    - crate::chrome_ui::FIND_BAR_WIDTH as f64
                    - 14.0)
                    .max(8.0),
                chrome_h + 8.0,
            ),
            PopupKind::CommandPalette { .. } => (
                ((win_w.max(336.0) - popup.width as f64) * 0.5).max(8.0),
                crate::chrome_ui::TITLEBAR_HEIGHT as f64 + 12.0,
            ),
            PopupKind::BookmarkEditor { .. } => (
                ((win_w.max(380.0) - popup.width as f64) * 0.5).max(8.0),
                chrome_h + 16.0,
            ),
            PopupKind::Suggest { .. } => match url_rect {
                Some((ux, uy, _)) => (ux, uy + 4.0),
                None => {
                    self.close_popup();
                    return;
                }
            },
        };
        popup.window.set_outer_position(
            PhysicalPosition::new(
                surf_pos.x + (x * scale).round() as i32,
                surf_pos.y + (y * scale).round() as i32,
            )
            .into(),
        );
    }

    pub(super) fn resize_popup_height(&mut self, logical_h: u32) {
        let Some(popup) = &mut self.popup else {
            return;
        };
        let scale = popup.hidpi_scale;
        let phys_w = ((popup.width as f32) * scale).round().max(1.0) as u32;
        let phys_h = ((logical_h as f32) * scale).round().max(1.0) as u32;
        let _ = popup
            .window
            .request_surface_size(LogicalSize::new(popup.width as f64, logical_h as f64).into());
        popup.win_size = PhysicalSize::new(phys_w, phys_h);
        popup
            .doc
            .set_viewport(Viewport::new(phys_w, phys_h, scale, self.color_scheme));
        if popup.renderer.is_active() {
            popup.renderer.set_size(phys_w, phys_h);
        }
        popup.window.request_redraw();
    }

    pub(super) fn open_bookmark_popup(
        &mut self,
        event_loop: &dyn ActiveEventLoop,
        key: String,
        root: BookmarkRootKind,
        path: Vec<usize>,
        index_offset: usize,
        root_title: String,
    ) {
        // Clicking the currently open (or just focus-closed) bookmark chip toggles it shut.
        if self.popup.as_ref().is_some_and(|p| p.key == key) {
            self.close_popup();
            return;
        }
        if self
            .recently_closed_popup
            .as_ref()
            .is_some_and(|(k, t)| k == &key && t.elapsed().as_millis() < 250)
        {
            self.recently_closed_popup = None;
            return;
        }

        let base_depth = path.len();
        let Some((_, nodes, _, _)) = self.build_popup_view_data(root, &path, base_depth, index_offset, &root_title)
        else {
            return;
        };
        let icon_urls: Vec<String> = nodes
            .iter()
            .take(40)
            .filter_map(|n| match n {
                BookmarkNode::Url(item) => Some(item.url.clone()),
                BookmarkNode::Folder(_) => None,
            })
            .collect();
        drop(nodes);
        for url in &icon_urls {
            self.request_favicon(url);
        }
        self.pump_favicons();

        let scale = self.hidpi_scale.max(1.0) as f64;
        let win_w_logical = (self.win_size.width as f64 / scale).max(POPUP_WIDTH as f64);
        let x = (self.last_chrome_click_x_logical as f64 - 24.0)
            .clamp(8.0, (win_w_logical - POPUP_WIDTH as f64 - 8.0).max(8.0));
        let kind = PopupKind::Bookmarks {
            root,
            path,
            base_depth,
            root_title,
            index_offset,
            selected: None,
            anchor_x: x,
        };
        self.show_popup(
            event_loop,
            key,
            kind,
            x,
            self.chrome_height() as f64 - 1.0,
            POPUP_WIDTH,
            // Opened by hovering during a drag: don't steal focus (that would cancel the drag).
            !self.bm_drag.as_ref().is_some_and(|d| d.active),
        );
        // The new dropdown is above the drag label; the next pointer move recreates it on top.
        self.drag_ghost = None;
    }

    /// Re-renders the open popup after its content changed (resizing it to fit).
    pub(super) fn refresh_popup(&mut self) {
        let Some(popup) = &self.popup else {
            return;
        };
        let Some((html, logical_h)) = self.popup_content(&popup.kind) else {
            return;
        };
        let scale = popup.hidpi_scale;
        let win_w_logical = (self.win_size.width as f32 / scale.max(1.0)).max(340.0);
        let (logical_w, bm_anchor_x) = match &popup.kind {
            PopupKind::Bookmarks {
                path,
                base_depth,
                anchor_x,
                ..
            } => {
                let max_cols = ((win_w_logical - 16.0) / crate::chrome_ui::WATERFALL_COL_WIDTH as f32)
                    .floor()
                    .max(1.0) as usize;
                let cols = (path.len().saturating_sub(*base_depth) + 1).min(max_cols);
                let w = crate::chrome_ui::bookmark_waterfall_width(cols).min((win_w_logical - 16.0).round() as u32);
                (w, Some(*anchor_x))
            }
            _ => (popup.width, None),
        };
        let phys_w = ((logical_w as f32) * scale).round().max(1.0) as u32;
        let phys_h = ((logical_h as f32) * scale).round().max(1.0) as u32;
        let doc = self.popup_doc(&html, &popup.window, phys_w, phys_h, scale);

        let chrome_h = self.chrome_height() as f64;
        let surf_pos = self.window.as_deref().map(super::helpers::client_origin_on_screen);
        let Some(popup) = &mut self.popup else {
            return;
        };
        popup.width = logical_w;
        if let (Some(anchor_x), Some(origin)) = (bm_anchor_x, surf_pos) {
            let x = anchor_x.clamp(8.0, (win_w_logical as f64 - logical_w as f64 - 8.0).max(8.0));
            popup.window.set_outer_position(
                PhysicalPosition::new(
                    origin.x + (x * scale as f64).round() as i32,
                    origin.y + (chrome_h * scale as f64).round() as i32,
                )
                .into(),
            );
        }
        let _ = popup
            .window
            .request_surface_size(LogicalSize::new(logical_w as f64, logical_h as f64).into());
        popup.win_size = PhysicalSize::new(phys_w, phys_h);
        popup.doc = doc;
        if popup.renderer.is_active() {
            popup.renderer.set_size(phys_w, phys_h);
        }
        popup.window.request_redraw();
    }

    /// Opens or refreshes the Downloads flyout anchored at the top-right below the toolbar.
    pub(super) fn open_downloads_popup(&mut self, event_loop: &dyn ActiveEventLoop, focus: bool) {
        const KEY: &str = "downloads";
        if focus && self.unseen_downloads > 0 {
            self.unseen_downloads = 0;
            self.rebuild_chrome();
        }
        if self.has_downloads_popup() {
            self.refresh_popup();
            if focus && let Some(p) = &self.popup {
                p.window.focus_window();
            }
            return;
        }
        let scale = self.hidpi_scale.max(1.0) as f64;
        let win_w = (self.win_size.width as f64 / scale).max(DOWNLOADS_POPUP_WIDTH as f64 + 16.0);
        let x = (win_w - DOWNLOADS_POPUP_WIDTH as f64 - 14.0).max(8.0);
        let y = self.chrome_height() as f64 + 2.0;
        self.show_popup(
            event_loop,
            KEY.to_string(),
            PopupKind::Downloads,
            x,
            y,
            DOWNLOADS_POPUP_WIDTH,
            focus,
        );
    }

    /// Toggles the Downloads flyout from the toolbar button or `Ctrl+J`.
    pub(super) fn toggle_downloads_popup(&mut self, event_loop: &dyn ActiveEventLoop) {
        const KEY: &str = "downloads";
        if self.has_downloads_popup() {
            self.close_popup();
            return;
        }
        if self
            .recently_closed_popup
            .as_ref()
            .is_some_and(|(k, t)| k == KEY && t.elapsed().as_millis() < 250)
        {
            self.recently_closed_popup = None;
            return;
        }
        self.open_downloads_popup(event_loop, true);
    }

    /// Toggles the browser Settings flyout anchored under the titlebar gear button.
    pub(super) fn toggle_settings_popup(&mut self, event_loop: &dyn ActiveEventLoop) {
        const KEY: &str = "settings";
        if self.has_settings_popup() {
            self.close_popup();
            return;
        }
        if self
            .recently_closed_popup
            .as_ref()
            .is_some_and(|(k, t)| k == KEY && t.elapsed().as_millis() < 250)
        {
            self.recently_closed_popup = None;
            return;
        }
        let _ = self.cached_working_set_mb();
        let scale = self.hidpi_scale.max(1.0) as f64;
        let win_w = (self.win_size.width as f64 / scale).max(SETTINGS_POPUP_WIDTH as f64 + 16.0);
        let x = (win_w - SETTINGS_POPUP_WIDTH as f64 - 10.0).max(8.0);
        let y = self.chrome_height() as f64 + 2.0;
        self.show_popup(
            event_loop,
            KEY.to_string(),
            PopupKind::Settings { toggled_action: None },
            x,
            y,
            SETTINGS_POPUP_WIDTH,
            true,
        );
    }

    /// Opens the tab right-click menu at main-window physical `pos`.
    pub(super) fn open_tab_menu(&mut self, event_loop: &dyn ActiveEventLoop, pos: PhysicalPosition<f64>, idx: usize) {
        let Some(tab) = self.tabs.get(idx) else {
            return;
        };
        let tab_id = tab.id;
        let pinned = tab.pinned;
        let muted = tab.muted;
        let has_group = tab.group_id.is_some();
        let other_groups: Vec<(u64, String)> = self
            .tab_groups
            .iter()
            .filter(|g| Some(g.id) != tab.group_id)
            .take(3)
            .map(|g| (g.id, g.name.clone()))
            .collect();
        let can_close_others = self.tabs.iter().any(|t| t.id != tab_id && !t.pinned);
        let can_close_right = self.tabs[idx + 1..].iter().any(|t| !t.pinned);
        let has_closed = !self.closed_tabs.is_empty();
        let kind = PopupKind::TabMenu {
            tab_id,
            pinned,
            muted,
            has_group,
            other_groups,
            can_close_others,
            can_close_right,
            has_closed,
        };
        let scale = self.hidpi_scale.max(1.0) as f64;
        let win_w = self.win_size.width as f64 / scale;
        let w = crate::chrome_ui::PAGE_MENU_WIDTH as f64;
        let x = (pos.x / scale + 2.0).min(win_w - w - 4.0).max(0.0);
        let y = (pos.y / scale + 2.0).max(crate::chrome_ui::TITLEBAR_HEIGHT as f64 - 2.0);
        self.show_popup(
            event_loop,
            "tab-menu".to_string(),
            kind,
            x,
            y,
            crate::chrome_ui::PAGE_MENU_WIDTH,
            true,
        );
    }

    /// Opens the tab group right-click menu at main-window physical `pos`.
    pub(super) fn open_tab_group_menu(
        &mut self,
        event_loop: &dyn ActiveEventLoop,
        pos: PhysicalPosition<f64>,
        group_id: u64,
    ) {
        let Some(grp) = self.tab_groups.iter().find(|g| g.id == group_id) else {
            return;
        };
        let kind = PopupKind::TabGroupMenu {
            group_id,
            color: grp.color,
            collapsed: grp.collapsed,
        };
        let scale = self.hidpi_scale.max(1.0) as f64;
        let win_w = self.win_size.width as f64 / scale;
        let w = crate::chrome_ui::TAB_GROUP_MENU_WIDTH as f64;
        let x = (pos.x / scale + 2.0).min(win_w - w - 4.0).max(0.0);
        let y = (pos.y / scale + 2.0).max(crate::chrome_ui::TITLEBAR_HEIGHT as f64 - 2.0);
        self.show_popup(
            event_loop,
            "tab-group-menu".to_string(),
            kind,
            x,
            y,
            crate::chrome_ui::TAB_GROUP_MENU_WIDTH,
            true,
        );
    }

    /// Opens the selective browsing-data clearing dialog (`Cmd+Shift+Delete`).
    pub(super) fn open_clear_data_popup(&mut self, event_loop: &dyn ActiveEventLoop) {
        let kind = PopupKind::ClearData {
            history: true,
            cache: true,
            cookies: false,
            downloads: false,
        };
        let scale = self.hidpi_scale.max(1.0) as f64;
        let win_w = self.win_size.width as f64 / scale;
        let w = crate::chrome_ui::CLEAR_DATA_WIDTH
            .min((win_w - 16.0).round() as u32)
            .max(300);
        let x = ((win_w - w as f64) * 0.5).max(8.0);
        let y = crate::chrome_ui::chrome_height(self.prefs.show_bookmarks_bar) as f64 + 24.0;
        self.show_popup(event_loop, "clear-data".to_string(), kind, x, y, w, true);
    }

    /// Opens the page right-click menu at main-window physical `pos` (kept inside the window).
    pub(super) fn open_page_menu(&mut self, event_loop: &dyn ActiveEventLoop, pos: PhysicalPosition<f64>) {
        let tab = &self.tabs[self.active_tab];
        let kind = PopupKind::PageMenu {
            translated: tab.translated.is_some(),
            can_back: !tab.history_back.is_empty(),
            can_forward: !tab.history_forward.is_empty(),
        };
        let scale = self.hidpi_scale.max(1.0) as f64;
        let (win_w, win_h) = (self.win_size.width as f64 / scale, self.win_size.height as f64 / scale);
        let (w, h) = (
            crate::chrome_ui::PAGE_MENU_WIDTH as f64,
            crate::chrome_ui::page_menu_height() as f64,
        );
        let x = (pos.x / scale + 2.0).min(win_w - w - 4.0).max(0.0);
        let y = (pos.y / scale + 2.0).min(win_h - h - 4.0).max(0.0);
        self.show_popup(
            event_loop,
            "page-menu".to_string(),
            kind,
            x,
            y,
            crate::chrome_ui::PAGE_MENU_WIDTH,
            true,
        );
    }

    fn bookmark_folder_return(&self) -> Option<BookmarkFolderReturn> {
        let popup = self.popup.as_ref()?;
        match &popup.kind {
            PopupKind::Bookmarks {
                root,
                path,
                base_depth,
                root_title,
                index_offset,
                anchor_x,
                ..
            } => Some(BookmarkFolderReturn {
                key: popup.key.clone(),
                root: *root,
                path: path.clone(),
                base_depth: *base_depth,
                root_title: root_title.clone(),
                index_offset: *index_offset,
                anchor_x: *anchor_x,
            }),
            _ => None,
        }
    }

    fn reopen_bookmark_folder(&mut self, event_loop: &dyn ActiveEventLoop, mut ret: BookmarkFolderReturn) {
        while self.bookmarks.resolve_folder(ret.root, &ret.path).is_none() {
            if ret.path.is_empty() {
                return;
            }
            ret.path.pop();
        }
        let kind = PopupKind::Bookmarks {
            root: ret.root,
            path: ret.path,
            base_depth: ret.base_depth,
            root_title: ret.root_title,
            index_offset: ret.index_offset,
            selected: None,
            anchor_x: ret.anchor_x,
        };
        self.show_popup(
            event_loop,
            ret.key,
            kind,
            ret.anchor_x,
            self.chrome_height() as f64 - 1.0,
            POPUP_WIDTH,
            true,
        );
    }

    fn reload_bookmark_views(&mut self) {
        self.rebuild_chrome();
        let cur_url = self.tabs[self.active_tab].url.clone();
        if cur_url.starts_with("rust://bookmarks") || cur_url == "rust://home" {
            let scroll = self.current_scroll_y();
            self.load_active_tab(false, Some(scroll));
        }
    }

    pub(super) fn open_bookmark_editor(
        &mut self,
        event_loop: &dyn ActiveEventLoop,
        mode: BookmarkEditorMode,
        return_folder: Option<BookmarkFolderReturn>,
    ) {
        let (title, url, note) = match &mode {
            BookmarkEditorMode::EditUrl { spec } => {
                let Some((t, Some(u))) = self.bookmarks.peek_spec(spec) else {
                    return;
                };
                let n = self.bookmarks.peek_note_spec(spec);
                (t, Some(u), Some(n))
            }
            BookmarkEditorMode::EditFolder { spec } => {
                let Some((t, None)) = self.bookmarks.peek_spec(spec) else {
                    return;
                };
                (t, None, None)
            }
            BookmarkEditorMode::AddFolder { .. } => (String::new(), None, None),
        };
        let scale = self.hidpi_scale.max(1.0) as f64;
        let win_w = (self.win_size.width as f64 / scale).max(380.0);
        let x = ((win_w - BOOKMARK_EDITOR_WIDTH as f64) * 0.5).max(8.0);
        let y = self.chrome_height() as f64 + 16.0;
        let kind = PopupKind::BookmarkEditor {
            mode,
            title,
            url,
            note,
            error: None,
            focused_url: false,
            return_folder,
        };
        self.show_popup(
            event_loop,
            "bookmark-editor".to_string(),
            kind,
            x,
            y,
            BOOKMARK_EDITOR_WIDTH,
            true,
        );
        self.focus_bookmark_editor_input(false, true);
    }

    fn focus_bookmark_editor_input(&mut self, focus_url: bool, select_all: bool) {
        let Some(popup) = &mut self.popup else {
            return;
        };
        if let PopupKind::BookmarkEditor { focused_url, url, .. } = &mut popup.kind {
            *focused_url = focus_url && url.is_some();
        } else {
            return;
        }
        let target_id = if focus_url { "bm-url-input" } else { "bm-title-input" };
        if let Some(id) = popup.doc.get_element_by_id(target_id) {
            popup.doc.set_focus_to(id);
            if select_all {
                popup.doc.with_text_input(id, |mut driver| {
                    driver.select_all();
                });
            }
        }
        popup.window.request_redraw();
    }

    fn read_popup_input(&self, id: &str) -> Option<String> {
        let popup = self.popup.as_ref()?;
        let input_id = popup.doc.get_element_by_id(id)?;
        popup
            .doc
            .get_node(input_id)
            .and_then(|n| n.element_data())
            .and_then(|e| e.text_input_data())
            .map(|ti| ti.editor.raw_text().to_string())
    }

    fn submit_bookmark_editor(&mut self, event_loop: &dyn ActiveEventLoop) {
        let Some((mode, has_url, return_folder)) = self.popup.as_ref().and_then(|p| match &p.kind {
            PopupKind::BookmarkEditor {
                mode,
                url,
                return_folder,
                ..
            } => Some((mode.clone(), url.is_some(), return_folder.clone())),
            _ => None,
        }) else {
            return;
        };
        let title_val = self.read_popup_input("bm-title-input").unwrap_or_default();
        let url_val = if has_url {
            Some(self.read_popup_input("bm-url-input").unwrap_or_default())
        } else {
            None
        };
        let note_val = if has_url {
            Some(self.read_popup_input("bm-note-input").unwrap_or_default())
        } else {
            None
        };
        let res = match &mode {
            BookmarkEditorMode::EditUrl { spec } => self
                .bookmarks
                .update_spec_with_note(spec, &title_val, url_val.as_deref(), note_val.as_deref())
                .map(|()| tr!("북마크 수정됨")),
            BookmarkEditorMode::EditFolder { spec } => self
                .bookmarks
                .update_spec(spec, &title_val, None)
                .map(|()| tr!("폴더 이름 변경됨")),
            BookmarkEditorMode::AddFolder { parent_spec } => self
                .bookmarks
                .add_folder(parent_spec, &title_val)
                .map(|()| tr!("새 폴더 추가됨")),
        };
        match res {
            Ok(note) => {
                self.set_status_note(note);
                self.close_popup();
                self.reload_bookmark_views();
                if let Some(ret) = return_folder {
                    self.reopen_bookmark_folder(event_loop, ret);
                }
            }
            Err(err) => {
                let focus_url =
                    has_url && matches!(mode, BookmarkEditorMode::EditUrl { .. }) && !title_val.trim().is_empty();
                if let Some(popup) = &mut self.popup
                    && let PopupKind::BookmarkEditor {
                        title,
                        url,
                        note,
                        error,
                        ..
                    } = &mut popup.kind
                {
                    *title = title_val;
                    *url = url_val;
                    *note = note_val;
                    *error = Some(err);
                }
                self.refresh_popup();
                self.focus_bookmark_editor_input(focus_url, false);
            }
        }
    }

    fn bookmark_editor_key(&mut self, code: KeyCode, event_loop: &dyn ActiveEventLoop) -> bool {
        let Some((has_url, focused_url, return_folder)) = self.popup.as_ref().and_then(|p| match &p.kind {
            PopupKind::BookmarkEditor {
                url,
                focused_url,
                return_folder,
                ..
            } => Some((url.is_some(), *focused_url, return_folder.clone())),
            _ => None,
        }) else {
            return false;
        };
        match code {
            KeyCode::Escape => {
                self.close_popup();
                if let Some(ret) = return_folder {
                    self.reopen_bookmark_folder(event_loop, ret);
                }
                true
            }
            KeyCode::Tab if has_url => {
                self.focus_bookmark_editor_input(!focused_url, true);
                true
            }
            KeyCode::Enter | KeyCode::NumpadEnter => {
                let active_id = if focused_url { "bm-url-input" } else { "bm-title-input" };
                if self
                    .popup
                    .as_ref()
                    .is_some_and(|p| Self::is_input_composing(&p.doc, active_id))
                {
                    return false;
                }
                self.submit_bookmark_editor(event_loop);
                true
            }
            _ => false,
        }
    }

    /// Opens the bookmark right-click context menu at main-window physical `pos`.
    /// When `over_folder` is true, layers the menu above the open folder popup without closing it.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn open_bookmark_menu(
        &mut self,
        event_loop: &dyn ActiveEventLoop,
        pos: PhysicalPosition<f64>,
        spec: String,
        url: Option<String>,
        menu_kind: BookmarkMenuKind,
        return_folder: Option<BookmarkFolderReturn>,
        over_folder: bool,
    ) {
        let kind = PopupKind::BookmarkMenu {
            spec,
            url,
            menu_kind,
            return_folder,
        };
        let scale = self.hidpi_scale.max(1.0) as f64;
        let (win_w, win_h) = (self.win_size.width as f64 / scale, self.win_size.height as f64 / scale);
        let (w, h) = (
            crate::chrome_ui::BOOKMARK_MENU_WIDTH as f64,
            crate::chrome_ui::bookmark_menu_height(menu_kind) as f64,
        );
        let x = (pos.x / scale + 2.0).min(win_w - w - 4.0).max(0.0);
        let y = (pos.y / scale + 2.0).min(win_h - h - 4.0).max(0.0);
        if over_folder {
            self.close_context_popup(false);
            self.context_popup = self.build_popup_window(
                event_loop,
                "bookmark-menu".to_string(),
                kind,
                x,
                y,
                crate::chrome_ui::BOOKMARK_MENU_WIDTH,
                true,
            );
        } else {
            self.show_popup(
                event_loop,
                "bookmark-menu".to_string(),
                kind,
                x,
                y,
                crate::chrome_ui::BOOKMARK_MENU_WIDTH,
                true,
            );
        }
    }

    pub(super) fn handle_popup_action(&mut self, action: &str, new_tab: bool, event_loop: &dyn ActiveEventLoop) {
        if let Some(cmd) = action.strip_prefix("bm-ctx:") {
            let over_folder = self.context_popup.is_some();
            let source = if over_folder {
                self.context_popup.as_ref()
            } else {
                self.popup.as_ref()
            };
            let ctx = match source.map(|p| &p.kind) {
                Some(PopupKind::BookmarkMenu {
                    spec,
                    url,
                    return_folder,
                    ..
                }) => Some((spec.clone(), url.clone(), return_folder.clone())),
                _ => None,
            };
            if over_folder {
                self.close_context_popup(false);
            } else {
                self.close_popup();
            }
            let Some((spec, url, return_folder)) = ctx else {
                return;
            };
            match cmd {
                "open-new-tab" => {
                    if over_folder {
                        self.close_popup();
                    }
                    if let Some(u) = url {
                        self.open_new_tab(&u);
                    }
                }
                "edit" => {
                    let mode = if url.is_some() {
                        BookmarkEditorMode::EditUrl { spec }
                    } else {
                        BookmarkEditorMode::EditFolder { spec }
                    };
                    self.open_bookmark_editor(event_loop, mode, return_folder);
                }
                "copy-url" => {
                    if let Some(u) = url {
                        let msg = match arboard::Clipboard::new().and_then(|mut c| c.set_text(u)) {
                            Ok(()) => tr!("URL이 클립보드에 복사됨"),
                            Err(_) => tr!("클립보드 접근 실패"),
                        };
                        self.set_status_note(msg);
                        self.rebuild_chrome();
                    }
                    if over_folder && let Some(parent) = &self.popup {
                        parent.window.focus_window();
                    }
                }
                "add-folder" => {
                    self.open_bookmark_editor(
                        event_loop,
                        BookmarkEditorMode::AddFolder { parent_spec: spec },
                        return_folder,
                    );
                }
                "manager" => {
                    if over_folder {
                        self.close_popup();
                    }
                    self.navigate_current("rust://bookmarks");
                }
                "delete" if self.delete_bookmark(&spec) => {
                    self.reload_bookmark_views();
                    if over_folder {
                        if let Some(PopupKind::Bookmarks { selected, .. }) = self.popup.as_mut().map(|p| &mut p.kind) {
                            *selected = None;
                        }
                        self.refresh_popup();
                        if let Some(parent) = &self.popup {
                            parent.window.focus_window();
                        }
                    } else if let Some(ret) = return_folder {
                        self.reopen_bookmark_folder(event_loop, ret);
                    }
                }
                _ => {
                    if over_folder && let Some(parent) = &self.popup {
                        parent.window.focus_window();
                    }
                }
            }
            return;
        }
        if let Some(cmd) = action.strip_prefix("bm-edit:") {
            match cmd {
                "cancel" => {
                    let return_folder = match self.popup.as_ref().map(|p| &p.kind) {
                        Some(PopupKind::BookmarkEditor { return_folder, .. }) => return_folder.clone(),
                        _ => None,
                    };
                    self.close_popup();
                    if let Some(ret) = return_folder {
                        self.reopen_bookmark_folder(event_loop, ret);
                    }
                }
                "save" => self.submit_bookmark_editor(event_loop),
                _ => {}
            }
            return;
        }
        if action == "popup-add-folder" || action.starts_with("popup-add-folder:") {
            let Some(ret) = self.bookmark_folder_return() else {
                return;
            };
            if ret.root == BookmarkRootKind::Custom {
                return;
            }
            let parent_spec = action
                .strip_prefix("popup-add-folder:")
                .map(str::to_string)
                .unwrap_or_else(|| format_spec(ret.root, &ret.path));
            self.open_bookmark_editor(event_loop, BookmarkEditorMode::AddFolder { parent_spec }, Some(ret));
            return;
        }
        if let Some(spec) = action.strip_prefix("popup-edit:") {
            let spec = spec.to_string();
            let Some(ret) = self.bookmark_folder_return() else {
                return;
            };
            let Some((_, url)) = self.bookmarks.peek_spec(&spec) else {
                return;
            };
            let mode = if url.is_some() {
                BookmarkEditorMode::EditUrl { spec }
            } else {
                BookmarkEditorMode::EditFolder { spec }
            };
            self.open_bookmark_editor(event_loop, mode, Some(ret));
            return;
        }
        if let Some(spec) = action.strip_prefix("popup-del:") {
            if self.delete_bookmark(spec) {
                if let Some(PopupKind::Bookmarks { selected, .. }) = self.popup.as_mut().map(|p| &mut p.kind) {
                    *selected = None;
                }
                self.refresh_popup();
                self.reload_bookmark_views();
            }
            return;
        }
        if let Some(cmd) = action.strip_prefix("tm:") {
            let tab_id = match self.popup.as_ref().map(|p| &p.kind) {
                Some(PopupKind::TabMenu { tab_id, .. }) => Some(*tab_id),
                _ => None,
            };
            self.close_popup();
            let Some(tab_id) = tab_id else {
                return;
            };
            let Some(idx) = self.tabs.iter().position(|t| t.id == tab_id) else {
                if cmd == "reopen" {
                    self.reopen_closed_tab();
                }
                return;
            };
            match cmd {
                "reload" => {
                    self.switch_tab(idx);
                    self.reload_active_tab();
                }
                "duplicate" => self.duplicate_tab(idx),
                "pin" => self.toggle_pin_tab(idx),
                "mute" => self.toggle_tab_mute(idx),
                "group-new" => self.create_tab_group_for(idx),
                "group-remove" => self.move_tab_to_group(idx, None),
                other if other.starts_with("group-move:") => {
                    if let Ok(gid) = other.trim_start_matches("group-move:").parse() {
                        self.move_tab_to_group(idx, Some(gid));
                    }
                }
                "close-others" => self.close_other_tabs(idx, event_loop),
                "close-right" => self.close_tabs_to_right(idx, event_loop),
                "reopen" => self.reopen_closed_tab(),
                "close" => self.close_tab(idx, Some(event_loop)),
                _ => {}
            }
            return;
        }
        if let Some(cmd) = action.strip_prefix("tgm:") {
            let group_id = match self.popup.as_ref().map(|p| &p.kind) {
                Some(PopupKind::TabGroupMenu { group_id, .. }) => Some(*group_id),
                _ => None,
            };
            self.close_popup();
            let Some(gid) = group_id else {
                return;
            };
            if let Some(color_key) = cmd.strip_prefix("color:") {
                if let Some(color) = crate::tabs::TabGroupColor::from_key(color_key)
                    && let Some(g) = self.tab_groups.iter_mut().find(|g| g.id == gid)
                {
                    g.color = color;
                    self.rebuild_chrome();
                }
            } else if cmd.starts_with("add:") {
                self.add_tab_to_group(gid);
            } else if cmd.starts_with("toggle:") {
                self.toggle_tab_group_collapse(gid);
            } else if cmd.starts_with("ungroup:") {
                self.ungroup_tab_group(gid);
            } else if cmd.starts_with("close:") {
                self.close_tab_group(gid, event_loop);
            }
            return;
        }
        if let Some(cmd) = action.strip_prefix("cd:") {
            if cmd == "cancel" {
                self.close_popup();
                return;
            }
            if let Some(item) = cmd.strip_prefix("toggle:") {
                if let Some(PopupKind::ClearData {
                    history,
                    cache,
                    cookies,
                    downloads,
                }) = self.popup.as_mut().map(|p| &mut p.kind)
                {
                    match item {
                        "history" => *history = !*history,
                        "cache" => *cache = !*cache,
                        "cookies" => *cookies = !*cookies,
                        "downloads" => *downloads = !*downloads,
                        _ => {}
                    }
                    self.refresh_popup();
                }
                return;
            }
            if cmd == "confirm" {
                let choices = match self.popup.as_ref().map(|p| &p.kind) {
                    Some(PopupKind::ClearData {
                        history,
                        cache,
                        cookies,
                        downloads,
                    }) => Some((*history, *cache, *cookies, *downloads)),
                    _ => None,
                };
                self.close_popup();
                let Some((del_hist, del_cache, del_cookies, del_dl)) = choices else {
                    return;
                };
                let mut parts: Vec<&str> = Vec::new();
                if del_hist {
                    self.history.clear();
                    parts.push(tr!("방문 기록"));
                }
                if del_cache {
                    self.html_cache.clear();
                    self.page_cache.clear();
                    crate::favicon::clear_cache();
                    parts.push(tr!("캐시"));
                }
                let mut need_js_note = false;
                if del_cookies {
                    self.net_provider.cookies.clear();
                    if let Some(wv) = &self.active_webview {
                        let _ = wv.clear_all_browsing_data();
                    } else if let Some((_, wv)) = self.parked_webviews.front() {
                        let _ = wv.clear_all_browsing_data();
                    } else {
                        need_js_note = true;
                    }
                    parts.push(tr!("쿠키"));
                }
                if del_dl {
                    self.downloads
                        .retain(|d| d.status == crate::chrome_ui::DownloadStatus::InProgress);
                    self.unseen_downloads = 0;
                    parts.push(tr!("다운로드 목록"));
                }
                if !parts.is_empty() {
                    let msg = if need_js_note {
                        tr!(
                            "{items} 삭제됨 (JS 사이트 데이터는 JS 탭에서 삭제 가능)",
                            items = parts.join(" · ")
                        )
                    } else {
                        tr!("{items} 삭제됨", items = parts.join(" · "))
                    };
                    self.set_status_note(&msg);
                }
                if self.tabs[self.active_tab].url.starts_with("rust://history")
                    || self.tabs[self.active_tab].url == "rust://home"
                {
                    self.load_active_tab(false, None);
                } else {
                    self.rebuild_chrome();
                }
            }
            return;
        }
        if let Some(cmd) = action.strip_prefix("pm:") {
            self.close_popup();
            self.handle_chrome_action(cmd, event_loop);
            return;
        }
        if let Some(rest) = action.strip_prefix("dl-open:") {
            if let Ok(id) = rest.parse::<u64>()
                && let Some(path) = self
                    .downloads
                    .iter()
                    .find(|d| d.id == id && d.status == crate::chrome_ui::DownloadStatus::Completed)
                    .and_then(|d| d.path.clone())
            {
                self.unseen_downloads = 0;
                if !super::helpers::open_downloaded_file(&path) {
                    self.set_status_note(tr!("파일을 열 수 없음 (이동되었거나 삭제됨)"));
                } else {
                    self.close_popup();
                }
                self.rebuild_chrome();
            }
            return;
        }
        if let Some(rest) = action.strip_prefix("dl-reveal:") {
            if let Ok(id) = rest.parse::<u64>()
                && let Some(path) = self.downloads.iter().find(|d| d.id == id).and_then(|d| d.path.clone())
            {
                self.unseen_downloads = 0;
                let _ = super::helpers::reveal_in_file_manager(&path);
                self.close_popup();
                self.rebuild_chrome();
            }
            return;
        }
        match action {
            "dl-folder" => {
                self.unseen_downloads = 0;
                let _ = super::helpers::open_downloads_folder();
                self.close_popup();
                self.rebuild_chrome();
                return;
            }
            "dl-clear" => {
                self.downloads
                    .retain(|d| d.status == crate::chrome_ui::DownloadStatus::InProgress);
                self.unseen_downloads = 0;
                self.rebuild_chrome();
                self.refresh_popup();
                return;
            }
            "dl-close" => {
                self.unseen_downloads = 0;
                self.close_popup();
                self.rebuild_chrome();
                return;
            }
            _ => {}
        }
        if let Some(cmd) = action.strip_prefix("set:") {
            match cmd {
                "close" => self.close_popup(),
                "open-palette" => {
                    self.close_popup();
                    self.open_command_palette(event_loop);
                }
                "apply-update" | "sync-chrome" | "bookmark-sync-login" | "open-find" | "new-window" | "translate" => {
                    self.close_popup();
                    self.handle_chrome_action(cmd, event_loop);
                }
                c if c.starts_with("nav:") => {
                    self.close_popup();
                    self.handle_chrome_action(c, event_loop);
                }
                _ => {
                    let is_toggle = matches!(
                        cmd,
                        "toggle-bm-bar"
                            | "toggle-filter"
                            | "toggle-https-only"
                            | "toggle-mcp"
                            | "toggle-ai-translate"
                            | "toggle-popups"
                            | "toggle-js"
                    );
                    self.handle_chrome_action(cmd, event_loop);
                    if let Some(PopupKind::Settings { toggled_action }) = self.popup.as_mut().map(|p| &mut p.kind) {
                        *toggled_action = is_toggle.then(|| cmd.to_string());
                    }
                    if self.has_settings_popup() {
                        self.refresh_popup();
                    }
                }
            }
            return;
        }
        if let Some(rest) = action.strip_prefix("palette-filter:") {
            if let Some(filter) = PaletteFilter::from_id(rest) {
                self.set_palette_filter(filter);
            }
            return;
        }
        if let Some(rest) = action.strip_prefix("palette-exec:") {
            if let Ok(idx) = rest.parse::<usize>() {
                self.execute_palette_index(idx, event_loop);
            }
            return;
        }
        match action {
            "find-prev" => {
                self.step_find_match(false);
                return;
            }
            "find-next" => {
                self.step_find_match(true);
                return;
            }
            "find-close" => {
                self.close_find_bar();
                return;
            }
            _ => {}
        }

        if action == "popup-back" {
            let changed = match self.popup.as_mut().map(|p| &mut p.kind) {
                Some(PopupKind::Bookmarks {
                    path,
                    base_depth,
                    selected,
                    ..
                }) if path.len() > *base_depth => {
                    path.pop();
                    *selected = None;
                    true
                }
                _ => false,
            };
            if changed {
                self.refresh_popup();
            }
        } else if let Some(rest) = action.strip_prefix("popup-enter:") {
            // Waterfall format: `popup-enter:<col>:<abs_idx>` (falls back to `<abs_idx>` for rightmost column).
            let parsed = if let Some((col_s, idx_s)) = rest.split_once(':') {
                col_s.parse::<usize>().ok().zip(idx_s.parse::<usize>().ok())
            } else {
                rest.parse::<usize>().ok().map(|idx| (usize::MAX, idx))
            };
            if let Some((col_idx, idx)) = parsed {
                let win_w_logical = (self.win_size.width as f32 / self.hidpi_scale.max(1.0)).max(340.0);
                let max_cols = ((win_w_logical - 16.0) / crate::chrome_ui::WATERFALL_COL_WIDTH as f32)
                    .floor()
                    .max(1.0) as usize;
                let changed = match self.popup.as_mut().map(|p| &mut p.kind) {
                    Some(PopupKind::Bookmarks {
                        root,
                        path,
                        base_depth,
                        selected,
                        ..
                    }) => {
                        let total_depth = path.len().saturating_sub(*base_depth) + 1;
                        let start_col = total_depth.saturating_sub(max_cols);
                        let target_len = if col_idx == usize::MAX {
                            path.len()
                        } else {
                            (*base_depth + start_col + col_idx).min(path.len())
                        };
                        let parent_valid = self
                            .bookmarks
                            .resolve_folder(*root, &path[..target_len])
                            .is_some_and(|(_, nodes)| matches!(nodes.get(idx), Some(BookmarkNode::Folder(_))));
                        if !parent_valid {
                            false
                        } else if path.get(target_len) == Some(&idx) {
                            // Clicking the already-expanded folder collapses its waterfall branch.
                            path.truncate(target_len);
                            *selected = None;
                            true
                        } else {
                            path.truncate(target_len);
                            path.push(idx);
                            *selected = None;
                            true
                        }
                    }
                    _ => false,
                };
                if changed {
                    self.refresh_popup();
                }
            }
        } else {
            let url = match action.strip_prefix("popup-open:") {
                Some(url) => url.to_string(),
                None if action == "popup-manager" => "rust://bookmarks".to_string(),
                None => return,
            };
            self.close_popup();
            if new_tab {
                self.open_new_tab(&url);
            } else {
                self.navigate_current(&url);
            }
        }
    }

    pub(super) fn dispatch_popup_ui(&mut self, event: UiEvent) {
        let Some(popup) = &mut self.popup else {
            return;
        };
        let handler = PopupEventHandler { bus: self.bus.clone() };
        EventDriver::new(&mut popup.doc, handler).handle_ui_event(event);
    }

    fn redraw_popup(&mut self) {
        let anim_time = self.anim_time();
        let Some(popup) = &mut self.popup else {
            return;
        };
        if !popup.renderer.is_active() {
            return;
        }
        let scale = popup.hidpi_scale as f64;
        let w = popup.win_size.width.max(1);
        let h = popup.win_size.height.max(1);
        popup.doc.poll(None);
        popup.doc.resolve(anim_time);
        let animating = popup.doc.is_animating();
        let doc_inner = &mut *popup.doc;
        popup.renderer.render(|scene| {
            paint_scene(scene, doc_inner, scale, w, h, 0, 0);
        });
        popup.next_anim_frame = animating.then(|| Instant::now() + std::time::Duration::from_millis(16));
    }

    fn bookmark_popup_key(&mut self, code: KeyCode, event_loop: &dyn ActiveEventLoop) -> bool {
        let Some(PopupKind::Bookmarks {
            root,
            path,
            base_depth,
            root_title,
            index_offset,
            selected,
            ..
        }) = self.popup.as_ref().map(|p| &p.kind)
        else {
            return false;
        };
        let root_val = *root;
        let path_val = path.clone();
        let Some((_, nodes, can_go_back, eff_offset)) =
            self.build_popup_view_data(root_val, &path_val, *base_depth, *index_offset, root_title)
        else {
            return false;
        };
        let len = nodes.len();
        let cur_sel = *selected;
        let chosen_node = cur_sel.and_then(|i| nodes.get(i).cloned());
        drop(nodes);

        match code {
            KeyCode::Escape => {
                self.close_popup();
                true
            }
            KeyCode::Backspace | KeyCode::ArrowLeft if can_go_back => {
                if let Some(PopupKind::Bookmarks { path, selected, .. }) = self.popup.as_mut().map(|p| &mut p.kind) {
                    path.pop();
                    *selected = None;
                }
                self.refresh_popup();
                true
            }
            KeyCode::ArrowRight if matches!(chosen_node, Some(BookmarkNode::Folder(_))) => {
                if let Some(idx) = cur_sel
                    && let Some(PopupKind::Bookmarks { path, selected, .. }) = self.popup.as_mut().map(|p| &mut p.kind)
                {
                    path.push(eff_offset + idx);
                    *selected = None;
                }
                self.refresh_popup();
                true
            }
            KeyCode::ArrowDown if len > 0 => {
                let next = cur_sel.map_or(0, |i| (i + 1) % len);
                if let Some(PopupKind::Bookmarks { selected, .. }) = self.popup.as_mut().map(|p| &mut p.kind) {
                    *selected = Some(next);
                }
                self.refresh_popup();
                true
            }
            KeyCode::ArrowUp if len > 0 => {
                let next = cur_sel.map_or(len - 1, |i| (i + len - 1) % len);
                if let Some(PopupKind::Bookmarks { selected, .. }) = self.popup.as_mut().map(|p| &mut p.kind) {
                    *selected = Some(next);
                }
                self.refresh_popup();
                true
            }
            KeyCode::Delete => {
                if let Some(idx) = cur_sel {
                    let mut full = path_val;
                    full.push(eff_offset + idx);
                    let spec = format_spec(root_val, &full);
                    if self.delete_bookmark(&spec) {
                        let next_sel = if len <= 1 { None } else { Some(idx.min(len - 2)) };
                        if let Some(PopupKind::Bookmarks { selected, .. }) = self.popup.as_mut().map(|p| &mut p.kind) {
                            *selected = next_sel;
                        }
                        self.refresh_popup();
                        self.reload_bookmark_views();
                    }
                    return true;
                }
                false
            }
            KeyCode::F2 => {
                if let (Some(idx), Some(node)) = (cur_sel, chosen_node)
                    && let Some(ret) = self.bookmark_folder_return()
                {
                    let mut full = path_val;
                    full.push(eff_offset + idx);
                    let spec = format_spec(root_val, &full);
                    let mode = match node {
                        BookmarkNode::Url(_) => BookmarkEditorMode::EditUrl { spec },
                        BookmarkNode::Folder(_) => BookmarkEditorMode::EditFolder { spec },
                    };
                    self.open_bookmark_editor(event_loop, mode, Some(ret));
                    return true;
                }
                false
            }
            KeyCode::Enter | KeyCode::NumpadEnter => {
                if let (Some(idx), Some(node)) = (cur_sel, chosen_node) {
                    match node {
                        BookmarkNode::Folder(_) => {
                            if let Some(PopupKind::Bookmarks { path, selected, .. }) =
                                self.popup.as_mut().map(|p| &mut p.kind)
                            {
                                path.push(eff_offset + idx);
                                *selected = None;
                            }
                            self.refresh_popup();
                        }
                        BookmarkNode::Url(item) => {
                            let new_tab = primary_modifier(self.keyboard_modifiers.state());
                            self.close_popup();
                            if new_tab {
                                self.open_new_tab(&item.url);
                            } else {
                                self.navigate_current(&item.url);
                            }
                        }
                    }
                    return true;
                }
                false
            }
            _ => false,
        }
    }

    pub(super) fn handle_popup_window_event(&mut self, event_loop: &dyn ActiveEventLoop, event: WindowEvent) {
        let mods = self.mods();
        match event {
            WindowEvent::CloseRequested => {
                if self.has_find_bar() {
                    self.close_find_bar();
                } else {
                    self.close_popup();
                }
            }
            WindowEvent::Focused(false) => {
                self.hide_tooltip();
                // Keep FindBar open while scrolling the page, and keep a folder popup open
                // while its layered right-click menu holds focus.
                if !self.has_find_bar() && self.context_popup.is_none() {
                    self.close_popup();
                }
            }
            WindowEvent::RedrawRequested => {
                self.redraw_popup();
            }
            WindowEvent::SurfaceResized(size) => {
                if let Some(popup) = &mut self.popup {
                    popup.win_size = size;
                    let w = size.width.max(1);
                    let h = size.height.max(1);
                    popup
                        .doc
                        .set_viewport(Viewport::new(w, h, popup.hidpi_scale, self.color_scheme));
                    if popup.renderer.is_active() {
                        popup.renderer.set_size(w, h);
                    }
                    popup.window.request_redraw();
                }
            }
            WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
                if let Some(popup) = &mut self.popup {
                    popup.hidpi_scale = scale_factor as f32;
                    let w = popup.win_size.width.max(1);
                    let h = popup.win_size.height.max(1);
                    popup
                        .doc
                        .set_viewport(Viewport::new(w, h, popup.hidpi_scale, self.color_scheme));
                    popup.window.request_redraw();
                }
            }
            WindowEvent::ModifiersChanged(m) => self.keyboard_modifiers = m,
            WindowEvent::Ime(ime_ev) => {
                self.dispatch_popup_ui(UiEvent::Ime(winit_ime_to_blitz(ime_ev)));
                self.update_palette_from_input();
                self.update_find_from_input();
                if let Some(p) = &self.popup {
                    p.window.request_redraw();
                }
            }
            WindowEvent::KeyboardInput { event, .. } => {
                if event.state.is_pressed()
                    && let PhysicalKey::Code(code) = event.physical_key
                {
                    let ctrl = primary_modifier(self.keyboard_modifiers.state());
                    if ctrl
                        && code == KeyCode::KeyK
                        && matches!(
                            self.popup.as_ref().map(|p| &p.kind),
                            Some(PopupKind::CommandPalette { .. })
                        )
                    {
                        self.close_popup();
                        return;
                    }
                    if ctrl && code == KeyCode::KeyF && self.has_find_bar() {
                        self.select_all_find_input();
                        return;
                    }
                    if ctrl && code == KeyCode::KeyJ && self.has_downloads_popup() {
                        self.close_popup();
                        return;
                    }
                    if self.palette_key(code, event_loop)
                        || self.find_key(code)
                        || self.bookmark_editor_key(code, event_loop)
                        || self.bookmark_popup_key(code, event_loop)
                    {
                        return;
                    }
                    if code == KeyCode::Escape {
                        self.close_popup();
                        return;
                    }
                }
                let is_text_popup = matches!(
                    self.popup.as_ref().map(|p| &p.kind),
                    Some(
                        PopupKind::CommandPalette { .. } | PopupKind::FindBar { .. } | PopupKind::BookmarkEditor { .. }
                    )
                );
                if is_text_popup {
                    let key_data = winit_key_event_to_blitz(&event, self.keyboard_modifiers.state());
                    self.dispatch_popup_ui(if event.state.is_pressed() {
                        UiEvent::KeyDown(key_data)
                    } else {
                        UiEvent::KeyUp(key_data)
                    });
                    self.update_palette_from_input();
                    self.update_find_from_input();
                    if let Some(p) = &self.popup {
                        p.window.request_redraw();
                    }
                }
            }
            WindowEvent::PointerMoved {
                position,
                primary,
                source,
                ..
            } => {
                let Some(popup) = &mut self.popup else {
                    return;
                };
                popup.pointer_pos = position;
                let ev = pointer_event(
                    crate::events::pointer_source_to_blitz(&source),
                    primary,
                    popup.coords(position),
                    Default::default(),
                    popup.buttons,
                    mods,
                    crate::events::pointer_source_to_blitz_details(&source),
                );
                self.dispatch_popup_ui(UiEvent::PointerMove(ev));
                let (tip, pwin) = match &self.popup {
                    Some(p) => {
                        let c = p.coords(position);
                        (
                            super::tooltip::find_title_attr(&p.doc, c.client_x, c.client_y),
                            Some(Arc::clone(&p.window)),
                        )
                    }
                    None => (None, None),
                };
                if let Some(pwin) = pwin {
                    self.update_tooltip_for_window(&*pwin, position, tip);
                    pwin.request_redraw();
                }
            }
            WindowEvent::PointerButton {
                button,
                state,
                primary,
                position,
                ..
            } => {
                self.hide_tooltip();
                let Some(popup) = &mut self.popup else {
                    return;
                };
                popup.pointer_pos = position;
                let btn = mouse_button(&button);
                // Right-click on a row inside a bookmark folder popup opens the context menu.
                if state == ElementState::Released
                    && btn == blitz_traits::events::MouseEventButton::Secondary
                    && matches!(popup.kind, PopupKind::Bookmarks { .. })
                {
                    let c = popup.coords(position);
                    let mut hit: Option<(String, Option<String>)> = None;
                    let mut node_id = popup.doc.element_from_point(c.client_x, c.client_y);
                    while let Some(id) = node_id {
                        let Some(node) = popup.doc.get_node(id) else { break };
                        if let Some(el) = node.element_data()
                            && let Some(spec) = el.attr(blitz_dom::LocalName::from("data-bm-spec"))
                        {
                            let url = el.attr(blitz_dom::LocalName::from("data-bm-url")).map(str::to_string);
                            hit = Some((spec.to_string(), url));
                            break;
                        }
                        node_id = node.parent;
                    }
                    if let (Some((spec, url)), Some(main_win)) = (hit, self.window.as_ref()) {
                        let mo = super::helpers::client_origin_on_screen(&**main_win);
                        let po = super::helpers::client_origin_on_screen(&*popup.window);
                        let main_pos =
                            PhysicalPosition::new(position.x + (po.x - mo.x) as f64, position.y + (po.y - mo.y) as f64);
                        let menu_kind = if url.is_some() {
                            BookmarkMenuKind::Url
                        } else {
                            BookmarkMenuKind::Folder
                        };
                        let ret = self.bookmark_folder_return();
                        self.open_bookmark_menu(event_loop, main_pos, spec, url, menu_kind, ret, true);
                        return;
                    }
                }
                // Track which input in the bookmark editor received focus via click.
                if state == ElementState::Pressed
                    && btn == blitz_traits::events::MouseEventButton::Main
                    && matches!(popup.kind, PopupKind::BookmarkEditor { .. })
                {
                    let c = popup.coords(position);
                    let mut clicked_input: Option<bool> = None;
                    let mut node_id = popup.doc.element_from_point(c.client_x, c.client_y);
                    while let Some(id) = node_id {
                        let Some(node) = popup.doc.get_node(id) else { break };
                        if let Some(el) = node.element_data()
                            && let Some(el_id) = el.attr(blitz_dom::LocalName::from("id"))
                        {
                            if el_id == "bm-url-input" {
                                clicked_input = Some(true);
                                break;
                            } else if el_id == "bm-title-input" {
                                clicked_input = Some(false);
                                break;
                            }
                        }
                        node_id = node.parent;
                    }
                    if let (Some(is_url), PopupKind::BookmarkEditor { focused_url, .. }) =
                        (clicked_input, &mut popup.kind)
                    {
                        *focused_url = is_url;
                    }
                }
                match state {
                    ElementState::Pressed => popup.buttons |= btn.into(),
                    ElementState::Released => popup.buttons &= !MouseEventButtons::from(btn),
                }
                let pev = pointer_event(
                    crate::events::button_source_to_blitz(&button),
                    primary,
                    popup.coords(position),
                    btn,
                    popup.buttons,
                    mods,
                    PointerDetails::default(),
                );
                self.dispatch_popup_ui(match state {
                    ElementState::Pressed => UiEvent::PointerDown(pev),
                    ElementState::Released => UiEvent::PointerUp(pev),
                });
                self.process_app_events(event_loop);
                if let Some(p) = &self.popup {
                    p.window.request_redraw();
                }
            }
            WindowEvent::MouseWheel { delta, .. } => {
                self.hide_tooltip();
                let Some(popup) = &mut self.popup else {
                    return;
                };
                let coords = popup.coords(popup.pointer_pos);
                let buttons = popup.buttons;
                let delta = match wheel_delta(delta) {
                    BlitzWheelDelta::Lines(x, y) => BlitzWheelDelta::Pixels(x * 32.0, y * 32.0),
                    other => other,
                };
                popup.doc.handle_ui_event(UiEvent::Wheel(BlitzWheelEvent {
                    delta,
                    coords,
                    buttons,
                    mods,
                    element: Default::default(),
                }));
                popup.window.request_redraw();
            }
            _ => {}
        }
    }

    pub(super) fn handle_context_popup_event(&mut self, event_loop: &dyn ActiveEventLoop, event: WindowEvent) {
        let mods = self.mods();
        match event {
            WindowEvent::CloseRequested | WindowEvent::Focused(false) => {
                self.close_context_popup(false);
            }
            WindowEvent::RedrawRequested => {
                let anim_time = self.anim_time();
                let Some(popup) = &mut self.context_popup else {
                    return;
                };
                if !popup.renderer.is_active() {
                    return;
                }
                let scale = popup.hidpi_scale as f64;
                let w = popup.win_size.width.max(1);
                let h = popup.win_size.height.max(1);
                popup.doc.poll(None);
                popup.doc.resolve(anim_time);
                let animating = popup.doc.is_animating();
                let doc_inner = &mut *popup.doc;
                popup.renderer.render(|scene| {
                    paint_scene(scene, doc_inner, scale, w, h, 0, 0);
                });
                popup.next_anim_frame = animating.then(|| Instant::now() + std::time::Duration::from_millis(16));
            }
            WindowEvent::KeyboardInput { event, .. } => {
                if event.state.is_pressed() && matches!(event.physical_key, PhysicalKey::Code(KeyCode::Escape)) {
                    self.close_context_popup(true);
                }
            }
            WindowEvent::PointerMoved {
                position,
                primary,
                source,
                ..
            } => {
                let Some(popup) = &mut self.context_popup else {
                    return;
                };
                popup.pointer_pos = position;
                let ev = pointer_event(
                    crate::events::pointer_source_to_blitz(&source),
                    primary,
                    popup.coords(position),
                    Default::default(),
                    popup.buttons,
                    mods,
                    crate::events::pointer_source_to_blitz_details(&source),
                );
                let handler = PopupEventHandler { bus: self.bus.clone() };
                EventDriver::new(&mut popup.doc, handler).handle_ui_event(UiEvent::PointerMove(ev));
                popup.window.request_redraw();
            }
            WindowEvent::PointerButton {
                button,
                state,
                primary,
                position,
                ..
            } => {
                let Some(popup) = &mut self.context_popup else {
                    return;
                };
                popup.pointer_pos = position;
                let btn = mouse_button(&button);
                match state {
                    ElementState::Pressed => popup.buttons |= btn.into(),
                    ElementState::Released => popup.buttons &= !MouseEventButtons::from(btn),
                }
                let pev = pointer_event(
                    crate::events::button_source_to_blitz(&button),
                    primary,
                    popup.coords(position),
                    btn,
                    popup.buttons,
                    mods,
                    PointerDetails::default(),
                );
                let handler = PopupEventHandler { bus: self.bus.clone() };
                EventDriver::new(&mut popup.doc, handler).handle_ui_event(match state {
                    ElementState::Pressed => UiEvent::PointerDown(pev),
                    ElementState::Released => UiEvent::PointerUp(pev),
                });
                self.process_app_events(event_loop);
                if let Some(p) = &self.context_popup {
                    p.window.request_redraw();
                }
            }
            _ => {}
        }
    }
}
