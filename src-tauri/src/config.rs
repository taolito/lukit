use std::collections::HashMap;
use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::error::LukitResult;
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
    30
}

fn default_clipboard_auto_fill_seconds() -> u64 {
    10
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

fn default_ocr_provider() -> String {
    "auto".to_string()
}

fn default_ocr_model_id() -> String {
    String::new()
}

fn default_ocr_idle_timeout_seconds() -> u64 {
    90
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OcrConfig {
    /// OCR 引擎策略："auto"（优先已安装的高精度 Sidecar，未安装时降级系统 WinRT）| "rapidocr" | "system"
    #[serde(default = "default_ocr_provider")]
    pub provider: String,
    /// 启用的本地 OCR 模型包 ID（留空时自动跟随运行时清单中 recommended: true 的推荐模型）
    #[serde(default = "default_ocr_model_id")]
    pub model_id: String,
    /// OCR Sidecar 空闲自动退出超时秒数（默认 90 秒；设为 0 表示每次识别后立即退出释放内存）
    #[serde(default = "default_ocr_idle_timeout_seconds")]
    pub idle_timeout_seconds: u64,
    /// 是否跳过方向分类模型（桌面屏幕截图几乎无 180° 倒置文本，默认跳过可省约 20~30% 耗时）
    #[serde(default = "default_true")]
    pub skip_cls: bool,
}

impl Default for OcrConfig {
    fn default() -> Self {
        Self {
            provider: default_ocr_provider(),
            model_id: default_ocr_model_id(),
            idle_timeout_seconds: default_ocr_idle_timeout_seconds(),
            skip_cls: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WindowConfig {
    pub width: u32,
    pub height: u32,
    pub hide_on_blur: bool,
    /// 打开插件或设置后隐藏窗口，在此秒数内重新唤起仍保持原页面（默认 10 秒）
    #[serde(default = "default_view_retention_seconds")]
    pub view_retention_seconds: u64,
}

impl Default for WindowConfig {
    fn default() -> Self {
        Self {
            width: 820,
            height: 520,
            hide_on_blur: true,
            view_retention_seconds: default_view_retention_seconds(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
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
    /// 打开 Lukit 时仅自动识别并填充该秒数内最新复制的剪贴板内容（默认 180 秒 = 3 分钟，0 表示关闭）
    #[serde(default = "default_clipboard_auto_fill_seconds")]
    pub clipboard_auto_fill_seconds: u64,
}

impl Default for SearchConfig {
    fn default() -> Self {
        Self {
            pinyin: true,
            frecency: true,
            apps_first: true,
            regex_match: true,
            clipboard_auto_fill_seconds: default_clipboard_auto_fill_seconds(),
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

/// 用户手动导入的本地快捷方式或应用条目
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CustomAppEntry {
    pub id: String,
    pub name: String,
    pub exec: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub working_dir: Option<String>,
    #[serde(default)]
    pub aliases: Vec<String>,
    #[serde(default)]
    pub description: String,
}

/// 用户为应用或插件配置的自定义匹配正则规则
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CustomRegexRule {
    pub id: String,
    pub target_id: String,
    #[serde(default)]
    pub target_label: String,
    #[serde(default)]
    pub target_category: String,
    pub pattern: String,
    #[serde(default)]
    pub note: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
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
    #[serde(default)]
    pub ocr: OcrConfig,
    /// 是否开启系统登录时自动静默启动（默认开启，用户可在设置中自由开关）
    #[serde(default = "default_true")]
    pub launch_at_login: bool,
    /// 是否在检测到商店插件存在新版本时自动静默更新（默认开启，关闭时由用户手动更新）
    #[serde(default = "default_true")]
    pub auto_update_plugins: bool,
    /// 安装依赖本地运行时能力的插件时，是否自动在后台下载对应的运行时与默认模型（默认开启）
    #[serde(default = "default_true")]
    pub auto_install_plugin_runtimes: bool,
    /// 插件专属全局快捷键映射：plugin_id -> 规范化快捷键（如 "Ctrl+Shift+V"）
    #[serde(default)]
    pub plugin_shortcuts: HashMap<String, String>,
    /// 用户手动导入的本地快捷方式与应用
    #[serde(default)]
    pub custom_apps: Vec<CustomAppEntry>,
    /// 用户为应用或插件添加的自定义匹配正则规则
    #[serde(default)]
    pub custom_regex_rules: Vec<CustomRegexRule>,
    /// 插件独立窗口的运行时布局覆盖：key 为 "plugin_id" 或 "plugin_id:feature_code"
    #[serde(default)]
    pub plugin_window_overrides: HashMap<String, crate::plugin::manifest::PluginWindowSpec>,
    /// 用户显式允许随 Lukit 启动自动静默拉起的插件 ID 列表
    #[serde(default)]
    pub plugin_autostart: Vec<String>,
    /// 用户仲裁的文件扩展名默认接管插件映射：lowercase ext (无点) -> plugin_id
    #[serde(default)]
    pub file_association_defaults: HashMap<String, String>,
}

pub fn plugin_window_override_key(plugin_id: &str, feature_code: Option<&str>) -> String {
    match feature_code.map(str::trim).filter(|s| !s.is_empty()) {
        Some(fc) => format!("{plugin_id}:{fc}"),
        None => plugin_id.to_string(),
    }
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
            ocr: OcrConfig::default(),
            launch_at_login: true,
            auto_update_plugins: true,
            auto_install_plugin_runtimes: true,
            plugin_shortcuts: HashMap::new(),
            custom_apps: Vec::new(),
            custom_regex_rules: Vec::new(),
            plugin_window_overrides: HashMap::new(),
            plugin_autostart: Vec::new(),
            file_association_defaults: HashMap::new(),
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

/// 初始化 ~/.lukit/ 默认配置文件（不覆盖用户已有配置）
pub fn ensure_default_files(paths: &LukitPaths) -> LukitResult<()> {
    paths.ensure_dirs()?;

    if !paths.config_path().exists() {
        write_json_atomic(&paths.config_path(), &LukitConfig::default())?;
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
    // 兼容旧版未在设置界面暴露的默认 180 秒 / 10 秒配置，自动迁移为 30 秒
    if cfg.window.view_retention_seconds == 180 || cfg.window.view_retention_seconds == 10 {
        cfg.window.view_retention_seconds = default_view_retention_seconds();
    }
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

pub fn write_json_atomic<T: Serialize + ?Sized>(path: &Path, value: &T) -> LukitResult<()> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static TMP_SEQ: AtomicU64 = AtomicU64::new(1);

    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let content = serde_json::to_string_pretty(value)?;
    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("config");
    let tmp_path = path.with_file_name(format!(".{file_name}.{pid}.{seq}.tmp"));
    if let Err(err) = fs::write(&tmp_path, content) {
        let _ = fs::remove_file(&tmp_path);
        return Err(err.into());
    }
    if let Err(err) = fs::rename(&tmp_path, path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(err.into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_default_config_init() {
        let tmp = std::env::temp_dir().join(format!("lukit_cfg_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        let paths = LukitPaths::from_root(tmp.clone());

        ensure_default_files(&paths).expect("ensure defaults");
        assert!(paths.config_path().exists());
        assert!(paths.community_plugins_path().exists());
        assert!(paths.plugins_dir.exists());

        let cfg = load_config(&paths);
        assert_eq!(cfg.theme, "dark");
        assert_eq!(cfg.material, "mica");
        assert_eq!(cfg.max_recent_items, 5);
        assert_eq!(cfg.window.view_retention_seconds, 30);
        assert_eq!(cfg.webdav.max_plugin_sync_kb, 64);
        assert!(cfg.search.apps_first);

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
