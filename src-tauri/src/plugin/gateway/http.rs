use std::time::Duration;

use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use base64::Engine;
use reqwest::header::{HeaderMap, HeaderName, HeaderValue};
use reqwest::Method;
use serde_json::{json, Map, Value};

use crate::error::{LukitError, LukitResult};
use crate::paths::LukitPaths;
use crate::secrets;

use super::{is_http_host_allowed, load_enabled_manifest, HTTP_TIMEOUT_SECS, MAX_HTTP_RESPONSE_BYTES};

pub(super) async fn handle_http_fetch(
    paths: &LukitPaths,
    plugin_id: &str,
    payload: Value,
) -> LukitResult<Value> {
    let manifest = load_enabled_manifest(paths, plugin_id)?;
    let url_str = payload
        .get("url")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| LukitError::InvalidPluginAction("http.fetch 缺少字符串参数 url".into()))?;

    let parsed = reqwest::Url::parse(url_str)
        .map_err(|e| LukitError::InvalidPluginAction(format!("无效请求 URL：{e}")))?;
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

    if !is_http_host_allowed(&manifest.permissions, host) {
        return Err(LukitError::PermissionDenied {
            plugin_id: plugin_id.to_string(),
            permission: format!("http.fetch:{host}"),
        });
    }

    let method_str = payload
        .get("method")
        .and_then(|v| v.as_str())
        .unwrap_or("GET")
        .to_ascii_uppercase();
    let method = Method::from_bytes(method_str.as_bytes())
        .map_err(|_| LukitError::InvalidPluginAction(format!("不支持的 HTTP 方法：{method_str}")))?;

    let timeout_secs = payload
        .get("timeoutMs")
        .and_then(|v| v.as_u64())
        .map(|ms| (ms / 1000).clamp(1, 30))
        .unwrap_or(HTTP_TIMEOUT_SECS);

    static SHARED_PLUGIN_HTTP_CLIENT: std::sync::OnceLock<reqwest::Client> =
        std::sync::OnceLock::new();
    let client = SHARED_PLUGIN_HTTP_CLIENT
        .get_or_init(|| {
            reqwest::Client::builder()
                .pool_idle_timeout(Duration::from_secs(60))
                .build()
                .unwrap_or_else(|_| reqwest::Client::new())
        })
        .clone();

    let mut req = client
        .request(method, parsed)
        .timeout(Duration::from_secs(timeout_secs));

    let can_inject_secrets = manifest
        .permissions
        .iter()
        .any(|p| p == "secrets.use" || p == "secrets.manage");

    if let Some(hdr_obj) = payload.get("headers").and_then(|v| v.as_object()) {
        let mut headers = HeaderMap::new();
        for (k, v) in hdr_obj {
            if let (Ok(name), Some(val_str)) = (HeaderName::from_bytes(k.as_bytes()), v.as_str()) {
                let resolved = if val_str.contains("{{secret:") {
                    if !can_inject_secrets {
                        return Err(LukitError::PermissionDenied {
                            plugin_id: plugin_id.to_string(),
                            permission: "secrets.use".to_string(),
                        });
                    }
                    secrets::resolve_secret_placeholders(paths, plugin_id, val_str)?.0
                } else {
                    val_str.to_string()
                };
                if let Ok(val) = HeaderValue::from_str(&resolved) {
                    headers.insert(name, val);
                }
            }
        }
        req = req.headers(headers);
    }

    if let Some(body) = payload.get("body") {
        if let Some(s) = body.as_str() {
            let resolved_body = if s.contains("{{secret:") {
                if !can_inject_secrets {
                    return Err(LukitError::PermissionDenied {
                        plugin_id: plugin_id.to_string(),
                        permission: "secrets.use".to_string(),
                    });
                }
                secrets::resolve_secret_placeholders(paths, plugin_id, s)?.0
            } else {
                s.to_string()
            };
            req = req.body(resolved_body);
        } else if !body.is_null() {
            req = req.json(body);
        }
    }

    let resp = req.send().await.map_err(LukitError::Network)?;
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

    let bytes = resp.bytes().await.map_err(LukitError::Network)?;
    if bytes.len() > MAX_HTTP_RESPONSE_BYTES {
        return Err(LukitError::InvalidPluginAction(format!(
            "响应体超出 {} MB 上限",
            MAX_HTTP_RESPONSE_BYTES / (1024 * 1024)
        )));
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

