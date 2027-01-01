#![cfg_attr(not(windows), allow(clippy::drop_non_drop))]

use crate::bookmarks::app_data_dir;
use serde_json::{Value, json};
use std::io::{BufRead as _, BufReader, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, SyncSender};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use super::prompt::{build_claude_turn_prompt, build_cli_prompt, claude_system_prompt};
use super::{
    AgentContext, CLI_TIMEOUT, ChatMessage, ChatProvider, MAX_CLAUDE_WORKER_TURNS, ModelOption, PageContext,
    WORKER_IDLE_TIMEOUT, is_valid_effort, is_valid_model_id,
};

pub fn parse_agy_models_output(raw: &str) -> Vec<ModelOption> {
    let mut out = Vec::new();
    for line in raw.lines() {
        let clean = strip_ansi(line);
        let trimmed = clean.trim();
        if let Some((id, label)) = trimmed.split_once('\t') {
            let id = id.trim();
            let label = label.trim();
            if is_valid_model_id(id) && !label.is_empty() && !out.iter().any(|m: &ModelOption| m.id == id) {
                out.push(ModelOption {
                    id: id.to_string(),
                    label: label.to_string(),
                });
            }
        }
    }
    out
}

pub async fn fetch_agy_models() -> Vec<ModelOption> {
    tokio::task::spawn_blocking(fetch_agy_models_blocking)
        .await
        .unwrap_or_default()
}

pub(super) fn fetch_agy_models_blocking() -> Vec<ModelOption> {
    let Some(bin_path) = find_cli_binary("agy") else {
        return Vec::new();
    };
    let Ok(mut cmd) = build_cli_command(&bin_path, &["models".to_string()]) else {
        return Vec::new();
    };
    cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let Ok(mut child) = cmd.spawn() else {
        return Vec::new();
    };
    let job = win_job::ProcessJob::attach(&child);
    let out_pipe = child.stdout.take();
    let err_pipe = child.stderr.take();
    let out_reader = std::thread::spawn(move || read_pipe_to_string(out_pipe));
    let err_reader = std::thread::spawn(move || read_pipe_to_string(err_pipe));

    let started = Instant::now();
    let mut timed_out = false;
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if started.elapsed() < Duration::from_secs(15) => {
                std::thread::sleep(Duration::from_millis(50));
            }
            _ => {
                timed_out = true;
                if let Some(j) = &job {
                    j.terminate();
                }
                let _ = child.kill();
                let _ = child.wait();
                break;
            }
        }
    }
    drop(job);
    if timed_out {
        return Vec::new();
    }
    let stdout = out_reader.join().unwrap_or_default();
    let _ = err_reader.join();
    parse_agy_models_output(&stdout)
}

/// Models listed in Codex's own catalog (`models_cache.json`), best first.
pub(super) fn parse_codex_models(raw: &str) -> Vec<ModelOption> {
    let val: Value = serde_json::from_str(raw).unwrap_or_default();
    let mut models: Vec<&Value> = val["models"].as_array().into_iter().flatten().collect();
    models.sort_by_key(|m| m["priority"].as_i64().unwrap_or(i64::MAX));
    models
        .into_iter()
        .filter(|m| m["visibility"].as_str() == Some("list"))
        .filter_map(|m| {
            let id = m["slug"].as_str().filter(|id| is_valid_model_id(id))?;
            Some(ModelOption {
                id: id.to_string(),
                label: m["display_name"].as_str().unwrap_or(id).to_string(),
            })
        })
        .collect()
}

/// The models this Codex login can use. Codex refreshes the file itself on every run, so it is
/// never older than the last use; empty when Codex has not run yet. Re-parsed only when it changes.
pub(super) fn codex_models() -> Vec<ModelOption> {
    type Cache = Option<(std::time::SystemTime, Vec<ModelOption>)>;
    static CACHE: Mutex<Cache> = Mutex::new(None);
    let home = std::env::var_os("CODEX_HOME").map(PathBuf::from).or_else(|| {
        let user = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })?;
        Some(PathBuf::from(user).join(".codex"))
    });
    let Some(path) = home.map(|h| h.join("models_cache.json")) else {
        return Vec::new();
    };
    let Ok(modified) = std::fs::metadata(&path).and_then(|m| m.modified()) else {
        return Vec::new();
    };
    let mut cache = CACHE.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some((at, models)) = cache.as_ref()
        && *at == modified
    {
        return models.clone();
    }
    let models = parse_codex_models(&std::fs::read_to_string(&path).unwrap_or_default());
    *cache = Some((modified, models.clone()));
    models
}

/// Empty working directory for a CLI agent, so it never starts inside the user's files.
pub(super) fn empty_cwd(name: &str) -> PathBuf {
    let dir = app_data_dir()
        .map(|p| p.join(name))
        .unwrap_or_else(|| std::env::temp_dir().join(format!("rb-{name}")));
    let _ = std::fs::create_dir_all(&dir);
    dir
}

pub(super) fn should_reap_idle_worker(last_used: Instant, now: Instant) -> bool {
    now.saturating_duration_since(last_used) >= WORKER_IDLE_TIMEOUT
}

pub(super) fn spawn_worker_idle_reaper(reaper_rx: Receiver<()>, is_claude: bool) {
    std::thread::spawn(move || {
        loop {
            match reaper_rx.recv_timeout(Duration::from_secs(15)) {
                Ok(()) | Err(RecvTimeoutError::Disconnected) => break,
                Err(RecvTimeoutError::Timeout) => {
                    let now = Instant::now();
                    if is_claude {
                        if let Ok(mut guard) = claude_worker_lock().try_lock() {
                            match guard.as_ref() {
                                None => break,
                                Some(w) if should_reap_idle_worker(w.last_used, now) => {
                                    *guard = None;
                                    break;
                                }
                                Some(_) => {}
                            }
                        }
                    } else if let Ok(mut guard) = agy_worker_lock().try_lock() {
                        match guard.as_ref() {
                            None => break,
                            Some(w) if should_reap_idle_worker(w.last_used, now) => {
                                *guard = None;
                                break;
                            }
                            Some(_) => {}
                        }
                    }
                }
            }
        }
    });
}

#[cfg(windows)]
pub(super) mod win_job {
    use std::ffi::c_void;
    use std::os::windows::io::AsRawHandle;

    #[repr(C)]
    struct BasicLimitInfo {
        per_process_user_time_limit: i64,
        per_job_user_time_limit: i64,
        limit_flags: u32,
        minimum_working_set_size: usize,
        maximum_working_set_size: usize,
        active_process_limit: u32,
        affinity: usize,
        priority_class: u32,
        scheduling_class: u32,
    }

    #[repr(C)]
    struct ExtendedLimitInfo {
        basic: BasicLimitInfo,
        io_info: [u64; 6],
        process_memory_limit: usize,
        job_memory_limit: usize,
        peak_process_memory_used: usize,
        peak_job_memory_used: usize,
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn CreateJobObjectW(attrs: *const c_void, name: *const u16) -> isize;
        fn SetInformationJobObject(job: isize, class: u32, info: *const c_void, len: u32) -> i32;
        fn AssignProcessToJobObject(job: isize, proc_handle: isize) -> i32;
        fn TerminateJobObject(job: isize, exit_code: u32) -> i32;
        fn CloseHandle(handle: isize) -> i32;
    }

    pub struct ProcessJob(isize);

    impl ProcessJob {
        pub fn attach(child: &std::process::Child) -> Option<Self> {
            const JOB_OBJECT_EXTENDED_LIMIT_INFORMATION: u32 = 9;
            const JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE: u32 = 0x2000;
            let job = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
            if job == 0 {
                return None;
            }
            let mut info: ExtendedLimitInfo = unsafe { std::mem::zeroed() };
            info.basic.limit_flags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            let ok_info = unsafe {
                SetInformationJobObject(
                    job,
                    JOB_OBJECT_EXTENDED_LIMIT_INFORMATION,
                    (&raw const info).cast(),
                    std::mem::size_of::<ExtendedLimitInfo>() as u32,
                )
            };
            if ok_info == 0 || unsafe { AssignProcessToJobObject(job, child.as_raw_handle() as isize) } == 0 {
                unsafe { CloseHandle(job) };
                return None;
            }
            Some(Self(job))
        }

        pub fn terminate(&self) {
            unsafe {
                TerminateJobObject(self.0, 1);
            }
        }
    }

    impl Drop for ProcessJob {
        fn drop(&mut self) {
            unsafe {
                TerminateJobObject(self.0, 1);
                CloseHandle(self.0);
            }
        }
    }
}

#[cfg(not(windows))]
pub(super) mod win_job {
    pub struct ProcessJob;
    impl ProcessJob {
        pub fn attach(_child: &std::process::Child) -> Option<Self> {
            None
        }
        pub fn terminate(&self) {}
    }
}

pub(super) static WORKER_JOBS: OnceLock<Mutex<Vec<Arc<win_job::ProcessJob>>>> = OnceLock::new();

pub(super) fn register_worker_job(child: &std::process::Child) -> Option<Arc<win_job::ProcessJob>> {
    let job = Arc::new(win_job::ProcessJob::attach(child)?);
    if let Ok(mut list) = WORKER_JOBS.get_or_init(|| Mutex::new(Vec::new())).lock() {
        list.retain(|j| Arc::strong_count(j) > 1);
        list.push(Arc::clone(&job));
    }
    Some(job)
}

pub(super) fn spawn_lossy_line_reader(stdout: std::process::ChildStdout, tx: std::sync::mpsc::Sender<String>) {
    std::thread::spawn(move || {
        let mut reader = BufReader::new(stdout);
        let mut buf = Vec::with_capacity(4096);
        loop {
            buf.clear();
            match reader.read_until(b'\n', &mut buf) {
                Ok(0) | Err(_) => break,
                Ok(_) => {
                    while matches!(buf.last(), Some(b'\n' | b'\r')) {
                        buf.pop();
                    }
                    let line = String::from_utf8_lossy(&buf).into_owned();
                    if tx.send(line).is_err() {
                        break;
                    }
                }
            }
        }
    });
}

/// Session-only agy settings that make it read-only. Webpage text is untrusted input, and the
/// user's own agy may auto-approve every tool, so writes, commands and MCP tools are denied by rule.
/// (`--mode plan` is only a prompt, and agy ignores it under `--disable-slash-commands`.)
/// Reads stay allowed: attached images are opened with `read_file`.
pub(super) const AGY_READ_ONLY_SETTINGS: &str = r#"{"toolPermission":"request-review","allowNonWorkspaceAccess":false,"permissions":{"deny":["write_file(*)","command(*)","mcp(*)"]}}"#;

/// Start agy with its own settings folder. With the user's folder it first starts all of their MCP
/// servers and holds the first answer until they are up (30-90 s), though MCP is denied here anyway.
/// `--gemini_dir` is not in agy's help and the login must be readable from the system credential
/// store, so it is Windows-only (where it was tested) and switched off if the first turn fails.
static AGY_OWN_DIR: AtomicBool = AtomicBool::new(cfg!(windows));

pub(super) struct AgyStreamWorker {
    /// `AGY_WORKER_GEN` at spawn; a reset bumps the generation so stale workers are never reused.
    generation: u64,
    model: String,
    /// Effective `--effort` value (`""` = no flag).
    effort: String,
    turns: usize,
    last_used: Instant,
    _reaper_stop: SyncSender<()>,
    _job: Option<Arc<win_job::ProcessJob>>,
    child: Child,
    stdin: ChildStdin,
    rx: Receiver<String>,
}

impl Drop for AgyStreamWorker {
    fn drop(&mut self) {
        if let Some(job) = &self._job {
            job.terminate();
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl AgyStreamWorker {
    fn spawn(model: &str, effort: &str) -> Result<Self, String> {
        let Some(bin_path) = find_cli_binary("agy") else {
            return Err(tr!(
                "`{bin}` CLI를 PATH에서 찾을 수 없습니다. 설치 후 {hint}",
                bin = "agy",
                hint = ChatProvider::Agy.login_hint()
            ));
        };
        let model_trimmed = model.trim().to_string();
        if !model_trimmed.is_empty() && !is_valid_model_id(&model_trimmed) {
            return Err(tr!("유효하지 않은 모델 ID입니다.").to_string());
        }
        let mut args = vec![
            "--disable-slash-commands".to_string(),
            "--input-format".to_string(),
            "stream-json".to_string(),
            "--output-format".to_string(),
            "stream-json".to_string(),
            "--settings".to_string(),
            AGY_READ_ONLY_SETTINGS.to_string(),
            "--sandbox".to_string(),
        ];
        if AGY_OWN_DIR.load(Ordering::Acquire) {
            args.push("--gemini_dir".to_string());
            args.push(empty_cwd("agy-home").display().to_string());
        }
        let effort_trimmed = effort.trim().to_string();
        if !effort_trimmed.is_empty() && !is_valid_effort(&effort_trimmed) {
            return Err(tr!("유효하지 않은 effort 값입니다.").to_string());
        }
        // `--effort` is rejected without an explicit model ("not supported for the current model").
        if !effort_trimmed.is_empty() && !model_trimmed.is_empty() {
            args.push("--effort".to_string());
            args.push(effort_trimmed.clone());
        }
        if !model_trimmed.is_empty() {
            args.push("--model".to_string());
            args.push(model_trimmed.clone());
        }
        let mut cmd = build_cli_command(&bin_path, &args)?;
        cmd.current_dir(empty_cwd("agy-cwd"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());

        let mut child = cmd
            .spawn()
            .map_err(|e| tr!("{p} 실행 실패: {e}", p = ChatProvider::Agy.label(), e = e))?;
        let _job = register_worker_job(&child);
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| tr!("Gemini CLI stdin을 열 수 없습니다.").to_string())?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| tr!("Gemini CLI stdout을 열 수 없습니다.").to_string())?;
        let (tx, rx) = std::sync::mpsc::channel();
        spawn_lossy_line_reader(stdout, tx);
        let (reaper_tx, reaper_rx) = std::sync::mpsc::sync_channel(0);
        spawn_worker_idle_reaper(reaper_rx, false);
        Ok(Self {
            generation: AGY_WORKER_GEN.load(Ordering::Acquire),
            model: model_trimmed,
            effort: effort_trimmed,
            turns: 0,
            last_used: Instant::now(),
            _reaper_stop: reaper_tx,
            _job,
            child,
            stdin,
            rx,
        })
    }

    /// `keep`: ignore the turn cap (mid agent run, where a new worker would lose the context).
    fn is_alive_for(&mut self, model: &str, effort: &str, keep: bool) -> bool {
        self.generation == AGY_WORKER_GEN.load(Ordering::Acquire)
            && self.model == model.trim()
            && self.effort == effort.trim()
            && (keep || self.turns < MAX_CLAUDE_WORKER_TURNS)
            && matches!(self.child.try_wait(), Ok(None))
    }

    fn send_turn(
        &mut self,
        prompt: &str,
        cancel: &AtomicBool,
        progress: Option<&super::ProgressCb>,
    ) -> Result<String, String> {
        // Drain any stale lines emitted before sending the new turn.
        while self.rx.try_recv().is_ok() {}
        let payload = json!({
            "event": "user",
            "message": { "content": prompt }
        });
        let line = serde_json::to_string(&payload).map_err(|e| tr!("Gemini CLI 요청 직렬화 실패: {e}", e = e))?;
        self.stdin
            .write_all(line.as_bytes())
            .and_then(|()| {
                self.stdin.write_all(b"\n")?;
                self.stdin.flush()
            })
            .map_err(|e| tr!("Gemini CLI 입력 전송 실패: {e}", e = e))?;

        let started = Instant::now();
        loop {
            if cancel.load(Ordering::Acquire) {
                return Err(tr!("요청이 중지되었습니다.").to_string());
            }
            if started.elapsed() > CLI_TIMEOUT {
                return Err(tr!(
                    "{p} 응답 시간이 120초를 초과했습니다.",
                    p = ChatProvider::Agy.label()
                ));
            }
            match self.rx.recv_timeout(Duration::from_millis(50)) {
                Ok(line) => {
                    if let Some(result) = parse_agy_stream_result(&line) {
                        return result;
                    }
                    if let Some(cb) = progress
                        && let Some(p) = super::activity::parse_agy_progress(&line)
                    {
                        cb(p);
                    }
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => {
                    return Err(tr!("Gemini CLI 세션이 종료되었습니다.").to_string());
                }
            }
        }
    }
}

pub(super) fn parse_agy_stream_result(line: &str) -> Option<Result<String, String>> {
    let val: Value = serde_json::from_str(line.trim()).ok()?;
    if val.get("event").and_then(|v| v.as_str()) != Some("result") {
        return None;
    }
    let res = val.get("result")?;
    let status = res.get("status").and_then(|v| v.as_str()).unwrap_or("");
    if status.eq_ignore_ascii_case("SUCCESS") {
        let resp = strip_ansi(res.get("response").and_then(|v| v.as_str()).unwrap_or(""))
            .trim()
            .to_string();
        if resp.is_empty() {
            Some(Err(tr!("{p}가 빈 응답을 반환했습니다.", p = ChatProvider::Agy.label())))
        } else {
            Some(Ok(resp))
        }
    } else {
        let err = res
            .get("error")
            .and_then(|v| v.as_str())
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(tr!("알 수 없는 오류"));
        Some(Err(tr!(
            "{p} 오류: {err}\n\n{hint}",
            p = ChatProvider::Agy.label(),
            err = strip_ansi(err).trim(),
            hint = ChatProvider::Agy.login_hint()
        )))
    }
}

pub(super) static AGY_WORKER: OnceLock<Mutex<Option<AgyStreamWorker>>> = OnceLock::new();
pub(super) static AGY_WORKER_GEN: AtomicU64 = AtomicU64::new(0);

pub(super) fn agy_worker_lock() -> &'static Mutex<Option<AgyStreamWorker>> {
    AGY_WORKER.get_or_init(|| Mutex::new(None))
}

pub fn warm_agy_worker(model: String, effort: String) {
    let epoch = AGY_WORKER_GEN.load(Ordering::Acquire);
    std::thread::spawn(move || {
        if AGY_WORKER_GEN.load(Ordering::Acquire) != epoch {
            return;
        }
        // A turn in flight holds the lock: it already has a live worker, nothing to warm.
        let Ok(mut guard) = agy_worker_lock().try_lock() else {
            return;
        };
        if AGY_WORKER_GEN.load(Ordering::Acquire) != epoch {
            return;
        }
        if let Some(w) = guard.as_mut()
            && w.is_alive_for(&model, &effort, true)
        {
            w.last_used = Instant::now();
            return;
        }
        if let Ok(worker) = AgyStreamWorker::spawn(&model, &effort)
            && AGY_WORKER_GEN.load(Ordering::Acquire) == epoch
        {
            *guard = Some(worker);
        }
    });
}

/// Retires the current agy worker without blocking the caller (the UI thread): a turn in flight
/// can hold the lock for up to `CLI_TIMEOUT`. Bumping the generation already stops any reuse;
/// the background drop only frees the process, and spares a worker spawned after the reset.
pub fn reset_agy_worker() {
    let generation = AGY_WORKER_GEN.fetch_add(1, Ordering::AcqRel) + 1;
    std::thread::spawn(move || {
        let mut guard = agy_worker_lock()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if guard.as_ref().is_some_and(|w| w.generation < generation) {
            *guard = None;
        }
    });
}

#[allow(clippy::too_many_arguments)] // request plumbing; each argument is one piece of the turn
pub(super) fn run_agy_persistent(
    model: &str,
    effort: &str,
    history: &[ChatMessage],
    user_text: &str,
    page: Option<&PageContext>,
    agent: Option<&AgentContext>,
    images: &[String],
    cancel: &AtomicBool,
    progress: Option<&super::ProgressCb>,
) -> Result<String, String> {
    let effort = effort.trim();
    let mid_run = agent.is_some_and(|a| a.step > 0);
    let mut guard = agy_worker_lock()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let was_reused = guard.as_mut().is_some_and(|w| w.is_alive_for(model, effort, mid_run));
    if !was_reused {
        *guard = Some(AgyStreamWorker::spawn(model, effort)?);
    }
    let include_history = guard.as_ref().is_none_or(|w| w.turns == 0);
    let first_turn = include_history;
    let started = Instant::now();
    let image_note = agy_image_note(images);
    let prompt = build_cli_prompt(history, user_text, page, agent, include_history) + &image_note;
    let res = match guard.as_mut() {
        Some(w) => w.send_turn(&prompt, cancel, progress),
        None => return Err(tr!("Gemini CLI 워커 초기화 실패").to_string()),
    };
    match res {
        Ok(text) => {
            let needs_rotate = if let Some(w) = guard.as_mut() {
                w.turns += 1;
                w.last_used = Instant::now();
                agent.is_none() && w.turns >= MAX_CLAUDE_WORKER_TURNS
            } else {
                false
            };
            if needs_rotate {
                *guard = None;
                drop(guard);
                warm_agy_worker(model.to_string(), effort.to_string());
            }
            Ok(text)
        }
        Err(err) => {
            *guard = None;
            let broken = err.contains(tr!("입력 전송 실패")) || err.contains(tr!("세션이 종료되었습니다"));
            // Failed before any answer with our own settings folder: try the user's folder once.
            let try_user_dir = first_turn && started.elapsed() < CLI_TIMEOUT && AGY_OWN_DIR.load(Ordering::Acquire);
            if (was_reused && broken || try_user_dir) && !cancel.load(Ordering::Acquire) {
                if try_user_dir {
                    AGY_OWN_DIR.store(false, Ordering::Release);
                }
                let fresh_prompt = build_cli_prompt(history, user_text, page, agent, true) + &image_note;
                let mut fresh = AgyStreamWorker::spawn(model, effort)?;
                let retry = fresh.send_turn(&fresh_prompt, cancel, progress);
                if retry.is_ok() {
                    fresh.turns = 1;
                    fresh.last_used = Instant::now();
                    *guard = Some(fresh);
                } else if try_user_dir {
                    // The folder was not the problem (quota, network, ...).
                    AGY_OWN_DIR.store(true, Ordering::Release);
                }
                retry
            } else {
                Err(err)
            }
        }
    }
}

/// Writes the system prompt next to the empty cwd and returns its path, for `--system-prompt-file`:
/// multi-line text can't travel as an argument through a `claude.cmd` shim (cmd.exe stops at `\n`).
pub(super) fn claude_system_prompt_file(agent_mode: bool) -> Result<PathBuf, String> {
    let dir = empty_cwd("claude-prompt");
    let pid = std::process::id();
    let name = if agent_mode {
        format!("system-agent-{pid}.txt")
    } else {
        format!("system-{pid}.txt")
    };
    let path = dir.join(name);
    std::fs::write(&path, claude_system_prompt(agent_mode))
        .map_err(|e| tr!("Claude 시스템 프롬프트 파일 쓰기 실패: {e}", e = e))?;
    Ok(path)
}

pub(super) fn resolve_claude_binary() -> Option<PathBuf> {
    let bin = find_cli_binary("claude")?;
    #[cfg(windows)]
    {
        let is_shim = bin
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("cmd") || e.eq_ignore_ascii_case("bat"));
        if is_shim && let Some(parent) = bin.parent() {
            let direct = parent
                .join("node_modules")
                .join("@anthropic-ai")
                .join("claude-code")
                .join("bin")
                .join("claude.exe");
            if direct.is_file() {
                return Some(direct);
            }
        }
    }
    Some(bin)
}

pub(super) struct ClaudeStreamWorker {
    /// `CLAUDE_WORKER_GEN` at spawn (see `AgyStreamWorker::generation`).
    generation: u64,
    model: String,
    /// Effective `--effort` value (`""` = no flag).
    effort: String,
    /// Agent-control mode: selects the strict control system prompt file.
    agent_mode: bool,
    turns: usize,
    last_used: Instant,
    _reaper_stop: SyncSender<()>,
    _job: Option<Arc<win_job::ProcessJob>>,
    child: Child,
    stdin: ChildStdin,
    rx: Receiver<String>,
    stderr_buf: Arc<Mutex<String>>,
}

impl Drop for ClaudeStreamWorker {
    fn drop(&mut self) {
        if let Some(job) = &self._job {
            job.terminate();
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl ClaudeStreamWorker {
    fn spawn(model: &str, effort: &str, agent_mode: bool) -> Result<Self, String> {
        let Some(bin_path) = resolve_claude_binary() else {
            return Err(tr!(
                "`{bin}` CLI를 PATH에서 찾을 수 없습니다. 설치 후 {hint}",
                bin = "claude",
                hint = ChatProvider::Claude.login_hint()
            ));
        };
        let model_trimmed = model.trim().to_string();
        if !model_trimmed.is_empty() && !is_valid_model_id(&model_trimmed) {
            return Err(tr!("유효하지 않은 모델 ID입니다.").to_string());
        }
        let effort_trimmed = effort.trim().to_string();
        if !effort_trimmed.is_empty() && !is_valid_effort(&effort_trimmed) {
            return Err(tr!("유효하지 않은 effort 값입니다.").to_string());
        }
        // The system prompt variant tracks agent-control mode (passed separately from
        // the user-adjustable effort), so a normal chat never gets control instructions.
        let sys_prompt_file = claude_system_prompt_file(agent_mode)?;
        let mut args = vec![
            "-p".to_string(),
            "--safe-mode".to_string(),
            "--tools".to_string(),
            String::new(),
            "--no-session-persistence".to_string(),
            "--disable-slash-commands".to_string(),
            "--strict-mcp-config".to_string(),
            "--no-chrome".to_string(),
            "--prompt-suggestions".to_string(),
            "false".to_string(),
            "--input-format".to_string(),
            "stream-json".to_string(),
            "--output-format".to_string(),
            "stream-json".to_string(),
            "--verbose".to_string(),
            "--system-prompt-file".to_string(),
            sys_prompt_file.display().to_string(),
        ];
        if !effort_trimmed.is_empty() {
            args.push("--effort".to_string());
            args.push(effort_trimmed.clone());
        }
        if !model_trimmed.is_empty() {
            args.push("--model".to_string());
            args.push(model_trimmed.clone());
        }
        let mut cmd = build_cli_command(&bin_path, &args)?;
        cmd.current_dir(empty_cwd("claude-cwd"))
            .env("CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC", "1")
            .env("DISABLE_TELEMETRY", "1")
            .env("DISABLE_AUTOUPDATER", "1")
            .env("DISABLE_ERROR_REPORTING", "1")
            .env("CLAUDE_CODE_DISABLE_FEEDBACK_SURVEY", "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if effort_trimmed == "low" {
            cmd.env("MAX_THINKING_TOKENS", "0");
        }

        let mut child = cmd
            .spawn()
            .map_err(|e| tr!("{p} 실행 실패: {e}", p = ChatProvider::Claude.label(), e = e))?;
        let _job = register_worker_job(&child);
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| tr!("Claude CLI stdin을 열 수 없습니다.").to_string())?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| tr!("Claude CLI stdout을 열 수 없습니다.").to_string())?;
        let stderr = child.stderr.take();
        let stderr_buf = Arc::new(Mutex::new(String::new()));
        if let Some(err_pipe) = stderr {
            let err_dst = Arc::clone(&stderr_buf);
            std::thread::spawn(move || {
                let text = read_pipe_to_string(Some(err_pipe));
                if let Ok(mut guard) = err_dst.lock() {
                    *guard = text.chars().take(2048).collect();
                }
            });
        }
        let (tx, rx) = std::sync::mpsc::channel();
        spawn_lossy_line_reader(stdout, tx);
        let (reaper_tx, reaper_rx) = std::sync::mpsc::sync_channel(0);
        spawn_worker_idle_reaper(reaper_rx, true);
        Ok(Self {
            generation: CLAUDE_WORKER_GEN.load(Ordering::Acquire),
            model: model_trimmed,
            effort: effort_trimmed,
            agent_mode,
            turns: 0,
            last_used: Instant::now(),
            _reaper_stop: reaper_tx,
            _job,
            child,
            stdin,
            rx,
            stderr_buf,
        })
    }

    /// `keep`: see `AgyStreamWorker::is_alive_for`.
    fn is_alive_for(&mut self, model: &str, effort: &str, agent_mode: bool, keep: bool) -> bool {
        self.generation == CLAUDE_WORKER_GEN.load(Ordering::Acquire)
            && self.model == model.trim()
            && self.effort == effort.trim()
            && self.agent_mode == agent_mode
            && (keep || self.turns < MAX_CLAUDE_WORKER_TURNS)
            && matches!(self.child.try_wait(), Ok(None))
    }

    fn send_turn(
        &mut self,
        prompt: &str,
        cancel: &AtomicBool,
        progress: Option<&super::ProgressCb>,
        images: &[String],
    ) -> Result<String, String> {
        while self.rx.try_recv().is_ok() {}
        let payload = json!({
            "type": "user",
            "message": { "role": "user", "content": super::anthropic_user_content(prompt, images) }
        });
        let line = serde_json::to_string(&payload).map_err(|e| tr!("Claude CLI 요청 직렬화 실패: {e}", e = e))?;
        self.stdin
            .write_all(line.as_bytes())
            .and_then(|()| {
                self.stdin.write_all(b"\n")?;
                self.stdin.flush()
            })
            .map_err(|e| tr!("Claude CLI 입력 전송 실패: {e}", e = e))?;

        let started = Instant::now();
        loop {
            if cancel.load(Ordering::Acquire) {
                return Err(tr!("요청이 중지되었습니다.").to_string());
            }
            if started.elapsed() > CLI_TIMEOUT {
                return Err(tr!(
                    "{p} 응답 시간이 120초를 초과했습니다.",
                    p = ChatProvider::Claude.label()
                ));
            }
            match self.rx.recv_timeout(Duration::from_millis(50)) {
                Ok(line) => {
                    if let Some(result) = parse_claude_stream_result(&line) {
                        return result;
                    }
                    if let Some(cb) = progress {
                        super::activity::parse_claude_progress(&line)
                            .into_iter()
                            .for_each(|p| cb(p));
                    }
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => {
                    let detail = self
                        .stderr_buf
                        .lock()
                        .ok()
                        .map(|s| strip_ansi(&s).trim().to_string())
                        .unwrap_or_default();
                    return if detail.is_empty() {
                        Err(tr!(
                            "Claude CLI 세션이 종료되었습니다.\n\n{hint}",
                            hint = ChatProvider::Claude.login_hint()
                        ))
                    } else {
                        let preview: String = detail.chars().take(360).collect();
                        Err(tr!(
                            "Claude CLI 세션이 종료되었습니다: {preview}\n\n{hint}",
                            preview = preview,
                            hint = ChatProvider::Claude.login_hint()
                        ))
                    };
                }
            }
        }
    }
}

pub(super) fn parse_claude_stream_result(line: &str) -> Option<Result<String, String>> {
    let val: Value = serde_json::from_str(line.trim()).ok()?;
    if val.get("type").and_then(|v| v.as_str()) != Some("result") {
        return None;
    }
    let is_error = val.get("is_error").and_then(|v| v.as_bool()).unwrap_or(false);
    let subtype = val.get("subtype").and_then(|v| v.as_str()).unwrap_or("");
    if is_error || subtype.starts_with("error") {
        let msg = val
            .get("result")
            .and_then(|v| v.as_str())
            .filter(|s| !s.trim().is_empty())
            .or_else(|| {
                val.get("errors")
                    .and_then(|v| v.as_array())
                    .and_then(|arr| arr.first())
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.trim().is_empty())
            })
            .or_else(|| (!subtype.is_empty()).then_some(subtype))
            .unwrap_or(tr!("알 수 없는 오류"));
        Some(Err(tr!(
            "{p} 오류: {err}\n\n{hint}",
            p = ChatProvider::Claude.label(),
            err = strip_ansi(msg).trim(),
            hint = ChatProvider::Claude.login_hint()
        )))
    } else {
        let resp = strip_ansi(val.get("result").and_then(|v| v.as_str()).unwrap_or(""))
            .trim()
            .to_string();
        if resp.is_empty() {
            Some(Err(tr!("Claude CLI가 빈 응답을 반환했습니다.").to_string()))
        } else {
            Some(Ok(resp))
        }
    }
}

pub(super) static CLAUDE_WORKER: OnceLock<Mutex<Option<ClaudeStreamWorker>>> = OnceLock::new();
pub(super) static CLAUDE_WORKER_GEN: AtomicU64 = AtomicU64::new(0);

pub(super) fn claude_worker_lock() -> &'static Mutex<Option<ClaudeStreamWorker>> {
    CLAUDE_WORKER.get_or_init(|| Mutex::new(None))
}

pub fn warm_claude_worker(model: String, effort: String, agent_mode: bool) {
    let epoch = CLAUDE_WORKER_GEN.load(Ordering::Acquire);
    std::thread::spawn(move || {
        if CLAUDE_WORKER_GEN.load(Ordering::Acquire) != epoch {
            return;
        }
        let Ok(mut guard) = claude_worker_lock().try_lock() else {
            return;
        };
        if CLAUDE_WORKER_GEN.load(Ordering::Acquire) != epoch {
            return;
        }
        if let Some(w) = guard.as_mut()
            && w.is_alive_for(&model, &effort, agent_mode, true)
        {
            w.last_used = Instant::now();
            return;
        }
        if let Ok(worker) = ClaudeStreamWorker::spawn(&model, &effort, agent_mode)
            && CLAUDE_WORKER_GEN.load(Ordering::Acquire) == epoch
        {
            *guard = Some(worker);
        }
    });
}

/// Non-blocking, like `reset_agy_worker`.
pub fn reset_claude_worker() {
    let generation = CLAUDE_WORKER_GEN.fetch_add(1, Ordering::AcqRel) + 1;
    std::thread::spawn(move || {
        let mut guard = claude_worker_lock()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if guard.as_ref().is_some_and(|w| w.generation < generation) {
            *guard = None;
        }
    });
}

/// Non-blocking reset of both persistent CLI workers.
pub fn reset_all_cli_workers() {
    reset_agy_worker();
    reset_claude_worker();
}

/// Non-blocking termination + bounded cleanup for app exit, so worker processes are killed
/// without ever deadlocking the UI thread on a blocked stdin write.
pub fn shutdown_cli_workers() {
    AGY_WORKER_GEN.fetch_add(1, Ordering::AcqRel);
    CLAUDE_WORKER_GEN.fetch_add(1, Ordering::AcqRel);
    if let Ok(mut jobs) = WORKER_JOBS.get_or_init(|| Mutex::new(Vec::new())).lock() {
        for job in jobs.drain(..) {
            job.terminate();
        }
    }
    let deadline = Instant::now() + Duration::from_millis(250);
    loop {
        if let Ok(mut g) = agy_worker_lock().try_lock() {
            *g = None;
            break;
        }
        if Instant::now() >= deadline {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    loop {
        if let Ok(mut g) = claude_worker_lock().try_lock() {
            *g = None;
            break;
        }
        if Instant::now() >= deadline {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let prompt_dir = empty_cwd("claude-prompt");
    let pid = std::process::id();
    let _ = std::fs::remove_file(prompt_dir.join(format!("system-{pid}.txt")));
    let _ = std::fs::remove_file(prompt_dir.join(format!("system-agent-{pid}.txt")));
}

#[allow(clippy::too_many_arguments)] // request plumbing; each argument is one piece of the turn
pub(super) fn run_claude_persistent(
    model: &str,
    effort: &str,
    history: &[ChatMessage],
    user_text: &str,
    page: Option<&PageContext>,
    agent: Option<&AgentContext>,
    images: &[String],
    cancel: &AtomicBool,
    progress: Option<&super::ProgressCb>,
) -> Result<String, String> {
    let effort = effort.trim();
    let agent_mode = agent.is_some();
    let mid_run = agent.is_some_and(|a| a.step > 0);
    let mut guard = claude_worker_lock()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let was_reused = guard
        .as_mut()
        .is_some_and(|w| w.is_alive_for(model, effort, agent_mode, mid_run));
    if !was_reused {
        *guard = Some(ClaudeStreamWorker::spawn(model, effort, agent_mode)?);
    }
    let include_history = guard.as_ref().is_none_or(|w| w.turns == 0);
    let prompt = build_claude_turn_prompt(history, user_text, page, agent, include_history);
    let res = match guard.as_mut() {
        Some(w) => w.send_turn(&prompt, cancel, progress, images),
        None => return Err(tr!("Claude CLI 워커 초기화 실패").to_string()),
    };
    match res {
        Ok(text) => {
            let needs_rotate = if let Some(w) = guard.as_mut() {
                w.turns += 1;
                w.last_used = Instant::now();
                agent.is_none() && w.turns >= MAX_CLAUDE_WORKER_TURNS
            } else {
                false
            };
            if needs_rotate {
                *guard = None;
                drop(guard);
                warm_claude_worker(model.to_string(), effort.to_string(), agent_mode);
            }
            Ok(text)
        }
        Err(err) => {
            *guard = None;
            let broken = err.contains(tr!("입력 전송 실패")) || err.contains(tr!("세션이 종료되었습니다"));
            if was_reused && broken && !cancel.load(Ordering::Acquire) {
                let mut fresh = ClaudeStreamWorker::spawn(model, effort, agent_mode)?;
                let fresh_prompt = build_claude_turn_prompt(history, user_text, page, agent, true);
                let retry = fresh.send_turn(&fresh_prompt, cancel, progress, images);
                if retry.is_ok() {
                    fresh.turns = 1;
                    fresh.last_used = Instant::now();
                    *guard = Some(fresh);
                }
                retry
            } else {
                Err(err)
            }
        }
    }
}

/// macOS apps launched from Finder/Dock get launchd's bare PATH (`/usr/bin:/bin:…`), not the one
/// the user's shell builds, so `claude`/`codex`/`node` installed via Homebrew, npm or nvm are invisible.
/// Ask the login shell for its PATH once and append the usual install dirs as a fallback.
#[cfg(not(windows))]
fn unix_cli_path() -> &'static std::ffi::OsString {
    static PATH: OnceLock<std::ffi::OsString> = OnceLock::new();
    PATH.get_or_init(|| {
        let mut dirs: Vec<PathBuf> = std::env::var_os("PATH")
            .map(|v| std::env::split_paths(&v).collect())
            .unwrap_or_default();
        if let Some(shell_path) = login_shell_path() {
            dirs.extend(std::env::split_paths(&shell_path));
        }
        if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
            for sub in [
                ".local/bin",
                ".npm-global/bin",
                ".bun/bin",
                ".volta/bin",
                ".cargo/bin",
                "bin",
            ] {
                dirs.push(home.join(sub));
            }
        }
        dirs.extend(["/opt/homebrew/bin", "/usr/local/bin"].map(PathBuf::from));
        let mut seen = std::collections::HashSet::new();
        dirs.retain(|d| d.is_absolute() && seen.insert(d.clone()));
        std::env::join_paths(dirs).unwrap_or_default()
    })
}

/// `$SHELL -ilc` sources .zprofile/.zshrc (where nvm/brew add themselves). Capped at 3s so a
/// slow or prompting rc file can't hang the app.
#[cfg(not(windows))]
fn login_shell_path() -> Option<std::ffi::OsString> {
    use std::os::unix::ffi::OsStringExt as _;
    let shell = std::env::var_os("SHELL").unwrap_or_else(|| "/bin/zsh".into());
    let mut child = Command::new(shell)
        .args(["-ilc", "printf '\\n__PATH__%s' \"$PATH\""])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let deadline = Instant::now() + Duration::from_secs(3);
    while child.try_wait().ok()?.is_none() {
        if Instant::now() > deadline {
            let _ = child.kill();
            let _ = child.wait();
            return None;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let mut out = Vec::new();
    std::io::Read::read_to_end(&mut child.stdout.take()?, &mut out).ok()?;
    // rc files may print banners; take only what follows our marker.
    let pos = out.windows(8).rposition(|w| w == b"__PATH__")?;
    let path = out[pos + 8..].to_vec();
    (!path.is_empty()).then(|| std::ffi::OsString::from_vec(path))
}

pub(super) fn find_cli_binary(name: &str) -> Option<PathBuf> {
    #[cfg(not(windows))]
    let dirs: Vec<PathBuf> = std::env::split_paths(unix_cli_path()).collect();
    #[cfg(windows)]
    let mut dirs: Vec<PathBuf> = std::env::var_os("PATH")
        .map(|v| std::env::split_paths(&v).collect())
        .unwrap_or_default();
    #[cfg(windows)]
    {
        if let Some(appdata) = std::env::var_os("APPDATA") {
            dirs.push(PathBuf::from(appdata).join("npm"));
        }
        if let Some(local) = std::env::var_os("LOCALAPPDATA") {
            dirs.push(PathBuf::from(local).join("agy").join("bin"));
        }
    }
    for dir in dirs {
        if dir.as_os_str().is_empty() || !dir.is_absolute() {
            continue;
        }
        #[cfg(windows)]
        for ext in ["exe", "cmd", "bat"] {
            let candidate = dir.join(format!("{name}.{ext}"));
            if candidate.is_file() {
                return Some(candidate);
            }
        }
        let plain = dir.join(name);
        #[cfg(not(windows))]
        let runnable = {
            use std::os::unix::fs::PermissionsExt as _;
            plain
                .metadata()
                .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        };
        #[cfg(windows)]
        let runnable = plain.is_file();
        if runnable {
            return Some(plain);
        }
    }
    None
}

/// `cmd.exe /C shim.cmd args…` re-parses the command line with cmd's own rules: a newline ends the
/// command and quotes/`%`/`&|<>^!` are interpreted, so such args would be truncated or injected.
pub(super) fn arg_unsafe_for_cmd(arg: &str) -> bool {
    arg.chars().any(|c| {
        matches!(
            c,
            '\r' | '\n' | '"' | '%' | '^' | '&' | '|' | '<' | '>' | '!' | '(' | ')' | ';' | ',' | '='
        )
    })
}

pub(super) fn build_cli_command(bin_path: &Path, args: &[String]) -> Result<Command, String> {
    let is_cmd_shim = bin_path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("cmd") || e.eq_ignore_ascii_case("bat"));
    if cfg!(windows)
        && is_cmd_shim
        && (arg_unsafe_for_cmd(&bin_path.to_string_lossy()) || args.iter().any(|a| arg_unsafe_for_cmd(a)))
    {
        return Err(tr!("CLI 인자에 cmd.exe가 해석하는 특수문자(\" % & | < > ^ ! ( ) ; , = 또는 줄바꿈)가 있어 실행하지 않았습니다. 모델 ID를 확인하세요.").to_string());
    }

    let mut cmd = if cfg!(windows) && is_cmd_shim {
        let mut c = Command::new("cmd.exe");
        c.arg("/C").arg(bin_path).args(args);
        c
    } else {
        let mut c = Command::new(bin_path);
        c.args(args);
        c
    };

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    // npm CLIs are `#!/usr/bin/env node` scripts: the child needs the shell PATH too, not just us.
    #[cfg(not(windows))]
    cmd.env("PATH", unix_cli_path());

    Ok(cmd)
}

/// No `key=value` arguments: npm installs Codex as `codex.cmd`, and `=` is refused there.
pub(super) fn codex_args(effort: &str) -> Vec<String> {
    let mut args = vec!["exec", "--skip-git-repo-check", "--ephemeral", "--sandbox", "read-only"];
    if is_valid_effort(effort) {
        args.extend(["--effort", effort]);
    }
    args.into_iter().map(String::from).collect()
}

pub(super) fn run_cli_agent(
    provider: ChatProvider,
    model: &str,
    effort: &str,
    prompt: &str,
    images: &[String],
    cancel: &AtomicBool,
) -> Result<String, String> {
    let bin_name = match provider {
        ChatProvider::Gemini => "gemini",
        ChatProvider::Codex => "codex",
        ChatProvider::Muse => "muse",
        _ => return Err(tr!("지원되지 않는 CLI 에이전트입니다.").to_string()),
    };
    let Some(bin_path) = find_cli_binary(bin_name) else {
        return Err(tr!(
            "`{bin}` CLI를 PATH에서 찾을 수 없습니다. 설치 후 {hint}",
            bin = bin_name,
            hint = provider.login_hint()
        ));
    };

    let model = model.trim();
    if !model.is_empty() && !is_valid_model_id(model) {
        return Err(tr!("유효하지 않은 모델 ID입니다.").to_string());
    }
    let mut args: Vec<String> = match provider {
        ChatProvider::Gemini => vec!["-p".into(), "".into(), "--approval-mode".into(), "plan".into()],
        // The working folder is an empty app folder, not a git repository the user trusted:
        // without `--skip-git-repo-check` Codex exits before it answers.
        ChatProvider::Codex => codex_args(effort),
        // `--preset empty`: plain chat, no workspace tools. Effort defaults to low: Muse's
        // own default (high) makes a short browser question take tens of seconds.
        ChatProvider::Muse => vec![
            "exec".into(),
            "--preset".into(),
            "empty".into(),
            "--reasoning-effort".into(),
            if is_valid_effort(effort) && !effort.is_empty() {
                effort.into()
            } else {
                "low".into()
            },
        ],
        _ => Vec::new(),
    };
    // Muse gets its own dir: the prompt file must never sit in Gemini/Codex's working directory.
    let cwd = empty_cwd(if provider == ChatProvider::Muse {
        "muse-cwd"
    } else {
        "cli-cwd"
    });
    if provider == ChatProvider::Muse {
        // Muse reads the prompt from an argument or file, not stdin.
        let file = cwd.join("muse-prompt.txt");
        std::fs::write(&file, prompt).map_err(|e| tr!("프롬프트 파일 쓰기 실패: {e}", e = e))?;
        args.push("--prompt-file".into());
        args.push(file.to_string_lossy().into_owned());
    }
    // Attached images / the agent's screenshot: Codex and Muse both take `--image <file>`.
    if matches!(provider, ChatProvider::Codex | ChatProvider::Muse) {
        for (i, b64) in images.iter().enumerate() {
            let file = cwd.join(format!("image-{i}.png"));
            if let Some(bytes) = super::decode_base64(b64)
                && std::fs::write(&file, bytes).is_ok()
            {
                args.push("--image".into());
                args.push(file.to_string_lossy().into_owned());
            }
        }
    }
    if !model.is_empty() {
        args.push("--model".into());
        args.push(model.to_string());
    }
    if provider == ChatProvider::Codex {
        args.push("-".into());
    }

    let mut cmd = build_cli_command(&bin_path, &args)?;
    // Gemini/Codex read files in their working directory: start them in an empty one.
    cmd.current_dir(&cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let mut child = cmd
        .spawn()
        .map_err(|e| tr!("{p} 실행 실패: {e}", p = provider.label(), e = e))?;
    let job = win_job::ProcessJob::attach(&child);

    let mut stdin = child.stdin.take();
    let prompt_bytes = prompt.as_bytes().to_vec();
    let writer = std::thread::spawn(move || {
        if let Some(mut s) = stdin.take() {
            let _ = s.write_all(&prompt_bytes);
        }
    });

    let stdout_pipe = child.stdout.take();
    let stderr_pipe = child.stderr.take();
    let out_reader = std::thread::spawn(move || read_pipe_to_string(stdout_pipe));
    let err_reader = std::thread::spawn(move || read_pipe_to_string(stderr_pipe));

    let started = Instant::now();
    let status = loop {
        if cancel.load(Ordering::Acquire) {
            if let Some(j) = &job {
                j.terminate();
            }
            let _ = child.kill();
            let _ = child.wait();
            drop(job);
            return Err(tr!("요청이 중지되었습니다.").to_string());
        }
        if started.elapsed() > CLI_TIMEOUT {
            if let Some(j) = &job {
                j.terminate();
            }
            let _ = child.kill();
            let _ = child.wait();
            drop(job);
            return Err(tr!("{p} 응답 시간이 120초를 초과했습니다.", p = provider.label()));
        }
        match child.try_wait() {
            Ok(Some(st)) => break st,
            Ok(None) => std::thread::sleep(Duration::from_millis(50)),
            Err(e) => {
                if let Some(j) = &job {
                    j.terminate();
                }
                let _ = child.kill();
                drop(job);
                return Err(tr!("{p} 프로세스 상태 확인 실패: {e}", p = provider.label(), e = e));
            }
        }
    };
    drop(job);

    let _ = writer.join();
    let _ = std::fs::remove_file(cwd.join("muse-prompt.txt"));
    for i in 0..images.len() {
        let _ = std::fs::remove_file(cwd.join(format!("image-{i}.png")));
    }
    let stdout = strip_ansi(&out_reader.join().unwrap_or_default()).trim().to_string();
    let stderr = strip_ansi(&err_reader.join().unwrap_or_default()).trim().to_string();

    if status.success() {
        if stdout.is_empty() {
            Err(tr!("{p}가 빈 응답을 반환했습니다.", p = provider.label()))
        } else {
            Ok(stdout)
        }
    } else {
        let detail = if !stderr.is_empty() { &stderr } else { &stdout };
        let short_detail = summarize_cli_error(detail);
        if short_detail.is_empty() {
            Err(tr!(
                "{p} 실행 실패 (종료 코드 {code}). {hint}",
                p = provider.label(),
                code = format!("{:?}", status.code()),
                hint = provider.login_hint()
            ))
        } else {
            Err(tr!(
                "{p} 오류: {err}\n\n{hint}",
                p = provider.label(),
                err = short_detail,
                hint = provider.login_hint()
            ))
        }
    }
}

/// Picks the real failure message from CLI output: prefers the last `ERROR:`/`error:` line
/// (Codex prints long skill/approval warnings before the actual error), else takes the tail.
pub(super) fn summarize_cli_error(detail: &str) -> String {
    let trimmed = detail.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if let Some(err_line) = trimmed
        .lines()
        .rev()
        .map(str::trim)
        .find(|line| line.starts_with("ERROR:") || line.starts_with("error:"))
    {
        return err_line.chars().take(400).collect();
    }
    let chars: Vec<char> = trimmed.chars().collect();
    let start = chars.len().saturating_sub(400);
    chars[start..].iter().collect()
}

pub(super) fn read_pipe_to_string<R: std::io::Read>(pipe: Option<R>) -> String {
    let Some(mut r) = pipe else {
        return String::new();
    };
    let mut buf = Vec::new();
    let _ = r.read_to_end(&mut buf);
    String::from_utf8_lossy(&buf).into_owned()
}

pub fn strip_ansi(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\x1b' {
            match chars.peek().copied() {
                Some('[') => {
                    chars.next();
                    for nc in chars.by_ref() {
                        if ('@'..='~').contains(&nc) {
                            break;
                        }
                    }
                }
                Some(']') => {
                    chars.next();
                    while let Some(nc) = chars.next() {
                        if nc == '\x07' || (nc == '\x1b' && chars.peek() == Some(&'\\')) {
                            if nc == '\x1b' {
                                chars.next();
                            }
                            break;
                        }
                    }
                }
                _ => {}
            }
        } else if c != '\r' {
            out.push(c);
        }
    }
    out
}

/// agy has no image flag, but its sandboxed `read_file` reads images: drop each image into its
/// working folder and point the prompt at the files.
fn agy_image_note(images: &[String]) -> String {
    let mut note = String::new();
    for (i, b64) in images.iter().enumerate() {
        let file = empty_cwd("agy-cwd").join(format!("image-{i}.png"));
        if let Some(bytes) = super::decode_base64(b64)
            && std::fs::write(&file, bytes).is_ok()
        {
            note.push_str(&format!(
                "\n\n[IMAGE] An image (attached file or page screenshot) is at `{}`. Open it with read_file before answering.",
                file.display()
            ));
        }
    }
    note
}
