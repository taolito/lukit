use std::time::{SystemTime, UNIX_EPOCH};
use crate::paths::LukitPaths;
use std::fs;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;
#[cfg(any(target_os = "macos", target_os = "linux"))]
use std::time::{SystemTime, UNIX_EPOCH};

use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use base64::Engine;
use serde_json::Value;
use tauri::{AppHandle, Manager};

use crate::error::{LukitError, LukitResult};
use crate::window;

/// PNG 编码压缩策略：Fast 适合实时截屏（5-10x 更快），Balanced 适合持久化存储，High 适合最小体积
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PngCompression {
    Fast,
    Balanced,
    High,
}

pub(super) fn parse_png_compression(payload: &Value, default: PngCompression) -> PngCompression {
    match payload
        .get("compression")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_ascii_lowercase())
        .as_deref()
    {
        Some("fast") => PngCompression::Fast,
        Some("balanced") | Some("default") => PngCompression::Balanced,
        Some("high") | Some("best") => PngCompression::High,
        _ => default,
    }
}

/// 统一图片 IPC 编码策略：允许按需仅返回 dataUrl / base64 / both，或配合 saveToBlob 使用 none 零 IPC 传输
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ImageEncoding {
    DataUrl,
    Base64,
    Both,
    Frame,
    None,
}

pub(super) fn parse_image_encoding(payload: &Value, default: ImageEncoding) -> ImageEncoding {
    match payload
        .get("encoding")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_ascii_lowercase())
        .as_deref()
    {
        Some("dataurl") | Some("data-url") | Some("data_url") => ImageEncoding::DataUrl,
        Some("base64") => ImageEncoding::Base64,
        Some("both") => ImageEncoding::Both,
        Some("frame") => ImageEncoding::Frame,
        Some("none") => ImageEncoding::None,
        _ => default,
    }
}

pub(super) fn attach_encoded_image(
    obj: &mut serde_json::Map<String, Value>,
    mime: &str,
    bytes: &[u8],
    encoding: ImageEncoding,
) {
    match encoding {
        ImageEncoding::None | ImageEncoding::Frame => {}
        ImageEncoding::Base64 => {
            obj.insert("base64".into(), Value::String(BASE64_STANDARD.encode(bytes)));
        }
        ImageEncoding::DataUrl => {
            let b64 = BASE64_STANDARD.encode(bytes);
            obj.insert(
                "dataUrl".into(),
                Value::String(format!("data:{mime};base64,{b64}")),
            );
        }
        ImageEncoding::Both => {
            let b64 = BASE64_STANDARD.encode(bytes);
            obj.insert(
                "dataUrl".into(),
                Value::String(format!("data:{mime};base64,{b64}")),
            );
            obj.insert("base64".into(), Value::String(b64));
        }
    }
}

/// 将 RGBA 像素数组按指定压缩级别直接编码为 PNG 字节
pub fn rgba_to_png_bytes_with_compression(
    width: u32,
    height: u32,
    rgba: &[u8],
    compression: PngCompression,
) -> LukitResult<Vec<u8>> {
    let mut png_bytes = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut png_bytes, width, height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        match compression {
            PngCompression::Fast => {
                encoder.set_compression(png::Compression::Fast);
                encoder.set_filter(png::Filter::NoFilter);
            }
            PngCompression::Balanced => {
                encoder.set_compression(png::Compression::Balanced);
            }
            PngCompression::High => {
                encoder.set_compression(png::Compression::High);
            }
        }
        let mut writer = encoder
            .write_header()
            .map_err(|e| LukitError::Clipboard(format!("PNG 编码头失败：{e}")))?;
        writer
            .write_image_data(rgba)
            .map_err(|e| LukitError::Clipboard(format!("PNG 编码数据失败：{e}")))?;
    }
    Ok(png_bytes)
}

/// 将 RGBA 像素数组直接编码为 PNG 字节（默认 Balanced，适合剪贴板持久化存储）
pub fn rgba_to_png_bytes(width: u32, height: u32, rgba: &[u8]) -> LukitResult<Vec<u8>> {
    rgba_to_png_bytes_with_compression(width, height, rgba, PngCompression::Balanced)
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

pub(super) fn strip_base64_prefix(raw: &str) -> &str {
    let trimmed = raw.trim();
    if let Some((_, rest)) = trimmed.split_once(";base64,") {
        rest
    } else {
        trimmed
    }
}

pub(super) fn write_bytes_atomic(path: &Path, bytes: &[u8]) -> LukitResult<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("lukit.tmp");
    fs::write(&tmp, bytes)?;
    fs::rename(&tmp, path)?;
    Ok(())
}

/// 同步切回主 UI 线程关闭插件窗并隐藏主启动器，杜绝 Tokio 工作线程直接调用 Win32 ShowWindow/hide 与消息循环竞态。
/// 返回隐藏前是否有主窗口或插件窗口处于可见状态，便于调用方按需决定是否等待合成器刷新。
pub(super) fn hide_windows_on_main_thread_sync(app: &AppHandle, plugin_id: Option<&str>) -> bool {
    let (tx, rx) = std::sync::mpsc::sync_channel::<bool>(1);
    let app_for_main = app.clone();
    let pid_owned = plugin_id.map(str::to_string);
    if app
        .run_on_main_thread(move || {
            let mut any_visible = app_for_main
                .get_webview_window(window::MAIN_WINDOW_LABEL)
                .and_then(|w| w.is_visible().ok())
                .unwrap_or(false);
            if let Some(pid) = pid_owned.as_deref() {
                if let Ok(closed) = window::close_plugin_windows(&app_for_main, pid, None) {
                    if closed > 0 {
                        any_visible = true;
                    }
                }
            }
            if any_visible {
                let _ = window::hide_launcher(&app_for_main);
            }
            let _ = tx.send(any_visible);
        })
        .is_ok()
    {
        rx.recv_timeout(Duration::from_millis(300)).unwrap_or(false)
    } else {
        let mut any_visible = app
            .get_webview_window(window::MAIN_WINDOW_LABEL)
            .and_then(|w| w.is_visible().ok())
            .unwrap_or(false);
        if let Some(pid) = plugin_id {
            if let Ok(closed) = window::close_plugin_windows(app, pid, None) {
                if closed > 0 {
                    any_visible = true;
                }
            }
        }
        if any_visible {
            let _ = window::hide_launcher(app);
        }
        any_visible
    }
}

/// 同步切回主 UI 线程归还系统前景焦点给上一个外部输入框（用于钉住窗口下的保窗粘贴）
pub(super) fn restore_external_foreground_on_main_thread_sync(app: &AppHandle) -> bool {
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
pub(super) fn simulate_paste() -> LukitResult<()> {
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

#[derive(Debug, Clone, Copy)]
pub(super) struct CaptureRegion {
    pub(super) x: i32,
    pub(super) y: i32,
    pub(super) width: u32,
    pub(super) height: u32,
}

pub(super) fn parse_capture_region(payload: &Value) -> Option<CaptureRegion> {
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

/// 仅读取 PNG 头部尺寸，避免为获取宽高完整解码整张位图
fn read_png_dimensions(bytes: &[u8]) -> LukitResult<(u32, u32)> {
    let decoder = png::Decoder::new(Cursor::new(bytes));
    let reader = decoder
        .read_info()
        .map_err(|e| LukitError::InvalidPluginAction(format!("读取 PNG 尺寸头失败：{e}")))?;
    let info = reader.info();
    Ok((info.width, info.height))
}

/// 跨平台屏幕截图（返回 width, height, 原始 PNG 字节；默认使用 Fast 编码以显著降低 4K/多屏延迟）
pub(super) fn capture_screen_png_bytes(
    region: Option<CaptureRegion>,
    _interactive: bool,
    compression: PngCompression,
) -> LukitResult<(u32, u32, Vec<u8>)> {
    #[cfg(target_os = "windows")]
    {
        use windows_sys::Win32::Graphics::Gdi::{
            BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject, GetDC,
            GetDIBits, ReleaseDC, SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
            DIB_RGB_COLORS, SRCCOPY,
        };
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            GetSystemMetrics, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN,
            SM_YVIRTUALSCREEN,
        };

        let (x, y, width, height) = if let Some(r) = region {
            (r.x, r.y, r.width.clamp(1, 16384), r.height.clamp(1, 16384))
        } else {
            let vx = unsafe { GetSystemMetrics(SM_XVIRTUALSCREEN) };
            let vy = unsafe { GetSystemMetrics(SM_YVIRTUALSCREEN) };
            let vw = unsafe { GetSystemMetrics(SM_CXVIRTUALSCREEN) }.max(1) as u32;
            let vh = unsafe { GetSystemMetrics(SM_CYVIRTUALSCREEN) }.max(1) as u32;
            (vx, vy, vw.min(16384), vh.min(16384))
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
            let png_bytes = rgba_to_png_bytes_with_compression(width, height, &bgra, compression)?;
            return Ok((width, height, png_bytes));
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
        let _ = compression;
        let (w, h) = read_png_dimensions(&bytes)?;
        return Ok((w, h, bytes));
    }

    #[cfg(target_os = "linux")]
    {
        let ts = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0);
        let tmp = std::env::temp_dir().join(format!("lukit_cap_{ts}.png"));
        let tried = if let Some(r) = region {
            let geom = format!("{},{} {}x{}", r.x, r.y, r.width, r.height);
            Command::new("grim")
                .args(["-g", &geom])
                .arg(&tmp)
                .status()
                .or_else(|_| Command::new("gnome-screenshot").args(["-f"]).arg(&tmp).status())
                .or_else(|_| Command::new("scrot").arg(&tmp).status())
        } else {
            Command::new("grim")
                .arg(&tmp)
                .status()
                .or_else(|_| Command::new("gnome-screenshot").args(["-f"]).arg(&tmp).status())
                .or_else(|_| Command::new("scrot").arg(&tmp).status())
        };
        let ok = tried.map(|s| s.success()).unwrap_or(false);
        if !ok || !tmp.exists() {
            let _ = fs::remove_file(&tmp);
            return Err(LukitError::InvalidPluginAction(
                "Linux 截图需要安装 grim、gnome-screenshot 或 scrot".into(),
            ));
        }
        let bytes = fs::read(&tmp)?;
        let _ = fs::remove_file(&tmp);
        let _ = compression;
        let (w, h) = read_png_dimensions(&bytes)?;
        return Ok((w, h, bytes));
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

pub(super) fn reveal_in_explorer(path: &Path) -> LukitResult<()> {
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

pub(super) fn parse_filters(payload: &Value) -> Vec<FileDialogFilter> {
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

    let _modal_guard = crate::window::enter_modal_dialog();
    let mut buffer = vec![0u16; 32768];
    let filter_w = build_win_filter(filters);
    let title_w = title.map(to_wide_null);

    let mut ofn: OPENFILENAMEW = unsafe { std::mem::zeroed() };
    ofn.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
    ofn.hwndOwner = crate::window::active_dialog_owner_hwnd();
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
pub(super) fn pick_save_file(
    title: Option<&str>,
    default_name: Option<&str>,
    filters: &[FileDialogFilter],
) -> LukitResult<Option<PathBuf>> {
    use windows_sys::Win32::UI::Controls::Dialogs::{
        GetSaveFileNameW, OFN_NOCHANGEDIR, OFN_OVERWRITEPROMPT, OFN_PATHMUSTEXIST, OPENFILENAMEW,
    };

    let _modal_guard = crate::window::enter_modal_dialog();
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
    ofn.hwndOwner = crate::window::active_dialog_owner_hwnd();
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
    let _modal_guard = crate::window::enter_modal_dialog();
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
pub(super) fn pick_save_file(
    title: Option<&str>,
    default_name: Option<&str>,
    _filters: &[FileDialogFilter],
) -> LukitResult<Option<PathBuf>> {
    let _modal_guard = crate::window::enter_modal_dialog();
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
    let _modal_guard = crate::window::enter_modal_dialog();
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
pub(super) fn pick_save_file(
    title: Option<&str>,
    default_name: Option<&str>,
    filters: &[FileDialogFilter],
) -> LukitResult<Option<PathBuf>> {
    let _modal_guard = crate::window::enter_modal_dialog();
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

pub(super) fn dir_total_bytes(dir: &Path) -> usize {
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



#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum CaptureFormat {
    Png,
    RawRgba,
}

pub(super) fn parse_capture_format(payload: &Value) -> CaptureFormat {
    match payload
        .get("format")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_ascii_lowercase())
        .as_deref()
    {
        Some("raw_rgba") | Some("rgba") | Some("raw") => CaptureFormat::RawRgba,
        _ => CaptureFormat::Png,
    }
}

/// 跨平台屏幕截图（直接返回 width, height, 原始 RGBA 像素字节，跳过 PNG 压缩以实现 4K/多屏零延迟）
pub(super) fn capture_screen_raw_rgba_bytes(
    region: Option<CaptureRegion>,
    interactive: bool,
) -> LukitResult<(u32, u32, Vec<u8>)> {
    #[cfg(target_os = "windows")]
    {
        use windows_sys::Win32::Graphics::Gdi::{
            BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject, GetDC,
            GetDIBits, ReleaseDC, SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
            DIB_RGB_COLORS, SRCCOPY,
        };
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            GetSystemMetrics, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN,
            SM_YVIRTUALSCREEN,
        };
        let _ = interactive;

        let (x, y, width, height) = if let Some(r) = region {
            (r.x, r.y, r.width.clamp(1, 16384), r.height.clamp(1, 16384))
        } else {
            let vx = unsafe { GetSystemMetrics(SM_XVIRTUALSCREEN) };
            let vy = unsafe { GetSystemMetrics(SM_YVIRTUALSCREEN) };
            let vw = unsafe { GetSystemMetrics(SM_CXVIRTUALSCREEN) }.max(1) as u32;
            let vh = unsafe { GetSystemMetrics(SM_CYVIRTUALSCREEN) }.max(1) as u32;
            (vx, vy, vw.min(16384), vh.min(16384))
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
            bmi.bmiHeader.biHeight = -(height as i32);
            bmi.bmiHeader.biPlanes = 1;
            bmi.bmiHeader.biBitCount = 32;
            bmi.bmiHeader.biCompression = BI_RGB;

            let mut rgba = vec![0u8; (width as usize) * (height as usize) * 4];
            let lines = if blt_ok != 0 {
                GetDIBits(
                    mem_dc,
                    bmp,
                    0,
                    height,
                    rgba.as_mut_ptr() as *mut _,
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

            for px in rgba.chunks_exact_mut(4) {
                px.swap(0, 2);
                px[3] = 255;
            }
            return Ok((width, height, rgba));
        }
    }

    #[cfg(not(target_os = "windows"))]
    {
        let (_, _, png_bytes) = capture_screen_png_bytes(region, interactive, PngCompression::Fast)?;
        decode_png_bytes_to_rgba(&png_bytes)
    }
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct DesktopWindowInfo {
    pub hwnd: String,
    pub title: String,
    pub process_name: String,
    pub bounds: window::DisplayRect,
    pub z_index: usize,
    pub is_minimized: bool,
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct ElementRectInfo {
    pub hwnd: String,
    pub title: String,
    pub class_name: String,
    pub process_name: String,
    pub bounds: window::DisplayRect,
    pub window_bounds: window::DisplayRect,
    /// 探测来源："uia"（Windows UI Automation）或 "win32"（HWND 子控件回退）
    pub source: String,
}

#[cfg(target_os = "windows")]
fn win_read_window_text(hwnd: windows_sys::Win32::Foundation::HWND) -> String {
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetWindowTextLengthW, GetWindowTextW};
    unsafe {
        let len = GetWindowTextLengthW(hwnd);
        if len <= 0 {
            return String::new();
        }
        let mut buf = vec![0u16; (len as usize) + 1];
        let copied = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
        if copied <= 0 {
            return String::new();
        }
        String::from_utf16_lossy(&buf[..copied as usize]).trim().to_string()
    }
}

#[cfg(target_os = "windows")]
fn win_read_class_name(hwnd: windows_sys::Win32::Foundation::HWND) -> String {
    use windows_sys::Win32::UI::WindowsAndMessaging::GetClassNameW;
    unsafe {
        let mut buf = [0u16; 256];
        let copied = GetClassNameW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
        if copied <= 0 {
            return String::new();
        }
        String::from_utf16_lossy(&buf[..copied as usize]).trim().to_string()
    }
}

#[cfg(target_os = "windows")]
fn win_read_process_name(pid: u32) -> String {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    if pid == 0 {
        return String::new();
    }
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            return String::new();
        }
        let mut buf = [0u16; 512];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(handle, 0, buf.as_mut_ptr(), &mut len);
        CloseHandle(handle);
        if ok == 0 || len == 0 {
            return String::new();
        }
        let full = String::from_utf16_lossy(&buf[..len as usize]);
        Path::new(&full)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("")
            .to_string()
    }
}

#[cfg(target_os = "windows")]
fn win_visible_rect(hwnd: windows_sys::Win32::Foundation::HWND) -> Option<window::DisplayRect> {
    use windows_sys::Win32::Foundation::RECT;
    use windows_sys::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_EXTENDED_FRAME_BOUNDS};
    use windows_sys::Win32::UI::WindowsAndMessaging::GetWindowRect;
    unsafe {
        let mut rect: RECT = std::mem::zeroed();
        let hr = DwmGetWindowAttribute(
            hwnd,
            DWMWA_EXTENDED_FRAME_BOUNDS as u32,
            &mut rect as *mut RECT as *mut _,
            std::mem::size_of::<RECT>() as u32,
        );
        if hr != 0 && GetWindowRect(hwnd, &mut rect) == 0 {
            return None;
        }
        let w = rect.right.saturating_sub(rect.left);
        let h = rect.bottom.saturating_sub(rect.top);
        if w <= 0 || h <= 0 {
            return None;
        }
        Some(window::DisplayRect {
            x: rect.left,
            y: rect.top,
            width: w as u32,
            height: h as u32,
        })
    }
}

/// 按 Z-order 枚举当前桌面可见顶层窗口（自动过滤 Lukit 自身与 UWP 隐身窗口），供截图智能窗口吸附使用
pub(super) fn list_desktop_windows(include_minimized: bool) -> Vec<DesktopWindowInfo> {
    #[cfg(target_os = "windows")]
    {
        use windows_sys::Win32::Foundation::{BOOL, HWND, LPARAM};
        use windows_sys::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            EnumWindows, GetWindowLongW, GetWindowThreadProcessId, IsIconic, IsWindowVisible,
            GWL_EXSTYLE, WS_EX_TOOLWINDOW,
        };

        struct EnumCtx {
            self_pid: u32,
            include_minimized: bool,
            items: Vec<DesktopWindowInfo>,
        }

        unsafe extern "system" fn enum_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
            let ctx = &mut *(lparam as *mut EnumCtx);
            if IsWindowVisible(hwnd) == 0 {
                return 1;
            }
            let mut pid = 0u32;
            GetWindowThreadProcessId(hwnd, &mut pid);
            if pid == ctx.self_pid {
                return 1;
            }
            let ex_style = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
            if (ex_style & WS_EX_TOOLWINDOW) != 0 {
                return 1;
            }
            let is_minimized = IsIconic(hwnd) != 0;
            if is_minimized && !ctx.include_minimized {
                return 1;
            }
            let mut cloaked: u32 = 0;
            let _ = DwmGetWindowAttribute(
                hwnd,
                DWMWA_CLOAKED as u32,
                &mut cloaked as *mut u32 as *mut _,
                std::mem::size_of::<u32>() as u32,
            );
            if cloaked != 0 {
                return 1;
            }
            let Some(bounds) = win_visible_rect(hwnd) else {
                return 1;
            };
            if bounds.width < 8 || bounds.height < 8 {
                return 1;
            }
            let title = win_read_window_text(hwnd);
            if title.is_empty() {
                return 1;
            }
            let z_index = ctx.items.len();
            ctx.items.push(DesktopWindowInfo {
                hwnd: format!("0x{:x}", hwnd as usize),
                title,
                process_name: win_read_process_name(pid),
                bounds,
                z_index,
                is_minimized,
            });
            1
        }

        let mut ctx = EnumCtx {
            self_pid: std::process::id(),
            include_minimized,
            items: Vec::with_capacity(32),
        };
        unsafe {
            EnumWindows(Some(enum_proc), &mut ctx as *mut EnumCtx as LPARAM);
        }
        return ctx.items;
    }

    #[cfg(not(target_os = "windows"))]
    {
        let _ = include_minimized;
        Vec::new()
    }
}

#[cfg(target_os = "windows")]
fn win_is_cloaked(hwnd: windows_sys::Win32::Foundation::HWND) -> bool {
    use windows_sys::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
    let mut cloaked: u32 = 0;
    unsafe {
        let _ = DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED as u32,
            &mut cloaked as *mut u32 as *mut _,
            std::mem::size_of::<u32>() as u32,
        );
    }
    cloaked != 0
}

#[cfg(target_os = "windows")]
fn win_find_external_window_at(
    x: i32,
    y: i32,
    self_pid: u32,
) -> Option<(windows_sys::Win32::Foundation::HWND, u32)> {
    use windows_sys::Win32::Foundation::{HWND, LPARAM};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetWindowLongW, GetWindowThreadProcessId, IsIconic, IsWindowVisible,
        GWL_EXSTYLE, WS_EX_TOOLWINDOW,
    };

    struct FindCtx {
        x: i32,
        y: i32,
        self_pid: u32,
        found: Option<(HWND, u32)>,
    }

    unsafe extern "system" fn enum_proc(hwnd: HWND, lparam: LPARAM) -> i32 {
        let ctx = &mut *(lparam as *mut FindCtx);
        if IsWindowVisible(hwnd) == 0 || IsIconic(hwnd) != 0 || win_is_cloaked(hwnd) {
            return 1;
        }
        let ex_style = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
        if (ex_style & WS_EX_TOOLWINDOW) != 0 {
            return 1;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, &mut pid);
        if pid == 0 || pid == ctx.self_pid {
            return 1;
        }
        if let Some(r) = win_visible_rect(hwnd) {
            if ctx.x >= r.x
                && ctx.x < r.x.saturating_add(r.width as i32)
                && ctx.y >= r.y
                && ctx.y < r.y.saturating_add(r.height as i32)
            {
                ctx.found = Some((hwnd, pid));
                return 0;
            }
        }
        1
    }

    let mut ctx = FindCtx {
        x,
        y,
        self_pid,
        found: None,
    };
    unsafe {
        EnumWindows(Some(enum_proc), &mut ctx as *mut FindCtx as LPARAM);
    }
    ctx.found
}

#[cfg(target_os = "windows")]
fn win_inspect_element_uia(
    x: i32,
    y: i32,
    self_pid: u32,
    fallback_root_hwnd: windows_sys::Win32::Foundation::HWND,
) -> Option<ElementRectInfo> {
    use windows::Win32::Foundation::{HWND as WinHwnd, POINT as WinPoint};
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER,
        COINIT_MULTITHREADED,
    };
    use windows::Win32::UI::Accessibility::{
        CUIAutomation, IUIAutomation, IUIAutomationElement,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetAncestor, GA_ROOT};

    struct ComGuard(bool);
    impl Drop for ComGuard {
        fn drop(&mut self) {
            if self.0 {
                unsafe { CoUninitialize() };
            }
        }
    }

    unsafe {
        let hr = CoInitializeEx(None, COINIT_MULTITHREADED);
        let _guard = ComGuard(hr.is_ok());

        let uia: IUIAutomation =
            CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).ok()?;
        let mut elem: IUIAutomationElement = uia.ElementFromPoint(WinPoint { x, y }).ok()?;
        let mut pid = elem
            .CurrentProcessId()
            .ok()
            .filter(|p| *p > 0)
            .map(|p| p as u32)
            .unwrap_or(0);

        // 若全屏截图遮罩处于前台导致 ElementFromPoint 命中 Lukit 自身进程，
        // 则按 Z-Order 穿透找到下方第一个外部窗口，并沿 UIA ControlViewWalker 向下定位最深层包含 (x, y) 的控件
        let mut resolved_root = fallback_root_hwnd;
        if pid == self_pid {
            let (ext_hwnd, ext_pid) = win_find_external_window_at(x, y, self_pid)?;
            resolved_root = ext_hwnd;
            pid = ext_pid;
            elem = uia.ElementFromHandle(WinHwnd(ext_hwnd as _)).ok()?;
            if let Ok(walker) = uia.ControlViewWalker() {
                for _ in 0..10 {
                    let Ok(mut child) = walker.GetFirstChildElement(&elem) else {
                        break;
                    };
                    let mut best_child: Option<(IUIAutomationElement, i64)> = None;
                    let mut scanned = 0usize;
                    loop {
                        if let Ok(r) = child.CurrentBoundingRectangle() {
                            let cw = r.right.saturating_sub(r.left);
                            let ch = r.bottom.saturating_sub(r.top);
                            if cw > 0
                                && ch > 0
                                && x >= r.left
                                && x < r.right
                                && y >= r.top
                                && y < r.bottom
                            {
                                let area = (cw as i64) * (ch as i64);
                                if best_child.as_ref().map(|(_, a)| area < *a).unwrap_or(true) {
                                    best_child = Some((child.clone(), area));
                                }
                            }
                        }
                        scanned += 1;
                        if scanned >= 96 {
                            break;
                        }
                        match walker.GetNextSiblingElement(&child) {
                            Ok(next) => child = next,
                            Err(_) => break,
                        }
                    }
                    if let Some((next_elem, _)) = best_child {
                        elem = next_elem;
                    } else {
                        break;
                    }
                }
            }
        }

        let rect = elem.CurrentBoundingRectangle().ok()?;
        let ew = rect.right.saturating_sub(rect.left);
        let eh = rect.bottom.saturating_sub(rect.top);
        if ew <= 0 || eh <= 0 {
            return None;
        }

        let native_hwnd = elem
            .CurrentNativeWindowHandle()
            .ok()
            .map(|h| h.0 as windows_sys::Win32::Foundation::HWND)
            .filter(|h| !h.is_null());
        let root_hwnd = if let Some(nh) = native_hwnd {
            let root = GetAncestor(nh, GA_ROOT);
            if root.is_null() { nh } else { root }
        } else {
            resolved_root
        };

        let bounds = window::DisplayRect {
            x: rect.left,
            y: rect.top,
            width: ew as u32,
            height: eh as u32,
        };
        let window_bounds = if !root_hwnd.is_null() {
            win_visible_rect(root_hwnd).unwrap_or(bounds)
        } else {
            bounds
        };

        let mut title = elem
            .CurrentName()
            .ok()
            .map(|s| s.to_string())
            .unwrap_or_default();
        if title.is_empty() && !root_hwnd.is_null() {
            title = win_read_window_text(root_hwnd);
        }
        let class_name = elem
            .CurrentClassName()
            .ok()
            .map(|s| s.to_string())
            .unwrap_or_default();
        let hwnd_val = native_hwnd.unwrap_or(root_hwnd);

        Some(ElementRectInfo {
            hwnd: format!("0x{:x}", hwnd_val as usize),
            title,
            class_name,
            process_name: win_read_process_name(pid),
            bounds,
            window_bounds,
            source: "uia".to_string(),
        })
    }
}

/// 探测指定物理屏幕坐标下的最深层可见 UI 元素与所属顶层窗口矩形（Windows 优先 UI Automation 且自动穿透 Lukit 自身遮罩，回退 Win32 子控件）
pub(super) fn inspect_element_at(x: i32, y: i32) -> Option<ElementRectInfo> {
    #[cfg(target_os = "windows")]
    {
        use windows_sys::Win32::Foundation::{POINT, RECT};
        use windows_sys::Win32::Graphics::Gdi::ScreenToClient;
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            GetAncestor, GetWindowRect, GetWindowThreadProcessId, RealChildWindowFromPoint,
            WindowFromPoint, GA_ROOT,
        };

        unsafe {
            let self_pid = std::process::id();
            let pt = POINT { x, y };
            let mut target = WindowFromPoint(pt);
            let mut root_hwnd = if target.is_null() {
                std::ptr::null_mut()
            } else {
                let root = GetAncestor(target, GA_ROOT);
                if root.is_null() { target } else { root }
            };

            if !root_hwnd.is_null() {
                let mut hit_pid = 0u32;
                GetWindowThreadProcessId(root_hwnd, &mut hit_pid);
                if hit_pid == self_pid {
                    if let Some((ext_hwnd, _)) = win_find_external_window_at(x, y, self_pid) {
                        target = ext_hwnd;
                        root_hwnd = ext_hwnd;
                    } else {
                        target = std::ptr::null_mut();
                        root_hwnd = std::ptr::null_mut();
                    }
                }
            }

            // 优先尝试 Windows UI Automation（支持 Chrome/Edge/Electron/VS Code/WebView2/WPF/UWP 元素级吸附，并自动穿透自身遮罩）
            if let Some(uia_info) = win_inspect_element_uia(x, y, self_pid, root_hwnd) {
                return Some(uia_info);
            }

            if target.is_null() {
                return None;
            }

            // 回退至 Win32 向下探测最深层子控件
            for _ in 0..8 {
                let mut client_pt = pt;
                if ScreenToClient(target, &mut client_pt) == 0 {
                    break;
                }
                let child = RealChildWindowFromPoint(target, client_pt);
                if child.is_null() || child == target {
                    break;
                }
                target = child;
            }

            let mut elem_rect: RECT = std::mem::zeroed();
            if GetWindowRect(target, &mut elem_rect) == 0 {
                return None;
            }
            let ew = elem_rect.right.saturating_sub(elem_rect.left);
            let eh = elem_rect.bottom.saturating_sub(elem_rect.top);
            if ew <= 0 || eh <= 0 {
                return None;
            }
            let bounds = window::DisplayRect {
                x: elem_rect.left,
                y: elem_rect.top,
                width: ew as u32,
                height: eh as u32,
            };
            let window_bounds = win_visible_rect(root_hwnd).unwrap_or(bounds);
            let mut pid = 0u32;
            GetWindowThreadProcessId(root_hwnd, &mut pid);
            let mut title = win_read_window_text(target);
            if title.is_empty() {
                title = win_read_window_text(root_hwnd);
            }
            return Some(ElementRectInfo {
                hwnd: format!("0x{:x}", target as usize),
                title,
                class_name: win_read_class_name(target),
                process_name: win_read_process_name(pid),
                bounds,
                window_bounds,
                source: "win32".to_string(),
            });
        }
    }

    #[cfg(not(target_os = "windows"))]
    {
        let _ = (x, y);
        None
    }
}


/// 跨平台模拟受控鼠标滚轮事件（供长截图自动滚动使用，需 input.simulate 权限）
pub(super) fn simulate_mouse_wheel(
    x: Option<i32>,
    y: Option<i32>,
    delta_y: i32,
    delta_x: i32,
) -> LukitResult<()> {
    let dy = delta_y.clamp(-2400, 2400);
    let dx = delta_x.clamp(-2400, 2400);
    if dy == 0 && dx == 0 {
        return Ok(());
    }

    #[cfg(target_os = "windows")]
    {
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
            SendInput, INPUT, INPUT_0, INPUT_MOUSE, MOUSEEVENTF_HWHEEL, MOUSEEVENTF_WHEEL,
            MOUSEINPUT,
        };
        use windows_sys::Win32::UI::WindowsAndMessaging::SetCursorPos;

        unsafe {
            if let (Some(px), Some(py)) = (x, y) {
                let _ = SetCursorPos(px, py);
            }
            let mut inputs: Vec<INPUT> = Vec::with_capacity(2);
            if dy != 0 {
                inputs.push(INPUT {
                    r#type: INPUT_MOUSE,
                    Anonymous: INPUT_0 {
                        mi: MOUSEINPUT {
                            dx: 0,
                            dy: 0,
                            mouseData: dy as u32,
                            dwFlags: MOUSEEVENTF_WHEEL,
                            time: 0,
                            dwExtraInfo: 0,
                        },
                    },
                });
            }
            if dx != 0 {
                inputs.push(INPUT {
                    r#type: INPUT_MOUSE,
                    Anonymous: INPUT_0 {
                        mi: MOUSEINPUT {
                            dx: 0,
                            dy: 0,
                            mouseData: dx as u32,
                            dwFlags: MOUSEEVENTF_HWHEEL,
                            time: 0,
                            dwExtraInfo: 0,
                        },
                    },
                });
            }
            let sent = SendInput(
                inputs.len() as u32,
                inputs.as_ptr(),
                std::mem::size_of::<INPUT>() as i32,
            );
            if sent != inputs.len() as u32 {
                return Err(LukitError::InvalidPluginAction(
                    "模拟鼠标滚轮事件未能完整发送".into(),
                ));
            }
        }
        return Ok(());
    }

    #[cfg(not(target_os = "windows"))]
    {
        let _ = (x, y, dy, dx);
        Err(LukitError::InvalidPluginAction(
            "当前平台暂不支持模拟鼠标滚轮注入".into(),
        ))
    }
}

/// 弹出原生系统文件夹选择框（用于授权目录静默保存）
pub(super) fn pick_directory(title: Option<&str>) -> LukitResult<Option<PathBuf>> {
    #[cfg(target_os = "windows")]
    {
        use windows::core::HSTRING;
        use windows::Win32::Foundation::HWND;
        use windows::Win32::System::Com::{
            CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER,
            COINIT_APARTMENTTHREADED,
        };
        use windows::Win32::UI::Shell::{
            FileOpenDialog, IFileOpenDialog, FOS_FORCEFILESYSTEM, FOS_PATHMUSTEXIST,
            FOS_PICKFOLDERS, SIGDN_FILESYSPATH,
        };

        let _modal_guard = crate::window::enter_modal_dialog();
        unsafe {
            let co_hr = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let need_uninit = co_hr.is_ok();
            let result = (|| -> LukitResult<Option<PathBuf>> {
                let dialog: IFileOpenDialog =
                    CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).map_err(|e| {
                        LukitError::InvalidPluginAction(format!("创建系统目录选择框失败：{e}"))
                    })?;
                let opts = dialog.GetOptions().map_err(|e| {
                    LukitError::InvalidPluginAction(format!("读取目录选择框选项失败：{e}"))
                })?;
                dialog
                    .SetOptions(opts | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM | FOS_PATHMUSTEXIST)
                    .map_err(|e| {
                        LukitError::InvalidPluginAction(format!("设置目录选择框选项失败：{e}"))
                    })?;
                if let Some(t) = title.map(str::trim).filter(|s| !s.is_empty()) {
                    let _ = dialog.SetTitle(&HSTRING::from(t));
                }
                let owner = HWND(crate::window::active_dialog_owner_hwnd() as _);
                if dialog.Show(Some(owner)).is_err() {
                    return Ok(None);
                }
                let item = dialog.GetResult().map_err(|e| {
                    LukitError::InvalidPluginAction(format!("读取所选目录失败：{e}"))
                })?;
                let raw = item.GetDisplayName(SIGDN_FILESYSPATH).map_err(|e| {
                    LukitError::InvalidPluginAction(format!("读取所选目录路径失败：{e}"))
                })?;
                let path_str = raw.to_string().unwrap_or_default();
                windows::Win32::System::Com::CoTaskMemFree(Some(raw.0 as *const _));
                if path_str.is_empty() {
                    Ok(None)
                } else {
                    Ok(Some(PathBuf::from(path_str)))
                }
            })();
            if need_uninit {
                CoUninitialize();
            }
            return result;
        }
    }

    #[cfg(target_os = "macos")]
    {
        let _modal_guard = crate::window::enter_modal_dialog();
        let prompt = title.unwrap_or("选择保存目录").replace('"', "\\\"");
        let script = format!("POSIX path of (choose folder with prompt \"{prompt}\")");
        let out = Command::new("osascript").args(["-e", &script]).output()?;
        if !out.status.success() {
            return Ok(None);
        }
        let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
        return Ok(if s.is_empty() { None } else { Some(PathBuf::from(s)) });
    }

    #[cfg(target_os = "linux")]
    {
        let _modal_guard = crate::window::enter_modal_dialog();
        let mut cmd = Command::new("zenity");
        cmd.args(["--file-selection", "--directory"]);
        if let Some(t) = title {
            cmd.arg(format!("--title={t}"));
        }
        let out = cmd.output().map_err(|_| {
            LukitError::InvalidPluginAction("Linux 目录选择框需要安装 zenity".into())
        })?;
        if !out.status.success() {
            return Ok(None);
        }
        let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
        return Ok(if s.is_empty() { None } else { Some(PathBuf::from(s)) });
    }

    #[allow(unreachable_code)]
    Ok(None)
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct AuthorizedDirEntry {
    pub dir_id: String,
    pub path: String,
    pub name: String,
    pub created_at: u64,
}

fn authorized_dirs_file(paths: &LukitPaths, plugin_id: &str) -> PathBuf {
    paths.plugin_dir(plugin_id).join("authorized-dirs.json")
}

pub(super) fn list_authorized_dirs(
    paths: &LukitPaths,
    plugin_id: &str,
) -> LukitResult<Vec<AuthorizedDirEntry>> {
    let f = authorized_dirs_file(paths, plugin_id);
    if !f.exists() {
        return Ok(Vec::new());
    }
    let raw = fs::read_to_string(&f)?;
    let items: Vec<AuthorizedDirEntry> = serde_json::from_str(&raw).unwrap_or_default();
    Ok(items)
}

fn save_authorized_dirs(
    paths: &LukitPaths,
    plugin_id: &str,
    items: &[AuthorizedDirEntry],
) -> LukitResult<()> {
    let f = authorized_dirs_file(paths, plugin_id);
    let bytes = serde_json::to_vec_pretty(items)?;
    write_bytes_atomic(&f, &bytes)
}

pub(super) fn register_authorized_dir(
    paths: &LukitPaths,
    plugin_id: &str,
    dir: &Path,
) -> LukitResult<AuthorizedDirEntry> {
    let canonical = fs::canonicalize(dir).map_err(|e| {
        LukitError::InvalidPluginAction(format!("授权目录无效或不存在：{e}"))
    })?;
    if !canonical.is_dir() {
        return Err(LukitError::InvalidPluginAction("所选路径不是有效文件夹".into()));
    }
    let path_str = canonical.to_string_lossy().to_string();
    let name = canonical
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(&path_str)
        .to_string();
    let mut items = list_authorized_dirs(paths, plugin_id)?;
    if let Some(existing) = items.iter().find(|i| i.path == path_str) {
        return Ok(existing.clone());
    }
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    let entry = AuthorizedDirEntry {
        dir_id: format!("d{ts}"),
        path: path_str,
        name,
        created_at: ts,
    };
    items.push(entry.clone());
    if items.len() > 16 {
        let excess = items.len() - 16;
        items.drain(0..excess);
    }
    save_authorized_dirs(paths, plugin_id, &items)?;
    Ok(entry)
}

pub(super) fn revoke_authorized_dir(
    paths: &LukitPaths,
    plugin_id: &str,
    dir_id: &str,
) -> LukitResult<bool> {
    let mut items = list_authorized_dirs(paths, plugin_id)?;
    let before = items.len();
    items.retain(|i| i.dir_id != dir_id);
    let removed = items.len() < before;
    if removed {
        save_authorized_dirs(paths, plugin_id, &items)?;
    }
    Ok(removed)
}

fn sanitize_single_file_name(raw: &str) -> LukitResult<String> {
    let name = raw.trim();
    if name.is_empty()
        || name.len() > 200
        || name == "."
        || name == ".."
        || name.contains('/')
        || name.contains('\\')
        || name.contains("..")
        || name.chars().any(|c| c.is_control() || matches!(c, '<' | '>' | ':' | '"' | '|' | '?' | '*'))
    {
        return Err(LukitError::InvalidPluginAction(
            "文件名不合法：必须是单个安全文件名且不含路径分隔符".into(),
        ));
    }
    Ok(name.to_string())
}

pub(super) fn write_file_in_authorized_dir(
    paths: &LukitPaths,
    plugin_id: &str,
    dir_id: &str,
    raw_file_name: &str,
    bytes: &[u8],
    overwrite: bool,
) -> LukitResult<(PathBuf, String, usize)> {
    const MAX_WRITE_BYTES: usize = 50 * 1024 * 1024;
    if bytes.len() > MAX_WRITE_BYTES {
        return Err(LukitError::InvalidPluginAction(
            "单次写入文件超过 50 MB 上限".into(),
        ));
    }
    let items = list_authorized_dirs(paths, plugin_id)?;
    let entry = items
        .into_iter()
        .find(|i| i.dir_id == dir_id)
        .ok_or_else(|| {
            LukitError::PermissionDenied {
                plugin_id: plugin_id.to_string(),
                permission: format!("fs.writeAuthorizedFile(unregistered dirId: {dir_id})"),
            }
        })?;
    let dir_path = fs::canonicalize(&entry.path).map_err(|_| {
        LukitError::InvalidPluginAction("已授权的保存目录已失效，请重新选择".into())
    })?;
    if !dir_path.is_dir() {
        return Err(LukitError::InvalidPluginAction("已授权路径不是文件夹".into()));
    }

    let safe_name = sanitize_single_file_name(raw_file_name)?;
    let mut final_name = safe_name.clone();
    let mut target = dir_path.join(&final_name);
    if !overwrite && target.exists() {
        let stem = Path::new(&safe_name)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("file");
        let ext = Path::new(&safe_name)
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| format!(".{e}"))
            .unwrap_or_default();
        for idx in 1..=999 {
            let candidate_name = format!("{stem}_{idx}{ext}");
            let candidate = dir_path.join(&candidate_name);
            if !candidate.exists() {
                final_name = candidate_name;
                target = candidate;
                break;
            }
        }
    }
    write_bytes_atomic(&target, bytes)?;
    Ok((target, final_name, bytes.len()))
}


#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FullscreenStateInfo {
    pub fullscreen: bool,
    pub state: String,
    pub supported: bool,
}

/// 查询当前桌面是否存在全屏独占/演示/忙碌应用（Windows 基于 SHQueryUserNotificationState）
pub fn get_fullscreen_state() -> FullscreenStateInfo {
    #[cfg(target_os = "windows")]
    {
        use windows_sys::Win32::UI::Shell::{
            SHQueryUserNotificationState, QUNS_ACCEPTS_NOTIFICATIONS, QUNS_APP, QUNS_BUSY,
            QUNS_NOT_PRESENT, QUNS_PRESENTATION_MODE, QUNS_QUIET_TIME,
            QUNS_RUNNING_D3D_FULL_SCREEN,
        };
        let mut quns: i32 = 0;
        let hr = unsafe { SHQueryUserNotificationState(&mut quns) };
        if hr >= 0 {
            let (fullscreen, state) = match quns {
                x if x == QUNS_RUNNING_D3D_FULL_SCREEN => (true, "running_d3d_fullscreen"),
                x if x == QUNS_PRESENTATION_MODE => (true, "presentation_mode"),
                x if x == QUNS_BUSY => (true, "busy"),
                x if x == QUNS_NOT_PRESENT => (false, "not_present"),
                x if x == QUNS_ACCEPTS_NOTIFICATIONS => (false, "accepts_notifications"),
                x if x == QUNS_QUIET_TIME => (false, "quiet_time"),
                x if x == QUNS_APP => (false, "app"),
                _ => (false, "unknown"),
            };
            return FullscreenStateInfo {
                fullscreen,
                state: state.to_string(),
                supported: true,
            };
        }
        return FullscreenStateInfo {
            fullscreen: false,
            state: "error".to_string(),
            supported: true,
        };
    }

    #[cfg(not(target_os = "windows"))]
    {
        FullscreenStateInfo {
            fullscreen: false,
            state: "unsupported".to_string(),
            supported: false,
        }
    }
}

pub const EVENT_FULLSCREEN_CHANGED: &str = "lukit://fullscreen-changed";

/// 启动 1Hz 后台全屏状态监听器，状态变化时广播给主窗口和全部插件独立窗口
pub fn start_fullscreen_watcher(app: tauri::AppHandle) {
    use std::sync::atomic::{AtomicBool, Ordering};
    use tauri::{Emitter, Manager};

    static STARTED: AtomicBool = AtomicBool::new(false);
    if STARTED.swap(true, Ordering::AcqRel) {
        return;
    }

    let _ = std::thread::Builder::new()
        .name("lukit-fullscreen-watcher".into())
        .spawn(move || {
            let mut last = get_fullscreen_state();
            loop {
                std::thread::sleep(std::time::Duration::from_millis(1000));
                let cur = get_fullscreen_state();
                if cur.fullscreen != last.fullscreen || cur.state != last.state {
                    last = cur.clone();
                    let payload = serde_json::json!({
                        "protocolVersion": 2,
                        "type": "lukit:fullscreen-changed",
                        "fullscreen": cur.fullscreen,
                        "state": cur.state,
                        "supported": cur.supported,
                    });
                    if let Some(main) = app.get_webview_window(crate::window::MAIN_WINDOW_LABEL) {
                        let _ = main.emit(EVENT_FULLSCREEN_CHANGED, payload.clone());
                    }
                    for (label, win) in app.webview_windows() {
                        if label.starts_with(crate::window::PLUGIN_WIN_PREFIX) {
                            crate::window::dispatch_plugin_window_message(&win, &payload);
                        }
                    }
                    crate::plugin::sidecar_sessions::broadcast_host_event_to_sidecars(
                        None,
                        "fullscreen-changed",
                        serde_json::json!({
                            "fullscreen": cur.fullscreen,
                            "state": cur.state,
                            "supported": cur.supported,
                        }),
                    );
                }
            }
        });
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RectBox {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskbarRectInfo {
    pub supported: bool,
    pub found: bool,
    pub edge: String,
    pub auto_hide: bool,
    pub scale_factor: f64,
    pub bounds: Option<RectBox>,
    pub physical_bounds: Option<RectBox>,
    pub tray_notify_bounds: Option<RectBox>,
    pub physical_tray_notify_bounds: Option<RectBox>,
    pub suggested_overlay_bounds: Option<RectBox>,
}

/// 探测主任务栏与托盘通知区坐标（Windows 基于 Shell_TrayWnd / TrayNotifyWnd / SHAppBarMessage）
pub fn get_taskbar_rect() -> TaskbarRectInfo {
    #[cfg(target_os = "windows")]
    {
        use windows_sys::Win32::Foundation::RECT;
        use windows_sys::Win32::Graphics::Gdi::{
            GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTOPRIMARY,
        };
        use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
        use windows_sys::Win32::UI::Shell::{
            SHAppBarMessage, ABM_GETSTATE, ABS_AUTOHIDE, APPBARDATA,
        };
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            FindWindowExW, FindWindowW, GetWindowRect,
        };

        fn wide_null(s: &str) -> Vec<u16> {
            s.encode_utf16().chain(std::iter::once(0)).collect()
        }

        fn rect_to_box(r: &RECT) -> RectBox {
            RectBox {
                x: r.left,
                y: r.top,
                width: (r.right - r.left).max(0),
                height: (r.bottom - r.top).max(0),
            }
        }

        fn scale_box(b: &RectBox, scale: f64) -> RectBox {
            RectBox {
                x: (b.x as f64 / scale).round() as i32,
                y: (b.y as f64 / scale).round() as i32,
                width: (b.width as f64 / scale).round() as i32,
                height: (b.height as f64 / scale).round() as i32,
            }
        }

        let class_tray = wide_null("Shell_TrayWnd");
        let hwnd = unsafe { FindWindowW(class_tray.as_ptr(), std::ptr::null()) };
        if hwnd.is_null() {
            return TaskbarRectInfo {
                supported: true,
                found: false,
                edge: "bottom".into(),
                auto_hide: false,
                scale_factor: 1.0,
                bounds: None,
                physical_bounds: None,
                tray_notify_bounds: None,
                physical_tray_notify_bounds: None,
                suggested_overlay_bounds: None,
            };
        }

        let dpi = unsafe { GetDpiForWindow(hwnd) };
        let scale = if dpi > 0 { dpi as f64 / 96.0 } else { 1.0 };

        let mut tb_rect: RECT = unsafe { std::mem::zeroed() };
        let got_rect = unsafe { GetWindowRect(hwnd, &mut tb_rect) } != 0;
        let phys_tb = if got_rect {
            Some(rect_to_box(&tb_rect))
        } else {
            None
        };

        let mut mi: MONITORINFO = unsafe { std::mem::zeroed() };
        mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        let hmon = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTOPRIMARY) };
        let got_mon = !hmon.is_null() && unsafe { GetMonitorInfoW(hmon, &mut mi) } != 0;

        let edge = if let (Some(tb), true) = (&phys_tb, got_mon) {
            let mon_w = (mi.rcMonitor.right - mi.rcMonitor.left).max(1);
            let mon_h = (mi.rcMonitor.bottom - mi.rcMonitor.top).max(1);
            if tb.width >= tb.height {
                if tb.y <= mi.rcMonitor.top + mon_h / 4 {
                    "top"
                } else {
                    "bottom"
                }
            } else if tb.x <= mi.rcMonitor.left + mon_w / 4 {
                "left"
            } else {
                "right"
            }
        } else {
            "bottom"
        };

        let mut abd: APPBARDATA = unsafe { std::mem::zeroed() };
        abd.cbSize = std::mem::size_of::<APPBARDATA>() as u32;
        abd.hWnd = hwnd;
        let state_flags = unsafe { SHAppBarMessage(ABM_GETSTATE, &mut abd) };
        let auto_hide = (state_flags & (ABS_AUTOHIDE as usize)) != 0;

        let class_notify = wide_null("TrayNotifyWnd");
        let notify_hwnd = unsafe {
            FindWindowExW(
                hwnd,
                std::ptr::null_mut(),
                class_notify.as_ptr(),
                std::ptr::null(),
            )
        };
        let phys_notify = if !notify_hwnd.is_null() {
            let mut nr: RECT = unsafe { std::mem::zeroed() };
            if unsafe { GetWindowRect(notify_hwnd, &mut nr) } != 0 {
                Some(rect_to_box(&nr))
            } else {
                None
            }
        } else {
            None
        };

        let logical_tb = phys_tb.as_ref().map(|b| scale_box(b, scale));
        let logical_notify = phys_notify.as_ref().map(|b| scale_box(b, scale));

        let suggested_overlay = match (&logical_tb, &logical_notify) {
            (Some(tb), Some(notify)) if edge == "bottom" || edge == "top" => {
                let w = 180.min((notify.x - tb.x).max(96));
                let h = (tb.height - 6).clamp(24, 48);
                Some(RectBox {
                    x: (notify.x - w - 8).max(tb.x + 4),
                    y: tb.y + (tb.height - h) / 2,
                    width: w,
                    height: h,
                })
            }
            (Some(tb), Some(notify)) => {
                let w = (tb.width - 4).clamp(48, 120);
                let h = 48;
                Some(RectBox {
                    x: tb.x + (tb.width - w) / 2,
                    y: (notify.y - h - 8).max(tb.y + 4),
                    width: w,
                    height: h,
                })
            }
            (Some(tb), None) => Some(RectBox {
                x: tb.x + (tb.width - 180).max(0),
                y: tb.y + 4,
                width: 180.min(tb.width.max(24)),
                height: (tb.height - 8).clamp(24, 48),
            }),
            _ => None,
        };

        return TaskbarRectInfo {
            supported: true,
            found: true,
            edge: edge.to_string(),
            auto_hide,
            scale_factor: scale,
            bounds: logical_tb,
            physical_bounds: phys_tb,
            tray_notify_bounds: logical_notify,
            physical_tray_notify_bounds: phys_notify,
            suggested_overlay_bounds: suggested_overlay,
        };
    }

    #[cfg(not(target_os = "windows"))]
    {
        TaskbarRectInfo {
            supported: false,
            found: false,
            edge: "bottom".into(),
            auto_hide: false,
            scale_factor: 1.0,
            bounds: None,
            physical_bounds: None,
            tray_notify_bounds: None,
            physical_tray_notify_bounds: None,
            suggested_overlay_bounds: None,
        }
    }
}


#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskbarAppearanceInfo {
    pub supported: bool,
    /// 系统任务栏主题："dark" | "light"（对应 Windows SystemUsesLightTheme）
    pub taskbar_theme: String,
    /// 应用主题："dark" | "light"（对应 Windows AppsUseLightTheme）
    pub apps_theme: String,
    /// 是否开启任务栏/系统透明效果（EnableTransparency）
    pub transparency_enabled: bool,
    /// 是否在任务栏上显示强调色（ColorPrevalence）
    pub accent_on_taskbar: bool,
    /// 当前系统强调色（#RRGGBB）
    pub accent_color: Option<String>,
}

/// 读取当前 Windows 任务栏深浅色、透明开关与系统强调色（适配 Win10/Win11 混合主题）
pub fn get_taskbar_appearance() -> TaskbarAppearanceInfo {
    #[cfg(target_os = "windows")]
    {
        use windows_sys::Win32::System::Registry::{
            RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD,
        };

        fn wide_null(s: &str) -> Vec<u16> {
            s.encode_utf16().chain(std::iter::once(0)).collect()
        }

        fn read_hkcu_dword(subkey: &str, value_name: &str) -> Option<u32> {
            let sub = wide_null(subkey);
            let val = wide_null(value_name);
            let mut data: u32 = 0;
            let mut size: u32 = std::mem::size_of::<u32>() as u32;
            let status = unsafe {
                RegGetValueW(
                    HKEY_CURRENT_USER,
                    sub.as_ptr(),
                    val.as_ptr(),
                    RRF_RT_REG_DWORD,
                    std::ptr::null_mut(),
                    (&mut data as *mut u32).cast(),
                    &mut size,
                )
            };
            if status == 0 {
                Some(data)
            } else {
                None
            }
        }

        const PERSONALIZE: &str = r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize";
        const DWM_KEY: &str = r"Software\Microsoft\Windows\DWM";

        let sys_light = read_hkcu_dword(PERSONALIZE, "SystemUsesLightTheme").unwrap_or(0) != 0;
        let apps_light = read_hkcu_dword(PERSONALIZE, "AppsUseLightTheme").unwrap_or(0) != 0;
        let transparency = read_hkcu_dword(PERSONALIZE, "EnableTransparency").unwrap_or(1) != 0;
        let color_prevalence = read_hkcu_dword(PERSONALIZE, "ColorPrevalence").unwrap_or(0) != 0;

        let accent_color = read_hkcu_dword(DWM_KEY, "ColorizationColor").map(|argb| {
            let r = (argb >> 16) & 0xFF;
            let g = (argb >> 8) & 0xFF;
            let b = argb & 0xFF;
            format!("#{r:02X}{g:02X}{b:02X}")
        });

        return TaskbarAppearanceInfo {
            supported: true,
            taskbar_theme: if sys_light { "light" } else { "dark" }.to_string(),
            apps_theme: if apps_light { "light" } else { "dark" }.to_string(),
            transparency_enabled: transparency,
            accent_on_taskbar: color_prevalence,
            accent_color,
        };
    }

    #[cfg(not(target_os = "windows"))]
    {
        TaskbarAppearanceInfo {
            supported: false,
            taskbar_theme: "dark".to_string(),
            apps_theme: "dark".to_string(),
            transparency_enabled: true,
            accent_on_taskbar: false,
            accent_color: None,
        }
    }
}

pub const EVENT_DISPLAY_CHANGED: &str = "lukit://display-changed";
pub const EVENT_POWER_EVENT: &str = "lukit://power-event";

fn broadcast_system_event(app: &tauri::AppHandle, tauri_event: &str, payload: serde_json::Value) {
    use tauri::{Emitter, Manager};
    if let Some(main) = app.get_webview_window(crate::window::MAIN_WINDOW_LABEL) {
        let _ = main.emit(tauri_event, payload.clone());
    }
    for (label, win) in app.webview_windows() {
        if label.starts_with(crate::window::PLUGIN_WIN_PREFIX) {
            crate::window::dispatch_plugin_window_message(&win, &payload);
        }
    }
    let sidecar_ev = match tauri_event {
        EVENT_POWER_EVENT => Some("power-event"),
        EVENT_DISPLAY_CHANGED => Some("display-changed"),
        _ => None,
    };
    if let Some(ev_name) = sidecar_ev {
        crate::plugin::sidecar_sessions::broadcast_host_event_to_sidecars(None, ev_name, payload);
    }
}

/// 启动 Windows 系统级消息监听线程（监听休眠/唤醒 WM_POWERBROADCAST、显示器/DPI/主题变化 WM_DISPLAYCHANGE & WM_SETTINGCHANGE）
pub fn start_system_event_watchers(app: tauri::AppHandle) {
    use std::sync::atomic::{AtomicBool, Ordering};

    static STARTED: AtomicBool = AtomicBool::new(false);
    if STARTED.swap(true, Ordering::AcqRel) {
        return;
    }

    #[cfg(target_os = "windows")]
    {
        use std::sync::OnceLock;
        use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
        use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            CreateWindowExW, DefWindowProcW, DispatchMessageW, GetMessageW, RegisterClassW,
            TranslateMessage, MSG, WM_DISPLAYCHANGE, WM_DPICHANGED, WM_POWERBROADCAST,
            WM_SETTINGCHANGE, WNDCLASSW,
        };

        const PBT_APMSUSPEND: usize = 0x0004;
        const PBT_APMRESUMESUSPEND: usize = 0x0007;
        const PBT_APMPOWERSTATUSCHANGE: usize = 0x000A;
        const PBT_APMRESUMEAUTOMATIC: usize = 0x0012;

        static WATCHER_APP: OnceLock<tauri::AppHandle> = OnceLock::new();
        let _ = WATCHER_APP.set(app);

        unsafe extern "system" fn wnd_proc(
            hwnd: HWND,
            msg: u32,
            wparam: WPARAM,
            lparam: LPARAM,
        ) -> LRESULT {
            if let Some(app_handle) = WATCHER_APP.get() {
                match msg {
                    WM_POWERBROADCAST => {
                        let ev_name = match wparam {
                            PBT_APMSUSPEND => Some("suspend"),
                            PBT_APMRESUMESUSPEND | PBT_APMRESUMEAUTOMATIC => Some("resume"),
                            PBT_APMPOWERSTATUSCHANGE => Some("power-status-change"),
                            _ => None,
                        };
                        if let Some(ev) = ev_name {
                            broadcast_system_event(
                                app_handle,
                                EVENT_POWER_EVENT,
                                serde_json::json!({
                                    "protocolVersion": 2,
                                    "type": "lukit:power-event",
                                    "event": ev,
                                }),
                            );
                        }
                    }
                    WM_DISPLAYCHANGE => {
                        broadcast_system_event(
                            app_handle,
                            EVENT_DISPLAY_CHANGED,
                            serde_json::json!({
                                "protocolVersion": 2,
                                "type": "lukit:display-changed",
                                "reason": "display-change",
                            }),
                        );
                    }
                    WM_DPICHANGED => {
                        broadcast_system_event(
                            app_handle,
                            EVENT_DISPLAY_CHANGED,
                            serde_json::json!({
                                "protocolVersion": 2,
                                "type": "lukit:display-changed",
                                "reason": "dpi-change",
                            }),
                        );
                    }
                    WM_SETTINGCHANGE => {
                        broadcast_system_event(
                            app_handle,
                            EVENT_DISPLAY_CHANGED,
                            serde_json::json!({
                                "protocolVersion": 2,
                                "type": "lukit:display-changed",
                                "reason": "setting-change",
                            }),
                        );
                    }
                    _ => {}
                }
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }

        let _ = std::thread::Builder::new()
            .name("lukit-system-events".into())
            .spawn(move || {
                let class_name: Vec<u16> = "LukitSystemEventWatcher\0".encode_utf16().collect();
                let hinstance = unsafe { GetModuleHandleW(std::ptr::null()) };
                let wc = WNDCLASSW {
                    style: 0,
                    lpfnWndProc: Some(wnd_proc),
                    cbClsExtra: 0,
                    cbWndExtra: 0,
                    hInstance: hinstance,
                    hIcon: std::ptr::null_mut(),
                    hCursor: std::ptr::null_mut(),
                    hbrBackground: std::ptr::null_mut(),
                    lpszMenuName: std::ptr::null(),
                    lpszClassName: class_name.as_ptr(),
                };
                unsafe {
                    RegisterClassW(&wc);
                    // 使用隐藏顶层窗口（而非 HWND_MESSAGE），以便接收系统顶层广播 WM_DISPLAYCHANGE / WM_POWERBROADCAST / WM_SETTINGCHANGE
                    let hwnd = CreateWindowExW(
                        0,
                        class_name.as_ptr(),
                        class_name.as_ptr(),
                        0,
                        0,
                        0,
                        0,
                        0,
                        std::ptr::null_mut(),
                        std::ptr::null_mut(),
                        hinstance,
                        std::ptr::null(),
                    );
                    if !hwnd.is_null() {
                        let mut msg: MSG = std::mem::zeroed();
                        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
                            TranslateMessage(&msg);
                            DispatchMessageW(&msg);
                        }
                    }
                }
            });
    }

    #[cfg(not(target_os = "windows"))]
    {
        let _ = app;
    }
}
