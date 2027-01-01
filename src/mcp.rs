//! Built-in local MCP bridge (default OFF, toggled in Settings).
//!
//! When enabled, the browser listens on a loopback port (`127.0.0.1:0`) and writes
//! `<port> <128-bit hex token>` to `<app data>/mcp` with private file permissions.
//! External MCP clients launch `rust-browser --mcp`, which speaks JSON-RPC 2.0 over
//! stdio and forwards safe browser tool calls to the running window.

use crate::bookmarks::app_data_dir;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock, mpsc};
use std::time::Duration;

const MAX_LINE_BYTES: usize = 256 * 1024;
const MAX_CONNS: usize = 8;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct McpReply {
    pub ok: bool,
    pub text: String,
}

#[derive(Debug, Deserialize)]
struct BridgeRequest {
    token: String,
    tool: String,
    #[serde(default)]
    args: Value,
}

struct ServerHandle {
    path: PathBuf,
    token: String,
    stop: Arc<AtomicBool>,
}

static SERVER: OnceLock<Mutex<Option<ServerHandle>>> = OnceLock::new();

fn slot() -> &'static Mutex<Option<ServerHandle>> {
    SERVER.get_or_init(|| Mutex::new(None))
}

fn info_path() -> Option<PathBuf> {
    app_data_dir().map(|d| d.join("mcp"))
}

/// Starts the loopback MCP bridge listener if not already running.
pub fn start(on_call: impl Fn(String, Value, mpsc::Sender<McpReply>) + Send + Sync + 'static) -> bool {
    let Some(path) = info_path() else {
        return false;
    };
    let Ok(mut guard) = slot().lock() else {
        return false;
    };
    if guard.is_some() {
        return true;
    }
    let Ok(listener) = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)) else {
        return false;
    };
    let Ok(addr) = listener.local_addr() else {
        return false;
    };
    let token = crate::single::random_token();
    let payload = format!("{} {token}", addr.port());
    if crate::net::atomic_write_private(&path, payload.as_bytes()).is_err() {
        return false;
    }
    let stop = Arc::new(AtomicBool::new(false));
    let stop_c = Arc::clone(&stop);
    let token_c = token.clone();
    let on_call = Arc::new(on_call);
    let active = Arc::new(AtomicUsize::new(0));
    let _ = listener.set_nonblocking(true);
    std::thread::spawn(move || {
        while !stop_c.load(Ordering::Acquire) {
            match listener.accept() {
                Ok((stream, _)) => {
                    let _ = stream.set_nonblocking(false);
                    if active.fetch_add(1, Ordering::AcqRel) >= MAX_CONNS {
                        active.fetch_sub(1, Ordering::AcqRel);
                        continue;
                    }
                    let active_c = Arc::clone(&active);
                    let expected = token_c.clone();
                    let cb = Arc::clone(&on_call);
                    std::thread::spawn(move || {
                        struct Guard(Arc<AtomicUsize>);
                        impl Drop for Guard {
                            fn drop(&mut self) {
                                self.0.fetch_sub(1, Ordering::AcqRel);
                            }
                        }
                        let _g = Guard(active_c);
                        handle_conn(stream, &expected, &*cb);
                    });
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(40));
                }
                Err(_) => break,
            }
        }
    });
    *guard = Some(ServerHandle { path, token, stop });
    true
}

/// Stops the loopback listener and removes `<app data>/mcp` if owned by this process.
pub fn stop() {
    let Ok(mut guard) = slot().lock() else {
        return;
    };
    if let Some(h) = guard.take() {
        h.stop.store(true, Ordering::Release);
        if std::fs::read_to_string(&h.path)
            .ok()
            .is_some_and(|info| info.trim().ends_with(h.token.as_str()))
        {
            let _ = std::fs::remove_file(&h.path);
        }
    }
}

fn read_limited_line(reader: &mut impl BufRead, max: usize) -> Option<String> {
    let mut buf = Vec::new();
    let mut total = 0usize;
    loop {
        let avail = reader.fill_buf().ok()?;
        if avail.is_empty() {
            break;
        }
        if let Some(pos) = avail.iter().position(|&b| b == b'\n') {
            if total + pos > max {
                return None;
            }
            buf.extend_from_slice(&avail[..pos]);
            reader.consume(pos + 1);
            break;
        }
        let len = avail.len();
        if total + len > max {
            return None;
        }
        buf.extend_from_slice(avail);
        total += len;
        reader.consume(len);
    }
    if buf.is_empty() {
        return None;
    }
    String::from_utf8(buf).ok()
}

fn handle_conn(
    mut stream: TcpStream,
    expected_token: &str,
    on_call: &(dyn Fn(String, Value, mpsc::Sender<McpReply>) + Send + Sync),
) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
    let mut reader = BufReader::new(match stream.try_clone() {
        Ok(s) => s,
        Err(_) => return,
    });
    let Some(line) = read_limited_line(&mut reader, MAX_LINE_BYTES) else {
        return;
    };
    let Ok(req) = serde_json::from_str::<BridgeRequest>(&line) else {
        let _ = write_reply(&mut stream, false, "invalid request");
        return;
    };
    if !tokens_equal(&req.token, expected_token) {
        let _ = write_reply(&mut stream, false, "unauthorized");
        return;
    }
    let (tx, rx) = mpsc::channel();
    on_call(req.tool, req.args, tx);
    let reply = rx.recv_timeout(Duration::from_secs(15)).unwrap_or(McpReply {
        ok: false,
        text: "timeout waiting for browser".to_string(),
    });
    let _ = write_reply(&mut stream, reply.ok, &reply.text);
}

fn write_reply(stream: &mut TcpStream, ok: bool, text: &str) -> std::io::Result<()> {
    let mut out = serde_json::to_vec(&McpReply {
        ok,
        text: text.to_string(),
    })?;
    out.push(b'\n');
    stream.write_all(&out)?;
    stream.flush()
}

/// Constant-time comparison for equal-length ASCII hex tokens.
fn tokens_equal(a: &str, b: &str) -> bool {
    let (ab, bb) = (a.as_bytes(), b.as_bytes());
    if ab.len() != bb.len() {
        return false;
    }
    ab.iter().zip(bb.iter()).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// Checks whether an agent-supplied URL is allowed (`http://`, `https://`, or safe `rust://`).
pub fn is_allowed_url(raw: &str) -> bool {
    let Ok(url) = url::Url::parse(raw.trim()) else {
        return false;
    };
    matches!(url.scheme(), "http" | "https")
        || (url.scheme() == "rust"
            && url.query().is_none()
            && matches!(url.host_str(), Some("home" | "bookmarks" | "history")))
}

fn tool_defs() -> Value {
    json!([
        {
            "name": "list_tabs",
            "description": "List open browser tabs with index, title, URL, active, pinned, and js_mode state.",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "switch_tab",
            "description": "Switch the active browser tab by 0-based index.",
            "inputSchema": {
                "type": "object",
                "properties": { "index": { "type": "integer", "minimum": 0 } },
                "required": ["index"]
            }
        },
        {
            "name": "open_tab",
            "description": "Open an http(s) URL (or rust://home|bookmarks|history) in a new tab.",
            "inputSchema": {
                "type": "object",
                "properties": { "url": { "type": "string" } },
                "required": ["url"]
            }
        },
        {
            "name": "navigate",
            "description": "Navigate the active tab to an http(s) URL (or rust://home|bookmarks|history).",
            "inputSchema": {
                "type": "object",
                "properties": { "url": { "type": "string" } },
                "required": ["url"]
            }
        },
        {
            "name": "get_page_text",
            "description": "Extract title, URL, and visible text from the active tab.",
            "inputSchema": {
                "type": "object",
                "properties": { "max_chars": { "type": "integer", "minimum": 200, "maximum": 60000 } }
            }
        },
        {
            "name": "find_in_page",
            "description": "Find text in the active tab and return match count and surrounding snippets.",
            "inputSchema": {
                "type": "object",
                "properties": { "text": { "type": "string" } },
                "required": ["text"]
            }
        },
        {
            "name": "click_selector",
            "description": "Click the first visible element matching a CSS selector in a JS-mode tab.",
            "inputSchema": {
                "type": "object",
                "properties": { "selector": { "type": "string" } },
                "required": ["selector"]
            }
        },
        {
            "name": "fill_form",
            "description": "Fill form inputs in a JS-mode tab using index/value pairs.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "fields": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "index": { "type": "integer", "minimum": 0 },
                                "value": { "type": "string" }
                            },
                            "required": ["index", "value"]
                        }
                    }
                },
                "required": ["fields"]
            }
        },
        {
            "name": "search_bookmarks",
            "description": "Search saved bookmarks by title, URL, or note/comment.",
            "inputSchema": {
                "type": "object",
                "properties": { "query": { "type": "string" } },
                "required": ["query"]
            }
        },
        {
            "name": "add_bookmark",
            "description": "Add a bookmark (or update title/note if URL already exists).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "url": { "type": "string" },
                    "title": { "type": "string" },
                    "note": { "type": "string", "description": "Optional description or comment." }
                },
                "required": ["url"]
            }
        },
        {
            "name": "update_bookmark",
            "description": "Update an existing bookmark's title and/or note/comment by URL.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "url": { "type": "string" },
                    "title": { "type": "string" },
                    "note": { "type": "string" }
                },
                "required": ["url"]
            }
        },
        {
            "name": "delete_bookmark",
            "description": "Delete a saved bookmark by URL.",
            "inputSchema": {
                "type": "object",
                "properties": { "url": { "type": "string" } },
                "required": ["url"]
            }
        },
        {
            "name": "get_settings",
            "description": "Read current non-secret browser settings (theme, search_engine, language, bookmarks bar, tracker filter, https_only, js_hosts, reader options).",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "update_settings",
            "description": "Update safe browser settings immediately (theme: system|light|dark, search_engine: google|naver|duckduckgo|bing, language: ko|en|zh|ja, show_bookmarks_bar, tracker_filter, https_only, zoom, reader_theme, reader_font, reader_width, reader_size, add_js_host, remove_js_host).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "theme": { "type": "string" },
                    "search_engine": { "type": "string" },
                    "language": { "type": "string" },
                    "show_bookmarks_bar": { "type": "boolean" },
                    "tracker_filter": { "type": "boolean" },
                    "https_only": { "type": "boolean" },
                    "zoom": { "type": "number" },
                    "reader_theme": { "type": "string" },
                    "reader_font": { "type": "string" },
                    "reader_width": { "type": "string" },
                    "reader_size": { "type": "integer" },
                    "add_js_host": { "type": "string" },
                    "remove_js_host": { "type": "string" }
                }
            }
        },
        {
            "name": "search_history",
            "description": "Search browsing history by title or URL.",
            "inputSchema": {
                "type": "object",
                "properties": { "query": { "type": "string" } },
                "required": ["query"]
            }
        }
    ])
}

fn forward_to_browser(tool: &str, args: &Value) -> McpReply {
    let Some(path) = info_path() else {
        return McpReply {
            ok: false,
            text: "app data directory unavailable".to_string(),
        };
    };
    let Ok(info) = std::fs::read_to_string(&path) else {
        return McpReply {
            ok: false,
            text: "MCP bridge is disabled or Rust Clean Browser is not running (enable it in Settings).".to_string(),
        };
    };
    let Some((port_s, token)) = info.trim().split_once(' ') else {
        return McpReply {
            ok: false,
            text: "invalid MCP bridge state file".to_string(),
        };
    };
    let Ok(port) = port_s.parse::<u16>() else {
        return McpReply {
            ok: false,
            text: "invalid MCP bridge port".to_string(),
        };
    };
    let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    let Ok(mut s) = TcpStream::connect_timeout(&addr, Duration::from_secs(2)) else {
        return McpReply {
            ok: false,
            text: "could not connect to running Rust Clean Browser MCP bridge".to_string(),
        };
    };
    let _ = s.set_read_timeout(Some(Duration::from_secs(18)));
    let _ = s.set_write_timeout(Some(Duration::from_secs(3)));
    let mut payload = match serde_json::to_vec(&json!({
        "token": token,
        "tool": tool,
        "args": args,
    })) {
        Ok(v) => v,
        Err(e) => {
            return McpReply {
                ok: false,
                text: e.to_string(),
            };
        }
    };
    payload.push(b'\n');
    if s.write_all(&payload).and_then(|_| s.flush()).is_err() {
        return McpReply {
            ok: false,
            text: "failed to send request to browser".to_string(),
        };
    }
    let mut reader = BufReader::new(s);
    let Some(line) = read_limited_line(&mut reader, 4 * 1024 * 1024) else {
        return McpReply {
            ok: false,
            text: "empty response from browser".to_string(),
        };
    };
    serde_json::from_str(&line).unwrap_or(McpReply {
        ok: false,
        text: "invalid JSON response from browser".to_string(),
    })
}

fn handle_jsonrpc(req: &Value) -> Option<Value> {
    let id = req.get("id").cloned();
    let method = req.get("method").and_then(Value::as_str).unwrap_or("");
    // Notifications have no `id` and expect no reply.
    let id = id?;
    let result = match method {
        "initialize" => json!({
            "protocolVersion": "2024-11-05",
            "capabilities": { "tools": {} },
            "serverInfo": {
                "name": "rust-clean-browser",
                "version": env!("CARGO_PKG_VERSION")
            }
        }),
        "ping" => json!({}),
        "tools/list" => json!({ "tools": tool_defs() }),
        "tools/call" => {
            let params = req.get("params").unwrap_or(&Value::Null);
            let name = params.get("name").and_then(Value::as_str).unwrap_or("");
            let args = params.get("arguments").cloned().unwrap_or_else(|| json!({}));
            let reply = forward_to_browser(name, &args);
            json!({
                "content": [{ "type": "text", "text": reply.text }],
                "isError": !reply.ok
            })
        }
        _ => {
            return Some(json!({
                "jsonrpc": "2.0",
                "id": id,
                "error": { "code": -32601, "message": format!("Method not found: {method}") }
            }));
        }
    };
    Some(json!({ "jsonrpc": "2.0", "id": id, "result": result }))
}

/// Runs the stdio MCP JSON-RPC 2.0 loop (`rust-browser --mcp`).
pub fn run_stdio() {
    let stdin = std::io::stdin();
    let stdout = std::io::stdout();
    let mut out = stdout.lock();
    for line in stdin.lock().lines().map_while(Result::ok) {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Ok(req) = serde_json::from_str::<Value>(trimmed) else {
            continue;
        };
        if let Some(resp) = handle_jsonrpc(&req)
            && let Ok(bytes) = serde_json::to_vec(&resp)
        {
            let _ = out.write_all(&bytes);
            let _ = out.write_all(b"\n");
            let _ = out.flush();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_tokens_and_urls() {
        assert!(tokens_equal("abcd1234", "abcd1234"));
        assert!(!tokens_equal("abcd1234", "abcd1235"));
        assert!(!tokens_equal("abc", "abcd"));
        assert!(is_allowed_url("https://example.com/a?b=1"));
        assert!(is_allowed_url("http://localhost:3000"));
        assert!(is_allowed_url("rust://bookmarks"));
        assert!(!is_allowed_url("file:///etc/passwd"));
        assert!(!is_allowed_url("javascript:alert(1)"));
        assert!(!is_allowed_url("rust://history?clear=1"));
        assert!(!is_allowed_url("rust://bookmarks?del=0"));
    }

    #[test]
    fn jsonrpc_initialize_and_tools_list() {
        let init = handle_jsonrpc(&json!({"jsonrpc":"2.0","id":1,"method":"initialize"})).unwrap();
        assert_eq!(init["result"]["serverInfo"]["name"], "rust-clean-browser");
        let list = handle_jsonrpc(&json!({"jsonrpc":"2.0","id":2,"method":"tools/list"})).unwrap();
        let names: Vec<_> = list["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|t| t["name"].as_str())
            .collect();
        assert!(names.contains(&"list_tabs") && names.contains(&"get_page_text") && names.contains(&"fill_form"));
        assert!(!names.contains(&"run_command") && !names.contains(&"read_file"));
        assert!(handle_jsonrpc(&json!({"jsonrpc":"2.0","method":"notifications/initialized"})).is_none());
    }
}
