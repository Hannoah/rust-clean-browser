//! The browser application: one winit window whose top strip is a Blitz-rendered UI document
//! ("chrome") and whose body is the active tab (a Blitz document, or a WebView in JS mode).
//!
//! - `navigation`: page loading, tabs, history, JS-mode WebView
//! - `actions`: UI `data-action` clicks and the async `AppEvent` queue
//! - `input`: keyboard shortcuts, pointer routing, frameless-window drag/resize
//! - `popup`: popup windows (bookmark folders, address-bar suggestions)
//! - `suggest`: address-bar autocomplete
//! - `bus`: Blitz/wry callback adapters that post `AppEvent`s

mod actions;
mod bus;
mod drag;
mod find;
mod helpers;
mod input;
mod launch;
mod navigation;
mod palette;
mod popup;
mod sidebar;
mod suggest;
mod tooltip;

pub(crate) fn open_system_url(url: &url::Url) -> bool {
    if url.scheme() != "https" {
        return false;
    }
    // The app can itself be the default browser. Google sign-in uses an external browser.
    #[cfg(target_os = "macos")]
    return std::process::Command::new("/usr/bin/open")
        .args(["-a", "Safari", url.as_str()])
        .spawn()
        .is_ok();
    #[cfg(target_os = "windows")]
    return helpers::open_default(std::path::Path::new(&format!("microsoft-edge:{}", url.as_str())));
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    helpers::open_default(std::path::Path::new(url.as_str()))
}

use crate::bookmarks::{BookmarkNode, BookmarkRootKind, BookmarkStore};
use crate::chrome_ui::{
    ChromeRenderState, DownloadItem, DownloadStatus, chrome_height, render_chrome_html, render_link_preview_html,
};
use crate::cleaner::{build_reader_html_with_options, extract_title};
use crate::events::{theme_to_color_scheme, winit_modifiers_to_kbt_modifiers};
use crate::favicon;
use crate::history::History;
use crate::memory::working_set_mb;
use crate::net::{CleanNetProvider, PersistentCookieJar};
use crate::page_cache::DiskPageCache;
use crate::prefs::{ThemePreference, UiPrefs};
use crate::tabs::{HtmlCache, Tab, short_title_for_url};
use bus::{AppBus, BrowserNavProvider, BrowserShellProvider, ChromeEventHandler};
use helpers::{ACTION_MOD, app_icon, arg_to_url, main_window_style, synthetic_key, wait_for_images};

use anyrender::{PaintScene, WindowRenderer};
use anyrender_vello_cpu::VelloCpuWindowRenderer;
use blitz_dom::{Document, DocumentConfig, EventDriver, FontContext, StyleThreading};
use blitz_html::HtmlDocument;
use blitz_paint::paint_scene;
use blitz_traits::events::{MouseEventButtons, UiEvent};
use blitz_traits::net::{AbortController, Request};
use blitz_traits::shell::{ColorScheme, ShellProvider, Viewport};
use keyboard_types::{Code, Key, Modifiers as KbtModifiers};
use kurbo::{Affine, Rect};
pub use launch::LaunchOptions;
use peniko::Fill;
use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};
use url::Url;
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalSize, PhysicalPosition, PhysicalSize};
use winit::event::{Modifiers, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoopProxy};
use winit::window::{ResizeDirection, Theme, Window, WindowAttributes, WindowId};
use wry::{WebContext, WebView};

#[derive(Debug)]
pub enum AppEvent {
    RedrawDoc {
        doc_id: usize,
    },
    PageLoaded {
        tab_id: u64,
        load_seq: u64,
        /// URL as requested (before redirects); also used as a disk-cache key.
        requested_url: String,
        /// False for form POST results, which must not be cached.
        cacheable: bool,
        final_url: String,
        clean_html: Arc<str>,
        is_spa_shell: bool,
        restore_scroll_y: Option<f64>,
    },
    PageLoadFailed {
        /// Plain GET (not a form POST): safe to retry the same URL in the JS engine.
        retry_in_js: bool,
        tab_id: u64,
        load_seq: u64,
        url: String,
        error: String,
    },
    Navigate {
        source_doc_id: usize,
        url: Url,
        /// Set for non-GET navigations (form POST).
        request: Option<Request>,
    },
    /// Page translation finished for the tab showing `source`.
    Translated {
        tab_id: u64,
        source: Arc<str>,
        tl: &'static str,
        result: Result<Arc<str>, String>,
    },
    /// Another launch (e.g. double-clicked .html file) forwarded a path/URL to this instance.
    OpenUrl(String),
    /// Another window's tab was dropped on this window's tab strip at screen x `screen_x`.
    AdoptTab {
        url: String,
        js_mode: bool,
        reader_mode: bool,
        zoom: f32,
        screen_x: i32,
    },
    /// The mouse button was released after this window followed the pointer (torn-off tab).
    WindowFollowEnded,
    WebViewTitleChanged {
        tab_id: u64,
        title: String,
    },
    WebViewPageLoad {
        tab_id: u64,
        url: String,
        finished: bool,
    },
    OpenInNewTab(String),
    /// A page's sized `window.open` popup: opens as a new browser window.
    OpenPopupWindow {
        url: String,
        size: Option<(u32, u32)>,
    },
    /// A popup over the rate limit: the toolbar asks before opening it.
    PopupBlocked(String),
    /// Ctrl+wheel / zoom key inside a JS-mode page (WebView2 zoom hotkeys are off so the tab zoom stays authoritative).
    ZoomBy(f32),
    /// Raw `deltaY` of a Ctrl+wheel in a page (CSS px: Chromium divides it by the current zoom, 100 per notch at 100%).
    ZoomWheelPx(f32),
    ZoomReset,
    Reload {
        hard: bool,
    },
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    WebViewShortcut {
        code: winit::keyboard::KeyCode,
        shift: bool,
    },
    /// A download started in WebView2 (recorded immediately in the Downloads UI).
    DownloadStarted {
        url: String,
        path: std::path::PathBuf,
    },
    /// A dangerous executable/script download was blocked by policy.
    DownloadBlocked {
        url: String,
        filename: String,
    },
    /// A download finished (succeeded or failed).
    DownloadDone {
        url: String,
        path: Option<std::path::PathBuf>,
        success: bool,
    },
    /// A queued favicon fetch finished.
    Favicon {
        id: u64,
        next: favicon::Next,
    },
    /// Rasterized PNG `data:` URI captured directly from a JS-mode WebView2 canvas.
    WebViewFavicon {
        page_url: String,
        data_url: String,
    },
    /// `<link>`s of the page shown in the JS-mode WebView (fallback when canvas capture fails).
    WebViewIcons {
        page_url: String,
        links: Vec<favicon::Link>,
    },
    /// A file dropped on a JS-mode page that the page did not take (`CHAT_DROP_SCRIPT`).
    ChatDroppedFile {
        tab_id: u64,
        name: String,
        b64: String,
    },
    /// A JS-mode page started/stopped using camera, mic or audible media (`MEDIA_SCRIPT`).
    WebViewMedia {
        tab_id: u64,
        active: bool,
    },
    /// A JS-mode page answered `translate::WEB_TOGGLE_JS` (JSON: `"restored"` or its texts).
    WebTranslateTexts {
        tab_id: u64,
        json: String,
    },
    /// Incremental `MutationObserver` batch while a JS-mode page is actively translated.
    WebTranslateMore {
        tab_id: u64,
        json: String,
    },
    /// Translation of a JS-mode page's texts finished.
    WebTranslated {
        tab_id: u64,
        tl: &'static str,
        incremental: bool,
        result: Result<Vec<String>, String>,
    },
    /// "Translate" picked in a JS-mode page's right-click menu (`helpers::add_translate_menu`
    /// on Windows, `with_context_menu_item` on macOS).
    #[cfg_attr(not(any(target_os = "windows", target_os = "macos")), allow(dead_code))]
    TranslateTab {
        tab_id: u64,
    },
    /// WebView2 says a page element entered/left fullscreen (`helpers::watch_fullscreen`).
    /// ponytail: Windows only; macOS (WKWebView element fullscreen) never sends it yet.
    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
    WebViewFullscreen {
        tab_id: u64,
        on: bool,
    },
    ChromeAction(String),
    SidebarAction(String),
    ChatPageContext {
        req_id: u64,
        prompt: String,
        page: Option<crate::chat::PageContext>,
    },
    /// Active JS tab had empty `innerText` and reported `application/pdf` (`contentType`/`<embed>`).
    ChatPdfDetected {
        req_id: u64,
        prompt: String,
        title: String,
        url: String,
    },
    AgentPdfSnapshot {
        req_id: u64,
        title: String,
        url: String,
        extracted: String,
    },
    ChatFinished {
        req_id: u64,
        provider_label: String,
        result: Result<String, String>,
    },
    CliLoginFinished {
        provider: crate::chat::ChatProvider,
        result: Result<bool, String>,
    },
    /// Automatic (daily) or manual update check finished: `Ok(Some(_))` carries a
    /// newer release, `Ok(None)` means already current, `Err` is the failure.
    UpdateCheckDone {
        manual: bool,
        outcome: Result<Option<crate::update::UpdateInfo>, String>,
    },
    /// Update preparation finished: `Ok(path)` is ready to launch, `Err` failed.
    UpdateDownloadDone(Result<std::path::PathBuf, String>),
    BookmarkLoginDone(Result<crate::bookmark_sync::Session, String>),
    BookmarkSyncDone {
        sent: serde_json::Value,
        result: Result<crate::bookmark_sync::Outcome, String>,
        manual: bool,
    },
    /// API connection test finished for `provider`: live end-to-end result.
    ApiTestDone {
        provider: String,
        ok: bool,
        detail: String,
    },
    /// One streamed text delta from an in-flight API reply. The matching in-flight
    /// request appends it to a pending assistant message; the final `ChatFinished`
    /// replaces that draft with the authoritative full text.
    ChatStreamChunk {
        req_id: u64,
        provider_label: String,
        delta: String,
    },
    AgentStepReady {
        req_id: u64,
    },
    AgentLoadSettled {
        req_id: u64,
        wait_gen: u64,
    },
    AgentWaitCheck {
        req_id: u64,
        wait_gen: u64,
        found: bool,
    },
    AgentActionDone {
        req_id: u64,
        ok: bool,
        summary: String,
        need_delay_ms: u64,
    },
    AgentExtractDone {
        req_id: u64,
        ok: bool,
        summary: String,
        extracted: String,
        copy: bool,
    },
    AgyModelsLoaded(Vec<crate::chat::ModelOption>),
    /// Conversation summary for 대화 압축 (`Ok` = summary text).
    ChatCompactDone(Result<String, String>),
    /// What the agent is doing for request `req_id` (tool started/finished, reply text started).
    ChatProgress {
        req_id: u64,
        progress: crate::chat::Progress,
    },
    /// Once a second while `req_id` runs: refresh the "생각 중 (Ns)…" line.
    ChatLiveTick(u64),
    /// An agent data tool's page script is still working (`{pending:true}`): poll again.
    AgentToolPending {
        req_id: u64,
        js: String,
        desc: String,
        deadline: std::time::Instant,
    },
    AgentToolRerun {
        req_id: u64,
        js: String,
        desc: String,
        deadline: std::time::Instant,
    },
    /// Model listing from the active API endpoint (`Err` = could not list; presets are shown).
    ApiModelsLoaded {
        provider: crate::chat::ChatProvider,
        result: Result<Vec<crate::chat::ModelOption>, String>,
    },
    /// Typing-effect frame for the newest assistant reply (`reveal_gen`).
    ChatRevealTick(u64),
    /// Guards `evaluate_script_with_callback` against silent WebView detachment/tab switches.
    ChatScriptTimeout {
        req_id: u64,
        script_seq: u64,
    },
    /// Re-render the chrome (end of a timed animation such as the progress bar's finish sweep).
    RefreshChrome,
    /// Tool call forwarded from the local MCP bridge (`rust-browser --mcp`).
    McpCall {
        tool: String,
        args: serde_json::Value,
        reply: std::sync::mpsc::Sender<crate::mcp::McpReply>,
    },
    OpenBookmarkPopup {
        key: String,
        root: BookmarkRootKind,
        path: Vec<usize>,
        index_offset: usize,
        title: String,
    },
    OpenBookmarkEditor {
        spec: String,
        add_folder: bool,
    },
    PopupAction {
        action: String,
        new_tab: bool,
    },
}

pub(super) struct BookmarkDrag {
    pub src_spec: String,
    pub title: String,
    pub start_pos: PhysicalPosition<f64>,
    pub active: bool,
    pub hover_folder: Option<String>,
    /// Bookmarks-bar slot under the pointer (reorder); takes precedence over `hover_folder`.
    pub gap: Option<usize>,
    /// When the pointer settled on `hover_folder` (hovering a while opens it).
    pub hover_since: Option<Instant>,
    /// Spec of the folder row hovered inside the open bookmark popup.
    pub popup_row: Option<String>,
    /// The label window could not be created; don't retry on every move of this drag.
    pub ghost_failed: bool,
}

pub(super) struct TabDrag {
    pub tab_id: u64,
    pub start_pos: PhysicalPosition<f64>,
    pub active: bool,
    /// True while dragged outside the tab strip (not over a bookmark folder) to open in a new window.
    pub detaching: bool,
    /// Pointer x minus the tab's left edge at press (logical px), so the tab slides with the grip.
    pub grab_dx: f32,
    /// Pointer is in the tab strip: the tab slides with it (reorder).
    pub in_strip: bool,
}

pub(super) struct ClosedTab {
    pub url: String,
    pub js_mode: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum UiRegion {
    Chrome,
    Content,
    Sidebar,
}

pub struct BrowserApp {
    #[cfg(target_os = "macos")]
    _app_delegate: Option<objc2::rc::Retained<crate::macos_open::AppDelegate>>,
    window: Option<Arc<dyn Window>>,
    renderer: VelloCpuWindowRenderer,
    bus: AppBus,
    rx: Receiver<AppEvent>,

    shared_font_ctx: FontContext,
    net_provider: Arc<CleanNetProvider>,
    nav_provider: Arc<BrowserNavProvider>,
    shell_provider: Option<Arc<dyn ShellProvider>>,

    chrome_doc: HtmlDocument,
    tabs: Vec<Tab>,
    tab_groups: Vec<crate::tabs::TabGroup>,
    next_group_id: u64,
    active_tab: usize,
    next_tab_id: u64,
    bookmarks: BookmarkStore,
    reading_list: crate::reading_list::ReadingList,
    bookmark_sync_lock: Option<std::fs::File>,
    bookmark_sync_due: Option<Instant>,
    history: History,
    /// Last URL-bar text the suggestion dropdown was built for.
    suggest_query: String,
    html_cache: HtmlCache,
    page_cache: DiskPageCache,
    /// Pending favicon downloads, fetched concurrently (up to `MAX_FAVICON_INFLIGHT`).
    favicon_queue: VecDeque<favicon::Job>,
    favicon_inflight: std::collections::HashMap<u64, AbortController>,
    next_favicon_id: u64,

    win_size: PhysicalSize<u32>,
    hidpi_scale: f32,
    os_color_scheme: ColorScheme,
    color_scheme: ColorScheme,
    prefs: UiPrefs,
    pointer_pos: PhysicalPosition<f64>,
    pointer_region: Option<UiRegion>,
    buttons: MouseEventButtons,
    keyboard_modifiers: Modifiers,
    /// Fractional zoom from Ctrl+wheel not yet applied (set_zoom snaps to 0.1).
    zoom_wheel_acc: f32,
    focus_region: UiRegion,
    start_instant: Instant,
    status_note: Option<String>,
    status_note_until: Option<Instant>,
    hover_link_url: Option<String>,
    link_preview_doc: Option<(HtmlDocument, u32)>,
    web_context: Option<WebContext>,
    active_webview: Option<WebView>,
    /// Up to 5 background JS-mode WebViews kept alive (oldest first, MRU last; hidden + suspended).
    parked_webviews: VecDeque<(u64, WebView)>,
    /// Clean-mode tabs (ids, oldest first) whose document is kept alive in the background so
    /// switching back shows the page exactly as left. See `KEPT_CLEAN_DOCS`.
    kept_docs: VecDeque<u64>,
    popup: Option<popup::Popup>,
    /// Right-click context menu layered over an open bookmark folder popup so the list stays open.
    context_popup: Option<popup::Popup>,
    recently_closed_popup: Option<(String, Instant)>,
    last_chrome_click_x_logical: f32,
    /// Last chrome HTML; identical rebuilds are skipped (no re-parse / re-style).
    last_chrome_html: String,
    /// Recently closed tabs (`Ctrl+Shift+T`), newest last.
    closed_tabs: Vec<ClosedTab>,
    last_titlebar_press: Option<Instant>,
    resize_hover: Option<ResizeDirection>,
    maximized: bool,
    /// A page element (e.g. a YouTube player) is fullscreen: the window is borderless
    /// fullscreen and the active WebView covers all of it.
    page_fullscreen: bool,
    /// User-toggled browser fullscreen (`Cmd+Ctrl+F` / `F11`), distinct from video fullscreen.
    user_fullscreen: bool,
    /// Isolated private window (`--incognito`): no history/cookies/session/cache/chat persistence.
    incognito: bool,
    /// Brief check-icon feedback in the omnibox after clicking copy-URL.
    url_copied_until: Option<Instant>,
    /// Last time `status_note` changed (one-shot slide-in animation).
    toast_at: Option<Instant>,
    /// Target timestamp for the next animation frame (~60 FPS cap when chrome/content animates).
    next_anim_frame: Option<Instant>,
    /// Active mouse drag of a bookmark or tab onto a bookmark folder.
    bm_drag: Option<BookmarkDrag>,
    /// Active horizontal drag of a tab on the tab strip to reorder tabs.
    tab_drag: Option<TabDrag>,
    /// PDFs opened in the pdf.js annotator (see `pdfjs.rs`).
    pdf_sources: Arc<crate::pdfjs::PdfSources>,
    /// Set when clicking an unfocused `#url-bar`, so a click without drag selects all text on release.
    url_bar_select_all_on_click: Option<PhysicalPosition<f64>>,
    /// Timestamp of the last click-to-select-all on `#url-bar` so an immediate 2nd click places
    /// the caret cleanly instead of triggering blitz-dom's 500ms double-click word selection.
    url_bar_just_selected_all: Option<Instant>,
    /// Recent downloads (newest first), shown in the toolbar Downloads popup.
    downloads: Vec<DownloadItem>,
    next_download_id: u64,
    /// Completed downloads since the user last opened the Downloads popup.
    unseen_downloads: usize,
    /// Requested initial position (physical px) when launched via tab tear-off (`--pos`).
    initial_position: Option<PhysicalPosition<i32>>,
    /// Requested initial surface size (logical px) when launched via tab tear-off (`--size`).
    initial_size: Option<LogicalSize<f64>>,

    /// Shown for the active tab only; `sidebar_tabs` remembers which tabs have it open.
    sidebar_open: bool,
    sidebar_tabs: std::collections::HashSet<u64>,
    /// Files picked or pasted into the chat box, sent with the next message.
    chat_attachments: Vec<crate::chat::Attachment>,
    /// Images of the last sent message (re-sent on 다시 생성).
    chat_turn_images: Vec<String>,
    sidebar_doc: Option<HtmlDocument>,
    last_sidebar_html: String,
    sidebar_drag: bool,
    /// Tracks a button `PointerDown` inside the sidebar so minor jitter / `:active` layout shifts
    /// cannot silently drop the click on `PointerUp`.
    sidebar_pressed_action: Option<(String, PhysicalPosition<f64>)>,
    sidebar_code_blocks: Vec<String>,
    sidebar_picker: crate::chrome_ui::SidebarPicker,
    agy_models: Vec<crate::chat::ModelOption>,
    agy_models_loading: bool,
    agy_models_fetched: bool,
    /// Last model listing per API provider + whether a fetch is running.
    api_models: std::collections::HashMap<crate::chat::ChatProvider, Result<Vec<crate::chat::ModelOption>, String>>,
    api_models_loading: bool,
    chat_config: crate::chat::ChatConfig,
    chat_cli_avail: crate::chat::CliAvailability,
    chat_messages: Vec<crate::chat::ChatMessage>,
    chat_show_settings: bool,
    chat_settings_advanced: bool,
    chat_req_seq: u64,
    chat_inflight: Option<(u64, Arc<std::sync::atomic::AtomicBool>, tokio::task::AbortHandle)>,
    agent_run: Option<sidebar::AgentRun>,
    /// Saved conversations, loaded the first time the sidebar opens.
    chat_history: Option<crate::chat::ChatHistory>,
    /// History id of the conversation on screen (`None` until its first message is saved).
    chat_session_id: Option<u64>,
    /// 대화 압축 in flight: `(session id, message count)` when it started, so a summary
    /// never lands in a conversation that was cleared or switched meanwhile.
    chat_compacting: Option<(Option<u64>, usize)>,
    /// Status of the request in flight (live line + steps), see `sidebar::live`.
    chat_live: Option<sidebar::LiveActivity>,
    /// Replies whose "도구 N개 사용" card list is expanded (message indices).
    chat_activity_open: std::collections::HashSet<usize>,
    /// Tab whose conversation `chat_messages` currently holds; other tabs' conversations wait
    /// in `tab_chats` (see `sync_chat_to_active_tab`).
    chat_tab_id: u64,
    tab_chats: std::collections::HashMap<u64, sidebar::TabChat>,
    chat_show_history: bool,
    /// `(message index, chars shown)` while a reply is typing out.
    chat_reveal: Option<(usize, usize)>,
    chat_reveal_gen: u64,
    /// In-flight request whose API reply is streaming chunk by chunk into the last
    /// assistant message (`None` once `ChatFinished` replaces it with final text).
    chat_stream_req: Option<u64>,
    chat_script_seq: u64,
    sidebar_dirty: bool,
    sidebar_dirty_scroll: bool,
    /// Next sidebar rebuild ignores the settings inputs' drafts (a chip changed the value).
    sidebar_reset_drafts: bool,
    chat_input_lines: usize,
    /// Newer release found by the update check (toolbar pill offers one-click install).
    update_info: Option<crate::update::UpdateInfo>,
    /// Last popup blocked by the rate limit; the toolbar offers to open it.
    blocked_popup: Option<String>,
    /// `prefs.popup_hosts`, shared with the WebViews' new-window handlers.
    popup_hosts: Arc<std::sync::Mutex<std::collections::BTreeSet<String>>>,
    /// An update check or installer download is running.
    update_busy: bool,
    /// Last API connection test result: `(provider id, ok, summary)`.
    api_conn: Option<(String, bool, String)>,
    /// An API connection test is running.
    api_test_busy: bool,

    // ── Motion bookkeeping (entrance animations survive HTML rebuilds via negative delays) ──
    /// Highest tab id already shown; ids above it are new tabs that get an entrance animation.
    seen_tab_id: Option<u64>,
    fresh_tabs: Vec<(u64, Instant)>,
    /// Tab id that was loading at the last chrome render, to catch the moment it finishes.
    loading_tab_seen: Option<u64>,
    progress_done_at: Option<Instant>,
    /// Placeholder painted while a Clean-mode page loads into an empty content area, with the
    /// `chrome_ui::page_skeleton_key` of the URL it was built for.
    skeleton_doc: Option<(u64, HtmlDocument)>,
    /// Static skeleton painted under a WebView about to appear (see `paint_under_webview`).
    skeleton_static: Option<(u64, HtmlDocument)>,
    /// Set only while `paint_under_webview` renders its one frame.
    prepaint_skeleton: bool,
    sidebar_opened_at: Option<Instant>,
    chat_seen_len: usize,
    chat_msg_added: Option<(usize, Instant)>,
    sidebar_panel_key: u8,
    sidebar_panel_at: Option<Instant>,
    /// Wheel-notch / keyboard scroll currently gliding (Clean-mode pages and the sidebar).
    smooth_scroll: Option<input::SmoothScroll>,
    /// Shared `(offset_x, offset_y, scale)` transform applied to IME candidate cursor updates.
    ime_transform: Arc<std::sync::Mutex<(f32, f32, f32)>>,
    cached_ram_mb: f64,
    cached_ram_at: Option<Instant>,
    chrome_motion_timer_armed: bool,
    /// Launched with `--popup`: minimal chrome, no tabs/toolbar/bookmarks bar.
    popup_window: bool,
    /// `--follow` grab offset, consumed when the window is created.
    follow_grab: Option<(i32, i32)>,
    /// Floating label window shown while a bookmark is dragged.
    drag_ghost: Option<drag::DragGhost>,
    /// Floating HTML `title` tooltip window shown after hovering an element.
    tooltip: Option<tooltip::TooltipState>,
    /// Content hash of the last persisted session snapshot (avoids redundant disk writes).
    last_session_hash: u64,
    geometry_save_due: Option<Instant>,
}

const FRESH_TAB_MS: u64 = 130;
const PROGRESS_DONE_MS: u64 = 220;

impl BrowserApp {
    pub fn new(
        winit_proxy: EventLoopProxy,
        launch: LaunchOptions,
        bookmarks: std::thread::JoinHandle<BookmarkStore>,
        ask_first_run: bool,
    ) -> Self {
        let (tx, rx) = channel();
        let bus = AppBus { tx, winit_proxy };
        // Secondary windows launched via `--new-window` keep the primary instance as the single-instance target.
        // Incognito windows never join single-instance, window-adopt, or MCP bridges.
        if !launch.new_window && !launch.incognito {
            let forwarded = bus.clone();
            crate::single::listen(move |u| forwarded.send(AppEvent::OpenUrl(u)));
        }
        if !launch.popup && !launch.incognito {
            let adopt = bus.clone();
            crate::single::listen_window(move |msg| {
                if let Some(ev) = drag::parse_adopt_msg(&msg) {
                    adopt.send(ev);
                }
            });
        }
        // Opened files and links: same route as a second launch (the primary window takes them),
        // or a tab here when no primary is listening.
        #[cfg(target_os = "macos")]
        let app_delegate = {
            let opened = bus.clone();
            crate::macos_open::install(move |arg| {
                if !crate::single::forward(&arg) {
                    opened.send(AppEvent::OpenUrl(arg));
                }
            })
        };
        let initial_prefs = crate::prefs::UiPrefs::load();
        if !launch.new_window && !launch.popup && !launch.incognito && initial_prefs.mcp_enabled {
            let mcp_bus = bus.clone();
            crate::mcp::start(move |tool, args, reply| {
                mcp_bus.send(AppEvent::McpCall { tool, args, reply });
            });
        }
        let shared_font_ctx = FontContext::default();
        let cookie_jar = Arc::new(PersistentCookieJar::load(if launch.incognito {
            None
        } else {
            crate::bookmarks::app_data_dir().map(|p| p.join("cookies.json"))
        }));
        let net_provider = Arc::new(CleanNetProvider::new(Some(Arc::new(bus.clone())), cookie_jar));
        let nav_provider = Arc::new(BrowserNavProvider { bus: bus.clone() });
        let bookmarks = bookmarks.join().unwrap_or_default();
        let reading_list = if launch.incognito {
            crate::reading_list::ReadingList::load(None)
        } else {
            crate::reading_list::ReadingList::load_default()
        };

        let prefs = UiPrefs::load();
        let mut init_pos = launch.position;
        let mut init_size = launch.size;
        let mut restored_win: Option<crate::session::SavedWindow> = None;
        if !launch.popup && !launch.incognito && (!launch.new_window || launch.restore_window.is_some()) {
            match crate::session::restore_window(launch.restore_window) {
                Ok((saved, count)) => {
                    restored_win = saved;
                    if launch.restore_window.is_none()
                        && let Ok(exe) = std::env::current_exe()
                    {
                        for idx in 1..count {
                            let _ = std::process::Command::new(&exe)
                                .args(["--new-window", "--restore-window", &idx.to_string()])
                                .spawn();
                        }
                    }
                }
                Err(err) => eprintln!("Session restore failed: {err}"),
            }
        }

        let (initial_tabs, initial_active_tab, next_tab_id, initial_groups, next_group_id) = if let Some(saved) =
            restored_win
            && !saved.tabs.is_empty()
        {
            if init_pos.is_none() {
                init_pos = saved.position;
            }
            if init_size.is_none() {
                init_size = saved.size;
            }
            let groups: Vec<crate::tabs::TabGroup> = saved
                .tab_groups
                .into_iter()
                .map(|g| crate::tabs::TabGroup {
                    id: g.id,
                    name: g.name,
                    color: g.color,
                    collapsed: g.collapsed,
                })
                .collect();
            let next_gid = groups.iter().map(|g| g.id).max().unwrap_or(0) + 1;
            let mut next_id = 1u64;
            let mut built_tabs = Vec::with_capacity(saved.tabs.len() + 1);
            for t in saved.tabs {
                let mut tab = Tab::new(next_id, t.url);
                next_id += 1;
                if !t.title.trim().is_empty() {
                    tab.title = t.title;
                }
                if !tab.url.starts_with("rust://") {
                    tab.js_mode = t.js_mode;
                    tab.reader_mode = t.reader_mode && !t.js_mode;
                }
                tab.zoom = if t.zoom.is_finite() {
                    ((t.zoom * 10.0).round() / 10.0).clamp(0.3, 3.0)
                } else {
                    1.0
                };
                tab.pinned = t.pinned;
                if !tab.pinned && t.group_id.is_some_and(|gid| groups.iter().any(|g| g.id == gid)) {
                    tab.group_id = t.group_id;
                }
                built_tabs.push(tab);
            }
            let mut active = saved.active_tab.min(built_tabs.len() - 1);
            if let Some(u) = launch.initial_url {
                let mut extra = Tab::new(next_id, arg_to_url(&u));
                next_id += 1;
                if !extra.url.starts_with("rust://") {
                    extra.js_mode = launch.js_mode;
                    extra.reader_mode = launch.reader_mode && !launch.js_mode;
                }
                if let Some(z) = launch.zoom {
                    extra.zoom = ((z * 10.0).round() / 10.0).clamp(0.3, 3.0);
                }
                built_tabs.push(extra);
                active = built_tabs.len() - 1;
            }
            (built_tabs, active, next_id, groups, next_gid)
        } else {
            let start_url = launch
                .initial_url
                // Local files (e.g. opened via the .html file association) become file:// URLs.
                .map(|u| arg_to_url(&u))
                .unwrap_or_else(|| {
                    // First run with importable browsers around: ask on a welcome page
                    // instead of silently copying anything.
                    if !launch.incognito
                        && ask_first_run
                        && !prefs.onboarded
                        && !crate::bookmarks::available_browser_sources().is_empty()
                    {
                        "rust://welcome".to_string()
                    } else {
                        "rust://home".to_string()
                    }
                });
            let mut first_tab = Tab::new(1, start_url);
            if !first_tab.url.starts_with("rust://") {
                first_tab.js_mode = launch.js_mode;
                first_tab.reader_mode = launch.reader_mode && !launch.js_mode;
            }
            if let Some(z) = launch.zoom {
                first_tab.zoom = ((z * 10.0).round() / 10.0).clamp(0.3, 3.0);
            }
            (vec![first_tab], 0, 2, Vec::new(), 1)
        };

        let chrome_doc = HtmlDocument::from_html(
            "<html></html>",
            DocumentConfig {
                font_ctx: Some(shared_font_ctx.clone()),
                style_threading: StyleThreading::Sequential,
                ..Default::default()
            },
        );

        let chat_cli_avail = crate::chat::CliAvailability::detect();
        let chat_config = crate::chat::ChatConfig::load_with_avail(chat_cli_avail);
        let initial_scheme = match prefs.theme {
            ThemePreference::Dark => ColorScheme::Dark,
            _ => ColorScheme::Light,
        };
        let mut app = Self {
            #[cfg(target_os = "macos")]
            _app_delegate: app_delegate,
            pdf_sources: Arc::default(),
            window: None,
            renderer: VelloCpuWindowRenderer::new(),
            bus,
            rx,
            shared_font_ctx,
            net_provider,
            nav_provider,
            shell_provider: None,
            chrome_doc,
            tabs: initial_tabs,
            tab_groups: initial_groups,
            next_group_id,
            active_tab: initial_active_tab,
            next_tab_id,
            bookmarks,
            reading_list,
            bookmark_sync_lock: None,
            bookmark_sync_due: if launch.incognito {
                None
            } else {
                crate::bookmark_sync::load()
                    .filter(|s| !s.token.is_empty())
                    .map(|_| Instant::now())
            },
            history: History::load(if launch.incognito {
                None
            } else {
                crate::bookmarks::app_data_dir().map(|p| p.join("history.json"))
            }),
            suggest_query: String::new(),
            html_cache: HtmlCache::new(8, 2 * 1024 * 1024),
            page_cache: DiskPageCache::new(if launch.incognito {
                None
            } else {
                crate::bookmarks::app_data_dir().map(|p| p.join("pages"))
            }),
            favicon_queue: VecDeque::new(),
            favicon_inflight: std::collections::HashMap::new(),
            next_favicon_id: 1,
            win_size: PhysicalSize::new(1280, 820),
            hidpi_scale: 1.0,
            os_color_scheme: ColorScheme::Light,
            color_scheme: initial_scheme,
            popup_hosts: Arc::new(std::sync::Mutex::new(prefs.popup_hosts.clone())),
            prefs,
            pointer_pos: PhysicalPosition::new(0.0, 0.0),
            pointer_region: None,
            buttons: MouseEventButtons::None,
            keyboard_modifiers: Modifiers::default(),
            zoom_wheel_acc: 0.0,
            focus_region: UiRegion::Content,
            start_instant: Instant::now(),
            status_note: None,
            status_note_until: None,
            hover_link_url: None,
            link_preview_doc: None,
            web_context: None,
            active_webview: None,
            parked_webviews: VecDeque::new(),
            kept_docs: VecDeque::new(),
            popup: None,
            context_popup: None,
            recently_closed_popup: None,
            last_chrome_click_x_logical: 24.0,
            last_chrome_html: String::new(),
            closed_tabs: Vec::new(),
            last_titlebar_press: None,
            resize_hover: None,
            maximized: false,
            page_fullscreen: false,
            user_fullscreen: false,
            incognito: launch.incognito,
            url_copied_until: None,
            toast_at: None,
            next_anim_frame: None,
            bm_drag: None,
            tab_drag: None,
            url_bar_select_all_on_click: None,
            url_bar_just_selected_all: None,
            downloads: Vec::new(),
            next_download_id: 1,
            unseen_downloads: 0,
            popup_window: launch.popup,
            follow_grab: launch.follow,
            drag_ghost: None,
            tooltip: None,
            last_session_hash: 0,
            geometry_save_due: None,
            initial_position: init_pos.map(|(x, y)| PhysicalPosition::new(x, y)),
            initial_size: init_size.map(|(w, h)| LogicalSize::new(w as f64, h as f64)),
            sidebar_open: false,
            sidebar_tabs: std::collections::HashSet::new(),
            chat_attachments: Vec::new(),
            chat_turn_images: Vec::new(),
            sidebar_doc: None,
            last_sidebar_html: String::new(),
            sidebar_drag: false,
            sidebar_pressed_action: None,
            sidebar_code_blocks: Vec::new(),
            sidebar_picker: crate::chrome_ui::SidebarPicker::None,
            agy_models: Vec::new(),
            agy_models_loading: false,
            agy_models_fetched: false,
            api_models: std::collections::HashMap::new(),
            api_models_loading: false,
            chat_config,
            chat_cli_avail,
            chat_messages: Vec::new(),
            chat_show_settings: false,
            chat_settings_advanced: false,
            chat_req_seq: 0,
            chat_inflight: None,
            agent_run: None,
            chat_history: None,
            chat_session_id: None,
            chat_compacting: None,
            chat_live: None,
            chat_activity_open: std::collections::HashSet::new(),
            chat_tab_id: u64::MAX,
            tab_chats: std::collections::HashMap::new(),
            chat_show_history: false,
            chat_reveal: None,
            chat_reveal_gen: 0,
            chat_stream_req: None,
            chat_script_seq: 0,
            sidebar_dirty: false,
            sidebar_dirty_scroll: false,
            sidebar_reset_drafts: false,
            chat_input_lines: 1,
            update_info: None,
            blocked_popup: None,
            update_busy: false,
            api_conn: None,
            api_test_busy: false,
            seen_tab_id: None,
            fresh_tabs: Vec::new(),
            loading_tab_seen: None,
            progress_done_at: None,
            skeleton_doc: None,
            skeleton_static: None,
            prepaint_skeleton: false,
            sidebar_opened_at: None,
            chat_seen_len: 0,
            chat_msg_added: None,
            sidebar_panel_key: 0,
            sidebar_panel_at: None,
            smooth_scroll: None,
            ime_transform: Arc::new(std::sync::Mutex::new((0.0, 0.0, 1.0))),
            cached_ram_mb: 0.0,
            cached_ram_at: None,
            chrome_motion_timer_armed: false,
        };

        app.load_active_tab(false, None);
        app
    }

    fn anim_time(&self) -> f64 {
        self.start_instant.elapsed().as_secs_f64()
    }

    fn mods(&self) -> KbtModifiers {
        winit_modifiers_to_kbt_modifiers(self.keyboard_modifiers.state())
    }

    fn ensure_active_valid(&mut self) {
        if self.tabs.is_empty() {
            self.tabs.push(Tab::new(self.next_tab_id, "rust://home".to_string()));
            self.next_tab_id += 1;
            self.active_tab = 0;
        } else if self.active_tab >= self.tabs.len() {
            self.active_tab = self.tabs.len() - 1;
        }
    }

    pub(super) fn chrome_height(&self) -> u32 {
        if self.popup_window {
            crate::chrome_ui::POPUP_CHROME_HEIGHT
        } else {
            chrome_height(self.prefs.show_bookmarks_bar)
        }
    }

    fn chrome_phys_height(&self) -> u32 {
        ((self.chrome_height() as f32) * self.hidpi_scale).round() as u32
    }

    fn effective_color_scheme(&self) -> ColorScheme {
        match self.prefs.theme {
            ThemePreference::System => self.os_color_scheme,
            ThemePreference::Light => ColorScheme::Light,
            ThemePreference::Dark => ColorScheme::Dark,
        }
    }

    pub(super) fn apply_effective_color_scheme(&mut self) {
        self.color_scheme = self.effective_color_scheme();
        self.ensure_active_valid();
        let tab = &self.tabs[self.active_tab];
        if tab.url.starts_with("rust://") {
            let scroll = self.current_scroll_y();
            self.load_active_tab(false, Some(scroll));
        } else if tab.reader_mode
            && let Some(raw) = tab.shown_html()
        {
            let url = tab.url.clone();
            let scroll = self.current_scroll_y();
            self.apply_html_to_tab(self.active_tab, url, raw, Some(scroll));
        }
        self.skeleton_doc = None;
        self.skeleton_static = None;
        self.sync_viewports();
        self.rebuild_chrome();
        self.last_sidebar_html.clear();
        self.rebuild_sidebar(false);
        self.refresh_popup();
    }

    pub(super) fn set_language(&mut self, lang: crate::i18n::Lang) {
        crate::i18n::set(lang);
        self.prefs.language = Some(lang);
        self.prefs.save();
        self.set_status_note(lang.native_name());
        // Re-renders built-in pages, chrome, sidebar and popups in the new language.
        self.apply_effective_color_scheme();
    }

    pub(super) fn set_theme(&mut self, theme: ThemePreference) {
        self.prefs.theme = theme;
        self.prefs.save();
        self.set_status_note(&tr!("테마: {name}", name = self.prefs.theme.label()));
        self.apply_effective_color_scheme();
    }

    pub(super) fn cycle_theme(&mut self) {
        self.set_theme(self.prefs.theme.next());
    }

    pub(super) fn toggle_bookmarks_bar(&mut self) {
        self.prefs.show_bookmarks_bar = !self.prefs.show_bookmarks_bar;
        self.prefs.save();
        self.set_status_note(if self.prefs.show_bookmarks_bar {
            tr!("북마크 바 표시")
        } else {
            tr!("북마크 바 숨김")
        });
        self.sync_viewports();
        self.rebuild_chrome();
    }

    pub(super) fn set_status_note(&mut self, msg: &str) {
        let now = Instant::now();
        self.status_note = Some(msg.to_string());
        self.status_note_until = Some(now + Duration::from_millis(2800));
        self.toast_at = Some(now);
    }

    pub(super) fn set_hover_link(&mut self, next: Option<String>) {
        if self.hover_link_url == next {
            return;
        }
        self.hover_link_url = next.clone();
        self.link_preview_doc = next.map(|url| {
            let char_w = (url.chars().count().min(72) as u32) * 7 + 138;
            let max_w = ((self.win_size.width as f32 / self.hidpi_scale.max(1.0)) * 0.65) as u32;
            let w = char_w.clamp(190, max_w.max(220));
            let h = 36u32;
            let phys_w = ((w as f32) * self.hidpi_scale).round().max(1.0) as u32;
            let phys_h = ((h as f32) * self.hidpi_scale).round().max(1.0) as u32;
            let vp = Viewport::new(phys_w, phys_h, self.hidpi_scale, self.color_scheme);
            let html = render_link_preview_html(&url);
            let doc = HtmlDocument::from_html(&html, self.doc_config(vp, None));
            (doc, w)
        });
        self.request_redraw();
    }

    /// New tabs and the progress bar's finish sweep, as ages for `ChromeMotion`.
    fn chrome_motion(&mut self) -> crate::chrome_ui::ChromeMotion {
        let now = Instant::now();
        let age = |t: Instant| now.saturating_duration_since(t).as_millis() as u64;
        let max_id = self.tabs.iter().map(|t| t.id).max();
        if let (Some(seen), Some(max_id)) = (self.seen_tab_id, max_id) {
            for t in self.tabs.iter().filter(|t| t.id > seen) {
                self.fresh_tabs.push((t.id, now));
            }
            self.seen_tab_id = Some(seen.max(max_id));
        } else {
            // First render: every tab is new (launch / torn-off window).
            self.fresh_tabs = self.tabs.iter().map(|t| (t.id, now)).collect();
            self.seen_tab_id = max_id;
        }
        self.fresh_tabs.retain(|(_, t)| age(*t) < FRESH_TAB_MS);

        let active = &self.tabs[self.active_tab];
        if active.is_loading {
            self.loading_tab_seen = Some(active.id);
            self.progress_done_at = None;
        } else if self.loading_tab_seen.take() == Some(active.id) {
            self.progress_done_at = Some(now);
        }
        let progress_done_ms = self.progress_done_at.map(age).filter(|ms| *ms < PROGRESS_DONE_MS);
        if progress_done_ms.is_none() {
            self.progress_done_at = None;
        }
        let toast_ms = self.toast_at.map(age).filter(|ms| *ms < 140);
        if toast_ms.is_none() {
            self.toast_at = None;
        }
        if let Some(until) = self.url_copied_until
            && now >= until
        {
            self.url_copied_until = None;
        }
        let mut next_refresh_ms: Option<u64> = progress_done_ms.map(|ms| (PROGRESS_DONE_MS + 20).saturating_sub(ms));
        if let Some(ms) = toast_ms {
            let wait = (140u64 + 20).saturating_sub(ms);
            next_refresh_ms = Some(next_refresh_ms.map_or(wait, |cur| cur.min(wait)));
        }
        if let Some(until) = self.url_copied_until {
            let wait = until.saturating_duration_since(now).as_millis() as u64 + 20;
            next_refresh_ms = Some(next_refresh_ms.map_or(wait, |cur| cur.min(wait)));
        }
        for &(_, t) in &self.fresh_tabs {
            let wait = (FRESH_TAB_MS + 20).saturating_sub(age(t));
            next_refresh_ms = Some(next_refresh_ms.map_or(wait, |cur| cur.min(wait)));
        }
        if let Some(wait_ms) = next_refresh_ms
            && !self.chrome_motion_timer_armed
        {
            self.chrome_motion_timer_armed = true;
            let bus = self.bus.clone();
            tokio::spawn(async move {
                tokio::time::sleep(Duration::from_millis(wait_ms.max(16))).await;
                bus.send(AppEvent::RefreshChrome);
            });
        }
        crate::chrome_ui::ChromeMotion {
            fresh_tabs: self.fresh_tabs.iter().map(|(id, t)| (*id, age(*t))).collect(),
            progress_done_ms,
            toast_ms,
        }
    }

    fn content_phys_size(&self) -> (u32, u32) {
        let ch = self.chrome_phys_height();
        let sw = self.sidebar_phys_width();
        (
            self.win_size.width.saturating_sub(sw).max(1),
            self.win_size.height.saturating_sub(ch).max(1),
        )
    }

    fn chrome_viewport(&self) -> Viewport {
        let ch = self.chrome_phys_height();
        Viewport::new(
            self.win_size.width.max(1),
            ch.max(1),
            self.hidpi_scale,
            self.color_scheme,
        )
    }

    fn content_viewport(&self, zoom: f32) -> Viewport {
        let (cw, ch) = self.content_phys_size();
        let mut vp = Viewport::new(cw, ch, self.hidpi_scale, self.color_scheme);
        vp.zoom = zoom;
        vp
    }

    /// Re-applies size / scale / colour scheme to the chrome, the page and the WebView.
    fn sync_viewports(&mut self) {
        self.ensure_active_valid();
        let anim_time = self.anim_time();
        let chrome_vp = self.chrome_viewport();
        self.chrome_doc.set_viewport(chrome_vp);
        let content_vp = self.content_viewport(self.tabs[self.active_tab].zoom);
        if let Some(doc) = &mut self.tabs[self.active_tab].doc {
            doc.set_viewport(content_vp);
        }
        let sb_vp = self.sidebar_viewport();
        if let Some(sdoc) = &mut self.sidebar_doc {
            sdoc.set_viewport(sb_vp);
            sdoc.resolve(anim_time);
        }
        let sk_vp = self.content_viewport(1.0);
        for (_, sk) in [&mut self.skeleton_doc, &mut self.skeleton_static]
            .into_iter()
            .flatten()
        {
            sk.set_viewport(sk_vp.clone());
        }
        if let Some(wv) = &self.active_webview {
            let _ = wv.set_bounds(self.webview_bounds());
        }
        self.sync_ime_transform();
        self.request_redraw();
    }

    /// Physical top-left origin `(x, y)` where `sidebar_doc` is painted and hit-tested.
    pub(super) fn sidebar_origin_phys(&self) -> (u32, u32) {
        let win_w = self.win_size.width.max(1);
        let win_h = self.win_size.height.max(1);
        let chrome_h_phys = self.chrome_phys_height().min(win_h);
        let sidebar_w_phys = self.sidebar_phys_width().min(win_w.saturating_sub(1));
        let content_w_phys = win_w.saturating_sub(sidebar_w_phys).max(1);
        (content_w_phys, chrome_h_phys)
    }

    pub(super) fn cached_working_set_mb(&mut self) -> f64 {
        if let Some(at) = self.cached_ram_at
            && at.elapsed() < Duration::from_secs(2)
        {
            return self.cached_ram_mb;
        }
        self.cached_ram_mb = working_set_mb().round();
        self.cached_ram_at = Some(Instant::now());
        self.cached_ram_mb
    }

    pub(super) fn sync_ime_transform(&self) {
        let next = match self.focus_region {
            UiRegion::Chrome => (0.0, 0.0, 1.0),
            UiRegion::Content => (
                0.0,
                self.chrome_height() as f32,
                self.tabs.get(self.active_tab).map_or(1.0, |t| t.zoom.max(0.1)),
            ),
            UiRegion::Sidebar => (self.sidebar_left_logical(), self.chrome_height() as f32, 1.0),
        };
        *self.ime_transform.lock().unwrap_or_else(|e| e.into_inner()) = next;
    }

    /// Shared document setup: one font context, our net provider, single-threaded styling.
    fn doc_config(&self, viewport: Viewport, shell: Option<Arc<dyn ShellProvider>>) -> DocumentConfig {
        DocumentConfig {
            viewport: Some(viewport),
            font_ctx: Some(self.shared_font_ctx.clone()),
            net_provider: Some(self.net_provider.clone()),
            shell_provider: shell,
            html_parser_provider: Some(Arc::new(blitz_html::HtmlProvider)),
            style_threading: StyleThreading::Sequential,
            ..Default::default()
        }
    }

    fn url_bar_focused(&self) -> bool {
        self.focus_region == UiRegion::Chrome
            && self
                .chrome_doc
                .get_element_by_id("url-bar")
                .is_some_and(|id| self.chrome_doc.get_focussed_node_id() == Some(id))
    }

    /// Queues a one-time icon lookup for a URL we haven't rendered (tab strip, bookmarks).
    /// Downloads run one at a time so they never compete with page loads.
    fn request_favicon(&mut self, page_url: &str) {
        if let Some(job) = favicon::begin_fetch(page_url) {
            self.favicon_queue.push_back(job);
        }
    }

    /// Same, for a rendered page whose `<link>`s are known: uses the icon it declares.
    fn request_favicon_known(&mut self, page_url: &str, links: &[favicon::Link]) {
        if let Some(job) = favicon::begin_fetch_known(page_url, links) {
            self.favicon_queue.push_back(job);
        }
    }

    fn pump_favicons(&mut self) {
        const MAX_FAVICON_INFLIGHT: usize = 4;
        self.ensure_active_valid();
        while self.favicon_inflight.len() < MAX_FAVICON_INFLIGHT {
            let Some(job) = self.favicon_queue.pop_front() else {
                break;
            };
            let id = self.next_favicon_id;
            self.next_favicon_id = self.next_favicon_id.wrapping_add(1).max(1);
            match job {
                favicon::Job::Inline {
                    key,
                    bytes,
                    fallback,
                    guess,
                } => {
                    let next = favicon::icon_fetched(key, fallback, guess, Some(&bytes));
                    self.bus.send(AppEvent::Favicon { id, next });
                }
                favicon::Job::Page { key, url } => {
                    let abort = AbortController::default();
                    let signal = abort.signal.clone();
                    self.favicon_inflight.insert(id, abort);
                    let (bus_ok, bus_fail) = (self.bus.clone(), self.bus.clone());
                    let (key2, url2) = (key.clone(), url.clone());
                    self.net_provider.fetch_document(
                        Request::get(url.clone()),
                        signal,
                        move |final_url, bytes| {
                            let next = favicon::page_fetched(key, &url, &final_url, Some(&bytes));
                            bus_ok.send(AppEvent::Favicon {
                                id,
                                next: favicon::Next::Then(next),
                            });
                        },
                        move |_| {
                            let next = favicon::page_fetched(key2, &url2, "", None);
                            bus_fail.send(AppEvent::Favicon {
                                id,
                                next: favicon::Next::Then(next),
                            });
                        },
                    );
                }
                favicon::Job::Icon {
                    key,
                    url,
                    fallback,
                    guess,
                } => {
                    let abort = AbortController::default();
                    let signal = abort.signal.clone();
                    self.favicon_inflight.insert(id, abort);
                    let (bus_ok, bus_fail) = (self.bus.clone(), self.bus.clone());
                    let (key2, fallback2) = (key.clone(), fallback.clone());
                    self.net_provider.fetch_document(
                        Request::get(url),
                        signal,
                        move |_, bytes| {
                            let next = favicon::icon_fetched(key, fallback, guess, Some(&bytes));
                            bus_ok.send(AppEvent::Favicon { id, next });
                        },
                        move |_| {
                            let next = favicon::icon_fetched(key2, fallback2, guess, None);
                            bus_fail.send(AppEvent::Favicon { id, next });
                        },
                    );
                }
            }
        }
    }

    /// Captures the active JS-mode WebView's icon using its authenticated cookie jar and live SVG
    /// rendering (drawing into a 64x64 canvas PNG). Falls back to sending `<link>` metadata when
    /// CORS or decoding prevents canvas capture.
    fn query_webview_icons(&self) {
        let Some(wv) = &self.active_webview else {
            return;
        };
        let page_url = self.tabs[self.active_tab].url.clone();
        let page_url_js = serde_json::to_string(&page_url).unwrap_or_else(|_| "\"\"".to_string());
        let script = format!(
            r#"(function () {{
  const pageUrl = /^https?:\/\//i.test(location.href) ? location.href : {page_url_js};
  const links = Array.from(document.querySelectorAll('link[rel]'), l => ({{
    rel: l.rel || '',
    href: l.href || '',
    sizes: l.getAttribute('sizes') || '',
    type: l.type || ''
  }}));
  function fallback() {{
    try {{ window.ipc.postMessage('webicons:' + JSON.stringify({{ u: pageUrl, l: links }})); }} catch (e) {{}}
  }}
  function pick() {{
    let best = null;
    for (const l of links) {{
      const rel = l.rel.toLowerCase().split(/\s+/);
      const isIcon = rel.includes('icon');
      const isTouch = rel.some(r => r.startsWith('apple-touch-icon'));
      if ((!isIcon && !isTouch) || !l.href) continue;
      if (!/^https?:|^data:image\//i.test(l.href)) continue;
      const isSvg = /svg/i.test(l.type) || /\.svg(\?|#|$)/i.test(l.href) || /^data:image\/svg\+xml/i.test(l.href);
      let maxSz = 0;
      for (const s of (l.sizes || '').split(/\s+/)) {{
        const n = parseInt(s.split(/x/i)[0], 10);
        if (n > maxSz) maxSz = n;
      }}
      const fit = isSvg ? 1 : (maxSz >= 32 && maxSz <= 96 ? 5 : maxSz > 96 ? 4 : maxSz > 0 ? 2 : 3);
      const score = (isIcon ? 10 : 0) + fit;
      if (!best || score > best.score) best = {{ score, href: l.href }};
    }}
    if (best) return best.href;
    try {{ return new URL('/favicon.ico', location.href).href; }} catch (e) {{ return ''; }}
  }}
  const target = pick();
  if (!target) {{ fallback(); return; }}
  function drawAndPost(src, revoke) {{
    const img = new Image();
    img.onload = function () {{
      try {{
        const w = img.naturalWidth || 64, h = img.naturalHeight || 64;
        const size = 64;
        const c = document.createElement('canvas');
        c.width = size; c.height = size;
        const ctx = c.getContext('2d');
        const scale = Math.min(size / Math.max(w, 1), size / Math.max(h, 1));
        const dw = Math.max(1, w * scale), dh = Math.max(1, h * scale);
        ctx.drawImage(img, (size - dw) / 2, (size - dh) / 2, dw, dh);
        const data = c.toDataURL('image/png');
        if (revoke) URL.revokeObjectURL(src);
        window.ipc.postMessage('favicon:' + JSON.stringify({{ u: pageUrl, d: data }}));
      }} catch (e) {{
        if (revoke) URL.revokeObjectURL(src);
        fallback();
      }}
    }};
    img.onerror = function () {{
      if (revoke) URL.revokeObjectURL(src);
      fallback();
    }};
    img.src = src;
  }}
  if (/^data:image\//i.test(target)) {{
    drawAndPost(target, false);
  }} else {{
    fetch(target, {{ credentials: 'include' }})
      .then(r => {{
        const ct = (r.headers.get('content-type') || '').toLowerCase();
        if (!r.ok || ct.includes('text/html')) throw new Error('http');
        return r.blob();
      }})
      .then(blob => {{
        if (!blob.size || blob.size > 512 * 1024) throw new Error('size');
        drawAndPost(URL.createObjectURL(blob), true);
      }})
      .catch(fallback);
  }}
}})();"#
        );
        let _ = wv.evaluate_script(&script);
    }

    fn rebuild_chrome(&mut self) {
        self.save_session(false);
        self.sync_sidebar_to_active_tab();
        // Icons for open tabs and the bookmark bar (deduplicated per host, fetched once).
        // Skip tabs that are currently loading so `apply_html_to_tab` / `WebViewIcons` can use
        // the page's real `<link rel=icon>` without triggering a duplicate page fetch.
        let icon_urls: Vec<String> = self
            .tabs
            .iter()
            .filter(|t| !t.is_loading)
            .map(|t| t.url.clone())
            .chain(self.bookmarks.custom.iter().map(|b| b.url.clone()))
            .chain(
                self.bookmarks
                    .bar
                    .iter()
                    .filter_map(|n| match n {
                        BookmarkNode::Url(item) => Some(item.url.clone()),
                        BookmarkNode::Folder(_) => None,
                    })
                    .take(16),
            )
            .collect();
        for url in &icon_urls {
            self.request_favicon(url);
        }
        self.pump_favicons();
        // Never rebuild `chrome_doc` while the user is mid-syllable in an IME preedit inside
        // `#url-bar`, because recreating the `PlainEditor` would drop the active compose range.
        if self.url_bar_focused() && self.url_bar_composing() {
            self.update_window_title();
            return;
        }
        // Keep whatever the user is typing (and focus / selection / scroll) when background events rebuild chrome.
        let typing = self.url_bar_focused().then(|| self.read_url_bar_text()).flatten();
        let saved_url_state = if typing.is_some() {
            self.read_url_bar_state()
        } else {
            None
        };
        let motion = self.chrome_motion();
        let drop_target = self
            .bm_drag
            .as_ref()
            .filter(|d| d.gap.is_none())
            .and_then(|d| d.hover_folder.as_deref());
        let dragging_tab_id = self
            .tab_drag
            .as_ref()
            .filter(|d| d.active && d.in_strip)
            .map(|d| d.tab_id);
        let bm_active = self.bm_drag.as_ref().filter(|d| d.active);
        let bm_drag_src = bm_active.map(|d| d.src_spec.as_str());
        let bm_insert_gap = bm_active.and_then(|d| d.gap);
        let detaching_tab_id = self
            .tab_drag
            .as_ref()
            .filter(|d| d.active && d.detaching)
            .map(|d| d.tab_id);
        let status_note = if detaching_tab_id.is_some() {
            Some(tr!("놓으면 새 창으로 열기"))
        } else {
            self.status_note.as_deref()
        };
        let downloads_in_progress = self
            .downloads
            .iter()
            .filter(|d| d.status == DownloadStatus::InProgress)
            .count();
        let active = &self.tabs[self.active_tab];
        let (wv_back, wv_fwd) = self.active_webview.as_ref().map_or((false, false), |wv| {
            (wv.can_go_back().unwrap_or(false), wv.can_go_forward().unwrap_or(false))
        });
        let can_back = !active.history_back.is_empty() || wv_back;
        let can_forward = !active.history_forward.is_empty() || wv_fwd;
        let html = render_chrome_html(&ChromeRenderState {
            tabs: &self.tabs,
            tab_groups: &self.tab_groups,
            active_idx: self.active_tab,
            bookmarks: &self.bookmarks,
            can_back,
            can_forward,
            maximized: self.maximized,
            dark_mode: self.color_scheme == ColorScheme::Dark,
            incognito: self.incognito,
            url_copied: self.url_copied_until.is_some_and(|t| Instant::now() < t),
            show_bookmarks_bar: self.prefs.show_bookmarks_bar,
            status_note,
            url_override: typing.as_deref(),
            drop_target_folder: drop_target,
            detaching_tab_id,
            dragging_tab_id,
            bm_drag_src,
            bm_insert_gap,
            downloads_in_progress,
            downloads_unseen: self.unseen_downloads,
            sidebar_open: self.sidebar_open,
            update_version: self.update_info.as_ref().map(|i| i.version.as_str()),
            popup_blocked: self.blocked_popup.is_some(),
            popup_window: self.popup_window,
            motion,
        });
        self.update_window_title();
        // Every drag end rebuilds the chrome; drop the label even when the HTML is unchanged.
        if !self.drag_ghost_wanted() {
            self.drag_ghost = None;
        }
        if html == self.last_chrome_html {
            return;
        }

        let mut doc = HtmlDocument::from_html(
            &html,
            self.doc_config(self.chrome_viewport(), self.shell_provider.clone()),
        );
        wait_for_images(&mut doc);
        doc.resolve(self.anim_time());
        self.chrome_doc = doc;
        self.last_chrome_html = html;
        self.apply_drag_layers();
        if let Some(text) = typing {
            self.restore_url_bar_focus_and_caret(&text, saved_url_state);
        }
        self.request_redraw();
    }

    fn update_window_title(&self) {
        if let Some(win) = &self.window {
            let tab = &self.tabs[self.active_tab];
            let suffix = if self.popup_window { " (popup)" } else { "" };
            win.set_title(&format!("{} — {}{suffix}", tab.title, helpers::WINDOW_TITLE_SUFFIX));
        }
    }

    fn request_redraw(&self) {
        if let Some(win) = &self.window {
            win.request_redraw();
        }
    }

    fn build_content_doc(
        &self,
        html: &str,
        base_url: &str,
        abort_ctrl: Option<&AbortController>,
        zoom: f32,
    ) -> HtmlDocument {
        let mut cfg = self.doc_config(self.content_viewport(zoom), self.shell_provider.clone());
        cfg.base_url = Some(safe_blitz_base_url(base_url));
        cfg.navigation_provider = Some(self.nav_provider.clone());
        cfg.abort_signal = abort_ctrl.map(|c| c.signal.clone());
        HtmlDocument::from_html(html, cfg)
    }

    /// Restores a saved scroll offset, or jumps to the URL's `#fragment`.
    fn restore_position(&self, doc: &mut HtmlDocument, url: &str, scroll_y: Option<f64>) {
        if let Some(y) = scroll_y {
            doc.set_viewport_scroll(blitz_dom::Point { x: 0.0, y });
        } else if let Some((_, frag)) = url.split_once('#').filter(|(_, f)| !f.is_empty()) {
            doc.resolve(self.anim_time());
            doc.scroll_to_fragment(frag);
        }
    }

    fn apply_html_to_tab(
        &mut self,
        tab_idx: usize,
        final_url: String,
        clean_html: Arc<str>,
        restore_scroll_y: Option<f64>,
    ) {
        let title = extract_title(&clean_html).unwrap_or_else(|| short_title_for_url(&final_url));
        let zoom = self.tabs[tab_idx].zoom;
        // Drop the previous DOM before building the next one so peak memory holds one page.
        self.tabs[tab_idx].doc = None;
        let abort_ctrl = AbortController::default();
        let mut doc = if self.tabs[tab_idx].reader_mode {
            let dark = self.color_scheme == ColorScheme::Dark;
            let reader = build_reader_html_with_options(&clean_html, &final_url, self.prefs.reader, dark);
            self.build_content_doc(&reader, &final_url, Some(&abort_ctrl), zoom)
        } else {
            self.build_content_doc(&clean_html, &final_url, Some(&abort_ctrl), zoom)
        };
        self.restore_position(&mut doc, &final_url, restore_scroll_y);

        self.request_favicon_known(&final_url, &favicon::links_in_html(&clean_html));
        let tab = &mut self.tabs[tab_idx];
        tab.url = final_url.clone();
        tab.title = title;
        tab.is_loading = false;
        tab.is_error_page = false;
        tab.abort_controller = Some(abort_ctrl);
        // Showing the translated copy (set by the Translated event): keep the original in `raw_html`.
        let translated = tab.translated.as_ref().is_some_and(|t| Arc::ptr_eq(t, &clean_html));
        if !translated {
            tab.raw_html = Some(Arc::clone(&clean_html));
            tab.translated = None;
        }
        tab.doc = Some(doc);

        if !translated && !final_url.starts_with("rust://") {
            let cache_url = final_url.split('#').next().unwrap_or(&final_url).to_string();
            self.html_cache.insert(cache_url, clean_html);
        }

        if tab_idx == self.active_tab {
            self.sync_find_bar_after_doc_change();
        }
        self.rebuild_chrome();
        self.rebuild_sidebar(false);
    }

    fn delete_bookmark(&mut self, spec: &str) -> bool {
        match self.bookmarks.remove_spec(spec) {
            Ok(_) => {
                self.set_status_note(tr!("북마크 삭제됨"));
                true
            }
            Err(err) => {
                self.set_status_note(&err);
                self.rebuild_chrome();
                false
            }
        }
    }

    pub(super) fn save_session(&mut self, closing: bool) {
        if self.popup_window || self.incognito || (!closing && self.window.is_none()) {
            return;
        }
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        self.active_tab.hash(&mut hasher);
        let tab_groups: Vec<crate::session::SavedTabGroup> = self
            .tab_groups
            .iter()
            .map(|g| {
                g.id.hash(&mut hasher);
                g.name.hash(&mut hasher);
                g.color.css_key().hash(&mut hasher);
                g.collapsed.hash(&mut hasher);
                crate::session::SavedTabGroup {
                    id: g.id,
                    name: g.name.clone(),
                    color: g.color,
                    collapsed: g.collapsed,
                }
            })
            .collect();
        let tabs: Vec<crate::session::SavedTab> = self
            .tabs
            .iter()
            .map(|t| {
                t.url.hash(&mut hasher);
                t.title.hash(&mut hasher);
                t.js_mode.hash(&mut hasher);
                t.reader_mode.hash(&mut hasher);
                t.pinned.hash(&mut hasher);
                t.group_id.hash(&mut hasher);
                ((t.zoom * 10.0).round() as i32).hash(&mut hasher);
                crate::session::SavedTab {
                    url: t.url.clone(),
                    title: t.title.clone(),
                    js_mode: t.js_mode,
                    reader_mode: t.reader_mode,
                    zoom: t.zoom,
                    pinned: t.pinned,
                    group_id: t.group_id,
                }
            })
            .collect();
        let position = self
            .window
            .as_ref()
            .and_then(|w| w.outer_position().ok())
            .filter(|p| p.x > -10_000 && p.y > -10_000)
            .map(|p| (p.x, p.y));
        let size = self.window.as_ref().map(|_| {
            let scale = self.hidpi_scale.max(1.0) as f64;
            (
                ((self.win_size.width as f64) / scale).round().max(300.0) as u32,
                ((self.win_size.height as f64) / scale).round().max(200.0) as u32,
            )
        });
        position.hash(&mut hasher);
        size.hash(&mut hasher);
        let hash = hasher.finish();
        if !closing && hash == self.last_session_hash {
            return;
        }
        match crate::session::update_window(
            crate::session::SavedWindow {
                pid: std::process::id(),
                active_tab: self.active_tab,
                tabs,
                tab_groups,
                position,
                size,
                updated_at: 0,
                closed_at: None,
            },
            closing,
        ) {
            Ok(()) => self.last_session_hash = hash,
            Err(err) => eprintln!("Session save failed: {err}"),
        }
    }

    pub(super) fn exit_app(&mut self, event_loop: &dyn ActiveEventLoop) {
        self.save_session(true);
        // Close like Chrome: the window disappears at once, saving and CLI shutdown happen behind it
        // (otherwise the page blanks, then the frame lingers until the work is done).
        if let Some(win) = &self.window {
            win.set_visible(false);
        }
        self.close_popup();
        // All WebViews share one `WebContext` / `CookieManager`, so persisting once is enough.
        if !self.incognito {
            if let Some(wv) = self
                .active_webview
                .as_ref()
                .or_else(|| self.parked_webviews.front().map(|(_, wv)| wv))
            {
                helpers::persist_session_cookies(wv);
            }
            self.net_provider.cookies.save();
            self.history.save();
        }
        // Stop any in-flight turn first so the worker lock frees, then kill the CLI processes.
        if let Some((_, cancel, abort)) = self.chat_inflight.take() {
            cancel.store(true, std::sync::atomic::Ordering::Release);
            abort.abort();
        }
        crate::chat::shutdown_cli_workers();
        crate::mcp::stop();
        crate::single::cleanup();
        self.renderer.suspend();
        self.window = None;
        event_loop.exit();
    }

    fn focus_url_bar(&mut self) {
        self.focus_region = UiRegion::Chrome;
        self.sync_ime_transform();
        self.sync_suggest_query_to_url_bar();
        if let Some(doc) = &mut self.tabs[self.active_tab].doc {
            doc.clear_focus();
        }
        if let Some(sdoc) = &mut self.sidebar_doc {
            sdoc.clear_focus();
        }
        if let Some(win) = &self.window {
            helpers::focus_main_window(&**win, true);
            bus::enable_window_ime(&**win);
        }
        self.select_all_url_bar();
        self.request_redraw();
    }

    /// Snapshots the current trimmed `#url-bar` text into `suggest_query` so non-editing keys
    /// (ArrowRight, End, Ctrl, Shift) right after focusing don't pop open the suggestion list.
    pub(super) fn sync_suggest_query_to_url_bar(&mut self) {
        self.suggest_query = self
            .read_url_bar_text()
            .map(|t| t.trim().to_string())
            .unwrap_or_default();
    }

    pub(super) fn select_all_url_bar(&mut self) {
        if let Some(url_id) = self.chrome_doc.get_element_by_id("url-bar") {
            self.chrome_doc.set_focus_to(url_id);
            let select_all = synthetic_key(Key::Character("a".to_string()), Code::KeyA, ACTION_MOD);
            self.dispatch_chrome_ui(UiEvent::KeyDown(select_all));
        }
    }

    /// Places `#url-bar`'s caret directly at physical pointer position `pos`, clamping left/right
    /// clicks on `.omni` padding/icons cleanly to the start/end of the URL.
    pub(super) fn place_url_bar_caret_at(&mut self, pos: PhysicalPosition<f64>) {
        let Some(url_id) = self.chrome_doc.get_element_by_id("url-bar") else {
            return;
        };
        let scale = self.chrome_doc.viewport().scale_f64();
        let logical_x = (pos.x / (self.hidpi_scale.max(1.0) as f64)) as f32;
        let logical_y = (pos.y / (self.hidpi_scale.max(1.0) as f64)) as f32;
        let Some((tx, ty, content_w, content_h)) = self.chrome_doc.get_node(url_id).and_then(|node| {
            let ti = node.element_data()?.text_input_data()?;
            let lay = ti.editor.try_layout()?;
            let abs = node.absolute_position(0.0, 0.0);
            let fl = node.final_layout();
            let content_x = abs.x + fl.padding.left + fl.border.left;
            let content_h = fl.content_box_height();
            let content_w = fl.content_box_width();
            let input_h = lay.height() / lay.scale();
            let y_offset = ((content_h - input_h) / 2.0).max(0.0);
            let content_y = abs.y + fl.padding.top + fl.border.top + y_offset;
            let tx = (logical_x - content_x) as f64 * scale + (ti.scroll_offset as f64) * scale;
            let ty = (logical_y - content_y) as f64 * scale;
            Some((tx as f32, ty as f32, content_w, content_h))
        }) else {
            return;
        };
        self.chrome_doc.set_focus_to(url_id);
        self.chrome_doc.with_text_input(url_id, |mut driver| {
            driver.move_to_point(tx, ty);
        });
        if let Some(input) = self
            .chrome_doc
            .get_node_mut(url_id)
            .and_then(|n| n.element_data_mut())
            .and_then(|e| e.text_input_data_mut())
        {
            input.clamp_scroll_offset(content_w, content_h);
        }
    }

    /// Trimmed text of a focused `<input id=...>` on a built-in `rust://` page, returning `None`
    /// while an IME preedit syllable is active so Enter confirms IME instead of submitting.
    fn focused_builtin_input(&self, id: &str) -> Option<String> {
        let tab = &self.tabs[self.active_tab];
        if !tab.url.starts_with("rust://") {
            return None;
        }
        let doc = tab.doc.as_ref()?;
        let sid = doc.get_element_by_id(id)?;
        if doc.get_focussed_node_id() != Some(sid) {
            return None;
        }
        let input = doc.get_node(sid)?.element_data()?.text_input_data()?;
        if input.editor.is_composing() {
            return None;
        }
        Some(input.editor.raw_text().trim().to_string())
    }

    pub(super) fn toggle_maximize(&mut self) {
        if let Some(win) = &self.window {
            win.set_maximized(!win.is_maximized());
        }
    }

    /// Captures `(anchor_byte, focus_byte, scroll_offset)` of `#url-bar` before a chrome rebuild.
    fn read_url_bar_state(&self) -> Option<(usize, usize, f32)> {
        let url_id = self.chrome_doc.get_element_by_id("url-bar")?;
        let input = self.chrome_doc.get_node(url_id)?.element_data()?.text_input_data()?;
        let sel = input.editor.raw_selection();
        Some((sel.anchor().index(), sel.focus().index(), input.scroll_offset))
    }

    fn restore_url_bar_focus_and_caret(&mut self, text: &str, saved: Option<(usize, usize, f32)>) {
        let Some(url_id) = self.chrome_doc.get_element_by_id("url-bar") else {
            return;
        };
        self.chrome_doc.set_focus_to(url_id);
        let Some((anchor, focus, saved_scroll)) = saved else {
            self.chrome_doc.with_text_input(url_id, |mut driver| {
                driver.move_to_text_end();
            });
            return;
        };
        let len = text.len();
        let a = anchor.min(len);
        let f = focus.min(len);
        self.chrome_doc.with_text_input(url_id, |mut driver| {
            if a == 0 && f == len && !text.is_empty() {
                driver.select_all();
            } else if a == f && text.is_char_boundary(f) {
                driver.move_to_byte(f);
            } else if text.is_char_boundary(a) && text.is_char_boundary(f) {
                driver.select_byte_range(a, f);
            } else {
                driver.move_to_text_end();
            }
        });
        if let Some(node) = self.chrome_doc.get_node_mut(url_id) {
            let content_w = node.final_layout().content_box_width();
            let content_h = node.final_layout().content_box_height();
            if let Some(input) = node.element_data_mut().and_then(|e| e.text_input_data_mut()) {
                input.scroll_offset = saved_scroll;
                input.clamp_scroll_offset(content_w, content_h);
            }
        }
    }

    fn read_url_bar_text(&self) -> Option<String> {
        let url_id = self.chrome_doc.get_element_by_id("url-bar")?;
        let input = self.chrome_doc.get_node(url_id)?.element_data()?.text_input_data()?;
        Some(input.editor.raw_text().to_string())
    }

    /// True when `<input id=...>` inside `doc` has an active IME preedit composition.
    pub(super) fn is_input_composing(doc: &HtmlDocument, id: &str) -> bool {
        doc.get_element_by_id(id)
            .and_then(|nid| doc.get_node(nid))
            .and_then(|n| n.element_data())
            .and_then(|e| e.text_input_data())
            .is_some_and(|input| input.editor.is_composing())
    }

    /// True when `#url-bar` has an in-progress IME preedit syllable.
    pub(super) fn url_bar_composing(&self) -> bool {
        Self::is_input_composing(&self.chrome_doc, "url-bar")
    }

    fn dispatch_chrome_ui(&mut self, event: UiEvent) {
        let handler = ChromeEventHandler { bus: self.bus.clone() };
        EventDriver::new(&mut self.chrome_doc, handler).handle_ui_event(event);
    }

    fn redraw(&mut self) {
        if !self.renderer.is_active() {
            return;
        }
        let anim_time = self.anim_time();
        let gliding = self.step_smooth_scroll();
        let scale = self.hidpi_scale as f64;
        let win_w = self.win_size.width.max(1);
        let win_h = self.win_size.height.max(1);
        let (content_w_phys, chrome_h_phys) = self.sidebar_origin_phys();
        let content_h_phys = win_h.saturating_sub(chrome_h_phys);
        let sidebar_w_phys = win_w.saturating_sub(content_w_phys);

        self.chrome_doc.poll(None);
        self.chrome_doc.resolve(anim_time);

        let mut needs_more_frames = self.chrome_doc.is_animating() || gliding;
        // Empty content area while a Clean-mode page loads: show the page skeleton. Under a WebView
        // about to appear, paint the static one (`paint_under_webview`).
        let show_skeleton = self.prepaint_skeleton
            || (self.active_webview.is_none()
                && self.tabs[self.active_tab].doc.is_none()
                && self.tabs[self.active_tab].is_loading);
        let animated = !self.prepaint_skeleton;
        let sk_url = self.tabs[self.active_tab].url.clone();
        let sk_key = crate::chrome_ui::page_skeleton_key(&sk_url);
        let slot_key = if animated {
            self.skeleton_doc.as_ref()
        } else {
            self.skeleton_static.as_ref()
        }
        .map(|(k, _)| *k);
        if show_skeleton && slot_key != Some(sk_key) {
            let mut sk = HtmlDocument::from_html(
                &crate::chrome_ui::render_page_skeleton_html(animated, &sk_url),
                self.doc_config(self.content_viewport(1.0), self.shell_provider.clone()),
            );
            sk.resolve(anim_time);
            if animated {
                self.skeleton_doc = Some((sk_key, sk));
            } else {
                self.skeleton_static = Some((sk_key, sk));
            }
        }
        let skeleton_slot = if animated {
            &mut self.skeleton_doc
        } else {
            &mut self.skeleton_static
        };
        let skeleton = if show_skeleton {
            skeleton_slot.as_mut().map(|(_, sk)| {
                sk.resolve(anim_time);
                needs_more_frames |= animated && sk.is_animating();
                &mut **sk
            })
        } else {
            None
        };
        // With a WebView mounted, it draws the content area itself.
        let content_doc = if self.active_webview.is_some() {
            None
        } else {
            self.tabs[self.active_tab].doc.as_mut()
        };
        let content = content_doc.map(|doc| {
            needs_more_frames |= doc.poll(None);
            doc.resolve(anim_time);
            needs_more_frames |= doc.is_animating();
            let doc_scale = doc.viewport().scale_f64();
            (doc, doc_scale)
        });
        let sidebar = if self.sidebar_open {
            self.sidebar_doc.as_mut().map(|sdoc| {
                needs_more_frames |= sdoc.poll(None);
                sdoc.resolve(anim_time);
                needs_more_frames |= sdoc.is_animating();
                &mut **sdoc
            })
        } else {
            None
        };
        let chrome_inner = &mut *self.chrome_doc;
        let preview = if self.active_webview.is_none() {
            self.link_preview_doc.as_mut().map(|(doc, w_logical)| {
                doc.resolve(anim_time);
                let pw = (((*w_logical as f32) * self.hidpi_scale).round().max(1.0) as u32).min(content_w_phys);
                let ph = ((36.0 * self.hidpi_scale).round().max(1.0) as u32).min(win_h);
                let px = ((6.0 * self.hidpi_scale).round() as u32).min(content_w_phys.saturating_sub(pw));
                let py = win_h.saturating_sub(ph + (6.0 * self.hidpi_scale).round() as u32);
                (&mut **doc, pw, ph, px, py)
            })
        } else {
            None
        };

        self.renderer.render(|scene| {
            if let Some(sk) = skeleton
                && content_h_phys > 0
            {
                let clip = Rect::new(0.0, chrome_h_phys as f64, content_w_phys as f64, win_h as f64);
                scene.push_clip_layer(Fill::NonZero, Affine::IDENTITY, &clip);
                paint_scene(scene, sk, scale, content_w_phys, content_h_phys, 0, chrome_h_phys);
                scene.pop_layer();
            }
            if let Some((content_doc, content_scale)) = content
                && content_h_phys > 0
            {
                let clip = Rect::new(0.0, chrome_h_phys as f64, content_w_phys as f64, win_h as f64);
                scene.push_clip_layer(Fill::NonZero, Affine::IDENTITY, &clip);
                paint_scene(
                    scene,
                    content_doc,
                    content_scale,
                    content_w_phys,
                    content_h_phys,
                    0,
                    chrome_h_phys,
                );
                scene.pop_layer();
            }
            if let Some((pdoc, pw, ph, px, py)) = preview
                && content_h_phys > ph
            {
                paint_scene(scene, pdoc, scale, pw, ph, px, py);
            }
            if let Some(sdoc) = sidebar
                && sidebar_w_phys > 0
                && content_h_phys > 0
            {
                let sclip = Rect::new(content_w_phys as f64, chrome_h_phys as f64, win_w as f64, win_h as f64);
                scene.push_clip_layer(Fill::NonZero, Affine::IDENTITY, &sclip);
                paint_scene(
                    scene,
                    sdoc,
                    scale,
                    sidebar_w_phys,
                    content_h_phys,
                    content_w_phys,
                    chrome_h_phys,
                );
                scene.pop_layer();
            }
            paint_scene(scene, chrome_inner, scale, win_w, chrome_h_phys, 0, 0);
        });

        self.next_anim_frame = if needs_more_frames {
            Some(Instant::now() + Duration::from_millis(16))
        } else {
            None
        };
    }
}

impl ApplicationHandler for BrowserApp {
    fn can_create_surfaces(&mut self, event_loop: &dyn ActiveEventLoop) {
        #[cfg(debug_assertions)]
        eprintln!("[winit] can_create_surfaces window_is_none={}", self.window.is_none());
        if self.window.is_none() {
            let init_size = self.initial_size.take().unwrap_or(LogicalSize::new(1280.0, 820.0));
            let mut attrs = WindowAttributes::default()
                .with_title("Rust Clean Browser")
                .with_min_surface_size(if self.popup_window {
                    LogicalSize::new(300.0, 200.0)
                } else {
                    LogicalSize::new(520.0, 360.0)
                })
                .with_surface_size(init_size)
                .with_window_icon(app_icon());
            if let Some(pos) = self.initial_position.take() {
                attrs = attrs.with_position(pos);
            }
            // Torn-off tab: put the window's tab right under the pointer, wherever it is now.
            if let Some((dx, dy)) = self.follow_grab
                && let Some((cx, cy)) = helpers::cursor_screen_pos()
            {
                attrs = attrs.with_position(PhysicalPosition::new(cx - dx, cy - dy));
            }
            let win: Arc<dyn Window> = match event_loop.create_window(main_window_style(attrs)) {
                Ok(w) => Arc::from(w),
                Err(e) => {
                    eprintln!("[winit] create_window failed: {e}");
                    return;
                }
            };
            bus::enable_window_ime(&*win);
            self.maximized = win.is_maximized();
            self.hidpi_scale = win.scale_factor() as f32;
            self.win_size = win.surface_size();
            let prev_scheme = self.color_scheme;
            self.os_color_scheme = theme_to_color_scheme(win.theme().unwrap_or(Theme::Light));
            self.color_scheme = self.effective_color_scheme();
            let shell: Arc<dyn ShellProvider> = Arc::new(BrowserShellProvider {
                window: Arc::clone(&win),
                ime_transform: Arc::clone(&self.ime_transform),
            });
            let chrome_vp = self.chrome_viewport();
            let content_vp = self.content_viewport(self.tabs[self.active_tab].zoom);
            self.shell_provider = Some(Arc::clone(&shell));
            self.chrome_doc.set_viewport(chrome_vp);
            self.chrome_doc.set_shell_provider(Arc::clone(&shell));
            if let Some(doc) = &mut self.tabs[self.active_tab].doc {
                doc.set_viewport(content_vp);
                doc.set_shell_provider(shell);
            }
            self.window = Some(win);
            if self.color_scheme != prev_scheme && self.tabs[self.active_tab].url.starts_with("rust://") {
                self.load_active_tab(false, None);
            } else {
                self.rebuild_chrome();
            }
            self.update_window_title();
            if let Some(win) = &self.window {
                helpers::focus_main_window(&**win, true);
            }
        }

        if self.tabs[self.active_tab].js_mode && self.active_webview.is_none() {
            self.mount_or_navigate_webview(self.active_tab);
        }

        // Automatic update check (throttled to once a day) so a new release
        // surfaces itself instead of users hunting for it.
        self.maybe_check_for_updates(false);
        if let Some(win) = &self.window {
            let w = self.win_size.width.max(1);
            let h = self.win_size.height.max(1);
            self.renderer.resume(Arc::new(Arc::clone(win)), w, h, || {});
            self.renderer.complete_resume();
            self.renderer.set_size(w, h);
            self.request_redraw();
        }
        if self.follow_grab.take().is_some() && helpers::is_primary_mouse_button_down() {
            self.begin_window_follow();
        }
    }

    fn destroy_surfaces(&mut self, _event_loop: &dyn ActiveEventLoop) {
        self.close_popup();
        self.renderer.suspend();
    }

    fn proxy_wake_up(&mut self, event_loop: &dyn ActiveEventLoop) {
        self.process_app_events(event_loop);
    }

    #[cfg(target_os = "macos")]
    fn macos_handler(&mut self) -> Option<&mut dyn winit::application::macos::ApplicationHandlerExtMacOS> {
        Some(self)
    }

    fn window_event(&mut self, event_loop: &dyn ActiveEventLoop, window_id: WindowId, event: WindowEvent) {
        if self.context_popup_owns(window_id) {
            self.handle_context_popup_event(event_loop, event);
        } else if self.popup_owns(window_id) {
            self.handle_popup_window_event(event_loop, event);
        } else if self.drag_ghost.as_ref().is_some_and(|g| g.window.id() == window_id) {
            if matches!(event, winit::event::WindowEvent::RedrawRequested) {
                self.redraw_drag_ghost();
            }
        } else if self.tooltip_owns(window_id) {
            if matches!(event, winit::event::WindowEvent::RedrawRequested) {
                self.redraw_tooltip();
            }
        } else if self.window.as_ref().is_some_and(|w| w.id() == window_id) {
            self.handle_main_window_event(event_loop, event);
        }
    }

    fn about_to_wait(&mut self, event_loop: &dyn ActiveEventLoop) {
        let now = Instant::now();
        if let Some(until) = self.status_note_until
            && now >= until
        {
            self.status_note = None;
            self.status_note_until = None;
            self.rebuild_chrome();
        }
        if self.next_anim_frame.is_some_and(|d| now >= d) {
            self.next_anim_frame = None;
            self.request_redraw();
        }
        if self.drag_hover_deadline().is_some_and(|d| now >= d) {
            self.drag_hover_open(event_loop);
        }
        if self.tooltip_deadline().is_some_and(|d| now >= d) {
            self.show_due_tooltip(event_loop);
        }
        if let Some(popup) = &mut self.popup
            && popup.next_anim_frame.is_some_and(|d| now >= d)
        {
            popup.next_anim_frame = None;
            popup.window.request_redraw();
        }
        if let Some(popup) = &mut self.context_popup
            && popup.next_anim_frame.is_some_and(|d| now >= d)
        {
            popup.next_anim_frame = None;
            popup.window.request_redraw();
        }
        if self.geometry_save_due.is_some_and(|due| now >= due) {
            self.geometry_save_due = None;
            self.save_session(false);
        }
        if self.bookmark_sync_due.is_some_and(|due| now >= due) {
            self.sync_bookmarks(false, false);
        }
        let next_wakeup = [
            self.bookmark_sync_due,
            self.geometry_save_due,
            self.next_anim_frame,
            self.status_note_until,
            self.popup.as_ref().and_then(|p| p.next_anim_frame),
            self.context_popup.as_ref().and_then(|p| p.next_anim_frame),
            self.drag_hover_deadline(),
            self.tooltip_deadline(),
        ]
        .into_iter()
        .flatten()
        .min();
        if let Some(deadline) = next_wakeup {
            event_loop.set_control_flow(ControlFlow::WaitUntil(deadline));
        } else {
            event_loop.set_control_flow(ControlFlow::Wait);
        }
    }
}

/// Ensures `blitz-dom`'s `DocumentConfig::base_url` parses cleanly as a hierarchical URL;
/// a `cannot_be_a_base` URL (like `data:...`) or unparseable string makes `DocumentUrl::from_str`
/// fall back to `data:text/css;charset=utf-8;base64,` and panic on relative `<link>`/`<img>` URLs.
fn safe_blitz_base_url(base_url: &str) -> String {
    if Url::parse(base_url).is_ok_and(|u| !u.cannot_be_a_base()) {
        base_url.to_string()
    } else {
        "https://invalid.local/".to_string()
    }
}

#[cfg(target_os = "macos")]
impl winit::application::macos::ApplicationHandlerExtMacOS for BrowserApp {
    fn standard_key_binding(&mut self, event_loop: &dyn ActiveEventLoop, window_id: WindowId, action: &str) {
        self.apple_key_binding(event_loop, window_id, action);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn url_bar_direct_selection_and_ime_composing_work() {
        let html = r#"<!DOCTYPE html><html><body><input id="url-bar" type="text" value="https://sas-demos.engage.sas.com/SASLanding/" style="width:400px;height:30px;border:none;padding:0;" /></body></html>"#;
        let mut doc = HtmlDocument::from_html(
            html,
            DocumentConfig {
                viewport: Some(Viewport::new(800, 80, 1.0, ColorScheme::Light)),
                style_threading: StyleThreading::Sequential,
                ..Default::default()
            },
        );
        doc.resolve(0.0);
        let id = doc.get_element_by_id("url-bar").expect("url-bar");
        doc.set_focus_to(id);
        assert!(!BrowserApp::is_input_composing(&doc, "url-bar"));

        // Direct byte-range restoration preserves partial selection accurately (no 256-char cap).
        doc.with_text_input(id, |mut driver| {
            driver.select_byte_range(8, 17);
        });
        let range = doc
            .get_node(id)
            .unwrap()
            .element_data()
            .unwrap()
            .text_input_data()
            .unwrap()
            .editor
            .raw_selection()
            .text_range();
        assert_eq!(range, 8..17);

        // Moving past text end lands cleanly at text length.
        doc.with_text_input(id, |mut driver| {
            driver.move_to_point(9999.0, 10.0);
        });
        let end_range = doc
            .get_node(id)
            .unwrap()
            .element_data()
            .unwrap()
            .text_input_data()
            .unwrap()
            .editor
            .raw_selection()
            .text_range();
        assert_eq!(end_range, 44..44);
    }

    #[test]
    fn safe_base_url_prevents_blitz_relative_stylesheet_panic() {
        assert_eq!(safe_blitz_base_url("https://example.com/a"), "https://example.com/a");
        assert_eq!(safe_blitz_base_url("rust://home"), "rust://home");
        assert_eq!(safe_blitz_base_url("<!DOCTYPE html>"), "https://invalid.local/");
        assert_eq!(safe_blitz_base_url("data:text/html,hi"), "https://invalid.local/");

        let html = r#"<!DOCTYPE html><html><head><link rel="stylesheet" href="/a/b.css"></head><body>hi</body></html>"#;
        let doc = HtmlDocument::from_html(
            html,
            DocumentConfig {
                viewport: Some(Viewport::new(800, 600, 1.0, ColorScheme::Light)),
                base_url: Some(safe_blitz_base_url("<!DOCTYPE html>")),
                style_threading: StyleThreading::Sequential,
                ..Default::default()
            },
        );
        assert!(doc.base_url().as_str().starts_with("https://invalid.local/"));
    }
}
