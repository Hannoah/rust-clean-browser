//! Automatic update check against GitHub Releases (`api.github.com`):
//! once a day the app asks for the latest release, compares it with the
//! built-in `CARGO_PKG_VERSION`, and offers a one-click installer download.
//! Only official `github.com` / `*.githubusercontent.com` asset URLs are ever
//! fetched. macOS stages the verified bundle beside the running app.

use serde_json::Value;
use std::path::PathBuf;
use std::time::Duration;

pub const RELEASES_API: &str = "https://api.github.com/repos/Hannoah/rust-clean-browser/releases/latest";
/// Minimum gap between two automatic checks (manual checks always run).
pub const CHECK_INTERVAL_SECS: u64 = 24 * 3600;
const HTTP_TIMEOUT: Duration = Duration::from_secs(20);
const MAX_SETUP_BYTES: u64 = 300 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateInfo {
    /// Release tag as published (e.g. `"v0.5.5"`), shown in the toolbar pill.
    pub version: String,
    pub setup_url: String,
    pub setup_name: String,
    /// Lowercase hex SHA-256 GitHub computed for the asset (`digest` field).
    pub sha256: String,
}

/// `true` when enough time passed since `last_check_secs` (Unix seconds).
pub fn should_check(last_check_secs: u64, now_secs: u64) -> bool {
    now_secs.saturating_sub(last_check_secs) >= CHECK_INTERVAL_SECS
}

/// Parses `"v1.2.3"` / `"1.2"` / `"1"` into a comparable triple.
/// Missing trailing parts default to 0; present-but-invalid parts reject the tag.
pub fn parse_version(tag: &str) -> Option<(u64, u64, u64)> {
    let t = tag.strip_prefix(['v', 'V']).unwrap_or(tag);
    let mut parts = t.split('.');
    let major: u64 = parts.next()?.parse().ok()?;
    let minor: u64 = match parts.next() {
        None => 0,
        Some(p) => p.parse().ok()?,
    };
    let patch: u64 = match parts.next() {
        None => 0,
        Some(p) => p.parse().ok()?,
    };
    if parts.next().is_some() {
        return None;
    }
    Some((major, minor, patch))
}

/// `true` when `latest_tag` is strictly newer than `current`.
pub fn is_newer(current: &str, latest_tag: &str) -> bool {
    match (parse_version(current), parse_version(latest_tag)) {
        (Some(cur), Some(lat)) => lat > cur,
        _ => false,
    }
}

/// Installer asset for this platform: Windows Setup exe, or the macOS dmg.
#[cfg(not(target_os = "macos"))]
const ASSET: (&str, &str) = ("RustCleanBrowser-Setup-", "-x64.exe");
#[cfg(target_os = "macos")]
const ASSET: (&str, &str) = ("RustCleanBrowser-", "-macos-arm64.dmg");

/// Picks this platform's installer asset (name, url, sha256 hex) out of a `releases/latest` JSON document.
/// Assets without a `sha256:` digest are ignored so every download can be verified.
pub fn find_setup_asset(doc: &Value) -> Option<(String, String, String)> {
    find_asset(doc, ASSET)
}

fn find_asset(doc: &Value, (prefix, suffix): (&str, &str)) -> Option<(String, String, String)> {
    let assets = doc.get("assets")?.as_array()?;
    assets.iter().find_map(|a| {
        let name = a.get("name")?.as_str()?;
        let url = a.get("browser_download_url")?.as_str()?;
        let sha = a.get("digest")?.as_str()?.strip_prefix("sha256:")?;
        if name.starts_with(prefix)
            && name.ends_with(suffix)
            && sha.len() == 64
            && sha.bytes().all(|b| b.is_ascii_hexdigit())
        {
            Some((name.to_string(), url.to_string(), sha.to_ascii_lowercase()))
        } else {
            None
        }
    })
}

/// Only official GitHub release asset hosts are trusted for downloads.
pub fn is_official_asset_url(url: &str) -> bool {
    let Ok(parsed) = url::Url::parse(url) else {
        return false;
    };
    if parsed.scheme() != "https" {
        return false;
    }
    match parsed.host_str() {
        Some("github.com") => true,
        Some(h) => h.ends_with(".githubusercontent.com"),
        None => false,
    }
}

/// Fetches the latest release and returns it when it carries a newer Setup asset.
pub async fn fetch_latest(current_version: &str) -> Result<Option<UpdateInfo>, String> {
    let client = reqwest::Client::builder()
        .user_agent("rust-clean-browser-updater")
        .connect_timeout(Duration::from_secs(10))
        .timeout(HTTP_TIMEOUT)
        .build()
        .map_err(|e| tr!("업데이트 확인 실패: {e}", e = e))?;
    let body = client
        .get(RELEASES_API)
        .header("Accept", "application/vnd.github+json")
        .send()
        .await
        .map_err(|e| tr!("업데이트 확인 실패: {e}", e = e))?
        .error_for_status()
        .map_err(|e| tr!("업데이트 확인 실패: {e}", e = e))?
        .bytes()
        .await
        .map_err(|e| tr!("업데이트 확인 실패: {e}", e = e))?;
    let doc: Value = serde_json::from_slice(&body).map_err(|e| tr!("업데이트 확인 실패: {e}", e = e))?;
    let tag = doc.get("tag_name").and_then(|v| v.as_str()).unwrap_or("");
    if !is_newer(current_version, tag) {
        return Ok(None);
    }
    let Some((setup_name, setup_url, sha256)) = find_setup_asset(&doc) else {
        return Ok(None);
    };
    if !is_official_asset_url(&setup_url) {
        return Err(tr!("업데이트 주소가 공식 릴리스가 아닙니다.").to_string());
    }
    Ok(Some(UpdateInfo {
        version: tag.to_string(),
        setup_url,
        setup_name,
        sha256,
    }))
}

#[cfg(not(target_os = "macos"))]
fn downloads_dir() -> PathBuf {
    std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
        .map(|p| PathBuf::from(p).join("Downloads"))
        .filter(|p| p.is_dir())
        .unwrap_or_else(std::env::temp_dir)
}

/// Downloads the Setup exe, capped at [`MAX_SETUP_BYTES`].
pub async fn download_setup(info: &UpdateInfo) -> Result<PathBuf, String> {
    let client = reqwest::Client::builder()
        .user_agent("rust-clean-browser-updater")
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(300))
        .build()
        .map_err(|e| tr!("업데이트 다운로드 실패: {e}", e = e))?;
    let resp = client
        .get(&info.setup_url)
        .send()
        .await
        .map_err(|e| tr!("업데이트 다운로드 실패: {e}", e = e))?
        .error_for_status()
        .map_err(|e| tr!("업데이트 다운로드 실패: {e}", e = e))?;
    if resp.content_length().is_some_and(|n| n > MAX_SETUP_BYTES) {
        return Err(tr!("업데이트 파일이 너무 큽니다.").to_string());
    }
    let bytes = resp
        .bytes()
        .await
        .map_err(|e| tr!("업데이트 다운로드 실패: {e}", e = e))?;
    if bytes.len() as u64 > MAX_SETUP_BYTES {
        return Err(tr!("업데이트 파일이 너무 큽니다.").to_string());
    }
    if sha256_hex(&bytes) != info.sha256 {
        return Err(tr!("업데이트 파일이 손상되었거나 변조되었습니다.").to_string());
    }
    let info = info.clone();
    tokio::task::spawn_blocking(move || {
        #[cfg(target_os = "macos")]
        return stage_mac_update(&bytes, &info.version);
        #[cfg(not(target_os = "macos"))]
        {
            let dest = downloads_dir().join(&info.setup_name);
            std::fs::write(&dest, &bytes).map(|_| dest)
        }
    })
    .await
    .map_err(|e| tr!("업데이트 저장 실패: {e}", e = e))?
    .map_err(|e| tr!("업데이트 저장 실패: {e}", e = e))
}

fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

/// Seconds since the Unix epoch (UTC); used to throttle automatic checks.
pub fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[cfg(target_os = "macos")]
fn mac_bundle() -> std::io::Result<PathBuf> {
    let exe = std::env::current_exe()?;
    let app = exe
        .ancestors()
        .nth(3)
        .filter(|p| exe == p.join("Contents/MacOS/rust-browser") && p.extension().is_some_and(|e| e == "app"))
        .ok_or_else(|| std::io::Error::other("Run Rust Clean Browser from an installed .app"))?;
    Ok(app.to_owned())
}

#[cfg(target_os = "macos")]
fn stage_mac_update(bytes: &[u8], version: &str) -> std::io::Result<PathBuf> {
    use std::io::Write;
    use std::os::unix::ffi::OsStringExt;
    use std::process::{Command, Stdio};

    let mut child = Command::new("/bin/bash")
        .args(["-c", include_str!("../scripts/macos-stage.sh"), "stage"])
        .arg(mac_bundle()?)
        .arg(version)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()?;
    let written = child.stdin.take().unwrap().write_all(bytes);
    let output = child.wait_with_output()?;
    if !output.status.success() || output.stdout.is_empty() {
        return Err(std::io::Error::other(
            "Cannot stage update. Check app permissions and disk space.",
        ));
    }
    written?;
    Ok(std::ffi::OsString::from_vec(output.stdout).into())
}

/// On macOS the helper waits for normal session shutdown before replacing the app.
pub fn launch_installer(path: &std::path::Path) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    let mut cmd = {
        let app = mac_bundle().map_err(|e| e.to_string())?;
        if path.parent() != app.parent() || !path.join("new.app").is_dir() {
            return Err("Invalid update directory".into());
        }
        let mut c = std::process::Command::new("/bin/bash");
        c.args(["-c", include_str!("../scripts/macos-replace.sh"), "replace"])
            .arg(std::process::id().to_string())
            .arg(app)
            .arg(path);
        c
    };
    #[cfg(not(target_os = "macos"))]
    let mut cmd = std::process::Command::new(path);
    cmd.spawn()
        .map(|_| ())
        .map_err(|e| tr!("설치 프로그램 실행 실패: {e}", e = e))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_tags_compare_numerically() {
        assert_eq!(parse_version("v0.5.4"), Some((0, 5, 4)));
        assert_eq!(parse_version("1.2"), Some((1, 2, 0)));
        assert_eq!(parse_version("3"), Some((3, 0, 0)));
        assert_eq!(parse_version("V2.0.1"), Some((2, 0, 1)));
        assert!(parse_version("v").is_none());
        assert!(parse_version("nightly").is_none());
        assert!(parse_version("1.2.3.4").is_none());
        assert!(parse_version("1.x").is_none());

        assert!(is_newer("0.5.4", "v0.5.5"));
        assert!(is_newer("0.5.4", "v0.6.0"));
        assert!(is_newer("0.5.4", "v1.0.0"));
        assert!(!is_newer("0.5.5", "v0.5.5"));
        assert!(!is_newer("0.5.10", "v0.5.9"));
        assert!(!is_newer("0.5.4", "latest"));
        assert!(!is_newer("0.5.4", "v0.5.4-rc1"));
    }

    #[test]
    fn picks_only_the_windows_setup_asset() {
        let doc: Value = serde_json::json!({
            "tag_name": "v0.5.5",
            "assets": [
                {"name": "notes.txt", "browser_download_url": "https://example.com/n"},
                {"name": "RustCleanBrowser-0.5.5-windows-x64-portable.zip", "browser_download_url": "https://example.com/p"},
                {"name": "RustCleanBrowser-Setup-0.5.5-x64.exe", "digest": "sha256:89F003ABF1427840B80A7EEA3FD5647BF03711E76DD284BDECD118D111AE2085", "browser_download_url": "https://github.com/Hannoah/rust-clean-browser/releases/download/v0.5.5/RustCleanBrowser-Setup-0.5.5-x64.exe"},
                {"name": "RustCleanBrowser-0.5.5-macos-arm64.dmg", "browser_download_url": "https://example.com/d"}
            ]
        });
        let win = ("RustCleanBrowser-Setup-", "-x64.exe");
        assert_eq!(
            find_asset(&doc, win),
            Some((
                "RustCleanBrowser-Setup-0.5.5-x64.exe".to_string(),
                "https://github.com/Hannoah/rust-clean-browser/releases/download/v0.5.5/RustCleanBrowser-Setup-0.5.5-x64.exe".to_string(),
                "89f003abf1427840b80a7eea3fd5647bf03711e76dd284bdecd118d111ae2085".to_string()
            ))
        );
        // No digest → not offered (download could not be verified).
        let undigested: Value = serde_json::json!({"assets": [
            {"name": "RustCleanBrowser-Setup-0.5.5-x64.exe", "browser_download_url": "https://github.com/a.exe"}
        ]});
        assert_eq!(find_asset(&undigested, win), None);
        // The macOS build picks the dmg, never the Windows exe.
        let mac = ("RustCleanBrowser-", "-macos-arm64.dmg");
        let dmg: Value = serde_json::json!({"assets": [
            {"name": "RustCleanBrowser-Setup-0.5.5-x64.exe", "digest": "sha256:0000000000000000000000000000000000000000000000000000000000000000", "browser_download_url": "https://github.com/a.exe"},
            {"name": "RustCleanBrowser-0.5.5-macos-arm64.dmg", "digest": "sha256:1111111111111111111111111111111111111111111111111111111111111111", "browser_download_url": "https://github.com/a.dmg"}
        ]});
        assert_eq!(
            find_asset(&dmg, mac).map(|a| a.0).as_deref(),
            Some("RustCleanBrowser-0.5.5-macos-arm64.dmg")
        );
        let empty: Value = serde_json::json!({"tag_name": "v0.5.5", "assets": []});
        assert_eq!(find_asset(&empty, win), None);
    }

    #[test]
    fn only_official_hosts_are_trusted() {
        assert!(is_official_asset_url(
            "https://github.com/Hannoah/rust-clean-browser/releases/download/v0.5.5/a.exe"
        ));
        assert!(is_official_asset_url("https://objects.githubusercontent.com/x/y.exe"));
        assert!(!is_official_asset_url("https://example.com/a.exe"));
        assert!(!is_official_asset_url("http://github.com/a.exe"));
        assert!(!is_official_asset_url("not a url"));
    }

    #[test]
    fn sha256_hex_matches_known_vector() {
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn daily_throttle_math() {
        assert!(should_check(0, CHECK_INTERVAL_SECS));
        assert!(should_check(100, 100 + CHECK_INTERVAL_SECS));
        assert!(!should_check(100, 100 + CHECK_INTERVAL_SECS - 1));
        assert!(!should_check(200, 100));
    }
}
