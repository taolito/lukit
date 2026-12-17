use std::borrow::Cow;
use std::fs;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use base64::Engine;
use reqwest::header::{HeaderMap, HeaderName, HeaderValue};
use reqwest::Method;
use serde_json::{json, Map, Value};

use crate::config::{load_config, load_enabled_plugins, write_json_atomic};
use crate::crypto::{
    decrypt_secret, decrypt_secrets_in_value, encrypt_marked_secrets_in_value, encrypt_secret,
};
use crate::error::{LukitError, LukitResult};
use crate::paths::LukitPaths;
use crate::plugin::manifest::{validate_plugin_id, PluginManifest};
use crate::sync::{
    delete_plugin_sync_data, max_plugin_sync_bytes, plugin_sync_used_bytes, read_plugin_sync_data,
    write_plugin_sync_data,
};

const MAX_HTTP_RESPONSE_BYTES: usize = 5 * 1024 * 1024;
const HTTP_TIMEOUT_SECS: u64 = 15;

/// 读取并校验插件已启用
fn load_enabled_manifest(paths: &LukitPaths, plugin_id: &str) -> LukitResult<PluginManifest> {
    validate_plugin_id(plugin_id)?;

    let enabled = load_enabled_plugins(paths)?;
    if !enabled.iter().any(|id| id == plugin_id) {
        return Err(LukitError::PluginNotEnabled(plugin_id.to_string()));
    }

    let manifest_path = paths.plugin_dir(plugin_id).join("manifest.json");
    let raw = fs::read_to_string(&manifest_path)
        .map_err(|_| LukitError::PluginNotEnabled(plugin_id.to_string()))?;
    let manifest: PluginManifest = serde_json::from_str(&raw)?;
    Ok(manifest)
}

/// Rust 侧强校验：验证插件已启用且 manifest.json 中明确声明了对应权限
pub fn verify_plugin_permission(
    paths: &LukitPaths,
    plugin_id: &str,
    required_permission: &str,
) -> LukitResult<PluginManifest> {
    let manifest = load_enabled_manifest(paths, plugin_id)?;

    if !manifest
        .permissions
        .iter()
        .any(|p| p == required_permission)
    {
        return Err(LukitError::PermissionDenied {
            plugin_id: plugin_id.to_string(),
            permission: required_permission.to_string(),
        });
    }

    Ok(manifest)
}

/// 校验插件是否声明了目标域名的 http.fetch 权限（支持 `http.fetch:api.example.com` 或 `http.fetch:*.example.com`）
pub fn is_http_host_allowed(permissions: &[String], host: &str) -> bool {
    let target = host.trim().to_ascii_lowercase();
    if target.is_empty() {
        return false;
    }

    for perm in permissions {
        let Some(pattern_raw) = perm.strip_prefix("http.fetch:") else {
            continue;
        };
        let pattern = pattern_raw.trim().to_ascii_lowercase();
        if pattern.is_empty() {
            continue;
        }
        if pattern == target {
            return true;
        }
        if let Some(suffix) = pattern.strip_prefix("*.") {
            if !suffix.is_empty() && target.ends_with(suffix) && target.len() > suffix.len() {
                let prefix_end = target.len() - suffix.len();
                if target.as_bytes().get(prefix_end - 1) == Some(&b'.') {
                    return true;
                }
            }
        }
    }

    false
}

/// 仅允许安全的外链协议，阻止 file:// / javascript: / cmd: 等危险 URI
pub fn validate_external_url(raw: &str) -> LukitResult<String> {
    let trimmed = raw.trim();
    let parsed = reqwest::Url::parse(trimmed)
        .map_err(|e| LukitError::InvalidPluginAction(format!("无效 URL：{e}")))?;
    match parsed.scheme() {
        "http" | "https" | "mailto" => Ok(parsed.to_string()),
        scheme => Err(LukitError::InvalidPluginAction(format!(
            "禁止打开不安全的协议：{scheme}"
        ))),
    }
}

/// 将 RGBA 像素数组编码为 PNG Base64 字符串
pub fn rgba_to_png_base64(width: u32, height: u32, rgba: &[u8]) -> LukitResult<String> {
    let mut png_bytes = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut png_bytes, width, height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder
            .write_header()
            .map_err(|e| LukitError::Clipboard(format!("PNG 编码头失败：{e}")))?;
        writer
            .write_image_data(rgba)
            .map_err(|e| LukitError::Clipboard(format!("PNG 编码数据失败：{e}")))?;
    }
    Ok(BASE64_STANDARD.encode(&png_bytes))
}

/// 剥离可选的 data:image/png;base64, 前缀并解码 PNG 为 RGBA 像素
pub fn decode_image_base64_to_rgba(raw: &str) -> LukitResult<(u32, u32, Vec<u8>)> {
    let b64 = raw
        .trim()
        .strip_prefix("data:image/png;base64,")
        .or_else(|| raw.trim().split_once(";base64,").map(|(_, rest)| rest))
        .unwrap_or_else(|| raw.trim());
    let bytes = BASE64_STANDARD
        .decode(b64)
        .map_err(|e| LukitError::InvalidPluginAction(format!("图片 Base64 解码失败：{e}")))?;

    let decoder = png::Decoder::new(Cursor::new(bytes));
    let mut reader = decoder
        .read_info()
        .map_err(|e| LukitError::InvalidPluginAction(format!("仅支持 PNG 格式图片：{e}")))?;
    let buf_size = reader
        .output_buffer_size()
        .ok_or_else(|| LukitError::InvalidPluginAction("无法计算 PNG 解码缓冲区大小".into()))?;
    let mut buf = vec![0; buf_size];
    let info = reader
        .next_frame(&mut buf)
        .map_err(|e| LukitError::InvalidPluginAction(format!("PNG 帧解码失败：{e}")))?;
    let slice = &buf[..info.buffer_size()];

    let rgba = match info.color_type {
        png::ColorType::Rgba => slice.to_vec(),
        png::ColorType::Rgb => {
            let mut out = Vec::with_capacity((info.width * info.height * 4) as usize);
            for chunk in slice.chunks_exact(3) {
                out.extend_from_slice(&[chunk[0], chunk[1], chunk[2], 255]);
            }
            out
        }
        png::ColorType::GrayscaleAlpha => {
            let mut out = Vec::with_capacity((info.width * info.height * 4) as usize);
            for chunk in slice.chunks_exact(2) {
                out.extend_from_slice(&[chunk[0], chunk[0], chunk[0], chunk[1]]);
            }
            out
        }
        png::ColorType::Grayscale => {
            let mut out = Vec::with_capacity((info.width * info.height * 4) as usize);
            for &g in slice {
                out.extend_from_slice(&[g, g, g, 255]);
            }
            out
        }
        other => {
            return Err(LukitError::InvalidPluginAction(format!(
                "暂不支持的 PNG 色彩模式：{other:?}"
            )));
        }
    };

    Ok((info.width, info.height, rgba))
}

fn strip_base64_prefix(raw: &str) -> &str {
    let trimmed = raw.trim();
    if let Some((_, rest)) = trimmed.split_once(";base64,") {
        rest
    } else {
        trimmed
    }
}

fn write_bytes_atomic(path: &Path, bytes: &[u8]) -> LukitResult<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("lukit.tmp");
    fs::write(&tmp, bytes)?;
    fs::rename(&tmp, path)?;
    Ok(())
}

fn open_external_url(url: &str) -> LukitResult<()> {
    #[cfg(target_os = "windows")]
    {
        Command::new("rundll32")
            .args(["url.dll,FileProtocolHandler", url])
            .spawn()?;
        return Ok(());
    }
    #[cfg(target_os = "macos")]
    {
        Command::new("open").arg(url).spawn()?;
        return Ok(());
    }
    #[cfg(target_os = "linux")]
    {
        Command::new("xdg-open").arg(url).spawn()?;
        return Ok(());
    }
    #[allow(unreachable_code)]
    Err(LukitError::InvalidPluginAction("当前平台不支持打开外链".into()))
}

fn reveal_in_explorer(path: &Path) -> LukitResult<()> {
    if !path.exists() {
        return Err(LukitError::InvalidPluginAction(format!(
            "路径不存在：{}",
            path.display()
        )));
    }
    #[cfg(target_os = "windows")]
    {
        let p_str = path.to_string_lossy().to_string();
        Command::new("explorer")
            .arg(format!("/select,{p_str}"))
            .spawn()?;
        return Ok(());
    }
    #[cfg(target_os = "macos")]
    {
        Command::new("open").args(["-R"]).arg(path).spawn()?;
        return Ok(());
    }
    #[cfg(target_os = "linux")]
    {
        let dir = path.parent().unwrap_or(path);
        Command::new("xdg-open").arg(dir).spawn()?;
        return Ok(());
    }
    #[allow(unreachable_code)]
    Err(LukitError::InvalidPluginAction(
        "当前平台不支持在文件管理器中定位".into(),
    ))
}

#[derive(Debug, Default)]
struct FileDialogFilter {
    name: String,
    extensions: Vec<String>,
}

fn parse_filters(payload: &Value) -> Vec<FileDialogFilter> {
    let Some(arr) = payload.get("filters").and_then(|v| v.as_array()) else {
        return Vec::new();
    };
    arr.iter()
        .filter_map(|item| {
            let name = item.get("name")?.as_str()?.trim().to_string();
            let extensions: Vec<String> = item
                .get("extensions")?
                .as_array()?
                .iter()
                .filter_map(|v| v.as_str().map(|s| s.trim().trim_start_matches('.').to_string()))
                .filter(|s| !s.is_empty())
                .collect();
            if name.is_empty() || extensions.is_empty() {
                None
            } else {
                Some(FileDialogFilter { name, extensions })
            }
        })
        .collect()
}

#[cfg(target_os = "windows")]
fn to_wide_null(s: &str) -> Vec<u16> {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    OsStr::new(s).encode_wide().chain(std::iter::once(0)).collect()
}

#[cfg(target_os = "windows")]
fn build_win_filter(filters: &[FileDialogFilter]) -> Vec<u16> {
    let mut out = String::new();
    for f in filters {
        let exts = f
            .extensions
            .iter()
            .map(|e| format!("*.{e}"))
            .collect::<Vec<_>>()
            .join(";");
        out.push_str(&format!("{} ({})\0{}\0", f.name, exts, exts));
    }
    if out.is_empty() {
        out.push_str("All Files (*.*)\0*.*\0");
    }
    out.push('\0');
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    OsStr::new(&out).encode_wide().collect()
}

#[cfg(target_os = "windows")]
fn pick_open_file(title: Option<&str>, filters: &[FileDialogFilter]) -> LukitResult<Option<PathBuf>> {
    use windows_sys::Win32::UI::Controls::Dialogs::{
        GetOpenFileNameW, OFN_FILEMUSTEXIST, OFN_NOCHANGEDIR, OFN_PATHMUSTEXIST, OPENFILENAMEW,
    };

    let mut buffer = vec![0u16; 32768];
    let filter_w = build_win_filter(filters);
    let title_w = title.map(to_wide_null);

    let mut ofn: OPENFILENAMEW = unsafe { std::mem::zeroed() };
    ofn.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
    ofn.lpstrFilter = filter_w.as_ptr();
    ofn.lpstrFile = buffer.as_mut_ptr();
    ofn.nMaxFile = buffer.len() as u32;
    ofn.lpstrTitle = title_w.as_ref().map_or(std::ptr::null(), |v| v.as_ptr());
    ofn.Flags = OFN_PATHMUSTEXIST | OFN_FILEMUSTEXIST | OFN_NOCHANGEDIR;

    let ok = unsafe { GetOpenFileNameW(&mut ofn) };
    if ok == 0 {
        return Ok(None);
    }
    let len = buffer.iter().position(|&c| c == 0).unwrap_or(buffer.len());
    let path_str = String::from_utf16_lossy(&buffer[..len]);
    if path_str.is_empty() {
        Ok(None)
    } else {
        Ok(Some(PathBuf::from(path_str)))
    }
}

#[cfg(target_os = "windows")]
fn pick_save_file(
    title: Option<&str>,
    default_name: Option<&str>,
    filters: &[FileDialogFilter],
) -> LukitResult<Option<PathBuf>> {
    use windows_sys::Win32::UI::Controls::Dialogs::{
        GetSaveFileNameW, OFN_NOCHANGEDIR, OFN_OVERWRITEPROMPT, OFN_PATHMUSTEXIST, OPENFILENAMEW,
    };

    let mut buffer = vec![0u16; 32768];
    if let Some(name) = default_name {
        let name_w = to_wide_null(name);
        let copy_len = name_w.len().min(buffer.len() - 1);
        buffer[..copy_len].copy_from_slice(&name_w[..copy_len]);
    }
    let filter_w = build_win_filter(filters);
    let title_w = title.map(to_wide_null);
    let def_ext_w = filters
        .first()
        .and_then(|f| f.extensions.first())
        .map(|e| to_wide_null(e));

    let mut ofn: OPENFILENAMEW = unsafe { std::mem::zeroed() };
    ofn.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
    ofn.lpstrFilter = filter_w.as_ptr();
    ofn.lpstrFile = buffer.as_mut_ptr();
    ofn.nMaxFile = buffer.len() as u32;
    ofn.lpstrTitle = title_w.as_ref().map_or(std::ptr::null(), |v| v.as_ptr());
    ofn.lpstrDefExt = def_ext_w.as_ref().map_or(std::ptr::null(), |v| v.as_ptr());
    ofn.Flags = OFN_PATHMUSTEXIST | OFN_OVERWRITEPROMPT | OFN_NOCHANGEDIR;

    let ok = unsafe { GetSaveFileNameW(&mut ofn) };
    if ok == 0 {
        return Ok(None);
    }
    let len = buffer.iter().position(|&c| c == 0).unwrap_or(buffer.len());
    let path_str = String::from_utf16_lossy(&buffer[..len]);
    if path_str.is_empty() {
        Ok(None)
    } else {
        Ok(Some(PathBuf::from(path_str)))
    }
}

#[cfg(target_os = "macos")]
fn pick_open_file(title: Option<&str>, _filters: &[FileDialogFilter]) -> LukitResult<Option<PathBuf>> {
    let prompt = title.unwrap_or("选择文件").replace('"', "\\\"");
    let script = format!(r#"POSIX path of (choose file with prompt "{prompt}")"#);
    let out = Command::new("osascript").args(["-e", &script]).output()?;
    if !out.status.success() {
        return Ok(None);
    }
    let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
    Ok(if s.is_empty() { None } else { Some(PathBuf::from(s)) })
}

#[cfg(target_os = "macos")]
fn pick_save_file(
    title: Option<&str>,
    default_name: Option<&str>,
    _filters: &[FileDialogFilter],
) -> LukitResult<Option<PathBuf>> {
    let prompt = title.unwrap_or("保存文件").replace('"', "\\\"");
    let def = default_name.unwrap_or("output").replace('"', "\\\"");
    let script = format!(
        r#"POSIX path of (choose file name with prompt "{prompt}" default name "{def}")"#
    );
    let out = Command::new("osascript").args(["-e", &script]).output()?;
    if !out.status.success() {
        return Ok(None);
    }
    let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
    Ok(if s.is_empty() { None } else { Some(PathBuf::from(s)) })
}

#[cfg(target_os = "linux")]
fn pick_open_file(title: Option<&str>, filters: &[FileDialogFilter]) -> LukitResult<Option<PathBuf>> {
    let mut cmd = Command::new("zenity");
    cmd.arg("--file-selection");
    if let Some(t) = title {
        cmd.arg(format!("--title={t}"));
    }
    for f in filters {
        let pats = f
            .extensions
            .iter()
            .map(|e| format!("*.{e}"))
            .collect::<Vec<_>>()
            .join(" ");
        cmd.arg(format!("--file-filter={} | {}", f.name, pats));
    }
    let out = cmd.output().map_err(|_| {
        LukitError::InvalidPluginAction("Linux 文件选择框需要安装 zenity".into())
    })?;
    if !out.status.success() {
        return Ok(None);
    }
    let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
    Ok(if s.is_empty() { None } else { Some(PathBuf::from(s)) })
}

#[cfg(target_os = "linux")]
fn pick_save_file(
    title: Option<&str>,
    default_name: Option<&str>,
    filters: &[FileDialogFilter],
) -> LukitResult<Option<PathBuf>> {
    let mut cmd = Command::new("zenity");
    cmd.args(["--file-selection", "--save", "--confirm-overwrite"]);
    if let Some(t) = title {
        cmd.arg(format!("--title={t}"));
    }
    if let Some(name) = default_name {
        cmd.arg(format!("--filename={name}"));
    }
    for f in filters {
        let pats = f
            .extensions
            .iter()
            .map(|e| format!("*.{e}"))
            .collect::<Vec<_>>()
            .join(" ");
        cmd.arg(format!("--file-filter={} | {}", f.name, pats));
    }
    let out = cmd.output().map_err(|_| {
        LukitError::InvalidPluginAction("Linux 文件保存框需要安装 zenity".into())
    })?;
    if !out.status.success() {
        return Ok(None);
    }
    let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
    Ok(if s.is_empty() { None } else { Some(PathBuf::from(s)) })
}

/// 异步统一入口：在同步网关基础上支持受域名白名单约束的 `http.fetch`
pub async fn dispatch_plugin_action_async(
    paths: &LukitPaths,
    plugin_id: &str,
    action: &str,
    payload: Value,
) -> LukitResult<Value> {
    if action == "http.fetch" {
        return handle_http_fetch(paths, plugin_id, payload).await;
    }
    dispatch_plugin_action(paths, plugin_id, action, payload)
}

async fn handle_http_fetch(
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

    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(timeout_secs))
        .build()
        .map_err(LukitError::Network)?;

    let mut req = client.request(method, parsed);

    if let Some(hdr_obj) = payload.get("headers").and_then(|v| v.as_object()) {
        let mut headers = HeaderMap::new();
        for (k, v) in hdr_obj {
            if let (Ok(name), Some(val_str)) = (HeaderName::from_bytes(k.as_bytes()), v.as_str()) {
                if let Ok(val) = HeaderValue::from_str(val_str) {
                    headers.insert(name, val);
                }
            }
        }
        req = req.headers(headers);
    }

    if let Some(body) = payload.get("body") {
        if let Some(s) = body.as_str() {
            req = req.body(s.to_string());
        } else if !body.is_null() {
            req = req.json(body);
        }
    }

    let resp = req
        .send()
        .await
        .map_err(LukitError::Network)?;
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

    let bytes = resp
        .bytes()
        .await
        .map_err(LukitError::Network)?;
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

/// 统一的高危 IPC 权限网关分发入口（同步能力）
pub fn dispatch_plugin_action(
    paths: &LukitPaths,
    plugin_id: &str,
    action: &str,
    payload: Value,
) -> LukitResult<Value> {
    match action {
        "clipboard.read" => {
            verify_plugin_permission(paths, plugin_id, "clipboard.read")?;
            let mut clipboard =
                arboard::Clipboard::new().map_err(|e| LukitError::Clipboard(e.to_string()))?;
            let text = clipboard
                .get_text()
                .map_err(|e| LukitError::Clipboard(e.to_string()))?;
            Ok(json!({ "text": text }))
        }
        "clipboard.write" => {
            verify_plugin_permission(paths, plugin_id, "clipboard.write")?;
            let text = payload
                .get("text")
                .and_then(|v| v.as_str())
                .ok_or_else(|| {
                    LukitError::InvalidPluginAction("clipboard.write 缺少字符串参数 text".into())
                })?;
            let mut clipboard =
                arboard::Clipboard::new().map_err(|e| LukitError::Clipboard(e.to_string()))?;
            clipboard
                .set_text(text.to_string())
                .map_err(|e| LukitError::Clipboard(e.to_string()))?;
            Ok(json!({ "ok": true }))
        }
        "clipboard.readImage" => {
            verify_plugin_permission(paths, plugin_id, "clipboard.readImage")?;
            let mut clipboard =
                arboard::Clipboard::new().map_err(|e| LukitError::Clipboard(e.to_string()))?;
            let img = clipboard
                .get_image()
                .map_err(|e| LukitError::Clipboard(format!("剪贴板中无可用图片：{e}")))?;
            let base64 = rgba_to_png_base64(img.width as u32, img.height as u32, &img.bytes)?;
            Ok(json!({
                "width": img.width,
                "height": img.height,
                "base64": base64,
                "dataUrl": format!("data:image/png;base64,{base64}"),
            }))
        }
        "clipboard.writeImage" => {
            verify_plugin_permission(paths, plugin_id, "clipboard.writeImage")?;
            let raw = payload
                .get("dataUrl")
                .or_else(|| payload.get("base64"))
                .and_then(|v| v.as_str())
                .ok_or_else(|| {
                    LukitError::InvalidPluginAction(
                        "clipboard.writeImage 缺少 base64 或 dataUrl 参数".into(),
                    )
                })?;
            let (width, height, rgba) = decode_image_base64_to_rgba(raw)?;
            let mut clipboard =
                arboard::Clipboard::new().map_err(|e| LukitError::Clipboard(e.to_string()))?;
            clipboard
                .set_image(arboard::ImageData {
                    width: width as usize,
                    height: height as usize,
                    bytes: Cow::Owned(rgba),
                })
                .map_err(|e| LukitError::Clipboard(e.to_string()))?;
            Ok(json!({ "ok": true, "width": width, "height": height }))
        }
        "dialog.openFile" => {
            verify_plugin_permission(paths, plugin_id, "dialog.openFile")?;
            let title = payload.get("title").and_then(|v| v.as_str());
            let filters = parse_filters(&payload);
            let read_as = payload.get("readAs").and_then(|v| v.as_str());
            let Some(path) = pick_open_file(title, &filters)? else {
                return Ok(json!({ "canceled": true }));
            };
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default();
            let path_str = path.to_string_lossy().to_string();
            let size = fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
            let mut res = json!({
                "canceled": false,
                "path": path_str,
                "name": name,
                "size": size,
            });
            if let Some(mode) = read_as {
                if size > 20 * 1024 * 1024 {
                    return Err(LukitError::InvalidPluginAction(
                        "通过 dialog.openFile 读取的文件不能超过 20 MB".into(),
                    ));
                }
                let bytes = fs::read(&path)?;
                if mode == "base64" {
                    res["base64"] = Value::String(BASE64_STANDARD.encode(&bytes));
                } else if mode == "text" {
                    res["text"] = Value::String(String::from_utf8_lossy(&bytes).to_string());
                }
            }
            Ok(res)
        }
        "dialog.saveFile" => {
            verify_plugin_permission(paths, plugin_id, "dialog.saveFile")?;
            let title = payload.get("title").and_then(|v| v.as_str());
            let default_name = payload.get("defaultName").and_then(|v| v.as_str());
            let filters = parse_filters(&payload);
            let Some(path) = pick_save_file(title, default_name, &filters)? else {
                return Ok(json!({ "canceled": true }));
            };
            let mut written_bytes: usize = 0;
            if let Some(b64_raw) = payload
                .get("base64")
                .or_else(|| payload.get("dataUrl"))
                .and_then(|v| v.as_str())
            {
                let bytes = BASE64_STANDARD
                    .decode(strip_base64_prefix(b64_raw))
                    .map_err(|e| LukitError::InvalidPluginAction(format!("Base64 解码失败：{e}")))?;
                write_bytes_atomic(&path, &bytes)?;
                written_bytes = bytes.len();
            } else if let Some(text) = payload.get("text").and_then(|v| v.as_str()) {
                let bytes = text.as_bytes();
                write_bytes_atomic(&path, bytes)?;
                written_bytes = bytes.len();
            }
            Ok(json!({
                "canceled": false,
                "path": path.to_string_lossy(),
                "bytesWritten": written_bytes,
            }))
        }
        "shell.openExternal" => {
            verify_plugin_permission(paths, plugin_id, "shell.openExternal")?;
            let url = payload
                .get("url")
                .and_then(|v| v.as_str())
                .ok_or_else(|| {
                    LukitError::InvalidPluginAction("shell.openExternal 缺少字符串参数 url".into())
                })?;
            let safe_url = validate_external_url(url)?;
            open_external_url(&safe_url)?;
            Ok(json!({ "ok": true }))
        }
        "shell.revealInExplorer" => {
            verify_plugin_permission(paths, plugin_id, "shell.revealInExplorer")?;
            let path_str = payload
                .get("path")
                .and_then(|v| v.as_str())
                .filter(|s| !s.trim().is_empty())
                .ok_or_else(|| {
                    LukitError::InvalidPluginAction(
                        "shell.revealInExplorer 缺少字符串参数 path".into(),
                    )
                })?;
            reveal_in_explorer(Path::new(path_str))?;
            Ok(json!({ "ok": true }))
        }
        // 仅本地持久化配置（不参与 WebDAV 同步）
        "fs.read" => {
            verify_plugin_permission(paths, plugin_id, "fs.read")?;
            let data_path = paths.plugin_dir(plugin_id).join("data.json");
            if !data_path.exists() {
                return Ok(json!({}));
            }
            let raw = fs::read_to_string(&data_path)?;
            let parsed: Value = serde_json::from_str(&raw)?;
            Ok(parsed)
        }
        "fs.write" => {
            verify_plugin_permission(paths, plugin_id, "fs.write")?;
            let data = payload.get("data").cloned().ok_or_else(|| {
                LukitError::InvalidPluginAction("fs.write 缺少参数 data".into())
            })?;
            let data_path = paths.plugin_dir(plugin_id).join("data.json");
            write_json_atomic(&data_path, &data)?;
            Ok(json!({ "ok": true }))
        }
        // 可同步配置 API（随 WebDAV 同步，受单插件最大数据量限制；系统自动处理隐私字段加解密）
        "sync.read" => {
            verify_plugin_permission(paths, plugin_id, "sync.read")?;
            let mut data = read_plugin_sync_data(paths, plugin_id)?;
            let cfg = load_config(paths);
            if cfg.webdav.encrypt_enabled {
                decrypt_secrets_in_value(paths, &mut data)?;
            }
            Ok(data)
        }
        "sync.write" => {
            verify_plugin_permission(paths, plugin_id, "sync.write")?;
            let mut data = payload.get("data").cloned().ok_or_else(|| {
                LukitError::InvalidPluginAction("sync.write 缺少参数 data".into())
            })?;
            let secret_fields: Vec<String> = payload
                .get("secretFields")
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|v| v.as_str().map(String::from))
                        .collect()
                })
                .unwrap_or_default();
            let cfg = load_config(paths);
            encrypt_marked_secrets_in_value(
                paths,
                &mut data,
                &secret_fields,
                cfg.webdav.encrypt_enabled,
            )?;
            let max_bytes = max_plugin_sync_bytes(&cfg);
            let size_bytes = write_plugin_sync_data(paths, plugin_id, &data, max_bytes)?;
            Ok(json!({
                "ok": true,
                "sizeBytes": size_bytes,
                "maxBytes": max_bytes,
                "encrypted": cfg.webdav.encrypt_enabled,
            }))
        }
        "sync.delete" => {
            verify_plugin_permission(paths, plugin_id, "sync.write")?;
            delete_plugin_sync_data(paths, plugin_id)?;
            Ok(json!({ "ok": true }))
        }
        "sync.quota" => {
            if verify_plugin_permission(paths, plugin_id, "sync.read").is_err() {
                verify_plugin_permission(paths, plugin_id, "sync.write")?;
            }
            let cfg = load_config(paths);
            let max_bytes = max_plugin_sync_bytes(&cfg);
            let used_bytes = plugin_sync_used_bytes(paths, plugin_id)?;
            Ok(json!({
                "usedBytes": used_bytes,
                "maxBytes": max_bytes,
            }))
        }
        // 统一隐私信息加解密入口（与主程序共用 AES-256-GCM 主密钥）
        "crypto.encrypt" => {
            verify_plugin_permission(paths, plugin_id, "crypto")?;
            let plaintext = payload
                .get("plaintext")
                .and_then(|v| v.as_str())
                .ok_or_else(|| {
                    LukitError::InvalidPluginAction("crypto.encrypt 缺少字符串参数 plaintext".into())
                })?;
            let ciphertext = encrypt_secret(paths, plaintext)?;
            Ok(json!({ "ciphertext": ciphertext }))
        }
        "crypto.decrypt" => {
            verify_plugin_permission(paths, plugin_id, "crypto")?;
            let ciphertext = payload
                .get("ciphertext")
                .and_then(|v| v.as_str())
                .ok_or_else(|| {
                    LukitError::InvalidPluginAction("crypto.decrypt 缺少字符串参数 ciphertext".into())
                })?;
            let plaintext = decrypt_secret(paths, ciphertext)?;
            Ok(json!({ "plaintext": plaintext }))
        }
        "shell.exec" => {
            verify_plugin_permission(paths, plugin_id, "shell.exec")?;
            let command = payload
                .get("command")
                .and_then(|v| v.as_str())
                .filter(|s| !s.trim().is_empty())
                .ok_or_else(|| {
                    LukitError::InvalidPluginAction("shell.exec 缺少参数 command".into())
                })?;
            let args: Vec<String> = payload
                .get("args")
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|v| v.as_str().map(String::from))
                        .collect()
                })
                .unwrap_or_default();
            let output = Command::new(command).args(&args).output()?;
            Ok(json!({
                "status": output.status.code(),
                "stdout": String::from_utf8_lossy(&output.stdout),
                "stderr": String::from_utf8_lossy(&output.stderr),
            }))
        }
        other => Err(LukitError::InvalidPluginAction(other.to_string())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::ensure_default_files;
    use crate::plugin::builtin::{ensure_builtin_plugins, BUILTIN_JSON_FORMATTER_ID};

    #[test]
    fn test_permission_gateway_allows_and_denies() {
        let tmp = std::env::temp_dir().join(format!("lukit_gw_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        let paths = LukitPaths::from_root(tmp.clone());

        ensure_default_files(&paths).expect("defaults");
        ensure_builtin_plugins(&paths).expect("builtin");

        assert!(
            verify_plugin_permission(&paths, BUILTIN_JSON_FORMATTER_ID, "clipboard.read").is_ok()
        );
        let denied = dispatch_plugin_action(
            &paths,
            BUILTIN_JSON_FORMATTER_ID,
            "shell.exec",
            json!({"command": "echo", "args": ["hi"]}),
        );
        assert!(matches!(denied, Err(LukitError::PermissionDenied { .. })));

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn test_plugin_private_data_read_write() {
        let tmp = std::env::temp_dir().join(format!("lukit_fs_gw_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        let paths = LukitPaths::from_root(tmp.clone());

        ensure_default_files(&paths).expect("defaults");
        ensure_builtin_plugins(&paths).expect("builtin");

        dispatch_plugin_action(
            &paths,
            BUILTIN_JSON_FORMATTER_ID,
            "fs.write",
            json!({ "data": { "indent": 4 } }),
        )
        .expect("write data.json");

        let read_back = dispatch_plugin_action(
            &paths,
            BUILTIN_JSON_FORMATTER_ID,
            "fs.read",
            json!({}),
        )
        .expect("read data.json");
        assert_eq!(read_back.get("indent").and_then(|v| v.as_u64()), Some(4));

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn test_http_domain_allowlist() {
        let perms = vec![
            "http.fetch:api.deepl.com".to_string(),
            "http.fetch:*.github.com".to_string(),
        ];
        assert!(is_http_host_allowed(&perms, "api.deepl.com"));
        assert!(is_http_host_allowed(&perms, "API.DEEPL.COM"));
        assert!(is_http_host_allowed(&perms, "raw.github.com"));
        assert!(is_http_host_allowed(&perms, "api.github.com"));
        assert!(!is_http_host_allowed(&perms, "github.com"));
        assert!(!is_http_host_allowed(&perms, "evilgithub.com"));
        assert!(!is_http_host_allowed(&perms, "evil.com"));
    }

    #[test]
    fn test_validate_external_url() {
        assert!(validate_external_url("https://github.com/taolito/lukit").is_ok());
        assert!(validate_external_url("http://example.com").is_ok());
        assert!(validate_external_url("mailto:test@example.com").is_ok());
        assert!(validate_external_url("file:///etc/passwd").is_err());
        assert!(validate_external_url("javascript:alert(1)").is_err());
    }

    #[test]
    fn test_png_base64_rgba_roundtrip() {
        let rgba = vec![
            255, 0, 0, 255, // red
            0, 255, 0, 255, // green
            0, 0, 255, 255, // blue
            255, 255, 255, 128, // semi-transparent white
        ];
        let b64 = rgba_to_png_base64(2, 2, &rgba).expect("encode");
        let (w, h, decoded) =
            decode_image_base64_to_rgba(&format!("data:image/png;base64,{b64}")).expect("decode");
        assert_eq!((w, h), (2, 2));
        assert_eq!(decoded, rgba);
    }
}
