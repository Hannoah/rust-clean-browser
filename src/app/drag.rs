//! Drag feedback for tabs and bookmarks: the tab slides with the pointer, a floating label
//! follows bookmark drags, an insertion line marks the bookmarks-bar slot, and hovering a
//! folder for a moment opens it so the item can be dropped deeper.

use super::popup::PopupKind;
use super::{BookmarkDrag, BrowserApp};
use crate::bookmarks::{BookmarkNode, BookmarkRootKind, parse_folder_spec};
use crate::chrome_ui::{BMBAR_HEIGHT, TITLEBAR_HEIGHT, TOOLBAR_HEIGHT, favicon_html};
use crate::icons::{Icon, svg};
use anyrender::WindowRenderer;
use anyrender_vello_cpu::VelloCpuWindowRenderer;
use blitz_dom::LocalName;
use blitz_html::HtmlDocument;
use blitz_paint::paint_scene;
use std::sync::Arc;
use std::time::{Duration, Instant};
use winit::dpi::{LogicalSize, PhysicalPosition, PhysicalSize};
use winit::event_loop::ActiveEventLoop;
use winit::window::{Window, WindowAttributes, WindowLevel};

/// The floating label of a bookmark drag: a tiny always-on-top, click-through window, so it
/// stays visible over the page (the chrome document only covers the top of the window).
pub(super) struct DragGhost {
    pub(super) window: Arc<dyn Window>,
    renderer: VelloCpuWindowRenderer,
    doc: HtmlDocument,
    size: PhysicalSize<u32>,
    scale: f32,
}

/// Label offset from the pointer hotspot (logical px).
const GHOST_OFFSET: f64 = 14.0;

/// How long the pointer rests on a folder before it opens.
pub(super) const FOLDER_HOVER_OPEN: Duration = Duration::from_millis(550);

/// `bar-2-0`-style spec for a folder path.
fn folder_spec(root: BookmarkRootKind, path: &[usize]) -> String {
    let mut s = match root {
        BookmarkRootKind::Bar => "bar",
        BookmarkRootKind::Other => "other",
        BookmarkRootKind::Custom => "custom",
    }
    .to_string();
    for i in path {
        s.push_str(&format!("-{i}"));
    }
    s
}

impl BrowserApp {
    fn pointer_logical(&self) -> (f32, f32) {
        let scale = self.hidpi_scale.max(1.0) as f64;
        ((self.pointer_pos.x / scale) as f32, (self.pointer_pos.y / scale) as f32)
    }

    /// `(tab index, left x, width)` of every tab in the strip, from layout (ignores transforms).
    pub(super) fn tab_slots(&self) -> Vec<(usize, f32, f32)> {
        let Ok(ids) = self.chrome_doc.query_selector_all(".tabs > .tab") else {
            return Vec::new();
        };
        ids.iter()
            .filter_map(|&id| {
                let node = self.chrome_doc.get_node(id)?;
                let idx = node
                    .element_data()?
                    .attr(LocalName::from("data-action"))?
                    .strip_prefix("tab:")?
                    .parse()
                    .ok()?;
                Some((idx, node.absolute_position(0.0, 0.0).x, node.final_layout().size.width))
            })
            .collect()
    }

    /// Moves the dragged tab and the floating bookmark label to the pointer. Runs after every
    /// drag move and chrome rebuild; touches only inline styles, so no HTML re-parse per move.
    pub(super) fn apply_drag_layers(&mut self) {
        let lx = self.pointer_logical().0;
        let mut changed = false;
        if let Some(d) = self.tab_drag.as_ref().filter(|d| d.active && d.in_strip)
            && let Some(idx) = self.tabs.iter().position(|t| t.id == d.tab_id)
        {
            let slots = self.tab_slots();
            if let Some(&(_, x, w)) = slots.iter().find(|s| s.0 == idx) {
                let min_x = slots.first().map_or(x, |s| s.1);
                let max_x = slots.last().map_or(x, |s| s.1 + s.2 - w).max(min_x);
                let off = (lx - d.grab_dx).clamp(min_x, max_x) - x;
                if let Ok(Some(id)) = self
                    .chrome_doc
                    .query_selector(&format!(".tabs > [data-action=\"tab:{idx}\"]"))
                {
                    self.chrome_doc
                        .set_style_property(id, "transform", &format!("translateX({off:.1}px)"));
                    changed = true;
                }
            }
        }
        if self.drag_ghost_wanted() {
            self.place_drag_ghost();
        } else {
            self.drag_ghost = None;
        }
        if changed {
            let t = self.anim_time();
            self.chrome_doc.resolve(t);
            self.request_redraw();
        }
    }

    /// The label shows for an active bookmark drag, but not while a tab is being slid in the
    /// strip or marked for detaching over the toolbar (the tab itself is the feedback there).
    pub(super) fn drag_ghost_wanted(&self) -> bool {
        self.bm_drag.as_ref().is_some_and(|d| d.active)
            && !self
                .tab_drag
                .as_ref()
                .is_some_and(|t| t.active && (t.in_strip || t.detaching))
    }

    /// Shows the floating label for an active bookmark drag (creating its window once).
    pub(super) fn sync_drag_ghost(&mut self, event_loop: &dyn ActiveEventLoop) {
        if !self.drag_ghost_wanted() {
            self.drag_ghost = None;
            return;
        }
        let Some(d) = self.bm_drag.as_ref() else { return };
        if self.drag_ghost.is_none() && !d.ghost_failed {
            let html = crate::chrome_ui::render_drag_ghost_html(&self.drag_ghost_html(d));
            self.drag_ghost = self.create_drag_ghost(event_loop, &html);
            if self.drag_ghost.is_none()
                && let Some(d) = self.bm_drag.as_mut()
            {
                d.ghost_failed = true;
            }
        }
        self.place_drag_ghost();
    }

    fn create_drag_ghost(&self, event_loop: &dyn ActiveEventLoop, html: &str) -> Option<DragGhost> {
        let scale = self.hidpi_scale.max(1.0);
        // Lay out once at a generous width to measure the label.
        let probe_vp =
            blitz_traits::shell::Viewport::new((420.0 * scale) as u32, (26.0 * scale) as u32, scale, self.color_scheme);
        let mut probe = HtmlDocument::from_html(html, self.doc_config(probe_vp, None));
        probe.resolve(self.anim_time());
        let width = probe
            .query_selector(".drag-ghost")
            .ok()
            .flatten()
            .and_then(|id| probe.get_node(id))
            .map_or(160.0, |n| n.final_layout().size.width)
            .clamp(40.0, 420.0)
            .ceil() as f64;
        let attrs = WindowAttributes::default()
            .with_title("Drag")
            .with_decorations(false)
            .with_resizable(false)
            .with_active(false)
            .with_window_level(WindowLevel::AlwaysOnTop)
            .with_surface_size(LogicalSize::new(width, 26.0))
            .with_position(PhysicalPosition::new(-10000, -10000));
        #[cfg(target_os = "windows")]
        let attrs = {
            use winit::platform::windows::{CornerPreference, WindowAttributesWindows};
            attrs.with_platform_attributes(Box::new(
                WindowAttributesWindows::default()
                    .with_skip_taskbar(true)
                    .with_undecorated_shadow(true)
                    .with_corner_preference(CornerPreference::Round),
            ))
        };
        let window: Arc<dyn Window> = Arc::from(event_loop.create_window(attrs).ok()?);
        let _ = window.set_cursor_hittest(false);
        let size = window.surface_size();
        let scale = window.scale_factor() as f32;
        let (w, h) = (size.width.max(1), size.height.max(1));
        let vp = blitz_traits::shell::Viewport::new(w, h, scale, self.color_scheme);
        let mut doc = HtmlDocument::from_html(html, self.doc_config(vp, None));
        super::helpers::wait_for_images(&mut doc);
        doc.resolve(self.anim_time());
        let mut renderer = VelloCpuWindowRenderer::new();
        renderer.resume(Arc::new(Arc::clone(&window)), w, h, || {});
        renderer.complete_resume();
        renderer.set_size(w, h);
        window.request_redraw();
        Some(DragGhost {
            window,
            renderer,
            doc,
            size,
            scale,
        })
    }

    /// Moves the label window next to the pointer.
    fn place_drag_ghost(&self) {
        let (Some(g), Some(main)) = (&self.drag_ghost, &self.window) else {
            return;
        };
        let origin = super::helpers::client_origin_on_screen(&**main);
        let off = GHOST_OFFSET * self.hidpi_scale.max(1.0) as f64;
        let pos = PhysicalPosition::new(
            origin.x + (self.pointer_pos.x + off) as i32,
            origin.y + (self.pointer_pos.y + off) as i32,
        );
        g.window.set_outer_position(pos.into());
    }

    pub(super) fn redraw_drag_ghost(&mut self) {
        let t = self.anim_time();
        let Some(g) = &mut self.drag_ghost else { return };
        if !g.renderer.is_active() {
            return;
        }
        g.doc.resolve(t);
        let (w, h, scale) = (g.size.width.max(1), g.size.height.max(1), g.scale as f64);
        let doc = &mut *g.doc;
        g.renderer.render(|scene| paint_scene(scene, doc, scale, w, h, 0, 0));
    }

    /// Inner HTML of the floating label for a bookmark drag.
    pub(super) fn drag_ghost_html(&self, d: &BookmarkDrag) -> String {
        let title = crate::cleaner::html_escape(&crate::chrome_ui::truncate_chars(&d.title, 28));
        let (kind, path) = parse_folder_spec(&d.src_spec);
        let node = match (kind, path.as_slice()) {
            (BookmarkRootKind::Bar, &[i]) => self.bookmarks.bar.get(i),
            _ => None,
        };
        let icon = if let Some(BookmarkNode::Folder(_)) = node {
            format!(r#"<span class="fico">{}</span>"#, svg(Icon::Folder, 13))
        } else {
            let url = match (d.src_spec.strip_prefix("url:"), kind, path.as_slice(), node) {
                (Some(u), ..) => u.to_string(),
                (None, BookmarkRootKind::Custom, &[i], _) => {
                    self.bookmarks.custom.get(i).map(|b| b.url.clone()).unwrap_or_default()
                }
                (None, _, _, Some(BookmarkNode::Url(b))) => b.url.clone(),
                _ => String::new(),
            };
            favicon_html(&d.title, &url)
        };
        format!("{icon}<span>{title}</span>")
    }

    /// Bookmarks-bar slot (chip index to insert before) under `pos`, or `None` off the bar or
    /// over the middle of a folder chip (that drops *into* the folder instead).
    fn bm_bar_gap_at(&self, pos: PhysicalPosition<f64>) -> Option<usize> {
        if self.popup_window || !self.prefs.show_bookmarks_bar {
            return None;
        }
        let scale = self.hidpi_scale.max(1.0) as f64;
        let (lx, ly) = ((pos.x / scale) as f32, (pos.y / scale) as f32);
        let top = (TITLEBAR_HEIGHT + TOOLBAR_HEIGHT) as f32;
        if ly < top || ly >= top + BMBAR_HEIGHT as f32 {
            return None;
        }
        let items = self.chrome_doc.query_selector(".bm-items").ok()??;
        let items = self.chrome_doc.get_node(items)?;
        let (ix, iw) = (items.absolute_position(0.0, 0.0).x, items.final_layout().size.width);
        if lx < ix || lx >= ix + iw {
            return None;
        }
        let mut last = None;
        for &cid in items.children.iter() {
            let Some(node) = self.chrome_doc.get_node(cid) else {
                continue;
            };
            let Some(el) = node.element_data() else { continue };
            let Some(k) = el
                .attr(LocalName::from("data-bm-idx"))
                .and_then(|v| v.parse::<usize>().ok())
            else {
                continue;
            };
            let x = node.absolute_position(0.0, 0.0).x;
            let w = node.final_layout().size.width;
            let is_folder = el.attr(LocalName::from("data-bm-dir")).is_some();
            if is_folder {
                if lx < x + w * 0.25 {
                    return Some(k);
                }
                if lx < x + w * 0.75 {
                    return None;
                }
            } else if lx < x + w * 0.5 {
                return Some(k);
            }
            last = Some(k);
        }
        Some(last.map_or(0, |k| k + 1))
    }

    /// Drop target inside the open bookmark popup: `(folder spec, hovered subfolder row)`.
    fn popup_drop_target(&self, pos: PhysicalPosition<f64>) -> Option<(String, Option<String>)> {
        let popup = self.popup.as_ref()?;
        let PopupKind::Bookmarks { root, path, .. } = &popup.kind else {
            return None;
        };
        let main = self.window.as_ref()?;
        let mo = super::helpers::client_origin_on_screen(&**main);
        let po = super::helpers::client_origin_on_screen(&*popup.window);
        let px = pos.x + (mo.x - po.x) as f64;
        let py = pos.y + (mo.y - po.y) as f64;
        let size = popup.window.surface_size();
        if px < 0.0 || py < 0.0 || px >= size.width as f64 || py >= size.height as f64 {
            return None;
        }
        let scale = popup.window.scale_factor().max(1.0);
        let (lx, ly) = ((px / scale) as f32, (py / scale) as f32);
        // A folder row's own spec is the full path, whichever waterfall column it is in.
        let mut row = None;
        let mut column = None;
        let mut node_id = popup.doc.element_from_point(lx, ly);
        while let Some(id) = node_id {
            let Some(node) = popup.doc.get_node(id) else { break };
            if let Some(el) = node.element_data()
                && el
                    .attr(LocalName::from("data-action"))
                    .is_some_and(|a| a.starts_with("popup-enter:"))
                && let Some(spec) = el.attr(LocalName::from("data-bm-spec"))
            {
                row = Some(spec.to_string());
                break;
            }
            if let Some(spec) = node
                .element_data()
                .and_then(|el| el.attr(LocalName::from("data-bm-col")))
            {
                column = Some(spec.to_string());
            }
            node_id = node.parent;
        }
        // Not on a folder row: the drop goes into the column's own folder.
        let spec = row.clone().or(column).unwrap_or_else(|| folder_spec(*root, path));
        Some((spec, row))
    }

    /// `(bar slot, folder spec, popup row)` the dragged bookmark would land in at `pos`.
    fn bm_drop_target_at(&self, pos: PhysicalPosition<f64>) -> (Option<usize>, Option<String>, Option<String>) {
        if let Some((spec, row)) = self.popup_drop_target(pos) {
            return (None, Some(spec), row);
        }
        if let Some(gap) = self.bm_bar_gap_at(pos) {
            return (Some(gap), None, None);
        }
        (None, self.bm_folder_at(pos), None)
    }

    /// True when `pos` is a place a dragged tab would be dropped as a bookmark.
    pub(super) fn bm_drop_possible_at(&self, pos: PhysicalPosition<f64>) -> bool {
        let (gap, folder, _) = self.bm_drop_target_at(pos);
        gap.is_some() || folder.is_some()
    }

    /// Updates bookmark drag state on pointer move; returns `true` when an active drag consumed the move.
    pub(super) fn update_bm_drag(&mut self, pos: PhysicalPosition<f64>) -> bool {
        let Some(drag) = &self.bm_drag else {
            return false;
        };
        let dx = pos.x - drag.start_pos.x;
        let dy = pos.y - drag.start_pos.y;
        let threshold = 6.0 * (self.hidpi_scale as f64);
        if !drag.active && (dx * dx + dy * dy) < threshold * threshold {
            return false;
        }
        let was_active = drag.active;
        let (gap, folder, row) = self.bm_drop_target_at(pos);
        let drag = self.bm_drag.as_mut().unwrap();
        drag.active = true;
        let folder_changed = drag.hover_folder != folder || drag.popup_row != row;
        let changed = folder_changed || drag.gap != gap;
        if folder_changed {
            drag.hover_since = (folder.is_some() || row.is_some()).then(Instant::now);
        }
        let has_target = gap.is_some() || folder.is_some();
        drag.hover_folder = folder;
        drag.gap = gap;
        drag.popup_row = row;

        if let Some(win) = &self.window {
            if !was_active {
                super::helpers::capture_mouse(&**win);
            }
            let icon = if has_target {
                winit::cursor::CursorIcon::Grabbing
            } else {
                winit::cursor::CursorIcon::NoDrop
            };
            win.set_cursor(winit::cursor::Cursor::Icon(icon));
        }
        if folder_changed && self.tabs[self.active_tab].url.starts_with("rust://bookmarks") {
            let scroll = self.current_scroll_y();
            self.load_active_tab(false, Some(scroll));
        }
        if changed || !was_active {
            self.rebuild_chrome();
        }
        self.apply_drag_layers();
        true
    }

    pub(super) fn finish_bm_drag(&mut self, drag: BookmarkDrag, pos: PhysicalPosition<f64>) {
        super::helpers::release_mouse_capture();
        if let Some(win) = &self.window {
            win.set_cursor(winit::cursor::Cursor::Icon(winit::cursor::CursorIcon::Default));
        }
        let (gap, folder, _) = self.bm_drop_target_at(pos);
        if let Some(gap) = gap {
            if let Err(err) = self.bookmarks.move_to_bar_slot(&drag.src_spec, &drag.title, gap) {
                self.set_status_note(&err);
            }
        } else if let Some(folder_spec) = folder
            && let Err(err) = self.bookmarks.move_to_folder(&drag.src_spec, &drag.title, &folder_spec)
        {
            self.set_status_note(&err);
        }
        if matches!(self.popup.as_ref().map(|p| &p.kind), Some(PopupKind::Bookmarks { .. })) {
            self.close_popup();
        }
        let active_url = self.tabs[self.active_tab].url.clone();
        if active_url.starts_with("rust://bookmarks") || active_url == "rust://home" {
            let scroll = self.current_scroll_y();
            self.load_active_tab(false, Some(scroll));
        }
        self.rebuild_chrome();
    }

    /// When a drag-hovered folder is due to open.
    pub(super) fn drag_hover_deadline(&self) -> Option<Instant> {
        self.bm_drag
            .as_ref()
            .filter(|d| d.active)
            .and_then(|d| d.hover_since)
            .map(|t| t + FOLDER_HOVER_OPEN)
    }

    /// Opens the folder the pointer has rested on during a bookmark drag: a bar folder's
    /// dropdown, or a subfolder inside the already open dropdown.
    pub(super) fn drag_hover_open(&mut self, event_loop: &dyn ActiveEventLoop) {
        let lx = self.pointer_logical().0;
        let Some(d) = self.bm_drag.as_mut() else { return };
        d.hover_since = None;
        if let Some(row) = d.popup_row.take() {
            d.hover_folder = None;
            if let Some(PopupKind::Bookmarks { path, selected, .. }) = self.popup.as_mut().map(|p| &mut p.kind) {
                let target = parse_folder_spec(&row).1;
                // The hovered row stays under the pointer: don't rebuild when nothing changes.
                if *path == target {
                    return;
                }
                *path = target;
                *selected = None;
            }
            self.refresh_popup();
            return;
        }
        let Some(spec) = d.hover_folder.clone() else { return };
        let action = match parse_folder_spec(&spec) {
            (BookmarkRootKind::Bar, p) if p.len() == 1 => format!("bm-popup:bar:{}", p[0]),
            (BookmarkRootKind::Other, p) if p.is_empty() => "bm-popup:other".to_string(),
            _ => return,
        };
        if self.popup.as_ref().is_some_and(|p| p.key == action) {
            return;
        }
        self.last_chrome_click_x_logical = lx;
        self.handle_chrome_action(&action, event_loop);
    }
}

const ADOPT_PREFIX: &str = "adopt-tab\t";

/// Wire format for handing a tab to another window:
/// `adopt-tab\t<js 0|1>\t<reader 0|1>\t<zoom>\t<screen x>\t<url>`.
fn adopt_msg(tab: &crate::tabs::Tab, screen_x: i32) -> String {
    format!(
        "{ADOPT_PREFIX}{}\t{}\t{:.1}\t{screen_x}\t{}",
        u8::from(tab.js_mode),
        u8::from(tab.reader_mode),
        tab.zoom,
        tab.url
    )
}

pub(super) fn parse_adopt_msg(msg: &str) -> Option<super::AppEvent> {
    let mut parts = msg.strip_prefix(ADOPT_PREFIX)?.splitn(5, '\t');
    let js_mode = parts.next()? == "1";
    let reader_mode = parts.next()? == "1";
    let zoom = parts
        .next()?
        .parse::<f32>()
        .ok()
        .filter(|z| z.is_finite())?
        .clamp(0.3, 3.0);
    let screen_x = parts.next()?.parse().ok()?;
    let url = parts.next().filter(|u| !u.is_empty())?.to_string();
    Some(super::AppEvent::AdoptTab {
        url,
        js_mode,
        reader_mode,
        zoom,
        screen_x,
    })
}

impl BrowserApp {
    /// The tab was dragged well clear of the window: it becomes its own window right away,
    /// opened under the pointer, and that window keeps following until the button is released.
    pub(super) fn tear_off_live(&mut self, tab_id: u64, grab_dx: f32) {
        self.tab_drag = None;
        self.bm_drag = None;
        self.buttons = blitz_traits::events::MouseEventButtons::None;
        super::helpers::release_mouse_capture();
        if let Some(win) = &self.window {
            win.set_cursor(winit::cursor::Cursor::Icon(winit::cursor::CursorIcon::Default));
        }
        let scale = self.hidpi_scale.max(1.0);
        // Titlebar left padding (8) + where the tab was grabbed; vertical middle of the strip.
        let grab = (
            ((8.0 + grab_dx.max(0.0)) * scale).round() as i32,
            ((TITLEBAR_HEIGHT as f32 / 2.0) * scale).round() as i32,
        );
        self.detach_tab_to_new_window(tab_id, self.pointer_pos, Some(grab));
    }

    /// Lets the OS move the window with the pointer (button still held), and reports when the
    /// button comes up so the window can be dropped onto another window's tab strip.
    pub(super) fn begin_window_follow(&mut self) {
        let Some(win) = &self.window else { return };
        let _ = win.drag_window();
        let bus = self.bus.clone();
        std::thread::spawn(move || {
            while super::helpers::is_primary_mouse_button_down() {
                std::thread::sleep(Duration::from_millis(25));
            }
            bus.send(super::AppEvent::WindowFollowEnded);
        });
    }

    /// Dropped after following the pointer: over another window's tab strip, a one-tab window
    /// merges into it and closes.
    pub(super) fn on_window_follow_ended(&mut self, event_loop: &dyn ActiveEventLoop) {
        if self.tabs.len() != 1 || self.popup_window || self.incognito {
            return;
        }
        let Some(win) = &self.window else { return };
        let Some((pid, screen_x)) = super::helpers::tab_strip_window_at_cursor(&**win) else {
            return;
        };
        if crate::single::send_to_window(pid, &adopt_msg(&self.tabs[0], screen_x)) {
            self.exit_app(event_loop);
        }
    }

    /// Inserts a tab handed over by another window where it was dropped on the strip.
    pub(super) fn adopt_tab(&mut self, url: &str, js_mode: bool, reader_mode: bool, zoom: f32, screen_x: i32) {
        if self.incognito {
            return;
        }
        let Some(win) = self.window.clone() else { return };
        let origin_x = super::helpers::client_origin_on_screen(&*win).x;
        let lx = (screen_x - origin_x) as f32 / self.hidpi_scale.max(1.0);
        let slots = self.tab_slots();
        let at = slots
            .iter()
            .rfind(|(_, x, w)| x + w / 2.0 < lx)
            .map_or(0, |(idx, _, _)| idx + 1);
        self.focus_region = super::UiRegion::Content;
        self.chrome_doc.clear_focus();
        self.unload_active();
        let mut tab = crate::tabs::Tab::new(self.next_tab_id, url.to_string());
        self.next_tab_id += 1;
        if !url.starts_with("rust://") {
            tab.js_mode = js_mode;
            tab.reader_mode = reader_mode && !js_mode;
        }
        tab.zoom = zoom;
        let at = at.min(self.tabs.len());
        self.tabs.insert(at, tab);
        self.active_tab = at;
        self.load_active_tab(false, None);
        self.rebuild_sidebar(true);
        win.set_minimized(false);
        super::helpers::focus_main_window(&*win, true);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adopt_message_round_trips() {
        let mut tab = crate::tabs::Tab::new(1, "https://a.test/x?q=1\tz".into());
        tab.reader_mode = true;
        tab.zoom = 1.5;
        let msg = adopt_msg(&tab, -120);
        let Some(super::super::AppEvent::AdoptTab {
            url,
            js_mode,
            reader_mode,
            zoom,
            screen_x,
        }) = parse_adopt_msg(&msg)
        else {
            panic!("not parsed");
        };
        assert_eq!(
            (url.as_str(), js_mode, reader_mode, zoom, screen_x),
            ("https://a.test/x?q=1\tz", false, true, 1.5, -120)
        );
        assert!(parse_adopt_msg("https://evil.test").is_none());
        assert!(parse_adopt_msg("adopt-tab\t0\t0\t1.0\t5\t").is_none());
        assert!(parse_adopt_msg("adopt-tab\t0\t0\tNaN\t5\thttps://a.test/").is_none());
    }
}
