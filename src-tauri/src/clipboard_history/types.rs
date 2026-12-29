use std::fs;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub(super) const MAX_HISTORY_ITEMS: usize = 200;
pub(super) const MAX_TEXT_BYTES: usize = 512 * 1024;
/// 放宽至 20 MB，配合超大高分屏截图自动缩放兜底，避免 2K/4K 截图被静默丢弃
pub(super) const MAX_IMAGE_BYTES: usize = 20 * 1024 * 1024;
pub(super) const MAX_IMAGE_FALLBACK_DIMS: [u32; 2] = [2560, 1920];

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
pub(super) struct AutoFillClipboardState {
    pub(super) last_seq: u32,
    consumed_hash: String,
    observed_hash: String,
    /// 观察到当前剪贴板内容的毫秒时间戳；0 表示应用启动前已存在的陈旧内容
    observed_at_ms: u64,
    watcher_seeded: bool,
    pub(super) initialized: bool,
}

pub(super) fn note_observed_hash(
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

pub(super) fn check_and_consume_attachment<T>(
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

pub(super) fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hex::encode(hasher.finalize())
}

pub(super) fn hash_clipboard_files(files: &[ClipboardFileEntry]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(b"files:");
    for f in files {
        hasher.update(f.path.as_bytes());
        hasher.update(b"\n");
    }
    hex::encode(hasher.finalize())
}

pub(super) fn hash_clipboard_text(text: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(b"text:");
    hasher.update(text.as_bytes());
    hex::encode(hasher.finalize())
}
