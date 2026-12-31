<div align="center">

<img src="assets/icon_256.png" width="96" alt="Rust Clean Browser icon" />

# Rust Clean Browser

**A tiny, memory-frugal web browser written in pure Rust — with a built-in AI copilot.**

Standard HTML/CSS renders on the [Blitz](https://github.com/DioxusLabs/blitz) engine (Stylo + Taffy + Parley + Vello CPU) with scripts and trackers stripped out.
When a site really needs JavaScript, one click switches that tab to the system WebView.

[![Release](https://img.shields.io/github/v/release/Hannoah/rust-clean-browser)](https://github.com/Hannoah/rust-clean-browser/releases/latest)
[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)
![Platforms](https://img.shields.io/badge/platform-Windows%2010%2F11%20%7C%20macOS%2011%2B-informational)
![Languages](https://img.shields.io/badge/UI-English%20%7C%20中文%20%7C%20日本語%20%7C%20한국어-brightgreen)

[**Download**](https://github.com/Hannoah/rust-clean-browser/releases/latest) · [Features](#features) · [Shortcuts](#keyboard-shortcuts) · [Build from source](#build-from-source)

<img src="docs/screenshots/home.png" width="860" alt="New tab dashboard with bookmarks bar and live memory meter" />

</div>

## Why

Most pages are documents. They don't need a 400 MB JavaScript runtime to show you text and pictures.
Rust Clean Browser renders them natively in Rust, drops every tab you aren't looking at, and hands the
memory back to the OS — so a dozen open tabs costs about what one tab costs elsewhere.

- **Light on memory** — 23–120 MB working set in our screenshot session (fresh start to a full page with the AI sidebar open). Inactive tabs are unloaded instantly (DOM, styles, layout and images freed), and the working set is trimmed right away.
- **Private by default** — `<script>`, ad iframes and known tracker domains are blocked in Clean mode; the toolbar shows a live count.
- **Never stuck** — JavaScript apps (Gmail, Naver, Microsoft 365…) are detected and opened in JS mode automatically; JS tabs stay suspended in the background instead of reloading.
- **AI built in** — summarize, translate, ask about, or let an agent operate the page, using CLIs you're already signed in to or your own API key.
- **Feels at home** — Chrome bookmarks come over at install, the UI speaks English, 中文, 日本語 and 한국어, and there are Chrome-style shortcuts throughout.

## Install

**[Download the latest release](https://github.com/Hannoah/rust-clean-browser/releases/latest)**

| Platform | How |
| :--- | :--- |
| **Windows 10/11** | Run `RustCleanBrowser-Setup-<version>-x64.exe`. No admin rights needed. Leave **“Import my Chrome bookmarks”** checked and your bookmarks are waiting on first launch. Prefer no install? Use the `portable.zip`. |
| **macOS 11+ (Apple Silicon)** | Paste in Terminal — installs without the Gatekeeper prompt and imports Chrome bookmarks:<br>`curl -fsSL https://raw.githubusercontent.com/Hannoah/rust-clean-browser/main/scripts/install-mac.sh \| bash`<br>Or open the `.dmg` and drag the app to Applications. |

> Builds are not code-signed yet. On Windows, SmartScreen may ask: choose **More info → Run anyway**. On macOS (dmg install), use **System Settings → Privacy & Security → Open Anyway**.

### Bring your Chrome bookmarks

- **Windows installer** — the *Import my Chrome bookmarks* box (shown when Chrome is installed) copies the Chrome profile with the most bookmarks. Chrome itself is never modified.
- **First launch** — if nothing was imported yet, a welcome page lists every Chrome, Edge and Whale profile **by its real name** with a one-click import button, plus a language picker.
- **Any time** — command palette (`Ctrl+K`) → *Re-sync Chrome bookmarks*.

## Features

### Clean mode + JS mode, per tab
Regular pages render on the pure-Rust engine with scripts and trackers removed. Single-page apps whose
body is empty are switched to **JS mode** (WebView2 on Windows, WKWebView on macOS) automatically, and the
`Clean / JS` toggle in the toolbar flips any tab by hand. Hosts you switch are remembered. Tabs using the
camera, microphone or audio are marked `LIVE` and are never suspended.

### AI assistant sidebar (`Ctrl+Shift+I`)
<img src="docs/screenshots/ai-sidebar.png" width="860" alt="AI assistant sidebar summarizing the current page" />

- Reads the current page and **summarizes, translates, explains or answers questions** about it.
- Uses local CLIs you're already logged in to (**Gemini, Claude, Codex, Muse**) or an API (**OpenAI-compatible / Ollama, Anthropic, Gemini**). Only providers that are actually available are listed; API model lists load live from your key.
- **Control mode**: the agent can click, type, navigate, read other tabs, search PDFs, fill forms, search bookmarks and history, cite sources and take screenshots. It plans multi-step tasks (up to 25 rounds), searches the web, recovers from failed steps, and can save files or run commands on your PC once you allow it. Navigating to a site you didn't ask for always asks first.
- Attach images, PDFs and text (button, drag-and-drop or `Ctrl+V`), compact long chats, regenerate answers. Chat history stays on this PC (encrypted with DPAPI on Windows).

### Command palette (`Ctrl+K`)
<img src="docs/screenshots/palette.png" width="860" alt="Command palette searching tabs, commands and bookmarks" />

One box for open tabs, every browser command, bookmarks and history. It also copies citations
(IEEE / APA 7 / MLA 9 / slide format) with author, site and date pulled from the page, and switches the UI language.

### Reading and documents
- **Reader mode** (`Alt+R`) — just the article, with light / sepia / dark themes, font size, serif or sans, line width and reading time.
- **Page translation** (`Alt+T`) — translates the page into your UI language (or into English if it already is); press again for the original. Page text is sent to Google's public endpoint.
- **PDF viewer and annotator** — any PDF opens in the built-in pdf.js editor: search, outline, print, highlighter, freehand ink, text notes and images; saves an annotated copy. PDF JavaScript is disabled.
- **Find in page** (`Ctrl+F`) with live `1 / N` counts, in both modes.

### Everyday comforts
- Frameless Fluent-style UI: tabs in the title bar, drag a tab out to make a new window, system / light / dark themes.
- Address bar autocomplete from tabs, history and bookmarks; automatic `https://`; search goes to Google.
- Bento-style new tab page with quick launch, a memory gauge and recent history (`rust://history`, `Ctrl+H`).
- Site icons for tabs and bookmarks (cached), bookmark manager with folders and drag-and-drop.
- Downloads panel (`Ctrl+J`) — executables and scripts are blocked.
- Sign-ins survive restarts (cookies are DPAPI-encrypted on Windows, owner-only files elsewhere). Social logins (Google, Microsoft, Apple, Kakao, Naver) open real popups so they work. On Windows, JS mode uses your Windows account for Microsoft Entra ID single sign-on.
- Automatic updates: checks GitHub once a day and installs with one click.
- Legacy-friendly: honors `<meta charset>` and decodes EUC-KR pages automatically.

### Languages
The interface is available in **English, 简体中文, 日本語 and 한국어**. It follows your OS language
on first launch; change it any time from the command palette (type *language*) or on the welcome page.

<table>
<tr>
<td><img src="docs/screenshots/zh.png" alt="Simplified Chinese UI with the AI sidebar" /></td>
<td><img src="docs/screenshots/ja.png" alt="Japanese UI new tab page" /></td>
</tr>
<tr>
<td colspan="2" align="center"><img src="docs/screenshots/welcome.png" width="560" alt="First-run welcome page offering Chrome bookmark import and a language picker" /><br/><sub>First launch: import from your Chrome profile (shown by its real name) and pick a language.</sub></td>
</tr>
</table>

## How it saves memory

| Technique | What it does |
| :--- | :--- |
| Instant tab unloading | Switching away drops the tab's DOM, style tree, layout and image buffers; only the URL and scroll position stay. |
| Working-set trimming | Freed heap pages are returned to Windows right away (`SetProcessWorkingSetSize`). |
| Compact HTML cache | Up to 8 pre-cleaned pages (2 MB cap), shared with the active tab via `Arc<str>` — no copies. |
| Event-driven painting | Repaints only when hover state actually changes (about ⅓ the CPU while moving the mouse). |
| Incremental chrome | The toolbar document is rebuilt only when its HTML changes. |
| Sleeping background tabs | `Ctrl+click` opens a tab that uses 0 bytes of DOM until you visit it. |
| One font context | All tabs and the browser UI share a single `FontContext`. |

The toolbar shows the live working set, sleeping-tab count and blocked trackers.

## Keyboard shortcuts

On macOS use `Cmd` instead of `Ctrl` (plus `Cmd+[` / `Cmd+]` for back / forward and `Cmd+Q` to quit).

| Shortcut | Action |
| :--- | :--- |
| `Ctrl+T` / `Ctrl+N` | New tab / new window |
| `Ctrl+K` or `Ctrl+Shift+P` | Command palette |
| `Ctrl+L` / `Alt+D` | Focus the address bar |
| `Ctrl+F` | Find in page |
| `Ctrl+H` / `Ctrl+J` | History / downloads |
| `Ctrl+D` | Bookmark this page |
| `Ctrl+Shift+B` | Show / hide the bookmarks bar |
| `Ctrl+Shift+I` | AI assistant |
| `Ctrl+W` / `Ctrl+Shift+T` | Close tab / reopen closed tab |
| `Ctrl+Tab` / `Ctrl+Shift+Tab` / `Ctrl+1…9` | Next / previous / Nth tab |
| `Ctrl+R` / `F5` / `Esc` | Reload / reload / stop |
| `Alt+←` / `Alt+→` / `Alt+Home` | Back / forward / new tab page |
| `Alt+R` / `Alt+T` | Reader mode / translate page |
| `Ctrl++` / `Ctrl+-` / `Ctrl+0` / `Ctrl+wheel` | Zoom |
| `Ctrl+click` | Open link in a sleeping background tab |

## Build from source

```powershell
cargo test
cargo build --release
.\target\release\rust-browser.exe
```

**macOS** — needs Rust (`rustup`) and the Xcode Command Line Tools (`xcode-select --install`):

```bash
bash scripts/macos-install.sh   # builds and installs ~/Applications/Rust Clean Browser.app
```

Useful flags: `--js`, `--reader`, `--zoom 1.2`, `--new-window`, `--import-bookmarks` (import Chrome bookmarks on a fresh profile, then exit).

Data lives in `%LOCALAPPDATA%\rust-browser` (Windows) or `~/Library/Application Support/rust-browser` (macOS).

Translations are in [`src/i18n_table.rs`](src/i18n_table.rs) — one row per string (Korean key, English, Chinese, Japanese). `cargo test` fails if any UI string is missing a row, so new languages and fixes are easy to contribute.

## License

[MIT](LICENSE). Third-party crates under `vendor/` keep their own licenses (MIT OR Apache-2.0) — see [vendor/README.md](vendor/README.md).
