//! Embedded pdf.js annotator ("PDF 필기 모드"): highlight, freehand draw, text notes, stamps and
//! save-with-annotations, which WebView2's built-in PDF viewer lacks.
//!
//! The pruned pdf.js viewer (`vendor/pdfjs`, deflated by `build.rs`) is served to the WebView from
//! the custom origin `http://rcbpdf.localhost/`. The PDF itself is fetched by this process (local
//! file, or HTTP(S) with the browser's cookie jar) and served from `/pdf/<token>/<name>.pdf`, so the
//! viewer stays same-origin and no CORS is involved. Tokens are random and only handed out by the
//! app, so web pages can't use the protocol to read local files.

use crate::net::PersistentCookieJar;
use std::borrow::Cow;
use std::io::Read as _;
use std::sync::{Arc, Mutex, OnceLock};
use wry::RequestAsyncResponder;
use wry::http::{Request, Response};

include!(concat!(env!("OUT_DIR"), "/pdfjs_assets.rs")); // FILES: &[(&str, &[u8])] (deflated)

#[cfg(target_os = "windows")]
const ORIGIN: &str = "http://rcbpdf.localhost";
#[cfg(not(target_os = "windows"))]
const ORIGIN: &str = "rcbpdf://localhost";
const MAX_PDF_BYTES: u64 = 256 * 1024 * 1024;
const MAX_ANN_BYTES: usize = 16 * 1024 * 1024;

/// `true` when the URL path names a PDF (`.pdf`, any case; query/fragment ignored).
pub fn is_pdf_url(url: &str) -> bool {
    url::Url::parse(url).is_ok_and(|u| u.path().to_ascii_lowercase().ends_with(".pdf"))
}

/// Maps random tokens to the PDF source URLs the app chose to open in the annotator.
#[derive(Default)]
pub struct PdfSources(Mutex<Vec<(String, String)>>);

/// Newest tokens kept; older PDF tabs lose their annotator link (reloading the PDF re-issues one).
const MAX_SOURCES: usize = 64;

impl PdfSources {
    /// Viewer URL that shows `src` (a `file://` or `http(s)://` PDF URL).
    pub fn editor_url(&self, src: &str) -> String {
        let token = crate::single::random_token();
        let mut tokens = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let token = match tokens.iter().find(|(_, s)| s == src) {
            Some((t, _)) => t.clone(),
            None => {
                if tokens.len() >= MAX_SOURCES {
                    tokens.remove(0);
                }
                tokens.push((token.clone(), src.to_string()));
                token
            }
        };
        drop(tokens);
        let path = format!("/pdf/{token}/{}", enc(&file_name(src)));
        let lang = crate::i18n::current().code();
        format!("{ORIGIN}/reader/index.html?file={}&lang={lang}", enc(&path))
    }

    fn get(&self, token: &str) -> Option<String> {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .find(|(t, _)| t == token)
            .map(|(_, s)| s.clone())
    }

    pub fn set(&self, token: &str, new_src: String) {
        let mut tokens = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((_, s)) = tokens.iter_mut().find(|(t, _)| t == token) {
            *s = new_src;
        }
    }
}

fn local_path(src: &str) -> Option<std::path::PathBuf> {
    url::Url::parse(src)
        .ok()
        .filter(|u| u.scheme() == "file")
        .and_then(|u| u.to_file_path().ok())
}

fn write_pdf_file(path: &std::path::Path, bytes: &[u8]) -> Result<(), String> {
    let fname = path.file_name().and_then(|n| n.to_str()).unwrap_or("pdf");
    let tmp = path.with_file_name(format!(".{fname}.rcb.tmp"));
    if std::fs::write(&tmp, bytes).is_ok() {
        if std::fs::rename(&tmp, path).is_ok() {
            return Ok(());
        }
        let _ = std::fs::remove_file(&tmp);
    }
    std::fs::write(path, bytes).map_err(|e| e.to_string())
}

fn annotation_path(src: &str) -> Option<std::path::PathBuf> {
    use sha2::{Digest, Sha256};
    let key: String = Sha256::digest(src.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    Some(
        crate::bookmarks::app_data_dir()?
            .join("pdf_annotations")
            .join(format!("{key}.json")),
    )
}

fn write_annotation_file(path: &std::path::Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    write_pdf_file(path, bytes)
}

fn enc(s: &str) -> String {
    url::form_urlencoded::byte_serialize(s.as_bytes())
        .collect::<String>()
        .replace('+', "%20")
}

fn pct_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = b
            .get(i + 1..i + 3)
            .and_then(|h| std::str::from_utf8(h).ok())
            .and_then(|h| u8::from_str_radix(h, 16).ok());
        match (b[i], hex) {
            (b'%', Some(v)) => {
                out.push(v);
                i += 3;
            }
            (c, _) => {
                out.push(c);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Last path segment of the source, forced to end in `.pdf` (it names the saved file).
fn file_name(src: &str) -> String {
    let seg = url::Url::parse(src)
        .ok()
        .and_then(|u| u.path_segments().and_then(|mut s| s.next_back().map(pct_decode)))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "document".to_string());
    // Windows forbids these in file names.
    let seg: String = seg
        .chars()
        .map(|c| if r#"<>:"/\|?*"#.contains(c) { '_' } else { c })
        .collect();
    if seg.to_ascii_lowercase().ends_with(".pdf") {
        seg
    } else {
        format!("{seg}.pdf")
    }
}

fn mime(path: &str) -> &'static str {
    match path.rsplit('.').next().unwrap_or("") {
        "html" => "text/html; charset=utf-8",
        "mjs" | "js" => "text/javascript",
        "css" => "text/css",
        "json" => "application/json",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "wasm" => "application/wasm",
        "ftl" => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}

fn reply(status: u16, content_type: &str, cache_control: &str, body: Vec<u8>) -> Response<Cow<'static, [u8]>> {
    Response::builder()
        .status(status)
        .header("Content-Type", content_type)
        .header("Cache-Control", cache_control)
        .header("X-Content-Type-Options", "nosniff")
        .header("X-Frame-Options", "DENY")
        .header("Content-Security-Policy", "frame-ancestors 'none'")
        .header("Referrer-Policy", "no-referrer")
        .body(Cow::Owned(body))
        .unwrap_or_else(|_| Response::new(Cow::Borrowed(&[][..])))
}

fn has_pdf_header(bytes: &[u8]) -> bool {
    bytes[..bytes.len().min(1024)].windows(5).any(|w| w == b"%PDF-")
}

fn json_reply(status: u16, value: serde_json::Value) -> Response<Cow<'static, [u8]>> {
    reply(
        status,
        "application/json; charset=utf-8",
        "no-store",
        value.to_string().into_bytes(),
    )
}

fn pdf_http_client(cookies: Arc<PersistentCookieJar>) -> Result<&'static reqwest::Client, String> {
    static CLIENT: OnceLock<Result<reqwest::Client, String>> = OnceLock::new();
    match CLIENT.get_or_init(|| {
        reqwest::Client::builder()
            .cookie_provider(cookies)
            .timeout(std::time::Duration::from_secs(60))
            .user_agent("Mozilla/5.0")
            .build()
            .map_err(|e| e.to_string())
    }) {
        Ok(c) => Ok(c),
        Err(e) => Err(e.clone()),
    }
}

fn append_bounded(out: &mut Vec<u8>, chunk: &[u8], limit: u64) -> Result<(), String> {
    if (out.len() as u64).saturating_add(chunk.len() as u64) > limit {
        return Err(tr!("PDF가 너무 큼 (256MB 초과)").to_string());
    }
    out.extend_from_slice(chunk);
    Ok(())
}

/// Fetches the raw PDF bytes from a `file://` path or `http(s)://` URL (up to `MAX_PDF_BYTES`).
pub async fn load_pdf_bytes(src: &str, cookies: Arc<PersistentCookieJar>) -> Result<Vec<u8>, String> {
    let url = url::Url::parse(src).map_err(|e| e.to_string())?;
    match url.scheme() {
        "file" => {
            let path = url.to_file_path().map_err(|()| tr!("잘못된 파일 경로").to_string())?;
            tokio::task::spawn_blocking(move || {
                let file = std::fs::File::open(&path).map_err(|e| e.to_string())?;
                let mut out = Vec::new();
                file.take(MAX_PDF_BYTES + 1)
                    .read_to_end(&mut out)
                    .map_err(|e| e.to_string())?;
                if out.len() as u64 > MAX_PDF_BYTES {
                    return Err(tr!("PDF가 너무 큼 (256MB 초과)").to_string());
                }
                Ok(out)
            })
            .await
            .map_err(|e| e.to_string())?
        }
        "http" | "https" => {
            let client = pdf_http_client(cookies)?;
            let mut resp = client
                .get(url)
                .send()
                .await
                .and_then(|r| r.error_for_status())
                .map_err(|e| e.to_string())?;
            if resp.content_length().is_some_and(|n| n > MAX_PDF_BYTES) {
                return Err(tr!("PDF가 너무 큼 (256MB 초과)").to_string());
            }
            // Stream in chunks so chunked responses without Content-Length also honor MAX_PDF_BYTES.
            let initial_cap = resp.content_length().unwrap_or(0).min(16 * 1024 * 1024) as usize;
            let mut out = Vec::with_capacity(initial_cap);
            while let Some(chunk) = resp.chunk().await.map_err(|e| e.to_string())? {
                append_bounded(&mut out, &chunk, MAX_PDF_BYTES)?;
            }
            Ok(out)
        }
        other => Err(tr!("지원하지 않는 주소: {other}", other = other)),
    }
}

/// Handler for the `rcbpdf` custom protocol.
pub fn handle(
    sources: &Arc<PdfSources>,
    cookies: &Arc<PersistentCookieJar>,
    rt: &tokio::runtime::Handle,
    req: Request<Vec<u8>>,
    responder: RequestAsyncResponder,
) {
    if req
        .headers()
        .get("Sec-Fetch-Site")
        .and_then(|v| v.to_str().ok())
        .is_some_and(|s| s.eq_ignore_ascii_case("cross-site"))
    {
        return responder.respond(reply(403, "text/plain", "no-store", b"forbidden".to_vec()));
    }
    let path = req.uri().path().to_string();
    if path == "/rcb.css" {
        return responder.respond(reply(
            200,
            "text/css; charset=utf-8",
            "no-store",
            CUSTOM_CSS.as_bytes().to_vec(),
        ));
    }
    if let Some(rest) = path.strip_prefix("/meta/") {
        let token = rest.split('/').next().unwrap_or("");
        let Some(src) = sources.get(token) else {
            return responder.respond(json_reply(404, serde_json::json!({ "error": "unknown PDF token" })));
        };
        return responder.respond(json_reply(
            200,
            serde_json::json!({
                "canOverwrite": local_path(&src).is_some(),
                "fileName": file_name(&src),
            }),
        ));
    }
    if let Some(rest) = path.strip_prefix("/ann/") {
        let token = rest.split('/').next().unwrap_or("").to_string();
        let Some(src) = sources.get(&token) else {
            return responder.respond(json_reply(404, serde_json::json!({ "error": "unknown PDF token" })));
        };
        let Some(ann_path) = annotation_path(&src) else {
            return responder.respond(json_reply(
                500,
                serde_json::json!({ "error": "annotation directory unavailable" }),
            ));
        };
        match *req.method() {
            wry::http::Method::GET => {
                rt.spawn(async move {
                    let body = tokio::task::spawn_blocking(move || {
                        std::fs::read(&ann_path)
                            .ok()
                            .filter(|b| !b.is_empty() && b.len() <= MAX_ANN_BYTES)
                            .unwrap_or_else(|| b"{}".to_vec())
                    })
                    .await
                    .unwrap_or_else(|_| b"{}".to_vec());
                    responder.respond(reply(200, "application/json; charset=utf-8", "no-store", body));
                });
            }
            wry::http::Method::PUT | wry::http::Method::POST => {
                let body = req.into_body();
                if body.len() > MAX_ANN_BYTES
                    || serde_json::from_slice::<serde_json::Value>(&body)
                        .ok()
                        .is_none_or(|v| !v.is_object())
                {
                    return responder.respond(json_reply(
                        400,
                        serde_json::json!({ "status": "error", "message": "invalid annotation payload" }),
                    ));
                }
                rt.spawn(async move {
                    let res = tokio::task::spawn_blocking(move || write_annotation_file(&ann_path, &body)).await;
                    responder.respond(match res {
                        Ok(Ok(())) => json_reply(200, serde_json::json!({ "status": "saved" })),
                        Ok(Err(e)) => json_reply(500, serde_json::json!({ "status": "error", "message": e })),
                        Err(e) => json_reply(500, serde_json::json!({ "status": "error", "message": e.to_string() })),
                    });
                });
            }
            _ => {
                responder.respond(json_reply(
                    405,
                    serde_json::json!({ "status": "error", "message": "method not allowed" }),
                ));
            }
        }
        return;
    }
    if let Some(rest) = path.strip_prefix("/save/") {
        if req.method() != wry::http::Method::POST {
            return responder.respond(json_reply(
                405,
                serde_json::json!({ "status": "error", "message": "method not allowed" }),
            ));
        }
        let token = rest.split('/').next().unwrap_or("").to_string();
        let Some(src) = sources.get(&token) else {
            return responder.respond(json_reply(
                404,
                serde_json::json!({ "status": "error", "message": "unknown PDF token" }),
            ));
        };
        let saveas = req
            .uri()
            .query()
            .is_some_and(|q| q.split('&').any(|kv| kv == "mode=saveas"));
        let body = req.into_body();
        if body.is_empty() || body.len() as u64 > MAX_PDF_BYTES || !has_pdf_header(&body) {
            return responder.respond(json_reply(
                400,
                serde_json::json!({ "status": "error", "message": "invalid PDF payload" }),
            ));
        }
        let sources = Arc::clone(sources);
        rt.spawn(async move {
            let res = tokio::task::spawn_blocking(move || -> Response<Cow<'static, [u8]>> {
                if !saveas && let Some(path) = local_path(&src) {
                    return match write_pdf_file(&path, &body) {
                        Ok(()) => json_reply(
                            200,
                            serde_json::json!({
                                "status": "saved",
                                "fileName": file_name(&src),
                                "canOverwrite": true,
                            }),
                        ),
                        Err(e) => json_reply(500, serde_json::json!({ "status": "error", "message": e })),
                    };
                }
                let mut dialog = rfd::FileDialog::new()
                    .add_filter("PDF", &["pdf"])
                    .set_file_name(file_name(&src));
                if let Some(dir) = local_path(&src).and_then(|p| p.parent().map(std::path::Path::to_path_buf)) {
                    dialog = dialog.set_directory(dir);
                }
                let Some(mut dest) = dialog.save_file() else {
                    return json_reply(200, serde_json::json!({ "status": "cancelled" }));
                };
                if dest.extension().is_none() {
                    dest.set_extension("pdf");
                }
                match write_pdf_file(&dest, &body) {
                    Ok(()) => {
                        if let Ok(u) = url::Url::from_file_path(&dest) {
                            sources.set(&token, u.to_string());
                        }
                        let saved_name = dest
                            .file_name()
                            .and_then(|n| n.to_str())
                            .unwrap_or("document.pdf")
                            .to_string();
                        json_reply(
                            200,
                            serde_json::json!({
                                "status": "saved",
                                "fileName": saved_name,
                                "canOverwrite": true,
                            }),
                        )
                    }
                    Err(e) => json_reply(500, serde_json::json!({ "status": "error", "message": e })),
                }
            })
            .await;
            responder.respond(match res {
                Ok(r) => r,
                Err(e) => json_reply(500, serde_json::json!({ "status": "error", "message": e.to_string() })),
            });
        });
        return;
    }
    if let Some(rest) = path.strip_prefix("/pdf/") {
        let token = rest.split('/').next().unwrap_or("");
        let Some(src) = sources.get(token) else {
            return responder.respond(reply(404, "text/plain", "no-store", b"unknown PDF token".to_vec()));
        };
        let name = file_name(&src);
        let cookies = Arc::clone(cookies);
        rt.spawn(async move {
            responder.respond(match load_pdf_bytes(&src, cookies).await {
                Ok(bytes) => Response::builder()
                    .status(200)
                    .header("Content-Type", "application/pdf")
                    .header(
                        "Content-Disposition",
                        format!("inline; filename*=UTF-8''{}", enc(&name)),
                    )
                    .header("Accept-Ranges", "none")
                    .header("Cache-Control", "no-store")
                    .header("X-Content-Type-Options", "nosniff")
                    .header("X-Frame-Options", "DENY")
                    .header("Content-Security-Policy", "frame-ancestors 'none'")
                    .header("Referrer-Policy", "no-referrer")
                    .body(Cow::Owned(bytes))
                    .unwrap_or_else(|_| Response::new(Cow::Borrowed(&[][..]))),
                Err(e) => reply(502, "text/plain; charset=utf-8", "no-store", e.into_bytes()),
            });
        });
        return;
    }
    let key = path.trim_start_matches('/');
    let found = FILES
        .iter()
        .find(|(n, _)| *n == key)
        .and_then(|(_, z)| miniz_oxide::inflate::decompress_to_vec(z).ok());
    responder.respond(match found {
        Some(body) => reply(200, mime(key), "private, max-age=3600", body),
        None => reply(404, "text/plain", "no-store", b"not found".to_vec()),
    });
}

/// Extracts readable UTF-8 text from raw PDF bytes using `pdf_extract`, formatted by page and
/// safely capped to `max_chars` characters. Returns `Ok("")` when a PDF has no selectable text layer.
pub fn extract_pdf_text(bytes: &[u8], max_chars: usize) -> Result<String, String> {
    if bytes.is_empty() || max_chars == 0 {
        return Ok(String::new());
    }
    let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(
        || match pdf_extract::extract_text_from_mem_by_pages(bytes) {
            Ok(pages) if !pages.is_empty() => Ok(pages),
            Ok(_) | Err(_) => pdf_extract::extract_text_from_mem(bytes).map(|t| vec![t]),
        },
    ));
    let pages = match res {
        Ok(Ok(pages)) => pages,
        Ok(Err(e)) => return Err(tr!("PDF 텍스트 추출 실패: {e}", e = e)),
        Err(_) => return Err(tr!("손상되었거나 지원하지 않는 PDF 형식입니다.").to_string()),
    };
    let total = pages.len();
    let mut out = String::new();
    let mut truncated = false;
    for (idx, raw) in pages.into_iter().enumerate() {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        let chunk = if total > 1 {
            format!("[Page {}/{}]\n{trimmed}\n\n", idx + 1, total)
        } else {
            format!("{trimmed}\n")
        };
        let cur_chars = out.chars().count();
        let rem = max_chars.saturating_sub(cur_chars);
        if rem == 0 {
            truncated = true;
            break;
        }
        if chunk.chars().count() <= rem {
            out.push_str(&chunk);
        } else {
            out.extend(chunk.chars().take(rem));
            truncated = true;
            break;
        }
    }
    let out = out.trim_end().to_string();
    if truncated && total > 1 {
        Ok(tr!("{out}\n\n…(총 {total}쪽 중 앞부분 발췌)", out = out, total = total))
    } else {
        Ok(out)
    }
}

/// Served from `/rcb.css` (same-origin) so `viewer.html`'s `style-src 'self'` CSP allows it.
const CUSTOM_CSS: &str = r#"#rcb-pdf-pill{position:fixed;bottom:16px;left:50%;transform:translateX(-50%);z-index:9999;display:none;align-items:center;gap:6px;padding:6px 10px;border-radius:999px;background:rgba(255,255,255,0.88);backdrop-filter:blur(12px);color:#14161a;border:1px solid rgba(0,0,0,0.12);box-shadow:0 8px 24px rgba(0,0,0,0.16);font:600 12px/1 system-ui,-apple-system,sans-serif;user-select:none;}
@media(prefers-color-scheme:dark){#rcb-pdf-pill{background:rgba(28,30,36,0.9);color:#f1f2f5;border-color:rgba(255,255,255,0.16);box-shadow:0 8px 24px rgba(0,0,0,0.45);}}
#rcb-pdf-pill .rcb-lbl{padding:0 4px;opacity:.75;font-size:11px;}
#rcb-pdf-pill .rcb-dot{width:18px;height:18px;border-radius:999px;border:2px solid transparent;padding:0;cursor:pointer;box-shadow:inset 0 0 0 1px rgba(0,0,0,0.18);}
#rcb-pdf-pill .rcb-dot.on{border-color:#2563eb;transform:scale(1.12);}
#rcb-pdf-pill .rcb-btn{border:none;background:rgba(128,128,128,0.14);color:inherit;height:24px;min-width:24px;padding:0 7px;border-radius:999px;cursor:pointer;font:inherit;}
#rcb-pdf-pill .rcb-btn.on{background:#2563eb;color:#fff;}
#rcb-pdf-pill .rcb-btn.danger{background:rgba(239,68,68,0.16);color:#dc2626;}
@media(prefers-color-scheme:dark){#rcb-pdf-pill .rcb-btn.danger{background:rgba(239,68,68,0.24);color:#f87171;}}
#rcb-pdf-pill .rcb-sep{width:1px;height:16px;background:rgba(128,128,128,0.28);margin:0 2px;}
#rcb-pdf-toast{position:fixed;bottom:58px;left:50%;transform:translateX(-50%);z-index:10000;padding:7px 14px;border-radius:999px;background:rgba(20,22,26,0.9);color:#fff;font:600 12px/1.2 system-ui,-apple-system,sans-serif;pointer-events:none;opacity:0;transition:opacity .18s ease;box-shadow:0 6px 20px rgba(0,0,0,0.24);}
#rcb-pdf-toast.show{opacity:1;}
#toolbarContainer{box-shadow:0 1px 0 rgba(0,0,0,0.08) !important;background:rgba(249,250,251,0.92) !important;backdrop-filter:blur(12px);}
:root{--toolbar-height:38px;}
#toolbarViewer{padding:0 6px !important;}
.toolbarButton.rcb-svg-btn::before{display:none !important;content:none !important;}
.toolbarButton.rcb-svg-btn{color:var(--toolbar-icon-bg-color);width:28px;height:28px;align-self:center;}
.toolbarButton.rcb-svg-btn:is(:hover,:focus-visible){color:var(--toolbar-icon-hover-bg-color);}
.toolbarButton.rcb-svg-btn.toggled{color:#2563eb !important;}
.toolbarButton.rcb-svg-btn svg{display:block;flex-shrink:0;}
#toolbarContainer .toolbarButton,#toolbarContainer .dropdownToolbarButton{border-radius:6px !important;transition:background-color .14s ease,color .14s ease;}
#toolbarContainer .toolbarButton.toggled{background:rgba(37,99,235,0.14) !important;color:#2563eb !important;}
#viewerContainer{background:#eceff4 !important;}
#viewer .page{border:none !important;box-shadow:0 2px 10px rgba(0,0,0,0.12) !important;border-radius:4px;overflow:hidden;}
@media(prefers-color-scheme:dark){
#toolbarContainer{background:rgba(26,28,34,0.92) !important;box-shadow:0 1px 0 rgba(255,255,255,0.08) !important;}
#toolbarContainer .toolbarButton.toggled{background:rgba(59,130,246,0.22) !important;color:#60a5fa !important;}
.toolbarButton.rcb-svg-btn.toggled{color:#60a5fa !important;}
#viewerContainer{background:#181a20 !important;}
#viewer .page{box-shadow:0 4px 16px rgba(0,0,0,0.45) !important;}
}
#rcb-pdf-progress{position:fixed;top:var(--toolbar-height);left:0;height:2.5px;width:0;z-index:9998;background:#2563eb;pointer-events:none;transition:width .15s ease;}
body:has(#viewerContainer.pdfPresentationMode) #rcb-pdf-progress,:fullscreen #rcb-pdf-progress{display:none !important;}
#downloadButton{position:relative;}
#downloadButton.rcb-dirty::after{content:"";position:absolute;top:4px;right:4px;width:6px;height:6px;border-radius:999px;background:#2563eb;box-shadow:0 0 0 1.5px #fff;}
html[data-rcb-pdf-theme="sepia"] #viewerContainer{background:#e8dfd0 !important;}
html[data-rcb-pdf-theme="sepia"] .page .canvasWrapper{filter:sepia(0.24) brightness(0.97) contrast(0.98);}
html[data-rcb-pdf-theme="sage"] #viewerContainer{background:#dce8de !important;}
html[data-rcb-pdf-theme="sage"] .page .canvasWrapper{filter:sepia(0.18) hue-rotate(68deg) saturate(0.85) brightness(0.97);}
html[data-rcb-pdf-theme="dark"] #viewerContainer{background:#14161b !important;}
html[data-rcb-pdf-theme="dark"] .page .canvasWrapper{filter:invert(0.88) hue-rotate(180deg) contrast(0.95);}
.toolbarButton.rcb-svg-btn.bmarked svg path{fill:currentColor;}
#rcb-pdf-bmarks-btn[data-count]::after{content:attr(data-count);position:absolute;top:2px;right:2px;min-width:13px;height:13px;padding:0 3px;border-radius:999px;background:#2563eb;color:#fff;font:700 9px/13px system-ui,-apple-system,sans-serif;text-align:center;}
#rcb-pdf-bm-ticks{position:fixed;top:var(--toolbar-height);left:0;right:0;height:4px;pointer-events:none;z-index:9999;}
.rcb-bm-tick{position:absolute;top:-1px;width:4px;height:5px;border-radius:2px;background:#f59e0b;transform:translateX(-50%);}
#rcb-pdf-bmarks-panel{position:fixed;top:calc(var(--toolbar-height) + 6px);left:50%;transform:translateX(-50%);width:290px;max-height:360px;overflow-y:auto;z-index:10001;border-radius:10px;padding:8px;display:none;background:rgba(255,255,255,0.94);backdrop-filter:blur(14px);color:#14161a;border:1px solid rgba(0,0,0,0.12);box-shadow:0 12px 32px rgba(0,0,0,0.18);font:500 12px/1.35 system-ui,-apple-system,sans-serif;}
#rcb-pdf-bmarks-panel.open{display:block;}
.rcb-bm-hdr{font:700 11px/1.2 system-ui,-apple-system,sans-serif;opacity:.7;padding:2px 6px 6px;border-bottom:1px solid rgba(128,128,128,0.2);margin-bottom:4px;}
.rcb-bm-row{display:flex;align-items:center;gap:6px;padding:5px 6px;border-radius:6px;cursor:pointer;}
.rcb-bm-row:hover{background:rgba(37,99,235,0.1);}
.rcb-bm-pg{font:700 11px/1 system-ui,-apple-system,sans-serif;padding:3px 6px;border-radius:5px;background:rgba(37,99,235,0.12);color:#2563eb;flex-shrink:0;}
.rcb-bm-note{flex:1;min-width:0;overflow:hidden;text-overflow:ellipsis;white-space:nowrap;opacity:.85;}
.rcb-bm-act{border:none;background:transparent;color:inherit;opacity:.6;cursor:pointer;padding:2px 4px;border-radius:4px;font:inherit;}
.rcb-bm-act:hover{opacity:1;background:rgba(128,128,128,0.18);}
.rcb-bm-input{flex:1;min-width:0;border:1px solid #2563eb;border-radius:5px;padding:2px 6px;font:inherit;background:transparent;color:inherit;outline:none;}
.rcb-bm-empty{padding:14px 8px;text-align:center;opacity:.65;font-size:11px;}
#rcb-pdf-hud{position:fixed;right:16px;bottom:14px;z-index:9990;padding:5px 10px;border-radius:999px;font:600 11px/1 system-ui,-apple-system,sans-serif;font-variant-numeric:tabular-nums;background:rgba(255,255,255,0.82);backdrop-filter:blur(10px);color:#374151;border:1px solid rgba(0,0,0,0.08);box-shadow:0 4px 14px rgba(0,0,0,0.1);cursor:pointer;user-select:none;opacity:.78;transition:opacity .15s ease;}
#rcb-pdf-hud:hover{opacity:1;}
html.rcb-focus-mode #toolbarContainer{transform:translateY(-100%);opacity:0;pointer-events:none;transition:transform .18s ease,opacity .18s ease;}
html.rcb-focus-mode.rcb-focus-peek #toolbarContainer{transform:translateY(0);opacity:1;pointer-events:auto;}
html.rcb-focus-mode #viewerContainer{top:0 !important;}
html.rcb-focus-mode #rcb-pdf-progress,html.rcb-focus-mode #rcb-pdf-bm-ticks{top:0;}
body:has(#viewerContainer.pdfPresentationMode) #rcb-pdf-bm-ticks,body:has(#viewerContainer.pdfPresentationMode) #rcb-pdf-hud,:fullscreen #rcb-pdf-bm-ticks,:fullscreen #rcb-pdf-hud{display:none !important;}
html.rcb-eraser-mode #viewerContainer,html.rcb-eraser-mode #viewerContainer *{cursor:crosshair !important;}
html.rcb-eraser-mode #viewerContainer{user-select:none !important;}
html.rcb-eraser-mode #editorHighlightButton.toggled,html.rcb-autoselect-mode #editorHighlightButton.toggled{background:none !important;color:var(--toolbar-icon-bg-color) !important;}
#rcb-pdf-laser{position:fixed;inset:0;width:100%;height:100%;pointer-events:none;z-index:10002;display:none;}
html.rcb-laser-mode #rcb-pdf-laser{display:block;}
html.rcb-laser-mode #viewerContainer{cursor:none !important;user-select:none !important;}
@media(prefers-color-scheme:dark){
#rcb-pdf-bmarks-panel{background:rgba(28,30,36,0.95);color:#f1f2f5;border-color:rgba(255,255,255,0.16);box-shadow:0 12px 32px rgba(0,0,0,0.5);}
.rcb-bm-pg{background:rgba(59,130,246,0.2);color:#60a5fa;}
#rcb-pdf-hud{background:rgba(28,30,36,0.84);color:#d1d5db;border-color:rgba(255,255,255,0.12);}
}
"#;

/// Runs in every WebView page; only acts on the annotator origin. Turns PDF JavaScript off
/// (a PDF is untrusted input), opens documents fit-to-width, enables selection floating
/// highlights, keeps bulky parameter popovers hidden while annotating, and mounts a slim
/// floating quick pill with note-app keyboard shortcuts.
pub const INIT_SCRIPT: &str = r#"(function () {
  if (location.hostname !== 'rcbpdf.localhost' && location.protocol !== 'rcbpdf:') return;
  if (location.pathname.indexOf('/reader/') === 0) return;
  try {
    var k = 'pdfjs.preferences', p = JSON.parse(localStorage.getItem(k) || '{}');
    var want = {
      enableScripting: false,
      defaultZoomValue: 'page-width',
      enableHighlightFloatingButton: true
    }, changed = false;
    for (var a in want) if (p[a] !== want[a]) { p[a] = want[a]; changed = true; }
    if (changed) localStorage.setItem(k, JSON.stringify(p));
  } catch (e) {}

  function initAnnotatorUx() {
    try {
      if (document.getElementById('rcb-pdf-pill')) return;
      var hlBtn = document.getElementById('editorHighlightButton');
      var inkBtn = document.getElementById('editorInkButton');
      var txtBtn = document.getElementById('editorFreeTextButton');
      var hlBar = document.getElementById('editorHighlightParamsToolbar');
      var inkBar = document.getElementById('editorInkParamsToolbar');
      var txtBar = document.getElementById('editorFreeTextParamsToolbar');
      var picker = document.getElementById('editorHighlightColorPicker');
      var hlShowAll = document.getElementById('editorHighlightShowAll');
      var inkColor = document.getElementById('editorInkColor');
      var inkThick = document.getElementById('editorInkThickness');
      var inkOpacity = document.getElementById('editorInkOpacity');
      var txtColor = document.getElementById('editorFreeTextColor');
      var txtSize = document.getElementById('editorFreeTextFontSize');
      var viewerContainer = document.getElementById('viewerContainer');
      if (!hlBtn || !inkBtn || !txtBtn) return;

      var tools = [
        { key: 'hl', btn: hlBtn, bar: hlBar, label: '⟦형광펜⟧' },
        { key: 'ink', btn: inkBtn, bar: inkBar, label: '⟦그리기⟧' },
        { key: 'txt', btn: txtBtn, bar: txtBar, label: '⟦텍스트⟧' }
      ];

      function hideBar(t) {
        if (t && t.bar) t.bar.classList.add('hidden');
        if (t && t.btn) t.btn.setAttribute('aria-expanded', 'false');
      }
      function hideAllBars() { tools.forEach(hideBar); }
      function activeTool() {
        for (var i = 0; i < tools.length; i++) {
          if (tools[i].btn.classList.contains('toggled')) return tools[i];
        }
        return null;
      }

      if (!document.getElementById('rcb-pdf-css')) {
        var cssLink = document.createElement('link');
        cssLink.id = 'rcb-pdf-css';
        cssLink.rel = 'stylesheet';
        cssLink.href = '/rcb.css';
        document.head.appendChild(cssLink);
      }

      var pill = document.createElement('div');
      pill.id = 'rcb-pdf-pill';
      document.body.appendChild(pill);

      var progressBar = document.createElement('div');
      progressBar.id = 'rcb-pdf-progress';
      document.body.appendChild(progressBar);

      var bmTicks = document.createElement('div');
      bmTicks.id = 'rcb-pdf-bm-ticks';
      document.body.appendChild(bmTicks);

      var bmPanel = document.createElement('div');
      bmPanel.id = 'rcb-pdf-bmarks-panel';
      document.body.appendChild(bmPanel);

      var hud = document.createElement('div');
      hud.id = 'rcb-pdf-hud';
      document.body.appendChild(hud);

      var laserCanvas = document.createElement('canvas');
      laserCanvas.id = 'rcb-pdf-laser';
      document.body.appendChild(laserCanvas);

      var toast = document.createElement('div');
      toast.id = 'rcb-pdf-toast';
      document.body.appendChild(toast);
      var toastTimer = null;
      function showToast(msg) {
        toast.textContent = msg;
        toast.classList.add('show');
        clearTimeout(toastTimer);
        toastTimer = setTimeout(function () { toast.classList.remove('show'); }, 2200);
      }

      var fileParam = new URLSearchParams(location.search).get('file') || '';
      var tokenMatch = fileParam.match(/^\/pdf\/([^\/]+)\//);
      var pdfToken = tokenMatch ? decodeURIComponent(tokenMatch[1]) : '';
      var urlFileName = '';
      try {
        var lastSeg = fileParam.split('/').pop() || '';
        urlFileName = decodeURIComponent(lastSeg);
      } catch (e) {}
      var meta = { canOverwrite: false, fileName: '' };
      var dlBtn = document.getElementById('downloadButton');
      var secDlBtn = document.getElementById('secondaryDownload');
      var isDirty = false;
      function setDirty(v) {
        isDirty = !!v;
        if (dlBtn) dlBtn.classList.toggle('rcb-dirty', isDirty);
      }

      function syncSaveTitles() {
        if (dlBtn) {
          dlBtn.title = meta.canOverwrite ? '⟦저장 · 덮어쓰기 (Ctrl+S)⟧' : '⟦저장 (Ctrl+S)⟧';
        }
      }

      if (pdfToken) {
        fetch('/meta/' + encodeURIComponent(pdfToken))
          .then(function (r) { return r.ok ? r.json() : null; })
          .then(function (j) {
            if (j) {
              meta.canOverwrite = !!j.canOverwrite;
              meta.fileName = j.fileName || '';
              syncSaveTitles();
            }
          })
          .catch(function () {});
      }

      if (dlBtn && !document.getElementById('rcb-pdf-saveas-btn')) {
        var saveAsBtn = document.createElement('button');
        saveAsBtn.id = 'rcb-pdf-saveas-btn';
        saveAsBtn.type = 'button';
        saveAsBtn.className = 'toolbarButton rcb-svg-btn';
        saveAsBtn.title = '⟦다른 이름으로 저장 (Ctrl+Shift+S)⟧';
        saveAsBtn.innerHTML =
          '<svg width="16" height="16" viewBox="0 0 16 16" fill="none" stroke="currentColor" ' +
          'stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">' +
          '<path d="M3 2.5h7.5L13 5v8.5a1 1 0 0 1-1 1H3a1 1 0 0 1-1-1v-10a1 1 0 0 1 1-1z"/>' +
          '<path d="M5 2.5v3.5h5V2.5"/>' +
          '<path d="M5 10.5h6M8 8.5v4"/>' +
          '</svg>';
        saveAsBtn.addEventListener('click', function (e) {
          e.preventDefault();
          e.stopPropagation();
          savePdf('saveas');
        });
        dlBtn.insertAdjacentElement('afterend', saveAsBtn);
      }

      var saving = false;
      async function savePdf(mode) {
        if (saving) return;
        var A = window.PDFViewerApplication;
        var doc = A && A.pdfDocument;
        if (!pdfToken || !doc) {
          return;
        }
        saving = true;
        try {
          var uiMgr = getUiManager();
          if (uiMgr && typeof uiMgr.endCurrentEditing === 'function') {
            uiMgr.endCurrentEditing();
          }
          var hasEdits = !!(isDirty || (doc.annotationStorage && doc.annotationStorage.size > 0));
          var bytes = hasEdits ? await doc.saveDocument() : await doc.getData();
          var resp = await fetch('/save/' + encodeURIComponent(pdfToken) + '?mode=' + (mode === 'saveas' ? 'saveas' : 'overwrite'), {
            method: 'POST',
            headers: { 'Content-Type': 'application/pdf' },
            body: bytes
          });
          var res = await resp.json();
          if (res && res.status === 'saved') {
            meta.canOverwrite = !!res.canOverwrite;
            meta.fileName = res.fileName || meta.fileName;
            syncSaveTitles();
            if (doc.annotationStorage && typeof doc.annotationStorage.resetModified === 'function') {
              doc.annotationStorage.resetModified();
            }
            setDirty(false);
            showToast('⟦저장됨⟧: ' + (meta.fileName || 'PDF'));
          } else if (res && res.status === 'error') {
            showToast('⟦저장 실패⟧: ' + (res.message || ''));
          }
        } catch (err) {
          showToast('⟦저장 실패⟧');
        } finally {
          saving = false;
        }
      }

      var scaleSelectContainer = document.getElementById('scaleSelectContainer');
      var themeKey = 'rcb.pdf.theme';
      var themes = ['', 'sepia', 'sage', 'dark'];
      var currentTheme = '';
      try {
        var savedTheme = localStorage.getItem(themeKey) || '';
        if (themes.indexOf(savedTheme) >= 0) currentTheme = savedTheme;
      } catch (e) {}

      function applyTheme(t) {
        currentTheme = t || '';
        if (currentTheme) {
          document.documentElement.dataset.rcbPdfTheme = currentTheme;
        } else {
          delete document.documentElement.dataset.rcbPdfTheme;
        }
        try { localStorage.setItem(themeKey, currentTheme); } catch (e) {}
        var tb = document.getElementById('rcb-pdf-theme-btn');
        if (tb) tb.classList.toggle('toggled', !!currentTheme);
      }
      applyTheme(currentTheme);

      function toggleFit() {
        var A = window.PDFViewerApplication;
        var pv = A && A.pdfViewer;
        if (!pv) return;
        var next = pv.currentScaleValue === 'page-fit' ? 'page-width' : 'page-fit';
        pv.currentScaleValue = next;
        var fb = document.getElementById('rcb-pdf-fit-btn');
        if (fb) fb.classList.toggle('toggled', next === 'page-fit');
      }

      function toggleSpread() {
        var A = window.PDFViewerApplication;
        var pv = A && A.pdfViewer;
        if (!pv) return;
        var next = pv.spreadMode === 0 ? 1 : 0;
        pv.spreadMode = next;
        var sb = document.getElementById('rcb-pdf-spread-btn');
        if (sb) sb.classList.toggle('toggled', next !== 0);
      }

      function rotateCw() {
        var A = window.PDFViewerApplication;
        if (A && A.eventBus) A.eventBus.dispatch('rotatecw');
      }

      function cycleTheme() {
        var idx = themes.indexOf(currentTheme);
        var next = themes[(idx + 1) % themes.length];
        applyTheme(next);
        var label = next === 'sepia'
          ? '⟦세피아 테마⟧'
          : (next === 'sage' ? '⟦연녹색 테마⟧' : (next === 'dark' ? '⟦다크 리딩 테마⟧' : '⟦기본 테마⟧'));
        showToast(label);
      }

      var bmKey = 'rcb.pdf.bookmarks';
      function loadBookmarks() {
        try {
          var all = JSON.parse(localStorage.getItem(bmKey) || '{}');
          var arr = all[docPosId()];
          return Array.isArray(arr) ? arr : [];
        } catch (e) { return []; }
      }
      function saveBookmarks(list) {
        try {
          var all = JSON.parse(localStorage.getItem(bmKey) || '{}');
          all[docPosId()] = list;
          var keys = Object.keys(all);
          if (keys.length > 100) {
            keys.slice(0, keys.length - 100).forEach(function (k) { delete all[k]; });
          }
          localStorage.setItem(bmKey, JSON.stringify(all));
        } catch (e) {}
      }
      function isBookmarked(page) {
        return loadBookmarks().some(function (b) { return b.page === page; });
      }
      function jumpToPage(p) {
        var A = window.PDFViewerApplication;
        var pv = A && A.pdfViewer;
        if (!pv) return;
        var cur = pv.currentPageNumber || 1;
        if (cur !== p) {
          jumpBack.push(cur);
          if (jumpBack.length > 30) jumpBack.shift();
          jumpFwd = [];
        }
        navigatingJump = true;
        pv.currentPageNumber = p;
        lastPage = p;
        setTimeout(function () { navigatingJump = false; }, 120);
      }
      function toggleBookmark(page) {
        var A = window.PDFViewerApplication;
        var p = page || (A && A.pdfViewer && A.pdfViewer.currentPageNumber) || 1;
        var list = loadBookmarks();
        var idx = list.findIndex(function (b) { return b.page === p; });
        if (idx >= 0) {
          list.splice(idx, 1);
          showToast('⟦책갈피 해제⟧ (p.' + p + ')');
        } else {
          list.push({ page: p, note: '', ts: Date.now() });
          list.sort(function (a, b) { return a.page - b.page; });
          showToast('⟦책갈피 추가⟧ (p.' + p + ')');
        }
        saveBookmarks(list);
        syncBookmarkUi();
        if (bmPanel.classList.contains('open')) renderBookmarkPanel();
      }
      function removeBookmark(page) {
        var list = loadBookmarks().filter(function (b) { return b.page !== page; });
        saveBookmarks(list);
        syncBookmarkUi();
        if (bmPanel.classList.contains('open')) renderBookmarkPanel();
      }
      function setBookmarkNote(page, note) {
        var list = loadBookmarks();
        var item = list.find(function (b) { return b.page === page; });
        if (item) {
          item.note = String(note || '').trim();
          saveBookmarks(list);
          if (bmPanel.classList.contains('open')) renderBookmarkPanel();
        }
      }
      function syncBookmarkUi() {
        var A = window.PDFViewerApplication;
        var cur = (A && A.pdfViewer && A.pdfViewer.currentPageNumber) || 1;
        var total = (A && A.pagesCount) || (A && A.pdfViewer && A.pdfViewer.pagesCount) || 1;
        var list = loadBookmarks();
        var bb = document.getElementById('rcb-pdf-bmark-btn');
        if (bb) bb.classList.toggle('bmarked', list.some(function (b) { return b.page === cur; }));
        var bsb = document.getElementById('rcb-pdf-bmarks-btn');
        if (bsb) {
          if (list.length > 0) bsb.setAttribute('data-count', String(list.length));
          else bsb.removeAttribute('data-count');
        }
        bmTicks.textContent = '';
        if (total > 0) {
          list.forEach(function (b) {
            var tick = document.createElement('div');
            tick.className = 'rcb-bm-tick';
            var pct = Math.max(0.5, Math.min(99.5, (b.page / total) * 100));
            tick.style.left = pct.toFixed(2) + '%';
            bmTicks.appendChild(tick);
          });
        }
        updateHud(cur, total, list);
      }
      function renderBookmarkPanel() {
        var list = loadBookmarks();
        bmPanel.textContent = '';
        var hdr = document.createElement('div');
        hdr.className = 'rcb-bm-hdr';
        hdr.textContent = '⟦책갈피⟧ (' + list.length + ')';
        bmPanel.appendChild(hdr);
        if (!list.length) {
          var emp = document.createElement('div');
          emp.className = 'rcb-bm-empty';
          emp.textContent = '⟦책갈피 없음 (B 키로 추가)⟧';
          bmPanel.appendChild(emp);
          return;
        }
        list.forEach(function (item) {
          var row = document.createElement('div');
          row.className = 'rcb-bm-row';
          var pg = document.createElement('span');
          pg.className = 'rcb-bm-pg';
          pg.textContent = 'p.' + item.page;
          row.appendChild(pg);
          var note = document.createElement('span');
          note.className = 'rcb-bm-note';
          note.textContent = item.note || ('p.' + item.page);
          row.appendChild(note);
          var edit = document.createElement('button');
          edit.type = 'button';
          edit.className = 'rcb-bm-act';
          edit.textContent = '✎';
          edit.addEventListener('click', function (e) {
            e.stopPropagation();
            var inp = document.createElement('input');
            inp.type = 'text';
            inp.className = 'rcb-bm-input';
            inp.value = item.note || '';
            inp.placeholder = '⟦메모 입력⟧';
            note.replaceWith(inp);
            inp.focus();
            inp.select();
            var done = false;
            function commit(save) {
              if (done) return;
              done = true;
              if (save) setBookmarkNote(item.page, inp.value);
              else renderBookmarkPanel();
            }
            inp.addEventListener('keydown', function (ev) {
              if (ev.key === 'Enter') { ev.preventDefault(); ev.stopPropagation(); commit(true); }
              else if (ev.key === 'Escape') { ev.preventDefault(); ev.stopPropagation(); commit(false); }
            });
            inp.addEventListener('blur', function () { commit(true); });
          });
          row.appendChild(edit);
          var del = document.createElement('button');
          del.type = 'button';
          del.className = 'rcb-bm-act';
          del.textContent = '✕';
          del.addEventListener('click', function (e) {
            e.stopPropagation();
            removeBookmark(item.page);
          });
          row.appendChild(del);
          row.addEventListener('click', function () {
            jumpToPage(item.page);
            toggleBookmarkPanel(false);
          });
          bmPanel.appendChild(row);
        });
      }
      function toggleBookmarkPanel(force) {
        var open = typeof force === 'boolean' ? force : !bmPanel.classList.contains('open');
        if (open) {
          renderBookmarkPanel();
          bmPanel.classList.add('open');
        } else {
          bmPanel.classList.remove('open');
        }
        var bsb = document.getElementById('rcb-pdf-bmarks-btn');
        if (bsb) bsb.classList.toggle('toggled', open);
      }

      var focusMode = false;
      function toggleFocusMode(force) {
        focusMode = typeof force === 'boolean' ? force : !focusMode;
        document.documentElement.classList.toggle('rcb-focus-mode', focusMode);
        if (!focusMode) document.documentElement.classList.remove('rcb-focus-peek');
        var fb = document.getElementById('rcb-pdf-focus-btn');
        if (fb) fb.classList.toggle('toggled', focusMode);
        showToast(focusMode ? '⟦집중 읽기 모드⟧' : '⟦일반 모드⟧');
      }
      window.addEventListener('mousemove', function (e) {
        if (!focusMode) return;
        if (e.clientY <= 24) document.documentElement.classList.add('rcb-focus-peek');
        else if (e.clientY > 64 && !bmPanel.classList.contains('open')) {
          document.documentElement.classList.remove('rcb-focus-peek');
        }
      });

      function updateHud(page, total, list) {
        var p = page || 1;
        var n = total || 1;
        var pct = Math.max(0, Math.min(100, Math.round((p / n) * 100)));
        var rem = Math.max(0, n - p);
        var bm = (list || loadBookmarks()).some(function (b) { return b.page === p; });
        hud.textContent = (bm ? '🔖 ' : '') + p + ' / ' + n + '⟦쪽⟧ · ' + pct + '% · ' + rem + '⟦남음⟧';
      }
      hud.addEventListener('click', function () {
        if (focusMode) document.documentElement.classList.add('rcb-focus-peek');
        var pn = document.getElementById('pageNumber');
        if (pn) { pn.focus(); pn.select(); }
      });

      var jumpBack = [];
      var jumpFwd = [];
      var lastPage = 1;
      var navigatingJump = false;
      function jumpPrev() {
        if (!jumpBack.length) return;
        var A = window.PDFViewerApplication;
        var pv = A && A.pdfViewer;
        if (!pv) return;
        var cur = pv.currentPageNumber || 1;
        var prev = jumpBack.pop();
        jumpFwd.push(cur);
        navigatingJump = true;
        pv.currentPageNumber = prev;
        lastPage = prev;
        setTimeout(function () { navigatingJump = false; }, 120);
        showToast('⟦이전 위치로 이동⟧ (p.' + prev + ')');
      }
      function jumpNext() {
        if (!jumpFwd.length) return;
        var A = window.PDFViewerApplication;
        var pv = A && A.pdfViewer;
        if (!pv) return;
        var cur = pv.currentPageNumber || 1;
        var next = jumpFwd.pop();
        jumpBack.push(cur);
        navigatingJump = true;
        pv.currentPageNumber = next;
        lastPage = next;
        setTimeout(function () { navigatingJump = false; }, 120);
        showToast('⟦다음 위치로 이동⟧ (p.' + next + ')');
      }

      document.addEventListener('pointerdown', function (e) {
        if (!bmPanel.classList.contains('open')) return;
        var tgt = e.target;
        if (tgt && tgt.closest && tgt.closest('#rcb-pdf-bmarks-panel,#rcb-pdf-bmarks-btn')) return;
        toggleBookmarkPanel(false);
      }, true);

      if (scaleSelectContainer && !document.getElementById('rcb-pdf-fit-btn')) {
        function makeReaderBtn(id, title, svg, onClick) {
          var b = document.createElement('button');
          b.id = id;
          b.type = 'button';
          b.className = 'toolbarButton rcb-svg-btn';
          b.title = title;
          b.innerHTML = svg;
          b.addEventListener('click', function (e) { e.preventDefault(); onClick(); });
          return b;
        }
        var fitBtn = makeReaderBtn(
          'rcb-pdf-fit-btn',
          '⟦폭/페이지 맞춤 전환 (W)⟧',
          '<svg width="16" height="16" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M2.5 5.5V2.5h3M13.5 5.5V2.5h-3M2.5 10.5v3h3M13.5 10.5v3h-3"/></svg>',
          toggleFit
        );
        var spreadBtn = makeReaderBtn(
          'rcb-pdf-spread-btn',
          '⟦두 페이지 보기 (V)⟧',
          '<svg width="16" height="16" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><rect x="1.8" y="3" width="5.4" height="10" rx="1"/><rect x="8.8" y="3" width="5.4" height="10" rx="1"/></svg>',
          toggleSpread
        );
        var rotBtn = makeReaderBtn(
          'rcb-pdf-rotate-btn',
          '⟦시계 방향 회전 (R)⟧',
          '<svg width="16" height="16" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M13 8a5 5 0 1 1-1.5-3.5"/><path d="M13 2.5v3h-3"/></svg>',
          rotateCw
        );
        var themeBtn = makeReaderBtn(
          'rcb-pdf-theme-btn',
          '⟦읽기 테마 전환 (Shift+T)⟧',
          '<svg width="16" height="16" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M12.8 10.2A5 5 0 0 1 5.8 3.2a5.2 5.2 0 1 0 7 7z"/></svg>',
          cycleTheme
        );
        var bmarkBtn = makeReaderBtn(
          'rcb-pdf-bmark-btn',
          '⟦페이지 책갈피 (B)⟧',
          '<svg width="16" height="16" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M4 2.5h8v11l-4-2.8-4 2.8z"/></svg>',
          function () { toggleBookmark(); }
        );
        var bmarksBtn = makeReaderBtn(
          'rcb-pdf-bmarks-btn',
          '⟦책갈피 목록 (Shift+B)⟧',
          '<svg width="16" height="16" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M3 4h10M3 8h7M3 12h5"/></svg>',
          function () { toggleBookmarkPanel(); }
        );
        var focusBtn = makeReaderBtn(
          'rcb-pdf-focus-btn',
          '⟦집중 읽기 모드 (F)⟧',
          '<svg width="16" height="16" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M2.5 6V2.5H6M10 2.5h3.5V6M13.5 10v3.5H10M6 13.5H2.5V10"/></svg>',
          function () { toggleFocusMode(); }
        );
        var eraserBtn = makeReaderBtn(
          'rcb-pdf-eraser-btn',
          '⟦지우개 (E)⟧',
          '<svg width="16" height="16" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M7 13.5h6.5M3.2 9.8l5.3-5.3a1.4 1.4 0 0 1 2 0l2.5 2.5a1.4 1.4 0 0 1 0 2l-4.5 4.5H5.2L3.2 11.5a1.2 1.2 0 0 1 0-1.7z"/></svg>',
          function () { toggleEraser(); }
        );
        var laserBtn = makeReaderBtn(
          'rcb-pdf-laser-btn',
          '⟦레이저 포인터 (L)⟧',
          '<svg width="16" height="16" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><circle cx="11" cy="5" r="2.2"/><path d="M2.5 13.5l6.5-6.5M11 1.5v1M14.5 5h-1M13.5 2.5l-.7.7"/></svg>',
          function () { toggleLaser(); }
        );
        themeBtn.classList.toggle('toggled', !!currentTheme);
        scaleSelectContainer.insertAdjacentElement('afterend', laserBtn);
        scaleSelectContainer.insertAdjacentElement('afterend', eraserBtn);
        scaleSelectContainer.insertAdjacentElement('afterend', focusBtn);
        scaleSelectContainer.insertAdjacentElement('afterend', bmarksBtn);
        scaleSelectContainer.insertAdjacentElement('afterend', bmarkBtn);
        scaleSelectContainer.insertAdjacentElement('afterend', themeBtn);
        scaleSelectContainer.insertAdjacentElement('afterend', rotBtn);
        scaleSelectContainer.insertAdjacentElement('afterend', spreadBtn);
        scaleSelectContainer.insertAdjacentElement('afterend', fitBtn);
      }

      [dlBtn, secDlBtn].forEach(function (btn) {
        if (!btn) return;
        btn.addEventListener('click', function (e) {
          e.preventDefault();
          e.stopImmediatePropagation();
          savePdf('overwrite');
        }, true);
      });

      function setInputVal(el, val) {
        if (!el) return;
        el.value = String(val);
        el.dispatchEvent(new Event('input', { bubbles: true }));
        el.dispatchEvent(new Event('change', { bubbles: true }));
      }

      var autoSelectMode = false;
      var autoSelectPending = false;
      var hasSelection = false;
      var eraserMode = false;
      var erasingDrag = false;
      var laserMode = false;
      var laserPoints = [];
      var laserCursor = null;
      var laserRaf = 0;

      function toggleEraser(force) {
        var next = typeof force === 'boolean' ? force : !eraserMode;
        if (next === eraserMode) return;
        eraserMode = next;
        erasingDrag = false;
        document.documentElement.classList.toggle('rcb-eraser-mode', eraserMode);
        document.documentElement.classList.remove('rcb-autoselect-mode');
        var eb = document.getElementById('rcb-pdf-eraser-btn');
        if (eb) eb.classList.toggle('toggled', eraserMode);
        var A = window.PDFViewerApplication;
        if (eraserMode) {
          if (laserMode) toggleLaser(false);
          autoSelectMode = false;
          autoSelectPending = false;
          if (A && A.eventBus) A.eventBus.dispatch('switchannotationeditormode', { source: A, mode: 9 });
          hideAllBars();
        } else {
          if (A && A.eventBus) A.eventBus.dispatch('switchannotationeditormode', { source: A, mode: 0 });
        }
        renderPill();
      }

      function eraseAt(x, y) {
        var hit = hitAnnotationAt(x, y);
        if (!hit) return;
        var uiMgr = getUiManager();
        if (!uiMgr) return;
        var eds = uiMgr.getEditors(hit.pageIndex);
        for (var ed of eds) {
          if ((hit.editorId && ed.id === hit.editorId) || (hit.annId && ed.annotationElementId === hit.annId)) {
            uiMgr.setSelected(ed);
            uiMgr.delete();
            return;
          }
        }
      }

      function drawLaser() {
        if (!laserMode) { laserRaf = 0; return; }
        var rect = laserCanvas.getBoundingClientRect();
        if (rect.width > 0 && rect.height > 0) {
          var dpr = window.devicePixelRatio || 1;
          var tw = Math.round(rect.width * dpr);
          var th = Math.round(rect.height * dpr);
          if (laserCanvas.width !== tw || laserCanvas.height !== th) {
            laserCanvas.width = tw;
            laserCanvas.height = th;
          }
          var ctx = laserCanvas.getContext('2d');
          if (ctx) {
            ctx.setTransform(tw / rect.width, 0, 0, th / rect.height, 0, 0);
            ctx.clearRect(0, 0, rect.width, rect.height);
            var now = performance.now();
            laserPoints = laserPoints.filter(function (pt) { return now - pt.t < 650; });
            for (var i = 1; i < laserPoints.length; i++) {
              var p0 = laserPoints[i - 1];
              var p1 = laserPoints[i];
              var age = (now - p1.t) / 650;
              var alpha = Math.max(0, 1 - age);
              ctx.beginPath();
              ctx.moveTo(p0.x - rect.left, p0.y - rect.top);
              ctx.lineTo(p1.x - rect.left, p1.y - rect.top);
              ctx.strokeStyle = 'rgba(239,68,68,' + (alpha * (p1.down ? 0.85 : 0.45)).toFixed(3) + ')';
              ctx.lineWidth = (p1.down ? 5 : 3) * alpha;
              ctx.lineCap = 'round';
              ctx.stroke();
            }
            if (laserCursor) {
              var cx = laserCursor.x - rect.left;
              var cy = laserCursor.y - rect.top;
              ctx.beginPath();
              ctx.arc(cx, cy, 10, 0, Math.PI * 2);
              ctx.fillStyle = 'rgba(239,68,68,0.22)';
              ctx.fill();
              ctx.beginPath();
              ctx.arc(cx, cy, 4.5, 0, Math.PI * 2);
              ctx.fillStyle = '#ef4444';
              ctx.fill();
            }
          }
        }
        laserRaf = requestAnimationFrame(drawLaser);
      }

      function toggleLaser(force) {
        var next = typeof force === 'boolean' ? force : !laserMode;
        if (next === laserMode) return;
        laserMode = next;
        laserPoints = [];
        if (!laserMode) {
          laserCursor = null;
          var ctx = laserCanvas.getContext('2d');
          if (ctx) ctx.clearRect(0, 0, laserCanvas.width, laserCanvas.height);
        }
        document.documentElement.classList.toggle('rcb-laser-mode', laserMode);
        var lb = document.getElementById('rcb-pdf-laser-btn');
        if (lb) lb.classList.toggle('toggled', laserMode);
        if (laserMode) {
          if (eraserMode) toggleEraser(false);
          showToast('⟦레이저 포인터⟧');
          if (!laserRaf) laserRaf = requestAnimationFrame(drawLaser);
        }
      }

      window.addEventListener('pointermove', function (e) {
        if (!laserMode) return;
        laserCursor = { x: e.clientX, y: e.clientY };
        laserPoints.push({ x: e.clientX, y: e.clientY, t: performance.now(), down: (e.buttons & 1) !== 0 });
      });
      window.addEventListener('pointerup', function () { erasingDrag = false; });
      window.addEventListener('blur', function () { laserCursor = null; erasingDrag = false; });
      document.addEventListener('pointerleave', function () { laserCursor = null; });
      var editorSelSelector = '.inkEditor, .highlightEditor, .freeTextEditor, .stampEditor, .signatureEditor';
      var savedAnnSelector =
        '.annotationLayer section[data-annotation-id].inkAnnotation,' +
        '.annotationLayer section[data-annotation-id].highlightAnnotation,' +
        '.annotationLayer section[data-annotation-id].freeTextAnnotation,' +
        '.annotationLayer section[data-annotation-id].stampAnnotation,' +
        '.annotationLayer section[data-annotation-id].squareAnnotation,' +
        '.annotationLayer section[data-annotation-id].circleAnnotation,' +
        '.annotationLayer section[data-annotation-id].polygonAnnotation,' +
        '.annotationLayer section[data-annotation-id].polyLineAnnotation,' +
        '.annotationLayer section[data-annotation-id].lineAnnotation,' +
        '.annotationLayer section[data-annotation-id].underlineAnnotation,' +
        '.annotationLayer section[data-annotation-id].strikeOutAnnotation,' +
        '.annotationLayer section[data-annotation-id].squigglyAnnotation';

      function getUiManager() {
        return window.PDFViewerApplication &&
          window.PDFViewerApplication.pdfViewer &&
          window.PDFViewerApplication.pdfViewer._layerProperties &&
          window.PDFViewerApplication.pdfViewer._layerProperties.annotationEditorUIManager || null;
      }

      function exitAutoSelect() {
        if (!autoSelectMode && !autoSelectPending) return;
        autoSelectMode = false;
        autoSelectPending = false;
        hasSelection = false;
        document.documentElement.classList.remove('rcb-autoselect-mode');
        var A = window.PDFViewerApplication;
        if (A && A.eventBus) {
          A.eventBus.dispatch('switchannotationeditormode', { source: A, mode: 0 });
        }
        renderPill();
      }

      function hitAnnotationAt(x, y) {
        var pages = document.querySelectorAll('.page[data-page-number]');
        var pageEl = null;
        for (var i = 0; i < pages.length; i++) {
          var r = pages[i].getBoundingClientRect();
          if (x >= r.left && x <= r.right && y >= r.top && y <= r.bottom) {
            pageEl = pages[i];
            break;
          }
        }
        if (!pageEl) return null;
        var pageIndex = Number(pageEl.dataset.pageNumber) - 1;
        var edLayer = pageEl.querySelector('.annotationEditorLayer');
        if (edLayer) {
          edLayer.classList.add('getElements');
          var els = document.elementsFromPoint(x, y);
          edLayer.classList.remove('getElements');
          for (var j = 0; j < els.length; j++) {
            var ed = els[j].closest && els[j].closest(editorSelSelector);
            if (ed && ed.id && edLayer.contains(ed)) {
              return { pageIndex: pageIndex, editorId: ed.id, annId: null };
            }
          }
        }
        var anns = pageEl.querySelectorAll(savedAnnSelector);
        var best = null;
        var bestArea = Infinity;
        for (var k = 0; k < anns.length; k++) {
          var rect = anns[k].getBoundingClientRect();
          if (x >= rect.left && x <= rect.right && y >= rect.top && y <= rect.bottom) {
            var area = rect.width * rect.height;
            if (area < bestArea) {
              bestArea = area;
              best = anns[k];
            }
          }
        }
        if (best) {
          return { pageIndex: pageIndex, editorId: null, annId: best.getAttribute('data-annotation-id') };
        }
        return null;
      }

      function renderPill() {
        if (eraserMode) {
          pill.style.display = 'flex';
          pill.textContent = '';

          var erLbl = document.createElement('span');
          erLbl.className = 'rcb-lbl';
          erLbl.textContent = '⟦지우개 · 클릭/드래그로 삭제⟧';
          pill.appendChild(erLbl);

          var erUndo = document.createElement('button');
          erUndo.type = 'button';
          erUndo.className = 'rcb-btn';
          erUndo.textContent = '↶';
          erUndo.title = '⟦실행 취소 (Ctrl+Z)⟧';
          erUndo.addEventListener('click', function () { var u = getUiManager(); if (u && u.undo) u.undo(); });
          pill.appendChild(erUndo);

          var erRedo = document.createElement('button');
          erRedo.type = 'button';
          erRedo.className = 'rcb-btn';
          erRedo.textContent = '↷';
          erRedo.title = '⟦다시 실행 (Ctrl+Y)⟧';
          erRedo.addEventListener('click', function () { var u = getUiManager(); if (u && u.redo) u.redo(); });
          pill.appendChild(erRedo);

          var erDone = document.createElement('button');
          erDone.type = 'button';
          erDone.className = 'rcb-btn';
          erDone.textContent = '✕';
          erDone.title = '⟦도구 끄기 (Esc)⟧';
          erDone.addEventListener('click', function () { toggleEraser(false); });
          pill.appendChild(erDone);
          return;
        }
        if (autoSelectMode) {
          pill.style.display = 'flex';
          pill.textContent = '';

          var selLbl = document.createElement('span');
          selLbl.className = 'rcb-lbl';
          selLbl.textContent = '⟦선택됨⟧';
          pill.appendChild(selLbl);

          var delBtn = document.createElement('button');
          delBtn.type = 'button';
          delBtn.className = 'rcb-btn danger';
          delBtn.textContent = '⟦삭제 (Del)⟧';
          delBtn.addEventListener('click', function () {
            var uiMgr = getUiManager();
            if (uiMgr && typeof uiMgr.delete === 'function') {
              uiMgr.delete();
            }
            exitAutoSelect();
          });
          pill.appendChild(delBtn);

          var doneBtn = document.createElement('button');
          doneBtn.type = 'button';
          doneBtn.className = 'rcb-btn';
          doneBtn.textContent = '✕';
          doneBtn.title = '⟦도구 끄기 (Esc)⟧';
          doneBtn.addEventListener('click', exitAutoSelect);
          pill.appendChild(doneBtn);
          return;
        }
        var act = activeTool();
        if (!act) {
          pill.style.display = 'none';
          pill.textContent = '';
          return;
        }
        pill.style.display = 'flex';
        pill.textContent = '';

        var lbl = document.createElement('span');
        lbl.className = 'rcb-lbl';
        lbl.textContent = act.label;
        pill.appendChild(lbl);

        if (act.key === 'hl' && picker) {
          var swatches = picker.querySelectorAll('button');
          swatches.forEach(function (sw) {
            var b = document.createElement('button');
            b.type = 'button';
            b.className = 'rcb-dot' + (sw.getAttribute('aria-checked') === 'true' || sw.classList.contains('selected') ? ' on' : '');
            b.title = sw.title || sw.getAttribute('aria-label') || '';
            var bg = sw.style.backgroundColor || getComputedStyle(sw).backgroundColor;
            b.style.backgroundColor = bg || '#fff066';
            b.addEventListener('click', function () {
              sw.click();
              requestAnimationFrame(function () { hideBar(act); renderPill(); });
            });
            pill.appendChild(b);
          });
          if (hlShowAll) {
            var visBtn = document.createElement('button');
            visBtn.type = 'button';
            visBtn.className = 'rcb-btn' + (hlShowAll.getAttribute('aria-pressed') === 'true' ? ' on' : '');
            visBtn.textContent = '👁';
            visBtn.title = '⟦형광펜 표시/숨기기⟧';
            visBtn.addEventListener('click', function () {
              hlShowAll.click();
              requestAnimationFrame(renderPill);
            });
            pill.appendChild(visBtn);
          }
        } else if (act.key === 'ink') {
          var curColor = (inkColor && inkColor.value || '').toLowerCase();
          ['#111827', '#1e3a8a', '#ef4444', '#2563eb', '#10b981', '#f97316', '#8b5cf6', '#eab308'].forEach(function (hex) {
            var b = document.createElement('button');
            b.type = 'button';
            b.className = 'rcb-dot' + (curColor === hex ? ' on' : '');
            b.style.backgroundColor = hex;
            b.addEventListener('click', function () { setInputVal(inkColor, hex); renderPill(); });
            pill.appendChild(b);
          });
          var sepInk = document.createElement('span');
          sepInk.className = 'rcb-sep';
          pill.appendChild(sepInk);
          var curW = Number(inkThick && inkThick.value || 1);
          [1, 3, 6, 12].forEach(function (w) {
            var b = document.createElement('button');
            b.type = 'button';
            b.className = 'rcb-btn' + (Math.round(curW) === w ? ' on' : '');
            b.textContent = String(w);
            b.title = '⟦두께⟧ ' + w;
            b.addEventListener('click', function () { setInputVal(inkThick, w); renderPill(); });
            pill.appendChild(b);
          });
          if (inkOpacity) {
            var sepOp = document.createElement('span');
            sepOp.className = 'rcb-sep';
            pill.appendChild(sepOp);
            var curOp = Number(inkOpacity.value || 1);
            var penBtn = document.createElement('button');
            penBtn.type = 'button';
            penBtn.className = 'rcb-btn' + (curOp > 0.7 ? ' on' : '');
            penBtn.textContent = '100%';
            penBtn.title = '⟦볼펜 (100%)⟧';
            penBtn.addEventListener('click', function () { setInputVal(inkOpacity, 1); renderPill(); });
            pill.appendChild(penBtn);
            var mkBtn = document.createElement('button');
            mkBtn.type = 'button';
            mkBtn.className = 'rcb-btn' + (curOp <= 0.7 ? ' on' : '');
            mkBtn.textContent = '40%';
            mkBtn.title = '⟦마커 (40%)⟧';
            mkBtn.addEventListener('click', function () { setInputVal(inkOpacity, 0.4); renderPill(); });
            pill.appendChild(mkBtn);
          }
        } else if (act.key === 'txt') {
          var curTxtC = (txtColor && txtColor.value || '').toLowerCase();
          ['#111827', '#ef4444', '#2563eb', '#10b981', '#8b5cf6'].forEach(function (hex) {
            var b = document.createElement('button');
            b.type = 'button';
            b.className = 'rcb-dot' + (curTxtC === hex ? ' on' : '');
            b.style.backgroundColor = hex;
            b.addEventListener('click', function () { setInputVal(txtColor, hex); renderPill(); });
            pill.appendChild(b);
          });
          if (txtSize) {
            var sepTxt = document.createElement('span');
            sepTxt.className = 'rcb-sep';
            pill.appendChild(sepTxt);
            var curSz = Math.round(Number(txtSize.value || 12));
            [12, 16, 22, 30].forEach(function (sz) {
              var b = document.createElement('button');
              b.type = 'button';
              b.className = 'rcb-btn' + (curSz === sz ? ' on' : '');
              b.textContent = String(sz);
              b.title = '⟦글자 크기⟧ ' + sz;
              b.addEventListener('click', function () { setInputVal(txtSize, sz); renderPill(); });
              pill.appendChild(b);
            });
          }
        }

        var sep = document.createElement('span');
        sep.className = 'rcb-sep';
        pill.appendChild(sep);

        var undoBtn = document.createElement('button');
        undoBtn.type = 'button';
        undoBtn.className = 'rcb-btn';
        undoBtn.textContent = '↶';
        undoBtn.title = '⟦실행 취소 (Ctrl+Z)⟧';
        undoBtn.addEventListener('click', function () { var u = getUiManager(); if (u && u.undo) u.undo(); });
        pill.appendChild(undoBtn);

        var redoBtn = document.createElement('button');
        redoBtn.type = 'button';
        redoBtn.className = 'rcb-btn';
        redoBtn.textContent = '↷';
        redoBtn.title = '⟦다시 실행 (Ctrl+Y)⟧';
        redoBtn.addEventListener('click', function () { var u = getUiManager(); if (u && u.redo) u.redo(); });
        pill.appendChild(redoBtn);

        if (hasSelection) {
          var toolDel = document.createElement('button');
          toolDel.type = 'button';
          toolDel.className = 'rcb-btn danger';
          toolDel.textContent = '⟦삭제⟧';
          toolDel.title = '⟦삭제 (Del)⟧';
          toolDel.addEventListener('click', function () {
            var uiMgr = getUiManager();
            if (uiMgr && typeof uiMgr.delete === 'function') {
              uiMgr.delete();
              hasSelection = !!uiMgr.hasSelection;
              renderPill();
            }
          });
          pill.appendChild(toolDel);
        }

        var gear = document.createElement('button');
        gear.type = 'button';
        gear.className = 'rcb-btn';
        gear.textContent = '⚙';
        gear.title = '⟦상세 설정 열기/닫기⟧';
        gear.addEventListener('click', function () {
          if (!act.bar) return;
          var willShow = act.bar.classList.contains('hidden');
          act.bar.classList.toggle('hidden', !willShow);
          act.btn.setAttribute('aria-expanded', willShow ? 'true' : 'false');
        });
        pill.appendChild(gear);

        var close = document.createElement('button');
        close.type = 'button';
        close.className = 'rcb-btn';
        close.textContent = '✕';
        close.title = '⟦도구 끄기 (Esc)⟧';
        close.addEventListener('click', function () { act.btn.click(); });
        pill.appendChild(close);
      }

      var statesHooked = false;
      var posRestored = false;
      var posKey = 'rcb.pdf.positions';
      function docPosId() { return meta.fileName || urlFileName || location.pathname; }
      function updateProgress(page, total) {
        if (!total || total <= 0) return;
        var pct = Math.max(0, Math.min(100, (page / total) * 100));
        progressBar.style.width = pct.toFixed(2) + '%';
      }
      function savePagePos(page) {
        if (!page || page < 1) return;
        try {
          var map = JSON.parse(localStorage.getItem(posKey) || '{}');
          map[docPosId()] = { page: page, ts: Date.now() };
          var keys = Object.keys(map);
          if (keys.length > 50) {
            keys.sort(function (a, b) { return (map[a].ts || 0) - (map[b].ts || 0); });
            while (keys.length > 50) { delete map[keys.shift()]; }
          }
          localStorage.setItem(posKey, JSON.stringify(map));
        } catch (e) {}
      }
      function hookStorageDirty() {
        var A = window.PDFViewerApplication;
        var st = A && A.pdfDocument && A.pdfDocument.annotationStorage;
        if (!st || st.__rcbHooked) return;
        st.__rcbHooked = true;
        var origSet = st.onSetModified;
        st.onSetModified = function () {
          setDirty(true);
          if (typeof origSet === 'function') return origSet.apply(this, arguments);
        };
        var origReset = st.onResetModified;
        st.onResetModified = function () {
          setDirty(false);
          if (typeof origReset === 'function') return origReset.apply(this, arguments);
        };
      }
      function hookEditorStates() {
        if (statesHooked) return;
        var A = window.PDFViewerApplication;
        if (!A || !A.eventBus) return;
        statesHooked = true;
        var rcbOverwrite = function () { return savePdf('overwrite'); };
        A.downloadOrSave = rcbOverwrite;
        A.save = rcbOverwrite;
        A.download = rcbOverwrite;
        hookStorageDirty();
        A.eventBus.on('annotationeditorstateschanged', function () {
          hookStorageDirty();
          var uiMgr = getUiManager();
          var nextSel = !!(uiMgr && uiMgr.hasSelection);
          if (autoSelectMode && !autoSelectPending && !nextSel) {
            exitAutoSelect();
            return;
          }
          if (nextSel !== hasSelection) {
            hasSelection = nextSel;
            renderPill();
          }
        });
        A.eventBus.on('pagechanging', function (ev) {
          var p = ev && ev.pageNumber || (A.pdfViewer && A.pdfViewer.currentPageNumber) || 1;
          var n = A.pagesCount || (A.pdfViewer && A.pdfViewer.pagesCount) || 1;
          if (!navigatingJump && Math.abs(p - lastPage) >= 3) {
            jumpBack.push(lastPage);
            if (jumpBack.length > 30) jumpBack.shift();
            jumpFwd = [];
          }
          lastPage = p;
          updateProgress(p, n);
          savePagePos(p);
          syncBookmarkUi();
        });
        A.eventBus.on('pagesloaded', function (ev) {
          hookStorageDirty();
          var n = (ev && ev.pagesCount) || A.pagesCount || 1;
          var cur = (A.pdfViewer && A.pdfViewer.currentPageNumber) || 1;
          lastPage = cur;
          updateProgress(cur, n);
          if (!posRestored && n > 1) {
            posRestored = true;
            try {
              var map = JSON.parse(localStorage.getItem(posKey) || '{}');
              var saved = map[docPosId()];
              if (saved && saved.page > 1 && saved.page <= n && A.pdfViewer) {
                A.pdfViewer.currentPageNumber = saved.page;
                lastPage = saved.page;
                updateProgress(saved.page, n);
                showToast('⟦이전 읽던 위치⟧ (p.' + saved.page + ')');
              }
            } catch (e) {}
          }
          syncBookmarkUi();
        });
        A.eventBus.on('spreadmodechanged', function (ev) {
          var sb = document.getElementById('rcb-pdf-spread-btn');
          if (sb && ev) sb.classList.toggle('toggled', ev.mode !== 0);
        });
        A.eventBus.on('scalechanging', function (ev) {
          var fb = document.getElementById('rcb-pdf-fit-btn');
          if (fb && ev) fb.classList.toggle('toggled', ev.presetValue === 'page-fit');
        });
      }
      var hookWait = 0;
      (function waitForBus() {
        hookEditorStates();
        if (!statesHooked && ++hookWait < 60) setTimeout(waitForBus, 100);
      })();

      tools.forEach(function (t) {
        t.btn.addEventListener('click', function () {
          if (autoSelectMode) {
            autoSelectMode = false;
            autoSelectPending = false;
            document.documentElement.classList.remove('rcb-autoselect-mode');
          }
          if (eraserMode) {
            eraserMode = false;
            document.documentElement.classList.remove('rcb-eraser-mode');
            var eb = document.getElementById('rcb-pdf-eraser-btn');
            if (eb) eb.classList.remove('toggled');
          }
          if (laserMode) toggleLaser(false);
        }, true);
        var wasOn = t.btn.classList.contains('toggled');
        new MutationObserver(function () {
          var isOn = t.btn.classList.contains('toggled');
          if (isOn !== wasOn) {
            wasOn = isOn;
            hookEditorStates();
            if (isOn) requestAnimationFrame(function () { hideBar(t); renderPill(); });
            else renderPill();
          }
        }).observe(t.btn, { attributes: true, attributeFilter: ['class'] });
      });

      if (viewerContainer) {
        viewerContainer.addEventListener('pointermove', function (e) {
          if (!eraserMode || !erasingDrag) return;
          e.preventDefault();
          eraseAt(e.clientX, e.clientY);
        }, true);
        viewerContainer.addEventListener('pointerdown', function (e) {
          hideAllBars();
          hookEditorStates();
          if (e.button !== 0 || e.ctrlKey || e.metaKey || e.altKey) return;
          var tgt = e.target;
          if (tgt && tgt.closest && tgt.closest('#rcb-pdf-pill,.editToolbar,.editorParamsToolbar')) return;
          if (laserMode) {
            e.preventDefault();
            e.stopPropagation();
            return;
          }
          if (eraserMode) {
            e.preventDefault();
            e.stopPropagation();
            erasingDrag = true;
            eraseAt(e.clientX, e.clientY);
            return;
          }
          if (autoSelectMode) {
            if (!(tgt && tgt.closest && tgt.closest(editorSelSelector))) {
              exitAutoSelect();
            }
            return;
          }
          if (activeTool()) return;
          var hit = hitAnnotationAt(e.clientX, e.clientY);
          if (!hit) return;
          var A = window.PDFViewerApplication;
          if (!A || !A.eventBus) return;
          e.preventDefault();
          e.stopPropagation();
          autoSelectMode = true;
          autoSelectPending = true;
          document.documentElement.classList.add('rcb-autoselect-mode');
          A.eventBus.dispatch('switchannotationeditormode', { source: A, mode: 9 });
          var tries = 0;
          function selectWhenReady() {
            if (!autoSelectMode) return;
            var uiMgr = getUiManager();
            if (uiMgr) {
              var found = null;
              var eds = uiMgr.getEditors(hit.pageIndex);
              for (var ed of eds) {
                if ((hit.editorId && ed.id === hit.editorId) || (hit.annId && ed.annotationElementId === hit.annId)) {
                  found = ed;
                  break;
                }
              }
              if (found) {
                uiMgr.setSelected(found);
                autoSelectPending = false;
                hasSelection = true;
                hideAllBars();
                renderPill();
                return;
              }
            }
            if (++tries < 20) requestAnimationFrame(selectWhenReady);
            else exitAutoSelect();
          }
          requestAnimationFrame(selectWhenReady);
        }, true);
      }
      if (picker) {
        picker.addEventListener('click', function () {
          requestAnimationFrame(function () { hideBar(tools[0]); renderPill(); });
        });
      }

      window.addEventListener('keydown', function (e) {
        var tgt = e.target;
        var editing = tgt && (tgt.isContentEditable || /^(INPUT|TEXTAREA|SELECT)$/.test(tgt.tagName));
        if ((e.ctrlKey || e.metaKey) && !e.altKey && (e.key === 's' || e.key === 'S')) {
          e.preventDefault();
          e.stopImmediatePropagation();
          savePdf(e.shiftKey ? 'saveas' : 'overwrite');
          return;
        }
        if (editing || e.ctrlKey || e.metaKey || e.altKey) return;
        if (document.querySelector('dialog[open]')) return;
        if ((e.key === 'h' || e.key === 'H') && !e.shiftKey) { e.preventDefault(); autoSelectMode = false; autoSelectPending = false; if (eraserMode) toggleEraser(false); if (laserMode) toggleLaser(false); hlBtn.click(); }
        else if ((e.key === 'd' || e.key === 'D' || e.key === 'p' || e.key === 'P') && !e.shiftKey) { e.preventDefault(); autoSelectMode = false; autoSelectPending = false; if (eraserMode) toggleEraser(false); if (laserMode) toggleLaser(false); inkBtn.click(); }
        else if (e.key === 'T' && e.shiftKey) { e.preventDefault(); cycleTheme(); }
        else if ((e.key === 't' || e.key === 'T') && !e.shiftKey) { e.preventDefault(); autoSelectMode = false; autoSelectPending = false; if (eraserMode) toggleEraser(false); if (laserMode) toggleLaser(false); txtBtn.click(); }
        else if ((e.key === 'e' || e.key === 'E') && !e.shiftKey) { e.preventDefault(); toggleEraser(); }
        else if ((e.key === 'l' || e.key === 'L') && !e.shiftKey) { e.preventDefault(); toggleLaser(); }
        else if ((e.key === 'w' || e.key === 'W') && !e.shiftKey) { e.preventDefault(); toggleFit(); }
        else if ((e.key === 'v' || e.key === 'V') && !e.shiftKey) { e.preventDefault(); toggleSpread(); }
        else if ((e.key === 'r' || e.key === 'R') && e.shiftKey) {
          e.preventDefault();
          var A_rot = window.PDFViewerApplication;
          if (A_rot && A_rot.eventBus) A_rot.eventBus.dispatch('rotateccw');
        }
        else if ((e.key === 'r' || e.key === 'R') && !e.shiftKey) { e.preventDefault(); rotateCw(); }
        else if ((e.key === 'b' || e.key === 'B') && e.shiftKey) { e.preventDefault(); toggleBookmarkPanel(); }
        else if ((e.key === 'b' || e.key === 'B') && !e.shiftKey) { e.preventDefault(); toggleBookmark(); }
        else if ((e.key === 'f' || e.key === 'F') && !e.shiftKey) { e.preventDefault(); toggleFocusMode(); }
        else if (e.key === '[') { e.preventDefault(); jumpPrev(); }
        else if (e.key === ']') { e.preventDefault(); jumpNext(); }
        else if (/^[1-5]$/.test(e.key) && hlBtn.classList.contains('toggled') && picker) {
          var sw = picker.querySelectorAll('button')[Number(e.key) - 1];
          if (sw) { e.preventDefault(); sw.click(); requestAnimationFrame(function () { hideBar(tools[0]); renderPill(); }); }
        } else if (e.key === 'Escape') {
          if (bmPanel.classList.contains('open')) { toggleBookmarkPanel(false); return; }
          if (laserMode) { toggleLaser(false); return; }
          if (eraserMode) { toggleEraser(false); return; }
          if (focusMode) { toggleFocusMode(false); return; }
          if (autoSelectMode) { exitAutoSelect(); return; }
          var openBar = tools.some(function (t) { return t.bar && !t.bar.classList.contains('hidden'); });
          if (openBar) { hideAllBars(); return; }
          var act = activeTool();
          if (act) { act.btn.click(); }
        }
      }, true);

      renderPill();
    } catch (e) {}
  }

  if (document.readyState === 'loading') {
    document.addEventListener('DOMContentLoaded', initAnnotatorUx, { once: true });
  } else {
    initAnnotatorUx();
  }
})();"#;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_urls() {
        assert_eq!(file_name("https://x.test/a/My%20Report.PDF?x=1"), "My Report.PDF");
        assert_eq!(file_name("https://x.test/download"), "download.pdf");
        assert_eq!(file_name("https://x.test/"), "document.pdf");
        assert_eq!(file_name("file:///C:/docs/%ED%95%9C%EA%B8%80.pdf"), "한글.pdf");
        assert!(is_pdf_url("https://e.test/A.PDF?dl=1#p=2") && !is_pdf_url("https://e.test/pdf.html"));
        let s = PdfSources::default();
        let u = s.editor_url("file:///C:/a%20b.pdf");
        assert!(u.starts_with(&format!("{ORIGIN}/reader/index.html?file=%2Fpdf%2F")));
        let token = u.split("%2Fpdf%2F").nth(1).and_then(|t| t.split("%2F").next()).unwrap();
        assert_eq!(s.get(token).as_deref(), Some("file:///C:/a%20b.pdf"));
        assert_eq!(s.get("nope"), None);
        // Same source reuses its token; the table stays bounded.
        assert_eq!(s.editor_url("file:///C:/a%20b.pdf"), u);
        for i in 0..MAX_SOURCES + 5 {
            s.editor_url(&format!("file:///C:/{i}.pdf"));
        }
        assert!(s.0.lock().unwrap().len() <= MAX_SOURCES && s.get(token).is_none());

        let mut buf = Vec::new();
        append_bounded(&mut buf, b"1234", 6).unwrap();
        append_bounded(&mut buf, b"56", 6).unwrap();
        assert!(append_bounded(&mut buf, b"7", 6).is_err());
        assert_eq!(buf, b"123456");
    }

    #[test]
    fn assets_are_embedded_and_inflate() {
        let (_, r_html_z) = FILES
            .iter()
            .find(|(n, _)| *n == "reader/index.html")
            .expect("reader/index.html embedded");
        let r_html = miniz_oxide::inflate::decompress_to_vec(r_html_z).unwrap();
        assert!(String::from_utf8_lossy(&r_html).contains("/reader/assets/index.js"));
        assert!(FILES.iter().any(|(n, _)| *n == "reader/assets/index.js"));
        assert!(FILES.iter().any(|(n, _)| *n == "reader/assets/index.css"));
        let (_, z) = FILES
            .iter()
            .find(|(n, _)| *n == "web/viewer.html")
            .expect("viewer.html embedded");
        let html = miniz_oxide::inflate::decompress_to_vec(z).unwrap();
        assert!(String::from_utf8_lossy(&html).contains("viewer.mjs"));
        assert!(FILES.iter().any(|(n, _)| *n == "build/pdf.worker.mjs"));
        assert!(FILES.iter().any(|(n, _)| *n == "web/locale/ko/viewer.ftl"));
        assert!(!FILES.iter().any(|(n, _)| n.contains("quickjs-eval")));
        let (_, pdf_mjs_z) = FILES
            .iter()
            .find(|(n, _)| *n == "build/pdf.mjs")
            .expect("build/pdf.mjs embedded");
        let pdf_mjs = miniz_oxide::inflate::decompress_to_vec(pdf_mjs_z).unwrap();
        assert!(
            String::from_utf8_lossy(&pdf_mjs).contains("refH * aspect * 2.2"),
            "patched line-merging getSelectionBoxes must be embedded"
        );
        assert!(INIT_SCRIPT.contains("enableHighlightFloatingButton"));
        assert!(INIT_SCRIPT.contains("rcb-pdf-pill"));
        assert!(INIT_SCRIPT.contains("rcb-pdf-saveas-btn"));
        assert!(INIT_SCRIPT.contains("hitAnnotationAt"));
        assert!(INIT_SCRIPT.contains("rcb-pdf-theme-btn"));
        assert!(INIT_SCRIPT.contains("rcb-pdf-spread-btn"));
        assert!(INIT_SCRIPT.contains("rcb-pdf-progress"));
        assert!(INIT_SCRIPT.contains("/rcb.css"));
        assert!(INIT_SCRIPT.contains("A.downloadOrSave"));
        assert!(INIT_SCRIPT.contains("stopImmediatePropagation"));
        assert!(INIT_SCRIPT.contains("autoSelectPending"));
        assert!(INIT_SCRIPT.contains("A.save ="));
        assert!(INIT_SCRIPT.contains("scalechanging"));
        assert!(INIT_SCRIPT.contains("rotateccw"));
        assert!(INIT_SCRIPT.contains("onSetModified"));
        assert!(INIT_SCRIPT.contains("rcb-pdf-bmark-btn"));
        assert!(INIT_SCRIPT.contains("rcb-pdf-bmarks-panel"));
        assert!(INIT_SCRIPT.contains("rcb-pdf-focus-btn"));
        assert!(INIT_SCRIPT.contains("rcb-pdf-hud"));
        assert!(INIT_SCRIPT.contains("rcb.pdf.bookmarks"));
        assert!(INIT_SCRIPT.contains("rcb-pdf-eraser-btn"));
        assert!(INIT_SCRIPT.contains("rcb-pdf-laser-btn"));
        assert!(INIT_SCRIPT.contains("rcb-pdf-laser"));
        assert!(INIT_SCRIPT.contains("editorInkOpacity"));
        assert!(INIT_SCRIPT.contains("editorFreeTextFontSize"));
        assert!(INIT_SCRIPT.contains("aria-pressed"));
        assert!(!INIT_SCRIPT.contains("createElement('style')"));
        assert!(CUSTOM_CSS.contains("rcb-svg-btn::before"));
        assert!(CUSTOM_CSS.contains("#rcb-pdf-laser{position:fixed;inset:0;width:100%;height:100%;"));
        assert!(CUSTOM_CSS.contains("rcb-pdf-progress"));
        assert!(CUSTOM_CSS.contains("data-rcb-pdf-theme=\"sepia\""));
        assert!(CUSTOM_CSS.contains("data-rcb-pdf-theme=\"sage\""));
        assert!(CUSTOM_CSS.contains("rcb-focus-mode"));
        assert!(CUSTOM_CSS.contains("rcb-pdf-bmarks-panel"));
        let resp = reply(200, "text/plain", "no-store", b"ok".to_vec());
        assert_eq!(resp.headers().get("X-Frame-Options").unwrap(), "DENY");
        assert_eq!(
            resp.headers().get("Content-Security-Policy").unwrap(),
            "frame-ancestors 'none'"
        );
    }

    fn minimal_test_pdf(text: &str) -> Vec<u8> {
        let stream = format!("BT /F1 12 Tf 10 100 Td ({text}) Tj ET");
        let objs = [
            "1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n".to_string(),
            "2 0 obj\n<< /Type /Pages /Kids [3 0 R] /Count 1 >>\nendobj\n".to_string(),
            "3 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 300 144] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> >>\nendobj\n".to_string(),
            format!(
                "4 0 obj\n<< /Length {} >>\nstream\n{stream}\nendstream\nendobj\n",
                stream.len()
            ),
            "5 0 obj\n<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>\nendobj\n".to_string(),
        ];
        let mut pdf = Vec::from(&b"%PDF-1.4\n"[..]);
        let mut offsets = Vec::with_capacity(objs.len());
        for o in &objs {
            offsets.push(pdf.len());
            pdf.extend_from_slice(o.as_bytes());
        }
        let xref_pos = pdf.len();
        pdf.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", objs.len() + 1).as_bytes());
        for off in offsets {
            pdf.extend_from_slice(format!("{off:010} 00000 n \n").as_bytes());
        }
        pdf.extend_from_slice(
            format!(
                "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref_pos}\n%%EOF\n",
                objs.len() + 1
            )
            .as_bytes(),
        );
        pdf
    }

    #[test]
    fn extracts_text_from_minimal_pdf_and_handles_invalid_bytes() {
        let pdf = minimal_test_pdf("Hello PDF World");
        let extracted = extract_pdf_text(&pdf, 1000).expect("valid PDF extracts text");
        assert!(extracted.contains("Hello PDF World"), "got: {extracted:?}");
        assert!(extract_pdf_text(b"not a pdf", 1000).is_err());
        assert_eq!(extract_pdf_text(b"", 1000).unwrap(), "");
    }

    #[test]
    fn local_path_set_and_write_pdf_file() {
        assert!(local_path("https://example.com/a.pdf").is_none());
        let dir = std::env::temp_dir().join(format!("rcb_pdfjs_test_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let target = dir.join("note.pdf");
        let target_url = url::Url::from_file_path(&target).unwrap().to_string();
        assert_eq!(local_path(&target_url).as_deref(), Some(target.as_path()));

        let sources = PdfSources::default();
        let viewer_url = sources.editor_url("https://example.com/a.pdf");
        let token = viewer_url
            .split("%2Fpdf%2F")
            .nth(1)
            .and_then(|t| t.split("%2F").next())
            .unwrap();
        sources.set(token, target_url.clone());
        assert_eq!(sources.get(token).as_deref(), Some(target_url.as_str()));

        write_pdf_file(&target, b"%PDF-1.4\nfirst").unwrap();
        assert_eq!(std::fs::read(&target).unwrap(), b"%PDF-1.4\nfirst");
        write_pdf_file(&target, b"%PDF-1.4\nsecond").unwrap();
        assert_eq!(std::fs::read(&target).unwrap(), b"%PDF-1.4\nsecond");

        let ann_file = dir.join("nested").join("ann.json");
        write_annotation_file(&ann_file, br#"{"lastPage":3}"#).unwrap();
        assert_eq!(std::fs::read(&ann_file).unwrap(), br#"{"lastPage":3}"#);
        assert_ne!(annotation_path("file:///a.pdf"), annotation_path("file:///b.pdf"));
        assert_eq!(annotation_path("file:///a.pdf"), annotation_path("file:///a.pdf"));

        assert!(has_pdf_header(b"%PDF-1.7\n"));
        let mut with_prefix = vec![b' '; 128];
        with_prefix.extend_from_slice(b"%PDF-1.5\n");
        assert!(has_pdf_header(&with_prefix));
        assert!(!has_pdf_header(b"not a pdf"));
        let mut too_far = vec![b' '; 1024];
        too_far.extend_from_slice(b"%PDF-1.5\n");
        assert!(!has_pdf_header(&too_far));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
