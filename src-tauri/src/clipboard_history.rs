use std::fs;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use base64::Engine;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::error::{LukitError, LukitResult};
use crate::paths::LukitPaths;
use crate::plugin::gateway::rgba_to_png_bytes;

const MAX_HISTORY_ITEMS: usize = 200;
const MAX_TEXT_BYTES: usize = 512 * 1024;
const MAX_IMAGE_BYTES: usize = 8 * 1024 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClipboardHistoryItem {
    pub id: String,
    /// "text" | "image"
    pub kind: String,
    pub content_hash: String,
    #[serde(default)]
    pub text: Option<String>,
    pub preview: String,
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

#[derive(Debug, Default)]
struct AutoFillClipboardState {
    last_seq: u32,
    consumed_text_hash: String,
    observed_text_hash: String,
    /// 观察到当前剪贴板文本的毫秒时间戳；0 表示应用启动前已存在的陈旧内容
    observed_at_ms: u64,
    watcher_seeded: bool,
    initialized: bool,
}

fn note_observed_text(
    state: &mut AutoFillClipboardState,
    text_hash: String,
    observed_at_ms: u64,
    is_initial_seed: bool,
) {
    state.watcher_seeded = true;
    if is_initial_seed {
        state.observed_text_hash = text_hash.clone();
        state.observed_at_ms = 0;
        if state.consumed_text_hash.is_empty() {
            state.consumed_text_hash = text_hash;
        }
        return;
    }
    if text_hash != state.observed_text_hash {
        state.observed_text_hash = text_hash;
        state.observed_at_ms = observed_at_ms;
    }
}

fn check_and_consume_text(
    state: &mut AutoFillClipboardState,
    seq: u32,
    current_text: Option<String>,
    now_ms: u64,
    max_age_secs: u64,
) -> Option<String> {
    state.initialized = true;
    state.last_seq = seq;

    if max_age_secs == 0 {
        return None;
    }

    let Some(text) = current_text else {
        state.consumed_text_hash.clear();
        state.observed_text_hash.clear();
        state.observed_at_ms = 0;
        return None;
    };
    if text.trim().is_empty() || text.len() > MAX_TEXT_BYTES {
        state.consumed_text_hash.clear();
        return None;
    }

    let hash = sha256_hex(text.as_bytes());
    if hash == state.consumed_text_hash {
        return None;
    }

    let max_age_ms = max_age_secs.saturating_mul(1000);
    if hash == state.observed_text_hash {
        // 启动前已有内容（observed_at_ms == 0）或超过时间限制，直接标记已消费并忽略
        if state.observed_at_ms == 0 || now_ms.saturating_sub(state.observed_at_ms) > max_age_ms {
            state.consumed_text_hash = hash;
            return None;
        }
        state.consumed_text_hash = hash;
        return Some(text);
    }

    // 后台监听线程尚未完成首次种子化时，不把启动前的旧剪贴板当成新复制
    if !state.watcher_seeded {
        state.observed_text_hash = hash.clone();
        state.observed_at_ms = 0;
        state.consumed_text_hash = hash;
        return None;
    }

    // 刚刚复制的内容（早于后台 650ms 轮询捕获）：记录时间并立即消费
    state.observed_text_hash = hash.clone();
    state.observed_at_ms = now_ms;
    state.consumed_text_hash = hash;
    Some(text)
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
            item.thumb_file.or(item.image_file)
        } else {
            item.image_file
        }
        .ok_or_else(|| LukitError::InvalidPluginAction("该剪贴板记录不是图片类型".into()))?;
        let bytes = fs::read(self.paths.clipboard_history_images_dir().join(file))?;
        Ok((item.width.unwrap_or(0), item.height.unwrap_or(0), bytes))
    }

    pub fn get_image_base64(&self, id: &str, prefer_thumb: bool) -> LukitResult<(u32, u32, String)> {
        let (w, h, bytes) = self.get_image_bytes(id, prefer_thumb)?;
        let b64 = BASE64_STANDARD.encode(&bytes);
        Ok((w, h, b64))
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

    /// 供后台监听线程上报最新观察到的剪贴板文本哈希及时间戳
    pub(crate) fn note_clipboard_observed(&self, text_hash: String, is_initial_seed: bool) {
        if let Ok(mut guard) = self.auto_fill.lock() {
            note_observed_text(&mut guard, text_hash, now_ms(), is_initial_seed);
        }
    }

    /// 检查系统剪贴板是否有在 max_age_secs 秒内新复制的文本；若有则消费并返回（同一份内容不会重复触发）
    pub fn consume_new_clipboard_text(&self, max_age_secs: u64) -> Option<String> {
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

        let current_text = arboard::Clipboard::new()
            .ok()
            .and_then(|mut cb| cb.get_text().ok());

        let mut guard = self.auto_fill.lock().ok()?;
        check_and_consume_text(&mut guard, seq, current_text, now_ms(), max_age_secs)
    }
}

/// 启动 Rust 宿主级剪贴板后台监听线程（仅在内容哈希变化时写盘，空闲零磁盘 IO）
pub fn spawn_clipboard_watcher(store: ClipboardHistoryStore) {
    std::thread::Builder::new()
        .name("lukit-clipboard-watcher".into())
        .spawn(move || {
            let mut last_text_hash = String::new();
            let mut last_img_hash = String::new();
            // 启动时先记录已有剪贴板哈希作为陈旧种子，防止应用启动前很久复制的内容干扰首次搜索
            if let Ok(mut clipboard) = arboard::Clipboard::new() {
                if let Ok(text) = clipboard.get_text() {
                    if !text.trim().is_empty() && text.len() <= MAX_TEXT_BYTES {
                        let h = sha256_hex(text.as_bytes());
                        last_text_hash = h.clone();
                        store.note_clipboard_observed(h, true);
                    } else {
                        store.note_clipboard_observed(String::new(), true);
                    }
                } else {
                    store.note_clipboard_observed(String::new(), true);
                }
            } else {
                store.note_clipboard_observed(String::new(), true);
            }
            #[cfg(target_os = "windows")]
            let mut last_seq: u32 = unsafe {
                windows_sys::Win32::System::DataExchange::GetClipboardSequenceNumber()
            };

            loop {
                #[cfg(target_os = "windows")]
                {
                    let seq = unsafe {
                        windows_sys::Win32::System::DataExchange::GetClipboardSequenceNumber()
                    };
                    if seq != 0 && seq == last_seq {
                        std::thread::sleep(Duration::from_millis(650));
                        continue;
                    }
                    last_seq = seq;
                }

                if let Ok(mut clipboard) = arboard::Clipboard::new() {
                    if let Ok(text) = clipboard.get_text() {
                        if !text.is_empty() && text.len() <= MAX_TEXT_BYTES {
                            let h = sha256_hex(text.as_bytes());
                            if h != last_text_hash {
                                last_text_hash = h.clone();
                                store.note_clipboard_observed(h, false);
                                let _ = store.record_text(&text);
                            }
                        }
                    } else if let Ok(img) = clipboard.get_image() {
                        let raw_hash = sha256_hex(&img.bytes);
                        if raw_hash != last_img_hash {
                            last_img_hash = raw_hash;
                            if let Ok(png_bytes) = rgba_to_png_bytes(
                                img.width as u32,
                                img.height as u32,
                                &img.bytes,
                            ) {
                                let _ = store.record_png_image(
                                    img.width as u32,
                                    img.height as u32,
                                    &png_bytes,
                                    Some(&img.bytes),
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
        let old_hash = sha256_hex(b"stale pre-launch text");
        note_observed_text(&mut state, old_hash, 1_000, true);
        assert_eq!(
            check_and_consume_text(&mut state, 9, Some("stale pre-launch text".to_string()), 5_000, 180),
            None
        );

        // 复制新文本并在 3 分钟内打开应返回
        let h1 = sha256_hex(b"hello world");
        note_observed_text(&mut state, h1, 10_000, false);
        assert_eq!(
            check_and_consume_text(&mut state, 10, Some("hello world".to_string()), 40_000, 180),
            Some("hello world".to_string())
        );
        // 再次打开未复制新内容，返回 None
        assert_eq!(
            check_and_consume_text(&mut state, 10, Some("hello world".to_string()), 45_000, 180),
            None
        );
        // 超过时间窗口（>180s）的复制内容直接忽略
        let h_exp = sha256_hex(b"expired copy");
        note_observed_text(&mut state, h_exp, 100_000, false);
        assert_eq!(
            check_and_consume_text(&mut state, 11, Some("expired copy".to_string()), 300_000, 180),
            None
        );
        // 时间窗口为 0（关闭功能）时直接忽略
        let h_off = sha256_hex(b"disabled copy");
        note_observed_text(&mut state, h_off, 310_000, false);
        assert_eq!(
            check_and_consume_text(&mut state, 12, Some("disabled copy".to_string()), 311_000, 0),
            None
        );
        // 复制新内容后立即打开（早于轮询）也应返回
        assert_eq!(
            check_and_consume_text(&mut state, 13, Some(r#"{"a":1}"#.to_string()), 320_000, 180),
            Some(r#"{"a":1}"#.to_string())
        );
        // 纯空白不触发，但清空上次已消费哈希
        assert_eq!(
            check_and_consume_text(&mut state, 14, Some("   ".to_string()), 325_000, 180),
            None
        );
        // 之后在有效时间内重新复制原内容应再次触发
        let h_again = sha256_hex(br#"{"a":1}"#);
        note_observed_text(&mut state, h_again, 330_000, false);
        assert_eq!(
            check_and_consume_text(&mut state, 15, Some(r#"{"a":1}"#.to_string()), 335_000, 180),
            Some(r#"{"a":1}"#.to_string())
        );
    }
}
