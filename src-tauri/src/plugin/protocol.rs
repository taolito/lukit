use std::collections::HashMap;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::sync::{OnceLock, RwLock};
use std::time::SystemTime;

use tauri::http::{header, Response, StatusCode};

const MAX_CACHED_ASSET_BYTES: usize = 2 * 1024 * 1024;
const MAX_CACHED_ASSET_ENTRIES: usize = 256;

#[derive(Clone)]
struct CachedAsset {
    path: PathBuf,
    bytes: Vec<u8>,
    mime: &'static str,
    mtime: Option<SystemTime>,
}

static ASSET_CACHE: OnceLock<RwLock<HashMap<(PathBuf, String, String), CachedAsset>>> =
    OnceLock::new();

fn asset_cache() -> &'static RwLock<HashMap<(PathBuf, String, String), CachedAsset>> {
    ASSET_CACHE.get_or_init(|| RwLock::new(HashMap::new()))
}

/// 当插件安装、升级、卸载或启停时清理对应数据目录的静态资源内存缓存
pub fn invalidate_asset_cache(paths: &LukitPaths) {
    if let Ok(mut guard) = asset_cache().write() {
        guard.retain(|(root, _, _), _| root != &paths.root);
    }
}

use crate::plugin::cache::is_plugin_enabled_cached;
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

    if !is_plugin_enabled_cached(paths, &plugin_id) {
        return text_response(StatusCode::FORBIDDEN, "Plugin is not enabled");
    }

    // 内存级零拷贝截屏帧通道：plugin://<id>/_capture/<frameId>（严格按 plugin_id 隔离）
    if let Some(frame_id) = rel_path.strip_prefix("_capture/") {
        if frame_id.is_empty() || frame_id.contains('/') || frame_id.contains("..") {
            return text_response(StatusCode::BAD_REQUEST, "Invalid capture frame id");
        }
        return match crate::plugin::capture_frames::get_capture_frame(&plugin_id, frame_id) {
            Some(frame) => Response::builder()
                .status(StatusCode::OK)
                .header(header::CONTENT_TYPE, frame.mime)
                .header(header::CACHE_CONTROL, "no-store")
                .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
                .header(
                    "Access-Control-Expose-Headers",
                    "X-Lukit-Width, X-Lukit-Height, X-Lukit-Format",
                )
                .header("X-Lukit-Width", frame.width.to_string())
                .header("X-Lukit-Height", frame.height.to_string())
                .header("X-Lukit-Format", frame.format)
                .header(header::CONTENT_SECURITY_POLICY, PLUGIN_CONTENT_SECURITY_POLICY)
                .body((*frame.bytes).clone())
                .unwrap_or_else(|_| Response::new(Vec::new())),
            None => text_response(StatusCode::NOT_FOUND, "Capture frame not found or expired"),
        };
    }

    let cache_key = (paths.root.clone(), plugin_id.clone(), rel_path.clone());
    if let Ok(guard) = asset_cache().read() {
        if let Some(cached) = guard.get(&cache_key) {
            let current_mtime = fs::metadata(&cached.path).and_then(|m| m.modified()).ok();
            if current_mtime.is_some() && current_mtime == cached.mtime {
                return build_asset_response(cached.mime, cached.bytes.clone());
            }
        }
    }

    let Some(target_file) = resolve_safe_asset_path(&paths.plugin_dir(&plugin_id), &rel_path) else {
        return text_response(StatusCode::FORBIDDEN, "Access denied");
    };

    match fs::read(&target_file) {
        Ok(bytes) => {
            let mime = guess_mime(&target_file);
            if bytes.len() <= MAX_CACHED_ASSET_BYTES {
                let mtime = fs::metadata(&target_file).and_then(|m| m.modified()).ok();
                if let Ok(mut guard) = asset_cache().write() {
                    if guard.len() >= MAX_CACHED_ASSET_ENTRIES {
                        guard.clear();
                    }
                    guard.insert(
                        cache_key,
                        CachedAsset {
                            path: target_file,
                            bytes: bytes.clone(),
                            mime,
                            mtime,
                        },
                    );
                }
            }
            build_asset_response(mime, bytes)
        }
        Err(_) => text_response(StatusCode::NOT_FOUND, "Plugin asset not found"),
    }
}

const IFRAME_ESCAPE_FORWARDER_SCRIPT: &str = r#"<script>(function(){if(window.__lukitEscBridge)return;window.__lukitEscBridge=1;if(window.parent&&window.parent!==window){window.addEventListener('keydown',function(e){if(e.key==='Escape'&&!e.defaultPrevented&&!e.isComposing){window.parent.postMessage({protocolVersion:2,type:'lukit:escape'},'*');}},false);}})();</script>"#;

fn inject_iframe_escape_forwarder(bytes: Vec<u8>) -> Vec<u8> {
    let Ok(html) = String::from_utf8(bytes) else {
        return Vec::new();
    };
    if html.contains("__lukitEscBridge") {
        return html.into_bytes();
    }
    if let Some(pos) = html.rfind("</body>").or_else(|| html.rfind("</BODY>")) {
        let mut out = String::with_capacity(html.len() + IFRAME_ESCAPE_FORWARDER_SCRIPT.len());
        out.push_str(&html[..pos]);
        out.push_str(IFRAME_ESCAPE_FORWARDER_SCRIPT);
        out.push_str(&html[pos..]);
        out.into_bytes()
    } else {
        let mut out = html;
        out.push_str(IFRAME_ESCAPE_FORWARDER_SCRIPT);
        out.into_bytes()
    }
}

/// 插件自定义协议统一 CSP 策略：
/// - 放行 data:/blob: 图片、字体与媒体，确保剪贴板缩略图、截图预览、Canvas 导出与本地图片文件可正常渲染；
/// - 放行 'wasm-unsafe-eval'、本地/data/blob connect-src 与 worker-src，原生支持 Rust/WebAssembly 插件
///   （WebAssembly.instantiateStreaming、内联 WASM 与 Web Worker）；
/// - 保持所有脚本、请求与 Worker 仅限本地插件协议源，维持外部网络沙箱隔离。
const PLUGIN_CONTENT_SECURITY_POLICY: &str = concat!(
    "default-src 'self' plugin: http://plugin.localhost https://plugin.localhost; ",
    "img-src 'self' data: blob: plugin: http://plugin.localhost https://plugin.localhost lukitmedia: http://lukitmedia.localhost https://lukitmedia.localhost; ",
    "media-src 'self' data: blob: plugin: http://plugin.localhost https://plugin.localhost lukitmedia: http://lukitmedia.localhost https://lukitmedia.localhost; ",
    "font-src 'self' data: plugin: http://plugin.localhost https://plugin.localhost; ",
    "style-src 'self' 'unsafe-inline' plugin: http://plugin.localhost https://plugin.localhost; ",
    "script-src 'self' 'unsafe-inline' 'wasm-unsafe-eval' plugin: http://plugin.localhost https://plugin.localhost; ",
    "connect-src 'self' data: blob: plugin: http://plugin.localhost https://plugin.localhost lukitmedia: http://lukitmedia.localhost https://lukitmedia.localhost; ",
    "worker-src 'self' blob: plugin: http://plugin.localhost https://plugin.localhost;"
);

fn build_asset_response(mime: &'static str, bytes: Vec<u8>) -> Response<Vec<u8>> {
    let body = if mime == "text/html; charset=utf-8" {
        inject_iframe_escape_forwarder(bytes)
    } else {
        bytes
    };
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, mime)
        .header(header::CACHE_CONTROL, "no-store")
        .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
        .header(header::CONTENT_SECURITY_POLICY, PLUGIN_CONTENT_SECURITY_POLICY)
        .body(body)
        .unwrap_or_else(|_| Response::new(Vec::new()))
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
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase());
    match ext.as_deref().unwrap_or("") {
        "html" | "htm" => "text/html; charset=utf-8",
        "js" | "mjs" => "application/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "json" => "application/json; charset=utf-8",
        "wasm" => "application/wasm",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "gif" => "image/gif",
        "ico" => "image/x-icon",
        "woff2" => "font/woff2",
        "woff" => "font/woff",
        "ttf" => "font/ttf",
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

    #[test]
    fn test_plugin_protocol_serves_file_and_blocks_escape() {
        let tmp = std::env::temp_dir().join(format!("lukit_proto_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        let paths = LukitPaths::from_root(tmp.clone());

        ensure_default_files(&paths).expect("defaults");
        let plugin_id = "demo-plugin";
        let plugin_dir = paths.plugin_dir(plugin_id);
        fs::create_dir_all(&plugin_dir).expect("create test plugin dir");
        fs::write(plugin_dir.join("index.html"), "<!doctype html><h1>Demo Plugin</h1>")
            .expect("write index.html");
        crate::config::save_enabled_plugins(&paths, &[plugin_id.to_string()])
            .expect("save enabled plugins");

        for uri in [
            format!("plugin://{plugin_id}/index.html"),
            format!("plugin://localhost/{plugin_id}/index.html"),
            format!("http://plugin.localhost/{plugin_id}/index.html"),
        ] {
            let ok_resp = handle_plugin_request(&paths, &uri);
            assert_eq!(ok_resp.status(), StatusCode::OK, "failed for {uri}");
            assert!(String::from_utf8_lossy(ok_resp.body()).contains("Demo Plugin"));
        }

        let escape_resp = handle_plugin_request(
            &paths,
            &format!("plugin://{plugin_id}/../config.json"),
        );
        assert_eq!(escape_resp.status(), StatusCode::FORBIDDEN);

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn test_plugin_protocol_serves_wasm_mime_and_csp() {
        let tmp = std::env::temp_dir().join(format!("lukit_proto_wasm_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        let paths = LukitPaths::from_root(tmp.clone());

        ensure_default_files(&paths).expect("defaults");
        let plugin_id = "rust-wasm-demo";
        let plugin_dir = paths.plugin_dir(plugin_id);
        fs::create_dir_all(plugin_dir.join("pkg")).expect("create pkg dir");
        // Minimal valid WASM magic header (\0asm v1)
        let wasm_bytes = vec![0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00];
        fs::write(plugin_dir.join("pkg/demo_bg.wasm"), &wasm_bytes).expect("write wasm");
        crate::config::save_enabled_plugins(&paths, &[plugin_id.to_string()])
            .expect("save enabled plugins");

        let resp = handle_plugin_request(&paths, &format!("plugin://{plugin_id}/pkg/demo_bg.wasm"));
        assert_eq!(resp.status(), StatusCode::OK);
        assert_eq!(
            resp.headers()
                .get(header::CONTENT_TYPE)
                .and_then(|v| v.to_str().ok()),
            Some("application/wasm")
        );
        let csp = resp
            .headers()
            .get(header::CONTENT_SECURITY_POLICY)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("");
        assert!(csp.contains("'wasm-unsafe-eval'"), "CSP missing wasm-unsafe-eval: {csp}");
        assert!(csp.contains("connect-src 'self' data: blob:"), "CSP missing connect-src: {csp}");
        assert!(csp.contains("worker-src 'self' blob:"), "CSP missing worker-src: {csp}");
        assert_eq!(resp.body(), &wasm_bytes);
        assert_eq!(guess_mime(Path::new("pkg/DEMO_BG.WASM")), "application/wasm");

        let _ = fs::remove_dir_all(&tmp);
    }
}
