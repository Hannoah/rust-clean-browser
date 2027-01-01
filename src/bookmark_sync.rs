use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;

pub(crate) const SIGN_IN_AGAIN: &str = "Sign in again to sync bookmarks";
const LIMIT: usize = 1_000_000;

#[derive(Clone, Default, Serialize, Deserialize)]
pub(crate) struct Session {
    pub account: String,
    pub token: String,
    #[serde(default)]
    pub origin: String,
    #[serde(default)]
    pub base: Option<Value>,
}

impl std::fmt::Debug for Session {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Bookmark sync session")
    }
}

fn state_path() -> Option<std::path::PathBuf> {
    Some(crate::bookmarks::app_data_dir()?.join("bookmark-sync.json"))
}

pub(crate) fn load() -> Option<Session> {
    let session: Session = serde_json::from_slice(&crate::net::seal::open(std::fs::read(state_path()?).ok()?)?).ok()?;
    (session.origin == endpoint()?.as_str()).then_some(session)
}

pub(crate) fn save(session: &Session) -> Result<(), String> {
    let path = state_path().ok_or("Bookmark sync storage unavailable")?;
    let bytes = serde_json::to_vec(session).map_err(|e| e.to_string())?;
    let bytes = crate::net::seal::seal(bytes)?;
    crate::net::atomic_write_private(&path, &bytes).map_err(|e| e.to_string())
}

fn endpoint() -> Option<url::Url> {
    let raw = std::env::var("RCB_BOOKMARK_SYNC_URL")
        .ok()
        .or_else(|| option_env!("RCB_BOOKMARK_SYNC_URL").map(str::to_owned))?;
    let url = url::Url::parse(&raw).ok()?;
    (url.scheme() == "https"
        && url.host_str().is_some()
        && url.username().is_empty()
        && url.password().is_none()
        && url.path() == "/"
        && url.query().is_none()
        && url.fragment().is_none())
    .then_some(url)
}

pub(crate) fn configured() -> bool {
    endpoint().is_some()
}

fn service(path: &str) -> Result<url::Url, String> {
    endpoint()
        .and_then(|url| url.join(path).ok())
        .ok_or_else(|| "Bookmark sync is not configured".into())
}

fn client() -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|_| "Could not initialize bookmark sync".into())
}

async fn response<T: serde::de::DeserializeOwned>(mut res: reqwest::Response) -> Result<T, String> {
    let status = res.status();
    if !status.is_success() {
        return Err(match status.as_u16() {
            401 => SIGN_IN_AGAIN,
            409 => "Bookmarks changed on another device. Sync again.",
            400 | 413 => "Bookmark sync rejected the data",
            _ => "Bookmark sync service is unavailable",
        }
        .into());
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = res.chunk().await.map_err(|_| "Bookmark sync connection failed")? {
        if bytes.len() + chunk.len() > LIMIT + 1024 {
            return Err("Bookmark sync response is too large".into());
        }
        bytes.extend_from_slice(&chunk);
    }
    serde_json::from_slice(&bytes).map_err(|_| "Invalid bookmark sync response".into())
}

fn secret() -> Result<String, String> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|_| "Could not start Google sign-in")?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

async fn google_code(listener: TcpListener, expected: String) -> Result<String, String> {
    loop {
        let (mut stream, _) = listener.accept().await.map_err(|e| e.to_string())?;
        let mut line = String::new();
        let read = async { BufReader::new(&mut stream).take(8192).read_line(&mut line).await };
        if !matches!(tokio::time::timeout(Duration::from_secs(2), read).await, Ok(Ok(_))) {
            continue;
        }
        let mut parts = line.split_whitespace();
        let Some(url) = (parts.next() == Some("GET"))
            .then(|| parts.next())
            .flatten()
            .filter(|path| path.starts_with("/callback?"))
            .and_then(|path| url::Url::parse(&format!("http://127.0.0.1{path}")).ok())
        else {
            let _ = stream
                .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                .await;
            continue;
        };
        let params: std::collections::HashMap<_, _> = url.query_pairs().collect();
        if params.get("state").map(|s| s.as_ref()) != Some(expected.as_str()) {
            let _ = stream
                .write_all(b"HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                .await;
            continue;
        }
        let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nCache-Control: no-store\r\nConnection: close\r\n\r\nReturn to Rust Clean Browser to finish sign-in.").await;
        return params
            .get("code")
            .map(|code| code.to_string())
            .ok_or_else(|| "Google sign-in was canceled".into());
    }
}

pub(crate) async fn login() -> Result<Session, String> {
    #[derive(Deserialize)]
    struct Config {
        client_id: String,
    }
    let http = client()?;
    let res = http
        .get(service("/v1/config")?)
        .send()
        .await
        .map_err(|_| "Bookmark sync connection failed")?;
    let config: Config = response(res).await?;
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.map_err(|e| e.to_string())?;
    let redirect = format!(
        "http://127.0.0.1:{}/callback",
        listener.local_addr().map_err(|e| e.to_string())?.port()
    );
    let state = secret()?;
    let verifier = secret()?;
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
    let mut url = url::Url::parse("https://accounts.google.com/o/oauth2/v2/auth").unwrap();
    url.query_pairs_mut().extend_pairs([
        ("client_id", config.client_id.as_str()),
        ("redirect_uri", &redirect),
        ("response_type", "code"),
        ("scope", "openid"),
        ("state", &state),
        ("code_challenge", &challenge),
        ("code_challenge_method", "S256"),
        ("prompt", "select_account"),
    ]);
    if !crate::app::open_system_url(&url) {
        return Err("Could not open the system browser".into());
    }
    let code = tokio::time::timeout(Duration::from_secs(180), google_code(listener, state))
        .await
        .map_err(|_| "Google sign-in timed out")??;
    let res = http
        .post(service("/v1/login")?)
        .header("Content-Type", "application/json")
        .body(json!({"code": code, "verifier": verifier, "redirect_uri": redirect}).to_string())
        .send()
        .await
        .map_err(|_| "Bookmark sync connection failed")?;
    let mut session: Session = response(res).await?;
    session.origin = endpoint().ok_or("Bookmark sync is not configured")?.to_string();
    Ok(session)
}

pub(crate) fn lock() -> Option<std::fs::File> {
    let path = state_path()?.with_extension("lock");
    std::fs::create_dir_all(path.parent()?).ok()?;
    let file = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)
        .ok()?;
    file.try_lock().ok()?;
    Some(file)
}

pub(crate) async fn revoke(token: String) {
    if let (Ok(http), Ok(url)) = (client(), service("/v1/session")) {
        let _ = http.delete(url).bearer_auth(token).send().await;
    }
}

#[derive(Deserialize, Serialize)]
struct Snapshot {
    revision: u64,
    document: Option<Value>,
}

#[derive(Debug)]
pub(crate) enum Outcome {
    Synced(Value),
    Conflict,
}

pub(crate) async fn sync(session: Session, local: &Value, merge: bool) -> Result<Outcome, String> {
    let http = client()?;
    let url = service("/v1/bookmarks")?;
    let res = http
        .get(url.clone())
        .bearer_auth(&session.token)
        .send()
        .await
        .map_err(|_| "Bookmark sync connection failed")?;
    let remote: Snapshot = response(res).await?;
    let document = match remote.document.as_ref() {
        None if remote.revision == 0 => local.clone(),
        None => return Err("Invalid bookmark sync response".into()),
        Some(remote) => {
            crate::bookmarks::BookmarkStore::from_sync(remote)?;
            match choose(session.base.as_ref(), local, remote, merge) {
                Some(doc) => doc,
                None => return Ok(Outcome::Conflict),
            }
        }
    };
    crate::bookmarks::BookmarkStore::from_sync(&document)?;
    if remote.document.as_ref() != Some(&document) {
        let snapshot = Snapshot {
            revision: remote.revision,
            document: Some(document.clone()),
        };
        let bytes = serde_json::to_vec(&snapshot).map_err(|e| e.to_string())?;
        if bytes.len() > LIMIT {
            return Err("Bookmark collection is too large to sync".into());
        }
        let res = http
            .put(url)
            .bearer_auth(&session.token)
            .header("Content-Type", "application/json")
            .body(bytes)
            .send()
            .await
            .map_err(|_| "Bookmark sync connection failed")?;
        let _: Snapshot = response(res).await?;
    }
    Ok(Outcome::Synced(document))
}

fn choose(base: Option<&Value>, local: &Value, remote: &Value, merge: bool) -> Option<Value> {
    if local == remote || base == Some(remote) {
        return Some(local.clone());
    }
    if base == Some(local) {
        return Some(remote.clone());
    }
    let mut result = remote.clone();
    for key in ["bar", "other", "custom"] {
        let (left, right) = (local.get(key)?, remote.get(key)?);
        result[key] = if left == right || base.and_then(|b| b.get(key)) == Some(right) {
            left.clone()
        } else if base.and_then(|b| b.get(key)) == Some(left) {
            right.clone()
        } else if merge || base.is_none() {
            Value::Array(union(left.as_array()?, right.as_array()?))
        } else {
            return None;
        };
    }
    Some(result)
}

fn union(local: &[Value], remote: &[Value]) -> Vec<Value> {
    let mut result = remote.to_vec();
    for item in local {
        let folder = item.get("kind").and_then(Value::as_str) == Some("folder");
        let found = result.iter_mut().find(|node| {
            node.get("kind") == item.get("kind")
                && if folder {
                    node.get("title") == item.get("title")
                } else {
                    node.get("url") == item.get("url")
                }
        });
        if let Some(node) = found {
            if let (Some(left), Some(right)) = (item["children"].as_array(), node["children"].as_array()) {
                node["children"] = Value::Array(union(left, right));
            }
        } else {
            result.push(item.clone());
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[tokio::test]
    async fn loopback_requires_matching_state() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let addr = listener.local_addr().unwrap();
        let receiver = tokio::spawn(google_code(listener, "expected".into()));
        for (state, status) in [("wrong", "400"), ("expected", "200")] {
            let mut stream = tokio::net::TcpStream::connect(addr).await.unwrap();
            stream
                .write_all(format!("GET /callback?state={state}&code=example HTTP/1.1\r\n\r\n").as_bytes())
                .await
                .unwrap();
            let mut response = String::new();
            stream.read_to_string(&mut response).await.unwrap();
            assert!(response.starts_with(&format!("HTTP/1.1 {status}")));
        }
        assert_eq!(receiver.await.unwrap().unwrap(), "example");
    }

    #[test]
    fn initial_merge_preserves_nested_bookmarks() {
        let folder = |url| json!({"bar":[{"kind":"folder","title":"Work","children":[{"kind":"url","url":url,"title":"Link"}]}],"other":[],"custom":[]});
        let a = folder("https://a.example");
        let b = folder("https://b.example");
        let merged = choose(None, &a, &b, false).unwrap();
        assert_eq!(merged["bar"][0]["children"].as_array().unwrap().len(), 2);
    }

    #[test]
    fn sync_decisions_preserve_deletions_and_conflicts() {
        let old = json!({"bar":[],"other":[],"custom":[{"url":"https://example.com","title":"One"}]});
        let empty = json!({"bar":[],"other":[],"custom":[]});
        let edited = json!({"bar":[],"other":[],"custom":[{"url":"https://example.com","title":"Two"}]});
        assert_eq!(choose(Some(&old), &old, &empty, false), Some(empty.clone()));
        assert_eq!(choose(Some(&old), &empty, &old, false), Some(empty.clone()));
        assert_eq!(choose(Some(&old), &empty, &edited, false), None);
        assert_eq!(choose(None, &empty, &edited, false), Some(edited));
    }
}
