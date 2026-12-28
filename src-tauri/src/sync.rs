use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fs;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use reqwest::Method;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::config::{CustomRegexRule, OcrConfig, 
    load_enabled_plugins, save_config, save_enabled_plugins, write_json_atomic, LukitConfig,
    SearchConfig, WebDavConfig, WindowConfig,
};
use crate::error::{LukitError, LukitResult};
use crate::paths::LukitPaths;
use crate::plugin::manifest::validate_plugin_id;
use crate::store;

pub const DEFAULT_MAX_PLUGIN_SYNC_KB: usize = 64;
pub const MIN_PLUGIN_SYNC_KB: usize = 16;
pub const MAX_PLUGIN_SYNC_KB: usize = 512;

pub fn max_plugin_sync_bytes(cfg: &LukitConfig) -> usize {
    cfg.webdav
        .max_plugin_sync_kb
        .clamp(MIN_PLUGIN_SYNC_KB, MAX_PLUGIN_SYNC_KB)
        * 1024
}

fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn file_mtime_unix_secs(path: &std::path::Path) -> u64 {
    fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn default_sync_true() -> bool {
    true
}

/// 仅包含可安全跨设备同步的软件配置（不包含本地 WebDAV 凭据）
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncableAppConfig {
    pub shortcut: String,
    pub theme: String,
    pub material: String,
    pub max_recent_items: usize,
    pub recent_ids: Vec<String>,
    pub search: SearchConfig,
    pub color_scheme: String,
    pub window: WindowConfig,
    pub plugin_shortcuts: BTreeMap<String, String>,
    #[serde(default)]
    pub custom_regex_rules: Vec<CustomRegexRule>,
    #[serde(default)]
    pub ocr: OcrConfig,
    #[serde(default = "default_sync_true")]
    pub auto_install_plugin_runtimes: bool,
}

impl From<&LukitConfig> for SyncableAppConfig {
    fn from(cfg: &LukitConfig) -> Self {
        Self {
            shortcut: cfg.shortcut.clone(),
            theme: cfg.theme.clone(),
            material: cfg.material.clone(),
            max_recent_items: cfg.max_recent_items,
            recent_ids: cfg.recent_ids.clone(),
            search: cfg.search.clone(),
            color_scheme: cfg.color_scheme.clone(),
            window: cfg.window.clone(),
            plugin_shortcuts: cfg
                .plugin_shortcuts
                .iter()
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect(),
            custom_regex_rules: cfg.custom_regex_rules.clone(),
            ocr: cfg.ocr.clone(),
            auto_install_plugin_runtimes: cfg.auto_install_plugin_runtimes,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncBundle {
    pub version: u32,
    pub updated_at: u64,
    pub config: SyncableAppConfig,
    pub enabled_plugins: Vec<String>,
    /// 插件通过 sync.write API 显式写入的可同步配置（每插件受大小上限约束）
    pub plugin_sync_data: BTreeMap<String, Value>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncReport {
    pub synced_at: u64,
    pub plugin_count: usize,
    pub total_bytes: usize,
    pub remote_url: String,
    pub skipped: bool,
    pub local_updated: bool,
    pub remote_pushed: bool,
    pub merged_fields: usize,
    pub content_hash: String,
    pub etag: Option<String>,
    pub auto_installed_plugins: Vec<String>,
    pub missing_plugins: Vec<String>,
}

/// 计算同步内容的确定性 SHA-256（排除 updated_at），用于无变更跳过与去重
pub fn compute_bundle_content_hash(bundle: &SyncBundle) -> LukitResult<String> {
    #[derive(Serialize)]
    struct HashView<'a> {
        version: u32,
        config: &'a SyncableAppConfig,
        enabled_plugins: &'a [String],
        plugin_sync_data: &'a BTreeMap<String, Value>,
    }
    let bytes = serde_json::to_vec(&HashView {
        version: bundle.version,
        config: &bundle.config,
        enabled_plugins: &bundle.enabled_plugins,
        plugin_sync_data: &bundle.plugin_sync_data,
    })?;
    let mut hasher = Sha256::new();
    hasher.update(&bytes);
    Ok(hex::encode(hasher.finalize()))
}

pub fn load_sync_base(paths: &LukitPaths) -> Option<SyncBundle> {
    let raw = fs::read_to_string(paths.sync_base_path()).ok()?;
    serde_json::from_str::<SyncBundle>(&raw).ok()
}

pub fn save_sync_base(paths: &LukitPaths, bundle: &SyncBundle) {
    let _ = write_json_atomic(&paths.sync_base_path(), bundle);
}

fn save_pre_pull_backup(paths: &LukitPaths, current_cfg: &LukitConfig, ts: u64) {
    let backup_dir = paths.root.join("backups");
    if fs::create_dir_all(&backup_dir).is_err() {
        return;
    }
    let snapshot = serde_json::json!({
        "backedUpAt": ts,
        "config": SyncableAppConfig::from(current_cfg),
        "enabledPlugins": load_enabled_plugins(paths).unwrap_or_default(),
    });
    if let Ok(bytes) = serde_json::to_vec(&snapshot) {
        let _ = fs::write(backup_dir.join(format!("sync-pre-pull-{ts}.json")), bytes);
    }
    // 仅保留最近 3 份拉取前本地快照
    if let Ok(entries) = fs::read_dir(&backup_dir) {
        let mut backups: Vec<_> = entries
            .flatten()
            .filter(|e| {
                e.file_name()
                    .to_str()
                    .map(|n| n.starts_with("sync-pre-pull-") && n.ends_with(".json"))
                    .unwrap_or(false)
            })
            .collect();
        if backups.len() > 3 {
            backups.sort_by_key(|e| e.file_name());
            let remove_count = backups.len() - 3;
            for old in backups.into_iter().take(remove_count) {
                let _ = fs::remove_file(old.path());
            }
        }
    }
}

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

fn build_local_bundle(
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

fn merge_scalar<T: PartialEq + Clone>(
    base: Option<&T>,
    local: &T,
    remote: &T,
    prefer_remote: bool,
    merged_fields: &mut usize,
) -> T {
    if local == remote {
        return local.clone();
    }
    if let Some(b) = base {
        if local == b {
            *merged_fields += 1;
            return remote.clone();
        }
        if remote == b {
            *merged_fields += 1;
            return local.clone();
        }
    }
    *merged_fields += 1;
    if prefer_remote {
        remote.clone()
    } else {
        local.clone()
    }
}

fn merge_string_map(
    base: Option<&BTreeMap<String, String>>,
    local: &BTreeMap<String, String>,
    remote: &BTreeMap<String, String>,
    prefer_remote: bool,
    merged_fields: &mut usize,
) -> BTreeMap<String, String> {
    let mut keys: BTreeSet<&String> = BTreeSet::new();
    if let Some(b) = base {
        keys.extend(b.keys());
    }
    keys.extend(local.keys());
    keys.extend(remote.keys());

    let mut out = BTreeMap::new();
    for k in keys {
        let b_val = base.and_then(|b| b.get(k));
        let l_val = local.get(k);
        let r_val = remote.get(k);

        let chosen = if l_val == r_val {
            l_val
        } else if base.is_some() && l_val == b_val {
            *merged_fields += 1;
            r_val
        } else if base.is_some() && r_val == b_val {
            *merged_fields += 1;
            l_val
        } else if base.is_none() {
            // 首次合并（无基准）：保留两边独有项，冲突键以 prefer_remote 为准
            *merged_fields += 1;
            match (l_val, r_val) {
                (Some(_), None) => l_val,
                (None, Some(_)) => r_val,
                _ => {
                    if prefer_remote {
                        r_val
                    } else {
                        l_val
                    }
                }
            }
        } else {
            *merged_fields += 1;
            if prefer_remote {
                r_val
            } else {
                l_val
            }
        };

        if let Some(v) = chosen {
            out.insert(k.clone(), v.clone());
        }
    }
    out
}

fn merge_json_value(
    base: Option<&Value>,
    local: Option<&Value>,
    remote: Option<&Value>,
    prefer_remote: bool,
    merged_fields: &mut usize,
) -> Option<Value> {
    if local == remote {
        return local.cloned();
    }
    if base.is_some() && local == base {
        *merged_fields += 1;
        return remote.cloned();
    }
    if base.is_some() && remote == base {
        *merged_fields += 1;
        return local.cloned();
    }

    // 两边都是 JSON 对象时，递归执行键级三方合并
    if let (Some(Value::Object(l_obj)), Some(Value::Object(r_obj))) = (local, remote) {
        let b_obj = base.and_then(|v| v.as_object());
        let mut keys: BTreeSet<&String> = BTreeSet::new();
        if let Some(b) = b_obj {
            keys.extend(b.keys());
        }
        keys.extend(l_obj.keys());
        keys.extend(r_obj.keys());

        let mut merged_obj = serde_json::Map::new();
        for k in keys {
            let b_child = b_obj.and_then(|b| b.get(k));
            let l_child = l_obj.get(k);
            let r_child = r_obj.get(k);
            if let Some(v) = merge_json_value(
                b_child,
                l_child,
                r_child,
                prefer_remote,
                merged_fields,
            ) {
                merged_obj.insert(k.clone(), v);
            }
        }
        return Some(Value::Object(merged_obj));
    }

    // 首次无基准合并时保留单边新增的插件数据，不丢失
    if base.is_none() {
        *merged_fields += 1;
        return match (local, remote) {
            (Some(v), None) => Some(v.clone()),
            (None, Some(v)) => Some(v.clone()),
            _ => {
                if prefer_remote {
                    remote.cloned()
                } else {
                    local.cloned()
                }
            }
        };
    }

    *merged_fields += 1;
    if prefer_remote {
        remote.cloned()
    } else {
        local.cloned()
    }
}

fn merge_enabled_plugins(
    base: Option<&[String]>,
    local: &[String],
    remote: &[String],
    merged_fields: &mut usize,
) -> Vec<String> {
    if local == remote {
        return local.to_vec();
    }
    *merged_fields += 1;

    if let Some(b) = base {
        let b_set: HashSet<&str> = b.iter().map(String::as_str).collect();
        let l_set: HashSet<&str> = local.iter().map(String::as_str).collect();
        let r_set: HashSet<&str> = remote.iter().map(String::as_str).collect();

        let mut out = Vec::new();
        let mut seen = HashSet::new();

        // 保留本地已有且未被云端删除的插件
        for id in local {
            let removed_remotely = b_set.contains(id.as_str()) && !r_set.contains(id.as_str());
            if !removed_remotely && seen.insert(id.clone()) {
                out.push(id.clone());
            }
        }
        // 加入云端新增的插件（本地未主动删除）
        for id in remote {
            let removed_locally = b_set.contains(id.as_str()) && !l_set.contains(id.as_str());
            if !removed_locally && seen.insert(id.clone()) {
                out.push(id.clone());
            }
        }
        out
    } else {
        // 无基准时做有序并集（云端优先，追加本地独有）
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        for id in remote.iter().chain(local.iter()) {
            if seen.insert(id.clone()) {
                out.push(id.clone());
            }
        }
        out
    }
}

fn merge_recent_ids(
    base: Option<&[String]>,
    local: &[String],
    remote: &[String],
    max_items: usize,
    prefer_remote: bool,
    merged_fields: &mut usize,
) -> Vec<String> {
    if local == remote {
        return local.to_vec();
    }
    if let Some(b) = base {
        if local == b {
            *merged_fields += 1;
            return remote.to_vec();
        }
        if remote == b {
            *merged_fields += 1;
            return local.to_vec();
        }
    }
    *merged_fields += 1;
    let cap = max_items.max(1);
    let mut out = Vec::with_capacity(cap);
    let mut seen = HashSet::new();
    let (first, second) = if prefer_remote {
        (remote, local)
    } else {
        (local, remote)
    };
    for id in first.iter().chain(second.iter()) {
        if seen.insert(id.clone()) {
            out.push(id.clone());
            if out.len() >= cap {
                break;
            }
        }
    }
    out
}

/// 字段级三方合并：以本地基准快照（若存在）为共同祖先，逐字段合并本地与云端变更
pub fn merge_sync_bundles(
    base: Option<&SyncBundle>,
    local: &SyncBundle,
    remote: &SyncBundle,
    synced_at: u64,
) -> (SyncBundle, usize) {
    let mut merged_fields = 0usize;
    // 无基准快照（新设备首次接入）时，冲突标量字段默认以云端为准；有基准时按最新修改时间裁决双边同时修改的冲突字段
    let prefer_remote = if base.is_none() {
        true
    } else {
        remote.updated_at >= local.updated_at
    };

    let bc = base.map(|b| &b.config);
    let lc = &local.config;
    let rc = &remote.config;

    let max_recent_items = merge_scalar(
        bc.map(|c| &c.max_recent_items),
        &lc.max_recent_items,
        &rc.max_recent_items,
        prefer_remote,
        &mut merged_fields,
    );

    let merged_config = SyncableAppConfig {
        shortcut: merge_scalar(
            bc.map(|c| &c.shortcut),
            &lc.shortcut,
            &rc.shortcut,
            prefer_remote,
            &mut merged_fields,
        ),
        theme: merge_scalar(
            bc.map(|c| &c.theme),
            &lc.theme,
            &rc.theme,
            prefer_remote,
            &mut merged_fields,
        ),
        material: merge_scalar(
            bc.map(|c| &c.material),
            &lc.material,
            &rc.material,
            prefer_remote,
            &mut merged_fields,
        ),
        max_recent_items,
        recent_ids: merge_recent_ids(
            bc.map(|c| c.recent_ids.as_slice()),
            &lc.recent_ids,
            &rc.recent_ids,
            max_recent_items,
            prefer_remote,
            &mut merged_fields,
        ),
        search: SearchConfig {
            pinyin: merge_scalar(
                bc.map(|c| &c.search.pinyin),
                &lc.search.pinyin,
                &rc.search.pinyin,
                prefer_remote,
                &mut merged_fields,
            ),
            frecency: merge_scalar(
                bc.map(|c| &c.search.frecency),
                &lc.search.frecency,
                &rc.search.frecency,
                prefer_remote,
                &mut merged_fields,
            ),
            apps_first: merge_scalar(
                bc.map(|c| &c.search.apps_first),
                &lc.search.apps_first,
                &rc.search.apps_first,
                prefer_remote,
                &mut merged_fields,
            ),
            regex_match: merge_scalar(
                bc.map(|c| &c.search.regex_match),
                &lc.search.regex_match,
                &rc.search.regex_match,
                prefer_remote,
                &mut merged_fields,
            ),
            clipboard_auto_fill_seconds: merge_scalar(
                bc.map(|c| &c.search.clipboard_auto_fill_seconds),
                &lc.search.clipboard_auto_fill_seconds,
                &rc.search.clipboard_auto_fill_seconds,
                prefer_remote,
                &mut merged_fields,
            ),
        },
        color_scheme: merge_scalar(
            bc.map(|c| &c.color_scheme),
            &lc.color_scheme,
            &rc.color_scheme,
            prefer_remote,
            &mut merged_fields,
        ),
        window: WindowConfig {
            width: merge_scalar(
                bc.map(|c| &c.window.width),
                &lc.window.width,
                &rc.window.width,
                prefer_remote,
                &mut merged_fields,
            ),
            height: merge_scalar(
                bc.map(|c| &c.window.height),
                &lc.window.height,
                &rc.window.height,
                prefer_remote,
                &mut merged_fields,
            ),
            hide_on_blur: merge_scalar(
                bc.map(|c| &c.window.hide_on_blur),
                &lc.window.hide_on_blur,
                &rc.window.hide_on_blur,
                prefer_remote,
                &mut merged_fields,
            ),
            view_retention_seconds: merge_scalar(
                bc.map(|c| &c.window.view_retention_seconds),
                &lc.window.view_retention_seconds,
                &rc.window.view_retention_seconds,
                prefer_remote,
                &mut merged_fields,
            ),
        },
        plugin_shortcuts: merge_string_map(
            bc.map(|c| &c.plugin_shortcuts),
            &lc.plugin_shortcuts,
            &rc.plugin_shortcuts,
            prefer_remote,
            &mut merged_fields,
        ),
        custom_regex_rules: merge_scalar(
            bc.map(|c| &c.custom_regex_rules),
            &lc.custom_regex_rules,
            &rc.custom_regex_rules,
            prefer_remote,
            &mut merged_fields,
        ),
        ocr: OcrConfig {
            provider: merge_scalar(
                bc.map(|c| &c.ocr.provider),
                &lc.ocr.provider,
                &rc.ocr.provider,
                prefer_remote,
                &mut merged_fields,
            ),
            model_id: merge_scalar(
                bc.map(|c| &c.ocr.model_id),
                &lc.ocr.model_id,
                &rc.ocr.model_id,
                prefer_remote,
                &mut merged_fields,
            ),
            idle_timeout_seconds: merge_scalar(
                bc.map(|c| &c.ocr.idle_timeout_seconds),
                &lc.ocr.idle_timeout_seconds,
                &rc.ocr.idle_timeout_seconds,
                prefer_remote,
                &mut merged_fields,
            ),
            skip_cls: merge_scalar(
                bc.map(|c| &c.ocr.skip_cls),
                &lc.ocr.skip_cls,
                &rc.ocr.skip_cls,
                prefer_remote,
                &mut merged_fields,
            ),
        },
        auto_install_plugin_runtimes: merge_scalar(
            bc.map(|c| &c.auto_install_plugin_runtimes),
            &lc.auto_install_plugin_runtimes,
            &rc.auto_install_plugin_runtimes,
            prefer_remote,
            &mut merged_fields,
        ),
    };

    let enabled_plugins = merge_enabled_plugins(
        base.map(|b| b.enabled_plugins.as_slice()),
        &local.enabled_plugins,
        &remote.enabled_plugins,
        &mut merged_fields,
    );

    let mut plugin_ids: BTreeSet<&String> = BTreeSet::new();
    if let Some(b) = base {
        plugin_ids.extend(b.plugin_sync_data.keys());
    }
    plugin_ids.extend(local.plugin_sync_data.keys());
    plugin_ids.extend(remote.plugin_sync_data.keys());

    let mut plugin_sync_data = BTreeMap::new();
    for pid in plugin_ids {
        let b_val = base.and_then(|b| b.plugin_sync_data.get(pid));
        let l_val = local.plugin_sync_data.get(pid);
        let r_val = remote.plugin_sync_data.get(pid);
        if let Some(v) = merge_json_value(b_val, l_val, r_val, prefer_remote, &mut merged_fields) {
            plugin_sync_data.insert(pid.clone(), v);
        }
    }

    (
        SyncBundle {
            version: 2,
            updated_at: synced_at,
            config: merged_config,
            enabled_plugins,
            plugin_sync_data,
        },
        merged_fields,
    )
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

fn apply_syncable_config(current_cfg: &LukitConfig, syncable: &SyncableAppConfig) -> LukitConfig {
    let mut merged = current_cfg.clone();
    merged.shortcut = syncable.shortcut.clone();
    merged.theme = syncable.theme.clone();
    merged.material = syncable.material.clone();
    merged.max_recent_items = syncable.max_recent_items;
    merged.recent_ids = syncable.recent_ids.clone();
    merged.search = syncable.search.clone();
    merged.color_scheme = syncable.color_scheme.clone();
    merged.window = syncable.window.clone();
    merged.plugin_shortcuts = syncable
        .plugin_shortcuts
        .iter()
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    merged.custom_regex_rules = syncable.custom_regex_rules.clone();
    merged.ocr = syncable.ocr.clone();
    merged.auto_install_plugin_runtimes = syncable.auto_install_plugin_runtimes;
    merged
}

pub fn sanitize_sync_folder(raw: &str) -> String {
    let normalized = raw.replace('\\', "/");
    let segments: Vec<&str> = normalized
        .split('/')
        .map(str::trim)
        .filter(|s| !s.is_empty() && *s != "." && *s != "..")
        .collect();
    if segments.is_empty() {
        "lukit".to_string()
    } else {
        segments.join("/")
    }
}

/// 解析云端专用同步目录路径列表（用于自动 MKCOL 建目录）及最终同步文件 URL
pub fn resolve_remote_urls(
    base_url: &str,
    sync_folder: &str,
    remote_path: &str,
) -> LukitResult<(Vec<String>, String)> {
    let base = base_url.trim().trim_end_matches('/');
    if !(base.starts_with("https://") || base.starts_with("http://")) {
        return Err(LukitError::SyncError(
            "WebDAV 服务器地址必须以 http:// 或 https:// 开头".to_string(),
        ));
    }

    let folder = sanitize_sync_folder(sync_folder);
    let file_name = remote_path
        .trim()
        .trim_start_matches('/')
        .rsplit('/')
        .next()
        .filter(|s| !s.is_empty())
        .unwrap_or("lukit-sync.json");

    // 若用户已在基础 URL 末尾填了同名文件夹（如 .../dav/lukit），避免重复拼出 /lukit/lukit
    let suffix = format!("/{folder}");
    let (folder_urls, folder_root) =
        if base.to_ascii_lowercase().ends_with(&suffix.to_ascii_lowercase()) {
            (vec![format!("{base}/")], base.to_string())
        } else {
            let mut urls = Vec::new();
            let mut cur = base.to_string();
            for seg in folder.split('/') {
                cur = format!("{cur}/{seg}");
                urls.push(format!("{cur}/"));
            }
            (urls, cur)
        };

    Ok((folder_urls, format!("{folder_root}/{file_name}")))
}

fn apply_basic_auth(
    req: reqwest::RequestBuilder,
    cfg: &WebDavConfig,
) -> reqwest::RequestBuilder {
    let user = cfg.username.trim();
    if user.is_empty() {
        req
    } else {
        req.basic_auth(user, Some(cfg.password.as_str()))
    }
}

async fn ensure_remote_folders(
    client: &reqwest::Client,
    cfg: &WebDavConfig,
    folder_urls: &[String],
) -> LukitResult<()> {
    let mkcol = Method::from_bytes(b"MKCOL")
        .map_err(|e| LukitError::SyncError(format!("构造 MKCOL 方法失败: {e}")))?;

    for dir_url in folder_urls {
        let req = apply_basic_auth(client.request(mkcol.clone(), dir_url), cfg);
        let resp = req.send().await?;
        let code = resp.status().as_u16();
        // 201 Created / 200 / 204 / 405 Method Not Allowed（目录已存在）均视为正常
        if !(resp.status().is_success() || code == 405 || code == 301 || code == 302) {
            return Err(LukitError::SyncError(format!(
                "创建云端同步目录失败 (HTTP {code}): {dir_url}"
            )));
        }
    }
    Ok(())
}

fn build_http_client() -> LukitResult<reqwest::Client> {
    static SHARED_SYNC_CLIENT: std::sync::OnceLock<reqwest::Client> = std::sync::OnceLock::new();
    if let Some(client) = SHARED_SYNC_CLIENT.get() {
        return Ok(client.clone());
    }
    let built = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .pool_idle_timeout(Duration::from_secs(90))
        .user_agent("Lukit-WebDAV-Sync/0.1")
        .build()
        .map_err(LukitError::Network)?;
    Ok(SHARED_SYNC_CLIENT.get_or_init(|| built).clone())
}

/// 测试 WebDAV 连接与鉴权是否可用
pub async fn test_webdav_connection(cfg: &WebDavConfig) -> LukitResult<String> {
    let base = cfg.url.trim();
    if !(base.starts_with("https://") || base.starts_with("http://")) {
        return Err(LukitError::SyncError(
            "请先填写有效的 WebDAV 服务器地址（http:// 或 https://）".to_string(),
        ));
    }
    let client = build_http_client()?;
    let propfind = Method::from_bytes(b"PROPFIND")
        .map_err(|e| LukitError::SyncError(format!("构造 PROPFIND 方法失败: {e}")))?;

    let req = apply_basic_auth(client.request(propfind, base).header("Depth", "0"), cfg);

    let resp = req.send().await?;
    let status = resp.status();
    if status.is_success() || status.as_u16() == 207 {
        return Ok(format!("连接成功 (HTTP {})", status.as_u16()));
    }
    if status.as_u16() == 401 || status.as_u16() == 403 {
        return Err(LukitError::SyncError(format!(
            "认证失败 (HTTP {})，请检查用户名或应用专用密码",
            status.as_u16()
        )));
    }
    Err(LukitError::SyncError(format!(
        "WebDAV 服务器返回异常状态码: HTTP {}",
        status.as_u16()
    )))
}

fn extract_etag(headers: &reqwest::header::HeaderMap) -> Option<String> {
    headers
        .get(reqwest::header::ETAG)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

async fn send_put_request(
    client: &reqwest::Client,
    cfg: &WebDavConfig,
    remote_url: &str,
    body: Vec<u8>,
) -> LukitResult<reqwest::Response> {
    let req = apply_basic_auth(
        client
            .put(remote_url)
            .header("Content-Type", "application/json; charset=utf-8")
            .body(body),
        cfg,
    );
    Ok(req.send().await?)
}

async fn put_bundle_with_mkcol(
    client: &reqwest::Client,
    cfg: &WebDavConfig,
    folder_urls: &[String],
    remote_url: &str,
    bundle: &SyncBundle,
) -> LukitResult<(usize, Option<String>)> {
    let body = serde_json::to_vec(bundle)?;
    let total_bytes = body.len();

    let mut resp = send_put_request(client, cfg, remote_url, body.clone()).await?;
    let code = resp.status().as_u16();
    if code == 404 || code == 409 {
        ensure_remote_folders(client, cfg, folder_urls).await?;
        resp = send_put_request(client, cfg, remote_url, body).await?;
    }

    let status = resp.status();
    if !status.is_success() {
        return Err(LukitError::SyncError(format!(
            "上传同步失败 (HTTP {})，请确认目录存在且具有写入权限",
            status.as_u16()
        )));
    }
    let etag = extract_etag(resp.headers()).or_else(|| cfg.last_sync_etag.clone());
    Ok((total_bytes, etag))
}

/// 智能双向同步：对比本地与云端配置，执行字段级三方合并、自动补装缺失插件，并在有变更时推送到云端
pub async fn smart_sync_bundle(
    paths: &LukitPaths,
    current_cfg: &LukitConfig,
) -> LukitResult<(LukitConfig, SyncReport)> {
    let (folder_urls, remote_url) = resolve_remote_urls(
        &current_cfg.webdav.url,
        &current_cfg.webdav.sync_folder,
        &current_cfg.webdav.remote_path,
    )?;
    let max_bytes = max_plugin_sync_bytes(current_cfg);
    let synced_at = now_unix_secs();

    let local_bundle = build_local_bundle(paths, current_cfg, synced_at)?;
    let local_hash = compute_bundle_content_hash(&local_bundle)?;
    let client = build_http_client()?;

    let mut get_req = apply_basic_auth(client.get(&remote_url), &current_cfg.webdav);
    if let Some(etag) = current_cfg.webdav.last_sync_etag.as_deref() {
        get_req = get_req.header(reqwest::header::IF_NONE_MATCH, etag);
    }

    let resp = get_req.send().await?;
    let status = resp.status();
    let code = status.as_u16();

    // 情况 1：云端未变（304 Not Modified）
    if code == 304 {
        let (auto_installed, still_missing) =
            auto_install_missing_plugins(paths, &local_bundle.enabled_plugins).await;
        let local_changed = current_cfg.webdav.last_sync_hash.as_deref() != Some(local_hash.as_str());

        if !local_changed {
            if !paths.sync_base_path().exists() {
                save_sync_base(paths, &local_bundle);
            }
            let mut next_cfg = current_cfg.clone();
            next_cfg.webdav.last_sync_at = Some(synced_at);
            next_cfg.webdav.last_sync_hash = Some(local_hash.clone());
            save_config(paths, &next_cfg)?;

            return Ok((
                next_cfg,
                SyncReport {
                    synced_at,
                    plugin_count: local_bundle.plugin_sync_data.len(),
                    total_bytes: 0,
                    remote_url,
                    skipped: auto_installed.is_empty(),
                    local_updated: false,
                    remote_pushed: false,
                    merged_fields: 0,
                    content_hash: local_hash,
                    etag: current_cfg.webdav.last_sync_etag.clone(),
                    auto_installed_plugins: auto_installed,
                    missing_plugins: still_missing,
                },
            ));
        }

        // 云端未变但本地有改动 -> 直接推送本地
        let mut push_bundle = local_bundle;
        push_bundle.updated_at = synced_at;
        let (total_bytes, new_etag) =
            put_bundle_with_mkcol(&client, &current_cfg.webdav, &folder_urls, &remote_url, &push_bundle)
                .await?;
        save_sync_base(paths, &push_bundle);

        let mut next_cfg = current_cfg.clone();
        next_cfg.webdav.last_sync_at = Some(synced_at);
        next_cfg.webdav.last_sync_hash = Some(local_hash.clone());
        if new_etag.is_some() {
            next_cfg.webdav.last_sync_etag = new_etag.clone();
        }
        save_config(paths, &next_cfg)?;

        return Ok((
            next_cfg,
            SyncReport {
                synced_at,
                plugin_count: push_bundle.plugin_sync_data.len(),
                total_bytes,
                remote_url,
                skipped: false,
                local_updated: false,
                remote_pushed: true,
                merged_fields: 0,
                content_hash: local_hash,
                etag: new_etag,
                auto_installed_plugins: auto_installed,
                missing_plugins: still_missing,
            },
        ));
    }

    // 情况 2：云端尚无同步文件（404）-> 首次推送本地配置
    if code == 404 {
        let mut push_bundle = local_bundle;
        push_bundle.updated_at = synced_at;
        let (total_bytes, new_etag) =
            put_bundle_with_mkcol(&client, &current_cfg.webdav, &folder_urls, &remote_url, &push_bundle)
                .await?;
        save_sync_base(paths, &push_bundle);

        let (auto_installed, still_missing) =
            auto_install_missing_plugins(paths, &push_bundle.enabled_plugins).await;

        let mut next_cfg = current_cfg.clone();
        next_cfg.webdav.last_sync_at = Some(synced_at);
        next_cfg.webdav.last_sync_hash = Some(local_hash.clone());
        if new_etag.is_some() {
            next_cfg.webdav.last_sync_etag = new_etag.clone();
        }
        save_config(paths, &next_cfg)?;

        return Ok((
            next_cfg,
            SyncReport {
                synced_at,
                plugin_count: push_bundle.plugin_sync_data.len(),
                total_bytes,
                remote_url,
                skipped: false,
                local_updated: false,
                remote_pushed: true,
                merged_fields: 0,
                content_hash: local_hash,
                etag: new_etag,
                auto_installed_plugins: auto_installed,
                missing_plugins: still_missing,
            },
        ));
    }

    if !status.is_success() {
        return Err(LukitError::SyncError(format!(
            "检查云端同步配置失败 (HTTP {})",
            code
        )));
    }

    // 情况 3：成功拉取云端同步包 -> 对比哈希并在有差异时执行字段级三方合并
    let remote_etag = extract_etag(resp.headers());
    let raw_bytes = resp.bytes().await?;
    let remote_bundle: SyncBundle = serde_json::from_slice(&raw_bytes)
        .map_err(|e| LukitError::SyncError(format!("解析云端同步包失败: {e}")))?;
    let remote_hash = compute_bundle_content_hash(&remote_bundle)?;

    if remote_hash == local_hash {
        save_sync_base(paths, &local_bundle);
        let (auto_installed, still_missing) =
            auto_install_missing_plugins(paths, &local_bundle.enabled_plugins).await;

        let mut next_cfg = current_cfg.clone();
        next_cfg.webdav.last_sync_at = Some(synced_at);
        next_cfg.webdav.last_sync_hash = Some(local_hash.clone());
        if remote_etag.is_some() {
            next_cfg.webdav.last_sync_etag = remote_etag.clone();
        }
        save_config(paths, &next_cfg)?;

        return Ok((
            next_cfg,
            SyncReport {
                synced_at,
                plugin_count: local_bundle.plugin_sync_data.len(),
                total_bytes: raw_bytes.len(),
                remote_url,
                skipped: auto_installed.is_empty(),
                local_updated: false,
                remote_pushed: false,
                merged_fields: 0,
                content_hash: local_hash,
                etag: remote_etag,
                auto_installed_plugins: auto_installed,
                missing_plugins: still_missing,
            },
        ));
    }

    let base_bundle = load_sync_base(paths);
    let (merged_bundle, merged_fields) =
        merge_sync_bundles(base_bundle.as_ref(), &local_bundle, &remote_bundle, synced_at);
    let merged_hash = compute_bundle_content_hash(&merged_bundle)?;

    let local_updated = merged_hash != local_hash;
    let remote_pushed = merged_hash != remote_hash;

    let mut next_cfg = if local_updated {
        save_pre_pull_backup(paths, current_cfg, synced_at);
        let applied = apply_syncable_config(current_cfg, &merged_bundle.config);
        save_enabled_plugins(paths, &merged_bundle.enabled_plugins)?;
        restore_all_plugin_sync_data(paths, &merged_bundle.plugin_sync_data, max_bytes)?;
        // 清理合并结果中已移除的插件同步数据
        for old_pid in local_bundle.plugin_sync_data.keys() {
            if !merged_bundle.plugin_sync_data.contains_key(old_pid) {
                let _ = delete_plugin_sync_data(paths, old_pid);
            }
        }
        applied
    } else {
        current_cfg.clone()
    };

    let (auto_installed, still_missing) =
        auto_install_missing_plugins(paths, &merged_bundle.enabled_plugins).await;

    let (total_bytes, final_etag) = if remote_pushed {
        put_bundle_with_mkcol(
            &client,
            &current_cfg.webdav,
            &folder_urls,
            &remote_url,
            &merged_bundle,
        )
        .await?
    } else {
        (raw_bytes.len(), remote_etag)
    };

    save_sync_base(paths, &merged_bundle);

    next_cfg.webdav.last_sync_at = Some(synced_at);
    next_cfg.webdav.last_sync_hash = Some(merged_hash.clone());
    if final_etag.is_some() {
        next_cfg.webdav.last_sync_etag = final_etag.clone();
    }
    save_config(paths, &next_cfg)?;

    Ok((
        next_cfg,
        SyncReport {
            synced_at,
            plugin_count: merged_bundle.plugin_sync_data.len(),
            total_bytes,
            remote_url,
            skipped: false,
            local_updated,
            remote_pushed,
            merged_fields,
            content_hash: merged_hash,
            etag: final_etag,
            auto_installed_plugins: auto_installed,
            missing_plugins: still_missing,
        },
    ))
}

/// 强制将本地软件配置、启用插件及插件可同步配置上传覆盖至 WebDAV
pub async fn push_sync_bundle(
    paths: &LukitPaths,
    cfg: &LukitConfig,
    force: bool,
) -> LukitResult<SyncReport> {
    let (folder_urls, remote_url) = resolve_remote_urls(
        &cfg.webdav.url,
        &cfg.webdav.sync_folder,
        &cfg.webdav.remote_path,
    )?;
    let synced_at = now_unix_secs();
    let mut bundle = build_local_bundle(paths, cfg, synced_at)?;
    bundle.updated_at = synced_at;
    let plugin_count = bundle.plugin_sync_data.len();

    let content_hash = compute_bundle_content_hash(&bundle)?;
    if !force && cfg.webdav.last_sync_hash.as_deref() == Some(content_hash.as_str()) {
        return Ok(SyncReport {
            synced_at,
            plugin_count,
            total_bytes: 0,
            remote_url,
            skipped: true,
            local_updated: false,
            remote_pushed: false,
            merged_fields: 0,
            content_hash,
            etag: cfg.webdav.last_sync_etag.clone(),
            auto_installed_plugins: Vec::new(),
            missing_plugins: Vec::new(),
        });
    }

    let client = build_http_client()?;
    let (total_bytes, etag) =
        put_bundle_with_mkcol(&client, &cfg.webdav, &folder_urls, &remote_url, &bundle).await?;
    save_sync_base(paths, &bundle);

    Ok(SyncReport {
        synced_at,
        plugin_count,
        total_bytes,
        remote_url,
        skipped: false,
        local_updated: false,
        remote_pushed: true,
        merged_fields: 0,
        content_hash,
        etag,
        auto_installed_plugins: Vec::new(),
        missing_plugins: Vec::new(),
    })
}

/// 强制从 WebDAV 拉取同步包并覆盖本地配置与插件可同步数据（保留本地 WebDAV 凭据、自动快照、自动补装缺失插件）
pub async fn pull_sync_bundle(
    paths: &LukitPaths,
    current_cfg: &LukitConfig,
) -> LukitResult<(LukitConfig, SyncReport)> {
    let (_, remote_url) = resolve_remote_urls(
        &current_cfg.webdav.url,
        &current_cfg.webdav.sync_folder,
        &current_cfg.webdav.remote_path,
    )?;
    let max_bytes = max_plugin_sync_bytes(current_cfg);

    let client = build_http_client()?;
    let req = apply_basic_auth(client.get(&remote_url), &current_cfg.webdav);

    let resp = req.send().await?;
    let status = resp.status();
    if status.as_u16() == 404 {
        return Err(LukitError::SyncError(
            "云端尚未找到同步文件，请先在一台设备上点击「立即同步」或「强制推送」".to_string(),
        ));
    }
    if !status.is_success() {
        return Err(LukitError::SyncError(format!(
            "拉取同步失败 (HTTP {})",
            status.as_u16()
        )));
    }

    let etag = extract_etag(resp.headers());
    let raw_bytes = resp.bytes().await?;
    let total_bytes = raw_bytes.len();
    let bundle: SyncBundle = serde_json::from_slice(&raw_bytes)
        .map_err(|e| LukitError::SyncError(format!("解析云端同步包失败: {e}")))?;

    let content_hash = compute_bundle_content_hash(&bundle)?;
    let synced_at = now_unix_secs();

    // 覆盖本地配置前自动保留最近 3 份快照
    save_pre_pull_backup(paths, current_cfg, synced_at);

    let mut merged = apply_syncable_config(current_cfg, &bundle.config);
    merged.webdav.last_sync_at = Some(synced_at);
    merged.webdav.last_sync_hash = Some(content_hash.clone());
    merged.webdav.last_sync_etag = etag.clone();

    save_config(paths, &merged)?;
    save_enabled_plugins(paths, &bundle.enabled_plugins)?;
    let plugin_count = restore_all_plugin_sync_data(paths, &bundle.plugin_sync_data, max_bytes)?;
    save_sync_base(paths, &bundle);

    let (auto_installed, still_missing) =
        auto_install_missing_plugins(paths, &bundle.enabled_plugins).await;

    Ok((
        merged,
        SyncReport {
            synced_at,
            plugin_count,
            total_bytes,
            remote_url,
            skipped: false,
            local_updated: true,
            remote_pushed: false,
            merged_fields: 0,
            content_hash,
            etag,
            auto_installed_plugins: auto_installed,
            missing_plugins: still_missing,
        },
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn sample_bundle(updated_at: u64) -> SyncBundle {
        let mut plugin_shortcuts = BTreeMap::new();
        plugin_shortcuts.insert("p-base".to_string(), "Alt+1".to_string());

        let mut plugin_sync_data = BTreeMap::new();
        plugin_sync_data.insert(
            "p-base".to_string(),
            json!({ "host": "https://a.example", "mode": "fast", "keep": true }),
        );

        SyncBundle {
            version: 2,
            updated_at,
            config: SyncableAppConfig {
                shortcut: "Alt+Space".to_string(),
                theme: "dark".to_string(),
                material: "mica".to_string(),
                max_recent_items: 5,
                recent_ids: vec!["app:a".to_string()],
                search: SearchConfig::default(),
                color_scheme: "fluent".to_string(),
                window: WindowConfig::default(),
                plugin_shortcuts,
                custom_regex_rules: Vec::new(),
                ocr: OcrConfig::default(),
                auto_install_plugin_runtimes: true,
            },
            enabled_plugins: vec!["p-base".to_string(), "p-old".to_string()],
            plugin_sync_data,
        }
    }

    #[test]
    fn test_plugin_sync_quota_enforcement() {
        let tmp = std::env::temp_dir().join(format!("lukit_sync_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        let paths = LukitPaths::from_root(tmp.clone());
        paths.ensure_dirs().unwrap();

        let small = json!({ "endpoint": "https://api.example.com", "token": "lukit:enc:v1:abc" });
        let written = write_plugin_sync_data(&paths, "demo-plugin", &small, 1024).unwrap();
        assert!(written > 0 && written <= 1024);

        let loaded = read_plugin_sync_data(&paths, "demo-plugin").unwrap();
        assert_eq!(loaded, small);

        // 超出上限必须被拒绝
        let huge = json!({ "blob": "x".repeat(2048) });
        let err = write_plugin_sync_data(&paths, "demo-plugin", &huge, 1024);
        assert!(matches!(err, Err(LukitError::SyncQuotaExceeded { .. })));

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn test_resolve_remote_url() {
        let (dirs1, file1) =
            resolve_remote_urls("https://dav.jianguoyun.com/dav/", "lukit", "lukit-sync.json")
                .unwrap();
        assert_eq!(dirs1, vec!["https://dav.jianguoyun.com/dav/lukit/"]);
        assert_eq!(file1, "https://dav.jianguoyun.com/dav/lukit/lukit-sync.json");

        // 已以 /lukit 结尾时不重复拼接
        let (dirs2, file2) =
            resolve_remote_urls("https://dav.jianguoyun.com/dav/lukit/", "lukit", "lukit-sync.json")
                .unwrap();
        assert_eq!(dirs2, vec!["https://dav.jianguoyun.com/dav/lukit/"]);
        assert_eq!(file2, "https://dav.jianguoyun.com/dav/lukit/lukit-sync.json");

        assert!(resolve_remote_urls("ftp://bad.host", "lukit", "a.json").is_err());
    }

    #[test]
    fn test_field_level_three_way_merge() {
        let base = sample_bundle(100);

        // 设备 A（本地）：改了 shortcut、新增插件 p-local、改了 p-base.host、禁用了 p-old
        let mut local = base.clone();
        local.updated_at = 200;
        local.config.shortcut = "Ctrl+Space".to_string();
        local.config.ocr.model_id = "pp-ocrv6-tiny".to_string();
        local
            .config
            .plugin_shortcuts
            .insert("p-local".to_string(), "Alt+2".to_string());
        local.enabled_plugins = vec!["p-base".to_string(), "p-local".to_string()];
        local.plugin_sync_data.insert(
            "p-base".to_string(),
            json!({ "host": "https://local.example", "mode": "fast", "keep": true }),
        );

        // 设备 B（云端）：改了 theme、新增插件 p-remote、改了 p-base.mode、保留了 p-old
        let mut remote = base.clone();
        remote.updated_at = 250;
        remote.config.theme = "light".to_string();
        remote.config.ocr.idle_timeout_seconds = 300;
        remote.config.auto_install_plugin_runtimes = false;
        remote
            .config
            .plugin_shortcuts
            .insert("p-remote".to_string(), "Alt+3".to_string());
        remote.enabled_plugins = vec![
            "p-base".to_string(),
            "p-old".to_string(),
            "p-remote".to_string(),
        ];
        remote.plugin_sync_data.insert(
            "p-base".to_string(),
            json!({ "host": "https://a.example", "mode": "accurate", "keep": true }),
        );

        let (merged, fields) = merge_sync_bundles(Some(&base), &local, &remote, 300);
        assert!(fields > 0);
        // 两边分别修改的不同字段全部保留
        assert_eq!(merged.config.shortcut, "Ctrl+Space");
        assert_eq!(merged.config.theme, "light");
        assert_eq!(merged.config.ocr.model_id, "pp-ocrv6-tiny");
        assert_eq!(merged.config.ocr.idle_timeout_seconds, 300);
        assert!(!merged.config.auto_install_plugin_runtimes);
        assert_eq!(
            merged.config.plugin_shortcuts.get("p-local").map(String::as_str),
            Some("Alt+2")
        );
        assert_eq!(
            merged.config.plugin_shortcuts.get("p-remote").map(String::as_str),
            Some("Alt+3")
        );
        // p-old 被本地删除、云端未改动 -> 传播删除；两边新增插件均保留
        assert!(merged.enabled_plugins.contains(&"p-base".to_string()));
        assert!(merged.enabled_plugins.contains(&"p-local".to_string()));
        assert!(merged.enabled_plugins.contains(&"p-remote".to_string()));
        assert!(!merged.enabled_plugins.contains(&"p-old".to_string()));
        // 插件同步 JSON 对象按子字段递归合并
        assert_eq!(
            merged.plugin_sync_data.get("p-base"),
            Some(&json!({ "host": "https://local.example", "mode": "accurate", "keep": true }))
        );
    }

    #[test]
    fn test_three_way_merge_without_base_initial_join() {
        let mut local = sample_bundle(500);
        local.config.theme = "dark".to_string();
        local.enabled_plugins = vec!["p-local".to_string()];

        let mut remote = sample_bundle(200);
        remote.config.theme = "light".to_string();
        remote.enabled_plugins = vec!["p-remote".to_string()];

        let (merged, _) = merge_sync_bundles(None, &local, &remote, 600);
        // 首次接入无基准时，标量配置以云端为准，启用插件做并集
        assert_eq!(merged.config.theme, "light");
        assert!(merged.enabled_plugins.contains(&"p-remote".to_string()));
        assert!(merged.enabled_plugins.contains(&"p-local".to_string()));
    }
}
