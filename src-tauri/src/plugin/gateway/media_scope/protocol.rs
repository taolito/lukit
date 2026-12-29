use std::collections::{HashMap, HashSet, VecDeque};
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Condvar, Mutex, OnceLock};
use std::time::UNIX_EPOCH;

use tauri::http::{header, Response, StatusCode};

use crate::error::{LukitError, LukitResult};
use crate::plugin::gateway::attachment::infer_mime_from_ext;

use super::grant_store::verify_path_authorized;
use super::providers::downsample_rgba_fit;

const MAX_MEDIA_RANGE_BYTES: u64 = 128 * 1024 * 1024;
const MAX_THUMB_CACHE_ENTRIES: usize = 128;
const MAX_THUMB_CACHE_BYTES: usize = 24 * 1024 * 1024;
const MAX_CONCURRENT_DECODES: usize = 4;

/// 轻量并发信号量：限制重解码/缩略图生成并发数，避免大图库快速滚动时打满 CPU/内存
struct DecodeSemaphore {
    active: Mutex<usize>,
    cvar: Condvar,
}

impl DecodeSemaphore {
    fn new() -> Self {
        Self {
            active: Mutex::new(0),
            cvar: Condvar::new(),
        }
    }

    fn acquire(&self) -> DecodePermit<'_> {
        let mut guard = self.active.lock().unwrap_or_else(|e| e.into_inner());
        while *guard >= MAX_CONCURRENT_DECODES {
            guard = self.cvar.wait(guard).unwrap_or_else(|e| e.into_inner());
        }
        *guard += 1;
        DecodePermit { sem: self }
    }
}

struct DecodePermit<'a> {
    sem: &'a DecodeSemaphore,
}

impl Drop for DecodePermit<'_> {
    fn drop(&mut self) {
        let mut guard = self.sem.active.lock().unwrap_or_else(|e| e.into_inner());
        *guard = guard.saturating_sub(1);
        self.sem.cvar.notify_one();
    }
}

fn decode_semaphore() -> &'static DecodeSemaphore {
    static SEM: OnceLock<DecodeSemaphore> = OnceLock::new();
    SEM.get_or_init(DecodeSemaphore::new)
}

/// Single-flight 去重器：同一缩略图 key 并发请求只解码一次，其余等待后直接命中 LRU 缓存
struct SingleFlight {
    in_flight: Mutex<HashSet<String>>,
    cvar: Condvar,
}

impl SingleFlight {
    fn new() -> Self {
        Self {
            in_flight: Mutex::new(HashSet::new()),
            cvar: Condvar::new(),
        }
    }

    /// 返回 `true` 表示当前线程负责执行解码；返回 `false` 表示已等待其他线程完成
    fn enter_or_wait(&self, key: &str) -> bool {
        let mut guard = self.in_flight.lock().unwrap_or_else(|e| e.into_inner());
        if guard.contains(key) {
            while guard.contains(key) {
                guard = self.cvar.wait(guard).unwrap_or_else(|e| e.into_inner());
            }
            return false;
        }
        guard.insert(key.to_string());
        true
    }

    fn finish(&self, key: &str) {
        let mut guard = self.in_flight.lock().unwrap_or_else(|e| e.into_inner());
        guard.remove(key);
        self.cvar.notify_all();
    }
}

struct SingleFlightGuard<'a> {
    sf: &'a SingleFlight,
    key: String,
}

impl Drop for SingleFlightGuard<'_> {
    fn drop(&mut self) {
        self.sf.finish(&self.key);
    }
}

fn thumb_single_flight() -> &'static SingleFlight {
    static SF: OnceLock<SingleFlight> = OnceLock::new();
    SF.get_or_init(SingleFlight::new)
}

struct ThumbLruCache {
    map: HashMap<String, Vec<u8>>,
    order: VecDeque<String>,
    total_bytes: usize,
}

impl ThumbLruCache {
    fn new() -> Self {
        Self {
            map: HashMap::new(),
            order: VecDeque::new(),
            total_bytes: 0,
        }
    }

    fn get(&mut self, key: &str) -> Option<Vec<u8>> {
        let bytes = self.map.get(key)?.clone();
        if let Some(pos) = self.order.iter().position(|k| k == key) {
            self.order.remove(pos);
            self.order.push_back(key.to_string());
        }
        Some(bytes)
    }

    fn insert(&mut self, key: String, bytes: Vec<u8>) {
        if bytes.len() > 2 * 1024 * 1024 {
            return;
        }
        if let Some(old) = self.map.remove(&key) {
            self.total_bytes = self.total_bytes.saturating_sub(old.len());
            if let Some(pos) = self.order.iter().position(|k| k == &key) {
                self.order.remove(pos);
            }
        }
        while (self.map.len() >= MAX_THUMB_CACHE_ENTRIES
            || self.total_bytes + bytes.len() > MAX_THUMB_CACHE_BYTES)
            && !self.order.is_empty()
        {
            if let Some(evict_key) = self.order.pop_front() {
                if let Some(removed) = self.map.remove(&evict_key) {
                    self.total_bytes = self.total_bytes.saturating_sub(removed.len());
                }
            }
        }
        self.total_bytes += bytes.len();
        self.order.push_back(key.clone());
        self.map.insert(key, bytes);
    }
}

static THUMB_CACHE: OnceLock<Mutex<ThumbLruCache>> = OnceLock::new();



fn thumb_cache() -> &'static Mutex<ThumbLruCache> {
    THUMB_CACHE.get_or_init(|| Mutex::new(ThumbLruCache::new()))
}



/// 宿主深度空闲时清空全部缩略图内存缓存（最高 24 MiB）以归还物理内存
pub fn clear_all_thumb_cache() {
    if let Ok(mut cache) = thumb_cache().lock() {
        cache.map.clear();
        cache.order.clear();
        cache.total_bytes = 0;
    }
}

pub(super) fn clear_thumb_cache_for_plugin(plugin_id: &str) {
    let prefix = format!("{plugin_id}|");
    if let Ok(mut cache) = thumb_cache().lock() {
        let keys: Vec<String> = cache
            .map
            .keys()
            .filter(|k| k.starts_with(&prefix))
            .cloned()
            .collect();
        for k in keys {
            if let Some(removed) = cache.map.remove(&k) {
                cache.total_bytes = cache.total_bytes.saturating_sub(removed.len());
            }
        }
        cache.order.retain(|k| !k.starts_with(&prefix));
    }
}

fn percent_encode_component(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for &b in input.as_bytes() {
        let unreserved = b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~');
        if unreserved {
            out.push(b as char);
        } else {
            out.push('%');
            out.push_str(&format!("{b:02X}"));
        }
    }
    out
}

fn percent_decode_component(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2])) {
                out.push((hi << 4) | lo);
                i += 3;
                continue;
            }
        } else if bytes[i] == b'+' {
            out.push(b' ');
            i += 1;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn parse_query_params(query: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for pair in query.split('&') {
        if pair.is_empty() {
            continue;
        }
        if let Some((k, v)) = pair.split_once('=') {
            map.insert(percent_decode_component(k), percent_decode_component(v));
        }
    }
    map
}

pub fn build_media_file_url(plugin_id: &str, token: &str, path: &Path) -> String {
    let raw = crate::plugin::gateway::strip_windows_verbatim_prefix(path);
    let enc_plugin = percent_encode_component(plugin_id);
    let enc_tok = percent_encode_component(token);
    let enc_path = percent_encode_component(&raw);
    #[cfg(target_os = "windows")]
    let base = "http://lukitmedia.localhost";
    #[cfg(not(target_os = "windows"))]
    let base = "lukitmedia://localhost";
    format!("{base}/file?plugin={enc_plugin}&token={enc_tok}&path={enc_path}")
}

pub fn build_media_thumb_url(plugin_id: &str, token: &str, path: &Path, max_width: u32) -> String {
    let raw = crate::plugin::gateway::strip_windows_verbatim_prefix(path);
    let enc_plugin = percent_encode_component(plugin_id);
    let enc_tok = percent_encode_component(token);
    let enc_path = percent_encode_component(&raw);
    let w = max_width.clamp(32, 1024);
    #[cfg(target_os = "windows")]
    let base = "http://lukitmedia.localhost";
    #[cfg(not(target_os = "windows"))]
    let base = "lukitmedia://localhost";
    format!("{base}/thumb?plugin={enc_plugin}&token={enc_tok}&w={w}&path={enc_path}")
}

fn verify_media_token_and_path(plugin_id: &str, token: &str, raw_path: &str) -> LukitResult<PathBuf> {
    let expected = super::grant_store::get_session_token(plugin_id)
        .ok_or_else(|| LukitError::InvalidPluginAction("媒体会话无效".into()))?;
    if token.is_empty() || expected != token {
        return Err(LukitError::InvalidPluginAction("媒体访问令牌校验失败".into()));
    }
    verify_path_authorized(plugin_id, raw_path)
}

fn parse_byte_range(header_val: &str, total_len: u64) -> Option<(u64, u64)> {
    let trimmed = header_val.trim();
    let spec = trimmed.strip_prefix("bytes=")?;
    let (start_s, end_s) = spec.split_once('-')?;
    let start = if start_s.is_empty() {
        let suffix: u64 = end_s.parse().ok()?;
        total_len.saturating_sub(suffix)
    } else {
        start_s.parse().ok()?
    };
    let end = if end_s.is_empty() {
        total_len.saturating_sub(1)
    } else {
        end_s.parse::<u64>().ok()?.min(total_len.saturating_sub(1))
    };
    if start > end || start >= total_len {
        return None;
    }
    Some((start, end))
}

fn error_response(status: StatusCode, msg: &str) -> Response<Vec<u8>> {
    Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, "text/plain; charset=utf-8")
        .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
        .body(msg.as_bytes().to_vec())
        .unwrap_or_else(|_| Response::new(Vec::new()))
}

/// 异步处理 `lukitmedia://` 协议请求：
/// - `/file?plugin=...&token=...&path=...` 原图零拷贝流式直出（支持 Range；对 WebView 不原生支持的格式在 Windows 上自动用 WIC 转码为 PNG）
/// - `/thumb?plugin=...&token=...&w=256&path=...` 服务端缩略图（带内存缓存）
pub fn handle_lukit_media_request_async(
    uri: String,
    range_header: Option<String>,
    responder: tauri::UriSchemeResponder,
) {
    tauri::async_runtime::spawn_blocking(move || {
        let resp = build_lukit_media_response(&uri, range_header.as_deref());
        responder.respond(resp);
    });
}

fn build_lukit_media_response(uri: &str, range_header: Option<&str>) -> Response<Vec<u8>> {
    let parsed = match reqwest::Url::parse(uri) {
        Ok(u) => u,
        Err(_) => return error_response(StatusCode::BAD_REQUEST, "invalid uri"),
    };
    let path_seg = parsed.path().trim_start_matches('/');
    let params = parse_query_params(parsed.query().unwrap_or(""));
    let Some(plugin_id) = params.get("plugin") else {
        return error_response(StatusCode::BAD_REQUEST, "missing plugin");
    };
    let Some(token) = params.get("token") else {
        return error_response(StatusCode::FORBIDDEN, "missing token");
    };
    let Some(raw_path) = params.get("path") else {
        return error_response(StatusCode::BAD_REQUEST, "missing path");
    };

    let canonical = match verify_media_token_and_path(plugin_id, token, raw_path) {
        Ok(p) => p,
        Err(e) => return error_response(StatusCode::FORBIDDEN, &e.to_string()),
    };

    if !canonical.is_file() {
        return error_response(StatusCode::NOT_FOUND, "not a file");
    }

    let meta = match fs::metadata(&canonical) {
        Ok(m) => m,
        Err(_) => return error_response(StatusCode::NOT_FOUND, "stat failed"),
    };
    let file_size = meta.len();
    let mtime_secs = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let ext = canonical
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();

    if path_seg == "thumb" {
        let max_w = params
            .get("w")
            .and_then(|v| v.parse::<u32>().ok())
            .unwrap_or(256)
            .clamp(32, 1024);
        let cache_key = format!("{}|{}|{}|{}|{}", plugin_id, canonical.display(), file_size, mtime_secs, max_w);
        if let Ok(mut cache) = thumb_cache().lock() {
            if let Some(bytes) = cache.get(&cache_key) {
                let mime = if bytes.starts_with(b"\x89PNG") {
                    "image/png"
                } else {
                    infer_mime_from_ext(&ext)
                };
                return Response::builder()
                    .status(StatusCode::OK)
                    .header(header::CONTENT_TYPE, mime)
                    .header(header::CACHE_CONTROL, "public, max-age=300")
                    .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
                    .body(bytes)
                    .unwrap_or_else(|_| Response::new(Vec::new()));
            }
        }

        // 小于 128KB 的 WebView 原生格式直接透传，零解码开销
        let is_webview_native = matches!(
            ext.as_str(),
            "png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp" | "ico" | "svg" | "avif"
        );
        if is_webview_native && file_size <= 128 * 1024 {
            if let Ok(bytes) = fs::read(&canonical) {
                return Response::builder()
                    .status(StatusCode::OK)
                    .header(header::CONTENT_TYPE, infer_mime_from_ext(&ext))
                    .header(header::CACHE_CONTROL, "public, max-age=300")
                    .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
                    .body(bytes)
                    .unwrap_or_else(|_| Response::new(Vec::new()));
            }
        }

        // Single-flight 去重 + 并发信号量限流（最多 4 个并发重解码）
        let is_leader = thumb_single_flight().enter_or_wait(&cache_key);
        if !is_leader {
            if let Ok(mut cache) = thumb_cache().lock() {
                if let Some(bytes) = cache.get(&cache_key) {
                    return Response::builder()
                        .status(StatusCode::OK)
                        .header(header::CONTENT_TYPE, "image/png")
                        .header(header::CACHE_CONTROL, "public, max-age=300")
                        .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
                        .body(bytes)
                        .unwrap_or_else(|_| Response::new(Vec::new()));
                }
            }
        }
        let _sf_guard = if is_leader {
            Some(SingleFlightGuard {
                sf: thumb_single_flight(),
                key: cache_key.clone(),
            })
        } else {
            None
        };
        let _decode_permit = decode_semaphore().acquire();

        // 优先用系统 WIC/多格式解码器生成缩小后的 PNG 缩略图
        if let Ok((w, h, rgba)) = crate::plugin::gateway::system_io::decode_image_file_to_rgba(&canonical) {
            let (tw, th, thumb_rgba) = downsample_rgba_fit(w, h, &rgba, max_w, max_w);
            if let Ok(png_bytes) = crate::plugin::gateway::system_io::rgba_to_png_bytes_with_compression(
                tw,
                th,
                &thumb_rgba,
                crate::plugin::gateway::system_io::PngCompression::Fast,
            ) {
                insert_thumb_cache(cache_key, png_bytes.clone());
                return Response::builder()
                    .status(StatusCode::OK)
                    .header(header::CONTENT_TYPE, "image/png")
                    .header(header::CACHE_CONTROL, "public, max-age=300")
                    .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
                    .body(png_bytes)
                    .unwrap_or_else(|_| Response::new(Vec::new()));
            }
        }

        // 仅对体积可控的 WebView 原生图片兜底透传，防止超大或非图片文件被打爆内存
        if is_webview_native && file_size <= 2 * 1024 * 1024 {
            return serve_file_bytes(&canonical, &ext, file_size, None);
        }
        return error_response(StatusCode::UNSUPPORTED_MEDIA_TYPE, "thumbnail unavailable");
    }

    // `/file`: 对于 WebView2 不原生支持的格式（如 HEIC/TIFF/RAW/DNG 等），尝试在宿主侧解码为 PNG 透明直出
    let needs_host_transcode = matches!(
        ext.as_str(),
        "heic" | "heif" | "tif" | "tiff" | "dng" | "cr2" | "nef" | "arw" | "raf" | "orf" | "rw2" | "jxr" | "wdp" | "dds"
    );
    if needs_host_transcode {
        let _decode_permit = decode_semaphore().acquire();
        if let Ok((w, h, rgba)) = crate::plugin::gateway::system_io::decode_image_file_to_rgba(&canonical) {
            if let Ok(png_bytes) = crate::plugin::gateway::system_io::rgba_to_png_bytes_with_compression(
                w,
                h,
                &rgba,
                crate::plugin::gateway::system_io::PngCompression::Fast,
            ) {
                return Response::builder()
                    .status(StatusCode::OK)
                    .header(header::CONTENT_TYPE, "image/png")
                    .header(header::CACHE_CONTROL, "private, max-age=60")
                    .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
                    .body(png_bytes)
                    .unwrap_or_else(|_| Response::new(Vec::new()));
            }
        }
    }

    serve_file_bytes(&canonical, &ext, file_size, range_header)
}

fn serve_file_bytes(
    canonical: &Path,
    ext: &str,
    file_size: u64,
    range_header: Option<&str>,
) -> Response<Vec<u8>> {
    if file_size > MAX_MEDIA_RANGE_BYTES && range_header.is_none() {
        return error_response(StatusCode::PAYLOAD_TOO_LARGE, "file too large");
    }
    let mime = infer_mime_from_ext(ext);
    let Ok(mut file) = File::open(canonical) else {
        return error_response(StatusCode::INTERNAL_SERVER_ERROR, "open failed");
    };

    if let Some(range) = range_header {
        let Some((start, end)) = parse_byte_range(range, file_size) else {
            return Response::builder()
                .status(StatusCode::RANGE_NOT_SATISFIABLE)
                .header(header::CONTENT_RANGE, format!("bytes */{file_size}"))
                .header(header::CONTENT_TYPE, "text/plain; charset=utf-8")
                .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
                .body(b"range not satisfiable".to_vec())
                .unwrap_or_else(|_| Response::new(Vec::new()));
        };
        let len = end - start + 1;
        if len > MAX_MEDIA_RANGE_BYTES {
            return error_response(StatusCode::PAYLOAD_TOO_LARGE, "range too large");
        }
        if file.seek(SeekFrom::Start(start)).is_err() {
            return error_response(StatusCode::INTERNAL_SERVER_ERROR, "seek failed");
        }
        let mut buf = vec![0u8; len as usize];
        if file.read_exact(&mut buf).is_err() {
            return error_response(StatusCode::INTERNAL_SERVER_ERROR, "read failed");
        }
        return Response::builder()
            .status(StatusCode::PARTIAL_CONTENT)
            .header(header::CONTENT_TYPE, mime)
            .header(header::ACCEPT_RANGES, "bytes")
            .header(header::CONTENT_LENGTH, len.to_string())
            .header(
                header::CONTENT_RANGE,
                format!("bytes {start}-{end}/{file_size}"),
            )
            .header(header::CACHE_CONTROL, "private, max-age=60")
            .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
            .body(buf)
            .unwrap_or_else(|_| Response::new(Vec::new()));
    }

    let mut buf = Vec::with_capacity(file_size.min(8 * 1024 * 1024) as usize);
    if file.read_to_end(&mut buf).is_err() {
        return error_response(StatusCode::INTERNAL_SERVER_ERROR, "read failed");
    }
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, mime)
        .header(header::ACCEPT_RANGES, "bytes")
        .header(header::CONTENT_LENGTH, buf.len().to_string())
        .header(header::CACHE_CONTROL, "private, max-age=60")
        .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
        .body(buf)
        .unwrap_or_else(|_| Response::new(Vec::new()))
}

fn insert_thumb_cache(key: String, bytes: Vec<u8>) {
    if let Ok(mut cache) = thumb_cache().lock() {
        cache.insert(key, bytes);
    }
}



