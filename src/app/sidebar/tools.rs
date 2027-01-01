//! Executors for the browser agent's data tools. Results go through `on_agent_extract_done`, so
//! the next round sees them as [EXTRACTED DATA] (same channel as `extract`).

use crate::app::{AppEvent, BrowserApp};
use crate::chat::{AgentAction, extract_page_context_from_html};
use std::time::{Duration, Instant};

fn parse_js_json(raw: &str) -> Option<serde_json::Value> {
    serde_json::from_str::<serde_json::Value>(raw)
        .ok()
        .and_then(|v| match v {
            serde_json::Value::String(s) => serde_json::from_str(&s).ok(),
            other => Some(other),
        })
}

fn nonce() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(1, |d| d.as_nanos() as u64)
}

impl BrowserApp {
    fn agent_data(&mut self, req_id: u64, ok: bool, summary: String, data: String) {
        self.on_agent_extract_done(req_id, ok, summary, data, false);
    }

    /// Handles the data tools; returns `false` for any other action.
    pub(super) fn execute_agent_tool(&mut self, req_id: u64, action: &AgentAction, desc: String) -> bool {
        let js_deadline = |secs| Instant::now() + Duration::from_secs(secs);
        match action {
            AgentAction::FindInPage { text } => {
                self.run_agent_data_js(req_id, crate::chat::find_in_page_js(text), desc, js_deadline(4));
            }
            AgentAction::PdfPage { page } => {
                self.run_agent_data_js(req_id, crate::chat::pdf_page_js(*page, nonce()), desc, js_deadline(15));
            }
            AgentAction::PdfSearch { text } => {
                self.run_agent_data_js(req_id, crate::chat::pdf_search_js(text, nonce()), desc, js_deadline(30));
            }
            AgentAction::FillForm { fields } => {
                self.run_agent_data_js(req_id, crate::chat::fill_form_js(fields), desc, js_deadline(4));
            }
            AgentAction::WaitForNetworkIdle { timeout_ms } => {
                if self.active_webview.is_none() {
                    // Clean-mode page: the app itself knows when loading is over.
                    let ok = !self.tabs[self.active_tab].is_loading;
                    self.on_agent_action_done(req_id, ok, desc, if ok { 0 } else { 800 });
                } else {
                    let deadline = Instant::now() + Duration::from_millis(*timeout_ms);
                    self.run_agent_data_js(req_id, crate::chat::network_idle_js(nonce()), desc, deadline);
                }
            }
            AgentAction::BookmarksSearch { query } => {
                let hits = self.bookmarks.search(query);
                let data = if hits.is_empty() {
                    tr!("북마크에서 \"{query}\" 결과 없음", query = query)
                } else {
                    hits.iter()
                        .take(15)
                        .map(|b| {
                            if b.note.trim().is_empty() {
                                format!("- {} — {}", b.title, b.url)
                            } else {
                                format!("- {} — {} ({})", b.title, b.url, b.note.trim())
                            }
                        })
                        .collect::<Vec<_>>()
                        .join("\n")
                };
                self.agent_data(
                    req_id,
                    true,
                    tr!("{desc}: {n}건", desc = desc, n = hits.len().min(15)),
                    data,
                );
            }
            AgentAction::BookmarkAdd { url, title, note } => match self.bookmarks.add_or_update(title, url, note) {
                Ok(added) => {
                    self.rebuild_chrome();
                    let msg = if added {
                        tr!("북마크 추가됨")
                    } else {
                        tr!("북마크 수정됨")
                    };
                    self.agent_data(req_id, true, desc, msg.to_string());
                }
                Err(e) => self.agent_data(req_id, false, desc, e),
            },
            AgentAction::BookmarkUpdate { url, title, note } => {
                match self.bookmarks.update_by_url(url, title.as_deref(), note.as_deref()) {
                    Ok(true) => {
                        self.rebuild_chrome();
                        self.agent_data(req_id, true, desc, tr!("북마크 수정됨").to_string());
                    }
                    Ok(false) => self.agent_data(req_id, false, desc, tr!("북마크를 찾을 수 없습니다.").to_string()),
                    Err(e) => self.agent_data(req_id, false, desc, e),
                }
            }
            AgentAction::BookmarkDelete { url } => match self.bookmarks.remove_url(url) {
                Ok(true) => {
                    self.rebuild_chrome();
                    self.agent_data(req_id, true, desc, tr!("북마크 해제됨").to_string());
                }
                Ok(false) => self.agent_data(req_id, false, desc, tr!("북마크를 찾을 수 없습니다.").to_string()),
                Err(e) => self.agent_data(req_id, false, desc, e),
            },
            AgentAction::GetSettings => {
                let json = serde_json::to_string_pretty(&self.settings_snapshot_json()).unwrap_or_else(|_| "{}".into());
                self.agent_data(req_id, true, desc, json);
            }
            AgentAction::SetSettings { patch } => {
                let summary = self.apply_settings_patch(patch);
                self.agent_data(req_id, true, desc, summary);
            }
            AgentAction::HistorySearch { query } => {
                let hits = self.history.search_history(query, 15);
                let data = if hits.is_empty() {
                    tr!("방문 기록에서 \"{query}\" 결과 없음", query = query)
                } else {
                    hits.iter()
                        .map(|h| format!("- {} — {} ({}회)", h.title, h.url, h.count))
                        .collect::<Vec<_>>()
                        .join("\n")
                };
                self.agent_data(req_id, true, tr!("{desc}: {n}건", desc = desc, n = hits.len()), data);
            }
            AgentAction::Cite { style } => {
                let tab = &self.tabs[self.active_tab];
                match crate::cite::citation(style, &tab.title, &tab.url, tab.raw_html.as_deref()) {
                    Some(c) => self.agent_data(req_id, true, desc, c),
                    None => self.agent_data(
                        req_id,
                        false,
                        tr!("{desc} (이 페이지는 인용할 수 없습니다)", desc = desc),
                        String::new(),
                    ),
                }
            }
            AgentAction::ReadTab { tab } => self.agent_read_tab(req_id, *tab, desc),
            AgentAction::Screenshot => self.agent_screenshot(req_id, desc),
            AgentAction::ReadFile { path } => self.agent_read_file(req_id, path, desc),
            AgentAction::WriteFile { path, content, append } => {
                self.agent_write_file(req_id, path, content, *append, desc);
            }
            AgentAction::RunCommand {
                command,
                cwd,
                timeout_secs,
            } => self.agent_run_command(req_id, command, cwd.as_deref(), *timeout_secs, desc),
            _ => return false,
        }
        true
    }

    /// Runs a tool script in the active WebView. `{pending:true}` → re-run until `deadline`.
    pub(in crate::app) fn run_agent_data_js(&mut self, req_id: u64, js: String, desc: String, deadline: Instant) {
        let Some(wv) = &self.active_webview else {
            self.on_agent_action_done(
                req_id,
                false,
                tr!("{desc} (JS 모드 웹페이지가 필요합니다)", desc = desc),
                0,
            );
            return;
        };
        let bus = self.bus.clone();
        let js = crate::i18n::localize(&js);
        let (js_c, desc_c) = (js.clone(), desc.clone());
        let res = wv.evaluate_script_with_callback(&js, move |raw| {
            let v = parse_js_json(&raw).unwrap_or_default();
            if v.get("pending").and_then(|p| p.as_bool()) == Some(true) {
                bus.send(AppEvent::AgentToolPending {
                    req_id,
                    js: js_c.clone(),
                    desc: desc_c.clone(),
                    deadline,
                });
                return;
            }
            let ok = v.get("ok").and_then(|x| x.as_bool()).unwrap_or(false);
            let msg: String = v
                .get("msg")
                .and_then(|x| x.as_str())
                .unwrap_or(if ok {
                    ""
                } else {
                    tr!("스크립트 응답 파싱 실패")
                })
                .chars()
                .take(200)
                .collect();
            let summary = match (ok, msg.is_empty()) {
                (true, true) => desc_c.clone(),
                (true, false) => format!("{desc_c}: {msg}"),
                (false, _) => format!("{desc_c} ({msg})"),
            };
            let data = v.get("data").and_then(|x| x.as_str()).unwrap_or("").to_string();
            bus.send(AppEvent::AgentExtractDone {
                req_id,
                ok,
                summary,
                extracted: data,
                copy: false,
            });
        });
        if res.is_err() {
            self.on_agent_action_done(req_id, false, tr!("{desc} (스크립트 실행 실패)", desc = desc), 0);
        } else {
            self.arm_chat_script_timeout(req_id);
        }
    }

    pub(in crate::app) fn on_agent_tool_pending(&mut self, req_id: u64, js: String, desc: String, deadline: Instant) {
        if self.chat_inflight.as_ref().is_none_or(|(id, _, _)| *id != req_id) {
            return;
        }
        if Instant::now() >= deadline {
            self.on_agent_action_done(req_id, false, tr!("{desc} (시간 초과)", desc = desc), 0);
            return;
        }
        let bus = self.bus.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(200)).await;
            bus.send(AppEvent::AgentToolRerun {
                req_id,
                js,
                desc,
                deadline,
            });
        });
    }

    /// Another tab's text without switching: its live DOM / cached HTML, else its parked WebView.
    fn agent_read_tab(&mut self, req_id: u64, idx: usize, desc: String) {
        if idx >= self.tabs.len() {
            self.on_agent_action_done(req_id, false, tr!("존재하지 않는 탭 인덱스 [{idx}]", idx = idx), 0);
            return;
        }
        if idx == self.active_tab {
            self.on_agent_action_done(
                req_id,
                false,
                tr!("{desc} (현재 탭입니다: extract를 쓰세요)", desc = desc),
                0,
            );
            return;
        }
        let (title, url, id) = {
            let t = &self.tabs[idx];
            (t.title.clone(), t.url.clone(), t.id)
        };
        let key = url.split('#').next().unwrap_or(&url).to_string();
        let html = self.tabs[idx]
            .shown_html()
            .map(|h| h.to_string())
            .or_else(|| self.html_cache.get(&key).map(|c| c.raw_html.to_string()))
            .or_else(|| self.page_cache.get(&key).map(|c| c.html.to_string()));
        if let Some(html) = html {
            let ctx = extract_page_context_from_html(&html, &title, &url);
            let data = format!("[탭 {idx}] {title}\n{url}\n\n{}", ctx.text);
            self.agent_data(req_id, true, desc, data);
            return;
        }
        let Some((_, wv)) = self.parked_webviews.iter().find(|(tid, _)| *tid == id) else {
            self.on_agent_action_done(
                req_id,
                false,
                tr!(
                    "{desc} (아직 불러오지 않은 탭입니다: switch_tab 후 extract)",
                    desc = desc
                ),
                0,
            );
            return;
        };
        // Parked WebViews are suspended; wake it so the script can run (it stays hidden).
        crate::app::helpers::resume_webview(wv);
        let bus = self.bus.clone();
        let header = tr!("[탭 {idx}] {title}\n{url}\n\n", idx = idx, title = title, url = url);
        let res = wv.evaluate_script_with_callback(
            "JSON.stringify({ok:true,data:(document.body?document.body.innerText:'').slice(0,12000)})",
            move |raw| {
                let v = parse_js_json(&raw).unwrap_or_default();
                let text = v.get("data").and_then(|x| x.as_str()).unwrap_or("");
                bus.send(AppEvent::AgentExtractDone {
                    req_id,
                    ok: !text.is_empty(),
                    summary: desc.clone(),
                    extracted: format!("{header}{text}"),
                    copy: false,
                });
            },
        );
        if res.is_err() {
            self.on_agent_action_done(req_id, false, tr!("탭 읽기 스크립트 실행 실패").to_string(), 0);
        } else {
            self.arm_chat_script_timeout(req_id);
        }
    }

    /// Captures the visible page area; the next round's model call carries it as an image.
    fn agent_screenshot(&mut self, req_id: u64, desc: String) {
        if !cfg!(target_os = "windows") {
            self.on_agent_action_done(
                req_id,
                false,
                tr!("{desc} (현재 macOS에서는 지원되지 않음 · extract 사용)", desc = desc),
                0,
            );
            return;
        }
        let Some(hwnd) = self
            .window
            .as_ref()
            .and_then(|w| crate::app::helpers::window_hwnd(&**w))
        else {
            self.on_agent_action_done(req_id, false, tr!("{desc} (창 핸들을 얻지 못했습니다)", desc = desc), 0);
            return;
        };
        let (content_w, _) = self.content_phys_size();
        let top = self.chrome_phys_height();
        let h = self.win_size.height.saturating_sub(top);
        match crate::screenshot::capture_region_png(hwnd, 0, top as i32, content_w, h) {
            Ok(png) => {
                let kb = png.len() / 1024;
                if let Some(run) = self.agent_run.as_mut().filter(|r| r.req_id == req_id) {
                    run.screenshot = Some(crate::screenshot::base64(&png));
                }
                self.on_agent_action_done(
                    req_id,
                    true,
                    tr!("{desc} ({kb}KB, 다음 단계에 이미지로 전달)", desc = desc, kb = kb),
                    0,
                );
            }
            Err(e) => self.on_agent_action_done(req_id, false, format!("{desc} ({e})"), 0),
        }
    }

    fn agent_read_file(&mut self, req_id: u64, raw_path: &str, desc: String) {
        const MAX_READ_BYTES: u64 = 5 * 1024 * 1024;
        const MAX_CHARS: usize = 12_000;
        let path = match resolve_agent_local_path(raw_path) {
            Ok(p) => p,
            Err(e) => {
                self.agent_data(req_id, false, format!("{desc} ({e})"), String::new());
                return;
            }
        };
        let meta = match std::fs::metadata(&path) {
            Ok(m) if m.is_file() => m,
            Ok(_) => {
                self.agent_data(
                    req_id,
                    false,
                    format!("{desc} ({})", tr!("파일이 아닙니다")),
                    String::new(),
                );
                return;
            }
            Err(e) => {
                self.agent_data(req_id, false, format!("{desc} ({e})"), String::new());
                return;
            }
        };
        if meta.len() > MAX_READ_BYTES {
            self.agent_data(
                req_id,
                false,
                format!("{desc} ({})", tr!("파일이 너무 큽니다 (최대 5MB)")),
                String::new(),
            );
            return;
        }
        match std::fs::read(&path) {
            Ok(bytes) => {
                let text = String::from_utf8_lossy(&bytes);
                let mut data: String = text.chars().take(MAX_CHARS).collect();
                if text.chars().count() > MAX_CHARS {
                    data.push_str("\n…(truncated)");
                }
                let header = format!("[{}]\n", path.display());
                self.agent_data(req_id, true, desc, format!("{header}{data}"));
            }
            Err(e) => self.agent_data(req_id, false, format!("{desc} ({e})"), String::new()),
        }
    }

    fn agent_write_file(&mut self, req_id: u64, raw_path: &str, content: &str, append: bool, desc: String) {
        const MAX_WRITE_BYTES: usize = 2 * 1024 * 1024;
        if content.len() > MAX_WRITE_BYTES {
            self.agent_data(
                req_id,
                false,
                format!("{desc} ({})", tr!("내용이 너무 큽니다 (최대 2MB)")),
                String::new(),
            );
            return;
        }
        let path = match resolve_agent_local_path(raw_path) {
            Ok(p) => p,
            Err(e) => {
                self.agent_data(req_id, false, format!("{desc} ({e})"), String::new());
                return;
            }
        };
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
            && let Err(e) = std::fs::create_dir_all(parent)
        {
            self.agent_data(req_id, false, format!("{desc} ({e})"), String::new());
            return;
        }
        let res = if append {
            use std::io::Write;
            std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(&path)
                .and_then(|mut f| f.write_all(content.as_bytes()))
        } else {
            std::fs::write(&path, content.as_bytes())
        };
        match res {
            Ok(()) => {
                let name = path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| path.display().to_string());
                self.set_status_note(&tr!("파일 저장됨: {name}", name = name));
                self.rebuild_chrome();
                let data = format!("Saved {} bytes to {}", content.len(), path.display());
                self.agent_data(req_id, true, desc, data);
            }
            Err(e) => self.agent_data(req_id, false, format!("{desc} ({e})"), String::new()),
        }
    }

    fn agent_run_command(&mut self, req_id: u64, command: &str, cwd: Option<&str>, timeout_secs: u64, desc: String) {
        let dir = match cwd {
            Some(raw) => match resolve_agent_local_path(raw) {
                Ok(p) => p,
                Err(e) => {
                    self.agent_data(req_id, false, format!("{desc} ({e})"), String::new());
                    return;
                }
            },
            None => agent_workspace_dir(),
        };
        if let Err(e) = std::fs::create_dir_all(&dir) {
            self.agent_data(req_id, false, format!("{desc} ({e})"), String::new());
            return;
        }
        let cmd_str = command.to_string();
        let bus = self.bus.clone();
        let timeout = Duration::from_secs(timeout_secs.clamp(5, 120));
        tokio::task::spawn_blocking(move || {
            let result = run_local_command(&cmd_str, &dir, timeout);
            let (ok, extracted) = match result {
                Ok((code, out)) => (code == Some(0), {
                    let code_text = code.map_or("unknown".to_string(), |c| c.to_string());
                    format!("[exit code {code_text}]\n{out}")
                }),
                Err(e) => (false, e),
            };
            bus.send(AppEvent::AgentExtractDone {
                req_id,
                ok,
                summary: desc,
                extracted,
                copy: false,
            });
        });
    }
}

fn user_home_dir() -> Option<std::path::PathBuf> {
    std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(std::path::PathBuf::from)
}

fn agent_workspace_dir() -> std::path::PathBuf {
    if let Some(home) = user_home_dir() {
        let docs = home.join("Documents");
        if docs.is_dir() {
            return docs.join("RustCleanBrowser");
        }
        let dl = home.join("Downloads");
        if dl.is_dir() {
            return dl.join("RustCleanBrowser");
        }
    }
    crate::bookmarks::app_data_dir()
        .map(|d| d.join("agent-files"))
        .unwrap_or_else(|| std::env::temp_dir().join("rust-browser-files"))
}

fn resolve_agent_local_path(raw: &str) -> Result<std::path::PathBuf, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.contains('\0') {
        return Err(tr!("유효하지 않은 파일 경로입니다").to_string());
    }
    let expanded = if trimmed == "~" {
        user_home_dir().ok_or_else(|| tr!("홈 디렉터리를 찾을 수 없습니다").to_string())?
    } else if let Some(rest) = trimmed.strip_prefix("~/").or_else(|| trimmed.strip_prefix("~\\")) {
        user_home_dir()
            .ok_or_else(|| tr!("홈 디렉터리를 찾을 수 없습니다").to_string())?
            .join(rest)
    } else {
        std::path::PathBuf::from(trimmed)
    };
    if expanded.is_absolute() {
        return Ok(expanded);
    }
    if expanded
        .components()
        .any(|c| matches!(c, std::path::Component::ParentDir))
    {
        return Err(tr!("상대 경로에 '..'는 허용되지 않습니다").to_string());
    }
    Ok(agent_workspace_dir().join(expanded))
}

fn read_pipe_capped(pipe: Option<impl std::io::Read>) -> String {
    const MAX_PIPE_BYTES: usize = 64 * 1024;
    let Some(mut p) = pipe else {
        return String::new();
    };
    let mut buf = Vec::with_capacity(4096);
    let mut chunk = [0u8; 4096];
    while let Ok(n) = p.read(&mut chunk) {
        if n == 0 {
            break;
        }
        if buf.len() < MAX_PIPE_BYTES {
            let take = (MAX_PIPE_BYTES - buf.len()).min(n);
            buf.extend_from_slice(&chunk[..take]);
        }
    }
    String::from_utf8_lossy(&buf).into_owned()
}

fn run_local_command(command: &str, cwd: &std::path::Path, timeout: Duration) -> Result<(Option<i32>, String), String> {
    use std::process::{Command, Stdio};
    #[cfg(windows)]
    let mut cmd = {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let mut c = Command::new("powershell.exe");
        // `-Command` turns every failure into exit code 1: pass the program's own code on.
        let script =
            format!("{command}\nif (-not $?) {{ if ($LASTEXITCODE) {{ exit $LASTEXITCODE }} else {{ exit 1 }} }}");
        c.args(["-NoProfile", "-Command", &script])
            .creation_flags(CREATE_NO_WINDOW);
        c
    };
    #[cfg(not(windows))]
    let mut cmd = {
        let mut c = Command::new("sh");
        c.args(["-c", command]);
        c
    };
    let mut child = cmd
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| tr!("명령 실행 실패: {e}", e = e))?;
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let out_t = std::thread::spawn(move || read_pipe_capped(stdout));
    let err_t = std::thread::spawn(move || read_pipe_capped(stderr));
    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(50)),
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(tr!("명령 실행 시간이 초과되었습니다 ({s}s)", s = timeout.as_secs()));
            }
            Err(e) => return Err(tr!("명령 실행 실패: {e}", e = e)),
        }
    };
    let out = out_t.join().unwrap_or_default();
    let err = err_t.join().unwrap_or_default();
    let mut combined = String::new();
    if !out.trim().is_empty() {
        combined.push_str(out.trim_end());
    }
    if !err.trim().is_empty() {
        if !combined.is_empty() {
            combined.push_str("\n[stderr]\n");
        }
        combined.push_str(err.trim_end());
    }
    let mut capped: String = combined.chars().take(12_000).collect();
    if combined.chars().count() > 12_000 {
        capped.push_str("\n…(truncated)");
    }
    Ok((status.code(), capped))
}

#[cfg(test)]
mod pc_tool_tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn command_keeps_its_exit_code_and_error_output() {
        let run =
            |c: &str| super::run_local_command(c, &std::env::temp_dir(), std::time::Duration::from_secs(60)).unwrap();
        let (code, out) = run("cmd /c 'echo oops 1>&2 & exit 3'");
        assert!(code == Some(3) && out.contains("oops"), "{code:?} {out}");
        assert_eq!(run("echo hi").0, Some(0));
    }

    #[test]
    fn resolve_agent_local_path_handles_workspace_tilde_and_traversal() {
        let rel = resolve_agent_local_path("notes/summary.md").unwrap();
        assert_eq!(rel, agent_workspace_dir().join("notes/summary.md"));
        assert!(resolve_agent_local_path("../escape.txt").is_err());
        assert!(resolve_agent_local_path("notes/../../escape.txt").is_err());
        assert!(resolve_agent_local_path("").is_err());
        assert!(resolve_agent_local_path("bad\0name.txt").is_err());
        if let Some(home) = user_home_dir() {
            assert_eq!(resolve_agent_local_path("~/test.txt").unwrap(), home.join("test.txt"));
        }
    }
}
