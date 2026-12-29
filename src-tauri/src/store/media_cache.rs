use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::OnceLock;
use std::time::{Duration, SystemTime};

static CACHE_TMP_SEQ: AtomicU64 = AtomicU64::new(1);
const MTIME_REFRESH_INTERVAL: Duration = Duration::from_secs(3600);

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine as _;
use sha2::{Digest, Sha256};
use tauri::http::{header, Response, StatusCode};

use crate::paths::LukitPaths;

const MAX_MEDIA_BYTES: usize = 5 * 1024 * 1024;
const MAX_MEDIA_CACHE_BYTES: u64 = 20 * 1024 * 1024;
const MAX_MEDIA_REDIRECTS: usize = 3;

fn validate_store_media_target_url(raw: &str) -> Option<reqwest::Url> {
    let parsed = reqwest::Url::parse(raw.trim()).ok()?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return None;
    }
    let host = parsed.host_str()?;
    if crate::plugin::gateway::is_private_or_loopback_host(host) {
        return None;
    }
    Some(parsed)
}

fn store_media_http_client() -> Option<reqwest::Client> {
    static CLIENT: OnceLock<Option<reqwest::Client>> = OnceLock::new();
    CLIENT
        .get_or_init(|| {
            reqwest::Client::builder()
                .redirect(reqwest::redirect::Policy::none())
                .timeout(Duration::from_secs(12))
                .pool_idle_timeout(Duration::from_secs(30))
                .user_agent("Lukit-Store-Media/1.0")
                .build()
                .ok()
        })
        .clone()
}

/// 将远端 http(s) 图片 URL 包装为 Rust 本地磁盘缓存代理协议地址（绕开 WebView2 1 MB 磁盘缓存上限）
pub fn build_store_media_proxy_url(raw_url: &str) -> String {
    let trimmed = raw_url.trim();
    let lower = trimmed.to_ascii_lowercase();
    if !(lower.starts_with("https://") || lower.starts_with("http://")) {
        return trimmed.to_string();
    }
    if lower.starts_with("http://plugin.localhost/")
        || lower.starts_with("http://storemedia.localhost/")
    {
        return trimmed.to_string();
    }
    let encoded = URL_SAFE_NO_PAD.encode(trimmed.as_bytes());
    #[cfg(target_os = "windows")]
    {
        format!("http://storemedia.localhost/img/{encoded}")
    }
    #[cfg(not(target_os = "windows"))]
    {
        format!("storemedia://img/{encoded}")
    }
}

fn decode_target_url(uri: &str) -> Option<String> {
    let encoded = uri
        .split_once("/img/")
        .map(|(_, rest)| rest)
        .or_else(|| uri.strip_prefix("storemedia://img/"))?;
    let encoded_clean = encoded.split(&['?', '#'][..]).next().unwrap_or(encoded).trim();
    if encoded_clean.is_empty() {
        return None;
    }
    let bytes = URL_SAFE_NO_PAD.decode(encoded_clean).ok()?;
    let url = String::from_utf8(bytes).ok()?;
    let lower = url.to_ascii_lowercase();
    if lower.starts_with("https://") || lower.starts_with("http://") {
        Some(url)
    } else {
        None
    }
}

fn cache_paths(cache_root: &Path, url: &str) -> (PathBuf, PathBuf) {
    let mut hasher = Sha256::new();
    hasher.update(url.as_bytes());
    let key = hex::encode(hasher.finalize());
    let dir = cache_root.join("store-media");
    (dir.join(format!("{key}.bin")), dir.join(format!("{key}.mime")))
}

fn infer_image_mime(url: &str, header_mime: Option<&str>) -> Option<String> {
    if let Some(m) = header_mime {
        let base = m.split(';').next().unwrap_or(m).trim().to_ascii_lowercase();
        if base.starts_with("image/") {
            return Some(base);
        }
    }
    let path_part = url.split(&['?', '#'][..]).next().unwrap_or(url).to_ascii_lowercase();
    if path_part.ends_with(".webp") {
        Some("image/webp".to_string())
    } else if path_part.ends_with(".png") {
        Some("image/png".to_string())
    } else if path_part.ends_with(".svg") {
        Some("image/svg+xml".to_string())
    } else if path_part.ends_with(".jpg") || path_part.ends_with(".jpeg") {
        Some("image/jpeg".to_string())
    } else if path_part.ends_with(".gif") {
        Some("image/gif".to_string())
    } else if path_part.ends_with(".ico") {
        Some("image/x-icon".to_string())
    } else {
        None
    }
}

fn build_response(status: StatusCode, mime: &str, body: Vec<u8>) -> Response<Vec<u8>> {
    Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, mime)
        .header(header::CACHE_CONTROL, "public, max-age=604800")
        .body(body)
        .unwrap_or_else(|_| Response::new(Vec::new()))
}

fn prune_media_cache_if_needed(dir: &Path) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut files: Vec<(PathBuf, u64, SystemTime)> = Vec::new();
    let mut total: u64 = 0;

    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("bin") {
            continue;
        }
        if let Ok(meta) = entry.metadata() {
            let size = meta.len();
            let mtime = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
            total = total.saturating_add(size);
            files.push((path, size, mtime));
        }
    }

    if total <= MAX_MEDIA_CACHE_BYTES {
        return;
    }

    // LRU 淘汰最久未使用的媒体缓存，保留约 80% 空间避免高频抖动
    let target = (MAX_MEDIA_CACHE_BYTES * 4) / 5;
    files.sort_by_key(|(_, _, mtime)| *mtime);
    for (bin_path, size, _) in files {
        if total <= target {
            break;
        }
        let _ = fs::remove_file(&bin_path);
        let mime_path = bin_path.with_extension("mime");
        let _ = fs::remove_file(&mime_path);
        total = total.saturating_sub(size);
    }
}

/// 异步处理 storemedia:// 协议请求：仅限主窗商店使用，拦截插件跨源与私网 SSRF，优先命中本地 20MB LRU 缓存，回源流式限流 5MB
pub fn handle_store_media_request_async(
    paths: LukitPaths,
    uri: String,
    referer: Option<String>,
    responder: tauri::UriSchemeResponder,
) {
    if let Some(ref ref_uri) = referer {
        if crate::plugin::protocol::is_any_plugin_origin_url(ref_uri) {
            responder.respond(build_response(
                StatusCode::FORBIDDEN,
                "text/plain",
                b"Store media protocol is not accessible from plugins".to_vec(),
            ));
            return;
        }
    }

    let Some(target_url_str) = decode_target_url(&uri) else {
        responder.respond(build_response(
            StatusCode::BAD_REQUEST,
            "text/plain",
            b"Invalid storemedia URI".to_vec(),
        ));
        return;
    };
    let Some(initial_url) = validate_store_media_target_url(&target_url_str) else {
        responder.respond(build_response(
            StatusCode::FORBIDDEN,
            "text/plain",
            b"Blocked non-public store media host".to_vec(),
        ));
        return;
    };

    let (bin_path, mime_path) = cache_paths(&paths.cache_dir, &target_url_str);

    tauri::async_runtime::spawn(async move {
        // 1. 磁盘缓存命中：在阻塞池读取，绝不阻塞 URI 协议回调线程
        let bin_r = bin_path.clone();
        let mime_r = mime_path.clone();
        let cached = tauri::async_runtime::spawn_blocking(move || {
            if let (Ok(bytes), Ok(mime)) = (fs::read(&bin_r), fs::read_to_string(&mime_r)) {
                let mime_clean = mime.trim().to_string();
                if !bytes.is_empty() && !mime_clean.is_empty() {
                    let should_touch = fs::metadata(&mime_r)
                        .and_then(|m| m.modified())
                        .ok()
                        .and_then(|t| SystemTime::now().duration_since(t).ok())
                        .map(|age| age >= MTIME_REFRESH_INTERVAL)
                        .unwrap_or(false);
                    if should_touch {
                        if let Ok(file) = fs::OpenOptions::new().write(true).open(&mime_r) {
                            let _ = file.set_modified(SystemTime::now());
                        }
                    }
                    return Some((mime_clean, bytes));
                }
            }
            None
        })
        .await
        .ok()
        .flatten();
        if let Some((mime_clean, bytes)) = cached {
            responder.respond(build_response(StatusCode::OK, &mime_clean, bytes));
            return;
        }

        // 2. 缓存未命中：逐跳校验重定向（防跳转内网 SSRF）+ 流式分块读取强制 5MB 上限
        let Some(client) = store_media_http_client() else {
            responder.respond(build_response(
                StatusCode::INTERNAL_SERVER_ERROR,
                "text/plain",
                b"HTTP client unavailable".to_vec(),
            ));
            return;
        };

        let mut current_url = initial_url;
        let mut final_resp = None;
        for hop in 0..=MAX_MEDIA_REDIRECTS {
            let resp = match client.get(current_url.clone()).send().await {
                Ok(r) => r,
                Err(_) => {
                    responder.respond(build_response(
                        StatusCode::BAD_GATEWAY,
                        "text/plain",
                        b"Failed to fetch store media".to_vec(),
                    ));
                    return;
                }
            };
            if resp.status().is_redirection() {
                if hop >= MAX_MEDIA_REDIRECTS {
                    responder.respond(build_response(
                        StatusCode::BAD_GATEWAY,
                        "text/plain",
                        b"Too many redirects".to_vec(),
                    ));
                    return;
                }
                let Some(loc) = resp
                    .headers()
                    .get(header::LOCATION)
                    .and_then(|v| v.to_str().ok())
                else {
                    final_resp = Some(resp);
                    break;
                };
                let Ok(joined) = current_url.join(loc) else {
                    responder.respond(build_response(
                        StatusCode::BAD_GATEWAY,
                        "text/plain",
                        b"Invalid redirect URL".to_vec(),
                    ));
                    return;
                };
                let Some(validated) = validate_store_media_target_url(joined.as_str()) else {
                    responder.respond(build_response(
                        StatusCode::FORBIDDEN,
                        "text/plain",
                        b"Blocked redirect to private host".to_vec(),
                    ));
                    return;
                };
                current_url = validated;
                continue;
            }
            final_resp = Some(resp);
            break;
        }

        let Some(mut resp) = final_resp else {
            responder.respond(build_response(
                StatusCode::BAD_GATEWAY,
                "text/plain",
                b"Empty store media response".to_vec(),
            ));
            return;
        };

        if !resp.status().is_success() {
            responder.respond(build_response(
                StatusCode::NOT_FOUND,
                "text/plain",
                b"Store media not found".to_vec(),
            ));
            return;
        }

        let header_mime = resp
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .map(str::to_string);
        let Some(mime) = infer_image_mime(current_url.as_str(), header_mime.as_deref()) else {
            responder.respond(build_response(
                StatusCode::UNSUPPORTED_MEDIA_TYPE,
                "text/plain",
                b"Not an image".to_vec(),
            ));
            return;
        };

        if let Some(cl) = resp.content_length() {
            if cl > MAX_MEDIA_BYTES as u64 {
                responder.respond(build_response(
                    StatusCode::PAYLOAD_TOO_LARGE,
                    "text/plain",
                    b"Media size out of bounds".to_vec(),
                ));
                return;
            }
        }

        let mut body_vec = Vec::with_capacity(
            resp.content_length()
                .map(|c| (c as usize).min(MAX_MEDIA_BYTES))
                .unwrap_or(16 * 1024),
        );
        loop {
            match resp.chunk().await {
                Ok(Some(chunk)) => {
                    if body_vec.len().saturating_add(chunk.len()) > MAX_MEDIA_BYTES {
                        responder.respond(build_response(
                            StatusCode::PAYLOAD_TOO_LARGE,
                            "text/plain",
                            b"Media size out of bounds".to_vec(),
                        ));
                        return;
                    }
                    body_vec.extend_from_slice(&chunk);
                }
                Ok(None) => break,
                Err(_) => {
                    responder.respond(build_response(
                        StatusCode::BAD_GATEWAY,
                        "text/plain",
                        b"Failed to read media body".to_vec(),
                    ));
                    return;
                }
            }
        }

        if body_vec.is_empty() {
            responder.respond(build_response(
                StatusCode::BAD_GATEWAY,
                "text/plain",
                b"Empty media body".to_vec(),
            ));
            return;
        }

        let body_for_cache = body_vec.clone();
        let mime_for_cache = mime.clone();
        let _ = tauri::async_runtime::spawn_blocking(move || {
            if let Some(dir) = bin_path.parent() {
                if fs::create_dir_all(dir).is_ok() {
                    let seq = CACHE_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
                    let pid = std::process::id();
                    let stem = bin_path
                        .file_stem()
                        .and_then(|s| s.to_str())
                        .unwrap_or("media");
                    let tmp_bin = dir.join(format!("{stem}.{pid}.{seq}.bin.tmp"));
                    let tmp_mime = dir.join(format!("{stem}.{pid}.{seq}.mime.tmp"));
                    let write_ok = fs::write(&tmp_bin, &body_for_cache).is_ok()
                        && fs::write(&tmp_mime, &mime_for_cache).is_ok();
                    if write_ok
                        && fs::rename(&tmp_mime, &mime_path).is_ok()
                        && fs::rename(&tmp_bin, &bin_path).is_ok()
                    {
                        prune_media_cache_if_needed(dir);
                    } else {
                        let _ = fs::remove_file(&tmp_bin);
                        let _ = fs::remove_file(&tmp_mime);
                    }
                }
            }
        })
        .await;

        responder.respond(build_response(StatusCode::OK, &mime, body_vec));
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_store_media_target_validation_blocks_private_hosts() {
        assert!(validate_store_media_target_url("https://cdn.jsdelivr.net/icon.png").is_some());
        assert!(validate_store_media_target_url("http://127.0.0.1:8080/a.png").is_none());
        assert!(validate_store_media_target_url("http://localhost/a.png").is_none());
        assert!(validate_store_media_target_url("http://169.254.169.254/latest").is_none());
        assert!(validate_store_media_target_url("file:///etc/passwd").is_none());
    }
}
