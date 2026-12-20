use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine as _;
use sha2::{Digest, Sha256};
use tauri::http::{header, Response, StatusCode};

use crate::paths::LukitPaths;
use crate::store::shared_http_client;

const MAX_MEDIA_BYTES: usize = 5 * 1024 * 1024;
const MAX_MEDIA_CACHE_BYTES: u64 = 20 * 1024 * 1024;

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
        .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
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

/// 异步处理 storemedia:// 协议请求：优先命中本地 20MB LRU 磁盘缓存，未命中时回源拉取并落盘
pub fn handle_store_media_request_async(
    paths: LukitPaths,
    uri: String,
    responder: tauri::UriSchemeResponder,
) {
    let Some(target_url) = decode_target_url(&uri) else {
        responder.respond(build_response(
            StatusCode::BAD_REQUEST,
            "text/plain",
            b"Invalid storemedia URI".to_vec(),
        ));
        return;
    };

    let (bin_path, mime_path) = cache_paths(&paths.cache_dir, &target_url);

    // 1. 磁盘缓存命中：零网络直接返回，并静默更新 .mime 以便 LRU 保活
    if let (Ok(bytes), Ok(mime)) = (fs::read(&bin_path), fs::read_to_string(&mime_path)) {
        let mime_clean = mime.trim();
        if !bytes.is_empty() && !mime_clean.is_empty() {
            let _ = fs::write(&mime_path, mime_clean);
            responder.respond(build_response(StatusCode::OK, mime_clean, bytes));
            return;
        }
    }

    // 2. 缓存未命中：在异步运行时中拉取远端图片并写入本地磁盘缓存
    tauri::async_runtime::spawn(async move {
        let resp = match shared_http_client()
            .get(&target_url)
            .timeout(Duration::from_secs(12))
            .send()
            .await
        {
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
        let Some(mime) = infer_image_mime(&target_url, header_mime.as_deref()) else {
            responder.respond(build_response(
                StatusCode::UNSUPPORTED_MEDIA_TYPE,
                "text/plain",
                b"Not an image".to_vec(),
            ));
            return;
        };

        let Ok(bytes) = resp.bytes().await else {
            responder.respond(build_response(
                StatusCode::BAD_GATEWAY,
                "text/plain",
                b"Failed to read media body".to_vec(),
            ));
            return;
        };

        if bytes.is_empty() || bytes.len() > MAX_MEDIA_BYTES {
            responder.respond(build_response(
                StatusCode::PAYLOAD_TOO_LARGE,
                "text/plain",
                b"Media size out of bounds".to_vec(),
            ));
            return;
        }

        let body_vec = bytes.to_vec();
        if let Some(dir) = bin_path.parent() {
            if fs::create_dir_all(dir).is_ok() {
                let tmp_bin = bin_path.with_extension("bin.tmp");
                if fs::write(&tmp_bin, &body_vec).is_ok() && fs::rename(&tmp_bin, &bin_path).is_ok() {
                    let _ = fs::write(&mime_path, &mime);
                    prune_media_cache_if_needed(dir);
                } else {
                    let _ = fs::remove_file(&tmp_bin);
                }
            }
        }

        responder.respond(build_response(StatusCode::OK, &mime, body_vec));
    });
}
