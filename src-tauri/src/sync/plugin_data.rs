use std::collections::{BTreeMap, HashSet};
use std::fs;

use serde_json::Value;

use crate::config::{load_enabled_plugins, write_json_atomic, LukitConfig};
use crate::error::{LukitError, LukitResult};
use crate::paths::LukitPaths;
use crate::plugin::manifest::validate_plugin_id;
use crate::store;

use super::types::{
    file_mtime_unix_secs, max_plugin_sync_bytes, SyncBundle, SyncableAppConfig,
};

/// 读取指定插件的可同步配置（不存在则返回空对象 {}）
pub fn read_plugin_sync_data(paths: &LukitPaths, plugin_id: &str) -> LukitResult<Value> {
    validate_plugin_id(plugin_id)?;
    let path = paths.plugin_sync_data_path(plugin_id);
    if !path.exists() {
        return Ok(Value::Object(serde_json::Map::new()));
    }
    let raw = fs::read_to_string(&path)?;
    let parsed: Value = serde_json::from_str(&raw)?;
    Ok(parsed)
}

/// 写入指定插件的可同步配置，严格校验单插件数据量上限
pub fn write_plugin_sync_data(
    paths: &LukitPaths,
    plugin_id: &str,
    data: &Value,
    max_bytes: usize,
) -> LukitResult<usize> {
    validate_plugin_id(plugin_id)?;
    let serialized = serde_json::to_vec(data)?;
    if serialized.len() > max_bytes {
        return Err(LukitError::SyncQuotaExceeded {
            plugin_id: plugin_id.to_string(),
            size: serialized.len(),
            limit: max_bytes,
        });
    }
    let path = paths.plugin_sync_data_path(plugin_id);
    write_json_atomic(&path, data)?;
    Ok(serialized.len())
}

pub fn delete_plugin_sync_data(paths: &LukitPaths, plugin_id: &str) -> LukitResult<()> {
    validate_plugin_id(plugin_id)?;
    let path = paths.plugin_sync_data_path(plugin_id);
    if path.exists() {
        fs::remove_file(&path)?;
    }
    Ok(())
}

pub fn plugin_sync_used_bytes(paths: &LukitPaths, plugin_id: &str) -> LukitResult<usize> {
    validate_plugin_id(plugin_id)?;
    let path = paths.plugin_sync_data_path(plugin_id);
    if !path.exists() {
        return Ok(0);
    }
    let raw = fs::read(&path)?;
    Ok(raw.len())
}

pub fn collect_all_plugin_sync_data(
    paths: &LukitPaths,
    max_bytes: usize,
) -> BTreeMap<String, Value> {
    let mut map = BTreeMap::new();
    let Ok(entries) = fs::read_dir(&paths.plugins_dir) else {
        return map;
    };

    for entry in entries.flatten() {
        let dir = entry.path();
        if !dir.is_dir() {
            continue;
        }
        let Some(plugin_id) = dir.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if validate_plugin_id(plugin_id).is_err() {
            continue;
        }
        let sync_file = paths.plugin_sync_data_path(plugin_id);
        if !sync_file.is_file() {
            continue;
        }
        if let Ok(raw) = fs::read(&sync_file) {
            if raw.len() <= max_bytes {
                if let Ok(val) = serde_json::from_slice::<Value>(&raw) {
                    map.insert(plugin_id.to_string(), val);
                }
            }
        }
    }
    map
}

pub fn restore_all_plugin_sync_data(
    paths: &LukitPaths,
    data_map: &BTreeMap<String, Value>,
    max_bytes: usize,
) -> LukitResult<usize> {
    let mut restored = 0usize;
    for (plugin_id, val) in data_map {
        if validate_plugin_id(plugin_id).is_err() {
            continue;
        }
        if write_plugin_sync_data(paths, plugin_id, val, max_bytes).is_ok() {
            restored += 1;
        }
    }
    Ok(restored)
}

pub(super) fn build_local_bundle(
    paths: &LukitPaths,
    cfg: &LukitConfig,
    fallback_ts: u64,
) -> LukitResult<SyncBundle> {
    let max_bytes = max_plugin_sync_bytes(cfg);
    let enabled_plugins = load_enabled_plugins(paths)?;
    let plugin_sync_data = collect_all_plugin_sync_data(paths, max_bytes);

    let mut local_mtime = file_mtime_unix_secs(&paths.config_path())
        .max(file_mtime_unix_secs(&paths.community_plugins_path()));
    for plugin_id in plugin_sync_data.keys() {
        local_mtime = local_mtime.max(file_mtime_unix_secs(&paths.plugin_sync_data_path(plugin_id)));
    }
    let updated_at = if local_mtime > 0 {
        local_mtime
    } else {
        fallback_ts
    };

    Ok(SyncBundle {
        version: 2,
        updated_at,
        config: SyncableAppConfig::from(cfg),
        enabled_plugins,
        plugin_sync_data,
    })
}

/// 自动从内置官方商店补装本地缺失的已启用插件，返回 (已自动补装列表, 仍缺失列表)
pub async fn auto_install_missing_plugins(
    paths: &LukitPaths,
    enabled_plugins: &[String],
) -> (Vec<String>, Vec<String>) {
    let missing_ids: Vec<String> = enabled_plugins
        .iter()
        .filter(|id| !paths.plugin_dir(id).join("manifest.json").is_file())
        .cloned()
        .collect();

    if missing_ids.is_empty() {
        return (Vec::new(), Vec::new());
    }

    let empty = HashSet::new();
    let Ok(catalog) = store::fetch_default_store_catalog(None, paths, &empty, &empty, false).await else {
        return (Vec::new(), missing_ids);
    };

    let mut auto_installed = Vec::new();
    let mut still_missing = Vec::new();

    for id in missing_ids {
        if let Some(view) = catalog.plugins.iter().find(|p| p.entry.id == id) {
            match store::download_and_install_plugin(None, paths, &view.entry).await {
                Ok(_) => auto_installed.push(id),
                Err(err) => {
                    eprintln!("[lukit] auto-install missing plugin '{id}' failed: {err}");
                    still_missing.push(id);
                }
            }
        } else {
            still_missing.push(id);
        }
    }

    (auto_installed, still_missing)
}
