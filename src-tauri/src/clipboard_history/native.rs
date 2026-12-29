use std::fs;
use std::path::Path;

use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use base64::Engine;

use crate::error::{LukitError, LukitResult};
use crate::plugin::gateway::{decode_png_bytes_to_rgba, rgba_to_png_bytes};

use super::store::downscale_rgba_thumbnail;
use super::types::{
    hash_clipboard_files, hash_clipboard_text, sha256_hex, ClipboardCapture, ClipboardFileEntry,
    ClipboardReadOutcome, MAX_IMAGE_BYTES, MAX_IMAGE_FALLBACK_DIMS, MAX_TEXT_BYTES,
};

/// 读取系统剪贴板中的文件列表（Windows 原生 CF_HDROP），区分瞬时占锁（Err）与无文件（Ok(vec![])）
#[cfg(target_os = "windows")]
pub fn try_read_clipboard_files_native() -> Result<Vec<ClipboardFileEntry>, ()> {
    use windows_sys::Win32::System::DataExchange::{
        CloseClipboard, GetClipboardData, IsClipboardFormatAvailable, OpenClipboard,
    };
    use windows_sys::Win32::UI::Shell::{DragQueryFileW, HDROP};

    const CF_HDROP: u32 = 15;
    const MAX_FILES: u32 = 100;

    unsafe {
        if IsClipboardFormatAvailable(CF_HDROP) == 0 {
            return Ok(Vec::new());
        }
        if OpenClipboard(std::ptr::null_mut()) == 0 {
            return Err(());
        }
        let mut out = Vec::new();
        let hglobal = GetClipboardData(CF_HDROP);
        if !hglobal.is_null() {
            let hdrop = hglobal as HDROP;
            let count = DragQueryFileW(hdrop, u32::MAX, std::ptr::null_mut(), 0);
            for i in 0..count.min(MAX_FILES) {
                let len = DragQueryFileW(hdrop, i, std::ptr::null_mut(), 0);
                if len == 0 {
                    continue;
                }
                let mut buf = vec![0u16; (len + 1) as usize];
                let copied = DragQueryFileW(hdrop, i, buf.as_mut_ptr(), len + 1);
                if copied > 0 {
                    let path = String::from_utf16_lossy(&buf[..copied as usize]);
                    if !path.trim().is_empty() {
                        out.push(ClipboardFileEntry::from_path(path));
                    }
                }
            }
        }
        let _ = CloseClipboard();
        Ok(out)
    }
}

#[cfg(not(target_os = "windows"))]
pub fn try_read_clipboard_files_native() -> Result<Vec<ClipboardFileEntry>, ()> {
    Ok(Vec::new())
}

/// 读取系统剪贴板中的文件列表（容错封装，供外部查询复用）
pub fn read_clipboard_files_native() -> Vec<ClipboardFileEntry> {
    try_read_clipboard_files_native().unwrap_or_default()
}

/// 将本地文件路径列表写回系统剪贴板（Windows 原生 CF_HDROP），使资源管理器/微信等可直接粘贴文件
#[cfg(target_os = "windows")]
pub fn write_clipboard_files_native(paths: &[String]) -> LukitResult<()> {
    use std::ffi::OsStr;
    use std::mem::size_of;
    use std::os::windows::ffi::OsStrExt;
    use std::time::Duration;
    use windows_sys::Win32::Foundation::{GlobalFree, HANDLE, POINT};
    use windows_sys::Win32::System::DataExchange::{
        CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData,
    };
    use windows_sys::Win32::System::Memory::{
        GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE, GMEM_ZEROINIT,
    };
    use windows_sys::Win32::UI::Shell::DROPFILES;

    const CF_HDROP: u32 = 15;

    let clean_paths: Vec<&str> = paths
        .iter()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .collect();
    if clean_paths.is_empty() {
        return Err(LukitError::Clipboard("没有可写入剪贴板的文件路径".into()));
    }

    // 构造 UTF-16LE 双空终止路径列表（\0 分隔，末尾额外 \0）
    let mut wide_chars: Vec<u16> = Vec::new();
    for p in &clean_paths {
        wide_chars.extend(OsStr::new(p).encode_wide());
        wide_chars.push(0);
    }
    wide_chars.push(0);

    let header_size = size_of::<DROPFILES>();
    let payload_bytes = wide_chars.len() * size_of::<u16>();
    let total_bytes = header_size + payload_bytes;

    unsafe {
        let hglobal = GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, total_bytes);
        if hglobal.is_null() {
            return Err(LukitError::Clipboard("分配剪贴板文件内存失败".into()));
        }
        let ptr = GlobalLock(hglobal) as *mut u8;
        if ptr.is_null() {
            GlobalFree(hglobal);
            return Err(LukitError::Clipboard("锁定剪贴板文件内存失败".into()));
        }

        let header = DROPFILES {
            pFiles: header_size as u32,
            pt: POINT { x: 0, y: 0 },
            fNC: 0,
            fWide: 1,
        };
        std::ptr::copy_nonoverlapping(
            (&header as *const DROPFILES) as *const u8,
            ptr,
            header_size,
        );
        std::ptr::copy_nonoverlapping(
            wide_chars.as_ptr() as *const u8,
            ptr.add(header_size),
            payload_bytes,
        );
        GlobalUnlock(hglobal);

        // 短重试打开剪贴板，避免瞬时占锁导致写入失败
        let mut opened = false;
        for _ in 0..6 {
            if OpenClipboard(std::ptr::null_mut()) != 0 {
                opened = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        if !opened {
            GlobalFree(hglobal);
            return Err(LukitError::Clipboard("无法打开系统剪贴板（正被其他程序占用）".into()));
        }

        if EmptyClipboard() == 0 {
            let _ = CloseClipboard();
            GlobalFree(hglobal);
            return Err(LukitError::Clipboard("清空系统剪贴板失败".into()));
        }

        let res = SetClipboardData(CF_HDROP, hglobal as HANDLE);
        let _ = CloseClipboard();
        if res.is_null() {
            // SetClipboardData 失败时调用方仍拥有 hglobal，需要手动释放
            GlobalFree(hglobal);
            return Err(LukitError::Clipboard("写入系统剪贴板文件列表失败".into()));
        }
        Ok(())
    }
}

#[cfg(not(target_os = "windows"))]
pub fn write_clipboard_files_native(_paths: &[String]) -> LukitResult<()> {
    Err(LukitError::Clipboard("当前平台暂不支持写回剪贴板文件列表".into()))
}

/// 读取 Windows 注册剪贴板格式 "PNG"（兼容仅写入 PNG 格式而非 CF_DIB 的浏览器/设计软件/Electron 应用）
#[cfg(target_os = "windows")]
fn try_read_clipboard_png_format_native() -> Result<Option<(u32, u32, Vec<u8>, Vec<u8>)>, ()> {
    use windows_sys::Win32::System::DataExchange::{
        CloseClipboard, GetClipboardData, IsClipboardFormatAvailable, OpenClipboard,
        RegisterClipboardFormatW,
    };
    use windows_sys::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};

    // "PNG\0" UTF-16
    const PNG_FMT_NAME: [u16; 4] = [b'P' as u16, b'N' as u16, b'G' as u16, 0];

    unsafe {
        let fmt = RegisterClipboardFormatW(PNG_FMT_NAME.as_ptr());
        if fmt == 0 || IsClipboardFormatAvailable(fmt) == 0 {
            return Ok(None);
        }
        if OpenClipboard(std::ptr::null_mut()) == 0 {
            return Err(());
        }
        let hglobal = GetClipboardData(fmt);
        let mut raw_png: Option<Vec<u8>> = None;
        if !hglobal.is_null() {
            let size = GlobalSize(hglobal);
            if size > 8 && size <= MAX_IMAGE_BYTES * 2 {
                let ptr = GlobalLock(hglobal) as *const u8;
                if !ptr.is_null() {
                    let slice = std::slice::from_raw_parts(ptr, size);
                    raw_png = Some(slice.to_vec());
                    GlobalUnlock(hglobal);
                }
            }
        }
        let _ = CloseClipboard();

        let Some(png_bytes) = raw_png else {
            return Ok(None);
        };
        let Ok((w, h, rgba)) = decode_png_bytes_to_rgba(&png_bytes) else {
            return Ok(None);
        };
        if png_bytes.len() <= MAX_IMAGE_BYTES {
            Ok(Some((w, h, png_bytes, rgba)))
        } else if let Some((sw, sh, spng, srgba)) = encode_rgba_within_limit(w, h, &rgba) {
            Ok(Some((sw, sh, spng, srgba)))
        } else {
            Ok(None)
        }
    }
}

#[cfg(not(target_os = "windows"))]
fn try_read_clipboard_png_format_native() -> Result<Option<(u32, u32, Vec<u8>, Vec<u8>)>, ()> {
    Ok(None)
}

/// 将 RGBA 图像编码为不超过 MAX_IMAGE_BYTES 的 PNG；若 2K/4K 原图超限则自动按最大边缩放兜底
fn encode_rgba_within_limit(
    width: u32,
    height: u32,
    rgba: &[u8],
) -> Option<(u32, u32, Vec<u8>, Vec<u8>)> {
    if width == 0 || height == 0 {
        return None;
    }
    if let Ok(png_bytes) = rgba_to_png_bytes(width, height, rgba) {
        if !png_bytes.is_empty() && png_bytes.len() <= MAX_IMAGE_BYTES {
            return Some((width, height, png_bytes, rgba.to_vec()));
        }
    }
    for max_dim in MAX_IMAGE_FALLBACK_DIMS {
        if width <= max_dim && height <= max_dim {
            continue;
        }
        if let Some((tw, th, scaled_rgba)) = downscale_rgba_thumbnail(width, height, rgba, max_dim)
        {
            if let Ok(png_bytes) = rgba_to_png_bytes(tw, th, &scaled_rgba) {
                if !png_bytes.is_empty() && png_bytes.len() <= MAX_IMAGE_BYTES {
                    return Some((tw, th, png_bytes, scaled_rgba));
                }
            }
        }
    }
    None
}

/// 统一读取系统剪贴板图片（优先 arboard CF_DIB，失败时回退 Windows 注册 "PNG" 格式，自动缩放超大截图）
/// 返回 Err(()) 表示剪贴板正被其他进程瞬时占锁，调用方应保留序号等待重试
pub fn read_clipboard_image_native() -> Result<Option<(u32, u32, Vec<u8>, Option<Vec<u8>>)>, ()> {
    let mut clipboard = arboard::Clipboard::new().map_err(|_| ())?;
    if let Ok(img) = clipboard.get_image() {
        let w = img.width as u32;
        let h = img.height as u32;
        if let Some((ew, eh, png_bytes, rgba)) = encode_rgba_within_limit(w, h, &img.bytes) {
            return Ok(Some((ew, eh, png_bytes, Some(rgba))));
        }
    }
    drop(clipboard);

    match try_read_clipboard_png_format_native()? {
        Some((w, h, png_bytes, rgba)) => Ok(Some((w, h, png_bytes, Some(rgba)))),
        None => Ok(None),
    }
}

/// 统一采集当前系统剪贴板内容（优先级：文件 CF_HDROP > 图片 CF_DIB/PNG > 非空文本）
/// - 文件优先：资源管理器复制文件时优先识别为文件列表
/// - 图片优先于文本：避免微信/浏览器/飞书/Word 复制图片时附带 URL/文件名/空串拦截图片采集
/// - 区分 Busy 占锁：防止截图工具刚写入剪贴板时因瞬时占锁永久漏采
pub fn capture_system_clipboard() -> ClipboardReadOutcome {
    match try_read_clipboard_files_native() {
        Err(()) => return ClipboardReadOutcome::Busy,
        Ok(files) if !files.is_empty() => {
            let content_hash = hash_clipboard_files(&files);
            return ClipboardReadOutcome::Captured(ClipboardCapture::Files {
                files,
                content_hash,
            });
        }
        Ok(_) => {}
    }

    match read_clipboard_image_native() {
        Err(()) => return ClipboardReadOutcome::Busy,
        Ok(Some((width, height, png_bytes, rgba_bytes))) => {
            let content_hash = sha256_hex(&png_bytes);
            return ClipboardReadOutcome::Captured(ClipboardCapture::Image {
                width,
                height,
                png_bytes,
                rgba_bytes,
                content_hash,
            });
        }
        Ok(None) => {}
    }

    let Ok(mut clipboard) = arboard::Clipboard::new() else {
        return ClipboardReadOutcome::Busy;
    };
    if let Ok(text) = clipboard.get_text() {
        if !text.is_empty() && text.len() <= MAX_TEXT_BYTES {
            let content_hash = hash_clipboard_text(&text);
            return ClipboardReadOutcome::Captured(ClipboardCapture::Text { text, content_hash });
        }
    }

    ClipboardReadOutcome::Empty
}

/// 统一的图片预览载荷（可供剪贴板历史、搜索框胶囊及后续任意文件/媒体插件复用）
#[derive(Debug, Clone)]
pub struct ImagePreviewData {
    pub width: u32,
    pub height: u32,
    pub mime: &'static str,
    pub bytes: Vec<u8>,
}

impl ImagePreviewData {
    pub fn to_base64(&self) -> String {
        BASE64_STANDARD.encode(&self.bytes)
    }

    pub fn to_data_url(&self) -> String {
        format!("data:{};base64,{}", self.mime, self.to_base64())
    }
}

/// 统一的常见图片扩展名 -> MIME 类型映射（单一事实来源）
pub fn image_mime_for_ext(ext: &str) -> Option<&'static str> {
    match ext.trim().trim_start_matches('.').to_ascii_lowercase().as_str() {
        "png" => Some("image/png"),
        "jpg" | "jpeg" | "jfif" => Some("image/jpeg"),
        "webp" => Some("image/webp"),
        "gif" => Some("image/gif"),
        "bmp" => Some("image/bmp"),
        "svg" => Some("image/svg+xml"),
        "ico" => Some("image/x-icon"),
        "avif" => Some("image/avif"),
        _ => None,
    }
}

/// 统一读取本地图片文件并生成带 MIME 的预览字节：
/// - 读取前先校验文件体积上限，防止大文件撑爆内存；
/// - PNG 在指定 `max_thumb_edge` 时自动等比缩放并回填准确宽高；
/// - 其余常见格式由 WebView2 原生解码，直接返回原始字节与准确 MIME。
pub fn load_local_image_preview(
    path: &Path,
    ext_hint: &str,
    max_bytes: usize,
    max_thumb_edge: Option<u32>,
) -> LukitResult<ImagePreviewData> {
    let ext = if !ext_hint.trim().is_empty() {
        ext_hint.trim().to_string()
    } else {
        path.extension()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_string()
    };
    let mime = image_mime_for_ext(&ext)
        .ok_or_else(|| LukitError::InvalidPluginAction("该文件不是支持预览的图片格式".into()))?;

    let meta = fs::metadata(path)?;
    let len = meta.len();
    if len == 0 || len > max_bytes as u64 {
        return Err(LukitError::InvalidPluginAction(format!(
            "图片文件体积超出预览上限（{} MB）",
            (max_bytes / (1024 * 1024)).max(1)
        )));
    }

    let raw = fs::read(path)?;
    if mime == "image/png" {
        if let Ok((w, h, rgba)) = decode_png_bytes_to_rgba(&raw) {
            if let Some(edge) = max_thumb_edge {
                if w > edge || h > edge {
                    if let Some((tw, th, tr)) = downscale_rgba_thumbnail(w, h, &rgba, edge) {
                        if let Ok(thumb_png) = rgba_to_png_bytes(tw, th, &tr) {
                            return Ok(ImagePreviewData {
                                width: w,
                                height: h,
                                mime,
                                bytes: thumb_png,
                            });
                        }
                    }
                }
            }
            return Ok(ImagePreviewData {
                width: w,
                height: h,
                mime,
                bytes: raw,
            });
        }
    }

    Ok(ImagePreviewData {
        width: 0,
        height: 0,
        mime,
        bytes: raw,
    })
}
