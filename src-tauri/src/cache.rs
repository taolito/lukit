use std::fs;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::error::LukitResult;
use crate::search::engine::IndexedItem;

pub const APP_INDEX_CACHE_VERSION: u32 = 1;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppIndexCache {
    pub version: u32,
    pub updated_at_secs: u64,
    pub items: Vec<IndexedItem>,
}

impl AppIndexCache {
    pub fn new(items: Vec<IndexedItem>) -> Self {
        let updated_at_secs = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        Self {
            version: APP_INDEX_CACHE_VERSION,
            updated_at_secs,
            items,
        }
    }
}

/// 冷启动快速加载二进制索引缓存；若文件不存在或版本不匹配则返回 None
pub fn load_app_index(path: &Path) -> Option<AppIndexCache> {
    let bytes = fs::read(path).ok()?;
    let cache: AppIndexCache = bincode::deserialize(&bytes).ok()?;
    if cache.version != APP_INDEX_CACHE_VERSION {
        return None;
    }
    Some(cache)
}

/// 原子写入二进制索引缓存（先写临时文件再 rename，避免写入中断导致缓存损坏）
pub fn save_app_index(path: &Path, cache: &AppIndexCache) -> LukitResult<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let bytes = bincode::serialize(cache)?;
    let tmp_path = path.with_extension("bin.tmp");
    fs::write(&tmp_path, bytes)?;
    fs::rename(&tmp_path, path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::search::engine::{builtin_items, IndexedItem};

    #[test]
    fn test_app_index_cache_atomic_roundtrip() {
        let tmp_dir = std::env::temp_dir().join(format!(
            "lukit_cache_test_{}",
            std::process::id()
        ));
        let cache_path = tmp_dir.join("app-index.bin");

        let indexed: Vec<IndexedItem> = builtin_items()
            .into_iter()
            .map(IndexedItem::from_item)
            .collect();
        let expected_len = indexed.len();

        let cache = AppIndexCache::new(indexed);
        save_app_index(&cache_path, &cache).expect("save cache");

        let loaded = load_app_index(&cache_path).expect("load cache");
        assert_eq!(loaded.version, APP_INDEX_CACHE_VERSION);
        assert_eq!(loaded.items.len(), expected_len);

        let _ = fs::remove_dir_all(&tmp_dir);
    }
}
