//! Page loading, tab lifecycle, history and the JS-mode WebView.

use super::helpers::{RESIZE_EDGE, normalize_url_input_with, persist_session_cookies, requires_js_engine};
use super::{AppEvent, BrowserApp, ClosedTab};
use crate::chrome_ui::{
    parse_query_param, render_bookmarks_page, render_error_page, render_history_page, render_home_page,
    render_reading_list_page, render_welcome_page,
};
use crate::cleaner::{ReaderFont, ReaderTheme, ReaderWidth, process_fetched_document};
use crate::memory::trim_process_working_set;
use crate::tabs::{HistoryEntry, Tab, short_title_for_url};
use blitz_traits::net::{AbortController, Request};
use blitz_traits::shell::ColorScheme;
use std::sync::Arc;
use url::Url;
use winit::event_loop::ActiveEventLoop;
use winit::window::Window;
use wry::{NewWindowResponse, PageLoadEvent, Rect as WryRect, WebContext, WebView, WebViewBuilder};

/// Recently left Clean-mode tabs whose DOM stays in memory (switching back is instant and keeps
/// scroll, expanded sections and typed input). Older ones are unloaded as before.
/// ponytail: fixed count, not a memory budget; make it size-based if heavy pages bloat RAM.
const KEPT_CLEAN_DOCS: usize = 3;

#[cfg(any(target_os = "macos", test))]
fn parse_safari_version(plist: &str) -> Option<&str> {
    let (_, after_key) = plist.split_once("<key>CFBundleShortVersionString</key>")?;
    let (_, after_open) = after_key.split_once("<string>")?;
    let (ver, _) = after_open.split_once("</string>")?;
    let ver = ver.trim();
    (!ver.is_empty() && ver.bytes().all(|b| b.is_ascii_digit() || b == b'.')).then_some(ver)
}

#[cfg(target_os = "macos")]
fn macos_safari_user_agent() -> &'static str {
    static UA: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    UA.get_or_init(|| {
        let ver = [
            "/System/Volumes/Preboot/Cryptexes/App/System/Applications/Safari.app/Contents/Info.plist",
            "/Applications/Safari.app/Contents/Info.plist",
        ]
        .into_iter()
        .find_map(|p| std::fs::read_to_string(p).ok())
        .and_then(|s| parse_safari_version(&s).map(str::to_string))
        .unwrap_or_else(|| "18.4".to_string());
        format!(
            "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/{ver} Safari/605.1.15"
        )
    })
}

/// Reports (via IPC `media:1` / `media:0`) whether the page holds a live camera/mic/screen track
/// or is playing audible media, so a video call or music keeps running when its tab is left.
/// Polled every 3 s as well: `track.stop()` fires no event.
const MEDIA_SCRIPT: &str = r#"(function () {
  if (window.__rbMedia) return;
  window.__rbMedia = true;
  var tracks = [], last = -1, forcedMute = false;
  function applyMute(el) {
    if (forcedMute) {
      if (!el.muted) { el.dataset.rbForcedMute = '1'; el.muted = true; }
    } else if (el.dataset.rbForcedMute === '1') {
      delete el.dataset.rbForcedMute;
      el.muted = false;
    }
  }
  window.__rbSetMuted = function (on) {
    forcedMute = !!on;
    document.querySelectorAll('video, audio').forEach(applyMute);
    report();
  };
  function audible() {
    var els = document.querySelectorAll('video, audio');
    for (var i = 0; i < els.length; i++) {
      var e = els[i];
      if (!e.paused && !e.ended && e.volume > 0 && e.readyState > 2 && (!e.muted || e.dataset.rbForcedMute === '1')) return true;
    }
    return false;
  }
  function report() {
    if (forcedMute) document.querySelectorAll('video, audio').forEach(applyMute);
    tracks = tracks.filter(function (t) { return t.readyState === 'live'; });
    var on = tracks.length > 0 || audible() ? 1 : 0;
    if (on !== last) {
      last = on;
      try { window.ipc.postMessage('media:' + on); } catch (e) {}
    }
  }
  function wrap(obj, name) {
    var orig = obj && obj[name];
    if (typeof orig !== 'function') return;
    obj[name] = function () {
      return orig.apply(this, arguments).then(function (stream) {
        try {
          stream.getTracks().forEach(function (t) {
            tracks.push(t);
            t.addEventListener('ended', report);
          });
        } catch (e) {}
        report();
        return stream;
      });
    };
  }
  if (navigator.mediaDevices) {
    wrap(navigator.mediaDevices, 'getUserMedia');
    wrap(navigator.mediaDevices, 'getDisplayMedia');
  }
  ['play', 'playing', 'pause', 'ended', 'volumechange', 'emptied'].forEach(function (ev) {
    document.addEventListener(ev, function (evObj) {
      if (forcedMute && evObj && evObj.target && (evObj.target.tagName === 'VIDEO' || evObj.target.tagName === 'AUDIO')) {
        applyMute(evObj.target);
      }
      report();
    }, true);
  });
  setInterval(report, 3000);
})();"#;

/// Maps a WebView IPC message to an app event (anything else a page posts is ignored).
fn ipc_event(tab_id: u64, body: &str) -> Option<AppEvent> {
    match body.split_once(':') {
        Some(("zoomwheel", dy)) => dy
            .parse::<f32>()
            .ok()
            .filter(|d| d.is_finite())
            .map(|d| AppEvent::ZoomWheelPx(d.clamp(-400.0, 400.0))),
        Some(("zoomkey", "in")) => Some(AppEvent::ZoomBy(1.0)),
        Some(("zoomkey", "out")) => Some(AppEvent::ZoomBy(-1.0)),
        Some(("zoomkey", "reset")) => Some(AppEvent::ZoomReset),
        Some(("reload", "hard")) => Some(AppEvent::Reload { hard: true }),
        Some(("reload", "normal")) => Some(AppEvent::Reload { hard: false }),
        Some(("chatdrop", json)) => {
            let v: serde_json::Value = serde_json::from_str(json).ok()?;
            Some(AppEvent::ChatDroppedFile {
                tab_id,
                name: v.get("n")?.as_str()?.to_string(),
                b64: v.get("d")?.as_str()?.to_string(),
            })
        }
        Some(("media", v @ ("0" | "1"))) => Some(AppEvent::WebViewMedia {
            tab_id,
            active: v == "1",
        }),
        Some(("favicon", json)) => {
            let v: serde_json::Value = serde_json::from_str(json).ok()?;
            Some(AppEvent::WebViewFavicon {
                page_url: v.get("u")?.as_str()?.to_string(),
                data_url: v.get("d")?.as_str()?.to_string(),
            })
        }
        Some(("webicons", json)) => {
            let v: serde_json::Value = serde_json::from_str(json).ok()?;
            let links = serde_json::from_value(v.get("l")?.clone()).ok()?;
            Some(AppEvent::WebViewIcons {
                page_url: v.get("u")?.as_str()?.to_string(),
                links,
            })
        }
        Some(("webtr_more", json)) => Some(AppEvent::WebTranslateMore {
            tab_id,
            json: json.to_string(),
        }),
        _ => None,
    }
}

/// A file dropped on a JS-mode page that the page itself does not take (no drop zone called
/// `preventDefault`) goes to the AI chat instead of WebView2 navigating away to the file.
/// Gmail-style upload areas keep working: they handle the drop first.
/// ponytail: any page script can post `chatdrop:` too; the result is only a visible chip in the
/// composer (like page text it is untrusted, and never names trusted sites for the agent).
const CHAT_DROP_SCRIPT: &str = r#"(function () {
  if (location.hostname === 'rcbpdf.localhost' || location.protocol === 'rcbpdf:') return;
  var post = function (m) { try { window.ipc.postMessage(m); } catch (e) {} };
  var hasFiles = function (e) {
    var t = e.dataTransfer && e.dataTransfer.types;
    return !!t && Array.prototype.indexOf.call(t, 'Files') >= 0;
  };
  addEventListener('dragover', function (e) {
    if (e.defaultPrevented || !hasFiles(e)) return;
    e.preventDefault();
    e.dataTransfer.dropEffect = 'copy';
  });
  addEventListener('drop', function (e) {
    if (e.defaultPrevented || !hasFiles(e)) return;
    e.preventDefault();
    Array.prototype.slice.call(e.dataTransfer.files, 0, 8).forEach(function (f) {
      if (f.size > 20 * 1024 * 1024) { post('chatdrop:' + JSON.stringify({ n: f.name, d: '' })); return; }
      var r = new FileReader();
      r.onload = function () {
        var s = String(r.result);
        post('chatdrop:' + JSON.stringify({ n: f.name, d: s.slice(s.indexOf(',') + 1) }));
      };
      r.readAsDataURL(f);
    });
  });
})();"#;

/// `window.open` returns `null` when we open the popup ourselves (as a tab or our own window), and
/// many sites then show "popups are blocked, please allow them". Hand those sites a stand-in window.
/// ponytail: the stand-in can't be scripted (postMessage / document go nowhere); sites that need
/// that are what the per-site "allow popups" setting is for.
const POPUP_SCRIPT: &str = r#"(function () {
  if (window.__rbPopup) return;
  window.__rbPopup = true;
  var open = window.open;
  window.open = function (url) {
    var w = open.apply(window, arguments);
    if (w || url === undefined || url === '' || url === 'about:blank') return w;
    var stub = { closed: false, opener: window, name: arguments[1] || '',
      location: { href: String(url) }, document: null, frames: [], length: 0,
      close: function () { stub.closed = true; }, focus: function () {}, blur: function () {},
      postMessage: function () {}, addEventListener: function () {}, removeEventListener: function () {} };
    stub.window = stub.self = stub;
    return stub;
  };
})();"#;

/// Ctrl/Cmd + wheel (also trackpad pinch) and Ctrl +/-/0 inside a JS-mode page. WebView2's own zoom hotkeys
/// are off, so these are forwarded to the app, which owns the per-tab zoom (address-bar label, restore on tab
/// switch). Listeners run in the bubble phase and yield whenever the page already called `preventDefault()`
/// (so canvas/map/editor apps keep their own Ctrl+wheel / zoom shortcuts). The PDF annotator (pdf.js) has
/// its own zoom and is left alone.
const ZOOM_SCRIPT: &str = r#"(function () {
  if (location.hostname === 'rcbpdf.localhost' || location.protocol === 'rcbpdf:') return;
  // `window.ipc` is installed by wry after the page's init scripts ran, so look it up per message.
  var post = function (m) { try { window.ipc.postMessage(m); } catch (e) {} };
  var wheelOpts = { passive: false, capture: false };
  function onWheel(e) {
    if (e.defaultPrevented || !(e.ctrlKey || e.metaKey)) return;
    e.preventDefault();
    post('zoomwheel:' + (e.deltaMode === 1 ? e.deltaY * 33 : e.deltaY));
  }
  function onKeydown(e) {
    if (e.defaultPrevented) return;
    if (e.key === 'F5') {
      e.preventDefault();
      post((e.ctrlKey || e.metaKey || e.shiftKey) ? 'reload:hard' : 'reload:normal');
      return;
    }
    if (!(e.ctrlKey || e.metaKey) || e.altKey) return;
    if (e.key === 'r' || e.key === 'R') {
      e.preventDefault();
      post(e.shiftKey ? 'reload:hard' : 'reload:normal');
      return;
    }
    var k = e.key === '=' || e.key === '+' ? 'in' : e.key === '-' || e.key === '_' ? 'out' : e.key === '0' ? 'reset' : '';
    if (!k) return;
    e.preventDefault();
    post('zoomkey:' + k);
  }
  function attach() {
    removeEventListener('wheel', onWheel, wheelOpts);
    removeEventListener('keydown', onKeydown, false);
    addEventListener('wheel', onWheel, wheelOpts);
    addEventListener('keydown', onKeydown, false);
  }
  attach();
  // Re-append behind any `window` bubble listeners the page registers during load.
  addEventListener('DOMContentLoaded', attach, { once: true });
  addEventListener('load', attach, { once: true });
})();"#;

impl BrowserApp {
    pub(super) fn webview_bounds(&self) -> WryRect {
        let scale = self.hidpi_scale as f64;
        if self.page_fullscreen {
            return WryRect {
                position: dpi::LogicalPosition::new(0, 0).into(),
                size: dpi::PhysicalSize::new(self.win_size.width.max(1), self.win_size.height.max(1)).into(),
            };
        }
        let logical_w = (((self.win_size.width as f64) / scale) - self.sidebar_logical_width() as f64)
            .round()
            .max(1.0) as u32;
        let logical_h = ((self.win_size.height as f64) / scale).round().max(1.0) as u32;
        let chrome_h = self.chrome_height();
        // Leave a thin frame around the child WebView so window edges stay resizable.
        let inset = if self.maximized || !cfg!(target_os = "windows") {
            0
        } else {
            RESIZE_EDGE
        };
        let sash = if self.sidebar_open { 4 } else { 0 };
        let content_h = logical_h.saturating_sub(chrome_h + inset).max(1);
        WryRect {
            position: dpi::LogicalPosition::new(inset as i32, chrome_h as i32).into(),
            size: dpi::LogicalSize::new(logical_w.saturating_sub(inset + sash.max(inset)).max(1), content_h).into(),
        }
    }

    /// Enters/leaves page fullscreen: borderless fullscreen window, WebView over all of it.
    pub(super) fn set_page_fullscreen(&mut self, on: bool) {
        if self.page_fullscreen == on {
            return;
        }
        self.page_fullscreen = on;
        if let Some(win) = &self.window {
            win.set_fullscreen((on || self.user_fullscreen).then_some(winit::monitor::Fullscreen::Borderless(None)));
        }
        self.sync_viewports();
    }

    /// Toggles user-initiated browser fullscreen (`Cmd+Ctrl+F` macOS / `F11` Windows/Linux).
    pub(super) fn toggle_user_fullscreen(&mut self) {
        self.user_fullscreen = !self.user_fullscreen;
        if let Some(win) = &self.window {
            win.set_fullscreen(
                (self.user_fullscreen || self.page_fullscreen).then_some(winit::monitor::Fullscreen::Borderless(None)),
            );
        }
        self.sync_viewports();
        self.rebuild_chrome();
    }

    pub(super) fn apply_mute_to_tab(&self, tab_id: u64, muted: bool) {
        let js = if muted {
            "window.__rbSetMuted && window.__rbSetMuted(true)"
        } else {
            "window.__rbSetMuted && window.__rbSetMuted(false)"
        };
        if self.tabs.get(self.active_tab).is_some_and(|t| t.id == tab_id)
            && let Some(wv) = &self.active_webview
        {
            let _ = wv.evaluate_script(js);
        } else if let Some((_, wv)) = self.parked_webviews.iter().find(|(id, _)| *id == tab_id) {
            let _ = wv.evaluate_script(js);
        }
    }

    pub(super) fn toggle_tab_mute(&mut self, idx: usize) {
        let Some(tab) = self.tabs.get_mut(idx) else {
            return;
        };
        tab.muted = !tab.muted;
        let (tab_id, muted) = (tab.id, tab.muted);
        self.apply_mute_to_tab(tab_id, muted);
        self.set_status_note(if muted {
            tr!("탭 음소거됨")
        } else {
            tr!("탭 음소거 해제됨")
        });
        self.rebuild_chrome();
    }

    pub(super) fn create_tab_group_for(&mut self, tab_idx: usize) {
        let Some(tab) = self.tabs.get(tab_idx) else {
            return;
        };
        if tab.pinned {
            self.tabs[tab_idx].pinned = false;
        }
        let color = crate::tabs::TabGroupColor::ALL[self.tab_groups.len() % crate::tabs::TabGroupColor::ALL.len()];
        let gid = self.next_group_id;
        self.next_group_id += 1;
        let name = format!("{} {}", tr!("그룹"), gid);
        self.tab_groups.push(crate::tabs::TabGroup {
            id: gid,
            name,
            color,
            collapsed: false,
        });
        let active_id = self.tabs[self.active_tab].id;
        self.tabs[tab_idx].group_id = Some(gid);
        crate::tabs::ensure_groups_contiguous(&mut self.tabs, &self.tab_groups);
        if let Some(pos) = self.tabs.iter().position(|t| t.id == active_id) {
            self.active_tab = pos;
        }
        self.rebuild_chrome();
    }

    pub(super) fn move_tab_to_group(&mut self, tab_idx: usize, group_id: Option<u64>) {
        if tab_idx >= self.tabs.len() {
            return;
        }
        let active_id = self.tabs[self.active_tab].id;
        if group_id.is_some() {
            self.tabs[tab_idx].pinned = false;
        }
        self.tabs[tab_idx].group_id = group_id;
        if let Some(gid) = group_id
            && let Some(g) = self.tab_groups.iter_mut().find(|g| g.id == gid)
        {
            g.collapsed = false;
        }
        crate::tabs::prune_empty_groups(&mut self.tab_groups, &self.tabs);
        crate::tabs::ensure_groups_contiguous(&mut self.tabs, &self.tab_groups);
        if let Some(pos) = self.tabs.iter().position(|t| t.id == active_id) {
            self.active_tab = pos;
        }
        self.rebuild_chrome();
    }

    pub(super) fn toggle_tab_group_collapse(&mut self, group_id: u64) {
        let active_in_group = self
            .tabs
            .get(self.active_tab)
            .is_some_and(|t| t.group_id == Some(group_id));
        if let Some(g) = self.tab_groups.iter_mut().find(|g| g.id == group_id) {
            g.collapsed = !g.collapsed;
            // Collapsing the group that holds the active tab switches to a visible tab if one exists.
            if g.collapsed
                && active_in_group
                && let Some(fallback) = self.tabs.iter().position(|t| t.group_id != Some(group_id))
            {
                self.switch_tab(fallback);
                return;
            }
        }
        self.rebuild_chrome();
    }

    pub(super) fn ungroup_tab_group(&mut self, group_id: u64) {
        for t in &mut self.tabs {
            if t.group_id == Some(group_id) {
                t.group_id = None;
            }
        }
        self.tab_groups.retain(|g| g.id != group_id);
        self.rebuild_chrome();
    }

    pub(super) fn close_tab_group(&mut self, group_id: u64, event_loop: &dyn ActiveEventLoop) {
        for i in (0..self.tabs.len()).rev() {
            if self.tabs[i].group_id == Some(group_id) {
                self.close_tab(i, Some(event_loop));
            }
        }
        crate::tabs::prune_empty_groups(&mut self.tab_groups, &self.tabs);
        self.rebuild_chrome();
    }

    pub(super) fn add_tab_to_group(&mut self, group_id: u64) {
        self.open_new_tab("rust://home");
        let idx = self.active_tab;
        self.move_tab_to_group(idx, Some(group_id));
    }

    /// The active WebView is going away (parked/destroyed): drop page fullscreen with it, and
    /// tell the page so it isn't still "fullscreen" when its tab comes back.
    fn leave_page_fullscreen(&mut self) {
        if self.page_fullscreen {
            if let Some(wv) = &self.active_webview {
                let _ = wv.evaluate_script("if(document.fullscreenElement)document.exitFullscreen()");
            }
            self.set_page_fullscreen(false);
        }
    }

    pub(super) fn destroy_active_webview(&mut self) {
        self.leave_page_fullscreen();
        if let Some(wv) = self.active_webview.take() {
            if let Some(tab) = self.tabs.get_mut(self.active_tab) {
                tab.media_active = false;
            }
            self.discard_webview(wv);
            self.repaint_uncovered_content();
        }
    }

    /// A WebView child window clips our surface: while one is shown we never repaint the content
    /// area underneath, so it keeps whatever Blitz last drew there (usually the home page). That
    /// stale frame flashed whenever a WebView went away or a new one hadn't drawn yet. Paint the
    /// uncovered area right now instead of waiting for the next redraw.
    fn repaint_uncovered_content(&mut self) {
        self.redraw();
    }

    /// Paints a static page skeleton where a WebView is about to appear, so until the page draws
    /// its first frame the user sees "loading", not a stale page.
    fn paint_under_webview(&mut self) {
        self.prepaint_skeleton = true;
        self.redraw();
        self.prepaint_skeleton = false;
    }

    fn discard_webview(&mut self, wv: WebView) {
        if !self.incognito {
            persist_session_cookies(&wv);
        }
        drop(wv);
        // The WebView may have held keyboard focus; don't leave the window without it.
        if let Some(win) = &self.window {
            super::helpers::focus_main_window(&**win, false);
        }
        trim_process_working_set();
    }

    /// Leaving a JS-mode tab: hide and suspend its WebView instead of destroying it, so switching
    /// back is instant (no reload, session preserved). Parked WebViews are freed when closed,
    /// switched back to Clean mode / `rust://`, or on exit.
    fn park_active_webview(&mut self) {
        self.leave_page_fullscreen();
        let Some(wv) = self.active_webview.take() else {
            return;
        };
        let tab_id = self.tabs[self.active_tab].id;
        // Session cookies survive while the WebView stays parked; persist only on close/exit.
        let _ = wv.set_visible(false);
        self.repaint_uncovered_content();
        // `TrySuspend` pauses all script (Edge sleeping tabs): a video call's signaling stops and
        // the server drops it, and music stops. Such tabs stay hidden but running.
        if !self.tabs[self.active_tab].media_active {
            super::helpers::suspend_webview(&wv);
        }
        if let Some(win) = &self.window {
            super::helpers::focus_main_window(&**win, false);
        }
        self.parked_webviews.retain(|(id, _)| *id != tab_id);
        self.parked_webviews.push_back((tab_id, wv));
        trim_process_working_set();
    }

    /// Frees the parked WebView if it belongs to `tab_id` (e.g. that tab was closed).
    fn drop_parked_webview(&mut self, tab_id: u64) {
        if let Some(pos) = self.parked_webviews.iter().position(|(id, _)| *id == tab_id)
            && let Some((_, wv)) = self.parked_webviews.remove(pos)
        {
            if let Some(tab) = self.tabs.iter_mut().find(|t| t.id == tab_id) {
                tab.media_active = false;
            }
            self.discard_webview(wv);
        }
    }

    pub(super) fn mount_or_navigate_webview(&mut self, tab_idx: usize) {
        let url = self.tabs[tab_idx].url.clone();
        if url.starts_with("rust://") {
            self.destroy_active_webview();
            return;
        }
        let tab_id = self.tabs[tab_idx].id;
        // PDFs always open in the pdf.js annotator (there is no separate plain-viewer
        // mode): enable it for any PDF-ish URL before choosing what to load.
        if crate::pdfjs::is_pdf_url(&url) || self.tabs[tab_idx].pdf_hint.as_deref() == Some(&url) {
            self.tabs[tab_idx].pdf_editor = Some(url.clone());
        }
        // The annotator is addressed by its own viewer URL; `tab.url` stays the PDF's real URL.
        let load = if self.tabs[tab_idx].editing_pdf() {
            self.pdf_sources.editor_url(&url)
        } else {
            url.clone()
        };
        self.tabs[tab_idx].unload();
        self.tabs[tab_idx].js_mode = true;

        if self.active_webview.is_none() {
            self.paint_under_webview();
        }
        // Returning to a parked tab: wake and show its live WebView as-is.
        if self.active_webview.is_none()
            && let Some(pos) = self.parked_webviews.iter().position(|(id, _)| *id == tab_id)
            && let Some((_, wv)) = self.parked_webviews.remove(pos)
        {
            super::helpers::resume_webview(&wv);
            let _ = wv.set_bounds(self.webview_bounds());
            let _ = wv.set_visible(true);
            let _ = wv.zoom(self.tabs[tab_idx].zoom as f64);
            if self.tabs[tab_idx].editing_pdf() && self.popup.is_none() && self.focus_region == super::UiRegion::Content
            {
                let _ = wv.focus();
            }
            self.active_webview = Some(wv);
            return;
        }

        if let Some(wv) = &self.active_webview {
            self.tabs[tab_idx].is_loading = true;
            let _ = wv.set_bounds(self.webview_bounds());
            let _ = wv.zoom(self.tabs[tab_idx].zoom as f64);
            let _ = wv.load_url(&load);
            return;
        }

        let Some(win) = self.window.as_ref().map(Arc::clone) else {
            return;
        };

        if self.web_context.is_none() {
            let data_dir = if self.incognito {
                None
            } else {
                crate::bookmarks::app_data_dir().map(|p| p.join("webview2"))
            };
            self.web_context = Some(WebContext::new(data_dir));
        }

        let bounds = self.webview_bounds();
        let bus_title = self.bus.clone();
        // macOS right-click menu item (Windows adds its own via `helpers::add_translate_menu`).
        let (bus_menu, menu_translated) = (self.bus.clone(), self.tabs[tab_idx].web_translated.clone());
        let bus_load = self.bus.clone();
        let bus_new = self.bus.clone();
        let bus_dl = self.bus.clone();
        let bus_done = self.bus.clone();
        let bus_zoom = self.bus.clone();
        let bus_key = self.bus.clone();
        let popup_hosts = Arc::clone(&self.popup_hosts);
        let page_url = Arc::new(std::sync::Mutex::new(load.clone()));
        let page_url_w = Arc::clone(&page_url);
        let page_url_k = Arc::clone(&page_url);

        let builder = if let Some(ctx) = self.web_context.as_mut() {
            WebViewBuilder::new_with_web_context(ctx)
        } else {
            WebViewBuilder::new()
        }
        .with_incognito(self.incognito)
        .with_general_autofill_enabled(false);
        #[cfg(target_os = "macos")]
        let builder = builder.with_user_agent(macos_safari_user_agent());

        struct WinHandle<'a>(&'a dyn Window);
        impl wry::raw_window_handle::HasWindowHandle for WinHandle<'_> {
            fn window_handle(
                &self,
            ) -> Result<wry::raw_window_handle::WindowHandle<'_>, wry::raw_window_handle::HandleError> {
                self.0.window_handle()
            }
        }
        let win_handle = WinHandle(&*win);

        let built = builder
            .with_url(&load)
            .with_initialization_script(crate::i18n::localize(crate::pdfjs::INIT_SCRIPT))
            .with_initialization_script(ZOOM_SCRIPT)
            .with_initialization_script(MEDIA_SCRIPT)
            .with_initialization_script(CHAT_DROP_SCRIPT)
            .with_initialization_script(POPUP_SCRIPT)
            .with_ipc_handler(move |req| {
                if let Some(ev) = ipc_event(tab_id, req.body()) {
                    bus_zoom.send(ev);
                }
            })
            .with_asynchronous_custom_protocol("rcbpdf".into(), {
                let (sources, jar, rt) = (
                    Arc::clone(&self.pdf_sources),
                    Arc::clone(&self.net_provider.cookies),
                    tokio::runtime::Handle::current(),
                );
                move |_id, req, responder| crate::pdfjs::handle(&sources, &jar, &rt, req, responder)
            })
            .with_bounds(bounds)
            // `rust://` is our internal privileged scheme; a web page must never put one in the tab URL.
            .with_navigation_handler(|url| !url.get(..5).is_some_and(|s| s.eq_ignore_ascii_case("rust:")))
            .with_document_title_changed_handler(move |title| {
                bus_title.send(AppEvent::WebViewTitleChanged { tab_id, title });
            })
            .with_context_menu_item(
                move || {
                    if menu_translated.load(std::sync::atomic::Ordering::Relaxed) {
                        tr!("원문 보기").to_string()
                    } else {
                        tr!("이 페이지 번역").to_string()
                    }
                },
                move || bus_menu.send(AppEvent::TranslateTab { tab_id }),
            )
            .with_key_equivalent_handler(move |key_code, shift| {
                #[cfg(target_os = "macos")]
                {
                    let is_pdf = page_url_k.lock().is_ok_and(|u| is_pdf_reader_url(&u));
                    if let Some(code) = macos_pdf_shortcut_key(key_code, shift, is_pdf) {
                        bus_key.send(AppEvent::WebViewShortcut { code, shift });
                        return true;
                    }
                }
                let _ = (&bus_key, &page_url_k, key_code, shift);
                false
            })
            .with_on_page_load_handler(move |ev, loaded_url| {
                let finished = matches!(ev, PageLoadEvent::Finished);
                if let Ok(mut u) = page_url_w.lock() {
                    u.clone_from(&loaded_url);
                }
                bus_load.send(AppEvent::WebViewPageLoad {
                    tab_id,
                    url: loaded_url,
                    finished,
                });
            })
            // Sign-in popups (about:blank, OAuth hosts/paths) keep their `window.opener` link via
            // WebView2's own popup window. Other `window.open` calls with a size/position are popups
            // too: they open as a new browser window of that size (address bar, download blocking).
            // Plain links (`target="_blank"`) become tabs, like Chrome.
            // More than 3 popups per 10s are blocked and the toolbar asks whether to open them.
            .with_new_window_req_handler({
                let budget = std::cell::Cell::new((std::time::Instant::now(), 0u32));
                move |target_url, features| {
                    use super::helpers::PopupKind;
                    let has_features = features.size.is_some() || features.position.is_some();
                    // Sites the user allowed popups for get real popup windows (`window.opener`
                    // works, no rate limit), like Chrome's per-site "always allow popups".
                    let allowed_site = page_url
                        .lock()
                        .ok()
                        .and_then(|u| crate::prefs::UiPrefs::host_key(&u))
                        .is_some_and(|h| popup_hosts.lock().is_ok_and(|s| s.contains(&h)));
                    if allowed_site
                        && cfg!(any(target_os = "windows", target_os = "macos"))
                        && (target_url == "about:blank" || super::helpers::is_web_http_url(&target_url))
                        && !super::helpers::url_is_dangerous_download(&target_url)
                    {
                        return NewWindowResponse::Allow;
                    }
                    let kind = super::helpers::popup_kind(&target_url, has_features);
                    if kind == PopupKind::Tab {
                        if target_url != "about:blank" {
                            bus_new.send(AppEvent::OpenInNewTab(target_url));
                        }
                        return NewWindowResponse::Deny;
                    }
                    let (since, n) = budget.get();
                    let fresh = since.elapsed() > std::time::Duration::from_secs(10);
                    if !fresh && n >= 3 {
                        bus_new.send(AppEvent::PopupBlocked(target_url));
                        return NewWindowResponse::Deny;
                    }
                    budget.set(if fresh {
                        (std::time::Instant::now(), 1)
                    } else {
                        (since, n + 1)
                    });
                    if kind == PopupKind::Native {
                        return NewWindowResponse::Allow;
                    }
                    let size = features.size.map(|s| (s.width as u32, s.height as u32));
                    bus_new.send(AppEvent::OpenPopupWindow { url: target_url, size });
                    NewWindowResponse::Deny
                }
            })
            // Allow normal file downloads with explicit UI visibility; block dangerous executable/script
            // formats so drive-by downloads cannot silently drop executables into Downloads.
            // The check uses the on-disk name (it follows `Content-Disposition`), never the URL:
            // `https://x/doc.pdf` can still serve `filename=setup.exe`.
            .with_download_started_handler({
                let bus_started = self.bus.clone();
                move |url, path| {
                    let filename = super::helpers::download_display_name(Some(path.as_path()), &url);
                    if super::helpers::is_dangerous_download_ext(&filename) {
                        bus_dl.send(AppEvent::DownloadBlocked { url, filename });
                        return false;
                    }
                    bus_started.send(AppEvent::DownloadStarted {
                        url,
                        path: path.clone(),
                    });
                    true
                }
            })
            .with_download_completed_handler(move |url, path, success| {
                bus_done.send(AppEvent::DownloadDone { url, path, success });
            })
            .build_as_child(&win_handle);

        match built {
            Ok(wv) => {
                #[cfg(debug_assertions)]
                eprintln!("[webview] mounted OK for {url}");
                let _ = wv.zoom(self.tabs[tab_idx].zoom as f64);
                #[cfg(target_os = "windows")]
                {
                    let tab = &self.tabs[tab_idx];
                    super::helpers::watch_fullscreen(&wv, tab.id, self.bus.clone());
                    super::helpers::add_translate_menu(&wv, tab.id, tab.web_translated.clone(), self.bus.clone());
                }
                self.tabs[tab_idx].is_loading = true;
                if self.tabs[tab_idx].editing_pdf()
                    && self.popup.is_none()
                    && self.focus_region != super::UiRegion::Sidebar
                {
                    self.focus_region = super::UiRegion::Content;
                    let _ = wv.focus();
                }
                self.active_webview = Some(wv);
            }
            Err(e) => {
                #[cfg(debug_assertions)]
                eprintln!("[webview] mount FAILED for {url}: {e}");
                self.tabs[tab_idx].js_mode = false;
                self.tabs[tab_idx].force_blitz = true;
                self.show_error(tab_idx, &url, &tr!("WebView2 초기화 실패: {e}", e = e), None);
            }
        }
    }

    /// Replaces the tab's document with an error page (`title`: new tab title, if any).
    pub(super) fn show_error(&mut self, tab_idx: usize, url: &str, message: &str, title: Option<&str>) {
        let dark = self.color_scheme == ColorScheme::Dark;
        let err_html = render_error_page(url, message, dark);
        self.tabs[tab_idx].doc = None;
        self.tabs[tab_idx].raw_html = None;
        self.tabs[tab_idx].translated = None;
        let doc = self.build_content_doc(&err_html, "rust://error", None, self.tabs[tab_idx].zoom);
        let tab = &mut self.tabs[tab_idx];
        tab.doc = Some(doc);
        tab.is_error_page = true;
        // Always clear the spinner; a None title keeps the previous title text.
        tab.is_loading = false;
        if let Some(t) = title {
            tab.title = t.to_string();
        }
        if tab_idx == self.active_tab {
            self.sync_find_bar_after_doc_change();
        }
    }

    pub(super) fn load_active_tab(&mut self, bypass_cache: bool, restore_scroll_y: Option<f64>) {
        self.ensure_active_valid();
        // HTTPS-Only: upgrade plain-http navigations before anything else touches them.
        if self.prefs.https_only && self.tabs[self.active_tab].url.starts_with("http://") {
            let upgraded = format!("https://{}", &self.tabs[self.active_tab].url["http://".len()..]);
            self.tabs[self.active_tab].url = upgraded;
            self.set_status_note(tr!("HTTPS로 업그레이드됨"));
        }
        let idx = self.active_tab;
        let url = self.tabs[idx].url.clone();
        let tab_id = self.tabs[idx].id;
        self.tabs[idx].cancel_inflight();
        self.tabs[idx].is_error_page = false;
        let load_seq = self.tabs[idx].load_seq;
        self.hover_link_url = None;
        self.link_preview_doc = None;
        self.clear_find_matches();

        // Internal built-in pages (always Pure Rust Blitz, zero WebView2)
        if url.starts_with("rust://") {
            self.destroy_active_webview();
            self.drop_parked_webview(tab_id);
            self.tabs[idx].js_mode = false;
            let dark = self.color_scheme == ColorScheme::Dark;
            let html = if url.starts_with("rust://bookmarks") {
                let keep_folder_url = parse_query_param(&url, "folder")
                    .map(|f| format!("rust://bookmarks?folder={f}"))
                    .unwrap_or_else(|| "rust://bookmarks".to_string());
                if parse_query_param(&url, "sync").as_deref() == Some("1") {
                    match self.bookmarks.import_from_chrome() {
                        Ok(n) => self.set_status_note(&tr!("Chrome 북마크 {n}개 가져옴", n = n)),
                        Err(e) => self.set_status_note(&e),
                    }
                    self.tabs[idx].url = "rust://bookmarks".to_string();
                } else if let Some(spec) = parse_query_param(&url, "del_spec") {
                    self.delete_bookmark(&spec);
                    self.tabs[idx].url = keep_folder_url;
                } else if let Some(spec) = parse_query_param(&url, "edit_spec") {
                    self.bus.send(AppEvent::OpenBookmarkEditor {
                        spec,
                        add_folder: false,
                    });
                    self.tabs[idx].url = keep_folder_url;
                } else if let Some(spec) = parse_query_param(&url, "add_folder") {
                    self.bus.send(AppEvent::OpenBookmarkEditor { spec, add_folder: true });
                    self.tabs[idx].url = keep_folder_url;
                } else if let Some(del_url) = parse_query_param(&url, "del") {
                    match self.bookmarks.remove_url(&del_url) {
                        Ok(true) => self.set_status_note(tr!("북마크 삭제됨")),
                        Ok(false) => {}
                        Err(err) => self.set_status_note(&err),
                    }
                    self.tabs[idx].url = "rust://bookmarks".to_string();
                }
                let drop_target = self.bm_drag.as_ref().and_then(|d| d.hover_folder.as_deref());
                render_bookmarks_page(&self.bookmarks, &self.tabs[idx].url, drop_target)
            } else if url.starts_with("rust://history") {
                if parse_query_param(&url, "clear").as_deref() == Some("1") {
                    self.history.clear();
                    self.set_status_note(tr!("방문 기록 비워짐"));
                    self.tabs[idx].url = "rust://history".to_string();
                } else if let Some(del_url) = parse_query_param(&url, "del") {
                    if self.history.remove_url(&del_url) {
                        self.set_status_note(tr!("방문 기록 항목 삭제됨"));
                    }
                    self.tabs[idx].url = "rust://history".to_string();
                }
                render_history_page(&self.history, &self.tabs[idx].url)
            } else if url.starts_with("rust://reading-list") {
                if let Some(del_url) = parse_query_param(&url, "del") {
                    if self.reading_list.remove(&del_url) {
                        self.set_status_note(tr!("읽기 목록에서 삭제됨"));
                    }
                    self.tabs[idx].url = "rust://reading-list".to_string();
                } else if let Some(toggle_url) = parse_query_param(&url, "toggle") {
                    if let Some(read) = self.reading_list.toggle_read(&toggle_url) {
                        self.set_status_note(if read {
                            tr!("읽음으로 표시됨")
                        } else {
                            tr!("읽지 않음으로 표시됨")
                        });
                    }
                    self.tabs[idx].url = "rust://reading-list".to_string();
                } else if parse_query_param(&url, "add_current").is_some() {
                    if let Some(src) = self
                        .tabs
                        .iter()
                        .find(|t| t.url.starts_with("http://") || t.url.starts_with("https://"))
                    {
                        let (u, t) = (src.url.clone(), src.title.clone());
                        if !self.incognito {
                            self.reading_list.add(&u, &t);
                            self.set_status_note(tr!("읽기 목록에 추가됨"));
                        } else {
                            self.set_status_note(tr!("시크릿 창에서는 저장할 수 없습니다"));
                        }
                    }
                    self.tabs[idx].url = "rust://reading-list".to_string();
                }
                let filter = parse_query_param(&url, "filter").unwrap_or_else(|| "unread".to_string());
                let query = parse_query_param(&url, "q").unwrap_or_default();
                render_reading_list_page(&self.reading_list, &filter, &query, &self.tabs[idx].url)
            } else if url.starts_with("rust://welcome") {
                if let Some(choice) = parse_query_param(&url, "import")
                    && let Ok(i) = choice.parse::<usize>()
                    && let Some((label, path)) = crate::bookmarks::available_browser_sources().get(i)
                {
                    match self.bookmarks.import_from_path(path, label) {
                        Ok(n) => self.set_status_note(&tr!("{label} 북마크 {n}개 가져옴", label = label, n = n)),
                        Err(e) => self.set_status_note(&e),
                    }
                    self.prefs.onboarded = true;
                    self.prefs.save();
                    self.tabs[idx].url = "rust://home".to_string();
                    return self.load_active_tab(false, None);
                }
                if let Some(lang) = parse_query_param(&url, "lang").and_then(|c| crate::i18n::Lang::from_code(&c)) {
                    crate::i18n::set(lang);
                    self.prefs.language = Some(lang);
                    self.prefs.save();
                    self.tabs[idx].url = "rust://welcome".to_string();
                    self.rebuild_chrome();
                    return self.load_active_tab(false, None);
                }
                if parse_query_param(&url, "skip").is_some() {
                    self.prefs.onboarded = true;
                    self.prefs.save();
                    self.tabs[idx].url = "rust://home".to_string();
                    return self.load_active_tab(false, None);
                }
                let labels: Vec<String> = crate::bookmarks::available_browser_sources()
                    .into_iter()
                    .map(|(label, _)| label)
                    .collect();
                render_welcome_page(&labels, dark)
            } else {
                let unloaded = self.tabs.iter().filter(|t| !t.is_loaded() && !t.js_mode).count();
                let ram_mb = self.cached_working_set_mb();
                render_home_page(
                    &self.bookmarks,
                    &self.history,
                    ram_mb,
                    self.tabs.len(),
                    unloaded,
                    self.net_provider.blocked_total(),
                    self.net_provider.masked_failure_total(),
                    dark,
                    self.incognito,
                )
            };
            let zoom = self.tabs[idx].zoom;
            self.tabs[idx].doc = None;
            let mut doc = self.build_content_doc(&html, &url, None, zoom);
            self.restore_position(&mut doc, &url, restore_scroll_y);
            let tab = &mut self.tabs[idx];
            tab.title = short_title_for_url(&url);
            tab.doc = Some(doc);
            tab.raw_html = None;
            tab.translated = None;
            tab.is_loading = false;
            self.sync_find_bar_after_doc_change();
            self.rebuild_chrome();
            self.rebuild_sidebar(false);
            return;
        }

        if !self.tabs[idx].force_blitz && (requires_js_engine(&url) || self.prefs.host_prefers_js(&url)) {
            self.tabs[idx].js_mode = true;
        }
        if self.tabs[idx].js_mode && !self.tabs[idx].force_blitz {
            self.mount_or_navigate_webview(idx);
            self.sync_find_bar_after_doc_change();
            self.rebuild_chrome();
            self.rebuild_sidebar(false);
            return;
        }

        self.destroy_active_webview();
        self.drop_parked_webview(tab_id);

        let pending_request = self.tabs[idx].pending_request.take();
        let cache_key = url.split('#').next().unwrap_or(&url);
        let use_cache = !bypass_cache && pending_request.is_none();
        // Fast path: compact HTML cache hit (no DOM held in RAM when sleeping!)
        if use_cache && let Some(cached) = self.html_cache.get(cache_key) {
            self.apply_html_to_tab(idx, url, cached.raw_html, restore_scroll_y);
            return;
        }

        // Disk cache hit: render the last copy instantly, then revalidate in the background.
        let disk_hit = if use_cache {
            self.page_cache.get(cache_key)
        } else {
            None
        };

        let Ok(parsed_url) = Url::parse(&url) else {
            self.show_error(idx, &url, tr!("잘못된 URL 형식입니다."), Some("Invalid URL"));
            self.rebuild_chrome();
            return;
        };

        let signal = if let Some(hit) = disk_hit {
            let shown_url = match url.split_once('#') {
                Some((_, frag)) => format!("{}#{frag}", hit.final_url.split('#').next().unwrap_or("")),
                None => hit.final_url,
            };
            self.apply_html_to_tab(idx, shown_url, hit.html, restore_scroll_y);
            self.tabs[idx].revalidating = true;
            // Same controller cancels the cached page's subresources and the revalidation.
            self.tabs[idx]
                .abort_controller
                .get_or_insert_with(AbortController::default)
                .signal
                .clone()
        } else {
            let abort_ctrl = AbortController::default();
            let signal = abort_ctrl.signal.clone();
            self.tabs[idx].abort_controller = Some(abort_ctrl);
            signal
        };
        self.tabs[idx].is_loading = true;
        self.rebuild_chrome();

        let bus_ok = self.bus.clone();
        let bus_fail = self.bus.clone();
        let requested_url = url.clone();
        let fail_url = url.clone();
        let fail_url_2 = url;
        let strip_iframes = self.net_provider.is_filter_enabled();
        let cacheable = pending_request.as_ref().is_none_or(|r| r.method == http::Method::GET);
        let request = pending_request.unwrap_or_else(|| Request::get(parsed_url));
        self.net_provider.fetch_document(
            request,
            signal,
            move |final_url, bytes| match process_fetched_document(&bytes, &final_url, strip_iframes) {
                Ok((clean_html, is_spa_shell)) => {
                    bus_ok.send(AppEvent::PageLoaded {
                        tab_id,
                        load_seq,
                        requested_url,
                        cacheable,
                        final_url,
                        clean_html: Arc::from(clean_html),
                        is_spa_shell,
                        restore_scroll_y,
                    });
                }
                Err(reason) => {
                    let target_url = if final_url.is_empty() { fail_url_2 } else { final_url };
                    bus_ok.send(AppEvent::PageLoadFailed {
                        retry_in_js: cacheable,
                        tab_id,
                        load_seq,
                        url: target_url,
                        error: reason,
                    });
                }
            },
            move |err| {
                bus_fail.send(AppEvent::PageLoadFailed {
                    retry_in_js: cacheable,
                    tab_id,
                    load_seq,
                    url: fail_url,
                    error: err,
                });
            },
        );
    }

    pub(super) fn navigate_current(&mut self, raw_input: &str) {
        self.navigate_with_request(raw_input, None);
    }

    pub(super) fn navigate_with_request(&mut self, raw_input: &str, request: Option<Request>) {
        self.close_popup();
        let target = normalize_url_input_with(raw_input, self.prefs.search_engine);
        if crate::chrome_ui::is_suspicious_host(&target) {
            self.set_status_note(tr!("주의: 도메인 문자 체계가 수상합니다. 피싱 확인 후 진행하세요"));
        }

        // Internal action routes from Reader Mode toolbar & Error page.
        if target.starts_with("rust://reader-opt") {
            self.handle_reader_option_url(&target);
            return;
        }
        if target.starts_with("rust://open-js") {
            if let Some(orig) = parse_query_param(&target, "url") {
                let idx = self.active_tab;
                let allowed = orig.starts_with("http://")
                    || orig.starts_with("https://")
                    || (self.tabs[idx].is_error_page && orig == self.tabs[idx].url && orig.starts_with("file://"));
                if allowed {
                    self.prefs.remember_js_host(&orig);
                    self.tabs[idx].url = orig;
                    self.tabs[idx].force_blitz = false;
                    self.tabs[idx].js_mode = true;
                    self.tabs[idx].reader_mode = false;
                    self.tabs[idx].is_error_page = false;
                    self.set_status_note(tr!("JS 모드로 열기"));
                    self.mount_or_navigate_webview(idx);
                    self.rebuild_chrome();
                } else {
                    self.set_status_note(tr!("차단됨: 허용되지 않은 JS 이동 주소"));
                    self.rebuild_chrome();
                }
            }
            return;
        }

        let idx = self.active_tab;
        let current_url = self.tabs[idx].url.clone();

        // Same-document #fragment jump without refetching
        let cur_base = current_url.split('#').next().unwrap_or(&current_url);
        let new_base = target.split('#').next().unwrap_or(&target);
        if request.is_none()
            && !self.tabs[idx].js_mode
            && cur_base == new_base
            && let (Some((_, frag)), Some(doc)) = (target.split_once('#'), &mut self.tabs[idx].doc)
        {
            doc.scroll_to_fragment(frag);
            // Record fragment navigations so Back restores the prior fragment/scroll.
            if current_url != target {
                let scroll_y = self.current_scroll_y();
                let prev_js = self.tabs[idx].js_mode;
                let prev_force = self.tabs[idx].force_blitz;
                self.tabs[idx].history_back.push(HistoryEntry {
                    url: current_url,
                    scroll_y,
                    js_mode: prev_js,
                    force_blitz: prev_force,
                });
                self.tabs[idx].history_forward.clear();
            }
            self.tabs[idx].url = target;
            self.focus_region = super::UiRegion::Content;
            self.rebuild_chrome();
            return;
        }

        // Navigating to a new URL in the active tab invalidates any active/parked WebView so
        // `tab.history_back` stays synchronized with WebView history and non-JS URLs return to Blitz.
        if current_url != target {
            let tab_id = self.tabs[idx].id;
            self.destroy_active_webview();
            self.drop_parked_webview(tab_id);
            let scroll_y = self.current_scroll_y();
            let prev_js = self.tabs[idx].js_mode;
            let prev_force = self.tabs[idx].force_blitz;
            self.tabs[idx].history_back.push(HistoryEntry {
                url: current_url.clone(),
                scroll_y,
                js_mode: prev_js,
                force_blitz: prev_force,
            });
            self.tabs[idx].history_forward.clear();
            self.tabs[idx].js_mode = false;
        }
        let same_url = current_url == target;
        self.tabs[idx].url = target;
        self.tabs[idx].scroll_y = 0.0;
        self.tabs[idx].force_blitz = false;
        self.tabs[idx].pending_request = request;
        self.focus_region = super::UiRegion::Content;
        self.chrome_doc.clear_focus();
        // Same-URL address-bar navigation must revalidate, not serve memory cache instantly.
        self.load_active_tab(same_url, None);
    }

    pub(super) fn current_scroll_y(&self) -> f64 {
        self.tabs
            .get(self.active_tab)
            .and_then(|t| t.doc.as_ref())
            .map_or(0.0, |d| d.viewport_scroll().y)
    }

    /// Parks the leaving tab's WebView; a Clean-mode page keeps its DOM if it is among the
    /// `KEPT_CLEAN_DOCS` most recent, otherwise (and for the oldest kept one) the DOM is dropped.
    pub(super) fn unload_active(&mut self) {
        self.close_popup();
        self.park_active_webview();
        let tab = &mut self.tabs[self.active_tab];
        let keep = tab.doc.is_some() && !tab.js_mode && !tab.url.starts_with("rust://") && !tab.is_error_page;
        if keep {
            if let Some(doc) = &tab.doc {
                tab.scroll_y = doc.viewport_scroll().y;
            }
            let id = tab.id;
            self.kept_docs.retain(|k| *k != id);
            self.kept_docs.push_back(id);
            let mut freed = false;
            while self.kept_docs.len() > KEPT_CLEAN_DOCS {
                let old = self.kept_docs.pop_front();
                if let Some(t) = self.tabs.iter_mut().find(|t| Some(t.id) == old) {
                    freed |= t.unload();
                }
            }
            if freed {
                trim_process_working_set();
            }
            return;
        }
        if self.tabs[self.active_tab].unload() {
            trim_process_working_set();
        }
    }

    pub(super) fn switch_tab(&mut self, target_idx: usize) {
        if target_idx >= self.tabs.len() || target_idx == self.active_tab {
            return;
        }
        self.focus_region = super::UiRegion::Content;
        self.chrome_doc.clear_focus();
        self.unload_active();
        self.active_tab = target_idx;
        if let Some(gid) = self.tabs[target_idx].group_id
            && let Some(g) = self.tab_groups.iter_mut().find(|g| g.id == gid)
        {
            g.collapsed = false;
        }
        // A kept Clean-mode page: show it exactly as it was left, no re-render.
        self.rebuild_sidebar(true);
        let tab = &self.tabs[target_idx];
        if tab.doc.is_some() && !tab.js_mode {
            let id = tab.id;
            self.kept_docs.retain(|k| *k != id);
            self.hover_link_url = None;
            self.link_preview_doc = None;
            self.clear_find_matches();
            self.sync_viewports();
            self.sync_find_bar_after_doc_change();
            self.rebuild_chrome();
            self.rebuild_sidebar(false);
            return;
        }
        let restore_y = Some(self.tabs[target_idx].scroll_y);
        self.load_active_tab(false, restore_y);
        self.rebuild_sidebar(true);
    }

    pub(super) fn open_new_tab(&mut self, url: &str) {
        self.open_new_tab_with_js(url, false);
    }

    /// Used for `window.open` / `target="_blank"` inside a JS-mode WebView so authenticated
    /// links keep using WebView2.
    pub(super) fn open_new_tab_inheriting_js(&mut self, url: &str) {
        let opener_tab_id = self.tabs.get(self.active_tab).map(|t| t.id);
        let inherit_js = self.tabs.get(self.active_tab).is_some_and(|t| t.js_mode) && !url.starts_with("rust://");
        // If an agent-controlled tab clicks a `target="_blank"` link (e.g. Naver Mail),
        // carry the sidebar and active run onto the new tab instead of closing the sidebar.
        let follow_agent = self
            .agent_run
            .as_ref()
            .is_some_and(|r| Some(r.target_tab_id) == opener_tab_id);
        self.open_new_tab_with_js_inner(url, inherit_js, follow_agent);
    }

    pub(super) fn open_new_tab_with_js(&mut self, url: &str, js_mode: bool) {
        self.open_new_tab_with_js_inner(url, js_mode, false);
    }

    fn open_new_tab_with_js_inner(&mut self, url: &str, js_mode: bool, follow_agent: bool) {
        self.focus_region = super::UiRegion::Content;
        self.chrome_doc.clear_focus();
        self.unload_active();
        let id = self.next_tab_id;
        self.next_tab_id += 1;
        let mut tab = Tab::new(id, url.to_string());
        tab.js_mode = js_mode && !url.starts_with("rust://");
        self.tabs.push(tab);
        self.active_tab = self.tabs.len() - 1;
        if follow_agent {
            self.sidebar_tabs.insert(id);
            if let Some(run) = self.agent_run.as_mut() {
                run.target_tab_id = id;
                if let Some(wait) = run.awaiting_load.as_mut() {
                    wait.tab_id = id;
                }
            }
        }
        self.load_active_tab(false, None);
        self.rebuild_sidebar(true);
    }

    /// Ctrl+click: add a sleeping tab right after the active one without loading it.
    pub(super) fn open_background_tab(&mut self, url: &str) {
        if let Ok(parsed) = Url::parse(url)
            && parsed.scheme() == "file"
            && !crate::net::is_app_data_file_url(&parsed)
        {
            self.set_status_note(tr!("차단됨: 페이지의 로컬 파일 접근"));
            self.rebuild_chrome();
            return;
        }
        let id = self.next_tab_id;
        self.next_tab_id += 1;
        self.tabs.insert(self.active_tab + 1, Tab::new(id, url.to_string()));
        self.set_status_note(tr!("백그라운드 탭 열림"));
        self.rebuild_chrome();
    }

    pub(super) fn reopen_closed_tab(&mut self) {
        if let Some(closed) = self.closed_tabs.pop() {
            self.open_new_tab_with_js(&closed.url, closed.js_mode);
        }
    }

    pub(super) fn duplicate_tab(&mut self, idx: usize) {
        let Some(src) = self.tabs.get(idx) else {
            return;
        };
        let url = src.url.clone();
        let js_mode = src.js_mode;
        let zoom = src.zoom;
        let reader_mode = src.reader_mode;
        let group_id = if src.pinned { None } else { src.group_id };
        self.open_new_tab_with_js(&url, js_mode);
        let new_idx = self.active_tab;
        if let Some(tab) = self.tabs.get_mut(new_idx) {
            tab.zoom = zoom;
            tab.reader_mode = reader_mode;
            tab.group_id = group_id;
        }
        // Move duplicated tab right after the source tab (or after pinned tabs if source is pinned).
        let target_idx = if self.tabs.get(idx).is_some_and(|t| t.pinned) {
            self.tabs.iter().filter(|t| t.pinned).count().min(self.tabs.len() - 1)
        } else {
            (idx + 1).min(self.tabs.len() - 1)
        };
        if new_idx != target_idx {
            let tab = self.tabs.remove(new_idx);
            self.tabs.insert(target_idx, tab);
            self.active_tab = target_idx;
            self.rebuild_chrome();
        }
    }

    pub(super) fn toggle_pin_tab(&mut self, idx: usize) {
        if idx >= self.tabs.len() {
            return;
        }
        let active_id = self.tabs[self.active_tab].id;
        let target_pinned = !self.tabs[idx].pinned;
        let mut tab = self.tabs.remove(idx);
        tab.pinned = target_pinned;
        if target_pinned {
            tab.group_id = None;
        }
        let pinned_count = self.tabs.iter().filter(|t| t.pinned).count();
        self.tabs.insert(pinned_count, tab);
        crate::tabs::prune_empty_groups(&mut self.tab_groups, &self.tabs);
        crate::tabs::ensure_groups_contiguous(&mut self.tabs, &self.tab_groups);
        if let Some(pos) = self.tabs.iter().position(|t| t.id == active_id) {
            self.active_tab = pos;
        }
        self.rebuild_chrome();
    }

    pub(super) fn close_other_tabs(&mut self, keep_idx: usize, event_loop: &dyn ActiveEventLoop) {
        if keep_idx >= self.tabs.len() {
            return;
        }
        let keep_id = self.tabs[keep_idx].id;
        for i in (0..self.tabs.len()).rev() {
            if self.tabs[i].id != keep_id && !self.tabs[i].pinned {
                self.close_tab(i, Some(event_loop));
            }
        }
    }

    pub(super) fn close_tabs_to_right(&mut self, idx: usize, event_loop: &dyn ActiveEventLoop) {
        if idx + 1 >= self.tabs.len() {
            return;
        }
        for i in (idx + 1..self.tabs.len()).rev() {
            if !self.tabs[i].pinned {
                self.close_tab(i, Some(event_loop));
            }
        }
    }

    pub(super) fn close_tab(&mut self, idx: usize, event_loop: Option<&dyn ActiveEventLoop>) {
        self.remove_tab(idx, event_loop, true);
    }

    fn remove_tab(&mut self, idx: usize, event_loop: Option<&dyn ActiveEventLoop>, record_closed: bool) {
        if idx >= self.tabs.len() {
            return;
        }
        self.close_popup();
        let closed_url = self.tabs[idx].url.clone();
        if record_closed && !closed_url.starts_with("rust://home") {
            if self.closed_tabs.len() >= 16 {
                self.closed_tabs.remove(0);
            }
            self.closed_tabs.push(ClosedTab {
                url: closed_url,
                js_mode: self.tabs[idx].js_mode,
            });
        }
        // Last tab: quit straight away (no WebView teardown first, which blanked the page for a
        // moment before the window went).
        if self.tabs.len() <= 1
            && let Some(el) = event_loop
        {
            self.exit_app(el);
            return;
        }
        if idx == self.active_tab {
            self.destroy_active_webview();
            self.focus_region = super::UiRegion::Content;
            self.chrome_doc.clear_focus();
        }
        self.drop_parked_webview(self.tabs[idx].id);
        if self.tabs.len() <= 1 {
            self.tabs[0].unload();
            trim_process_working_set();
            self.tabs[0] = Tab::new(self.next_tab_id, "rust://home".to_string());
            self.next_tab_id += 1;
            self.load_active_tab(false, None);
            return;
        }

        let had_doc = self.tabs[idx].unload();
        let closed_id = self.tabs[idx].id;
        self.tabs.remove(idx);
        crate::tabs::prune_empty_groups(&mut self.tab_groups, &self.tabs);
        self.kept_docs.retain(|k| *k != closed_id);
        self.tab_chats.remove(&closed_id);
        self.sidebar_tabs.remove(&closed_id);
        if had_doc {
            trim_process_working_set();
        }
        if self.active_tab >= self.tabs.len() {
            self.active_tab = self.tabs.len() - 1;
        } else if idx < self.active_tab {
            self.active_tab -= 1;
        }
        if self.tabs[self.active_tab].js_mode || !self.tabs[self.active_tab].is_loaded() {
            let restore_y = Some(self.tabs[self.active_tab].scroll_y);
            self.load_active_tab(false, restore_y);
        } else {
            let active_id = self.tabs[self.active_tab].id;
            self.kept_docs.retain(|k| *k != active_id);
            self.rebuild_chrome();
            self.rebuild_sidebar(true);
        }
    }

    /// Detaches `tab_id` into a new browser window placed at `drop_pos` (client physical px).
    /// `follow`: grab offset for a live tear-off (see `LaunchOptions::follow`).
    pub(super) fn detach_tab_to_new_window(
        &mut self,
        tab_id: u64,
        drop_pos: winit::dpi::PhysicalPosition<f64>,
        follow: Option<(i32, i32)>,
    ) {
        if self.tabs.len() <= 1 {
            self.rebuild_chrome();
            return;
        }
        let Some(idx) = self.tabs.iter().position(|t| t.id == tab_id) else {
            self.rebuild_chrome();
            return;
        };
        // Persist latest cookies & history before spawning so the new window inherits logins.
        if !self.incognito {
            if idx == self.active_tab {
                if let Some(wv) = &self.active_webview {
                    persist_session_cookies(wv);
                }
            } else if let Some((_, wv)) = self.parked_webviews.iter().find(|(id, _)| *id == tab_id) {
                persist_session_cookies(wv);
            }
            self.net_provider.cookies.save();
            self.history.save();
        }

        let scale = self.hidpi_scale.max(1.0) as f64;
        let position = self.window.as_ref().map(|win| {
            let origin = super::helpers::client_origin_on_screen(&**win);
            let x = origin.x + drop_pos.x.round() as i32 - (80.0 * scale).round() as i32;
            let y = origin.y + drop_pos.y.round() as i32 - (20.0 * scale).round() as i32;
            (x, y)
        });
        let cur_w = (self.win_size.width as f64 / scale).round() as u32;
        let cur_h = (self.win_size.height as f64 / scale).round() as u32;
        let size = if self.maximized {
            Some((cur_w.clamp(520, 1280), cur_h.clamp(360, 820)))
        } else {
            Some((cur_w.max(520), cur_h.max(360)))
        };

        let tab = &self.tabs[idx];
        let launch = super::LaunchOptions {
            initial_url: Some(tab.url.clone()),
            new_window: true,
            js_mode: tab.js_mode,
            reader_mode: tab.reader_mode,
            zoom: ((tab.zoom - 1.0).abs() > 0.001).then_some(tab.zoom),
            position,
            size,
            follow,
            incognito: self.incognito,
            ..Default::default()
        };
        let spawned = std::env::current_exe()
            .and_then(|exe| std::process::Command::new(exe).args(launch.to_args()).spawn())
            .is_ok();
        if spawned {
            self.set_status_note(tr!("새 창으로 분리됨"));
            self.remove_tab(idx, None, false);
        } else {
            self.set_status_note(tr!("새 창 열기 실패"));
            self.rebuild_chrome();
        }
    }

    /// Spawns a fresh browser window (`Ctrl+N` / palette), keeping logins & size consistent.
    pub(super) fn open_new_window(&mut self, url: Option<&str>) {
        self.spawn_window(url, None, false, false, false);
    }

    /// Spawns an isolated incognito window (`Cmd+Shift+N` / `Ctrl+Shift+N`).
    pub(super) fn open_new_incognito_window(&mut self, url: Option<&str>) {
        self.spawn_window(url, None, false, false, true);
    }

    /// A page's `window.open` popup as its own JS-mode browser window, sized like the request
    /// (`size` is the page area; the minimal popup chrome is added on top).
    /// ponytail: separate window, so the popup has no `window.opener`; sign-in popups that need it
    /// go through `wants_native_popup` instead.
    pub(super) fn open_popup_window(&mut self, url: &str, size: Option<(u32, u32)>) {
        let chrome = crate::chrome_ui::POPUP_CHROME_HEIGHT;
        let size = size.map(|(w, h)| (w.clamp(360, 1600), (h + chrome).clamp(300, 1200)));
        self.spawn_window(Some(url), size, true, true, self.incognito);
    }

    fn spawn_window(
        &mut self,
        url: Option<&str>,
        size_override: Option<(u32, u32)>,
        js_mode: bool,
        popup: bool,
        incognito: bool,
    ) {
        if !self.incognito && !incognito {
            if let Some(wv) = &self.active_webview {
                persist_session_cookies(wv);
            }
            self.net_provider.cookies.save();
            self.history.save();
        }
        let scale = self.hidpi_scale.max(1.0) as f64;
        let cur_w = (self.win_size.width as f64 / scale).round() as u32;
        let cur_h = (self.win_size.height as f64 / scale).round() as u32;
        let size = if self.maximized {
            Some((cur_w.clamp(520, 1280), cur_h.clamp(360, 820)))
        } else {
            Some((cur_w.max(520), cur_h.max(360)))
        };
        let launch = super::LaunchOptions {
            initial_url: url.map(str::to_string),
            new_window: true,
            js_mode,
            popup,
            incognito,
            size: size_override.or(size),
            ..Default::default()
        };
        if std::env::current_exe()
            .and_then(|exe| std::process::Command::new(exe).args(launch.to_args()).spawn())
            .is_err()
        {
            self.set_status_note(tr!("새 창 열기 실패"));
            self.rebuild_chrome();
        }
    }

    /// Back (`forward == false`) or forward one history entry, restoring its scroll position.
    pub(super) fn history_step(&mut self, forward: bool) {
        self.ensure_active_valid();
        self.focus_region = super::UiRegion::Content;
        self.chrome_doc.clear_focus();
        let idx = self.active_tab;
        if self.tabs[idx].js_mode
            && let Some(wv) = &self.active_webview
        {
            let can_step = if forward {
                wv.can_go_forward().unwrap_or(false)
            } else {
                wv.can_go_back().unwrap_or(false)
            };
            if can_step {
                let res = if forward { wv.go_forward() } else { wv.go_back() };
                if res.is_ok() {
                    // Let WebView2's own history stack and `WebViewPageLoad` drive `tab.url`;
                    // mutating `tab.history_back/forward` here would pop pre-WebView entries.
                    self.rebuild_chrome();
                    return;
                }
            }
        }
        let scroll_y = self.current_scroll_y();
        let entry = {
            let tab = &mut self.tabs[idx];
            let from = if forward {
                &mut tab.history_forward
            } else {
                &mut tab.history_back
            };
            from.pop()
        };
        let Some(entry) = entry else {
            return;
        };
        self.destroy_active_webview();
        let tab = &mut self.tabs[idx];
        let to = if forward {
            &mut tab.history_back
        } else {
            &mut tab.history_forward
        };
        to.push(HistoryEntry {
            url: std::mem::replace(&mut tab.url, entry.url),
            scroll_y,
            js_mode: tab.js_mode,
            force_blitz: tab.force_blitz,
        });
        tab.js_mode = entry.js_mode;
        tab.force_blitz = entry.force_blitz;
        self.load_active_tab(false, Some(entry.scroll_y));
    }

    pub(super) fn reload_active_tab(&mut self) {
        self.reload_active_tab_mode(false);
    }

    pub(super) fn hard_reload_active_tab(&mut self) {
        self.reload_active_tab_mode(true);
    }

    pub(super) fn reload_active_tab_mode(&mut self, hard: bool) {
        self.focus_region = super::UiRegion::Content;
        self.chrome_doc.clear_focus();
        let idx = self.active_tab;
        if self.tabs[idx].js_mode {
            if let Some(wv) = &self.active_webview {
                if hard {
                    #[cfg(target_os = "macos")]
                    let _ = wv.reload_from_origin();
                    #[cfg(not(target_os = "macos"))]
                    {
                        let url = self.tabs[idx].url.clone();
                        if url.starts_with("http://") || url.starts_with("https://") {
                            let mut headers = http::HeaderMap::new();
                            headers.insert(http::header::CACHE_CONTROL, http::HeaderValue::from_static("no-cache"));
                            headers.insert(http::header::PRAGMA, http::HeaderValue::from_static("no-cache"));
                            let _ = wv.load_url_with_headers(&url, headers);
                        } else {
                            let _ = wv.reload();
                        }
                    }
                } else {
                    let _ = wv.reload();
                }
            } else {
                self.mount_or_navigate_webview(idx);
            }
        } else if !hard && self.tabs[idx].is_loading {
            self.tabs[idx].cancel_inflight();
            self.rebuild_chrome();
        } else {
            if hard {
                self.tabs[idx].cancel_inflight();
                let url = self.tabs[idx].url.clone();
                let cache_key = url.split('#').next().unwrap_or(&url);
                self.html_cache.remove(cache_key);
                self.page_cache.remove(cache_key);
                if let Ok(parsed) = Url::parse(&url)
                    && matches!(parsed.scheme(), "http" | "https")
                {
                    let mut req = Request::get(parsed);
                    req.headers
                        .insert(http::header::CACHE_CONTROL, http::HeaderValue::from_static("no-cache"));
                    req.headers
                        .insert(http::header::PRAGMA, http::HeaderValue::from_static("no-cache"));
                    self.tabs[idx].pending_request = Some(req);
                }
            }
            self.load_active_tab(true, None);
        }
    }

    pub(super) fn toggle_js_mode(&mut self) {
        let idx = self.active_tab;
        let url = self.tabs[idx].url.clone();
        if url.starts_with("rust://") {
            return;
        }
        let next = !self.tabs[idx].js_mode;
        self.tabs[idx].js_mode = next;
        self.tabs[idx].force_blitz = !next;
        if next {
            self.prefs.remember_js_host(&url);
            self.tabs[idx].reader_mode = false;
            self.set_status_note("JS Mode (WebView2)");
            self.mount_or_navigate_webview(idx);
            self.sync_find_bar_after_doc_change();
            self.rebuild_chrome();
        } else {
            self.prefs.forget_js_host(&url);
            self.destroy_active_webview();
            self.set_status_note("Pure Rust Mode (Blitz)");
            self.load_active_tab(false, None);
        }
    }

    fn handle_reader_option_url(&mut self, opt_url: &str) {
        if opt_url.contains("exit=1") {
            if self.tabs[self.active_tab].reader_mode {
                self.toggle_reader_mode();
            }
            return;
        }
        if let Some(theme) = parse_query_param(opt_url, "theme") {
            self.prefs.reader.theme = match theme.as_str() {
                "sepia" => ReaderTheme::Sepia,
                "dark" => ReaderTheme::Dark,
                _ => ReaderTheme::Light,
            };
        }
        if let Some(sz) = parse_query_param(opt_url, "size") {
            self.prefs.reader.font_size = match sz.as_str() {
                "inc" => (self.prefs.reader.font_size + 2).min(24),
                "dec" => self.prefs.reader.font_size.saturating_sub(2).max(14),
                _ => self.prefs.reader.font_size,
            };
        }
        if let Some(font) = parse_query_param(opt_url, "font") {
            self.prefs.reader.font = match font.as_str() {
                "serif" => ReaderFont::Serif,
                _ => ReaderFont::Sans,
            };
        }
        if let Some(width) = parse_query_param(opt_url, "width") {
            self.prefs.reader.width = match width.as_str() {
                "narrow" => ReaderWidth::Narrow,
                "wide" => ReaderWidth::Wide,
                _ => ReaderWidth::Medium,
            };
        }
        self.prefs.save();
        let idx = self.active_tab;
        if let Some(raw) = self.tabs[idx].shown_html() {
            let url = self.tabs[idx].url.clone();
            let scroll = self.current_scroll_y();
            self.apply_html_to_tab(idx, url, raw, Some(scroll));
        }
    }

    pub(super) fn toggle_reader_mode(&mut self) {
        let idx = self.active_tab;
        if self.tabs[idx].js_mode {
            // Reader mode needs the Blitz copy of the page: leave JS mode first.
            self.tabs[idx].js_mode = false;
            self.tabs[idx].force_blitz = true;
            self.destroy_active_webview();
            self.tabs[idx].reader_mode = true;
            self.load_active_tab(false, None);
            return;
        }
        self.tabs[idx].reader_mode = !self.tabs[idx].reader_mode;
        if let Some(raw) = self.tabs[idx].shown_html() {
            let url = self.tabs[idx].url.clone();
            let scroll = self.current_scroll_y();
            self.apply_html_to_tab(idx, url, raw, Some(scroll));
        } else {
            self.rebuild_chrome();
        }
    }

    /// Zoom by wheel notches (+ = in). Smooth wheels / pinch send fractions: accumulate to a full 10% step.
    pub(super) fn zoom_by_notches(&mut self, notches: f32) {
        self.zoom_wheel_acc += notches * 0.1;
        if self.zoom_wheel_acc.abs() >= 0.1 {
            self.set_zoom(self.tabs[self.active_tab].zoom + self.zoom_wheel_acc);
            self.zoom_wheel_acc = 0.0;
        }
    }

    pub(super) fn set_zoom(&mut self, zoom: f32) {
        let zoom = ((zoom * 10.0).round() / 10.0).clamp(0.3, 3.0);
        let idx = self.active_tab;
        self.tabs[idx].zoom = zoom;
        if let Some(doc) = &mut self.tabs[idx].doc {
            doc.viewport_mut().set_zoom(zoom);
        }
        if let Some(wv) = &self.active_webview {
            let _ = wv.zoom(zoom as f64);
        }
        self.sync_ime_transform();
        self.rebuild_chrome();
        self.request_redraw();
    }
}

#[cfg(any(target_os = "macos", test))]
fn is_pdf_reader_url(url: &str) -> bool {
    url.starts_with("rcbpdf://") || url.starts_with("http://rcbpdf.localhost")
}

#[cfg(any(target_os = "macos", test))]
fn macos_pdf_shortcut_key(key_code: u16, shift: bool, is_pdf: bool) -> Option<winit::keyboard::KeyCode> {
    use winit::keyboard::KeyCode;
    if is_pdf {
        match key_code {
            1 => return Some(KeyCode::KeyS),
            6 => return Some(KeyCode::KeyZ),
            16 => return Some(KeyCode::KeyY),
            _ => {}
        }
    }
    macos_shortcut_key(key_code, shift)
}

#[cfg(any(target_os = "macos", test))]
fn macos_shortcut_key(key_code: u16, shift: bool) -> Option<winit::keyboard::KeyCode> {
    use winit::keyboard::KeyCode;
    // High bit 0x8000 marks Cmd+Ctrl+F forwarded by `vendor/wry`.
    if key_code == (0x8000 | 3) {
        return Some(KeyCode::F11);
    }
    match key_code {
        15 => Some(KeyCode::KeyR),
        17 => Some(KeyCode::KeyT),
        13 => Some(KeyCode::KeyW),
        45 => Some(KeyCode::KeyN),
        37 => Some(KeyCode::KeyL),
        40 => Some(KeyCode::KeyK),
        35 => Some(KeyCode::KeyP),
        3 => Some(KeyCode::KeyF),
        38 => Some(KeyCode::KeyJ),
        4 => Some(KeyCode::KeyH),
        2 => Some(KeyCode::KeyD),
        11 if shift => Some(KeyCode::KeyB),
        34 if shift => Some(KeyCode::KeyI),
        31 if shift => Some(KeyCode::KeyO),
        12 => Some(KeyCode::KeyQ),
        33 => Some(KeyCode::BracketLeft),
        30 => Some(KeyCode::BracketRight),
        24 => Some(KeyCode::Equal),
        27 => Some(KeyCode::Minus),
        29 => Some(KeyCode::Digit0),
        18 => Some(KeyCode::Digit1),
        19 => Some(KeyCode::Digit2),
        20 => Some(KeyCode::Digit3),
        21 => Some(KeyCode::Digit4),
        23 => Some(KeyCode::Digit5),
        22 => Some(KeyCode::Digit6),
        26 => Some(KeyCode::Digit7),
        28 => Some(KeyCode::Digit8),
        25 => Some(KeyCode::Digit9),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn media_ipc_messages_map_to_events() {
        assert!(matches!(
            ipc_event(7, "media:1"),
            Some(AppEvent::WebViewMedia {
                tab_id: 7,
                active: true
            })
        ));
        assert!(matches!(
            ipc_event(7, "media:0"),
            Some(AppEvent::WebViewMedia {
                tab_id: 7,
                active: false
            })
        ));
        assert!(ipc_event(7, "media:yes").is_none());
        assert!(matches!(ipc_event(1, "zoomkey:in"), Some(AppEvent::ZoomBy(_))));
        assert!(matches!(
            ipc_event(1, "reload:hard"),
            Some(AppEvent::Reload { hard: true })
        ));
        assert!(matches!(
            ipc_event(1, "reload:normal"),
            Some(AppEvent::Reload { hard: false })
        ));
        assert!(ipc_event(1, "rust://evil").is_none());
    }

    #[test]
    fn zoom_script_yields_to_page_handlers() {
        assert!(ZOOM_SCRIPT.contains("e.defaultPrevented"));
        assert!(ZOOM_SCRIPT.contains("capture: false"));
        assert!(!ZOOM_SCRIPT.contains("capture: true"));
        assert!(ZOOM_SCRIPT.contains("zoomwheel:"));
        assert!(ZOOM_SCRIPT.contains("zoomkey:"));
    }

    #[test]
    fn dropped_file_ipc_becomes_attachment() {
        // "aGk=" is "hi": a dropped note.txt from a JS-mode page (`CHAT_DROP_SCRIPT`).
        let Some(AppEvent::ChatDroppedFile { tab_id: 3, name, b64 }) =
            ipc_event(3, r#"chatdrop:{"n":"note:1.txt","d":"aGk="}"#)
        else {
            panic!("not parsed");
        };
        let att = crate::chat::attachment_from_bytes(&name, crate::chat::decode_base64(&b64).unwrap()).unwrap();
        assert_eq!(att.name, "note:1.txt");
        assert!(matches!(att.kind, crate::chat::AttachKind::Text(ref t) if t == "hi"));
        assert!(ipc_event(3, "chatdrop:not json").is_none());
        assert!(crate::chat::attachment_from_bytes("a.bin", vec![0, 159, 146, 150]).is_err());
    }

    #[test]
    fn macos_shortcut_key_maps_browser_cmds_and_skips_editing() {
        use winit::keyboard::KeyCode;
        assert_eq!(macos_shortcut_key(15, false), Some(KeyCode::KeyR));
        assert_eq!(macos_shortcut_key(15, true), Some(KeyCode::KeyR));
        assert_eq!(macos_shortcut_key(40, false), Some(KeyCode::KeyK));
        assert_eq!(macos_shortcut_key(17, true), Some(KeyCode::KeyT));
        assert_eq!(macos_shortcut_key(35, false), Some(KeyCode::KeyP)); // Cmd+P print
        assert_eq!(macos_shortcut_key(35, true), Some(KeyCode::KeyP));
        // Native editing keys must pass through to WebView.
        assert_eq!(macos_shortcut_key(8, false), None); // Cmd+C
        assert_eq!(macos_shortcut_key(9, false), None); // Cmd+V
        assert_eq!(macos_shortcut_key(0, false), None); // Cmd+A
        assert_eq!(macos_shortcut_key(6, false), None); // Cmd+Z
        // PDF reader forwards Cmd+S / Cmd+Z / Cmd+Y so SVG ink undo & save work on macOS.
        assert!(is_pdf_reader_url("rcbpdf://localhost/reader/index.html?file=x"));
        assert!(!is_pdf_reader_url("https://example.com/a.pdf"));
        assert_eq!(macos_pdf_shortcut_key(1, false, true), Some(KeyCode::KeyS));
        assert_eq!(macos_pdf_shortcut_key(6, false, true), Some(KeyCode::KeyZ));
        assert_eq!(macos_pdf_shortcut_key(16, false, true), Some(KeyCode::KeyY));
        assert_eq!(macos_pdf_shortcut_key(1, false, false), None);
        assert_eq!(macos_pdf_shortcut_key(6, false, false), None);
        assert_eq!(macos_pdf_shortcut_key(8, false, true), None); // Cmd+C stays native
        let plist = "<dict><key>CFBundleShortVersionString</key>\n  <string>27.2</string></dict>";
        assert_eq!(parse_safari_version(plist), Some("27.2"));
        assert_eq!(parse_safari_version("<dict></dict>"), None);
    }
}
