use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{OnceLock, RwLock};
use std::time::SystemTime;

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use sha2::{Digest, Sha256};

use super::image_util::downscale_png_if_needed;
use super::platform::extract_platform_icon_png;

const MAX_ICON_MEM_ENTRIES: usize = 64;
const MAX_ICON_PIXEL_DIM: u32 = 72;
const ICON_CACHE_VERSION: &str = "v5_72aa:";

static ICON_MEM_CACHE: OnceLock<RwLock<HashMap<String, Option<String>>>> = OnceLock::new();
static ICON_INIT_DIRS: OnceLock<RwLock<HashSet<PathBuf>>> = OnceLock::new();

fn icon_mem_cache() -> &'static RwLock<HashMap<String, Option<String>>> {
    ICON_MEM_CACHE.get_or_init(|| RwLock::new(HashMap::new()))
}

/// 后台闲置休眠时清空 Rust 侧图标内存缓存（保留磁盘 PNG 缓存，唤起时按需秒级回读）
pub fn clear_icon_mem_cache() {
    if let Ok(mut guard) = icon_mem_cache().write() {
        guard.clear();
        guard.shrink_to_fit();
    }
}

fn ensure_cache_dir_once(cache_dir: &Path) {
    let dirs = ICON_INIT_DIRS.get_or_init(|| RwLock::new(HashSet::new()));
    if let Ok(guard) = dirs.read() {
        if guard.contains(cache_dir) {
            return;
        }
    }
    let _ = fs::create_dir_all(cache_dir);
    if let Ok(mut guard) = dirs.write() {
        guard.insert(cache_dir.to_path_buf());
    }
}

fn icon_cache_file(trimmed: &str, cache_dir: &Path) -> PathBuf {
    let mut hasher = Sha256::new();
    hasher.update(ICON_CACHE_VERSION.as_bytes());
    hasher.update(trimmed.as_bytes());
    let key = hex::encode(hasher.finalize());
    cache_dir.join(format!("{}.png", &key[..16]))
}

fn read_cached_icon_only(trimmed: &str, cache_dir: &Path) -> Option<Option<String>> {
    if let Ok(guard) = icon_mem_cache().read() {
        if let Some(hit) = guard.get(trimmed) {
            return Some(hit.clone());
        }
    }
    let cache_file = icon_cache_file(trimmed, cache_dir);
    if let Ok(bytes) = fs::read(&cache_file) {
        let uri = if !bytes.is_empty() {
            Some(format!("data:image/png;base64,{}", STANDARD.encode(bytes)))
        } else {
            None
        };
        if let Ok(mut guard) = icon_mem_cache().write() {
            if guard.len() >= MAX_ICON_MEM_ENTRIES {
                guard.clear();
            }
            guard.insert(trimmed.to_string(), uri.clone());
        }
        return Some(uri);
    }
    None
}

/// 按需提取应用图标（一级内存缓存 + 二级磁盘 PNG 缓存），返回可直接用于 <img src> 的 data URI
pub fn extract_app_icon_data_uri(exec: &str, cache_dir: &Path) -> Option<String> {
    let trimmed = exec.trim();
    if trimmed.is_empty() {
        return None;
    }

    if let Some(cached) = read_cached_icon_only(trimmed, cache_dir) {
        return cached;
    }

    ensure_cache_dir_once(cache_dir);
    let cache_file = icon_cache_file(trimmed, cache_dir);
    let result = if let Some(raw_png_bytes) = extract_platform_icon_png(trimmed) {
        let png_bytes = downscale_png_if_needed(raw_png_bytes, MAX_ICON_PIXEL_DIM);
        let _ = fs::write(&cache_file, &png_bytes);
        Some(format!(
            "data:image/png;base64,{}",
            STANDARD.encode(png_bytes)
        ))
    } else {
        None
    };

    if let Ok(mut guard) = icon_mem_cache().write() {
        if guard.len() >= MAX_ICON_MEM_ENTRIES {
            guard.clear();
        }
        guard.insert(trimmed.to_string(), result.clone());
    }
    result
}

/// 批量提取图标：先无锁完成内存与磁盘缓存命中，仅对真正缺失项触发平台提取
pub fn extract_app_icons_batch(
    execs: &[String],
    cache_dir: &Path,
) -> HashMap<String, Option<String>> {
    let mut out = HashMap::with_capacity(execs.len());
    let mut missing = Vec::new();
    for exec in execs {
        if out.contains_key(exec) {
            continue;
        }
        let trimmed = exec.trim();
        if trimmed.is_empty() {
            out.insert(exec.clone(), None);
            continue;
        }
        if let Some(cached) = read_cached_icon_only(trimmed, cache_dir) {
            out.insert(exec.clone(), cached);
        } else {
            missing.push(exec.clone());
        }
    }
    for exec in missing {
        let uri = extract_app_icon_data_uri(&exec, cache_dir);
        out.insert(exec, uri);
    }
    out
}

/// 异步清理磁盘图标缓存目录，保留最近修改的 max_files 个文件，避免长期使用无限增长
pub fn prune_icon_cache_dir(cache_dir: &Path, max_files: usize) {
    let Ok(read_dir) = fs::read_dir(cache_dir) else {
        return;
    };
    let mut entries: Vec<(PathBuf, SystemTime)> = read_dir
        .flatten()
        .filter_map(|entry| {
            let path = entry.path();
            if !path.is_file() {
                return None;
            }
            let mtime = entry
                .metadata()
                .and_then(|m| m.modified())
                .unwrap_or(SystemTime::UNIX_EPOCH);
            Some((path, mtime))
        })
        .collect();
    if entries.len() <= max_files {
        return;
    }
    entries.sort_by(|a, b| b.1.cmp(&a.1));
    for (path, _) in entries.into_iter().skip(max_files) {
        let _ = fs::remove_file(path);
    }
}
