use std::collections::BTreeMap;
use std::fs;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::config::{
    load_enabled_plugins, write_json_atomic, CustomRegexRule, LukitConfig, OcrConfig, SearchConfig,
    WindowConfig,
};
use crate::error::LukitResult;
use crate::paths::LukitPaths;

pub const DEFAULT_MAX_PLUGIN_SYNC_KB: usize = 64;
pub const MIN_PLUGIN_SYNC_KB: usize = 16;
pub const MAX_PLUGIN_SYNC_KB: usize = 512;

pub fn max_plugin_sync_bytes(cfg: &LukitConfig) -> usize {
    cfg.webdav
        .max_plugin_sync_kb
        .clamp(MIN_PLUGIN_SYNC_KB, MAX_PLUGIN_SYNC_KB)
        * 1024
}

pub(super) fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

pub(super) fn file_mtime_unix_secs(path: &std::path::Path) -> u64 {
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

pub(super) fn save_pre_pull_backup(paths: &LukitPaths, current_cfg: &LukitConfig, ts: u64) {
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

pub(super) fn apply_syncable_config(
    current_cfg: &LukitConfig,
    syncable: &SyncableAppConfig,
) -> LukitConfig {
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
