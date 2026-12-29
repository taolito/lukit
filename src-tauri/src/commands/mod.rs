mod file_associations;
mod launcher_window;
mod plugins;
mod runtimes;
mod search;
mod shortcuts;
mod system_sync;

pub use file_associations::*;
pub use launcher_window::*;
pub use plugins::*;
pub use runtimes::*;
pub use search::*;
pub use shortcuts::*;
pub use system_sync::*;

use std::sync::Mutex;

use serde::Serialize;
use tauri::{AppHandle, Manager};

use crate::cache::{save_app_index, AppIndexCache};
use crate::clipboard_history::ClipboardHistoryStore;
use crate::config::{load_enabled_plugins, LukitConfig};
use crate::error::{LukitError, LukitResult};
use crate::paths::LukitPaths;
use crate::plugin::manifest::{
    build_indexed_plugins, PluginManifest,
};
use crate::plugin::protocol::build_plugin_entry_url;
use crate::scanner;
use crate::search::engine::SearchEngine;
use crate::window;

pub struct AppState {
    pub search_engine: Mutex<SearchEngine>,
    pub config: Mutex<LukitConfig>,
    pub clipboard_history: ClipboardHistoryStore,
    pub paths: LukitPaths,
    pub hotkey_recording_gen: std::sync::Arc<std::sync::atomic::AtomicU64>,
    pub hotkey_shortcuts_paused: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginSession {
    pub plugin_id: String,
    pub feature_code: String,
    pub name: String,
    pub version: String,
    pub entry_url: String,
    pub icon_url: Option<String>,
    pub placeholder: Option<String>,
    pub seed_input_from_attachment: Option<String>,
    pub lifecycle: String,
    pub permissions: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub route_params: Option<serde_json::Value>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExecuteResponse {
    pub item_id: String,
    pub message: String,
    pub should_hide: bool,
    pub open_view: Option<String>,
    pub plugin_session: Option<PluginSession>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IndexStats {
    pub total_count: usize,
    pub app_count: usize,
    pub cache_path: String,
    pub data_root: String,
    pub has_async_inline_providers: bool,
}

/// 仅允许 Lukit 主搜索框窗口调用的宿主管理命令守卫，阻断独立插件窗口绕过网关直调宿主命令
pub(super) fn require_main_window(
    window: &tauri::WebviewWindow,
    command: &str,
) -> LukitResult<()> {
    if window.label() != window::MAIN_WINDOW_LABEL {
        return Err(LukitError::PermissionDenied {
            plugin_id: window::resolve_plugin_window_owner(window.label())
                .unwrap_or_else(|| window.label().to_string()),
            permission: format!("host.mainWindowOnly({command})"),
        });
    }
    Ok(())
}

/// 校验 `plugin_invoke` 的调用窗口身份与声明 `plugin_id` 的一致性：
/// - `main` 主窗口：代理内嵌 iframe，校验 `claimed_plugin_id` 合法性后放行；
/// - `plugin-win-*` 独立窗口：必须精确匹配该窗口在 `plugin_owner_map` 中登记的真实归属插件，杜绝跨插件伪造借权；
/// - 其他未知窗口：一律拒绝。
pub(super) fn resolve_authorized_plugin_caller(
    window_label: &str,
    claimed_plugin_id: &str,
    registered_owner: Option<&str>,
) -> LukitResult<String> {
    let claimed = claimed_plugin_id.trim();
    crate::plugin::manifest::validate_plugin_id(claimed)?;
    if window_label == window::MAIN_WINDOW_LABEL {
        return Ok(claimed.to_string());
    }
    if window_label.starts_with(window::PLUGIN_WIN_PREFIX) {
        let Some(owner) = registered_owner else {
            return Err(LukitError::PermissionDenied {
                plugin_id: claimed.to_string(),
                permission: "plugin.invoke(unregistered-window)".to_string(),
            });
        };
        if owner != claimed {
            return Err(LukitError::PermissionDenied {
                plugin_id: owner.to_string(),
                permission: format!("plugin.invoke(spoofed:{claimed})"),
            });
        }
        return Ok(owner.to_string());
    }
    Err(LukitError::PermissionDenied {
        plugin_id: claimed.to_string(),
        permission: "plugin.invoke(unauthorized-window)".to_string(),
    })
}

/// 校验插件是否具备打开声明式独立窗口所需权限
pub fn manifest_allows_standalone_window(manifest: &PluginManifest, mode: &str) -> bool {
    let has_create = manifest.permissions.iter().any(|p| p == "window.create");
    if !has_create {
        return false;
    }
    if mode.trim() == "fullscreen-overlay" {
        return manifest.permissions.iter().any(|p| p == "window.overlay");
    }
    true
}

pub(super) fn hot_reload_plugins(app: &AppHandle, state: &AppState) -> LukitResult<()> {
    crate::plugin::cache::invalidate_plugin_cache(&state.paths);
    let enabled = load_enabled_plugins(&state.paths)?;
    crate::search::inline_index::load_enabled_inline_indexes(&state.paths, &enabled);
    let indexed_plugins = build_indexed_plugins(&state.paths, &enabled);
    let app_count = {
        let mut engine = state
            .search_engine
            .lock()
            .map_err(|_| LukitError::StateLock)?;
        engine.merge_indexed_plugins(indexed_plugins);
        engine.app_count()
    };
    window::emit_index_updated(app, app_count);
    Ok(())
}

pub(crate) fn hot_reload_plugins_for_app(app: &AppHandle) -> LukitResult<()> {
    let state = app.state::<AppState>();
    hot_reload_plugins(app, &state)
}

pub(super) fn resolve_plugin_session(
    paths: &LukitPaths,
    plugin_id: &str,
    feature_code: &str,
) -> LukitResult<PluginSession> {
    let manifest = crate::plugin::cache::get_enabled_manifest_cached(paths, plugin_id)?;

    let entry_file = if manifest.entry.ends_with(".html") {
        manifest.entry.as_str()
    } else {
        "index.html"
    };
    let entry_url = build_plugin_entry_url(&manifest.id, entry_file);
    let icon_url = crate::plugin::manifest::resolve_plugin_icon_url(paths, &manifest);
    let placeholder = manifest
        .placeholder
        .as_deref()
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map(str::to_string);
    let seed_input_from_attachment =
        crate::plugin::manifest::normalize_seed_input_policy(
            manifest.seed_input_from_attachment.as_deref(),
        )
        .map(str::to_string);

    let lifecycle =
        crate::plugin::manifest::normalize_plugin_lifecycle(manifest.lifecycle.as_deref())
            .to_string();

    Ok(PluginSession {
        plugin_id: manifest.id,
        feature_code: feature_code.to_string(),
        name: manifest.name,
        version: manifest.version,
        entry_url,
        icon_url,
        placeholder,
        seed_input_from_attachment,
        lifecycle,
        permissions: manifest.permissions,
        route_params: None,
    })
}

/// 在工作线程中执行一次完整的本地应用扫描并原子更新缓存与内存索引
pub(super) async fn run_app_scan_now(app: AppHandle) -> LukitResult<usize> {
    let indexed = tauri::async_runtime::spawn_blocking(|| {
        let scanned = scanner::scan_installed_apps();
        SearchEngine::build_indexed_apps(scanned)
    })
    .await
    .map_err(|e| LukitError::Io(std::io::Error::other(e.to_string())))?;

    let state = app.state::<AppState>();
    let (app_count, snapshot, cache_path) = {
        let mut engine = state
            .search_engine
            .lock()
            .map_err(|_| LukitError::StateLock)?;
        engine.merge_indexed_apps(indexed);
        (
            engine.app_count(),
            engine.export_indexed_apps(),
            state.paths.app_index_cache_path(),
        )
    };

    let cache = AppIndexCache::new(snapshot);
    if let Err(err) = save_app_index(&cache_path, &cache) {
        eprintln!("[lukit] failed to save app index cache: {err}");
    }

    window::emit_index_updated(&app, app_count);
    Ok(app_count)
}

/// 延迟 6 秒合并写盘，将多次连续启动的 frecency 变更合并为单次缓存写入
pub(super) fn schedule_frecency_cache_flush(app: AppHandle) {
    use std::sync::atomic::{AtomicU64, Ordering};
    static FLUSH_GEN: AtomicU64 = AtomicU64::new(0);
    let my_gen = FLUSH_GEN.fetch_add(1, Ordering::SeqCst) + 1;

    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_secs(6));
        if FLUSH_GEN.load(Ordering::SeqCst) != my_gen {
            return;
        }
        let state = app.state::<AppState>();
        let snapshot_apps = match state.search_engine.lock() {
            Ok(engine) => engine.export_indexed_apps(),
            Err(_) => return,
        };
        let cache_path = state.paths.app_index_cache_path();
        let cache = AppIndexCache::new(snapshot_apps);
        if let Err(err) = save_app_index(&cache_path, &cache) {
            eprintln!("[lukit] failed to persist debounced frecency cache: {err}");
        }
    });
}

/// 后台扫描本地应用、预处理拼音并原子写入二进制缓存（带并发防重入与待重扫合并，避免安装/卸载高峰期重复扫描）
pub fn spawn_background_app_scan(app: AppHandle) {
    use std::sync::atomic::{AtomicBool, Ordering};
    static APP_SCAN_IN_FLIGHT: AtomicBool = AtomicBool::new(false);
    static APP_SCAN_PENDING: AtomicBool = AtomicBool::new(false);

    if APP_SCAN_IN_FLIGHT
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        APP_SCAN_PENDING.store(true, Ordering::SeqCst);
        return;
    }

    tauri::async_runtime::spawn(async move {
        loop {
            APP_SCAN_PENDING.store(false, Ordering::SeqCst);
            if let Err(err) = run_app_scan_now(app.clone()).await {
                eprintln!("[lukit] background scan failed: {err}");
            }
            if !APP_SCAN_PENDING.swap(false, Ordering::SeqCst) {
                APP_SCAN_IN_FLIGHT.store(false, Ordering::SeqCst);
                // 再次检查释放锁瞬间是否有新通知到达，避免漏扫
                if APP_SCAN_PENDING.load(Ordering::SeqCst)
                    && APP_SCAN_IN_FLIGHT
                        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
                        .is_ok()
                {
                    continue;
                }
                break;
            }
        }
    });
}

#[cfg(test)]
mod auto_sync_tests {
    use super::*;
    use crate::config::WebDavConfig;
    use crate::plugin::manifest::{
        format_shortcut_target, format_shortcut_target_with_mode, parse_shortcut_target,
        parse_shortcut_target_full,
    };

    #[test]
    fn test_shortcut_target_open_mode_roundtrip() {
        let win_key = format_shortcut_target_with_mode("clip", Some("bar"), Some("window"));
        assert_eq!(win_key, "clip:bar@window");
        assert_eq!(
            parse_shortcut_target_full(&win_key),
            ("clip", Some("bar"), Some("window"))
        );

        let main_key = format_shortcut_target_with_mode("clip", None, Some("main"));
        assert_eq!(main_key, "clip@main");
        assert_eq!(
            parse_shortcut_target_full(&main_key),
            ("clip", None, Some("main"))
        );
    }

    #[test]
    fn test_auto_sync_due_logic() {
        let mut cfg = WebDavConfig::default();
        cfg.enabled = true;
        cfg.auto_sync_enabled = true;
        cfg.protocol = "webdav".to_string();
        cfg.url = "https://dav.example.com/dav".to_string();
        cfg.auto_sync_interval_minutes = 30;
        cfg.last_sync_at = Some(1000);

        // 未到 30 分钟（1800 秒）
        assert!(!is_auto_sync_due(&cfg, 2000));
        // 到达 30 分钟
        assert!(is_auto_sync_due(&cfg, 2800));

        // 关闭定时开关
        cfg.auto_sync_enabled = false;
        assert!(!is_auto_sync_due(&cfg, 5000));

        // 切换到非 WebDAV 协议不触发 WebDAV 推送
        cfg.auto_sync_enabled = true;
        cfg.protocol = "git".to_string();
        assert!(!is_auto_sync_due(&cfg, 5000));
    }

    #[test]
    fn test_shortcut_conflict_detection() {
        let mut cfg = LukitConfig::default();
        cfg.shortcut = "Alt+Space".to_string();
        cfg.plugin_shortcuts
            .insert("clipboard-dock".to_string(), "Ctrl+Shift+V".to_string());

        // 插件快捷键不能与主快捷键冲突
        assert!(check_shortcut_conflict(&cfg, Some("snap"), "Alt+Space").is_err());
        // 插件快捷键不能与其他插件冲突
        assert!(check_shortcut_conflict(&cfg, Some("snap"), "ctrl+shift+v").is_err());
        // 插件自身重新绑定同一键允许
        assert!(check_shortcut_conflict(&cfg, Some("clipboard-dock"), "Ctrl+Shift+V").is_ok());
        // 主快捷键不能与已有插件快捷键冲突
        assert!(check_shortcut_conflict(&cfg, None, "Ctrl+Shift+V").is_err());
        // 不冲突的新快捷键通过
        assert!(check_shortcut_conflict(&cfg, Some("snap"), "Ctrl+Shift+A").is_ok());

        // 功能级快捷键目标（<plugin_id>:<feature_code>）冲突检测与解析
        let feat_key = format_shortcut_target("toolbox", Some("clipboard-bar"));
        assert_eq!(feat_key, "toolbox:clipboard-bar");
        assert_eq!(parse_shortcut_target(&feat_key), ("toolbox", Some("clipboard-bar")));
        assert_eq!(parse_shortcut_target("toolbox"), ("toolbox", None));

        cfg.plugin_shortcuts
            .insert(feat_key.clone(), "Alt+V".to_string());
        // 同一插件的另一功能不能与 clipboard-bar 冲突
        assert!(check_shortcut_conflict(&cfg, Some("toolbox:snap"), "Alt+V").is_err());
        // 同一功能覆盖自身允许
        assert!(check_shortcut_conflict(&cfg, Some(&feat_key), "Alt+V").is_ok());
    }

    #[test]
    fn test_semver_update_comparison() {
        assert!(is_newer_semver("0.1.0", "v0.1.1"));
        assert!(is_newer_semver("0.1.0", "0.2.0"));
        assert!(is_newer_semver("0.9.9", "1.0.0"));
        assert!(!is_newer_semver("0.1.0", "v0.1.0"));
        assert!(!is_newer_semver("0.2.0", "0.1.9"));
        assert!(is_newer_semver("0.1.0", "0.1.2-beta.1"));
    }

    #[test]
    fn test_plugin_invoke_caller_identity_blocks_spoofing() {
        // 主窗口代理合法插件 ID 允许通过
        assert_eq!(
            resolve_authorized_plugin_caller("main", "screenshot", None).unwrap(),
            "screenshot"
        );
        // 独立插件窗口访问自身插件允许通过
        assert_eq!(
            resolve_authorized_plugin_caller(
                "plugin-win-screenshot-overlay",
                "screenshot",
                Some("screenshot")
            )
            .unwrap(),
            "screenshot"
        );
        // 独立插件窗口伪造其他插件 ID 必须被拒绝
        assert!(resolve_authorized_plugin_caller(
            "plugin-win-evil-main",
            "translate",
            Some("evil")
        )
        .is_err());
        // 未登记归属的独立窗口必须被拒绝
        assert!(resolve_authorized_plugin_caller(
            "plugin-win-ghost-main",
            "translate",
            None
        )
        .is_err());
        // 未知窗口标签必须被拒绝
        assert!(resolve_authorized_plugin_caller("unknown-win", "translate", None).is_err());
    }
}
