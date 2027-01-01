//! Floating HTML `title` tooltips rendered in a tiny non-focus-stealing AlwaysOnTop window,
//! because Blitz does not display native OS tooltips for `title="..."` attributes.

use super::BrowserApp;
use super::helpers::{client_origin_on_screen, popup_window_style};
use crate::chrome_ui::render_tooltip_html;
use anyrender::WindowRenderer;
use anyrender_vello_cpu::VelloCpuWindowRenderer;
use blitz_dom::LocalName;
use blitz_html::HtmlDocument;
use blitz_paint::paint_scene;
use blitz_traits::shell::Viewport;
use std::sync::Arc;
use std::time::{Duration, Instant};
use winit::dpi::{LogicalSize, PhysicalPosition, PhysicalSize};
use winit::event_loop::ActiveEventLoop;
use winit::window::{Window, WindowAttributes, WindowId, WindowLevel};

const TOOLTIP_DELAY: Duration = Duration::from_millis(380);
const TOOLTIP_MAX_W: f32 = 340.0;
const TOOLTIP_H: f32 = 30.0;

struct TooltipWindow {
    window: Arc<dyn Window>,
    renderer: VelloCpuWindowRenderer,
    doc: HtmlDocument,
    size: PhysicalSize<u32>,
    scale: f32,
}

pub(super) struct TooltipState {
    text: String,
    /// Screen-space position near the hovered pointer.
    anchor: PhysicalPosition<i32>,
    show_at: Instant,
    window: Option<TooltipWindow>,
}

/// Walks up from the node under `(x, y)` looking for the nearest non-empty `title` attribute.
pub(super) fn find_title_attr(doc: &HtmlDocument, x: f32, y: f32) -> Option<String> {
    let mut cur = doc.element_from_point(x, y);
    while let Some(id) = cur {
        let node = doc.get_node(id)?;
        if let Some(el) = node.element_data()
            && let Some(raw) = el.attr(LocalName::from("title"))
        {
            let trimmed = raw.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_string());
            }
        }
        cur = node.parent;
    }
    None
}

impl BrowserApp {
    pub(super) fn tooltip_owns(&self, window_id: WindowId) -> bool {
        self.tooltip
            .as_ref()
            .and_then(|t| t.window.as_ref())
            .is_some_and(|w| w.window.id() == window_id)
    }

    pub(super) fn tooltip_deadline(&self) -> Option<Instant> {
        self.tooltip.as_ref().filter(|t| t.window.is_none()).map(|t| t.show_at)
    }

    pub(super) fn hide_tooltip(&mut self) {
        if let Some(mut t) = self.tooltip.take()
            && let Some(mut w) = t.window.take()
        {
            w.renderer.suspend();
        }
    }

    pub(super) fn update_tooltip_for_window(
        &mut self,
        win: &dyn Window,
        pos: PhysicalPosition<f64>,
        text: Option<String>,
    ) {
        let Some(text) = text else {
            self.hide_tooltip();
            return;
        };
        if self.tooltip.as_ref().is_some_and(|t| t.text == text) {
            return;
        }
        self.hide_tooltip();
        let origin = client_origin_on_screen(win);
        let anchor = PhysicalPosition::new(origin.x + pos.x.round() as i32, origin.y + pos.y.round() as i32);
        self.tooltip = Some(TooltipState {
            text,
            anchor,
            show_at: Instant::now() + TOOLTIP_DELAY,
            window: None,
        });
    }

    pub(super) fn show_due_tooltip(&mut self, event_loop: &dyn ActiveEventLoop) {
        let (text, anchor) = match self.tooltip.as_ref() {
            Some(t) if t.window.is_none() => (t.text.clone(), t.anchor),
            _ => return,
        };
        let scale = self.hidpi_scale.max(1.0);
        let html = render_tooltip_html(&text);
        // Probe layout width so the tooltip window hugs short labels cleanly.
        let probe_vp = Viewport::new(
            (TOOLTIP_MAX_W * scale) as u32,
            (TOOLTIP_H * scale) as u32,
            scale,
            self.color_scheme,
        );
        let mut probe = HtmlDocument::from_html(&html, self.doc_config(probe_vp, None));
        probe.resolve(self.anim_time());
        let (w_log, h_log) = probe
            .query_selector(".tt")
            .ok()
            .flatten()
            .and_then(|id| probe.get_node(id))
            .map_or((140.0, 26.0), |n| {
                let sz = n.final_layout().size;
                (sz.width.clamp(28.0, TOOLTIP_MAX_W), sz.height.clamp(22.0, 48.0))
            });
        let w_phys = (w_log * scale).ceil() as i32;
        let h_phys = (h_log * scale).ceil() as i32;
        let mut x = anchor.x + (10.0 * scale) as i32;
        let mut y = anchor.y + (20.0 * scale) as i32;
        // Keep the tooltip inside the current monitor bounds (falling back to the main window).
        let bounds = self
            .window
            .as_ref()
            .and_then(|w| w.current_monitor())
            .and_then(|mon| Some((mon.position()?, mon.current_video_mode()?.size())))
            .or_else(|| {
                self.window
                    .as_ref()
                    .map(|w| (client_origin_on_screen(&**w), self.win_size))
            });
        if let Some((mp, ms)) = bounds {
            let max_x = mp.x + ms.width as i32 - w_phys - 8;
            let max_y = mp.y + ms.height as i32 - h_phys - 8;
            if x > max_x {
                x = max_x.max(mp.x + 8);
            }
            if y > max_y {
                y = (anchor.y - h_phys - (8.0 * scale) as i32).max(mp.y + 8);
            }
        }
        let attrs = WindowAttributes::default()
            .with_title("Tooltip")
            .with_decorations(false)
            .with_resizable(false)
            .with_active(false)
            .with_window_level(WindowLevel::AlwaysOnTop)
            .with_surface_size(LogicalSize::new(w_log.ceil() as f64, h_log.ceil() as f64))
            .with_position(PhysicalPosition::new(x, y));
        let Ok(win_box) = event_loop.create_window(popup_window_style(attrs)) else {
            self.tooltip = None;
            return;
        };
        let window: Arc<dyn Window> = Arc::from(win_box);
        let _ = window.set_cursor_hittest(false);
        let size = window.surface_size();
        let win_scale = window.scale_factor() as f32;
        let (pw, ph) = (size.width.max(1), size.height.max(1));
        let vp = Viewport::new(pw, ph, win_scale, self.color_scheme);
        let mut doc = HtmlDocument::from_html(&html, self.doc_config(vp, None));
        doc.resolve(self.anim_time());
        let mut renderer = VelloCpuWindowRenderer::new();
        renderer.resume(Arc::new(Arc::clone(&window)), pw, ph, || {});
        renderer.complete_resume();
        renderer.set_size(pw, ph);
        window.request_redraw();
        if let Some(t) = &mut self.tooltip {
            t.window = Some(TooltipWindow {
                window,
                renderer,
                doc,
                size,
                scale: win_scale,
            });
        }
    }

    pub(super) fn redraw_tooltip(&mut self) {
        let anim_time = self.anim_time();
        let Some(w) = self.tooltip.as_mut().and_then(|t| t.window.as_mut()) else {
            return;
        };
        if !w.renderer.is_active() {
            return;
        }
        w.doc.resolve(anim_time);
        let (pw, ph, scale) = (w.size.width.max(1), w.size.height.max(1), w.scale as f64);
        let doc = &mut *w.doc;
        w.renderer.render(|scene| {
            paint_scene(scene, doc, scale, pw, ph, 0, 0);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use blitz_dom::DocumentConfig;
    use blitz_traits::shell::ColorScheme;

    #[test]
    fn finds_ancestor_title_and_ignores_empty_titles() {
        let html = r#"<!DOCTYPE html><html><body style="margin:0">
<div id="btn" title="뒤로 (Alt+←)" style="width:40px;height:40px"><span id="ico" style="display:block;width:20px;height:20px"></span></div>
<div id="empty" title="   " style="width:40px;height:40px"></div>
</body></html>"#;
        let mut doc = HtmlDocument::from_html(
            html,
            DocumentConfig {
                viewport: Some(Viewport::new(200, 200, 1.0, ColorScheme::Light)),
                style_threading: blitz_dom::StyleThreading::Sequential,
                ..Default::default()
            },
        );
        doc.resolve(0.0);
        assert_eq!(find_title_attr(&doc, 10.0, 10.0).as_deref(), Some("뒤로 (Alt+←)"));
        assert_eq!(find_title_attr(&doc, 10.0, 50.0), None);
    }
}
