use std::fs;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use base64::Engine;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::error::{LukitError, LukitResult};
use crate::paths::LukitPaths;
use std::borrow::Cow;

use crate::plugin::gateway::{decode_png_bytes_to_rgba, rgba_to_png_bytes};

const MAX_HISTORY_ITEMS: usize = 200;
const MAX_TEXT_BYTES: usize = 512 * 1024;
/// 放宽至 20 MB，配合超大高分屏截图自动缩放兜底，避免 2K/4K 截图被静默丢弃
const MAX_IMAGE_BYTES: usize = 20 * 1024 * 1024;
const MAX_IMAGE_FALLBACK_DIMS: [u32; 2] = [2560, 1920];

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClipboardHistoryItem {
    pub id: String,
    /// "text" | "image" | "files"（可扩展字符串枚举）
    pub kind: String,
    pub content_hash: String,
    #[serde(default)]
    pub text: Option<String>,
    pub preview: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<ClipboardFileEntry>,
    #[serde(default)]
    pub image_file: Option<String>,
    #[serde(default)]
    pub thumb_file: Option<String>,
    #[serde(default)]
    pub width: Option<u32>,
    #[serde(default)]
    pub height: Option<u32>,
    pub size_bytes: usize,
    #[serde(default)]
    pub pinned: bool,
    pub created_at: u64,
    pub updated_at: u64,
}

/// 统一、可扩展的系统剪贴板采集快照（供后台监听、搜索框自动填充/粘贴与插件网关复用）
#[derive(Debug, Clone)]
pub enum ClipboardCapture {
    Files {
        files: Vec<ClipboardFileEntry>,
        content_hash: String,
    },
    Image {
        width: u32,
        height: u32,
        png_bytes: Vec<u8>,
        rgba_bytes: Option<Vec<u8>>,
        content_hash: String,
    },
    Text {
        text: String,
        content_hash: String,
    },
}

impl ClipboardCapture {
    pub fn content_hash(&self) -> &str {
        match self {
            Self::Files { content_hash, .. }
            | Self::Image { content_hash, .. }
            | Self::Text { content_hash, .. } => content_hash,
        }
    }
}

/// 系统剪贴板读取结果：明确区分“成功采集”“剪贴板为空”与“瞬时占锁需重试”
#[derive(Debug)]
pub enum ClipboardReadOutcome {
    Captured(ClipboardCapture),
    Empty,
    Busy,
}

/// 剪贴板文件/目录条目（用于搜索框文件胶囊、粘贴与插件文件规则匹配）
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ClipboardFileEntry {
    pub path: String,
    pub name: String,
    /// 小写扩展名（不含前导点，如 "png"、"pdf"；目录或无扩展名时为空字符串）
    pub ext: String,
    pub is_dir: bool,
    #[serde(default)]
    pub size: Option<u64>,
}

impl ClipboardFileEntry {
    pub fn from_path(path: impl Into<String>) -> Self {
        let path_str = path.into();
        let p = std::path::Path::new(&path_str);
        let name = p
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| path_str.clone());
        let meta = fs::metadata(p).ok();
        let is_dir = meta.as_ref().map(|m| m.is_dir()).unwrap_or(false);
        let size = meta.as_ref().and_then(|m| if m.is_dir() { None } else { Some(m.len()) });
        let ext = if is_dir {
            String::new()
        } else {
            p.extension()
                .map(|e| e.to_string_lossy().trim_start_matches('.').to_ascii_lowercase())
                .unwrap_or_default()
        };
        Self {
            path: path_str,
            name,
            ext,
            is_dir,
            size,
        }
    }
}

/// 统一的剪贴板附件模型：支持文本、图片与文件列表，供自动填充、粘贴与插件匹配透传复用
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum ClipboardAttachment {
    Text {
        text: String,
    },
    Image {
        width: u32,
        height: u32,
        #[serde(rename = "thumbDataUrl")]
        thumb_data_url: String,
        #[serde(rename = "dataUrl")]
        data_url: String,
        #[serde(rename = "filePath")]
        file_path: Option<String>,
    },
    Files {
        files: Vec<ClipboardFileEntry>,
        #[serde(
            rename = "previewDataUrl",
            default,
            skip_serializing_if = "Option::is_none"
        )]
        preview_data_url: Option<String>,
    },
}

#[derive(Debug, Default)]
struct AutoFillClipboardState {
    last_seq: u32,
    consumed_hash: String,
    observed_hash: String,
    /// 观察到当前剪贴板内容的毫秒时间戳；0 表示应用启动前已存在的陈旧内容
    observed_at_ms: u64,
    watcher_seeded: bool,
    initialized: bool,
}

fn note_observed_hash(
    state: &mut AutoFillClipboardState,
    content_hash: String,
    observed_at_ms: u64,
    is_initial_seed: bool,
) {
    state.watcher_seeded = true;
    if is_initial_seed {
        state.observed_hash = content_hash.clone();
        state.observed_at_ms = 0;
        if state.consumed_hash.is_empty() {
            state.consumed_hash = content_hash;
        }
        return;
    }
    if content_hash != state.observed_hash {
        state.observed_hash = content_hash;
        state.observed_at_ms = observed_at_ms;
    }
}

fn check_and_consume_attachment<T>(
    state: &mut AutoFillClipboardState,
    seq: u32,
    current: Option<(String, T)>,
    now_ms: u64,
    max_age_secs: u64,
) -> Option<T> {
    state.initialized = true;
    state.last_seq = seq;

    if max_age_secs == 0 {
        return None;
    }

    let Some((hash, item)) = current else {
        state.consumed_hash.clear();
        state.observed_hash.clear();
        state.observed_at_ms = 0;
        return None;
    };
    if hash.is_empty() {
        state.consumed_hash.clear();
        return None;
    }

    if hash == state.consumed_hash {
        return None;
    }

    let max_age_ms = max_age_secs.saturating_mul(1000);
    if hash == state.observed_hash {
        // 启动前已有内容（observed_at_ms == 0）或超过时间限制，直接标记已消费并忽略
        if state.observed_at_ms == 0 || now_ms.saturating_sub(state.observed_at_ms) > max_age_ms {
            state.consumed_hash = hash;
            return None;
        }
        state.consumed_hash = hash;
        return Some(item);
    }

    // 后台监听线程尚未完成首次种子化时，不把启动前的旧剪贴板当成新复制
    if !state.watcher_seeded {
        state.observed_hash = hash.clone();
        state.observed_at_ms = 0;
        state.consumed_hash = hash;
        return None;
    }

    // 刚刚复制的内容（早于后台 650ms 轮询捕获）：记录时间并立即消费
    state.observed_hash = hash.clone();
    state.observed_at_ms = now_ms;
    state.consumed_hash = hash;
    Some(item)
}

fn hash_clipboard_files(files: &[ClipboardFileEntry]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(b"files:");
    for f in files {
        hasher.update(f.path.as_bytes());
        hasher.update(b"
");
    }
    hex::encode(hasher.finalize())
}

fn hash_clipboard_text(text: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(b"text:");
    hasher.update(text.as_bytes());
    hex::encode(hasher.finalize())
}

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

#[derive(Debug, Clone)]
pub struct ClipboardHistoryStore {
    paths: LukitPaths,
    items: Arc<Mutex<Vec<ClipboardHistoryItem>>>,
    persist_lock: Arc<Mutex<()>>,
    auto_fill: Arc<Mutex<AutoFillClipboardState>>,
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hex::encode(hasher.finalize())
}

fn build_files_preview(files: &[ClipboardFileEntry]) -> String {
    match files.len() {
        0 => "(空文件列表)".to_string(),
        1 => files[0].name.clone(),
        n => format!("{} 等 {} 个文件", files[0].name, n),
    }
}

fn build_text_preview(text: &str) -> String {
    let collapsed: String = text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    let mut preview: String = collapsed.chars().take(140).collect();
    if collapsed.chars().count() > 140 {
        preview.push('…');
    }
    if preview.is_empty() {
        "(空白文本)".to_string()
    } else {
        preview
    }
}

impl ClipboardHistoryStore {
    pub fn load_or_init(paths: LukitPaths) -> Self {
        let _ = fs::create_dir_all(paths.clipboard_history_images_dir());
        let index_path = paths.clipboard_history_index_path();
        let items = fs::read_to_string(&index_path)
            .ok()
            .and_then(|raw| serde_json::from_str::<Vec<ClipboardHistoryItem>>(&raw).ok())
            .unwrap_or_default();
        Self {
            paths,
            items: Arc::new(Mutex::new(items)),
            persist_lock: Arc::new(Mutex::new(())),
            auto_fill: Arc::new(Mutex::new(AutoFillClipboardState::default())),
        }
    }

    /// 以紧凑 JSON 原子写盘（调用前已释放 items 内存锁，避免磁盘 I/O 阻塞前端查询）
    fn persist_snapshot(&self, snapshot: &[ClipboardHistoryItem]) -> LukitResult<()> {
        let _io_guard = self.persist_lock.lock().map_err(|_| LukitError::StateLock)?;
        let dir = self.paths.clipboard_history_dir();
        fs::create_dir_all(&dir)?;
        let target = self.paths.clipboard_history_index_path();
        let bytes = serde_json::to_vec(snapshot)?;
        let tmp = target.with_extension("json.tmp");
        fs::write(&tmp, &bytes)?;
        if let Err(err) = fs::rename(&tmp, &target) {
            fs::write(&target, &bytes).map_err(|_| err)?;
            let _ = fs::remove_file(&tmp);
        }
        Ok(())
    }

    fn prune_locked(&self, items: &mut Vec<ClipboardHistoryItem>) {
        if items.len() <= MAX_HISTORY_ITEMS {
            return;
        }
        let mut to_remove = items.len() - MAX_HISTORY_ITEMS;
        let mut i = items.len();
        while i > 0 && to_remove > 0 {
            i -= 1;
            if !items[i].pinned {
                let removed = items.remove(i);
                if let Some(img_file) = removed.image_file {
                    let _ = fs::remove_file(self.paths.clipboard_history_images_dir().join(img_file));
                }
                if let Some(thumb) = removed.thumb_file {
                    let _ = fs::remove_file(self.paths.clipboard_history_images_dir().join(thumb));
                }
                to_remove -= 1;
            }
        }
    }

    fn sort_locked(items: &mut [ClipboardHistoryItem]) {
        items.sort_by(|a, b| {
            b.pinned
                .cmp(&a.pinned)
                .then_with(|| b.updated_at.cmp(&a.updated_at))
        });
    }

    /// 记录文本剪贴板条目；若内容哈希已存在则置顶刷新时间戳
    pub fn record_text(&self, text: &str) -> LukitResult<Option<ClipboardHistoryItem>> {
        if text.is_empty() || text.len() > MAX_TEXT_BYTES {
            return Ok(None);
        }
        let hash = sha256_hex(text.as_bytes());
        let ts = now_ms();

        let (result, snapshot) = {
            let mut guard = self.items.lock().map_err(|_| LukitError::StateLock)?;
            if let Some(pos) = guard
                .iter()
                .position(|item| item.kind == "text" && item.content_hash == hash)
            {
                guard[pos].updated_at = ts;
                let updated = guard[pos].clone();
                Self::sort_locked(&mut guard);
                (updated, guard.clone())
            } else {
                let id = format!("cb_{ts}_{}", &hash[..8]);
                let item = ClipboardHistoryItem {
                    id,
                    kind: "text".to_string(),
                    content_hash: hash,
                    text: Some(text.to_string()),
                    preview: build_text_preview(text),
                    files: Vec::new(),
                    image_file: None,
                    thumb_file: None,
                    width: None,
                    height: None,
                    size_bytes: text.len(),
                    pinned: false,
                    created_at: ts,
                    updated_at: ts,
                };
                guard.insert(0, item.clone());
                Self::sort_locked(&mut guard);
                self.prune_locked(&mut guard);
                (item, guard.clone())
            }
        };
        self.persist_snapshot(&snapshot)?;
        Ok(Some(result))
    }

    /// 记录 PNG 图片剪贴板条目并落盘至 ~/.lukit/clipboard-history/images/
    pub fn record_png_image(
        &self,
        width: u32,
        height: u32,
        png_bytes: &[u8],
        rgba_bytes: Option<&[u8]>,
    ) -> LukitResult<Option<ClipboardHistoryItem>> {
        if png_bytes.is_empty() || png_bytes.len() > MAX_IMAGE_BYTES {
            return Ok(None);
        }
        let hash = sha256_hex(png_bytes);
        let ts = now_ms();

        if let Some((updated, snapshot)) = {
            let mut guard = self.items.lock().map_err(|_| LukitError::StateLock)?;
            if let Some(pos) = guard
                .iter()
                .position(|item| item.kind == "image" && item.content_hash == hash)
            {
                guard[pos].updated_at = ts;
                let updated = guard[pos].clone();
                Self::sort_locked(&mut guard);
                Some((updated, guard.clone()))
            } else {
                None
            }
        } {
            self.persist_snapshot(&snapshot)?;
            return Ok(Some(updated));
        }

        let id = format!("cb_{ts}_{}", &hash[..8]);
        let file_name = format!("{id}.png");
        let img_dir = self.paths.clipboard_history_images_dir();
        fs::create_dir_all(&img_dir)?;
        fs::write(img_dir.join(&file_name), png_bytes)?;

        let thumb_file = if width > 280 || height > 280 {
            rgba_bytes
                .and_then(|rgba| downscale_rgba_thumbnail(width, height, rgba, 280))
                .and_then(|(tw, th, thumb_rgba)| rgba_to_png_bytes(tw, th, &thumb_rgba).ok())
                .and_then(|thumb_png| {
                    let thumb_name = format!("{id}_thumb.png");
                    fs::write(img_dir.join(&thumb_name), &thumb_png)
                        .ok()
                        .map(|_| thumb_name)
                })
        } else {
            None
        };

        let item = ClipboardHistoryItem {
            id,
            kind: "image".to_string(),
            content_hash: hash,
            text: None,
            preview: format!("图片 {width}×{height}"),
            files: Vec::new(),
            image_file: Some(file_name),
            thumb_file,
            width: Some(width),
            height: Some(height),
            size_bytes: png_bytes.len(),
            pinned: false,
            created_at: ts,
            updated_at: ts,
        };
        let snapshot = {
            let mut guard = self.items.lock().map_err(|_| LukitError::StateLock)?;
            guard.insert(0, item.clone());
            Self::sort_locked(&mut guard);
            self.prune_locked(&mut guard);
            guard.clone()
        };
        self.persist_snapshot(&snapshot)?;
        Ok(Some(item))
    }

    /// 记录文件/目录剪贴板条目（支持多文件，单个 PNG 图片文件额外生成缩略图便于预览）
    pub fn record_files(
        &self,
        files: Vec<ClipboardFileEntry>,
    ) -> LukitResult<Option<ClipboardHistoryItem>> {
        if files.is_empty() {
            return Ok(None);
        }
        let hash = hash_clipboard_files(&files);
        let ts = now_ms();

        if let Some((updated, snapshot)) = {
            let mut guard = self.items.lock().map_err(|_| LukitError::StateLock)?;
            if let Some(pos) = guard
                .iter()
                .position(|item| item.kind == "files" && item.content_hash == hash)
            {
                guard[pos].updated_at = ts;
                guard[pos].files = files.clone();
                guard[pos].preview = build_files_preview(&files);
                let updated = guard[pos].clone();
                Self::sort_locked(&mut guard);
                Some((updated, guard.clone()))
            } else {
                None
            }
        } {
            self.persist_snapshot(&snapshot)?;
            return Ok(Some(updated));
        }

        let id = format!("cb_{ts}_{}", &hash[..8]);
        let size_bytes: usize = files
            .iter()
            .filter_map(|f| f.size)
            .fold(0u64, |acc, s| acc.saturating_add(s))
            .min(usize::MAX as u64) as usize;

        // 若复制的是单个 PNG 图片文件，顺带生成 280px 缩略图供插件卡片预览（不改变 files 类型与文件粘贴能力）
        let mut thumb_file = None;
        let mut width = None;
        let mut height = None;
        if files.len() == 1 && !files[0].is_dir && files[0].ext.eq_ignore_ascii_case("png") {
            if files[0].size.unwrap_or(0) <= MAX_IMAGE_BYTES as u64 {
                if let Ok(raw_bytes) = fs::read(&files[0].path) {
                    if let Ok((w, h, rgba)) = decode_png_bytes_to_rgba(&raw_bytes) {
                        width = Some(w);
                        height = Some(h);
                        let img_dir = self.paths.clipboard_history_images_dir();
                        let _ = fs::create_dir_all(&img_dir);
                        let thumb_png = if w > 280 || h > 280 {
                            downscale_rgba_thumbnail(w, h, &rgba, 280)
                                .and_then(|(tw, th, tr)| rgba_to_png_bytes(tw, th, &tr).ok())
                        } else {
                            Some(raw_bytes)
                        };
                        if let Some(bytes) = thumb_png {
                            let thumb_name = format!("{id}_thumb.png");
                            if fs::write(img_dir.join(&thumb_name), &bytes).is_ok() {
                                thumb_file = Some(thumb_name);
                            }
                        }
                    }
                }
            }
        }

        let item = ClipboardHistoryItem {
            id,
            kind: "files".to_string(),
            content_hash: hash,
            text: None,
            preview: build_files_preview(&files),
            files,
            image_file: None,
            thumb_file,
            width,
            height,
            size_bytes,
            pinned: false,
            created_at: ts,
            updated_at: ts,
        };
        let snapshot = {
            let mut guard = self.items.lock().map_err(|_| LukitError::StateLock)?;
            guard.insert(0, item.clone());
            Self::sort_locked(&mut guard);
            self.prune_locked(&mut guard);
            guard.clone()
        };
        self.persist_snapshot(&snapshot)?;
        Ok(Some(item))
    }

    /// 统一可扩展入库入口：将任意 ClipboardCapture 分发至对应记录逻辑
    pub fn record_capture(
        &self,
        capture: ClipboardCapture,
    ) -> LukitResult<Option<ClipboardHistoryItem>> {
        match capture {
            ClipboardCapture::Files { files, .. } => self.record_files(files),
            ClipboardCapture::Image {
                width,
                height,
                png_bytes,
                rgba_bytes,
                ..
            } => self.record_png_image(width, height, &png_bytes, rgba_bytes.as_deref()),
            ClipboardCapture::Text { text, .. } => self.record_text(&text),
        }
    }

    /// 统一将历史条目写回系统剪贴板（供 clipboardHistory.copy / paste 及后续扩展动作复用）
    pub fn restore_item_to_clipboard(&self, id: &str) -> LukitResult<ClipboardHistoryItem> {
        let item = self
            .get_item(id)?
            .ok_or_else(|| LukitError::ItemNotFound(id.to_string()))?;

        match item.kind.as_str() {
            "image" => {
                let (_, _, png_bytes) = self.get_image_bytes(id, false)?;
                let (w, h, rgba) = decode_png_bytes_to_rgba(&png_bytes)?;
                let mut clipboard =
                    arboard::Clipboard::new().map_err(|e| LukitError::Clipboard(e.to_string()))?;
                clipboard
                    .set_image(arboard::ImageData {
                        width: w as usize,
                        height: h as usize,
                        bytes: Cow::Owned(rgba),
                    })
                    .map_err(|e| LukitError::Clipboard(e.to_string()))?;
            }
            "files" => {
                let existing_paths: Vec<String> = item
                    .files
                    .iter()
                    .map(|f| f.path.clone())
                    .filter(|p| std::path::Path::new(p).exists())
                    .collect();
                if existing_paths.is_empty() {
                    return Err(LukitError::Clipboard(
                        "该记录关联的文件已不存在或已被移动".into(),
                    ));
                }
                write_clipboard_files_native(&existing_paths)?;
            }
            _ => {
                if let Some(ref text) = item.text {
                    let mut clipboard = arboard::Clipboard::new()
                        .map_err(|e| LukitError::Clipboard(e.to_string()))?;
                    clipboard
                        .set_text(text.clone())
                        .map_err(|e| LukitError::Clipboard(e.to_string()))?;
                }
            }
        }

        Ok(item)
    }

    pub fn list(
        &self,
        limit: usize,
        offset: usize,
        kind: Option<&str>,
    ) -> LukitResult<(Vec<ClipboardHistoryItem>, usize)> {
        let guard = self.items.lock().map_err(|_| LukitError::StateLock)?;
        let filtered: Vec<&ClipboardHistoryItem> = guard
            .iter()
            .filter(|item| kind.map_or(true, |k| item.kind == k))
            .collect();
        let total = filtered.len();
        let slice = filtered
            .into_iter()
            .skip(offset)
            .take(limit.clamp(1, 200))
            .cloned()
            .collect();
        Ok((slice, total))
    }

    pub fn search(&self, query: &str, limit: usize) -> LukitResult<Vec<ClipboardHistoryItem>> {
        let q = query.trim().to_lowercase();
        let guard = self.items.lock().map_err(|_| LukitError::StateLock)?;
        let limit = limit.clamp(1, 200);
        if q.is_empty() {
            return Ok(guard.iter().take(limit).cloned().collect());
        }
        Ok(guard
            .iter()
            .filter(|item| {
                item.preview.to_lowercase().contains(&q)
                    || item
                        .text
                        .as_deref()
                        .map_or(false, |t| t.to_lowercase().contains(&q))
                    || item.files.iter().any(|f| {
                        f.name.to_lowercase().contains(&q)
                            || f.path.to_lowercase().contains(&q)
                            || f.ext.to_lowercase().contains(&q)
                    })
            })
            .take(limit)
            .cloned()
            .collect())
    }

    pub fn get_item(&self, id: &str) -> LukitResult<Option<ClipboardHistoryItem>> {
        let guard = self.items.lock().map_err(|_| LukitError::StateLock)?;
        Ok(guard.iter().find(|i| i.id == id).cloned())
    }

    pub fn get_image_bytes(&self, id: &str, prefer_thumb: bool) -> LukitResult<(u32, u32, Vec<u8>)> {
        let item = self
            .get_item(id)?
            .ok_or_else(|| LukitError::ItemNotFound(id.to_string()))?;
        let file = if prefer_thumb {
            item.thumb_file.clone().or_else(|| item.image_file.clone())
        } else {
            item.image_file.clone().or_else(|| item.thumb_file.clone())
        };
        if let Some(f) = file {
            let bytes = fs::read(self.paths.clipboard_history_images_dir().join(f))?;
            return Ok((item.width.unwrap_or(0), item.height.unwrap_or(0), bytes));
        }
        if item.kind == "files"
            && item.files.len() == 1
            && !item.files[0].is_dir
            && item.files[0].ext.eq_ignore_ascii_case("png")
        {
            let bytes = fs::read(&item.files[0].path)?;
            return Ok((item.width.unwrap_or(0), item.height.unwrap_or(0), bytes));
        }
        Err(LukitError::InvalidPluginAction(
            "该剪贴板记录不是图片类型".into(),
        ))
    }

    pub fn get_image_base64(&self, id: &str, prefer_thumb: bool) -> LukitResult<(u32, u32, String)> {
        let (w, h, bytes) = self.get_image_bytes(id, prefer_thumb)?;
        let b64 = BASE64_STANDARD.encode(&bytes);
        Ok((w, h, b64))
    }

    /// 统一获取剪贴板记录的图片预览（带真实 MIME）：
    /// - 优先读取截图/剪贴板原生图片（image 类型，返回 image/png）；
    /// - 若为 files 类型，按可选 `file_index` 或首个可预览图片文件读取原始字节（支持 PNG/JPG/WebP/GIF/BMP/SVG/ICO/AVIF 等 WebView2 原生格式）。
    pub fn get_image_preview(
        &self,
        id: &str,
        prefer_thumb: bool,
        file_index: Option<usize>,
    ) -> LukitResult<ImagePreviewData> {
        let item = self
            .get_item(id)?
            .ok_or_else(|| LukitError::ItemNotFound(id.to_string()))?;

        let stored_file = if prefer_thumb {
            item.thumb_file.clone().or_else(|| item.image_file.clone())
        } else {
            item.image_file.clone().or_else(|| item.thumb_file.clone())
        };
        if let Some(f) = stored_file {
            let bytes = fs::read(self.paths.clipboard_history_images_dir().join(f))?;
            return Ok(ImagePreviewData {
                width: item.width.unwrap_or(0),
                height: item.height.unwrap_or(0),
                mime: "image/png",
                bytes,
            });
        }

        if item.kind == "files" {
            let candidate = if let Some(idx) = file_index {
                item.files
                    .get(idx)
                    .filter(|f| !f.is_dir && image_mime_for_ext(&f.ext).is_some())
            } else {
                item.files
                    .iter()
                    .find(|f| !f.is_dir && image_mime_for_ext(&f.ext).is_some())
            };
            if let Some(entry) = candidate {
                let thumb_edge = if prefer_thumb { Some(240) } else { None };
                return load_local_image_preview(
                    Path::new(&entry.path),
                    &entry.ext,
                    MAX_IMAGE_BYTES,
                    thumb_edge,
                );
            }
        }

        Err(LukitError::InvalidPluginAction(
            "该剪贴板记录不是图片类型".into(),
        ))
    }

    pub fn set_pinned(&self, id: &str, pinned: bool) -> LukitResult<ClipboardHistoryItem> {
        let (updated, snapshot) = {
            let mut guard = self.items.lock().map_err(|_| LukitError::StateLock)?;
            let pos = guard
                .iter()
                .position(|i| i.id == id)
                .ok_or_else(|| LukitError::ItemNotFound(id.to_string()))?;
            guard[pos].pinned = pinned;
            let updated = guard[pos].clone();
            Self::sort_locked(&mut guard);
            (updated, guard.clone())
        };
        self.persist_snapshot(&snapshot)?;
        Ok(updated)
    }

    pub fn delete(&self, id: &str) -> LukitResult<bool> {
        let (removed, snapshot) = {
            let mut guard = self.items.lock().map_err(|_| LukitError::StateLock)?;
            let Some(pos) = guard.iter().position(|i| i.id == id) else {
                return Ok(false);
            };
            let removed = guard.remove(pos);
            (removed, guard.clone())
        };
        if let Some(img_file) = removed.image_file {
            let _ = fs::remove_file(self.paths.clipboard_history_images_dir().join(img_file));
        }
        if let Some(thumb) = removed.thumb_file {
            let _ = fs::remove_file(self.paths.clipboard_history_images_dir().join(thumb));
        }
        self.persist_snapshot(&snapshot)?;
        Ok(true)
    }

    pub fn clear(&self, include_pinned: bool) -> LukitResult<usize> {
        let (removed_count, removed_files, snapshot) = {
            let mut guard = self.items.lock().map_err(|_| LukitError::StateLock)?;
            let before = guard.len();
            let mut kept = Vec::new();
            let mut files = Vec::new();
            for item in guard.drain(..) {
                if !include_pinned && item.pinned {
                    kept.push(item);
                } else {
                    if let Some(img_file) = item.image_file {
                        files.push(img_file);
                    }
                    if let Some(thumb) = item.thumb_file {
                        files.push(thumb);
                    }
                }
            }
            *guard = kept;
            let removed_count = before.saturating_sub(guard.len());
            (removed_count, files, guard.clone())
        };
        let img_dir = self.paths.clipboard_history_images_dir();
        for f in removed_files {
            let _ = fs::remove_file(img_dir.join(f));
        }
        self.persist_snapshot(&snapshot)?;
        Ok(removed_count)
    }

    /// 供后台监听线程上报最新观察到的剪贴板内容哈希（支持文件、图片与文本）
    pub(crate) fn note_clipboard_observed(&self, content_hash: String, is_initial_seed: bool) {
        if let Ok(mut guard) = self.auto_fill.lock() {
            note_observed_hash(&mut guard, content_hash, now_ms(), is_initial_seed);
        }
    }

    fn build_image_attachment(
        &self,
        width: u32,
        height: u32,
        png_bytes: &[u8],
        rgba: Option<&[u8]>,
        content_hash: String,
    ) -> Option<(String, ClipboardAttachment)> {
        if png_bytes.is_empty() || png_bytes.len() > MAX_IMAGE_BYTES {
            return None;
        }
        let thumb_bytes = rgba
            .and_then(|raw| downscale_rgba_thumbnail(width, height, raw, 96))
            .and_then(|(tw, th, tr)| rgba_to_png_bytes(tw, th, &tr).ok())
            .unwrap_or_else(|| png_bytes.to_vec());
        let data_url = format!("data:image/png;base64,{}", BASE64_STANDARD.encode(png_bytes));
        let thumb_data_url = format!(
            "data:image/png;base64,{}",
            BASE64_STANDARD.encode(&thumb_bytes)
        );
        let file_path = self
            .items
            .lock()
            .ok()
            .and_then(|guard| {
                guard
                    .iter()
                    .find(|it| it.kind == "image" && it.content_hash == content_hash)
                    .and_then(|it| it.image_file.clone())
            })
            .map(|f| {
                self.paths
                    .clipboard_history_images_dir()
                    .join(f)
                    .to_string_lossy()
                    .to_string()
            });

        Some((
            content_hash,
            ClipboardAttachment::Image {
                width,
                height,
                thumb_data_url,
                data_url,
                file_path,
            },
        ))
    }

    /// 为本地图片文件生成轻量化预览 Data URL（复用统一本地图片预览加载器）
    fn build_image_file_preview_data_url(entry: &ClipboardFileEntry) -> Option<String> {
        if entry.is_dir {
            return None;
        }
        const MAX_PILL_PREVIEW_BYTES: usize = 4 * 1024 * 1024;
        let max_bytes = if entry.ext.eq_ignore_ascii_case("png") {
            MAX_IMAGE_BYTES
        } else {
            MAX_PILL_PREVIEW_BYTES
        };
        load_local_image_preview(Path::new(&entry.path), &entry.ext, max_bytes, Some(96))
            .ok()
            .map(|preview| preview.to_data_url())
    }

    /// 复用统一剪贴板采集器读取当前快照（优先级：文件 CF_HDROP > 图片 CF_DIB/PNG > 非空文本）
    fn read_clipboard_snapshot(&self) -> Option<(String, ClipboardAttachment)> {
        match capture_system_clipboard() {
            ClipboardReadOutcome::Captured(ClipboardCapture::Files {
                files,
                content_hash,
            }) => {
                let preview_data_url = files
                    .first()
                    .and_then(Self::build_image_file_preview_data_url);
                Some((
                    content_hash,
                    ClipboardAttachment::Files {
                        files,
                        preview_data_url,
                    },
                ))
            }
            ClipboardReadOutcome::Captured(ClipboardCapture::Image {
                width,
                height,
                png_bytes,
                rgba_bytes,
                content_hash,
            }) => self.build_image_attachment(
                width,
                height,
                &png_bytes,
                rgba_bytes.as_deref(),
                content_hash,
            ),
            ClipboardReadOutcome::Captured(ClipboardCapture::Text { text, content_hash }) => {
                if text.trim().is_empty() {
                    None
                } else {
                    Some((content_hash, ClipboardAttachment::Text { text }))
                }
            }
            ClipboardReadOutcome::Empty | ClipboardReadOutcome::Busy => None,
        }
    }

    /// 显式读取当前剪贴板附件（供搜索框主动 Ctrl+V 粘贴文件或图片时调用，不受时间窗与已消费限制）
    pub fn read_current_attachment(&self) -> Option<ClipboardAttachment> {
        self.read_clipboard_snapshot().map(|(_, att)| att)
    }

    /// 检查系统剪贴板是否有在 max_age_secs 秒内新复制的文本/文件/图片；若有则消费并返回（同一份内容不会重复触发）
    pub fn consume_new_clipboard_attachment(&self, max_age_secs: u64) -> Option<ClipboardAttachment> {
        if max_age_secs == 0 {
            return None;
        }

        #[cfg(target_os = "windows")]
        let seq: u32 = unsafe {
            windows_sys::Win32::System::DataExchange::GetClipboardSequenceNumber()
        };
        #[cfg(not(target_os = "windows"))]
        let seq: u32 = 0;

        #[cfg(target_os = "windows")]
        {
            if let Ok(guard) = self.auto_fill.lock() {
                if guard.initialized && seq != 0 && seq == guard.last_seq {
                    return None;
                }
            }
        }

        let current = self.read_clipboard_snapshot();
        let mut guard = self.auto_fill.lock().ok()?;
        check_and_consume_attachment(&mut guard, seq, current, now_ms(), max_age_secs)
    }
}

static CLIPBOARD_WATCHER_SUPPRESS_DEPTH: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);
static CLIPBOARD_WATCHER_RESYNC_NEEDED: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// RAII 守卫：在宿主执行受控模拟复制并恢复剪贴板期间，临时暂停剪贴板历史监听，防止污染历史记录
pub struct ClipboardWatcherSuppressGuard;

impl Drop for ClipboardWatcherSuppressGuard {
    fn drop(&mut self) {
        let prev = CLIPBOARD_WATCHER_SUPPRESS_DEPTH.fetch_sub(1, std::sync::atomic::Ordering::AcqRel);
        if prev <= 1 {
            CLIPBOARD_WATCHER_RESYNC_NEEDED.store(true, std::sync::atomic::Ordering::Release);
        }
    }
}

pub fn suppress_clipboard_watcher() -> ClipboardWatcherSuppressGuard {
    CLIPBOARD_WATCHER_SUPPRESS_DEPTH.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
    ClipboardWatcherSuppressGuard
}

/// 启动 Rust 宿主级剪贴板后台监听线程（仅在内容哈希变化时写盘，空闲零磁盘 IO；同步采集文件/图片/文本并支持占锁重试）
pub fn spawn_clipboard_watcher(store: ClipboardHistoryStore, app: tauri::AppHandle) {
    std::thread::Builder::new()
        .name("lukit-clipboard-watcher".into())
        .spawn(move || {
            let mut last_captured_hash = String::new();
            // 启动时先记录已有剪贴板哈希作为陈旧种子，防止应用启动前很久复制的内容干扰首次搜索
            match capture_system_clipboard() {
                ClipboardReadOutcome::Captured(cap) => {
                    let h = cap.content_hash().to_string();
                    last_captured_hash = h.clone();
                    store.note_clipboard_observed(h, true);
                }
                ClipboardReadOutcome::Empty | ClipboardReadOutcome::Busy => {
                    store.note_clipboard_observed(String::new(), true);
                }
            }
            #[cfg(target_os = "windows")]
            let mut last_seq: u32 = unsafe {
                windows_sys::Win32::System::DataExchange::GetClipboardSequenceNumber()
            };
            let mut busy_retries: u8 = 0;

            loop {
                if CLIPBOARD_WATCHER_SUPPRESS_DEPTH.load(std::sync::atomic::Ordering::Acquire) > 0 {
                    std::thread::sleep(Duration::from_millis(120));
                    continue;
                }
                if CLIPBOARD_WATCHER_RESYNC_NEEDED.swap(false, std::sync::atomic::Ordering::AcqRel) {
                    #[cfg(target_os = "windows")]
                    {
                        last_seq = unsafe {
                            windows_sys::Win32::System::DataExchange::GetClipboardSequenceNumber()
                        };
                    }
                    if let ClipboardReadOutcome::Captured(cap) = capture_system_clipboard() {
                        last_captured_hash = cap.content_hash().to_string();
                    }
                    busy_retries = 0;
                    std::thread::sleep(Duration::from_millis(200));
                    continue;
                }

                #[cfg(target_os = "windows")]
                let current_seq: u32 = unsafe {
                    windows_sys::Win32::System::DataExchange::GetClipboardSequenceNumber()
                };
                #[cfg(target_os = "windows")]
                {
                    if current_seq != 0 && current_seq == last_seq {
                        busy_retries = 0;
                        std::thread::sleep(Duration::from_millis(650));
                        continue;
                    }
                }

                match capture_system_clipboard() {
                    ClipboardReadOutcome::Busy => {
                        // 剪贴板正被其他进程占锁（如截图工具刚写入）：不推进 last_seq，短退避后自动重试
                        busy_retries = busy_retries.saturating_add(1);
                        let sleep_ms = if busy_retries <= 5 { 150 } else { 650 };
                        std::thread::sleep(Duration::from_millis(sleep_ms));
                        continue;
                    }
                    ClipboardReadOutcome::Empty => {
                        busy_retries = 0;
                        #[cfg(target_os = "windows")]
                        {
                            last_seq = current_seq;
                        }
                    }
                    ClipboardReadOutcome::Captured(capture) => {
                        busy_retries = 0;
                        #[cfg(target_os = "windows")]
                        {
                            last_seq = current_seq;
                        }
                        let h = capture.content_hash().to_string();
                        if h != last_captured_hash {
                            last_captured_hash = h.clone();
                            store.note_clipboard_observed(h, false);
                            if let Ok(Some(item)) = store.record_capture(capture) {
                                crate::window::broadcast_clipboard_changed(
                                    &app,
                                    &item.id,
                                    &item.kind,
                                    item.updated_at,
                                );
                            }
                        }
                    }
                }
                std::thread::sleep(Duration::from_millis(650));
            }
        })
        .ok();
}

/// 纯 Rust 盒式平均下采样 RGBA 图像至 max_dim 以内（零外部依赖、零 PNG 二次解码）
fn downscale_rgba_thumbnail(
    width: u32,
    height: u32,
    rgba: &[u8],
    max_dim: u32,
) -> Option<(u32, u32, Vec<u8>)> {
    if width == 0 || height == 0 || max_dim == 0 {
        return None;
    }
    let expected = (width as usize).checked_mul(height as usize)?.checked_mul(4)?;
    if rgba.len() < expected {
        return None;
    }
    let (tw, th) = if width >= height {
        let tw = max_dim.min(width);
        let th = ((height as u64 * tw as u64) / width as u64).max(1) as u32;
        (tw, th)
    } else {
        let th = max_dim.min(height);
        let tw = ((width as u64 * th as u64) / height as u64).max(1) as u32;
        (tw, th)
    };
    let mut out = vec![0u8; (tw as usize) * (th as usize) * 4];
    for ty in 0..th {
        let sy0 = (ty as u64 * height as u64 / th as u64) as u32;
        let sy1 = (((ty + 1) as u64 * height as u64 / th as u64) as u32).max(sy0 + 1).min(height);
        for tx in 0..tw {
            let sx0 = (tx as u64 * width as u64 / tw as u64) as u32;
            let sx1 = (((tx + 1) as u64 * width as u64 / tw as u64) as u32).max(sx0 + 1).min(width);
            let mut r = 0u64;
            let mut g = 0u64;
            let mut b = 0u64;
            let mut a = 0u64;
            let mut count = 0u64;
            for sy in sy0..sy1 {
                let row = (sy as usize) * (width as usize) * 4;
                for sx in sx0..sx1 {
                    let idx = row + (sx as usize) * 4;
                    r += rgba[idx] as u64;
                    g += rgba[idx + 1] as u64;
                    b += rgba[idx + 2] as u64;
                    a += rgba[idx + 3] as u64;
                    count += 1;
                }
            }
            let dst = ((ty as usize) * (tw as usize) + (tx as usize)) * 4;
            if count > 0 {
                out[dst] = (r / count) as u8;
                out[dst + 1] = (g / count) as u8;
                out[dst + 2] = (b / count) as u8;
                out[dst + 3] = (a / count) as u8;
            }
        }
    }
    Some((tw, th, out))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_clipboard_history_text_pin_search_and_clear() {
        let tmp = std::env::temp_dir().join(format!("lukit_cb_hist_{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        let paths = LukitPaths::from_root(tmp.clone());
        let store = ClipboardHistoryStore::load_or_init(paths);

        let a = store.record_text("hello lukit").unwrap().unwrap();
        let b = store.record_text("second entry").unwrap().unwrap();
        // 去重校验
        let a_dup = store.record_text("hello lukit").unwrap().unwrap();
        assert_eq!(a.id, a_dup.id);

        let (all, total) = store.list(10, 0, None).unwrap();
        assert_eq!(total, 2);
        assert_eq!(all.len(), 2);

        store.set_pinned(&b.id, true).unwrap();
        let hits = store.search("lukit", 10).unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].id, a.id);

        // 清空未置顶条目
        let removed = store.clear(false).unwrap();
        assert_eq!(removed, 1);
        let (remaining, _) = store.list(10, 0, None).unwrap();
        assert_eq!(remaining.len(), 1);
        assert_eq!(remaining[0].id, b.id);

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn test_clipboard_history_files_record_dedup_and_search() {
        let tmp = std::env::temp_dir().join(format!("lukit_cb_files_{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        let paths = LukitPaths::from_root(tmp.clone());
        let store = ClipboardHistoryStore::load_or_init(paths);

        let files = vec![
            ClipboardFileEntry::from_path(r"C:\docs\quarterly_report.pdf"),
            ClipboardFileEntry::from_path(r"C:\docs\budget.xlsx"),
        ];
        let item = store.record_files(files.clone()).unwrap().unwrap();
        assert_eq!(item.kind, "files");
        assert_eq!(item.files.len(), 2);
        assert_eq!(item.preview, "quarterly_report.pdf 等 2 个文件");

        // 相同文件列表去重
        let dup = store.record_files(files).unwrap().unwrap();
        assert_eq!(item.id, dup.id);

        // 按扩展名与文件名检索
        let hits = store.search("xlsx", 10).unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].id, item.id);

        let (only_files, total) = store.list(10, 0, Some("files")).unwrap();
        assert_eq!(total, 1);
        assert_eq!(only_files[0].id, item.id);

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn test_clipboard_image_thumbnail_generation() {
        let tmp = std::env::temp_dir().join(format!("lukit_cb_thumb_{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        let paths = LukitPaths::from_root(tmp.clone());
        let store = ClipboardHistoryStore::load_or_init(paths.clone());

        let (w, h) = (560u32, 280u32);
        let rgba = vec![128u8; (w * h * 4) as usize];
        let png_bytes = rgba_to_png_bytes(w, h, &rgba).unwrap();
        let item = store
            .record_png_image(w, h, &png_bytes, Some(&rgba))
            .unwrap()
            .unwrap();
        assert!(item.thumb_file.is_some());
        let thumb_path = paths
            .clipboard_history_images_dir()
            .join(item.thumb_file.as_ref().unwrap());
        assert!(thumb_path.exists());
        let (_, _, thumb_bytes) = store.get_image_bytes(&item.id, true).unwrap();
        let (_, _, full_bytes) = store.get_image_bytes(&item.id, false).unwrap();
        assert!(thumb_bytes.len() <= full_bytes.len());

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn test_auto_fill_clipboard_consume_once_per_copy() {
        let mut state = AutoFillClipboardState::default();
        // 启动前陈旧内容种子化：首次打开不应被陈旧剪贴板干扰
        let old_hash = hash_clipboard_text("stale pre-launch text");
        note_observed_hash(&mut state, old_hash.clone(), 1_000, true);
        assert_eq!(
            check_and_consume_attachment(&mut state, 9, Some((old_hash, "stale pre-launch text")), 5_000, 180),
            None
        );

        // 复制新文本/文件/图片并在 3 分钟内打开应返回
        let h1 = hash_clipboard_text("hello world");
        note_observed_hash(&mut state, h1.clone(), 10_000, false);
        assert_eq!(
            check_and_consume_attachment(&mut state, 10, Some((h1.clone(), "hello world")), 40_000, 180),
            Some("hello world")
        );
        // 再次打开未复制新内容，返回 None
        assert_eq!(
            check_and_consume_attachment(&mut state, 10, Some((h1, "hello world")), 45_000, 180),
            None
        );
        // 超过时间窗口（>180s）的复制内容直接忽略
        let h_exp = hash_clipboard_text("expired copy");
        note_observed_hash(&mut state, h_exp.clone(), 100_000, false);
        assert_eq!(
            check_and_consume_attachment(&mut state, 11, Some((h_exp, "expired copy")), 300_000, 180),
            None
        );
        // 时间窗口为 0（关闭功能）时直接忽略
        let h_off = hash_clipboard_text("disabled copy");
        note_observed_hash(&mut state, h_off.clone(), 310_000, false);
        assert_eq!(
            check_and_consume_attachment(&mut state, 12, Some((h_off, "disabled copy")), 311_000, 0),
            None
        );
        // 复制新文件后立即打开（早于轮询）也应返回
        let files = vec![ClipboardFileEntry::from_path("C:\\docs\\report.pdf")];
        let h_files = hash_clipboard_files(&files);
        assert_eq!(
            check_and_consume_attachment(&mut state, 13, Some((h_files.clone(), files.clone())), 320_000, 180),
            Some(files)
        );
        // 空剪贴板清空上次已消费哈希
        assert_eq!(
            check_and_consume_attachment::<&str>(&mut state, 14, None, 325_000, 180),
            None
        );
        // 之后在有效时间内重新复制原内容应再次触发
        note_observed_hash(&mut state, h_files.clone(), 330_000, false);
        assert_eq!(
            check_and_consume_attachment(&mut state, 15, Some((h_files, "pdf-re-copied")), 335_000, 180),
            Some("pdf-re-copied")
        );
    }
}
