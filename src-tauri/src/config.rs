use std::collections::HashMap;
use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::error::{LukitError, LukitResult};
use crate::paths::LukitPaths;
use crate::sync::DEFAULT_MAX_PLUGIN_SYNC_KB;

fn default_color_scheme() -> String {
    "fluent".to_string()
}

fn default_theme() -> String {
    "dark".to_string()
}

fn default_material() -> String {
    "mica".to_string()
}

fn default_shortcut() -> String {
    "Alt+Space".to_string()
}

fn default_max_recent_items() -> usize {
    5
}

fn default_true() -> bool {
    true
}

fn default_view_retention_seconds() -> u64 {
    180
}

fn default_sync_protocol() -> String {
    "webdav".to_string()
}

fn default_git_branch() -> String {
    "main".to_string()
}

fn default_s3_region() -> String {
    "auto".to_string()
}

fn default_auto_sync_interval_minutes() -> u64 {
    30
}

fn default_webdav_sync_folder() -> String {
    "lukit".to_string()
}

fn default_webdav_remote_path() -> String {
    "lukit-sync.json".to_string()
}

fn default_max_plugin_sync_kb() -> usize {
    DEFAULT_MAX_PLUGIN_SYNC_KB
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WindowConfig {
    pub width: u32,
    pub height: u32,
    pub hide_on_blur: bool,
    /// 打开插件或设置后隐藏窗口，在此秒数内重新唤起仍保持原页面（默认 180 秒 = 3 分钟）
    #[serde(default = "default_view_retention_seconds")]
    pub view_retention_seconds: u64,
}

impl Default for WindowConfig {
    fn default() -> Self {
        Self {
            width: 760,
            height: 480,
            hide_on_blur: true,
            view_retention_seconds: default_view_retention_seconds(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchConfig {
    #[serde(default = "default_true")]
    pub pinyin: bool,
    #[serde(default = "default_true")]
    pub frecency: bool,
    #[serde(default = "default_true")]
    pub apps_first: bool,
    #[serde(default = "default_true")]
    pub regex_match: bool,
}

impl Default for SearchConfig {
    fn default() -> Self {
        Self {
            pinyin: true,
            frecency: true,
            apps_first: true,
            regex_match: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WebDavConfig {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default = "default_sync_protocol")]
    pub protocol: String,
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub username: String,
    #[serde(default)]
    pub password: String,
    /// 云端专用同步子目录（默认 "lukit"，自动通过 MKCOL 创建）
    #[serde(default = "default_webdav_sync_folder")]
    pub sync_folder: String,
    #[serde(default = "default_webdav_remote_path")]
    pub remote_path: String,
    /// 是否启用同步隐私字段自动加解密（主密钥仅存本机，永不上传）
    #[serde(default)]
    pub encrypt_enabled: bool,
    #[serde(default = "default_max_plugin_sync_kb")]
    pub max_plugin_sync_kb: usize,
    #[serde(default)]
    pub last_sync_at: Option<u64>,
    #[serde(default)]
    pub last_sync_hash: Option<String>,
    #[serde(default)]
    pub last_sync_etag: Option<String>,
    #[serde(default)]
    pub auto_sync_enabled: bool,
    #[serde(default = "default_auto_sync_interval_minutes")]
    pub auto_sync_interval_minutes: u64,
    #[serde(default)]
    pub git_repo_url: String,
    #[serde(default = "default_git_branch")]
    pub git_branch: String,
    #[serde(default)]
    pub git_token: String,
    #[serde(default)]
    pub s3_endpoint: String,
    #[serde(default)]
    pub s3_bucket: String,
    #[serde(default = "default_s3_region")]
    pub s3_region: String,
    #[serde(default)]
    pub s3_access_key: String,
    #[serde(default)]
    pub s3_secret_key: String,
}

impl Default for WebDavConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            protocol: default_sync_protocol(),
            url: String::new(),
            username: String::new(),
            password: String::new(),
            sync_folder: default_webdav_sync_folder(),
            remote_path: default_webdav_remote_path(),
            encrypt_enabled: false,
            max_plugin_sync_kb: default_max_plugin_sync_kb(),
            last_sync_at: None,
            last_sync_hash: None,
            last_sync_etag: None,
            auto_sync_enabled: false,
            auto_sync_interval_minutes: default_auto_sync_interval_minutes(),
            git_repo_url: String::new(),
            git_branch: default_git_branch(),
            git_token: String::new(),
            s3_endpoint: String::new(),
            s3_bucket: String::new(),
            s3_region: default_s3_region(),
            s3_access_key: String::new(),
            s3_secret_key: String::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LukitConfig {
    #[serde(default = "default_shortcut")]
    pub shortcut: String,
    #[serde(default = "default_theme")]
    pub theme: String,
    #[serde(default = "default_material")]
    pub material: String,
    #[serde(default = "default_max_recent_items")]
    pub max_recent_items: usize,
    #[serde(default)]
    pub recent_ids: Vec<String>,
    #[serde(default)]
    pub search: SearchConfig,
    #[serde(default = "default_color_scheme")]
    pub color_scheme: String,
    #[serde(default)]
    pub window: WindowConfig,
    #[serde(default)]
    pub webdav: WebDavConfig,
    /// 是否开启系统登录时自动静默启动（默认开启，用户可在设置中自由开关）
    #[serde(default = "default_true")]
    pub launch_at_login: bool,
    /// 插件专属全局快捷键映射：plugin_id -> 规范化快捷键（如 "Ctrl+Shift+V"）
    #[serde(default)]
    pub plugin_shortcuts: HashMap<String, String>,
}

impl Default for LukitConfig {
    fn default() -> Self {
        Self {
            shortcut: default_shortcut(),
            theme: default_theme(),
            material: default_material(),
            max_recent_items: default_max_recent_items(),
            recent_ids: Vec::new(),
            search: SearchConfig::default(),
            color_scheme: default_color_scheme(),
            window: WindowConfig::default(),
            webdav: WebDavConfig::default(),
            launch_at_login: true,
            plugin_shortcuts: HashMap::new(),
        }
    }
}

/// 将最近打开的条目 ID 记录到 recent_ids 队首（去重并限制最大缓存数）
pub fn record_recent_id(cfg: &mut LukitConfig, id: &str) {
    cfg.recent_ids.retain(|existing| existing != id);
    cfg.recent_ids.insert(0, id.to_string());
    if cfg.recent_ids.len() > 24 {
        cfg.recent_ids.truncate(24);
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct StoreSource {
    pub id: String,
    pub name: String,
    pub url: String,
    pub enabled: bool,
}

pub fn default_stores() -> Vec<StoreSource> {
    vec![StoreSource {
        id: "lukit-official".to_string(),
        name: "Lukit 官方社区源".to_string(),
        url: "https://raw.githubusercontent.com/taolito/lukit-store/main/store.json".to_string(),
        enabled: true,
    }]
}

/// 初始化 ~/.lukit/ 默认配置文件（不覆盖用户已有配置）
pub fn ensure_default_files(paths: &LukitPaths) -> LukitResult<()> {
    paths.ensure_dirs()?;

    if !paths.config_path().exists() {
        write_json_atomic(&paths.config_path(), &LukitConfig::default())?;
    }
    if !paths.stores_path().exists() {
        write_json_atomic(&paths.stores_path(), &default_stores())?;
    }
    if !paths.community_plugins_path().exists() {
        let empty: Vec<String> = Vec::new();
        write_json_atomic(&paths.community_plugins_path(), &empty)?;
    }

    Ok(())
}

pub fn load_config(paths: &LukitPaths) -> LukitConfig {
    let path = paths.config_path();
    let mut cfg = fs::read_to_string(&path)
        .ok()
        .and_then(|s| serde_json::from_str::<LukitConfig>(&s).ok())
        .unwrap_or_default();
    cfg.webdav.password = crate::crypto::open_local_secret(paths, &cfg.webdav.password);
    cfg.webdav.git_token = crate::crypto::open_local_secret(paths, &cfg.webdav.git_token);
    cfg.webdav.s3_secret_key = crate::crypto::open_local_secret(paths, &cfg.webdav.s3_secret_key);
    cfg
}

pub fn save_config(paths: &LukitPaths, cfg: &LukitConfig) -> LukitResult<()> {
    let mut sealed = cfg.clone();
    if let Ok(enc) = crate::crypto::seal_local_secret(paths, &sealed.webdav.password) {
        sealed.webdav.password = enc;
    }
    if let Ok(enc) = crate::crypto::seal_local_secret(paths, &sealed.webdav.git_token) {
        sealed.webdav.git_token = enc;
    }
    if let Ok(enc) = crate::crypto::seal_local_secret(paths, &sealed.webdav.s3_secret_key) {
        sealed.webdav.s3_secret_key = enc;
    }
    write_json_atomic(&paths.config_path(), &sealed)
}

pub fn load_stores(paths: &LukitPaths) -> LukitResult<Vec<StoreSource>> {
    let path = paths.stores_path();
    if !path.exists() {
        let defaults = default_stores();
        write_json_atomic(&path, &defaults)?;
        return Ok(defaults);
    }
    let content = fs::read_to_string(&path)?;
    let stores: Vec<StoreSource> = serde_json::from_str(&content)?;
    Ok(stores)
}

pub fn save_stores(paths: &LukitPaths, stores: &[StoreSource]) -> LukitResult<()> {
    write_json_atomic(&paths.stores_path(), stores)
}

pub fn load_enabled_plugins(paths: &LukitPaths) -> LukitResult<Vec<String>> {
    let path = paths.community_plugins_path();
    if !path.exists() {
        return Ok(Vec::new());
    }
    let content = fs::read_to_string(&path)?;
    let list: Vec<String> = serde_json::from_str(&content)?;
    Ok(list)
}

pub fn save_enabled_plugins(paths: &LukitPaths, enabled: &[String]) -> LukitResult<()> {
    let res = write_json_atomic(&paths.community_plugins_path(), enabled);
    crate::plugin::cache::invalidate_plugin_cache(paths);
    res
}

pub fn validate_store_url(raw: &str) -> LukitResult<String> {
    let trimmed = raw.trim();
    if !(trimmed.starts_with("https://") || trimmed.starts_with("http://")) {
        return Err(LukitError::InvalidStoreUrl(
            "商店地址必须以 http:// 或 https:// 开头".to_string(),
        ));
    }
    Ok(trimmed.to_string())
}

pub fn write_json_atomic<T: Serialize + ?Sized>(path: &Path, value: &T) -> LukitResult<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let content = serde_json::to_string_pretty(value)?;
    let tmp_path = path.with_extension("json.tmp");
    fs::write(&tmp_path, content)?;
    fs::rename(&tmp_path, path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_default_config_and_stores_init() {
        let tmp = std::env::temp_dir().join(format!("lukit_cfg_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        let paths = LukitPaths::from_root(tmp.clone());

        ensure_default_files(&paths).expect("ensure defaults");
        assert!(paths.config_path().exists());
        assert!(paths.stores_path().exists());
        assert!(paths.community_plugins_path().exists());
        assert!(paths.plugins_dir.exists());

        let cfg = load_config(&paths);
        assert_eq!(cfg.theme, "dark");
        assert_eq!(cfg.material, "mica");
        assert_eq!(cfg.max_recent_items, 5);
        assert_eq!(cfg.window.view_retention_seconds, 180);
        assert_eq!(cfg.webdav.max_plugin_sync_kb, 64);
        assert!(cfg.search.apps_first);

        let stores = load_stores(&paths).expect("load stores");
        assert_eq!(stores.len(), 1);
        assert_eq!(stores[0].id, "lukit-official");

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn test_local_webdav_password_encrypted_on_disk() {
        let tmp = std::env::temp_dir().join(format!("lukit_cfg_enc_{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        let paths = LukitPaths::from_root(tmp.clone());
        paths.ensure_dirs().unwrap();

        let mut c = LukitConfig::default();
        c.webdav.password = "super-secret-dav-pass".to_string();
        save_config(&paths, &c).unwrap();

        let raw = fs::read_to_string(paths.config_path()).unwrap();
        assert!(!raw.contains("super-secret-dav-pass"));
        assert!(raw.contains(crate::crypto::LOCAL_ENC_PREFIX));

        let loaded = load_config(&paths);
        assert_eq!(loaded.webdav.password, "super-secret-dav-pass");
        let _ = fs::remove_dir_all(&tmp);
    }
}