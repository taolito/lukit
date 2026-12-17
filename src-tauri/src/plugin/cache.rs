use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::PathBuf;
use std::sync::{OnceLock, RwLock};

use crate::config::load_enabled_plugins;
use crate::error::{LukitError, LukitResult};
use crate::paths::LukitPaths;
use crate::plugin::manifest::{validate_plugin_id, PluginManifest};

#[derive(Default)]
struct RootPluginCache {
    enabled: Option<HashSet<String>>,
    manifests: HashMap<String, PluginManifest>,
}

static PLUGIN_CACHE: OnceLock<RwLock<HashMap<PathBuf, RootPluginCache>>> = OnceLock::new();

fn cache_store() -> &'static RwLock<HashMap<PathBuf, RootPluginCache>> {
    PLUGIN_CACHE.get_or_init(|| RwLock::new(HashMap::new()))
}

/// 当插件安装、卸载、启停或同步变更时清空对应数据目录的内存缓存
pub fn invalidate_plugin_cache(paths: &LukitPaths) {
    if let Ok(mut guard) = cache_store().write() {
        guard.remove(&paths.root);
    }
    crate::plugin::protocol::invalidate_asset_cache(paths);
}

/// 极速判断插件是否已启用（命中进程内存缓存，免去每次 plugin:// 请求读盘）
pub fn is_plugin_enabled_cached(paths: &LukitPaths, plugin_id: &str) -> bool {
    if validate_plugin_id(plugin_id).is_err() {
        return false;
    }

    if let Ok(guard) = cache_store().read() {
        if let Some(entry) = guard.get(&paths.root) {
            if let Some(enabled) = &entry.enabled {
                return enabled.contains(plugin_id);
            }
        }
    }

    let enabled_set: HashSet<String> = load_enabled_plugins(paths)
        .unwrap_or_default()
        .into_iter()
        .collect();
    let hit = enabled_set.contains(plugin_id);

    if let Ok(mut guard) = cache_store().write() {
        let entry = guard.entry(paths.root.clone()).or_default();
        entry.enabled = Some(enabled_set);
    }
    hit
}

/// 极速读取已启用插件的 manifest.json（命中进程内存缓存，免去每次 IPC / 快捷键重复读盘与反序列化）
pub fn get_enabled_manifest_cached(
    paths: &LukitPaths,
    plugin_id: &str,
) -> LukitResult<PluginManifest> {
    validate_plugin_id(plugin_id)?;

    if !is_plugin_enabled_cached(paths, plugin_id) {
        return Err(LukitError::PluginNotEnabled(plugin_id.to_string()));
    }

    if let Ok(guard) = cache_store().read() {
        if let Some(entry) = guard.get(&paths.root) {
            if let Some(manifest) = entry.manifests.get(plugin_id) {
                return Ok(manifest.clone());
            }
        }
    }

    let manifest_path = paths.plugin_dir(plugin_id).join("manifest.json");
    let raw = fs::read_to_string(&manifest_path)
        .map_err(|_| LukitError::PluginNotEnabled(plugin_id.to_string()))?;
    let manifest: PluginManifest = serde_json::from_str(&raw)?;

    if let Ok(mut guard) = cache_store().write() {
        let entry = guard.entry(paths.root.clone()).or_default();
        entry.manifests.insert(plugin_id.to_string(), manifest.clone());
    }
    Ok(manifest)
}
