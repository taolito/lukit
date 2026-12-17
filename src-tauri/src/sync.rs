use std::collections::BTreeMap;
use std::fs;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use reqwest::Method;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::config::{
    load_enabled_plugins, load_stores, save_config, save_enabled_plugins, save_stores,
    write_json_atomic, LukitConfig, SearchConfig, StoreSource, WebDavConfig, WindowConfig,
};
use crate::error::{LukitError, LukitResult};
use crate::paths::LukitPaths;
use crate::plugin::manifest::validate_plugin_id;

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

/// 仅包含可安全跨设备同步的软件配置（不包含本地 WebDAV 凭据）
#[derive(Debug, Clone, Serialize, Deserialize)]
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
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncBundle {
    pub version: u32,
    pub updated_at: u64,
    pub config: SyncableAppConfig,
    pub stores: Vec<StoreSource>,
    pub enabled_plugins: Vec<String>,
    /// 插件通过 sync.write API 显式写入的可同步配置（每插件受大小上限约束）
    #[serde(default)]
    pub plugin_sync_data: BTreeMap<String, Value>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncReport {
    pub synced_at: u64,
    pub plugin_count: usize,
    pub total_bytes: usize,
    pub remote_url: String,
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
    let (folder_urls, folder_root) = if base.to_ascii_lowercase().ends_with(&suffix.to_ascii_lowercase()) {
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

async fn ensure_remote_folders(
    client: &reqwest::Client,
    cfg: &WebDavConfig,
    folder_urls: &[String],
) -> LukitResult<()> {
    let mkcol = Method::from_bytes(b"MKCOL")
        .map_err(|e| LukitError::SyncError(format!("构造 MKCOL 方法失败: {e}")))?;

    for dir_url in folder_urls {
        let mut req = client.request(mkcol.clone(), dir_url);
        if !cfg.username.trim().is_empty() {
            req = req.basic_auth(cfg.username.trim(), Some(cfg.password.as_str()));
        }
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

    let mut req = client.request(propfind, base).header("Depth", "0");
    if !cfg.username.trim().is_empty() {
        req = req.basic_auth(cfg.username.trim(), Some(cfg.password.as_str()));
    }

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

/// 将软件配置、商店源、启用插件及所有插件的可同步配置上传至 WebDAV
pub async fn push_sync_bundle(paths: &LukitPaths, cfg: &LukitConfig) -> LukitResult<SyncReport> {
    let (folder_urls, remote_url) = resolve_remote_urls(
        &cfg.webdav.url,
        &cfg.webdav.sync_folder,
        &cfg.webdav.remote_path,
    )?;
    let max_bytes = max_plugin_sync_bytes(cfg);

    let stores = load_stores(paths)?;
    let enabled_plugins = load_enabled_plugins(paths)?;
    let plugin_sync_data = collect_all_plugin_sync_data(paths, max_bytes);
    let plugin_count = plugin_sync_data.len();
    let synced_at = now_unix_secs();

    let bundle = SyncBundle {
        version: 1,
        updated_at: synced_at,
        config: SyncableAppConfig::from(cfg),
        stores,
        enabled_plugins,
        plugin_sync_data,
    };

    let body = serde_json::to_vec_pretty(&bundle)?;
    let total_bytes = body.len();

    let client = build_http_client()?;
    ensure_remote_folders(&client, &cfg.webdav, &folder_urls).await?;
    let mut req = client
        .put(&remote_url)
        .header("Content-Type", "application/json; charset=utf-8")
        .body(body);
    if !cfg.webdav.username.trim().is_empty() {
        req = req.basic_auth(cfg.webdav.username.trim(), Some(cfg.webdav.password.as_str()));
    }

    let resp = req.send().await?;
    let status = resp.status();
    if !status.is_success() {
        return Err(LukitError::SyncError(format!(
            "上传同步失败 (HTTP {})，请确认目录存在且具有写入权限",
            status.as_u16()
        )));
    }

    Ok(SyncReport {
        synced_at,
        plugin_count,
        total_bytes,
        remote_url,
    })
}

/// 从 WebDAV 拉取同步包并恢复本地配置与插件可同步数据（保留本地 WebDAV 连接凭据）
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
    let mut req = client.get(&remote_url);
    if !current_cfg.webdav.username.trim().is_empty() {
        req = req.basic_auth(
            current_cfg.webdav.username.trim(),
            Some(current_cfg.webdav.password.as_str()),
        );
    }

    let resp = req.send().await?;
    let status = resp.status();
    if status.as_u16() == 404 {
        return Err(LukitError::SyncError(
            "云端尚未找到同步文件，请先在一台设备上点击「上传同步」".to_string(),
        ));
    }
    if !status.is_success() {
        return Err(LukitError::SyncError(format!(
            "拉取同步失败 (HTTP {})",
            status.as_u16()
        )));
    }

    let raw_bytes = resp.bytes().await?;
    let total_bytes = raw_bytes.len();
    let bundle: SyncBundle = serde_json::from_slice(&raw_bytes)
        .map_err(|e| LukitError::SyncError(format!("解析云端同步包失败: {e}")))?;

    let synced_at = now_unix_secs();
    let mut merged = current_cfg.clone();
    merged.shortcut = bundle.config.shortcut;
    merged.theme = bundle.config.theme;
    merged.material = bundle.config.material;
    merged.max_recent_items = bundle.config.max_recent_items;
    merged.recent_ids = bundle.config.recent_ids;
    merged.search = bundle.config.search;
    merged.color_scheme = bundle.config.color_scheme;
    merged.window = bundle.config.window;
    merged.webdav.last_sync_at = Some(synced_at);

    save_config(paths, &merged)?;
    save_stores(paths, &bundle.stores)?;
    save_enabled_plugins(paths, &bundle.enabled_plugins)?;
    let plugin_count = restore_all_plugin_sync_data(paths, &bundle.plugin_sync_data, max_bytes)?;

    Ok((
        merged,
        SyncReport {
            synced_at,
            plugin_count,
            total_bytes,
            remote_url,
        },
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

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
}
