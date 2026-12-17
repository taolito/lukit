use std::fs;
use std::path::{Component, Path, PathBuf};

use tauri::http::{header, Response, StatusCode};

use crate::config::load_enabled_plugins;
use crate::paths::LukitPaths;
use crate::plugin::manifest::validate_plugin_id;

/// 生成跨平台兼容的 plugin:// 入口 URL
pub fn build_plugin_entry_url(plugin_id: &str, entry_file: &str) -> String {
    let clean_entry = entry_file.trim_start_matches('/');
    #[cfg(target_os = "windows")]
    {
        format!("http://plugin.localhost/{plugin_id}/{clean_entry}")
    }
    #[cfg(not(target_os = "windows"))]
    {
        format!("plugin://{plugin_id}/{clean_entry}")
    }
}

/// 解析 plugin://<plugin-id>/<path> 请求并返回带 CSP 隔离头的响应
pub fn handle_plugin_request(paths: &LukitPaths, uri: &str) -> Response<Vec<u8>> {
    let Some((plugin_id, rel_path)) = parse_plugin_uri(uri) else {
        return text_response(StatusCode::BAD_REQUEST, "Invalid plugin URI");
    };

    if validate_plugin_id(&plugin_id).is_err() {
        return text_response(StatusCode::BAD_REQUEST, "Invalid plugin id");
    }

    let enabled = load_enabled_plugins(paths).unwrap_or_default();
    if !enabled.iter().any(|id| id == &plugin_id) {
        return text_response(StatusCode::FORBIDDEN, "Plugin is not enabled");
    }

    let Some(target_file) = resolve_safe_asset_path(&paths.plugin_dir(&plugin_id), &rel_path) else {
        return text_response(StatusCode::FORBIDDEN, "Access denied");
    };

    match fs::read(&target_file) {
        Ok(bytes) => {
            let mime = guess_mime(&target_file);
            Response::builder()
                .status(StatusCode::OK)
                .header(header::CONTENT_TYPE, mime)
                .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
                .header(
                    header::CONTENT_SECURITY_POLICY,
                    "default-src 'self' plugin: http://plugin.localhost https://plugin.localhost; style-src 'self' 'unsafe-inline' plugin: http://plugin.localhost https://plugin.localhost; script-src 'self' 'unsafe-inline' plugin: http://plugin.localhost https://plugin.localhost;",
                )
                .body(bytes)
                .unwrap_or_else(|_| Response::new(Vec::new()))
        }
        Err(_) => text_response(StatusCode::NOT_FOUND, "Plugin asset not found"),
    }
}

fn parse_plugin_uri(uri: &str) -> Option<(String, String)> {
    // Windows WebView2 / wry 会将 http://plugin.localhost/<id>/<path> 规范化为 plugin://localhost/<id>/<path>
    // 必须优先剥离带 localhost 主机名的前缀，避免将 "localhost" 误判为 plugin_id
    let rest = uri
        .strip_prefix("plugin://localhost/")
        .or_else(|| uri.strip_prefix("http://plugin.localhost/"))
        .or_else(|| uri.strip_prefix("https://plugin.localhost/"))
        .or_else(|| uri.strip_prefix("plugin://"))?;

    let rest = rest.split(['?', '#']).next().unwrap_or(rest);
    let rest = rest.trim_start_matches('/');
    let mut parts = rest.splitn(2, '/');
    let plugin_id = parts.next()?.to_string();
    if plugin_id.is_empty() {
        return None;
    }
    let rel = parts.next().unwrap_or("index.html");
    let rel = if rel.is_empty() { "index.html" } else { rel };
    Some((plugin_id, rel.to_string()))
}

fn resolve_safe_asset_path(plugin_root: &Path, rel_path: &str) -> Option<PathBuf> {
    let rel = Path::new(rel_path);
    for comp in rel.components() {
        match comp {
            Component::Normal(_) => {}
            _ => return None,
        }
    }

    let canonical_root = fs::canonicalize(plugin_root).ok()?;
    let candidate = fs::canonicalize(canonical_root.join(rel)).ok()?;
    if !candidate.starts_with(&canonical_root) || !candidate.is_file() {
        return None;
    }
    Some(candidate)
}

fn guess_mime(path: &Path) -> &'static str {
    match path.extension().and_then(|e| e.to_str()).unwrap_or("") {
        "html" | "htm" => "text/html; charset=utf-8",
        "js" | "mjs" => "application/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "json" => "application/json; charset=utf-8",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "woff2" => "font/woff2",
        _ => "application/octet-stream",
    }
}

fn text_response(status: StatusCode, msg: &str) -> Response<Vec<u8>> {
    Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, "text/plain; charset=utf-8")
        .body(msg.as_bytes().to_vec())
        .unwrap_or_else(|_| Response::new(Vec::new()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::ensure_default_files;
    use crate::plugin::builtin::{ensure_builtin_plugins, BUILTIN_JSON_FORMATTER_ID};

    #[test]
    fn test_plugin_protocol_serves_file_and_blocks_escape() {
        let tmp = std::env::temp_dir().join(format!("lukit_proto_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        let paths = LukitPaths::from_root(tmp.clone());

        ensure_default_files(&paths).expect("defaults");
        ensure_builtin_plugins(&paths).expect("builtin");

        for uri in [
            format!("plugin://{BUILTIN_JSON_FORMATTER_ID}/index.html"),
            format!("plugin://localhost/{BUILTIN_JSON_FORMATTER_ID}/index.html"),
            format!("http://plugin.localhost/{BUILTIN_JSON_FORMATTER_ID}/index.html"),
        ] {
            let ok_resp = handle_plugin_request(&paths, &uri);
            assert_eq!(ok_resp.status(), StatusCode::OK, "failed for {uri}");
            assert!(String::from_utf8_lossy(ok_resp.body()).contains("JSON 格式化工具"));
        }

        let escape_resp = handle_plugin_request(
            &paths,
            &format!("plugin://{BUILTIN_JSON_FORMATTER_ID}/../config.json"),
        );
        assert_eq!(escape_resp.status(), StatusCode::FORBIDDEN);

        let _ = fs::remove_dir_all(&tmp);
    }
}
