//! Small free functions: window styling, URL input, key/pointer event construction.

use blitz_html::HtmlDocument;
use blitz_traits::events::{
    BlitzKeyEvent, BlitzPointerEvent, BlitzPointerId, BlitzWheelDelta, KeyState, MouseEventButton, MouseEventButtons,
    PointerCoords, PointerDetails,
};
use keyboard_types::{Code, Key, Location, Modifiers as KbtModifiers};
use std::time::Instant;
use url::Url;
use winit::cursor::CursorIcon;
use winit::event::{ButtonSource, MouseButton, MouseScrollDelta};
use winit::window::{ResizeDirection, WindowAttributes};
use wry::WebView;

/// Width (logical px) of the invisible resize frame around the frameless window.
pub(super) const RESIZE_EDGE: u32 = 5;

/// Text-editing / shortcut modifier: Cmd on macOS, Ctrl elsewhere (matches Blitz).
#[cfg(target_os = "macos")]
pub(super) const ACTION_MOD: KbtModifiers = KbtModifiers::META;
#[cfg(not(target_os = "macos"))]
pub(super) const ACTION_MOD: KbtModifiers = KbtModifiers::CONTROL;

/// True if the platform's primary shortcut modifier is held (Cmd on macOS, Ctrl elsewhere).
pub(super) fn primary_modifier(state: winit::keyboard::ModifiersState) -> bool {
    if cfg!(target_os = "macos") {
        state.meta_key()
    } else {
        state.control_key()
    }
}

/// Gives the main window keyboard focus (`activate`: also bring it to the front).
///
/// winit's `focus_window` only activates the window. Once a child WebView had focus (or was
/// destroyed while focused), Windows delivers keys to an active window without a focused
/// control as `WM_SYSCHAR`, and every keystroke plays the error "ding". `SetFocus` fixes that.
pub(super) fn focus_main_window(win: &dyn winit::window::Window, activate: bool) {
    if activate {
        win.focus_window();
        #[cfg(target_os = "macos")]
        if let Some(mtm) = objc2::MainThreadMarker::new() {
            use objc2_app_kit::NSApplication;
            use objc2_foundation::NSObjectProtocol;
            let app = NSApplication::sharedApplication(mtm);
            // macOS 14+ ignores deprecated activateIgnoringOtherApps when another app is frontmost.
            if app.respondsToSelector(objc2::sel!(activate)) {
                app.activate();
            } else {
                #[allow(deprecated)]
                app.activateIgnoringOtherApps(true);
            }
        }
    }
    #[cfg(target_os = "windows")]
    {
        use wry::raw_window_handle::{HasWindowHandle, RawWindowHandle};
        #[link(name = "user32")]
        unsafe extern "system" {
            fn SetFocus(hwnd: isize) -> isize;
            fn GetForegroundWindow() -> isize;
        }
        if let Ok(handle) = win.window_handle()
            && let RawWindowHandle::Win32(h) = handle.as_raw()
        {
            let hwnd = h.hwnd.get();
            // Never steal focus from another app when we weren't asked to activate.
            unsafe {
                if activate || GetForegroundWindow() == hwnd {
                    SetFocus(hwnd);
                }
            }
        }
    }
}

/// Raw Win32 handle of a winit window (for Win32 calls such as the agent's screenshot).
pub(super) fn window_hwnd(win: &dyn winit::window::Window) -> Option<isize> {
    use wry::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    match win.window_handle().ok()?.as_raw() {
        RawWindowHandle::Win32(h) => Some(h.hwnd.get()),
        _ => None,
    }
}

/// Captures pointer input onto the main window (so sidebar sash dragging keeps tracking even if
/// the cursor crosses over a child WebView2 HWND or outside the window).
pub(super) fn capture_mouse(win: &dyn winit::window::Window) {
    #[cfg(target_os = "windows")]
    {
        use wry::raw_window_handle::{HasWindowHandle, RawWindowHandle};
        #[link(name = "user32")]
        unsafe extern "system" {
            fn SetCapture(hwnd: isize) -> isize;
        }
        if let Ok(handle) = win.window_handle()
            && let RawWindowHandle::Win32(h) = handle.as_raw()
        {
            unsafe {
                SetCapture(h.hwnd.get());
            }
        }
    }
    #[cfg(not(target_os = "windows"))]
    let _ = win;
}

pub(super) fn release_mouse_capture() {
    #[cfg(target_os = "windows")]
    {
        #[link(name = "user32")]
        unsafe extern "system" {
            fn ReleaseCapture() -> i32;
        }
        unsafe {
            ReleaseCapture();
        }
    }
}

/// True when the main winit window itself currently owns OS keyboard focus (not a child WebView2
/// HWND or another application). Used so clicking `#url-bar` after interacting with a JS-mode
/// WebView2 page is reliably treated as an unfocused first click (select-all).
pub(super) fn main_window_has_keyboard_focus(win: &dyn winit::window::Window) -> bool {
    #[cfg(target_os = "windows")]
    {
        use wry::raw_window_handle::{HasWindowHandle, RawWindowHandle};
        #[link(name = "user32")]
        unsafe extern "system" {
            fn GetFocus() -> isize;
        }
        if let Ok(handle) = win.window_handle()
            && let RawWindowHandle::Win32(h) = handle.as_raw()
        {
            return unsafe { GetFocus() == h.hwnd.get() };
        }
        true
    }
    #[cfg(not(target_os = "windows"))]
    {
        win.has_focus()
    }
}

/// Dangerous executable / script extensions that must never auto-download or auto-launch.
pub(super) fn is_dangerous_download_ext(filename: &str) -> bool {
    let trimmed = filename.trim().trim_end_matches(['.', ' ', '\t']);
    let Some((_, ext)) = trimmed.rsplit_once('.') else {
        return false;
    };
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "exe"
            | "msi"
            | "msp"
            | "bat"
            | "cmd"
            | "com"
            | "pif"
            | "scr"
            | "ps1"
            | "vbs"
            | "vbe"
            | "js"
            | "jse"
            | "wsf"
            | "wsh"
            | "hta"
            | "lnk"
            | "reg"
            | "dll"
            | "cpl"
            | "jar"
            | "app"
            | "command"
            | "sh"
            | "dmg"
            | "pkg"
            | "mpkg"
            | "mobileconfig"
            | "terminal"
            | "inetloc"
            | "webloc"
            | "scpt"
            | "workflow"
            | "action"
            | "msc"
            | "diagcab"
            | "search-ms"
            | "library-ms"
            | "py"
            | "pyw"
            | "jnlp"
            | "docm"
            | "xlsm"
            | "pptm"
            | "mht"
            | "mhtml"
            | "website"
            // Packaged apps, disk images (bypass Mark-of-the-Web), and other shell-launchable formats.
            | "msix"
            | "msixbundle"
            | "appx"
            | "appxbundle"
            | "appinstaller"
            | "iso"
            | "img"
            | "vhd"
            | "vhdx"
            | "chm"
            | "url"
            | "scf"
            | "xll"
            | "psm1"
            | "psd1"
            | "settingcontent-ms"
            | "application"
            | "gadget"
            | "inf"
            | "sct"
            | "wsc"
    )
}

/// Best-effort human-readable filename from a download path or URL.
pub(super) fn download_display_name(path: Option<&std::path::Path>, url: &str) -> String {
    if let Some(name) = path
        .and_then(|p| p.file_name())
        .and_then(|n| n.to_str())
        .filter(|s| !s.is_empty())
    {
        return name.to_string();
    }
    if let Ok(parsed) = Url::parse(url)
        && let Some(seg) = parsed.path_segments().and_then(|mut s| s.next_back())
        && !seg.is_empty()
    {
        return url::form_urlencoded::parse(format!("k={seg}").as_bytes())
            .next()
            .map(|(_, v)| v.into_owned())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| seg.to_string());
    }
    "download".to_string()
}

/// Opens a completed non-executable downloaded file with the OS default application.
pub(super) fn open_downloaded_file(path: &std::path::Path) -> bool {
    if !path.is_file() {
        return false;
    }
    if let Some(name) = path.file_name().and_then(|n| n.to_str())
        && is_dangerous_download_ext(name)
    {
        return false;
    }
    open_default(path)
}

pub(super) fn open_default(path: &std::path::Path) -> bool {
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::ffi::OsStrExt;
        #[link(name = "shell32")]
        unsafe extern "system" {
            fn ShellExecuteW(
                hwnd: isize,
                lp_operation: *const u16,
                lp_file: *const u16,
                lp_parameters: *const u16,
                lp_directory: *const u16,
                n_show_cmd: i32,
            ) -> isize;
        }
        let op: Vec<u16> = "open\0".encode_utf16().collect();
        let file: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
        let res = unsafe { ShellExecuteW(0, op.as_ptr(), file.as_ptr(), std::ptr::null(), std::ptr::null(), 1) };
        res > 32
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open").arg(path).spawn().is_ok()
    }
    #[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
    {
        std::process::Command::new("xdg-open").arg(path).spawn().is_ok()
    }
}

/// Reveals a downloaded file in the OS file manager (Explorer / Finder), selecting it.
pub(super) fn reveal_in_file_manager(path: &std::path::Path) -> bool {
    #[cfg(target_os = "windows")]
    {
        if path.exists() {
            let mut arg = std::ffi::OsString::from("/select,");
            arg.push(path.as_os_str());
            return std::process::Command::new("explorer.exe").arg(arg).spawn().is_ok();
        }
        if let Some(parent) = path.parent().filter(|p| p.is_dir()) {
            return std::process::Command::new("explorer.exe").arg(parent).spawn().is_ok();
        }
        open_downloads_folder()
    }
    #[cfg(target_os = "macos")]
    {
        if path.exists() {
            std::process::Command::new("open").arg("-R").arg(path).spawn().is_ok()
        } else {
            open_downloads_folder()
        }
    }
    #[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
    {
        let dir = path.parent().filter(|p| p.is_dir());
        if let Some(d) = dir {
            std::process::Command::new("xdg-open").arg(d).spawn().is_ok()
        } else {
            open_downloads_folder()
        }
    }
}

/// Opens the user's Downloads folder in the OS file manager.
pub(super) fn open_downloads_folder() -> bool {
    let dir = std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(|h| std::path::PathBuf::from(h).join("Downloads"));
    let Some(dir) = dir.filter(|d| d.is_dir()) else {
        return false;
    };
    #[cfg(target_os = "windows")]
    {
        std::process::Command::new("explorer.exe").arg(dir).spawn().is_ok()
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open").arg(dir).spawn().is_ok()
    }
    #[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
    {
        std::process::Command::new("xdg-open").arg(dir).spawn().is_ok()
    }
}

/// Lets cached `file://` favicons decode before a freshly built UI document is shown, so
/// icons don't flicker on every chrome rebuild. Bounded to 25 ms, and skips icon URLs that
/// previously failed to decode so corrupt cached files never stall the UI thread.
pub(super) fn wait_for_images(doc: &mut HtmlDocument) {
    use std::collections::HashSet;
    use std::sync::{Mutex, OnceLock};
    static BROKEN_SRCS: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    let broken = BROKEN_SRCS.get_or_init(|| Mutex::new(HashSet::new()));

    let deadline = Instant::now() + std::time::Duration::from_millis(60);
    loop {
        doc.handle_messages();
        let pending_srcs: Vec<String> = {
            let guard = broken.lock().ok();
            doc.tree()
                .iter()
                .filter_map(|(_, node)| {
                    let el = node.element_data()?;
                    if &*el.name.local != "img" || el.image_data().is_some() {
                        return None;
                    }
                    let src = el.attr(blitz_dom::LocalName::from("src")).unwrap_or_default();
                    if guard.as_ref().is_some_and(|set| set.contains(src)) {
                        return None;
                    }
                    Some(src.to_string())
                })
                .collect()
        };
        if pending_srcs.is_empty() {
            break;
        }
        if Instant::now() >= deadline {
            if let Ok(mut guard) = broken.lock() {
                // Bounded: forgetting old entries only costs one more 25 ms wait per icon.
                if guard.len() > 1024 {
                    guard.clear();
                }
                for src in pending_srcs {
                    if !src.is_empty() {
                        guard.insert(src);
                    }
                }
            }
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
}

/// Screen position (physical px) of the main window's client-area origin.
///
/// On Windows this asks the OS directly (`ClientToScreen`), which stays correct after
/// Win+Arrow snapping, DPI changes and invisible resize borders; `surface_position()` can
/// lag behind in those cases and made popups open in the wrong place.
pub(super) fn client_origin_on_screen(win: &dyn winit::window::Window) -> winit::dpi::PhysicalPosition<i32> {
    #[cfg(target_os = "windows")]
    {
        use wry::raw_window_handle::{HasWindowHandle, RawWindowHandle};
        #[repr(C)]
        struct Point {
            x: i32,
            y: i32,
        }
        #[link(name = "user32")]
        unsafe extern "system" {
            fn ClientToScreen(hwnd: isize, point: *mut Point) -> i32;
        }
        if let Ok(handle) = win.window_handle()
            && let RawWindowHandle::Win32(h) = handle.as_raw()
        {
            let mut p = Point { x: 0, y: 0 };
            if unsafe { ClientToScreen(h.hwnd.get(), &mut p) } != 0 {
                return winit::dpi::PhysicalPosition::new(p.x, p.y);
            }
        }
    }
    let inner = win.surface_position();
    // winit 0.31's `surface_position()` is relative to the window frame, not the desktop.
    match win.outer_position() {
        Ok(outer) => winit::dpi::PhysicalPosition::new(outer.x + inner.x, outer.y + inner.y),
        Err(_) => inner,
    }
}

/// Returns whether the primary mouse button is currently held down at the OS level.
#[cfg(target_os = "windows")]
pub(super) fn is_primary_mouse_button_down() -> bool {
    #[link(name = "user32")]
    unsafe extern "system" {
        fn GetAsyncKeyState(vkey: i32) -> i16;
        fn GetSystemMetrics(index: i32) -> i32;
    }
    const VK_LBUTTON: i32 = 0x01;
    const VK_RBUTTON: i32 = 0x02;
    const SM_SWAPBUTTON: i32 = 23;
    unsafe {
        let vkey = if GetSystemMetrics(SM_SWAPBUTTON) != 0 {
            VK_RBUTTON
        } else {
            VK_LBUTTON
        };
        GetAsyncKeyState(vkey) < 0
    }
}

#[cfg(not(target_os = "windows"))]
pub(super) fn is_primary_mouse_button_down() -> bool {
    true
}

/// The JS-mode WebView is destroyed when evicted from the parked LRU pool, which would drop its
/// session cookies (i.e. log the user out). Promote them to 30-day persistent cookies first so
/// logins survive tab eviction and restarts.
#[cfg(target_os = "macos")]
pub(super) fn persist_session_cookies(wv: &WebView) {
    use wry::WebViewExtDarwin;
    wv.persist_session_cookies(wry::cookie::time::Duration::days(30));
}

#[cfg(not(target_os = "macos"))]
pub(super) fn persist_session_cookies(wv: &WebView) {
    let Ok(cookies) = wv.cookies() else {
        return;
    };
    for cookie in cookies {
        if cookie.expires_datetime().is_none() && cookie.max_age().is_none() {
            let mut kept = cookie.clone();
            kept.set_max_age(wry::cookie::time::Duration::days(30));
            let _ = wv.set_cookie(&kept);
        }
    }
}

/// Freezes a hidden background WebView (`TrySuspend` + `MemoryUsageTargetLevel::Low` on Windows)
/// so keeping up to 5 parked JS tabs uses minimal working-set memory and 0% CPU.
pub(super) fn suspend_webview(wv: &WebView) {
    #[cfg(target_os = "windows")]
    {
        use wry::{MemoryUsageLevel, WebViewExtWindows};
        let _ = wv.set_memory_usage_level(MemoryUsageLevel::Low);
    }
    #[cfg(not(target_os = "windows"))]
    let _ = wv;
}

/// Wakes a parked WebView back to normal execution and memory target level before showing it.
pub(super) fn resume_webview(wv: &WebView) {
    #[cfg(target_os = "windows")]
    {
        use wry::{MemoryUsageLevel, WebViewExtWindows};
        let _ = wv.set_memory_usage_level(MemoryUsageLevel::Normal);
    }
    #[cfg(not(target_os = "windows"))]
    let _ = wv;
}

/// WebView2 only fills its own child bounds when a page goes fullscreen (YouTube ⛶). Report
/// WebView2's own state so the app can fullscreen the window; a page can't fake it with a
/// message, and Esc (handled by WebView2) always exits.
#[cfg(target_os = "windows")]
pub(super) fn watch_fullscreen(wv: &WebView, tab_id: u64, bus: super::bus::AppBus) {
    use webview2_com::ContainsFullScreenElementChangedEventHandler;
    use wry::WebViewExtWindows;
    let handler = ContainsFullScreenElementChangedEventHandler::create(Box::new(move |sender, _| {
        if let Some(sender) = sender {
            let mut on = windows_core::BOOL::default();
            unsafe { sender.ContainsFullScreenElement(&mut on)? };
            bus.send(super::AppEvent::WebViewFullscreen {
                tab_id,
                on: on.as_bool(),
            });
        }
        Ok(())
    }));
    let mut token = 0i64;
    // The handler lives as long as the WebView; no need to remove it.
    let _ = unsafe { wv.webview().add_ContainsFullScreenElementChanged(&handler, &mut token) };
}

/// Adds "Translate this page" / "Show original" to a WebView's right-click menu on the page
/// itself (not on links, images or selections), after Back/Forward/Reload like Chrome.
#[cfg(target_os = "windows")]
pub(super) fn add_translate_menu(
    wv: &WebView,
    tab_id: u64,
    translated: std::sync::Arc<std::sync::atomic::AtomicBool>,
    bus: super::bus::AppBus,
) {
    use webview2_com::Microsoft::Web::WebView2::Win32::*;
    use webview2_com::{ContextMenuRequestedEventHandler, CustomItemSelectedEventHandler};
    use windows_core::{HSTRING, Interface};
    use wry::WebViewExtWindows;
    let core = wv.webview();
    let (Ok(core11), Ok(core2)) = (core.cast::<ICoreWebView2_11>(), core.cast::<ICoreWebView2_2>()) else {
        return;
    };
    let Some(env) = unsafe { core2.Environment() }
        .ok()
        .and_then(|e| e.cast::<ICoreWebView2Environment9>().ok())
    else {
        return;
    };
    let handler = ContextMenuRequestedEventHandler::create(Box::new(move |_, args| {
        let Some(args) = args else { return Ok(()) };
        let mut kind = COREWEBVIEW2_CONTEXT_MENU_TARGET_KIND::default();
        unsafe { args.ContextMenuTarget()?.Kind(&mut kind)? };
        if kind != COREWEBVIEW2_CONTEXT_MENU_TARGET_KIND_PAGE {
            return Ok(());
        }
        let label = if translated.load(std::sync::atomic::Ordering::Relaxed) {
            tr!("원문 보기")
        } else {
            tr!("이 페이지 번역")
        };
        let item = unsafe {
            env.CreateContextMenuItem(&HSTRING::from(label), None, COREWEBVIEW2_CONTEXT_MENU_ITEM_KIND_COMMAND)?
        };
        let bus = bus.clone();
        let mut token = 0i64;
        unsafe {
            item.add_CustomItemSelected(
                &CustomItemSelectedEventHandler::create(Box::new(move |_, _| {
                    bus.send(super::AppEvent::TranslateTab { tab_id });
                    Ok(())
                })),
                &mut token,
            )?;
            let items = args.MenuItems()?;
            let mut count = 0u32;
            items.Count(&mut count)?;
            items.InsertValueAtIndex(count.min(3), &item)?;
        }
        Ok(())
    }));
    let mut token = 0i64;
    let _ = unsafe { core11.add_ContextMenuRequested(&handler, &mut token) };
}

/// True for external web URLs (`http://` or `https://`).
pub(super) fn is_web_http_url(url: &str) -> bool {
    Url::parse(url)
        .ok()
        .is_some_and(|u| matches!(u.scheme(), "http" | "https") && u.host_str().is_some())
}

/// The URL's last path segment has an executable / script extension.
pub(super) fn url_is_dangerous_download(url: &str) -> bool {
    Url::parse(url)
        .ok()
        .and_then(|u| u.path_segments().and_then(|mut s| s.next_back()).map(str::to_string))
        .is_some_and(|last| is_dangerous_download_ext(&last))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum PopupKind {
    /// WebView2/WKWebView's own popup: keeps `window.opener` for sign-in flows.
    Native,
    /// A new browser window of our own (address bar, download blocking).
    Window,
    /// A new tab, like Chrome does for `target="_blank"` links.
    Tab,
}

/// Where a page's new-window request opens: sign-in popups natively, other sized
/// `window.open` popups as a browser window, everything else as a tab.
pub(super) fn popup_kind(url: &str, has_window_features: bool) -> PopupKind {
    if cfg!(any(target_os = "windows", target_os = "macos")) && wants_native_popup(url, has_window_features) {
        PopupKind::Native
    } else if has_window_features && is_web_http_url(url) {
        PopupKind::Window
    } else {
        PopupKind::Tab
    }
}

/// Should `window.open` get a real popup window (keeps `window.opener` / `window.close()`) instead
/// of a new tab? Sign-in popups talk back to their opener, so a detached tab ends up blank.
/// Never opens an unmanaged native popup for arbitrary URLs or executable downloads.
pub(super) fn wants_native_popup(url: &str, has_window_features: bool) -> bool {
    const AUTH_HOSTS: &[&str] = &[
        "accounts.google.com",
        "login.microsoftonline.com",
        "login.live.com",
        "appleid.apple.com",
        "kauth.kakao.com",
        "nid.naver.com",
        "api.twitter.com",
        "discord.com",
        "login.salesforce.com",
    ];
    if url == "about:blank" {
        return true;
    }
    let Ok(parsed) = Url::parse(url) else {
        return false;
    };
    if !matches!(parsed.scheme(), "http" | "https") {
        return false;
    }
    if parsed
        .path_segments()
        .and_then(|mut s| s.next_back())
        .is_some_and(is_dangerous_download_ext)
    {
        return false;
    }
    let Some(host) = parsed.host_str().map(str::to_ascii_lowercase) else {
        return false;
    };
    let path_and_query = format!(
        "{}?{}",
        parsed.path().to_ascii_lowercase(),
        parsed.query().unwrap_or("").to_ascii_lowercase()
    );
    // Naver Pay checkout popups report the result back through `window.opener`; a detached
    // window/tab leaves the merchant page waiting forever.
    let naver_pay = host == "pay.naver.com"
        || host.ends_with(".pay.naver.com")
        || host == "naverpay.com"
        || host.ends_with(".naverpay.com");
    if naver_pay
        || AUTH_HOSTS.contains(&host.as_str())
        || (host == "github.com" && path_and_query.contains("/login/oauth"))
        || ((host == "facebook.com" || host.ends_with(".facebook.com")) && path_and_query.contains("/dialog/"))
        || host.ends_with(".okta.com")
        || host.ends_with(".auth0.com")
        || host.starts_with("sso.")
        || host.starts_with("id.")
        || host.starts_with("auth.")
        || host.starts_with("login.")
        || host.starts_with("accounts.")
    {
        return true;
    }
    has_window_features
        && [
            "/oauth",
            "/authorize",
            "/signin",
            "/sign-in",
            "/login",
            "/sso",
            "/saml",
            "/openid",
            "/auth/",
        ]
        .iter()
        .any(|p| path_and_query.contains(p))
}

/// Hosts whose sign-in / app flows only work with a real JS engine and the Windows account SSO
/// (Microsoft Entra Conditional Access checks device compliance via WebView2's OS-account SSO).
pub(super) fn requires_js_engine(url: &str) -> bool {
    // PDFs always open in the embedded pdf.js annotator (search, zoom, thumbnails, annotate, save).
    if crate::pdfjs::is_pdf_url(url) {
        return true;
    }
    let lower = url.to_ascii_lowercase();
    if [
        "/protocol/openid-connect/",
        "/oauth2/authorize",
        "/oauth/authorize",
        "/oauth2/callback",
        "/saml2",
        "/adfs/ls",
        "code_challenge=",
        "samlrequest=",
    ]
    .iter()
    .any(|p| lower.contains(p))
    {
        return true;
    }
    const JS_HOSTS: &[&str] = &[
        "login.microsoftonline.com",
        "login.microsoft.com",
        "login.live.com",
        "microsoft365.com",
        "office.com",
        "cloud.microsoft",
        "copilot.microsoft.com",
        "sharepoint.com",
        "teams.microsoft.com",
        "outlook.office.com",
        "accounts.google.com",
        // UA-sniffs and redirects Blitz to /unsupported_browser; JS-only SPA anyway.
        "highspot.com",
        // GitHub uses <react-app>/<react-partial> custom elements, Primer @layer CSS, and
        // multi-theme stylesheets that require JS hydration to render code/file trees properly.
        "github.com",
        "gist.github.com",
        // Naver services (www, mail, nid, cafe, blog, pay) share login cookies in WebView2;
        // fetching mail.naver.com via Blitz first lacks WebView2 cookies and bounces to nidlogin.
        "naver.com",
        // Google Search no longer serves results without JavaScript.
        "www.google.com",
        // AI & modern web apps requiring full JS, WebView2 session cookies, or Cloudflare turnstile/cookie gates.
        "claude.ai",
        "claude.com",
        "chatgpt.com",
        "openai.com",
        "gemini.google.com",
        "perplexity.ai",
        "notion.so",
        "linear.app",
        "figma.com",
        "slack.com",
        "discord.com",
        "youtube.com",
        "x.com",
    ];
    let Some(host) = Url::parse(url).ok().and_then(|u| u.host_str().map(str::to_owned)) else {
        return false;
    };
    JS_HOSTS.iter().any(|d| {
        host.strip_suffix(d)
            .is_some_and(|rest| rest.is_empty() || rest.ends_with('.'))
    })
}

pub(super) fn resize_cursor(dir: ResizeDirection) -> CursorIcon {
    match dir {
        ResizeDirection::East | ResizeDirection::West => CursorIcon::EwResize,
        ResizeDirection::North | ResizeDirection::South => CursorIcon::NsResize,
        ResizeDirection::NorthEast | ResizeDirection::SouthWest => CursorIcon::NeswResize,
        ResizeDirection::NorthWest | ResizeDirection::SouthEast => CursorIcon::NwseResize,
    }
}

pub(super) fn synthetic_key(key: Key, code: Code, modifiers: KbtModifiers) -> BlitzKeyEvent {
    BlitzKeyEvent {
        key,
        code,
        modifiers,
        location: Location::Standard,
        is_auto_repeating: false,
        is_composing: false,
        state: KeyState::Pressed,
        text: None,
    }
}

pub(super) fn pointer_event(
    id: BlitzPointerId,
    is_primary: bool,
    coords: PointerCoords,
    button: MouseEventButton,
    buttons: MouseEventButtons,
    mods: KbtModifiers,
    details: PointerDetails,
) -> BlitzPointerEvent {
    BlitzPointerEvent {
        id,
        is_primary,
        coords,
        button,
        buttons,
        mods,
        details,
        element: Default::default(),
        active_pointers: Default::default(),
    }
}

pub(super) fn mouse_button(button: &ButtonSource) -> MouseEventButton {
    match button {
        ButtonSource::Mouse(MouseButton::Left) => MouseEventButton::Main,
        ButtonSource::Mouse(MouseButton::Right) => MouseEventButton::Secondary,
        ButtonSource::Mouse(_) => MouseEventButton::Auxiliary,
        _ => MouseEventButton::Main,
    }
}

pub(super) fn wheel_delta(delta: MouseScrollDelta) -> BlitzWheelDelta {
    match delta {
        MouseScrollDelta::LineDelta(x, y) => BlitzWheelDelta::Lines(x as f64, y as f64),
        MouseScrollDelta::PixelDelta(p) => BlitzWheelDelta::Pixels(p.x, p.y),
        _ => BlitzWheelDelta::Pixels(0.0, 0.0),
    }
}

/// Pointer coordinates for a document drawn at the window's top-left (no zoom / offset).
pub(super) fn plain_coords(x: f32, y: f32, scroll_x: f32, scroll_y: f32) -> PointerCoords {
    PointerCoords {
        screen_x: x,
        screen_y: y,
        client_x: x,
        client_y: y,
        page_x: x + scroll_x,
        page_y: y + scroll_y,
    }
}

/// 64x64 RGBA app icon generated by `assets/make_icon.py`.
pub(super) fn app_icon() -> Option<winit::icon::Icon> {
    const RGBA: &[u8] = include_bytes!("../../assets/icon_64.rgba");
    winit::icon::RgbaIcon::new(RGBA.to_vec(), 64, 64).ok().map(Into::into)
}

/// Windows: frameless (our own title bar/buttons) with Windows 11 shadow + rounded corners.
/// macOS: native traffic lights over a transparent, full-size-content title bar.
/// Other platforms: native decorations.
pub(super) fn main_window_style(attrs: WindowAttributes) -> WindowAttributes {
    #[cfg(target_os = "windows")]
    {
        use winit::platform::windows::{CornerPreference, WindowAttributesWindows};
        attrs.with_decorations(false).with_platform_attributes(Box::new(
            WindowAttributesWindows::default()
                .with_undecorated_shadow(true)
                .with_corner_preference(CornerPreference::Round),
        ))
    }
    #[cfg(target_os = "macos")]
    {
        use winit::platform::macos::WindowAttributesMacOS;
        attrs.with_platform_attributes(Box::new(
            WindowAttributesMacOS::default()
                .with_titlebar_transparent(true)
                .with_title_hidden(true)
                .with_fullsize_content_view(true),
        ))
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        attrs
    }
}

pub(super) fn popup_window_style(attrs: WindowAttributes) -> WindowAttributes {
    #[cfg(target_os = "windows")]
    {
        use winit::platform::windows::{CornerPreference, WindowAttributesWindows};
        attrs.with_platform_attributes(Box::new(
            WindowAttributesWindows::default()
                .with_undecorated_shadow(true)
                .with_corner_preference(CornerPreference::Round),
        ))
    }
    #[cfg(not(target_os = "windows"))]
    {
        attrs
    }
}

/// A CLI/forwarded argument -> URL: existing local files become `file://`, the rest is normalized.
pub(super) fn arg_to_url(arg: &str) -> String {
    match std::path::absolute(arg).ok().filter(|p| p.is_file()) {
        Some(abs) => url::Url::from_file_path(abs).map_or_else(|_| arg.to_string(), String::from),
        None => normalize_url_input(arg),
    }
}

pub(super) fn normalize_url_input(raw: &str) -> String {
    normalize_url_input_with(raw, crate::prefs::SearchEngine::Google)
}

pub(super) fn normalize_url_input_with(raw: &str, engine: crate::prefs::SearchEngine) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return "rust://home".to_string();
    }
    let lower = trimmed.to_ascii_lowercase();
    for scheme in ["http://", "https://", "file://"] {
        if lower.starts_with(scheme) {
            return format!("{scheme}{}", &trimmed[scheme.len()..]);
        }
    }
    if lower.starts_with("rust://") {
        // Internal routes are matched case-sensitively, while query/fragment params (URLs, paths) keep case.
        let split = trimmed.find(['?', '#']).unwrap_or(trimmed.len());
        return format!("{}{}", trimmed[..split].to_ascii_lowercase(), &trimmed[split..]);
    }
    // Dangerous or external-handler schemes never navigate directly:
    // route them to web search instead of fetching them as documents.
    // (about:/mailto:/javascript:/data: passthrough was an XSS/navigation bug.)
    for scheme in ["about:", "mailto:", "javascript:", "data:", "tel:", "sms:"] {
        if lower.starts_with(scheme) {
            let encoded: String = url::form_urlencoded::byte_serialize(trimmed.as_bytes()).collect();
            return engine.search_url(&encoded);
        }
    }
    if !trimmed.contains(char::is_whitespace) {
        let host_part = trimmed.split(['/', '?', '#']).next().unwrap_or(trimmed);
        let host_no_port = host_part.split(':').next().unwrap_or(host_part);
        if host_no_port.eq_ignore_ascii_case("localhost") || host_no_port == "127.0.0.1" {
            return format!("http://{trimmed}");
        }
        if trimmed.contains('.') {
            return format!("https://{trimmed}");
        }
    }
    let encoded: String = url::form_urlencoded::byte_serialize(trimmed.as_bytes()).collect();
    engine.search_url(&encoded)
}

/// Window title suffix of a normal browser window; `--popup` windows use a different one so a
/// dragged tab is never dropped into a window without a tab strip.
pub(super) const WINDOW_TITLE_SUFFIX: &str = "Rust Clean Browser";

/// Screen position of the mouse cursor in physical pixels.
#[cfg(target_os = "windows")]
pub(super) fn cursor_screen_pos() -> Option<(i32, i32)> {
    #[repr(C)]
    struct Point {
        x: i32,
        y: i32,
    }
    #[link(name = "user32")]
    unsafe extern "system" {
        fn GetCursorPos(p: *mut Point) -> i32;
    }
    let mut p = Point { x: 0, y: 0 };
    (unsafe { GetCursorPos(&mut p) } != 0).then_some((p.x, p.y))
}

#[cfg(not(target_os = "windows"))]
pub(super) fn cursor_screen_pos() -> Option<(i32, i32)> {
    None
}

/// Another browser window whose tab strip is under the cursor (the topmost window there,
/// skipping `own`): `(its process id, cursor screen x)`.
#[cfg(target_os = "windows")]
pub(super) fn tab_strip_window_at_cursor(own: &dyn winit::window::Window) -> Option<(u32, i32)> {
    use wry::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    #[repr(C)]
    #[derive(Default)]
    struct Rect {
        l: i32,
        t: i32,
        r: i32,
        b: i32,
    }
    #[repr(C)]
    struct Point {
        x: i32,
        y: i32,
    }
    #[link(name = "user32")]
    unsafe extern "system" {
        fn GetTopWindow(hwnd: isize) -> isize;
        fn GetWindow(hwnd: isize, cmd: u32) -> isize;
        fn IsWindowVisible(hwnd: isize) -> i32;
        fn IsIconic(hwnd: isize) -> i32;
        fn GetWindowRect(hwnd: isize, r: *mut Rect) -> i32;
        fn ClientToScreen(hwnd: isize, p: *mut Point) -> i32;
        fn GetDpiForWindow(hwnd: isize) -> u32;
        fn GetWindowTextW(hwnd: isize, buf: *mut u16, len: i32) -> i32;
        fn GetWindowThreadProcessId(hwnd: isize, pid: *mut u32) -> u32;
    }
    const GW_HWNDNEXT: u32 = 2;
    let RawWindowHandle::Win32(h) = own.window_handle().ok()?.as_raw() else {
        return None;
    };
    let own = h.hwnd.get();
    let (cx, cy) = cursor_screen_pos()?;
    let mut hwnd = unsafe { GetTopWindow(0) };
    while hwnd != 0 {
        let mut r = Rect::default();
        let hit = hwnd != own
            && unsafe { IsWindowVisible(hwnd) } != 0
            && unsafe { IsIconic(hwnd) } == 0
            && unsafe { GetWindowRect(hwnd, &mut r) } != 0
            && (r.l..r.r).contains(&cx)
            && (r.t..r.b).contains(&cy);
        if hit {
            let mut buf = [0u16; 512];
            let n = unsafe { GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32) }.max(0) as usize;
            if !String::from_utf16_lossy(&buf[..n]).ends_with(WINDOW_TITLE_SUFFIX) {
                return None; // something else covers the spot
            }
            let mut o = Point { x: 0, y: 0 };
            unsafe { ClientToScreen(hwnd, &mut o) };
            let scale = unsafe { GetDpiForWindow(hwnd) }.max(96) as f64 / 96.0;
            let strip = (crate::chrome_ui::TITLEBAR_HEIGHT as f64 * scale) as i32;
            if !(o.y..o.y + strip).contains(&cy) {
                return None;
            }
            let mut pid = 0u32;
            unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
            return (pid != 0 && pid != std::process::id()).then_some((pid, cx));
        }
        hwnd = unsafe { GetWindow(hwnd, GW_HWNDNEXT) };
    }
    None
}

#[cfg(not(target_os = "windows"))]
pub(super) fn tab_strip_window_at_cursor(_own: &dyn winit::window::Window) -> Option<(u32, i32)> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use blitz_dom::DocumentConfig;
    use blitz_traits::shell::{ColorScheme, Viewport};

    #[test]
    fn pdf_urls_use_js_engine_and_popups_are_detected() {
        assert!(requires_js_engine(
            "https://example.com/files/Report.PDF?download=1#page=3"
        ));
        assert!(requires_js_engine("file:///C:/docs/a.pdf"));
        assert!(!requires_js_engine("https://example.com/pdf-guide.html"));
        assert!(wants_native_popup(
            "https://accounts.google.com/o/oauth2/auth?x=1",
            false
        ));
        assert!(wants_native_popup("about:blank", false));
        assert!(wants_native_popup(
            "https://site.example/oauth/authorize?client_id=1",
            true
        ));
        assert!(!wants_native_popup("https://site.example/x", true));
        assert!(!wants_native_popup("https://evil.example/payload.exe", true));
        assert!(!wants_native_popup("https://accounts.google.com/payload.exe", true));
        assert!(!wants_native_popup("rust://bookmarks", true));
        assert!(!wants_native_popup("https://site.example/x", false));
        // Sized `window.open` → its own window; plain links → tabs; never a window for rust:/file:.
        assert!(url_is_dangerous_download("https://x.example/setup.EXE"));
        assert!(!url_is_dangerous_download("https://x.example/pay?id=1"));
        assert_eq!(popup_kind("https://site.example/notice", true), PopupKind::Window);
        assert_eq!(popup_kind("https://site.example/notice", false), PopupKind::Tab);
        assert_eq!(popup_kind("rust://bookmarks", true), PopupKind::Tab);
        assert_eq!(popup_kind("file:///C:/x.html", true), PopupKind::Tab);
        assert_eq!(
            popup_kind("https://accounts.google.com/o/oauth2/auth", false),
            PopupKind::Native
        );
        assert_eq!(
            popup_kind("https://orders.pay.naver.com/pc/order/sheet", true),
            PopupKind::Native
        );
        assert!(is_web_http_url("https://example.com/a"));
        assert!(!is_web_http_url("rust://history?clear=1"));
        assert!(!is_web_http_url("file:///C:/Windows/win.ini"));
    }

    #[test]
    fn sign_in_hosts_use_js_engine() {
        assert!(requires_js_engine("https://m365.cloud.microsoft/chat"));
        assert!(requires_js_engine("https://login.microsoftonline.com/common/oauth2"));
        assert!(requires_js_engine("https://contoso.sharepoint.com/sites/x"));
        assert!(requires_js_engine("https://www.google.com/search?q=x"));
        assert!(requires_js_engine("https://github.com/meta/astryx"));
        assert!(requires_js_engine(
            "https://claude.ai/new?redirect=claude.com&via=cookie"
        ));
        assert!(requires_js_engine("https://chatgpt.com/"));
        assert!(requires_js_engine(
            "https://sso.example.org/auth/realms/main/protocol/openid-connect/auth?client_id=app"
        ));
        assert!(!requires_js_engine("https://mail.google.com/"));
        assert!(!requires_js_engine("https://news.ycombinator.com/"));
        assert!(!requires_js_engine("https://notoffice.com/"));
        assert!(!requires_js_engine("rust://home"));
    }

    #[test]
    fn normalizes_urls_and_search_queries() {
        assert_eq!(normalize_url_input(""), "rust://home");
        assert_eq!(normalize_url_input("rust://bookmarks"), "rust://bookmarks");
        assert_eq!(normalize_url_input("example.com"), "https://example.com");
        assert_eq!(normalize_url_input("https://rust-lang.org"), "https://rust-lang.org");
        assert_eq!(
            normalize_url_input("HTTPS://Example.COM/Path"),
            "https://Example.COM/Path"
        );
        assert_eq!(normalize_url_input("localhost:3000"), "http://localhost:3000");
        assert_eq!(normalize_url_input("127.0.0.1:8080/api"), "http://127.0.0.1:8080/api");
        assert_eq!(
            normalize_url_input("mailto:a@b.com"),
            "https://www.google.com/search?q=mailto%3Aa%40b.com"
        );
        assert_eq!(normalize_url_input("RUST://BOOKMARKS"), "rust://bookmarks");
        assert_eq!(
            normalize_url_input("RUST://BOOKMARKS?del=https://Example.COM/Path"),
            "rust://bookmarks?del=https://Example.COM/Path"
        );
        assert_eq!(
            normalize_url_input("rust://open-js?url=file:///C:/Users/Test/Page.html"),
            "rust://open-js?url=file:///C:/Users/Test/Page.html"
        );
        assert_eq!(
            normalize_url_input("javascript:alert(1)"),
            "https://www.google.com/search?q=javascript%3Aalert%281%29"
        );
        assert_eq!(
            normalize_url_input("rust browser engine"),
            "https://www.google.com/search?q=rust+browser+engine"
        );
    }

    /// Blitz uses wheel-style deltas: a negative `scroll_viewport_by` dy moves the page down,
    /// which `keyboard_scroll` relies on.
    #[test]
    fn negative_viewport_delta_scrolls_down() {
        let mut doc = HtmlDocument::from_html(
            r#"<html><body><div style="height:5000px">tall</div></body></html>"#,
            DocumentConfig {
                viewport: Some(Viewport::new(400, 300, 1.0, ColorScheme::Light)),
                ..Default::default()
            },
        );
        doc.resolve(0.0);
        doc.scroll_viewport_by(0.0, -120.0);
        assert!(doc.viewport_scroll().y > 100.0, "{:?}", doc.viewport_scroll());
    }

    #[test]
    fn dangerous_download_extensions_are_blocked_while_documents_are_allowed() {
        assert!(is_dangerous_download_ext("installer.exe"));
        assert!(is_dangerous_download_ext("evil.exe ."));
        assert!(is_dangerous_download_ext("evil.exe \t.. "));
        assert!(is_dangerous_download_ext("SETUP.MSI"));
        assert!(is_dangerous_download_ext("payload.bat."));
        assert!(is_dangerous_download_ext("bundle.dmg"));
        assert!(is_dangerous_download_ext("setup.pkg"));
        assert!(is_dangerous_download_ext("tool.msc"));
        assert!(is_dangerous_download_ext("script.py"));
        assert!(is_dangerous_download_ext("script.ps1"));
        assert!(is_dangerous_download_ext("macro.vbs"));
        assert!(is_dangerous_download_ext("shortcut.lnk"));
        assert!(is_dangerous_download_ext("App.MSIX"));
        assert!(is_dangerous_download_ext("bundle.iso"));
        assert!(is_dangerous_download_ext("help.chm"));
        assert!(!is_dangerous_download_ext("report.pdf"));
        assert!(!is_dangerous_download_ext("export.xlsx"));
        assert!(!is_dangerous_download_ext("data.csv"));
        assert!(!is_dangerous_download_ext("archive.zip"));
        assert!(!is_dangerous_download_ext("photo.png"));
        assert!(!is_dangerous_download_ext("README"));
        assert_eq!(
            download_display_name(None, "https://example.com/files/quarterly%20report.pdf?dl=1"),
            "quarterly report.pdf"
        );
    }
}
