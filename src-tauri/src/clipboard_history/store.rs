use std::borrow::Cow;
use std::fs;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use base64::Engine;

use crate::error::{LukitError, LukitResult};
use crate::paths::LukitPaths;
use crate::plugin::gateway::{decode_png_bytes_to_rgba, rgba_to_png_bytes};

use super::native::{
    capture_system_clipboard, image_mime_for_ext, load_local_image_preview,
    write_clipboard_files_native, ImagePreviewData,
};
use super::types::{
    check_and_consume_attachment, hash_clipboard_files, note_observed_hash, sha256_hex,
    AutoFillClipboardState, ClipboardAttachment, ClipboardCapture, ClipboardFileEntry,
    ClipboardHistoryItem, ClipboardReadOutcome, MAX_HISTORY_ITEMS, MAX_IMAGE_BYTES,
    MAX_TEXT_BYTES,
};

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

/// 纯 Rust 盒式平均下采样 RGBA 图像至 max_dim 以内（零外部依赖、零 PNG 二次解码）
pub(super) fn downscale_rgba_thumbnail(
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
