use std::borrow::Cow;
use std::fs;
use std::io::{Cursor, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;
#[cfg(any(target_os = "macos", target_os = "linux"))]
use std::time::{SystemTime, UNIX_EPOCH};

use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use base64::Engine;
use reqwest::header::{HeaderMap, HeaderName, HeaderValue};
use reqwest::Method;
use serde_json::{json, Map, Value};
use tauri::{AppHandle, Manager};

use crate::clipboard_history::ClipboardHistoryStore;
use crate::config::{load_config, write_json_atomic};
use crate::plugin::cache::get_enabled_manifest_cached;
use crate::crypto::{
    decrypt_secret, decrypt_secrets_in_value, encrypt_marked_secrets_in_value, encrypt_secret,
};
use crate::error::{LukitError, LukitResult};
use crate::paths::LukitPaths;
use crate::plugin::manifest::PluginManifest;
use crate::secrets;
use crate::sync::{
    delete_plugin_sync_data, max_plugin_sync_bytes, plugin_sync_used_bytes, read_plugin_sync_data,
    write_plugin_sync_data,
};
use crate::window;

const MAX_HTTP_RESPONSE_BYTES: usize = 5 * 1024 * 1024;
const HTTP_TIMEOUT_SECS: u64 = 15;
const MAX_BLOB_BYTES: usize = 10 * 1024 * 1024;
const MAX_PLUGIN_BLOBS_TOTAL_BYTES: usize = 50 * 1024 * 1024;

/// 读取并校验插件已启用（优先命中进程内存缓存）
fn load_enabled_manifest(paths: &LukitPaths, plugin_id: &str) -> LukitResult<PluginManifest> {
    get_enabled_manifest_cached(paths, plugin_id)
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

/// 严格校验插件二进制存储 key，杜绝目录穿越
pub fn validate_blob_key(key: &str) -> LukitResult<()> {
    let valid = !key.is_empty()
        && key.len() <= 96
        && !key.starts_with('.')
        && !key.contains("..")
        && key
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.');
    if !valid {
        return Err(LukitError::InvalidPluginAction(format!(
            "非法的二进制存储键名：{key}"
        )));
    }
    Ok(())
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

/// 将 RGBA 像素数组直接编码为 PNG 字节（避免不必要 Base64 往返）
pub fn rgba_to_png_bytes(width: u32, height: u32, rgba: &[u8]) -> LukitResult<Vec<u8>> {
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
    Ok(png_bytes)
}

/// 将 RGBA 像素数组编码为 PNG Base64 字符串
pub fn rgba_to_png_base64(width: u32, height: u32, rgba: &[u8]) -> LukitResult<String> {
    let png_bytes = rgba_to_png_bytes(width, height, rgba)?;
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
    decode_png_bytes_to_rgba(&bytes)
}

pub fn decode_png_bytes_to_rgba(bytes: &[u8]) -> LukitResult<(u32, u32, Vec<u8>)> {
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

/// 同步切回主 UI 线程关闭插件窗并隐藏主启动器，杜绝 Tokio 工作线程直接调用 Win32 ShowWindow/hide 与消息循环竞态
fn hide_windows_on_main_thread_sync(app: &AppHandle, plugin_id: Option<&str>) {
    let (tx, rx) = std::sync::mpsc::sync_channel::<()>(1);
    let app_for_main = app.clone();
    let pid_owned = plugin_id.map(str::to_string);
    if app
        .run_on_main_thread(move || {
            if let Some(pid) = pid_owned.as_deref() {
                let _ = window::close_plugin_windows(&app_for_main, pid, None);
            }
            let _ = window::hide_launcher(&app_for_main);
            let _ = tx.send(());
        })
        .is_ok()
    {
        let _ = rx.recv_timeout(Duration::from_millis(300));
    } else {
        if let Some(pid) = plugin_id {
            let _ = window::close_plugin_windows(app, pid, None);
        }
        let _ = window::hide_launcher(app);
    }
}

/// 同步切回主 UI 线程归还系统前景焦点给上一个外部输入框（用于钉住窗口下的保窗粘贴）
fn restore_external_foreground_on_main_thread_sync(app: &AppHandle) -> bool {
    let (tx, rx) = std::sync::mpsc::sync_channel::<bool>(1);
    if app
        .run_on_main_thread(move || {
            let ok = window::restore_external_foreground_window();
            let _ = tx.send(ok);
        })
        .is_ok()
    {
        rx.recv_timeout(Duration::from_millis(300)).unwrap_or(false)
    } else {
        window::restore_external_foreground_window()
    }
}

/// 跨平台模拟系统粘贴按键（Ctrl+V / Cmd+V）
fn simulate_paste() -> LukitResult<()> {
    #[cfg(target_os = "windows")]
    {
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
            SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, VK_CONTROL,
            VK_V,
        };

        let make_key = |vk: u16, flags: u32| INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: vk,
                    wScan: 0,
                    dwFlags: flags,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        };

        let inputs = [
            make_key(VK_CONTROL, 0),
            make_key(VK_V, 0),
            make_key(VK_V, KEYEVENTF_KEYUP),
            make_key(VK_CONTROL, KEYEVENTF_KEYUP),
        ];
        let sent = unsafe {
            SendInput(
                inputs.len() as u32,
                inputs.as_ptr(),
                std::mem::size_of::<INPUT>() as i32,
            )
        };
        if sent != inputs.len() as u32 {
            return Err(LukitError::InvalidPluginAction(
                "模拟粘贴按键发送未完整执行".into(),
            ));
        }
        return Ok(());
    }

    #[cfg(target_os = "macos")]
    {
        let status = Command::new("osascript")
            .args([
                "-e",
                r#"tell application "System Events" to keystroke "v" using command down"#,
            ])
            .status()?;
        if !status.success() {
            return Err(LukitError::InvalidPluginAction(
                "macOS 模拟粘贴失败，请检查辅助功能权限".into(),
            ));
        }
        return Ok(());
    }

    #[cfg(target_os = "linux")]
    {
        let status = Command::new("xdotool")
            .args(["key", "--clearmodifiers", "ctrl+v"])
            .status()
            .map_err(|_| {
                LukitError::InvalidPluginAction("Linux 自动粘贴需要安装 xdotool".into())
            })?;
        if !status.success() {
            return Err(LukitError::InvalidPluginAction("xdotool 粘贴执行失败".into()));
        }
        return Ok(());
    }

    #[allow(unreachable_code)]
    Err(LukitError::InvalidPluginAction(
        "当前平台不支持模拟粘贴".into(),
    ))
}

#[cfg_attr(target_os = "linux", allow(dead_code))]
#[derive(Debug, Clone, Copy)]
struct CaptureRegion {
    x: i32,
    y: i32,
    width: u32,
    height: u32,
}

fn parse_capture_region(payload: &Value) -> Option<CaptureRegion> {
    let reg = payload.get("region")?.as_object()?;
    let x = reg.get("x")?.as_i64()? as i32;
    let y = reg.get("y")?.as_i64()? as i32;
    let width = reg.get("width")?.as_u64()? as u32;
    let height = reg.get("height")?.as_u64()? as u32;
    if width == 0 || height == 0 {
        return None;
    }
    Some(CaptureRegion {
        x,
        y,
        width,
        height,
    })
}

/// 跨平台屏幕截图（返回 width, height, PNG Base64）
fn capture_screen_png(
    region: Option<CaptureRegion>,
    _interactive: bool,
) -> LukitResult<(u32, u32, String)> {
    #[cfg(target_os = "windows")]
    {
        use windows_sys::Win32::Graphics::Gdi::{
            BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject, GetDC,
            GetDIBits, ReleaseDC, SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
            DIB_RGB_COLORS, SRCCOPY,
        };
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            GetSystemMetrics, SM_CXSCREEN, SM_CYSCREEN,
        };

        let (x, y, width, height) = if let Some(r) = region {
            (r.x, r.y, r.width.min(8192), r.height.min(8192))
        } else {
            let sw = unsafe { GetSystemMetrics(SM_CXSCREEN) }.max(1) as u32;
            let sh = unsafe { GetSystemMetrics(SM_CYSCREEN) }.max(1) as u32;
            (0, 0, sw, sh)
        };

        unsafe {
            let screen_dc = GetDC(std::ptr::null_mut());
            if screen_dc.is_null() {
                return Err(LukitError::InvalidPluginAction("无法获取屏幕 DC".into()));
            }
            let mem_dc = CreateCompatibleDC(screen_dc);
            let bmp = CreateCompatibleBitmap(screen_dc, width as i32, height as i32);
            if mem_dc.is_null() || bmp.is_null() {
                if !bmp.is_null() {
                    DeleteObject(bmp);
                }
                if !mem_dc.is_null() {
                    DeleteDC(mem_dc);
                }
                ReleaseDC(std::ptr::null_mut(), screen_dc);
                return Err(LukitError::InvalidPluginAction("创建截图位图失败".into()));
            }

            let old_obj = SelectObject(mem_dc, bmp);
            let blt_ok = BitBlt(
                mem_dc,
                0,
                0,
                width as i32,
                height as i32,
                screen_dc,
                x,
                y,
                SRCCOPY,
            );

            let mut bmi: BITMAPINFO = std::mem::zeroed();
            bmi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
            bmi.bmiHeader.biWidth = width as i32;
            // 负高度表示自顶向下排列，直接匹配 PNG 扫描行顺序
            bmi.bmiHeader.biHeight = -(height as i32);
            bmi.bmiHeader.biPlanes = 1;
            bmi.bmiHeader.biBitCount = 32;
            bmi.bmiHeader.biCompression = BI_RGB;

            let mut bgra = vec![0u8; (width as usize) * (height as usize) * 4];
            let lines = if blt_ok != 0 {
                GetDIBits(
                    mem_dc,
                    bmp,
                    0,
                    height,
                    bgra.as_mut_ptr() as *mut _,
                    &mut bmi,
                    DIB_RGB_COLORS,
                )
            } else {
                0
            };

            SelectObject(mem_dc, old_obj);
            DeleteObject(bmp);
            DeleteDC(mem_dc);
            ReleaseDC(std::ptr::null_mut(), screen_dc);

            if blt_ok == 0 || lines == 0 {
                return Err(LukitError::InvalidPluginAction("读取屏幕像素数据失败".into()));
            }

            // BGRA -> RGBA
            for px in bgra.chunks_exact_mut(4) {
                px.swap(0, 2);
                px[3] = 255;
            }
            let b64 = rgba_to_png_base64(width, height, &bgra)?;
            return Ok((width, height, b64));
        }
    }

    #[cfg(target_os = "macos")]
    {
        let ts = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0);
        let tmp = std::env::temp_dir().join(format!("lukit_cap_{ts}.png"));
        let mut cmd = Command::new("screencapture");
        cmd.arg("-x");
        if _interactive {
            cmd.arg("-i");
        } else if let Some(r) = region {
            cmd.arg("-R")
                .arg(format!("{},{},{},{}", r.x, r.y, r.width, r.height));
        }
        cmd.arg(&tmp);
        let status = cmd.status()?;
        if !status.success() || !tmp.exists() {
            let _ = fs::remove_file(&tmp);
            return Err(LukitError::InvalidPluginAction("截图已取消或失败".into()));
        }
        let bytes = fs::read(&tmp)?;
        let _ = fs::remove_file(&tmp);
        let b64 = BASE64_STANDARD.encode(&bytes);
        let (w, h, _) = decode_image_base64_to_rgba(&b64)?;
        return Ok((w, h, b64));
    }

    #[cfg(target_os = "linux")]
    {
        let _ = region;
        let ts = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0);
        let tmp = std::env::temp_dir().join(format!("lukit_cap_{ts}.png"));
        let tried = Command::new("grim")
            .arg(&tmp)
            .status()
            .or_else(|_| Command::new("gnome-screenshot").args(["-f"]).arg(&tmp).status())
            .or_else(|_| Command::new("scrot").arg(&tmp).status());
        let ok = tried.map(|s| s.success()).unwrap_or(false);
        if !ok || !tmp.exists() {
            let _ = fs::remove_file(&tmp);
            return Err(LukitError::InvalidPluginAction(
                "Linux 截图需要安装 grim、gnome-screenshot 或 scrot".into(),
            ));
        }
        let bytes = fs::read(&tmp)?;
        let _ = fs::remove_file(&tmp);
        let b64 = BASE64_STANDARD.encode(&bytes);
        let (w, h, _) = decode_image_base64_to_rgba(&b64)?;
        return Ok((w, h, b64));
    }

    #[allow(unreachable_code)]
    Err(LukitError::InvalidPluginAction("当前平台不支持截图".into()))
}

pub(crate) fn open_external_url(url: &str) -> LukitResult<()> {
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
pub(crate) struct FileDialogFilter {
    pub(crate) name: String,
    pub(crate) extensions: Vec<String>,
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
pub(crate) fn pick_open_file(title: Option<&str>, filters: &[FileDialogFilter]) -> LukitResult<Option<PathBuf>> {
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
pub(crate) fn pick_open_file(title: Option<&str>, _filters: &[FileDialogFilter]) -> LukitResult<Option<PathBuf>> {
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
pub(crate) fn pick_open_file(title: Option<&str>, filters: &[FileDialogFilter]) -> LukitResult<Option<PathBuf>> {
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

fn dir_total_bytes(dir: &Path) -> usize {
    let Ok(entries) = fs::read_dir(dir) else {
        return 0;
    };
    entries
        .flatten()
        .filter_map(|e| e.metadata().ok())
        .filter(|m| m.is_file())
        .map(|m| m.len() as usize)
        .sum()
}

/// 异步统一入口：支持网络代理、窗口联动、剪贴板历史及屏幕截图
pub async fn dispatch_plugin_action_async(
    app: &AppHandle,
    paths: &LukitPaths,
    history: &ClipboardHistoryStore,
    plugin_id: &str,
    action: &str,
    payload: Value,
) -> LukitResult<Value> {
    match action {
        "http.fetch" => handle_http_fetch(paths, plugin_id, payload).await,
        "window.open" => {
            let manifest = verify_plugin_permission(paths, plugin_id, "window.create")?;
            let requested_page_id = payload
                .get("pageId")
                .and_then(|v| v.as_str())
                .or_else(|| payload.get("featureCode").and_then(|v| v.as_str()))
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| {
                    LukitError::InvalidPluginAction(
                        "window.open 必须传入已在 manifest.json 的 pages 中声明的 pageId".to_string(),
                    )
                })?;
            let declared_page =
                crate::plugin::manifest::find_declared_window_page(&manifest, requested_page_id)?;
            let declared_spec = declared_page
                .window_mode
                .as_ref()
                .ok_or_else(|| {
                    LukitError::InvalidPluginAction(format!(
                        "独立窗口页面「{requested_page_id}」缺少 windowMode 声明"
                    ))
                })?;
            let mode = payload
                .get("mode")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(declared_spec.mode.as_str());
            let valid_mode = window::validate_window_mode(mode)?;
            if valid_mode == "fullscreen-overlay" {
                verify_plugin_permission(paths, plugin_id, "window.overlay")?;
            }
            let default_entry = declared_page
                .entry
                .clone()
                .or_else(|| declared_spec.entry.clone())
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| {
                    if manifest.entry.ends_with(".html") {
                        manifest.entry.clone()
                    } else {
                        "index.html".to_string()
                    }
                });
            let entry = payload
                .get("entry")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .unwrap_or(default_entry);

            let layout = window::WindowLayoutSpec {
                width: payload.get("width").and_then(|v| v.as_f64()),
                height: payload.get("height").and_then(|v| v.as_f64()),
                width_percent: payload.get("widthPercent").and_then(|v| v.as_f64()),
                height_percent: payload.get("heightPercent").and_then(|v| v.as_f64()),
                anchor: payload
                    .get("anchor")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string),
                x: payload.get("x").and_then(|v| v.as_f64()),
                y: payload.get("y").and_then(|v| v.as_f64()),
                x_percent: payload.get("xPercent").and_then(|v| v.as_f64()),
                y_percent: payload.get("yPercent").and_then(|v| v.as_f64()),
                offset_x: payload.get("offsetX").and_then(|v| v.as_f64()),
                offset_y: payload.get("offsetY").and_then(|v| v.as_f64()),
                margin: payload.get("margin").and_then(|v| v.as_f64()),
            };

            let opts = window::PluginWindowOptions {
                mode: valid_mode.to_string(),
                entry,
                label_suffix: payload
                    .get("label")
                    .and_then(|v| v.as_str())
                    .map(str::to_string),
                feature_code: Some(declared_page.id.clone()),
                title: payload
                    .get("title")
                    .and_then(|v| v.as_str())
                    .map(str::to_string)
                    .or_else(|| Some(manifest.name.clone())),
                layout,
                transparent: payload.get("transparent").and_then(|v| v.as_bool()),
                always_on_top: payload.get("alwaysOnTop").and_then(|v| v.as_bool()),
                hide_on_blur: payload.get("hideOnBlur").and_then(|v| v.as_bool()),
                hide_main_window: payload
                    .get("hideMainWindow")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(true),
                decorations: payload.get("decorations").and_then(|v| v.as_bool()),
                resizable: payload.get("resizable").and_then(|v| v.as_bool()),
                skip_taskbar: payload.get("skipTaskbar").and_then(|v| v.as_bool()),
                reusable: payload.get("reusable").and_then(|v| v.as_bool()),
            };
            // 若调用方未显式传入尺寸/锚点，自动合并该插件保存的运行时布局覆盖（window.setLayout）
            let mut opts = opts;
            let has_explicit_geom = opts.layout.anchor.is_some()
                || opts.layout.width.is_some()
                || opts.layout.width_percent.is_some()
                || opts.layout.height.is_some()
                || opts.layout.height_percent.is_some()
                || opts.layout.x.is_some()
                || opts.layout.y.is_some();
            if !has_explicit_geom {
                let mut merged_spec = declared_spec.clone();
                if let Some(state) = app.try_state::<crate::commands::AppState>() {
                    if let Ok(cfg) = state.config.lock() {
                        let fc_key = crate::config::plugin_window_override_key(
                            plugin_id,
                            opts.feature_code.as_deref(),
                        );
                        if let Some(ov) = cfg
                            .plugin_window_overrides
                            .get(&fc_key)
                            .or_else(|| cfg.plugin_window_overrides.get(plugin_id))
                        {
                            merged_spec = window::merge_plugin_window_spec(&merged_spec, ov);
                        }
                    }
                }
                opts.layout = window::WindowLayoutSpec::from_spec(&merged_spec);
                if opts.hide_on_blur.is_none() {
                    opts.hide_on_blur = merged_spec.hide_on_blur;
                }
                if opts.always_on_top.is_none() {
                    opts.always_on_top = merged_spec.always_on_top;
                }
                if opts.transparent.is_none() {
                    opts.transparent = merged_spec.transparent;
                }
                if opts.reusable.is_none() {
                    opts.reusable = merged_spec.reusable;
                }
            }
            let info = window::open_plugin_window(app, plugin_id, opts)?;
            Ok(serde_json::to_value(info)?)
        }
        "shortcuts.list" => {
            load_enabled_manifest(paths, plugin_id)?;
            let state = app.state::<crate::commands::AppState>();
            let cfg = state.config.lock().map_err(|_| LukitError::StateLock)?;
            let mut items = Vec::new();
            for (target_key, hotkey) in &cfg.plugin_shortcuts {
                let (pid, fc, open_mode) =
                    crate::plugin::manifest::parse_shortcut_target_full(target_key);
                if pid == plugin_id {
                    items.push(json!({
                        "targetKey": target_key,
                        "featureCode": fc,
                        "openMode": open_mode,
                        "hotkey": hotkey,
                    }));
                }
            }
            items.sort_by(|a, b| {
                a.get("targetKey")
                    .and_then(|v| v.as_str())
                    .cmp(&b.get("targetKey").and_then(|v| v.as_str()))
            });
            Ok(json!({ "items": items }))
        }
        "shortcuts.bind" => {
            load_enabled_manifest(paths, plugin_id)?;
            let hotkey = payload
                .get("hotkey")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| {
                    LukitError::InvalidPluginAction("shortcuts.bind 需要提供非空的 hotkey".to_string())
                })?;
            let feature_code = payload
                .get("featureCode")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let open_mode = payload
                .get("openMode")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let state = app.state::<crate::commands::AppState>();
            let (updated, target_key) = crate::commands::bind_plugin_shortcut_internal(
                app,
                &state,
                plugin_id,
                feature_code,
                open_mode,
                Some(hotkey),
            )?;
            let canonical = updated
                .plugin_shortcuts
                .get(&target_key)
                .cloned()
                .unwrap_or_else(|| hotkey.to_string());
            Ok(json!({
                "ok": true,
                "targetKey": target_key,
                "featureCode": feature_code,
                "openMode": crate::plugin::manifest::normalize_shortcut_open_mode(open_mode),
                "hotkey": canonical,
            }))
        }
        "shortcuts.unbind" => {
            load_enabled_manifest(paths, plugin_id)?;
            let (feature_code, open_mode) = if let Some(raw_target) = payload
                .get("targetKey")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                let (pid, fc, mode) =
                    crate::plugin::manifest::parse_shortcut_target_full(raw_target);
                if pid != plugin_id {
                    return Err(LukitError::PermissionDenied {
                        plugin_id: plugin_id.to_string(),
                        permission: "shortcuts.unbind(cross-plugin)".to_string(),
                    });
                }
                (fc.map(str::to_string), mode.map(str::to_string))
            } else {
                (
                    payload
                        .get("featureCode")
                        .and_then(|v| v.as_str())
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string),
                    payload
                        .get("openMode")
                        .and_then(|v| v.as_str())
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string),
                )
            };
            let state = app.state::<crate::commands::AppState>();
            let (_, target_key) = crate::commands::bind_plugin_shortcut_internal(
                app,
                &state,
                plugin_id,
                feature_code.as_deref(),
                open_mode.as_deref(),
                None,
            )?;
            Ok(json!({
                "ok": true,
                "targetKey": target_key,
            }))
        }
        "window.close" => {
            load_enabled_manifest(paths, plugin_id)?;
            let label = payload.get("label").and_then(|v| v.as_str());
            let closed = window::close_plugin_windows(app, plugin_id, label)?;
            Ok(json!({ "ok": true, "closed": closed }))
        }
        "window.setBounds" => {
            verify_plugin_permission(paths, plugin_id, "window.create")?;
            let label = payload.get("label").and_then(|v| v.as_str());
            let x = payload.get("x").and_then(|v| v.as_f64());
            let y = payload.get("y").and_then(|v| v.as_f64());
            let width = payload.get("width").and_then(|v| v.as_f64());
            let height = payload.get("height").and_then(|v| v.as_f64());
            let info = window::set_plugin_window_bounds(app, plugin_id, label, x, y, width, height)?;
            Ok(serde_json::to_value(info)?)
        }
        "window.list" => {
            load_enabled_manifest(paths, plugin_id)?;
            let items = window::list_plugin_windows(app, plugin_id)?;
            Ok(json!({ "items": items }))
        }
        "window.hide" => {
            load_enabled_manifest(paths, plugin_id)?;
            window::hide_launcher(app)?;
            Ok(json!({ "ok": true }))
        }
        "window.setPinned" => {
            load_enabled_manifest(paths, plugin_id)?;
            let pinned = payload
                .get("pinned")
                .and_then(|v| v.as_bool())
                .unwrap_or(true);
            let label = payload.get("label").and_then(|v| v.as_str());
            let target = payload
                .get("target")
                .and_then(|v| v.as_str())
                .unwrap_or_else(|| if label.is_some() { "plugin" } else { "main" });
            if target == "plugin" {
                window::set_plugin_window_pinned(app, plugin_id, label, pinned)?;
            } else {
                window::set_main_window_pinned(pinned);
            }
            Ok(json!({ "ok": true, "target": target, "pinned": pinned }))
        }
        "window.getPinned" => {
            load_enabled_manifest(paths, plugin_id)?;
            let label = payload.get("label").and_then(|v| v.as_str());
            let target = payload
                .get("target")
                .and_then(|v| v.as_str())
                .unwrap_or_else(|| if label.is_some() { "plugin" } else { "main" });
            let pinned = if target == "plugin" {
                window::get_plugin_window_pinned(plugin_id, label)
            } else {
                window::is_main_window_pinned()
            };
            Ok(json!({ "target": target, "pinned": pinned }))
        }
        "window.setLayout" => {
            let manifest = verify_plugin_permission(paths, plugin_id, "window.create")?;
            let feature_code = payload
                .get("featureCode")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let mode_str = payload
                .get("mode")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("custom");
            let valid_mode = window::validate_window_mode(mode_str)?;
            if valid_mode == "fullscreen-overlay" {
                verify_plugin_permission(paths, plugin_id, "window.overlay")?;
            }
            let ov = crate::plugin::manifest::PluginWindowSpec {
                mode: valid_mode.to_string(),
                entry: payload.get("entry").and_then(|v| v.as_str()).map(str::to_string),
                width: payload.get("width").and_then(|v| v.as_f64()),
                height: payload.get("height").and_then(|v| v.as_f64()),
                width_percent: payload.get("widthPercent").and_then(|v| v.as_f64()),
                height_percent: payload.get("heightPercent").and_then(|v| v.as_f64()),
                anchor: payload.get("anchor").and_then(|v| v.as_str()).map(str::to_string),
                x: payload.get("x").and_then(|v| v.as_f64()),
                y: payload.get("y").and_then(|v| v.as_f64()),
                x_percent: payload.get("xPercent").and_then(|v| v.as_f64()),
                y_percent: payload.get("yPercent").and_then(|v| v.as_f64()),
                offset_x: payload.get("offsetX").and_then(|v| v.as_f64()),
                offset_y: payload.get("offsetY").and_then(|v| v.as_f64()),
                margin: payload.get("margin").and_then(|v| v.as_f64()),
                transparent: payload.get("transparent").and_then(|v| v.as_bool()),
                always_on_top: payload.get("alwaysOnTop").and_then(|v| v.as_bool()),
                hide_on_blur: payload.get("hideOnBlur").and_then(|v| v.as_bool()),
                hide_main_window: payload.get("hideMainWindow").and_then(|v| v.as_bool()),
                decorations: payload.get("decorations").and_then(|v| v.as_bool()),
                resizable: payload.get("resizable").and_then(|v| v.as_bool()),
                skip_taskbar: payload.get("skipTaskbar").and_then(|v| v.as_bool()),
                reusable: payload.get("reusable").and_then(|v| v.as_bool()),
            };
            let key = crate::config::plugin_window_override_key(plugin_id, feature_code);
            let base_spec = feature_code
                .and_then(|fc| manifest.features.iter().find(|f| f.code == fc))
                .and_then(|f| f.window_mode.as_ref())
                .or(manifest.window_mode.as_ref())
                .cloned()
                .unwrap_or_else(crate::plugin::manifest::PluginWindowSpec::default_custom);
            let merged = window::merge_plugin_window_spec(&base_spec, &ov);

            let state = app.state::<crate::commands::AppState>();
            {
                let mut cfg = state.config.lock().map_err(|_| LukitError::StateLock)?;
                cfg.plugin_window_overrides.insert(key.clone(), ov);
                crate::config::save_config(paths, &cfg)?;
            }
            let label = payload.get("label").and_then(|v| v.as_str()).or(feature_code);
            let applied = window::apply_plugin_window_layout(app, plugin_id, label, &merged)?;
            Ok(json!({ "ok": true, "key": key, "applied": applied }))
        }
        "window.getLayout" => {
            load_enabled_manifest(paths, plugin_id)?;
            let feature_code = payload
                .get("featureCode")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let key = crate::config::plugin_window_override_key(plugin_id, feature_code);
            let state = app.state::<crate::commands::AppState>();
            let layout = state
                .config
                .lock()
                .map_err(|_| LukitError::StateLock)?
                .plugin_window_overrides
                .get(&key)
                .cloned();
            Ok(json!({ "key": key, "layout": layout }))
        }
        "window.openMain" => {
            let manifest = load_enabled_manifest(paths, plugin_id)?;
            let feature_code = payload
                .get("featureCode")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .or_else(|| manifest.features.first().map(|f| f.code.as_str()))
                .unwrap_or("default");
            let route = payload
                .get("route")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let params = payload.get("params").cloned();
            let close_self = payload
                .get("closeSelf")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            if close_self {
                let label = payload.get("label").and_then(|v| v.as_str());
                let _ = window::close_plugin_windows(app, plugin_id, label);
            }
            window::emit_open_plugin_with_route(app, plugin_id, feature_code, route, params)?;
            Ok(json!({ "ok": true }))
        }
        "theme.get" => {
            load_enabled_manifest(paths, plugin_id)?;
            let state = app.state::<crate::commands::AppState>();
            let (theme, material) = {
                let cfg = state.config.lock().map_err(|_| LukitError::StateLock)?;
                (cfg.theme.clone(), cfg.material.clone())
            };
            Ok(json!({
                "theme": theme,
                "material": material,
            }))
        }
        "window.hideAndPaste" => {
            verify_plugin_permission(paths, plugin_id, "window.hideAndPaste")?;
            let keep_open = payload
                .get("keepOpen")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            if let Some(text) = payload.get("text").and_then(|v| v.as_str()) {
                let mut clipboard = arboard::Clipboard::new()
                    .map_err(|e| LukitError::Clipboard(e.to_string()))?;
                clipboard
                    .set_text(text.to_string())
                    .map_err(|e| LukitError::Clipboard(e.to_string()))?;
            } else if let Some(img_raw) = payload
                .get("dataUrl")
                .or_else(|| payload.get("base64"))
                .and_then(|v| v.as_str())
            {
                let (w, h, rgba) = decode_image_base64_to_rgba(img_raw)?;
                let mut clipboard = arboard::Clipboard::new()
                    .map_err(|e| LukitError::Clipboard(e.to_string()))?;
                clipboard
                    .set_image(arboard::ImageData {
                        width: w as usize,
                        height: h as usize,
                        bytes: Cow::Owned(rgba),
                    })
                    .map_err(|e| LukitError::Clipboard(e.to_string()))?;
            }
            let paste_while_open = payload
                .get("pasteWhileOpen")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let mut pasted = false;
            if !keep_open {
                hide_windows_on_main_thread_sync(app, Some(plugin_id));
                let delay_ms = payload
                    .get("delayMs")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(120)
                    .clamp(40, 500);
                std::thread::sleep(Duration::from_millis(delay_ms));
                simulate_paste()?;
                pasted = true;
            } else if paste_while_open {
                if restore_external_foreground_on_main_thread_sync(app) {
                    let delay_ms = payload
                        .get("delayMs")
                        .and_then(|v| v.as_u64())
                        .unwrap_or(90)
                        .clamp(40, 500);
                    std::thread::sleep(Duration::from_millis(delay_ms));
                    simulate_paste()?;
                    pasted = true;
                }
            }
            Ok(json!({ "ok": true, "keepOpen": keep_open, "pasted": pasted }))
        }
        "clipboardHistory.list" => {
            verify_plugin_permission(paths, plugin_id, "clipboardHistory.read")?;
            let limit = payload.get("limit").and_then(|v| v.as_u64()).unwrap_or(50) as usize;
            let offset = payload.get("offset").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
            let kind = payload.get("kind").and_then(|v| v.as_str());
            let (items, total) = history.list(limit, offset, kind)?;
            Ok(json!({ "items": items, "total": total }))
        }
        "clipboardHistory.search" => {
            verify_plugin_permission(paths, plugin_id, "clipboardHistory.read")?;
            let query = payload.get("query").and_then(|v| v.as_str()).unwrap_or("");
            let limit = payload.get("limit").and_then(|v| v.as_u64()).unwrap_or(50) as usize;
            let items = history.search(query, limit)?;
            Ok(json!({ "items": items }))
        }
        "clipboardHistory.getImage" => {
            verify_plugin_permission(paths, plugin_id, "clipboardHistory.read")?;
            let id = payload
                .get("id")
                .and_then(|v| v.as_str())
                .ok_or_else(|| LukitError::InvalidPluginAction("缺少剪贴板记录 id".into()))?;
            let full = payload
                .get("full")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let file_index = payload
                .get("fileIndex")
                .and_then(|v| v.as_u64())
                .map(|v| v as usize);
            let preview = history.get_image_preview(id, !full, file_index)?;
            let base64 = preview.to_base64();
            Ok(json!({
                "id": id,
                "width": preview.width,
                "height": preview.height,
                "mime": preview.mime,
                "base64": base64,
                "dataUrl": format!("data:{};base64,{base64}", preview.mime),
            }))
        }
        "clipboardHistory.pin" => {
            verify_plugin_permission(paths, plugin_id, "clipboardHistory.write")?;
            let id = payload
                .get("id")
                .and_then(|v| v.as_str())
                .ok_or_else(|| LukitError::InvalidPluginAction("缺少剪贴板记录 id".into()))?;
            let pinned = payload
                .get("pinned")
                .and_then(|v| v.as_bool())
                .unwrap_or(true);
            let item = history.set_pinned(id, pinned)?;
            Ok(json!({ "item": item }))
        }
        "clipboardHistory.delete" => {
            verify_plugin_permission(paths, plugin_id, "clipboardHistory.write")?;
            let id = payload
                .get("id")
                .and_then(|v| v.as_str())
                .ok_or_else(|| LukitError::InvalidPluginAction("缺少剪贴板记录 id".into()))?;
            let deleted = history.delete(id)?;
            Ok(json!({ "ok": deleted }))
        }
        "clipboardHistory.clear" => {
            verify_plugin_permission(paths, plugin_id, "clipboardHistory.write")?;
            let include_pinned = payload
                .get("includePinned")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let removed = history.clear(include_pinned)?;
            Ok(json!({ "removed": removed }))
        }
        "clipboardHistory.copy" => {
            verify_plugin_permission(paths, plugin_id, "clipboardHistory.read")?;
            let id = payload
                .get("id")
                .and_then(|v| v.as_str())
                .ok_or_else(|| LukitError::InvalidPluginAction("缺少剪贴板记录 id".into()))?;
            let item = history.restore_item_to_clipboard(id)?;
            Ok(json!({ "ok": true, "kind": item.kind }))
        }
        "clipboardHistory.paste" => {
            verify_plugin_permission(paths, plugin_id, "clipboardHistory.read")?;
            verify_plugin_permission(paths, plugin_id, "window.hideAndPaste")?;
            let keep_open = payload
                .get("keepOpen")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let id = payload
                .get("id")
                .and_then(|v| v.as_str())
                .ok_or_else(|| LukitError::InvalidPluginAction("缺少剪贴板记录 id".into()))?;
            let _item = history.restore_item_to_clipboard(id)?;
            let paste_while_open = payload
                .get("pasteWhileOpen")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let mut pasted = false;
            if !keep_open {
                hide_windows_on_main_thread_sync(app, Some(plugin_id));
                let delay_ms = payload
                    .get("delayMs")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(120)
                    .clamp(40, 500);
                std::thread::sleep(Duration::from_millis(delay_ms));
                simulate_paste()?;
                pasted = true;
            } else if paste_while_open {
                if restore_external_foreground_on_main_thread_sync(app) {
                    let delay_ms = payload
                        .get("delayMs")
                        .and_then(|v| v.as_u64())
                        .unwrap_or(90)
                        .clamp(40, 500);
                    std::thread::sleep(Duration::from_millis(delay_ms));
                    simulate_paste()?;
                    pasted = true;
                }
            }
            Ok(json!({ "ok": true, "keepOpen": keep_open, "pasted": pasted }))
        }
        "screen.capture" => {
            verify_plugin_permission(paths, plugin_id, "screen.capture")?;
            let hide_window = payload
                .get("hideWindow")
                .and_then(|v| v.as_bool())
                .unwrap_or(true);
            let restore_window = payload
                .get("restoreWindow")
                .and_then(|v| v.as_bool())
                .unwrap_or(true);
            let interactive = payload
                .get("interactive")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let region = parse_capture_region(&payload);

            if hide_window {
                hide_windows_on_main_thread_sync(app, None);
                std::thread::sleep(Duration::from_millis(160));
            }
            let result = capture_screen_png(region, interactive);
            if hide_window && restore_window {
                let app_for_main = app.clone();
                let _ = app.run_on_main_thread(move || {
                    let _ = window::show_launcher(&app_for_main);
                });
            }
            let (width, height, base64) = result?;
            Ok(json!({
                "width": width,
                "height": height,
                "base64": base64,
                "dataUrl": format!("data:image/png;base64,{base64}"),
            }))
        }
        _ => dispatch_plugin_action(paths, plugin_id, action, payload),
    }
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
        "clipboard.readFiles" => {
            verify_plugin_permission(paths, plugin_id, "clipboard.read")?;
            let files = crate::clipboard_history::read_clipboard_files_native();
            Ok(json!({ "files": files }))
        }
        "clipboard.writeFiles" => {
            verify_plugin_permission(paths, plugin_id, "clipboard.write")?;
            let file_paths: Vec<String> = payload
                .get("paths")
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|v| v.as_str().map(str::trim))
                        .filter(|s| !s.is_empty())
                        .map(|s| s.to_string())
                        .collect()
                })
                .unwrap_or_default();
            if file_paths.is_empty() {
                return Err(LukitError::InvalidPluginAction(
                    "clipboard.writeFiles 缺少非空字符串数组参数 paths".into(),
                ));
            }
            crate::clipboard_history::write_clipboard_files_native(&file_paths)?;
            Ok(json!({ "ok": true, "count": file_paths.len() }))
        }
        "clipboard.readImage" => {
            verify_plugin_permission(paths, plugin_id, "clipboard.readImage")?;
            let Some((width, height, png_bytes, _)) =
                crate::clipboard_history::read_clipboard_image_native()
                    .map_err(|_| LukitError::Clipboard("剪贴板正被其他程序占用，请稍后重试".into()))?
            else {
                return Err(LukitError::Clipboard("剪贴板中无可用图片".into()));
            };
            let base64 = BASE64_STANDARD.encode(&png_bytes);
            Ok(json!({
                "width": width,
                "height": height,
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
        // 插件私有二进制存储（~/.lukit/plugins/<id>/blobs/<key>）
        "storage.writeBlob" => {
            verify_plugin_permission(paths, plugin_id, "storage.write")?;
            let key = payload
                .get("key")
                .and_then(|v| v.as_str())
                .ok_or_else(|| LukitError::InvalidPluginAction("storage.writeBlob 缺少参数 key".into()))?;
            validate_blob_key(key)?;
            let bytes = if let Some(b64_raw) = payload
                .get("base64")
                .or_else(|| payload.get("dataUrl"))
                .and_then(|v| v.as_str())
            {
                BASE64_STANDARD
                    .decode(strip_base64_prefix(b64_raw))
                    .map_err(|e| LukitError::InvalidPluginAction(format!("Base64 解码失败：{e}")))?
            } else if let Some(text) = payload.get("text").and_then(|v| v.as_str()) {
                text.as_bytes().to_vec()
            } else {
                return Err(LukitError::InvalidPluginAction(
                    "storage.writeBlob 缺少 base64、dataUrl 或 text 参数".into(),
                ));
            };

            if bytes.len() > MAX_BLOB_BYTES {
                return Err(LukitError::InvalidPluginAction(format!(
                    "单个二进制附件不能超过 {} MB",
                    MAX_BLOB_BYTES / (1024 * 1024)
                )));
            }
            let blobs_dir = paths.plugin_blobs_dir(plugin_id);
            let target = blobs_dir.join(key);
            let existing = fs::metadata(&target).map(|m| m.len() as usize).unwrap_or(0);
            let total = dir_total_bytes(&blobs_dir).saturating_sub(existing) + bytes.len();
            if total > MAX_PLUGIN_BLOBS_TOTAL_BYTES {
                return Err(LukitError::InvalidPluginAction(format!(
                    "插件二进制存储总容量超出 {} MB 上限",
                    MAX_PLUGIN_BLOBS_TOTAL_BYTES / (1024 * 1024)
                )));
            }
            write_bytes_atomic(&target, &bytes)?;
            Ok(json!({
                "ok": true,
                "key": key,
                "sizeBytes": bytes.len(),
                "totalBytes": total,
            }))
        }
        "storage.readBlob" => {
            verify_plugin_permission(paths, plugin_id, "storage.read")?;
            let key = payload
                .get("key")
                .and_then(|v| v.as_str())
                .ok_or_else(|| LukitError::InvalidPluginAction("storage.readBlob 缺少参数 key".into()))?;
            validate_blob_key(key)?;
            let target = paths.plugin_blobs_dir(plugin_id).join(key);
            if !target.exists() {
                return Ok(json!({ "exists": false }));
            }
            let bytes = fs::read(&target)?;
            Ok(json!({
                "exists": true,
                "key": key,
                "sizeBytes": bytes.len(),
                "base64": BASE64_STANDARD.encode(&bytes),
            }))
        }
        "storage.deleteBlob" => {
            verify_plugin_permission(paths, plugin_id, "storage.write")?;
            let key = payload
                .get("key")
                .and_then(|v| v.as_str())
                .ok_or_else(|| LukitError::InvalidPluginAction("storage.deleteBlob 缺少参数 key".into()))?;
            validate_blob_key(key)?;
            let target = paths.plugin_blobs_dir(plugin_id).join(key);
            if target.exists() {
                fs::remove_file(&target)?;
                Ok(json!({ "ok": true, "deleted": true }))
            } else {
                Ok(json!({ "ok": true, "deleted": false }))
            }
        }
        "storage.listBlobs" => {
            verify_plugin_permission(paths, plugin_id, "storage.read")?;
            let blobs_dir = paths.plugin_blobs_dir(plugin_id);
            let mut items = Vec::new();
            let mut total_bytes: usize = 0;
            if let Ok(entries) = fs::read_dir(&blobs_dir) {
                for entry in entries.flatten() {
                    if let Ok(meta) = entry.metadata() {
                        if meta.is_file() {
                            let size = meta.len() as usize;
                            total_bytes += size;
                            items.push(json!({
                                "key": entry.file_name().to_string_lossy(),
                                "sizeBytes": size,
                            }));
                        }
                    }
                }
            }
            Ok(json!({
                "items": items,
                "totalBytes": total_bytes,
                "maxTotalBytes": MAX_PLUGIN_BLOBS_TOTAL_BYTES,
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
        // 宿主隔离加密凭证管理（参考 DBX 凭证边界，仅返回脱敏摘要）
        "secrets.list" => {
            if verify_plugin_permission(paths, plugin_id, "secrets.use").is_err() {
                verify_plugin_permission(paths, plugin_id, "secrets.manage")?;
            }
            let items = secrets::list_plugin_secrets(paths, plugin_id)?;
            Ok(json!({ "items": items }))
        }
        "secrets.delete" => {
            verify_plugin_permission(paths, plugin_id, "secrets.manage")?;
            let key = payload
                .get("key")
                .and_then(|v| v.as_str())
                .ok_or_else(|| LukitError::InvalidPluginAction("secrets.delete 缺少参数 key".into()))?;
            let deleted = secrets::delete_plugin_secret(paths, plugin_id, key)?;
            Ok(json!({ "ok": true, "deleted": deleted }))
        }
        "secrets.get" => {
            verify_plugin_permission(paths, plugin_id, "secrets.read")?;
            let key = payload
                .get("key")
                .and_then(|v| v.as_str())
                .ok_or_else(|| LukitError::InvalidPluginAction("secrets.get 缺少参数 key".into()))?;
            let val = secrets::get_plugin_secret_plaintext(paths, plugin_id, key)?;
            Ok(json!({ "exists": val.is_some(), "value": val }))
        }
        // 参考 DBX Sidecar Protocol v1：单次受控 JSON-RPC 2.0 本地二进制调用
        "sidecar.invoke" => {
            let manifest = verify_plugin_permission(paths, plugin_id, "sidecar.exec")?;
            let spec = manifest.sidecar.ok_or_else(|| {
                LukitError::InvalidPluginAction("该插件未在 manifest.json 中声明 sidecar".into())
            })?;
            let method = payload
                .get("method")
                .and_then(|v| v.as_str())
                .filter(|s| !s.trim().is_empty())
                .ok_or_else(|| {
                    LukitError::InvalidPluginAction("sidecar.invoke 缺少字符串参数 method".into())
                })?;
            let params = payload.get("params").cloned().unwrap_or_else(|| json!({}));

            let bin_dir = paths.plugin_bin_dir(plugin_id);
            let canonical_bin_dir = fs::canonicalize(&bin_dir).map_err(|_| {
                LukitError::InvalidPluginAction("插件 bin 目录不存在".into())
            })?;
            let entry_path = fs::canonicalize(bin_dir.join(&spec.entry)).map_err(|_| {
                LukitError::InvalidPluginAction(format!("Sidecar 可执行文件不存在：{}", spec.entry))
            })?;
            if !entry_path.starts_with(&canonical_bin_dir) {
                return Err(LukitError::InvalidPluginAction(
                    "Sidecar 路径越界：必须位于插件 bin/ 目录内".into(),
                ));
            }

            let rpc_req = json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": method,
                "params": params,
            });
            let mut child = Command::new(&entry_path)
                .current_dir(&canonical_bin_dir)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()?;

            if let Some(mut stdin) = child.stdin.take() {
                let req_bytes = serde_json::to_vec(&rpc_req)?;
                stdin.write_all(&req_bytes)?;
                stdin.write_all(b"
")?;
            }

            let timeout_ms = spec.timeout_ms.unwrap_or(15_000).clamp(1_000, 60_000);
            let start = std::time::Instant::now();
            let status = loop {
                if let Some(s) = child.try_wait()? {
                    break s;
                }
                if start.elapsed() > Duration::from_millis(timeout_ms) {
                    let _ = child.kill();
                    return Err(LukitError::InvalidPluginAction(format!(
                        "Sidecar 调用超时（>{timeout_ms} ms）"
                    )));
                }
                std::thread::sleep(Duration::from_millis(20));
            };

            let mut stdout_buf = Vec::new();
            if let Some(mut out) = child.stdout.take() {
                out.by_ref().take(4 * 1024 * 1024).read_to_end(&mut stdout_buf)?;
            }
            let mut stderr_buf = Vec::new();
            if let Some(mut err) = child.stderr.take() {
                err.by_ref().take(256 * 1024).read_to_end(&mut stderr_buf)?;
            }

            if !status.success() {
                let err_msg = String::from_utf8_lossy(&stderr_buf).trim().to_string();
                return Err(LukitError::InvalidPluginAction(format!(
                    "Sidecar 退出异常（code {:?}）：{}",
                    status.code(),
                    err_msg
                )));
            }

            let parsed: Value = serde_json::from_slice(&stdout_buf).map_err(|e| {
                LukitError::InvalidPluginAction(format!("Sidecar 返回非合法 JSON-RPC 响应：{e}"))
            })?;
            if let Some(rpc_err) = parsed.get("error") {
                return Err(LukitError::InvalidPluginAction(format!(
                    "Sidecar RPC 错误：{rpc_err}"
                )));
            }
            Ok(parsed.get("result").cloned().unwrap_or(parsed))
        }
        other => Err(LukitError::InvalidPluginAction(other.to_string())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::ensure_default_files;

    const TEST_PLUGIN_ID: &str = "demo-plugin";

    fn seed_test_plugin(paths: &LukitPaths) {
        let dir = paths.plugin_dir(TEST_PLUGIN_ID);
        fs::create_dir_all(&dir).expect("create test plugin dir");
        fs::write(
            dir.join("manifest.json"),
            r#"{"id":"demo-plugin","name":"Demo","version":"0.1.0","entry":"index.html","permissions":["clipboard.read","fs.read","fs.write"],"features":[]}"#,
        )
        .expect("write test manifest");
        crate::config::save_enabled_plugins(paths, &[TEST_PLUGIN_ID.to_string()])
            .expect("save enabled plugins");
    }

    #[test]
    fn test_permission_gateway_allows_and_denies() {
        let tmp = std::env::temp_dir().join(format!("lukit_gw_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        let paths = LukitPaths::from_root(tmp.clone());

        ensure_default_files(&paths).expect("defaults");
        seed_test_plugin(&paths);

        assert!(verify_plugin_permission(&paths, TEST_PLUGIN_ID, "clipboard.read").is_ok());
        let denied = dispatch_plugin_action(
            &paths,
            TEST_PLUGIN_ID,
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
        seed_test_plugin(&paths);

        dispatch_plugin_action(
            &paths,
            TEST_PLUGIN_ID,
            "fs.write",
            json!({ "data": { "indent": 4 } }),
        )
        .expect("write data.json");

        let read_back = dispatch_plugin_action(
            &paths,
            TEST_PLUGIN_ID,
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
    fn test_validate_blob_key() {
        assert!(validate_blob_key("thumb_01.png").is_ok());
        assert!(validate_blob_key("cache-v2.bin").is_ok());
        assert!(validate_blob_key("../secret").is_err());
        assert!(validate_blob_key("a/b.png").is_err());
        assert!(validate_blob_key(".hidden").is_err());
        assert!(validate_blob_key("").is_err());
    }

    #[test]
    fn test_png_base64_rgba_roundtrip() {
        let rgba = vec![
            255, 0, 0, 255,
            0, 255, 0, 255,
            0, 0, 255, 255,
            255, 255, 255, 128,
        ];
        let b64 = rgba_to_png_base64(2, 2, &rgba).expect("encode");
        let (w, h, decoded) =
            decode_image_base64_to_rgba(&format!("data:image/png;base64,{b64}")).expect("decode");
        assert_eq!((w, h), (2, 2));
        assert_eq!(decoded, rgba);
    }
}
