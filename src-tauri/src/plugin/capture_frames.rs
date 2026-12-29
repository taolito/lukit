use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use ring::rand::{SecureRandom, SystemRandom};

const MAX_CAPTURE_FRAMES: usize = 24;
const MAX_CAPTURE_TOTAL_BYTES: usize = 128 * 1024 * 1024; // 128 MiB
const CAPTURE_FRAME_TTL: Duration = Duration::from_secs(300);

#[derive(Debug, Clone)]
pub struct CaptureFrameEntry {
    pub plugin_id: String,
    pub width: u32,
    pub height: u32,
    pub mime: &'static str,
    pub format: &'static str,
    /// 使用 Arc 共享底层像素缓冲区，避免每次读取/裁剪/编码/写剪贴板都在锁内深拷贝整帧（4K ~33MB）
    pub bytes: Arc<Vec<u8>>,
    pub created_at: Instant,
}

#[derive(Default)]
struct CaptureFrameStore {
    frames: HashMap<String, CaptureFrameEntry>,
    order: Vec<String>,
    total_bytes: usize,
}

static FRAME_STORE: OnceLock<Mutex<CaptureFrameStore>> = OnceLock::new();
static FRAME_SEQ: AtomicU64 = AtomicU64::new(1);

fn store() -> &'static Mutex<CaptureFrameStore> {
    FRAME_STORE.get_or_init(|| Mutex::new(CaptureFrameStore::default()))
}

impl CaptureFrameStore {
    fn purge_expired(&mut self, now: Instant) {
        let expired: Vec<String> = self
            .frames
            .iter()
            .filter(|(_, f)| now.duration_since(f.created_at) >= CAPTURE_FRAME_TTL)
            .map(|(k, _)| k.clone())
            .collect();
        for id in expired {
            self.remove_id(&id);
        }
    }

    fn remove_id(&mut self, id: &str) -> bool {
        if let Some(removed) = self.frames.remove(id) {
            self.total_bytes = self.total_bytes.saturating_sub(removed.bytes.len());
            self.order.retain(|k| k != id);
            true
        } else {
            false
        }
    }

    fn evict_if_needed(&mut self, incoming_bytes: usize) {
        while !self.order.is_empty()
            && (self.frames.len() >= MAX_CAPTURE_FRAMES
                || self.total_bytes.saturating_add(incoming_bytes) > MAX_CAPTURE_TOTAL_BYTES)
        {
            let oldest = self.order.remove(0);
            if let Some(removed) = self.frames.remove(&oldest) {
                self.total_bytes = self.total_bytes.saturating_sub(removed.bytes.len());
            }
        }
    }
}

fn generate_frame_id() -> String {
    let mut bytes = [0u8; 16];
    let rng = SystemRandom::new();
    if rng.fill(&mut bytes).is_ok() {
        return format!("f{}", hex::encode(bytes));
    }
    let seq = FRAME_SEQ.fetch_add(1, Ordering::Relaxed);
    format!("f{seq}")
}

/// 将截屏帧写入进程内零拷贝缓存，返回 (frame_id, total_bytes)
pub fn put_capture_frame(
    plugin_id: &str,
    width: u32,
    height: u32,
    mime: &'static str,
    format: &'static str,
    bytes: Vec<u8>,
) -> (String, usize) {
    let frame_id = generate_frame_id();
    let incoming_len = bytes.len();
    let now = Instant::now();
    let shared_bytes = Arc::new(bytes);

    if let Ok(mut guard) = store().lock() {
        guard.purge_expired(now);
        guard.evict_if_needed(incoming_len);
        guard.total_bytes = guard.total_bytes.saturating_add(incoming_len);
        guard.order.push(frame_id.clone());
        guard.frames.insert(
            frame_id.clone(),
            CaptureFrameEntry {
                plugin_id: plugin_id.to_string(),
                width,
                height,
                mime,
                format,
                bytes: shared_bytes,
                created_at: now,
            },
        );
        return (frame_id, guard.total_bytes);
    }

    (frame_id, incoming_len)
}

/// 读取归属于指定插件的截屏帧（严格按 plugin_id 隔离，O(1) Arc 零拷贝返回）
pub fn get_capture_frame(plugin_id: &str, frame_id: &str) -> Option<CaptureFrameEntry> {
    let now = Instant::now();
    let mut guard = store().lock().ok()?;
    guard.purge_expired(now);
    let entry = guard.frames.get(frame_id)?;
    if entry.plugin_id != plugin_id {
        return None;
    }
    Some(entry.clone())
}

/// 释放指定插件的单个或全部截屏帧，返回释放数量
pub fn release_capture_frame(plugin_id: &str, frame_id: Option<&str>) -> usize {
    let Ok(mut guard) = store().lock() else {
        return 0;
    };
    if let Some(id) = frame_id.map(str::trim).filter(|s| !s.is_empty()) {
        let owned = guard
            .frames
            .get(id)
            .map(|e| e.plugin_id == plugin_id)
            .unwrap_or(false);
        if owned && guard.remove_id(id) {
            return 1;
        }
        return 0;
    }

    let ids: Vec<String> = guard
        .frames
        .iter()
        .filter(|(_, e)| e.plugin_id == plugin_id)
        .map(|(k, _)| k.clone())
        .collect();
    let mut count = 0usize;
    for id in ids {
        if guard.remove_id(&id) {
            count += 1;
        }
    }
    count
}

/// 主动清理所有已过期的截屏帧（供窗口深度空闲收敛调用，避免单次截图后大块 RGBA 缓冲长期滞留）
pub fn purge_expired_frames() -> usize {
    let Ok(mut guard) = store().lock() else {
        return 0;
    };
    let before = guard.frames.len();
    guard.purge_expired(Instant::now());
    before.saturating_sub(guard.frames.len())
}

/// 从指定 raw_rgba 截屏帧中原生裁剪出子区域，返回 (out_w, out_h, cropped_rgba)
pub fn crop_rgba_bytes(
    src_width: u32,
    src_height: u32,
    src_rgba: &[u8],
    x: u32,
    y: u32,
    width: u32,
    height: u32,
) -> Result<(u32, u32, Vec<u8>), String> {
    if src_width == 0 || src_height == 0 || width == 0 || height == 0 {
        return Err("裁剪区域尺寸必须大于 0".to_string());
    }
    if x >= src_width || y >= src_height {
        return Err("裁剪起点超出源帧范围".to_string());
    }
    let out_w = width.min(src_width - x);
    let out_h = height.min(src_height - y);
    let expected = (src_width as usize)
        .checked_mul(src_height as usize)
        .and_then(|v| v.checked_mul(4))
        .ok_or_else(|| "源帧尺寸溢出".to_string())?;
    if src_rgba.len() < expected {
        return Err("源帧 RGBA 像素长度不足".to_string());
    }
    let row_stride = (src_width as usize) * 4;
    let out_row_bytes = (out_w as usize) * 4;
    let mut out = vec![0u8; out_row_bytes * (out_h as usize)];
    for row in 0..(out_h as usize) {
        let src_start = ((y as usize) + row) * row_stride + (x as usize) * 4;
        let dst_start = row * out_row_bytes;
        out[dst_start..dst_start + out_row_bytes]
            .copy_from_slice(&src_rgba[src_start..src_start + out_row_bytes]);
    }
    Ok((out_w, out_h, out))
}

/// 统计各插件当前占用的零拷贝帧缓存数量与总字节数（供任务管理器展示）
pub fn snapshot_plugin_frame_stats() -> HashMap<String, (usize, usize)> {
    let Ok(mut guard) = store().lock() else {
        return HashMap::new();
    };
    guard.purge_expired(Instant::now());
    let mut stats: HashMap<String, (usize, usize)> = HashMap::new();
    for entry in guard.frames.values() {
        let slot = stats.entry(entry.plugin_id.clone()).or_insert((0, 0));
        slot.0 += 1;
        slot.1 = slot.1.saturating_add(entry.bytes.len());
    }
    stats
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_capture_frame_isolation_and_release() {
        let (fid, _) = put_capture_frame(
            "shot-a",
            100,
            50,
            "application/octet-stream",
            "raw_rgba",
            vec![1, 2, 3, 4],
        );
        assert!(get_capture_frame("shot-b", &fid).is_none());
        let got = get_capture_frame("shot-a", &fid).expect("owner should read frame");
        assert_eq!(got.width, 100);
        assert_eq!(got.height, 50);
        assert_eq!(*got.bytes, vec![1, 2, 3, 4]);
        // 验证 Arc 共享引用零拷贝
        let got2 = get_capture_frame("shot-a", &fid).expect("owner should read frame again");
        assert!(Arc::ptr_eq(&got.bytes, &got2.bytes));

        assert_eq!(release_capture_frame("shot-b", Some(&fid)), 0);
        assert_eq!(release_capture_frame("shot-a", Some(&fid)), 1);
        assert!(get_capture_frame("shot-a", &fid).is_none());
    }

    #[test]
    fn test_crop_rgba_bytes() {
        let mut src = vec![0u8; 4 * 4 * 4];
        for y in 0..4u32 {
            for x in 0..4u32 {
                let idx = ((y * 4 + x) * 4) as usize;
                src[idx] = x as u8;
                src[idx + 1] = y as u8;
                src[idx + 2] = 99;
                src[idx + 3] = 255;
            }
        }
        let (cw, ch, cropped) = crop_rgba_bytes(4, 4, &src, 1, 2, 2, 2).unwrap();
        assert_eq!((cw, ch), (2, 2));
        assert_eq!(&cropped[0..4], &[1, 2, 99, 255]);
        assert_eq!(&cropped[4..8], &[2, 2, 99, 255]);
        assert_eq!(&cropped[8..12], &[1, 3, 99, 255]);
        assert_eq!(&cropped[12..16], &[2, 3, 99, 255]);
    }
}
