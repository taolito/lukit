use std::collections::HashSet;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use base64::Engine;
use reqwest::header::{HeaderMap, HeaderName, HeaderValue};
use reqwest::Method;
use serde_json::{json, Map, Value};
use tauri::AppHandle;

use crate::error::{LukitError, LukitResult};
use crate::paths::LukitPaths;
use crate::secrets;

use super::stream::{self, SseFrameParser, Utf8StreamDecoder};
use super::{
    is_http_host_allowed, is_http_host_explicitly_declared, is_private_or_loopback_host,
    load_enabled_manifest, HTTP_TIMEOUT_SECS, MAX_HTTP_RESPONSE_BYTES,
};

const MAX_HTTP_REDIRECT_HOPS: usize = 5;
const DEFAULT_STREAM_MAX_BYTES: usize = 32 * 1024 * 1024;
const MAX_STREAM_BYTES_CAP: usize = 128 * 1024 * 1024;
const DEFAULT_STREAM_IDLE_MS: u64 = 30_000;
const DEFAULT_STREAM_TOTAL_MS: u64 = 600_000;

fn validate_fetch_target_url(
    permissions: &[String],
    plugin_id: &str,
    parsed: &reqwest::Url,
) -> LukitResult<()> {
    match parsed.scheme() {
        "http" | "https" => {}
        scheme => {
            return Err(LukitError::InvalidPluginAction(format!(
                "http.fetch 仅支持 http/https 协议，不支持 {scheme}"
            )));
        }
    }
    let host = parsed
        .host_str()
        .ok_or_else(|| LukitError::InvalidPluginAction("请求 URL 缺少域名".into()))?;
    if !is_http_host_allowed(permissions, host) {
        return Err(LukitError::PermissionDenied {
            plugin_id: plugin_id.to_string(),
            permission: format!("http.fetch:{host}"),
        });
    }
    if is_private_or_loopback_host(host) && !is_http_host_explicitly_declared(permissions, host) {
        return Err(LukitError::PermissionDenied {
            plugin_id: plugin_id.to_string(),
            permission: format!("http.fetch(private-host:{host})"),
        });
    }
    Ok(())
}

fn has_http_proxy_env() -> bool {
    ["HTTP_PROXY", "HTTPS_PROXY", "ALL_PROXY", "http_proxy", "https_proxy", "all_proxy"]
        .iter()
        .any(|k| std::env::var(k).map(|v| !v.trim().is_empty()).unwrap_or(false))
}

/// 判断当前目标域名是否需要执行 DNS 预解析 + 私有 IP 拦截：
/// - IP 字面量已在 `validate_fetch_target_url` 校验；
/// - 显式精确声明的本地主机名（如 `http.fetch:localhost` / `http.fetch:dev.local`）按需放行本地服务；
/// - 其余所有公网域名（无论通配符还是精确声明如 `http.fetch:api.example.com`）均强制预解析并固定 IP，阻断 DNS Rebinding SSRF。
fn should_enforce_dns_ssrf_check(permissions: &[String], host: &str) -> bool {
    let clean_host = host.trim().trim_matches(['[', ']']);
    if clean_host.parse::<std::net::IpAddr>().is_ok() {
        return false;
    }
    if is_private_or_loopback_host(host) && is_http_host_explicitly_declared(permissions, host) {
        return false;
    }
    true
}

/// 对公网域名执行 DNS 预解析并校验所有 IP 非私有/回环，并固定连接地址（防 DNS Rebinding SSRF）
async fn resolve_and_validate_hop_addrs(
    permissions: &[String],
    plugin_id: &str,
    url: &reqwest::Url,
) -> LukitResult<Option<(String, Vec<std::net::SocketAddr>)>> {
    if has_http_proxy_env() {
        return Ok(None);
    }
    let Some(host) = url.host_str() else {
        return Ok(None);
    };
    if !should_enforce_dns_ssrf_check(permissions, host) {
        return Ok(None);
    }
    let port = url.port_or_known_default().unwrap_or(80);
    let host_owned = host.to_string();
    let host_for_lookup = host_owned.clone();
    let addrs = tauri::async_runtime::spawn_blocking(move || -> std::io::Result<Vec<std::net::SocketAddr>> {
        use std::net::ToSocketAddrs;
        Ok((host_for_lookup.as_str(), port).to_socket_addrs()?.collect())
    })
    .await
    .map_err(|e| LukitError::InvalidPluginAction(format!("DNS 解析线程异常：{e}")))?
    .map_err(|e| LukitError::InvalidPluginAction(format!("域名解析失败（{host_owned}）：{e}")))?;

    for addr in &addrs {
        if super::is_private_ip(addr.ip()) {
            return Err(LukitError::PermissionDenied {
                plugin_id: plugin_id.to_string(),
                permission: format!("http.fetch(dns-private-ip:{host_owned}->{})", addr.ip()),
            });
        }
    }
    if addrs.is_empty() {
        return Ok(None);
    }
    Ok(Some((host_owned, addrs)))
}

const MAX_PINNED_HTTP_CLIENTS: usize = 32;
const PINNED_HTTP_CLIENT_IDLE_TTL: Duration = Duration::from_secs(60);

struct PinnedHttpClientEntry {
    client: reqwest::Client,
    last_used: Instant,
}

type PinnedClientKey = (String, Vec<std::net::SocketAddr>, u64);

fn pinned_http_clients() -> &'static std::sync::Mutex<std::collections::HashMap<PinnedClientKey, PinnedHttpClientEntry>> {
    static CACHE: std::sync::OnceLock<
        std::sync::Mutex<std::collections::HashMap<PinnedClientKey, PinnedHttpClientEntry>>,
    > = std::sync::OnceLock::new();
    CACHE.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
}

/// 深度空闲或宿主退出时清空已缓存的 IP-pinned HTTP 客户端连接池
pub(crate) fn clear_pinned_http_clients() {
    if let Ok(mut map) = pinned_http_clients().lock() {
        map.clear();
    }
}

fn build_hop_http_client(
    read_timeout: Option<Duration>,
    pinned: Option<(&str, &[std::net::SocketAddr])>,
) -> LukitResult<reqwest::Client> {
    if read_timeout.is_none() && pinned.is_none() {
        static SHARED_PLUGIN_HTTP_CLIENT: std::sync::OnceLock<Result<reqwest::Client, String>> =
            std::sync::OnceLock::new();
        let res = SHARED_PLUGIN_HTTP_CLIENT.get_or_init(|| {
            reqwest::Client::builder()
                .redirect(reqwest::redirect::Policy::none())
                .pool_idle_timeout(PINNED_HTTP_CLIENT_IDLE_TTL)
                .build()
                .map_err(|e| e.to_string())
        });
        return match res {
            Ok(c) => Ok(c.clone()),
            Err(e) => Err(LukitError::InvalidPluginAction(format!(
                "初始化 HTTP 客户端失败：{e}"
            ))),
        };
    }

    if let Some((host, addrs)) = pinned {
        let mut sorted_addrs = addrs.to_vec();
        sorted_addrs.sort();
        sorted_addrs.dedup();
        let rt_ms = read_timeout.map(|d| d.as_millis() as u64).unwrap_or(0);
        let key: PinnedClientKey = (host.to_ascii_lowercase(), sorted_addrs, rt_ms);
        let now = Instant::now();
        if let Ok(mut map) = pinned_http_clients().lock() {
            if let Some(entry) = map.get_mut(&key) {
                if now.duration_since(entry.last_used) < PINNED_HTTP_CLIENT_IDLE_TTL {
                    entry.last_used = now;
                    return Ok(entry.client.clone());
                }
            }
            map.retain(|_, e| now.duration_since(e.last_used) < PINNED_HTTP_CLIENT_IDLE_TTL);
            if map.len() >= MAX_PINNED_HTTP_CLIENTS {
                if let Some(oldest_key) = map
                    .iter()
                    .min_by_key(|(_, e)| e.last_used)
                    .map(|(k, _)| k.clone())
                {
                    map.remove(&oldest_key);
                }
            }
            let mut builder = reqwest::Client::builder()
                .redirect(reqwest::redirect::Policy::none())
                .connect_timeout(Duration::from_secs(20))
                .pool_idle_timeout(PINNED_HTTP_CLIENT_IDLE_TTL)
                .resolve_to_addrs(host, &key.1);
            if let Some(rt) = read_timeout {
                builder = builder.read_timeout(rt);
            }
            let client = builder.build().map_err(LukitError::Network)?;
            map.insert(
                key,
                PinnedHttpClientEntry {
                    client: client.clone(),
                    last_used: now,
                },
            );
            return Ok(client);
        }
    }

    let mut builder = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(20))
        .pool_idle_timeout(PINNED_HTTP_CLIENT_IDLE_TTL);
    if let Some(rt) = read_timeout {
        builder = builder.read_timeout(rt);
    }
    builder.build().map_err(LukitError::Network)
}

/// 公共 HTTP 请求构建与逐跳重定向校验（`http.fetch` 与 `http.fetchStream` 共享全部 SSRF/Secret 安全防线）
async fn prepare_and_send_http_request(
    paths: &LukitPaths,
    plugin_id: &str,
    payload: &Value,
    request_timeout: Duration,
    read_timeout: Option<Duration>,
) -> LukitResult<reqwest::Response> {
    let manifest = load_enabled_manifest(paths, plugin_id)?;
    let url_str = payload
        .get("url")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| LukitError::InvalidPluginAction("http.fetch 缺少字符串参数 url".into()))?;

    let mut current_url = reqwest::Url::parse(url_str)
        .map_err(|e| LukitError::InvalidPluginAction(format!("无效请求 URL：{e}")))?;
    validate_fetch_target_url(&manifest.permissions, plugin_id, &current_url)?;

    let method_str = payload
        .get("method")
        .and_then(|v| v.as_str())
        .unwrap_or("GET")
        .to_ascii_uppercase();
    let mut current_method = Method::from_bytes(method_str.as_bytes())
        .map_err(|_| LukitError::InvalidPluginAction(format!("不支持的 HTTP 方法：{method_str}")))?;

    let can_inject_secrets = manifest
        .permissions
        .iter()
        .any(|p| p == "secrets.use" || p == "secrets.manage");

    let mut base_headers = HeaderMap::new();
    let mut secret_header_names: HashSet<String> = HashSet::new();
    if let Some(hdr_obj) = payload.get("headers").and_then(|v| v.as_object()) {
        for (k, v) in hdr_obj {
            if let (Ok(name), Some(val_str)) = (HeaderName::from_bytes(k.as_bytes()), v.as_str()) {
                let resolved = if val_str.contains("{{secret:") {
                    if !can_inject_secrets {
                        return Err(LukitError::PermissionDenied {
                            plugin_id: plugin_id.to_string(),
                            permission: "secrets.use".to_string(),
                        });
                    }
                    secret_header_names.insert(name.as_str().to_ascii_lowercase());
                    secrets::resolve_secret_placeholders(paths, plugin_id, val_str)?.0
                } else {
                    val_str.to_string()
                };
                if let Ok(val) = HeaderValue::from_str(&resolved) {
                    base_headers.insert(name, val);
                }
            }
        }
    }

    let mut body_is_secret = false;
    let mut current_body: Option<Vec<u8>> = None;
    let mut body_is_json = false;
    if let Some(body) = payload.get("body") {
        if let Some(s) = body.as_str() {
            let resolved_body = if s.contains("{{secret:") {
                if !can_inject_secrets {
                    return Err(LukitError::PermissionDenied {
                        plugin_id: plugin_id.to_string(),
                        permission: "secrets.use".to_string(),
                    });
                }
                body_is_secret = true;
                secrets::resolve_secret_placeholders(paths, plugin_id, s)?.0
            } else {
                s.to_string()
            };
            current_body = Some(resolved_body.into_bytes());
        } else if !body.is_null() {
            current_body = Some(serde_json::to_vec(body)?);
            body_is_json = true;
        }
    }

    let mut resp = None;
    for hop in 0..=MAX_HTTP_REDIRECT_HOPS {
        let pinned = resolve_and_validate_hop_addrs(&manifest.permissions, plugin_id, &current_url).await?;
        let client = build_hop_http_client(
            read_timeout,
            pinned.as_ref().map(|(h, a)| (h.as_str(), a.as_slice())),
        )?;
        let mut req = client
            .request(current_method.clone(), current_url.clone())
            .timeout(request_timeout)
            .headers(base_headers.clone());
        if let Some(ref b) = current_body {
            if body_is_json && !base_headers.contains_key(reqwest::header::CONTENT_TYPE) {
                req = req.header(reqwest::header::CONTENT_TYPE, "application/json");
            }
            req = req.body(b.clone());
        }

        let r = req.send().await.map_err(LukitError::Network)?;
        let st = r.status();
        if st.is_redirection() {
            if hop >= MAX_HTTP_REDIRECT_HOPS {
                return Err(LukitError::InvalidPluginAction(
                    "http.fetch 重定向次数超出上限（最多 5 次）".into(),
                ));
            }
            let Some(loc) = r
                .headers()
                .get(reqwest::header::LOCATION)
                .and_then(|v| v.to_str().ok())
            else {
                resp = Some(r);
                break;
            };
            let next_url = current_url
                .join(loc)
                .map_err(|e| LukitError::InvalidPluginAction(format!("无效重定向 URL：{e}")))?;
            validate_fetch_target_url(&manifest.permissions, plugin_id, &next_url)?;

            let same_origin = next_url.origin() == current_url.origin();
            if !same_origin {
                base_headers.remove(reqwest::header::AUTHORIZATION);
                base_headers.remove(reqwest::header::PROXY_AUTHORIZATION);
                base_headers.remove(reqwest::header::COOKIE);
                for key in &secret_header_names {
                    if let Ok(hn) = HeaderName::from_bytes(key.as_bytes()) {
                        base_headers.remove(&hn);
                    }
                }
            }
            if matches!(st.as_u16(), 301 | 302 | 303)
                && current_method != Method::GET
                && current_method != Method::HEAD
            {
                current_method = Method::GET;
                current_body = None;
                body_is_json = false;
            } else if !same_origin && body_is_secret && current_body.is_some() {
                return Err(LukitError::PermissionDenied {
                    plugin_id: plugin_id.to_string(),
                    permission: "http.fetch(cross-origin-secret-redirect)".to_string(),
                });
            }
            current_url = next_url;
            continue;
        }
        resp = Some(r);
        break;
    }

    resp.ok_or_else(|| LukitError::InvalidPluginAction("http.fetch 未收到响应".into()))
}

pub(super) async fn handle_http_fetch(
    paths: &LukitPaths,
    plugin_id: &str,
    payload: Value,
) -> LukitResult<Value> {
    let timeout_secs = payload
        .get("timeoutMs")
        .and_then(|v| v.as_u64())
        .map(|ms| (ms / 1000).clamp(1, 30))
        .unwrap_or(HTTP_TIMEOUT_SECS);
    let mut resp = prepare_and_send_http_request(
        paths,
        plugin_id,
        &payload,
        Duration::from_secs(timeout_secs),
        None,
    )
    .await?;
    let status = resp.status().as_u16();
    let mut resp_headers = Map::new();
    for (k, v) in resp.headers() {
        if let Ok(s) = v.to_str() {
            resp_headers.insert(k.as_str().to_string(), Value::String(s.to_string()));
        }
    }
    let content_type = resp
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_ascii_lowercase();

    if let Some(cl) = resp.content_length() {
        if cl > MAX_HTTP_RESPONSE_BYTES as u64 {
            return Err(LukitError::InvalidPluginAction(format!(
                "响应体超出 {} MB 上限",
                MAX_HTTP_RESPONSE_BYTES / (1024 * 1024)
            )));
        }
    }

    // 流式分块读取并实时强制截断上限，防止超大响应或无限流打爆内存
    let mut bytes = Vec::with_capacity(
        resp.content_length()
            .map(|cl| (cl as usize).min(MAX_HTTP_RESPONSE_BYTES))
            .unwrap_or(8192),
    );
    while let Some(chunk) = resp.chunk().await.map_err(LukitError::Network)? {
        if bytes.len().saturating_add(chunk.len()) > MAX_HTTP_RESPONSE_BYTES {
            return Err(LukitError::InvalidPluginAction(format!(
                "响应体超出 {} MB 上限",
                MAX_HTTP_RESPONSE_BYTES / (1024 * 1024)
            )));
        }
        bytes.extend_from_slice(&chunk);
    }

    let is_binary = payload
        .get("responseType")
        .and_then(|v| v.as_str())
        .map(|s| s == "base64")
        .unwrap_or_else(|| {
            !content_type.starts_with("text/")
                && !content_type.contains("json")
                && !content_type.contains("xml")
                && !content_type.contains("javascript")
                && !content_type.is_empty()
        });

    let body_out = if is_binary {
        BASE64_STANDARD.encode(&bytes)
    } else {
        String::from_utf8_lossy(&bytes).to_string()
    };

    Ok(json!({
        "ok": (200..300).contains(&status),
        "status": status,
        "headers": resp_headers,
        "body": body_out,
        "isBase64": is_binary,
    }))
}

/// 流式 HTTP 请求（支持 SSE / NDJSON / UTF-8 文本 / Base64，支持 `stream.cancel` 与自动回收）
pub(super) async fn handle_http_fetch_stream(
    app: &AppHandle,
    paths: &LukitPaths,
    plugin_id: &str,
    target_window_label: &str,
    payload: Value,
) -> LukitResult<Value> {
    let mode = payload
        .get("mode")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_ascii_lowercase())
        .unwrap_or_else(|| "text".to_string());
    let max_bytes = payload
        .get("maxBytes")
        .and_then(|v| v.as_u64())
        .map(|n| (n as usize).clamp(64 * 1024, MAX_STREAM_BYTES_CAP))
        .unwrap_or(DEFAULT_STREAM_MAX_BYTES);
    let idle_timeout = Duration::from_millis(
        payload
            .get("idleTimeoutMs")
            .and_then(|v| v.as_u64())
            .unwrap_or(DEFAULT_STREAM_IDLE_MS)
            .clamp(1_000, 120_000),
    );
    let total_timeout = Duration::from_millis(
        payload
            .get("totalTimeoutMs")
            .and_then(|v| v.as_u64())
            .unwrap_or(DEFAULT_STREAM_TOTAL_MS)
            .clamp(5_000, 1_800_000),
    );

    let mut resp = prepare_and_send_http_request(
        paths,
        plugin_id,
        &payload,
        total_timeout,
        Some(idle_timeout),
    )
    .await?;
    let status = resp.status().as_u16();
    let ok = (200..300).contains(&status);
    let mut resp_headers = Map::new();
    for (k, v) in resp.headers() {
        if let Ok(s) = v.to_str() {
            resp_headers.insert(k.as_str().to_string(), Value::String(s.to_string()));
        }
    }

    let reg = stream::register_stream(Some(app.clone()), plugin_id, target_window_label)?;
    let stream_id = reg.stream_id.clone();
    let app_owned = app.clone();
    let pid_owned = plugin_id.to_string();
    let win_owned = target_window_label.to_string();

    let task_handle = tauri::async_runtime::spawn(async move {
        let _guard = reg.guard;
        let cancelled = reg.cancelled;
        let terminal_emitted = reg.terminal_emitted;
        let total_deadline = Instant::now() + total_timeout;
        let mut last_chunk_at = Instant::now();
        let mut total_bytes: usize = 0;
        let mut seq: u64 = 0;
        let mut utf8_dec = Utf8StreamDecoder::default();
        let mut sse_parser = SseFrameParser::default();
        let mut ndjson_buf = String::new();
        let mut text_buf = String::new();
        let mut last_text_flush = Instant::now();
        const TEXT_COALESCE_INTERVAL: Duration = Duration::from_millis(16);
        const TEXT_COALESCE_BYTES: usize = 8 * 1024;

        let emit_err = |msg: String, code: &str| {
            stream::emit_terminal_stream_event(
                &app_owned,
                &pid_owned,
                &win_owned,
                &terminal_emitted,
                json!({
                    "streamId": reg.stream_id,
                    "kind": "error",
                    "error": msg,
                    "code": code,
                }),
            );
        };

        loop {
            if cancelled.load(Ordering::Acquire) {
                emit_err("流式请求已取消".into(), "CANCELLED");
                return;
            }
            let now = Instant::now();
            if now >= total_deadline {
                emit_err("流式请求总时长超时".into(), "TIMEOUT");
                return;
            }
            if now.duration_since(last_chunk_at) > idle_timeout {
                emit_err("流式响应空闲超时".into(), "IDLE_TIMEOUT");
                return;
            }

            let chunk_opt = match resp.chunk().await {
                Ok(c) => c,
                Err(e) => {
                    emit_err(format!("网络流读取失败：{e}"), "NETWORK");
                    return;
                }
            };
            if cancelled.load(Ordering::Acquire) {
                emit_err("流式请求已取消".into(), "CANCELLED");
                return;
            }
            last_chunk_at = Instant::now();

            let Some(chunk) = chunk_opt else {
                break;
            };
            total_bytes = total_bytes.saturating_add(chunk.len());
            if total_bytes > max_bytes {
                emit_err(
                    format!("流式响应体超出 {} MB 上限", max_bytes / (1024 * 1024)),
                    "LIMIT_EXCEEDED",
                );
                return;
            }

            match mode.as_str() {
                "base64" => {
                    seq += 1;
                    stream::emit_stream_event(
                        &app_owned,
                        &pid_owned,
                        &win_owned,
                        json!({
                            "streamId": reg.stream_id,
                            "kind": "chunk",
                            "seq": seq,
                            "data": BASE64_STANDARD.encode(&chunk),
                            "isBase64": true,
                        }),
                    );
                }
                "sse" => {
                    let text = utf8_dec.push(&chunk);
                    let frames = match sse_parser.push(&text) {
                        Ok(f) => f,
                        Err(msg) => {
                            emit_err(msg.to_string(), "FRAME_TOO_LARGE");
                            return;
                        }
                    };
                    for frame in frames {
                        seq += 1;
                        stream::emit_stream_event(
                            &app_owned,
                            &pid_owned,
                            &win_owned,
                            json!({
                                "streamId": reg.stream_id,
                                "kind": "chunk",
                                "seq": seq,
                                "data": frame.data,
                                "event": frame.event,
                                "id": frame.id,
                            }),
                        );
                    }
                }
                "ndjson" => {
                    let decoded = utf8_dec.push(&chunk);
                    if ndjson_buf.len().saturating_add(decoded.len()) > stream::MAX_STREAM_FRAME_BYTES {
                        emit_err("NDJSON 单行体积超出 4 MB 安全上限".into(), "FRAME_TOO_LARGE");
                        return;
                    }
                    ndjson_buf.push_str(&decoded);
                    while let Some(pos) = ndjson_buf.find('\n') {
                        let line = ndjson_buf[..pos].trim().to_string();
                        ndjson_buf.drain(..=pos);
                        if line.is_empty() {
                            continue;
                        }
                        seq += 1;
                        let parsed_json = serde_json::from_str::<Value>(&line).ok();
                        stream::emit_stream_event(
                            &app_owned,
                            &pid_owned,
                            &win_owned,
                            json!({
                                "streamId": reg.stream_id,
                                "kind": "chunk",
                                "seq": seq,
                                "data": line,
                                "json": parsed_json,
                            }),
                        );
                    }
                }
                _ => {
                    let text = utf8_dec.push(&chunk);
                    if !text.is_empty() {
                        text_buf.push_str(&text);
                        if text_buf.len() >= TEXT_COALESCE_BYTES
                            || last_text_flush.elapsed() >= TEXT_COALESCE_INTERVAL
                        {
                            seq += 1;
                            stream::emit_stream_event(
                                &app_owned,
                                &pid_owned,
                                &win_owned,
                                json!({
                                    "streamId": reg.stream_id,
                                    "kind": "chunk",
                                    "seq": seq,
                                    "data": std::mem::take(&mut text_buf),
                                }),
                            );
                            last_text_flush = Instant::now();
                        }
                    }
                }
            }
        }

        // 刷出尾部缓冲
        let tail = utf8_dec.finish();
        if mode == "sse" {
            if !tail.is_empty() {
                let frames = match sse_parser.push(&tail) {
                    Ok(f) => f,
                    Err(msg) => {
                        emit_err(msg.to_string(), "FRAME_TOO_LARGE");
                        return;
                    }
                };
                for frame in frames {
                    seq += 1;
                    stream::emit_stream_event(
                        &app_owned,
                        &pid_owned,
                        &win_owned,
                        json!({
                            "streamId": reg.stream_id,
                            "kind": "chunk",
                            "seq": seq,
                            "data": frame.data,
                            "event": frame.event,
                            "id": frame.id,
                        }),
                    );
                }
            }
            let tail_frames = match sse_parser.finish() {
                Ok(f) => f,
                Err(msg) => {
                    emit_err(msg.to_string(), "FRAME_TOO_LARGE");
                    return;
                }
            };
            for frame in tail_frames {
                seq += 1;
                stream::emit_stream_event(
                    &app_owned,
                    &pid_owned,
                    &win_owned,
                    json!({
                        "streamId": reg.stream_id,
                        "kind": "chunk",
                        "seq": seq,
                        "data": frame.data,
                        "event": frame.event,
                        "id": frame.id,
                    }),
                );
            }
        } else if mode == "ndjson" {
            if ndjson_buf.len().saturating_add(tail.len()) > stream::MAX_STREAM_FRAME_BYTES {
                emit_err("NDJSON 单行体积超出 4 MB 安全上限".into(), "FRAME_TOO_LARGE");
                return;
            }
            ndjson_buf.push_str(&tail);
            let rem = ndjson_buf.trim();
            if !rem.is_empty() {
                seq += 1;
                let parsed_json = serde_json::from_str::<Value>(rem).ok();
                stream::emit_stream_event(
                    &app_owned,
                    &pid_owned,
                    &win_owned,
                    json!({
                        "streamId": reg.stream_id,
                        "kind": "chunk",
                        "seq": seq,
                        "data": rem,
                        "json": parsed_json,
                    }),
                );
            }
        } else if mode != "base64" {
            text_buf.push_str(&tail);
            if !text_buf.is_empty() {
                seq += 1;
                stream::emit_stream_event(
                    &app_owned,
                    &pid_owned,
                    &win_owned,
                    json!({
                        "streamId": reg.stream_id,
                        "kind": "chunk",
                        "seq": seq,
                        "data": std::mem::take(&mut text_buf),
                    }),
                );
            }
        }

        stream::emit_terminal_stream_event(
            &app_owned,
            &pid_owned,
            &win_owned,
            &terminal_emitted,
            json!({
                "streamId": reg.stream_id,
                "kind": "done",
                "totalBytes": total_bytes,
            }),
        );
    });
    stream::attach_stream_task(&stream_id, task_handle);

    Ok(json!({
        "streamId": stream_id,
        "ok": ok,
        "status": status,
        "headers": resp_headers,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_http_fetch_target_validation_blocks_private_ip_unless_explicit() {
        let perms = vec!["http.fetch:*.example.com".to_string()];
        let ok_url = reqwest::Url::parse("https://api.example.com/v1").unwrap();
        assert!(validate_fetch_target_url(&perms, "p", &ok_url).is_ok());

        let evil = reqwest::Url::parse("https://evil.org/steal").unwrap();
        assert!(validate_fetch_target_url(&perms, "p", &evil).is_err());

        let wild_local = vec!["http.fetch:*.localhost".to_string()];
        let ssrf = reqwest::Url::parse("http://app.localhost:8080/admin").unwrap();
        assert!(validate_fetch_target_url(&wild_local, "p", &ssrf).is_err());

        let explicit_local = vec!["http.fetch:localhost".to_string()];
        let local_ok = reqwest::Url::parse("http://localhost:11434/api/tags").unwrap();
        assert!(validate_fetch_target_url(&explicit_local, "p", &local_ok).is_ok());

        // IPv4-mapped IPv6 与 CGNAT 地址必须被识别为私有地址
        assert!(is_private_or_loopback_host("[::ffff:127.0.0.1]"));
        assert!(is_private_or_loopback_host("[::ffff:169.254.169.254]"));
        assert!(is_private_or_loopback_host("100.64.0.1"));
        assert!(!is_private_or_loopback_host("8.8.8.8"));

        // 显式声明的公网域名仍必须执行 DNS SSRF 预解析防 Rebinding，仅显式声明的本地主机或 IP 字面量豁免
        let explicit_pub = vec!["http.fetch:api.example.com".to_string()];
        assert!(should_enforce_dns_ssrf_check(&explicit_pub, "api.example.com"));
        assert!(!should_enforce_dns_ssrf_check(&explicit_local, "localhost"));
        assert!(!should_enforce_dns_ssrf_check(&explicit_pub, "127.0.0.1"));
    }
}

