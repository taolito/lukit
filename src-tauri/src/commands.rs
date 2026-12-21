use std::collections::HashSet;
use std::fs;
use std::sync::Mutex;

use serde::Serialize;
use serde_json::Value;
use tauri::{AppHandle, Manager, State};

use crate::cache::{save_app_index, AppIndexCache};
use crate::clipboard_history::{ClipboardAttachment, ClipboardHistoryStore};
use crate::crypto::{
    decrypt_secret, encrypt_secret, has_master_passphrase, set_master_passphrase,
};
use crate::sync::{self, SyncReport};
use crate::config::{
    load_config, load_enabled_plugins, record_recent_id, save_config, save_enabled_plugins,
    write_json_atomic, LukitConfig, WebDavConfig,
};
use crate::error::{LukitError, LukitResult};
use crate::paths::LukitPaths;
use crate::plugin::gateway::dispatch_plugin_action_async;
use crate::plugin::manifest::{
    build_indexed_plugins, build_installed_summary,
    list_installed_summaries, parse_shortcut_target, scan_installed_manifests, validate_plugin_id,
    InstalledPluginSummary, PluginManifest,
};
use crate::plugin::protocol::build_plugin_entry_url;
use crate::scanner;
use crate::secrets::{self, SecretMetadata};
use crate::search::engine::{SearchEngine, SearchAttachmentContext, SearchOptions, SearchResult, SearchableTarget};
use crate::store::{
    download_and_install_plugin, fetch_default_store_catalog,
    fetch_store_plugin_detail as fetch_store_detail_impl, StoreCatalogResponse, StorePluginDetail,
    StorePluginEntry,
};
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
    pub permissions: Vec<String>,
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

/// 检查快捷键是否与主唤起键或其他插件冲突（忽略大小写）
pub fn check_shortcut_conflict(
    cfg: &LukitConfig,
    target_plugin_id: Option<&str>,
    canonical: &str,
) -> LukitResult<()> {
    let target_lower = canonical.to_ascii_lowercase();
    if target_plugin_id.is_some() && cfg.shortcut.to_ascii_lowercase() == target_lower {
        return Err(LukitError::InvalidHotkey(format!(
            "快捷键 {canonical} 已被主搜索框占用，请更换其他组合键"
        )));
    }
    for (pid, bound) in &cfg.plugin_shortcuts {
        if target_plugin_id == Some(pid.as_str()) {
            continue;
        }
        if bound.to_ascii_lowercase() == target_lower {
            return Err(LukitError::InvalidHotkey(format!(
                "快捷键 {canonical} 已被插件「{pid}」占用，请更换其他组合键"
            )));
        }
    }
    Ok(())
}

/// 统一重新注册主唤起快捷键与全部插件专属快捷键
#[cfg(desktop)]
pub fn reregister_all_shortcuts(app: &AppHandle, cfg: &LukitConfig) -> LukitResult<()> {
    use tauri_plugin_global_shortcut::{Code, GlobalShortcutExt, Modifiers, Shortcut};

    let _ = app.global_shortcut().unregister_all();

    let main_sc = crate::hotkey::parse_hotkey(&cfg.shortcut)
        .map(|(s, _)| s)
        .unwrap_or_else(|_| Shortcut::new(Some(Modifiers::ALT), Code::Space));

    if let Err(err) = app.global_shortcut().register(main_sc) {
        return Err(LukitError::InvalidHotkey(format!(
            "注册主快捷键 {} 失败（可能已被其他程序占用）: {err}",
            cfg.shortcut
        )));
    }

    for (plugin_id, raw_key) in &cfg.plugin_shortcuts {
        if let Ok((sc, _)) = crate::hotkey::parse_hotkey(raw_key) {
            if let Err(err) = app.global_shortcut().register(sc) {
                eprintln!(
                    "[lukit] failed to register plugin shortcut {raw_key} for {plugin_id}: {err}"
                );
            }
        }
    }
    Ok(())
}

fn hot_reload_plugins(app: &AppHandle, state: &AppState) -> LukitResult<()> {
    crate::plugin::cache::invalidate_plugin_cache(&state.paths);
    let enabled = load_enabled_plugins(&state.paths)?;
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

fn resolve_plugin_session(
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

    Ok(PluginSession {
        plugin_id: manifest.id,
        feature_code: feature_code.to_string(),
        name: manifest.name,
        version: manifest.version,
        entry_url,
        icon_url,
        permissions: manifest.permissions,
    })
}

/// 在工作线程中执行一次完整的本地应用扫描并原子更新缓存与内存索引
async fn run_app_scan_now(app: AppHandle) -> LukitResult<usize> {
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

#[tauri::command]
pub fn search_items(
    query: String,
    limit: Option<usize>,
    plugins_first: Option<bool>,
    attachment: Option<SearchAttachmentContext>,
    state: State<'_, AppState>,
) -> LukitResult<Vec<SearchResult>> {
    let force_plugins_first = plugins_first.unwrap_or(false) || attachment.is_some();
    let opts = {
        let cfg = state.config.lock().map_err(|_| LukitError::StateLock)?;
        SearchOptions {
            pinyin: cfg.search.pinyin,
            frecency: cfg.search.frecency,
            apps_first: if force_plugins_first {
                false
            } else {
                cfg.search.apps_first
            },
            plugins_first: force_plugins_first,
            regex_match: cfg.search.regex_match,
        }
    };
    let mut engine = state
        .search_engine
        .lock()
        .map_err(|_| LukitError::StateLock)?;
    Ok(engine.search_with_attachment(
        &query,
        limit.unwrap_or(24),
        &opts,
        attachment.as_ref(),
    ))
}

#[tauri::command]
pub async fn consume_new_clipboard_attachment(
    state: State<'_, AppState>,
) -> LukitResult<Option<ClipboardAttachment>> {
    let max_age_secs = state
        .config
        .lock()
        .map(|cfg| cfg.search.clipboard_auto_fill_seconds)
        .unwrap_or(10);
    let history = state.clipboard_history.clone();
    let res = tauri::async_runtime::spawn_blocking(move || {
        history.consume_new_clipboard_attachment(max_age_secs)
    })
    .await
    .map_err(|e| LukitError::Clipboard(format!("读取剪贴板线程异常: {e}")))?;
    Ok(res)
}

#[tauri::command]
pub async fn read_clipboard_attachment(
    state: State<'_, AppState>,
) -> LukitResult<Option<ClipboardAttachment>> {
    let history = state.clipboard_history.clone();
    let res = tauri::async_runtime::spawn_blocking(move || history.read_current_attachment())
        .await
        .map_err(|e| LukitError::Clipboard(format!("读取剪贴板线程异常: {e}")))?;
    Ok(res)
}

#[tauri::command]
pub fn get_recent_items(state: State<'_, AppState>) -> LukitResult<Vec<SearchResult>> {
    let recent_ids = {
        let cfg = state.config.lock().map_err(|_| LukitError::StateLock)?;
        cfg.recent_ids.clone()
    };
    let limit = 14usize;
    let engine = state
        .search_engine
        .lock()
        .map_err(|_| LukitError::StateLock)?;
    Ok(engine.get_recent_items(&recent_ids, limit))
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BootstrapState {
    pub config: LukitConfig,
    pub recent_items: Vec<SearchResult>,
    pub index_stats: IndexStats,
    pub recent_icons: std::collections::HashMap<String, Option<String>>,
}

#[tauri::command]
pub async fn get_bootstrap_state(state: State<'_, AppState>) -> LukitResult<BootstrapState> {
    let config = {
        let cfg = state.config.lock().map_err(|_| LukitError::StateLock)?;
        cfg.clone()
    };
    let limit = 14usize;
    let (recent_items, index_stats) = {
        let engine = state
            .search_engine
            .lock()
            .map_err(|_| LukitError::StateLock)?;
        let recent = engine.get_recent_items(&config.recent_ids, limit);
        let stats = IndexStats {
            total_count: engine.len(),
            app_count: engine.app_count(),
            cache_path: state
                .paths
                .app_index_cache_path()
                .to_string_lossy()
                .to_string(),
            data_root: state.paths.root.to_string_lossy().to_string(),
        };
        (recent, stats)
    };

    let icon_targets: Vec<String> = recent_items
        .iter()
        .filter_map(|r| {
            if r.item.category == crate::search::engine::ItemCategory::App {
                if !r.item.icon.is_empty() && r.item.icon != "app" {
                    Some(r.item.icon.clone())
                } else {
                    r.item.exec.clone()
                }
            } else {
                None
            }
        })
        .collect();

    let icon_cache_dir = state.paths.cache_dir.join("icons");
    let recent_icons = if icon_targets.is_empty() {
        std::collections::HashMap::new()
    } else {
        tauri::async_runtime::spawn_blocking(move || {
            scanner::icon::extract_app_icons_batch(&icon_targets, &icon_cache_dir)
        })
        .await
        .unwrap_or_default()
    };

    Ok(BootstrapState {
        config,
        recent_items,
        index_stats,
        recent_icons,
    })
}

#[tauri::command]
pub fn get_index_stats(state: State<'_, AppState>) -> LukitResult<IndexStats> {
    let engine = state
        .search_engine
        .lock()
        .map_err(|_| LukitError::StateLock)?;
    Ok(IndexStats {
        total_count: engine.len(),
        app_count: engine.app_count(),
        cache_path: state.paths.app_index_cache_path().to_string_lossy().to_string(),
        data_root: state.paths.root.to_string_lossy().to_string(),
    })
}

#[tauri::command]
pub async fn rescan_apps(app: AppHandle) -> LukitResult<usize> {
    run_app_scan_now(app).await
}

#[tauri::command]
pub fn get_config(state: State<'_, AppState>) -> LukitResult<LukitConfig> {
    let cfg = state.config.lock().map_err(|_| LukitError::StateLock)?;
    Ok(cfg.clone())
}

#[tauri::command]
pub fn update_config(
    config: LukitConfig,
    app: AppHandle,
    state: State<'_, AppState>,
) -> LukitResult<LukitConfig> {
    save_config(&state.paths, &config)?;
    let (custom_apps_changed, regex_rules_changed, appearance_changed, auto_update_enabled_now) = {
        let mut guard = state.config.lock().map_err(|_| LukitError::StateLock)?;
        let apps_changed = guard.custom_apps != config.custom_apps;
        let rules_changed = guard.custom_regex_rules != config.custom_regex_rules;
        let appear_changed = guard.theme != config.theme || guard.material != config.material;
        let auto_update_now = !guard.auto_update_plugins && config.auto_update_plugins;
        *guard = config.clone();
        (apps_changed, rules_changed, appear_changed, auto_update_now)
    };
    if appearance_changed {
        window::broadcast_theme_changed(&app, &config.theme, &config.material);
    }
    if auto_update_enabled_now {
        crate::store::trigger_auto_update_from_cache(app.clone(), state.paths.clone());
    }
    if custom_apps_changed || regex_rules_changed {
        let app_count = {
            let mut engine = state
                .search_engine
                .lock()
                .map_err(|_| LukitError::StateLock)?;
            if custom_apps_changed {
                engine.merge_custom_apps(&config.custom_apps);
            }
            if regex_rules_changed {
                engine.set_custom_regex_rules(&config.custom_regex_rules);
            }
            engine.app_count()
        };
        window::emit_index_updated(&app, app_count);
    }
    Ok(config)
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PickedLocalApp {
    pub path: String,
    pub name: String,
    pub working_dir: Option<String>,
}

/// 打开系统原生文件选择器，挑选本地快捷方式或可执行应用
#[tauri::command]
pub async fn pick_local_app_file() -> LukitResult<Option<PickedLocalApp>> {
    let picked = tauri::async_runtime::spawn_blocking(|| {
        #[cfg(target_os = "windows")]
        let filters = vec![
            crate::plugin::gateway::FileDialogFilter {
                name: "快捷方式与应用".to_string(),
                extensions: vec![
                    "lnk".to_string(),
                    "exe".to_string(),
                    "url".to_string(),
                    "bat".to_string(),
                    "cmd".to_string(),
                    "ps1".to_string(),
                    "msc".to_string(),
                ],
            },
            crate::plugin::gateway::FileDialogFilter {
                name: "所有文件".to_string(),
                extensions: vec!["*".to_string()],
            },
        ];
        #[cfg(not(target_os = "windows"))]
        let filters = vec![crate::plugin::gateway::FileDialogFilter {
            name: "所有文件".to_string(),
            extensions: vec!["*".to_string()],
        }];
        crate::plugin::gateway::pick_open_file(Some("选择本地快捷方式或应用程序"), &filters)
    })
    .await
    .map_err(|e| LukitError::Io(std::io::Error::other(e.to_string())))??;

    Ok(picked.map(|p| {
        let name = p
            .file_stem()
            .and_then(|s| s.to_str())
            .filter(|s| !s.trim().is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| p.display().to_string());
        let working_dir = p.parent().map(|d| d.display().to_string());
        PickedLocalApp {
            path: p.display().to_string(),
            name,
            working_dir,
        }
    }))
}

/// 列出当前可绑定自定义匹配正则的所有应用与插件
#[tauri::command]
pub fn list_searchable_targets(
    state: State<'_, AppState>,
) -> LukitResult<Vec<SearchableTarget>> {
    let engine = state
        .search_engine
        .lock()
        .map_err(|_| LukitError::StateLock)?;
    Ok(engine.list_searchable_targets())
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RegexValidationResult {
    pub valid: bool,
    pub error: Option<String>,
    pub matched: Option<bool>,
}

/// 校验 Rust 正则语法并可选测试示例文本是否命中
#[tauri::command]
pub fn validate_regex_pattern(
    pattern: String,
    sample: Option<String>,
) -> RegexValidationResult {
    let trimmed = pattern.trim();
    if trimmed.is_empty() {
        return RegexValidationResult {
            valid: false,
            error: Some("正则表达式不能为空".to_string()),
            matched: None,
        };
    }
    match regex::Regex::new(trimmed) {
        Ok(re) => {
            let matched = sample
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|s| re.is_match(s));
            RegexValidationResult {
                valid: true,
                error: None,
                matched,
            }
        }
        Err(err) => RegexValidationResult {
            valid: false,
            error: Some(format!("正则语法错误：{err}")),
            matched: None,
        },
    }
}

#[tauri::command]
pub async fn execute_item(
    id: String,
    as_admin: Option<bool>,
    app: AppHandle,
    state: State<'_, AppState>,
) -> LukitResult<ExecuteResponse> {
    let item = {
        let mut engine = state
            .search_engine
            .lock()
            .map_err(|_| LukitError::StateLock)?;
        engine
            .record_usage(&id)
            .ok_or_else(|| LukitError::ItemNotFound(id.clone()))?
    };

    // 记录至最近打开列表（排除扫描动作本身），落盘放到后台线程避免阻塞 UI
    if item.id != "cmd:rescan-apps" {
        let cfg_snapshot = state.config.lock().ok().map(|mut cfg| {
            record_recent_id(&mut cfg, &item.id);
            cfg.clone()
        });
        if let Some(cfg_to_save) = cfg_snapshot {
            let paths_clone = state.paths.clone();
            tauri::async_runtime::spawn_blocking(move || {
                let _ = save_config(&paths_clone, &cfg_to_save);
            });
        }
    }

    // 防抖合并落盘：避免每次启动应用都克隆并重写整个 app_index_cache.bin
    schedule_frecency_cache_flush(app.clone());

    if item.id == "cmd:rescan-apps" {
        let count = run_app_scan_now(app).await?;
        return Ok(ExecuteResponse {
            item_id: item.id,
            message: format!("扫描完成 · 已索引 {count} 个本地应用"),
            should_hide: false,
            open_view: None,
            plugin_session: None,
        });
    }

    if item.id == "cmd:plugin-store" {
        return Ok(ExecuteResponse {
            item_id: item.id,
            message: "已打开插件商店".to_string(),
            should_hide: false,
            open_view: Some("store".to_string()),
            plugin_session: None,
        });
    }

    if item.id == "cmd:settings" {
        return Ok(ExecuteResponse {
            item_id: item.id,
            message: "已打开偏好设置".to_string(),
            should_hide: false,
            open_view: Some("settings".to_string()),
            plugin_session: None,
        });
    }

    if let Some(rest) = item.id.strip_prefix("plugin:") {
        let mut parts = rest.splitn(2, ':');
        let plugin_id = parts.next().unwrap_or("");
        let feature_code = parts.next().unwrap_or("default");

        // 若目标功能或插件声明了独立窗口模式且具备对应权限，直接以独立窗口拉起（命中内存缓存，免读盘）
        if let Ok(manifest) =
            crate::plugin::cache::get_enabled_manifest_cached(&state.paths, plugin_id)
        {
            {
                let feature_spec = manifest
                    .features
                    .iter()
                    .find(|f| f.code == feature_code)
                    .and_then(|f| f.window_mode.as_ref());
                if let Some(spec) = feature_spec.or(manifest.window_mode.as_ref()) {
                    if manifest_allows_standalone_window(&manifest, &spec.mode) {
                        let should_hide = spec.hide_main_window.unwrap_or(true);
                        if should_hide {
                            let _ = window::hide_launcher(&app);
                        }
                        let app_clone = app.clone();
                        let manifest_owned = manifest.clone();
                        let spec_owned = spec.clone();
                        let fc_owned = if feature_code == "default" {
                            None
                        } else {
                            Some(feature_code.to_string())
                        };
                        tauri::async_runtime::spawn(async move {
                            if let Err(err) = window::toggle_plugin_window_for_manifest(
                                &app_clone,
                                &manifest_owned,
                                fc_owned.as_deref(),
                                &spec_owned,
                            ) {
                                eprintln!(
                                    "[lukit] failed to open standalone plugin window {}: {err}",
                                    manifest_owned.id
                                );
                            }
                        });
                        return Ok(ExecuteResponse {
                            item_id: item.id,
                            message: format!("已启动独立窗口插件 {}", manifest.name),
                            should_hide,
                            open_view: None,
                            plugin_session: None,
                        });
                    }
                }
            }
        }

        let session = resolve_plugin_session(&state.paths, plugin_id, feature_code)?;
        return Ok(ExecuteResponse {
            item_id: item.id,
            message: format!("已加载插件 {}", session.name),
            should_hide: false,
            open_view: Some("plugin".to_string()),
            plugin_session: Some(session),
        });
    }

    // 先立即隐藏主窗口再异步拉起目标程序，彻底避免大型应用初始化阻塞 Lukit 退出与 UI 线程
    let _ = window::hide_launcher(&app);

    let elevate = as_admin.unwrap_or(false);
    if let Some(exec) = item.exec.as_deref() {
        let exec_owned = exec.to_string();
        let args_owned = item.args.clone();
        let dir_owned = item.working_dir.clone();
        let title_owned = item.title.clone();
        let app_for_err = app.clone();
        std::thread::Builder::new()
            .name("lukit-app-launch".into())
            .spawn(move || {
                let res = if elevate {
                    scanner::launch_app_as_admin(&exec_owned, &args_owned, dir_owned.as_deref())
                } else {
                    scanner::launch_app(&exec_owned, &args_owned, dir_owned.as_deref())
                };
                if let Err(err) = res {
                    eprintln!("[lukit] background launch failed for {title_owned}: {err}");
                    if let Some(win) = app_for_err.get_webview_window(window::MAIN_WINDOW_LABEL) {
                        use tauri::Emitter;
                        let _ = win.emit(
                            "lukit://launch-error",
                            format!("启动 {title_owned} 失败：{err}"),
                        );
                    }
                }
            })
            .map_err(|e| LukitError::LaunchFailed {
                exec: exec.to_string(),
                reason: format!("创建启动线程失败：{e}"),
            })?;
    }

    Ok(ExecuteResponse {
        item_id: item.id,
        message: if elevate {
            format!("已以管理员权限启动 {}", item.title)
        } else {
            format!("已启动 {}", item.title)
        },
        should_hide: true,
        open_view: None,
        plugin_session: None,
    })
}

#[tauri::command]
pub async fn plugin_invoke(
    plugin_id: String,
    action: String,
    payload: Value,
    app: AppHandle,
    state: State<'_, AppState>,
) -> LukitResult<Value> {
    let paths = state.paths.clone();
    let history = state.clipboard_history.clone();
    dispatch_plugin_action_async(&app, &paths, &history, &plugin_id, &action, payload).await
}

#[tauri::command]
pub fn unpin_main_window() -> bool {
    crate::window::take_main_window_pinned()
}

#[tauri::command]
pub fn hide_window(app: AppHandle, from_blur: Option<bool>) -> LukitResult<()> {
    if from_blur.unwrap_or(false) {
        if window::is_main_window_pinned() || window::is_within_show_grace_period() {
            return Ok(());
        }
        if let Some(main_win) = app.get_webview_window(window::MAIN_WINDOW_LABEL) {
            if window::is_window_foreground_or_owned(&main_win) {
                return Ok(());
            }
        }
    }
    window::hide_launcher(&app)
}

/// 延迟 6 秒合并写盘，将多次连续启动的 frecency 变更合并为单次缓存写入
fn schedule_frecency_cache_flush(app: AppHandle) {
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

#[tauri::command]
pub async fn get_app_icon(exec: String, state: State<'_, AppState>) -> LukitResult<Option<String>> {
    let icon_cache_dir = state.paths.cache_dir.join("icons");
    let uri = tauri::async_runtime::spawn_blocking(move || {
        scanner::icon::extract_app_icon_data_uri(&exec, &icon_cache_dir)
    })
    .await
    .ok()
    .flatten();
    Ok(uri)
}

#[tauri::command]
pub async fn get_app_icons_batch(
    execs: Vec<String>,
    state: State<'_, AppState>,
) -> LukitResult<std::collections::HashMap<String, Option<String>>> {
    let icon_cache_dir = state.paths.cache_dir.join("icons");
    let map = tauri::async_runtime::spawn_blocking(move || {
        scanner::icon::extract_app_icons_batch(&execs, &icon_cache_dir)
    })
    .await
    .unwrap_or_default();
    Ok(map)
}

#[tauri::command]
pub fn resize_window(height: f64, app: AppHandle) -> LukitResult<()> {
    if let Some(win) = app.get_webview_window("main") {
        crate::window::set_main_window_visible_height(&win, height);
    }
    Ok(())
}

#[tauri::command]
pub async fn fetch_store_plugins(
    force_refresh: Option<bool>,
    app: AppHandle,
    state: State<'_, AppState>,
) -> LukitResult<StoreCatalogResponse> {
    let installed_ids: HashSet<String> = scan_installed_manifests(&state.paths)
        .into_iter()
        .map(|m| m.id)
        .collect();
    let enabled_ids: HashSet<String> = load_enabled_plugins(&state.paths)?.into_iter().collect();

    fetch_default_store_catalog(
        Some(&app),
        &state.paths,
        &installed_ids,
        &enabled_ids,
        force_refresh.unwrap_or(false),
    )
    .await
}

#[tauri::command]
pub async fn fetch_store_plugin_detail(
    plugin_id: String,
    version: String,
    detail_path: Option<String>,
    detail_url: Option<String>,
    state: State<'_, AppState>,
) -> LukitResult<StorePluginDetail> {
    fetch_store_detail_impl(
        &state.paths,
        &plugin_id,
        &version,
        detail_path.as_deref(),
        detail_url.as_deref(),
    )
    .await
}

#[tauri::command]
pub async fn install_store_plugin(
    plugin: StorePluginEntry,
    app: AppHandle,
    state: State<'_, AppState>,
) -> LukitResult<InstalledPluginSummary> {
    let paths = state.paths.clone();
    let manifest = download_and_install_plugin(Some(&app), &paths, &plugin).await?;

    let mut enabled = load_enabled_plugins(&paths)?;
    if !enabled.iter().any(|id| id == &manifest.id) {
        enabled.push(manifest.id.clone());
        save_enabled_plugins(&paths, &enabled)?;
    }

    hot_reload_plugins(&app, &state)?;
    window::invalidate_plugin_runtime(&app, &manifest.id);

    let shortcuts = state
        .config
        .lock()
        .map(|c| c.plugin_shortcuts.clone())
        .unwrap_or_default();
    Ok(build_installed_summary(manifest, true, &shortcuts))
}

#[tauri::command]
pub fn list_installed_plugins(
    state: State<'_, AppState>,
) -> LukitResult<Vec<InstalledPluginSummary>> {
    let enabled = load_enabled_plugins(&state.paths)?;
    let shortcuts = state
        .config
        .lock()
        .map(|c| c.plugin_shortcuts.clone())
        .unwrap_or_default();
    Ok(list_installed_summaries(&state.paths, &enabled, &shortcuts))
}

#[tauri::command]
pub fn toggle_plugin_enabled(
    plugin_id: String,
    enabled: bool,
    app: AppHandle,
    state: State<'_, AppState>,
) -> LukitResult<Vec<InstalledPluginSummary>> {
    validate_plugin_id(&plugin_id)?;
    let mut list = load_enabled_plugins(&state.paths)?;
    if enabled {
        if !list.iter().any(|id| id == &plugin_id) {
            list.push(plugin_id);
        }
    } else {
        window::invalidate_plugin_runtime(&app, &plugin_id);
        list.retain(|id| id != &plugin_id);
    }
    save_enabled_plugins(&state.paths, &list)?;
    hot_reload_plugins(&app, &state)?;
    let shortcuts = state
        .config
        .lock()
        .map(|c| c.plugin_shortcuts.clone())
        .unwrap_or_default();
    Ok(list_installed_summaries(&state.paths, &list, &shortcuts))
}

#[tauri::command]
pub fn uninstall_plugin(
    plugin_id: String,
    app: AppHandle,
    state: State<'_, AppState>,
) -> LukitResult<Vec<InstalledPluginSummary>> {
    validate_plugin_id(&plugin_id)?;
    window::invalidate_plugin_runtime(&app, &plugin_id);
    let dir = state.paths.plugin_dir(&plugin_id);
    if dir.exists() {
        fs::remove_dir_all(&dir)?;
    }

    let mut list = load_enabled_plugins(&state.paths)?;
    list.retain(|id| id != &plugin_id);
    save_enabled_plugins(&state.paths, &list)?;

    let shortcuts = {
        let mut cfg = state.config.lock().map_err(|_| LukitError::StateLock)?;
        let before = cfg.plugin_shortcuts.len();
        cfg.plugin_shortcuts
            .retain(|k, _| parse_shortcut_target(k).0 != plugin_id);
        if cfg.plugin_shortcuts.len() != before {
            let _ = save_config(&state.paths, &cfg);
            #[cfg(desktop)]
            {
                let _ = reregister_all_shortcuts(&app, &cfg);
            }
        }
        cfg.plugin_shortcuts.clone()
    };

    hot_reload_plugins(&app, &state)?;
    Ok(list_installed_summaries(&state.paths, &list, &shortcuts))
}

/// 启动期后台扫描本地应用、预处理拼音并原子写入二进制缓存
pub fn spawn_background_app_scan(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        if let Err(err) = run_app_scan_now(app).await {
            eprintln!("[lukit] background scan failed: {err}");
        }
    });
}

#[tauri::command]
pub fn start_hotkey_recording(
    app: AppHandle,
    state: State<'_, AppState>,
) -> LukitResult<()> {
    use std::sync::atomic::Ordering;

    let my_gen = state.hotkey_recording_gen.fetch_add(1, Ordering::SeqCst) + 1;
    state.hotkey_shortcuts_paused.store(true, Ordering::SeqCst);

    #[cfg(desktop)]
    {
        use tauri_plugin_global_shortcut::GlobalShortcutExt;
        let _ = app.global_shortcut().unregister_all();
    }

    #[cfg(target_os = "windows")]
    {
        crate::hotkey::spawn_windows_hotkey_recorder(
            app.clone(),
            state.hotkey_recording_gen.clone(),
            my_gen,
        );
    }

    #[cfg(not(target_os = "windows"))]
    let _ = (&app, my_gen);

    Ok(())
}

#[tauri::command]
pub fn stop_hotkey_recording(
    app: AppHandle,
    state: State<'_, AppState>,
) -> LukitResult<()> {
    use std::sync::atomic::Ordering;

    state.hotkey_recording_gen.fetch_add(1, Ordering::SeqCst);
    let was_paused = state.hotkey_shortcuts_paused.swap(false, Ordering::SeqCst);

    #[cfg(desktop)]
    if was_paused {
        if let Ok(cfg) = state.config.lock() {
            let _ = reregister_all_shortcuts(&app, &cfg);
        }
    }

    #[cfg(not(desktop))]
    let _ = (&app, was_paused);

    Ok(())
}

#[tauri::command]
pub fn update_hotkey(
    hotkey: String,
    app: AppHandle,
    state: State<'_, AppState>,
) -> LukitResult<LukitConfig> {
    use std::sync::atomic::Ordering;
    state.hotkey_recording_gen.fetch_add(1, Ordering::SeqCst);
    let was_paused = state.hotkey_shortcuts_paused.swap(false, Ordering::SeqCst);

    #[cfg(desktop)]
    {
        let (_new_shortcut, canonical) = match crate::hotkey::parse_hotkey(&hotkey) {
            Ok(v) => v,
            Err(err) => {
                if was_paused {
                    if let Ok(cfg) = state.config.lock() {
                        let _ = reregister_all_shortcuts(&app, &cfg);
                    }
                }
                return Err(err);
            }
        };
        let prev_cfg = {
            let cfg = state.config.lock().map_err(|_| LukitError::StateLock)?;
            if let Err(err) = check_shortcut_conflict(&cfg, None, &canonical) {
                if was_paused {
                    let _ = reregister_all_shortcuts(&app, &cfg);
                }
                return Err(err);
            }
            cfg.clone()
        };

        let mut next_cfg = prev_cfg.clone();
        next_cfg.shortcut = canonical;

        if let Err(err) = reregister_all_shortcuts(&app, &next_cfg) {
            let _ = reregister_all_shortcuts(&app, &prev_cfg);
            return Err(err);
        }

        let mut cfg = state.config.lock().map_err(|_| LukitError::StateLock)?;
        cfg.shortcut = next_cfg.shortcut;
        save_config(&state.paths, &cfg)?;
        Ok(cfg.clone())
    }

    #[cfg(not(desktop))]
    {
        let _ = (hotkey, app, state);
        Err(LukitError::InvalidHotkey("当前平台不支持全局快捷键".to_string()))
    }
}

/// 供前端设置页与插件网关复用的快捷键绑定/解绑核心函数（支持 @window / @main 打开目标）
pub fn bind_plugin_shortcut_internal(
    app: &AppHandle,
    state: &AppState,
    plugin_id: &str,
    feature_code: Option<&str>,
    open_mode: Option<&str>,
    hotkey: Option<&str>,
) -> LukitResult<(LukitConfig, String)> {
    validate_plugin_id(plugin_id)?;
    let clean_feature = feature_code.map(str::trim).filter(|s| !s.is_empty());
    if let Some(fc) = clean_feature {
        validate_plugin_id(fc)?;
    }
    // 严格校验目标页面是否在 manifest.pages 中声明且允许绑定快捷键（解绑时不阻拦，允许清理历史键）
    let mut resolved_page_id: Option<String> = clean_feature.map(str::to_string);
    let mut is_default_page = clean_feature.is_none();
    if let Ok(manifest) = crate::plugin::cache::get_enabled_manifest_cached(&state.paths, plugin_id) {
        let pages = crate::plugin::manifest::resolve_declared_pages(&manifest);
        let matched = match clean_feature {
            Some(pid) => pages.iter().find(|p| p.id == pid),
            None => pages.iter().find(|p| p.default).or_else(|| pages.first()),
        };
        if hotkey.map(str::trim).filter(|s| !s.is_empty()).is_some() {
            let page = matched.ok_or_else(|| {
                LukitError::InvalidPluginAction(format!(
                    "页面「{}」未在插件 manifest.json 的 pages 中声明或权限不足，无法绑定快捷键",
                    clean_feature.unwrap_or("main")
                ))
            })?;
            if !page.shortcut.as_ref().map(|s| s.allow).unwrap_or(true) {
                return Err(LukitError::InvalidPluginAction(format!(
                    "页面「{}」已禁用快捷键绑定",
                    page.title
                )));
            }
            resolved_page_id = Some(page.id.clone());
            is_default_page = page.default;
        } else if let Some(page) = matched {
            resolved_page_id = Some(page.id.clone());
            is_default_page = page.default;
        }
    }
    let target_key = if hotkey.map(str::trim).filter(|s| !s.is_empty()).is_some() {
        crate::plugin::manifest::format_shortcut_target(plugin_id, resolved_page_id.as_deref())
    } else {
        crate::plugin::manifest::format_shortcut_target_with_mode(plugin_id, clean_feature, open_mode)
    };
    let mut legacy_keys = Vec::new();
    let plain_key = crate::plugin::manifest::format_shortcut_target(plugin_id, resolved_page_id.as_deref());
    let win_key = crate::plugin::manifest::format_shortcut_target_with_mode(
        plugin_id,
        resolved_page_id.as_deref(),
        Some("window"),
    );
    let main_key = crate::plugin::manifest::format_shortcut_target_with_mode(
        plugin_id,
        resolved_page_id.as_deref(),
        Some("main"),
    );
    for k in [plain_key, win_key, main_key] {
        if k != target_key && !legacy_keys.contains(&k) {
            legacy_keys.push(k);
        }
    }
    if is_default_page {
        for k in [
            plugin_id.to_string(),
            crate::plugin::manifest::format_shortcut_target_with_mode(plugin_id, None, Some("main")),
            crate::plugin::manifest::format_shortcut_target_with_mode(plugin_id, None, Some("window")),
        ] {
            if k != target_key && !legacy_keys.contains(&k) {
                legacy_keys.push(k);
            }
        }
    }

    #[cfg(desktop)]
    {
        use tauri::Emitter;
        use tauri_plugin_global_shortcut::GlobalShortcutExt;

        let normalized = match hotkey.map(str::trim).filter(|s| !s.is_empty()) {
            Some(raw) => Some(crate::hotkey::parse_hotkey(raw)?),
            None => None,
        };

        let prev_cfg = {
            let cfg = state.config.lock().map_err(|_| LukitError::StateLock)?;
            if let Some((_, ref canonical)) = normalized {
                let mut check_cfg = cfg.clone();
                for lk in &legacy_keys {
                    check_cfg.plugin_shortcuts.remove(lk);
                }
                check_shortcut_conflict(&check_cfg, Some(&target_key), canonical)?;
            }
            cfg.clone()
        };

        let mut next_cfg = prev_cfg.clone();
        for lk in &legacy_keys {
            next_cfg.plugin_shortcuts.remove(lk);
        }
        if let Some((sc, canonical)) = normalized {
            next_cfg
                .plugin_shortcuts
                .insert(target_key.clone(), canonical.clone());
            // 先试注册目标快捷键确保未被外部应用占用
            let _ = app.global_shortcut().unregister_all();
            if let Err(err) = app.global_shortcut().register(sc) {
                let _ = reregister_all_shortcuts(app, &prev_cfg);
                return Err(LukitError::InvalidHotkey(format!(
                    "注册插件快捷键 {canonical} 失败（可能已被其他程序占用）: {err}"
                )));
            }
            let _ = reregister_all_shortcuts(app, &next_cfg);
        } else {
            next_cfg.plugin_shortcuts.remove(&target_key);
            let _ = reregister_all_shortcuts(app, &next_cfg);
        }

        let updated = {
            let mut cfg = state.config.lock().map_err(|_| LukitError::StateLock)?;
            cfg.plugin_shortcuts = next_cfg.plugin_shortcuts;
            save_config(&state.paths, &cfg)?;
            cfg.clone()
        };
        let _ = app.emit("lukit:config-updated", &updated);
        Ok((updated, target_key))
    }

    #[cfg(not(desktop))]
    {
        let _ = (target_key, hotkey, app, state);
        Err(LukitError::InvalidHotkey("当前平台不支持全局快捷键".to_string()))
    }
}

#[tauri::command]
pub fn set_plugin_shortcut(
    plugin_id: String,
    feature_code: Option<String>,
    open_mode: Option<String>,
    hotkey: Option<String>,
    app: AppHandle,
    state: State<'_, AppState>,
) -> LukitResult<LukitConfig> {
    use std::sync::atomic::Ordering;
    state.hotkey_recording_gen.fetch_add(1, Ordering::SeqCst);
    let was_paused = state.hotkey_shortcuts_paused.swap(false, Ordering::SeqCst);
    match bind_plugin_shortcut_internal(
        &app,
        &state,
        &plugin_id,
        feature_code.as_deref(),
        open_mode.as_deref(),
        hotkey.as_deref(),
    ) {
        Ok((updated, _)) => Ok(updated),
        Err(err) => {
            #[cfg(desktop)]
            if was_paused {
                if let Ok(cfg) = state.config.lock() {
                    let _ = reregister_all_shortcuts(&app, &cfg);
                }
            }
            #[cfg(not(desktop))]
            let _ = was_paused;
            Err(err)
        }
    }
}

#[tauri::command]
pub fn open_plugin_settings_page(
    plugin_id: String,
    state: State<'_, AppState>,
) -> LukitResult<PluginSession> {
    validate_plugin_id(&plugin_id)?;
    let manifest = crate::plugin::cache::get_enabled_manifest_cached(&state.paths, &plugin_id)?;
    let settings_entry = manifest
        .settings_entry
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            LukitError::InvalidPluginAction(format!("插件 {} 未提供自定义设置页面", manifest.name))
        })?;
    if settings_entry.contains("..") || settings_entry.starts_with('/') || settings_entry.starts_with('\\') {
        return Err(LukitError::InvalidPluginAction(
            "插件设置页面入口路径不合法".to_string(),
        ));
    }
    let entry_path = state.paths.plugin_dir(&plugin_id).join(settings_entry);
    if !entry_path.is_file() {
        return Err(LukitError::InvalidPluginAction(format!(
            "未找到插件设置页面文件：{settings_entry}"
        )));
    }
    let icon_url = crate::plugin::manifest::resolve_plugin_icon_url(&state.paths, &manifest);
    Ok(PluginSession {
        plugin_id: manifest.id.clone(),
        feature_code: "__settings__".to_string(),
        name: format!("{} · 设置", manifest.name),
        version: manifest.version.clone(),
        entry_url: build_plugin_entry_url(&manifest.id, settings_entry),
        icon_url,
        permissions: manifest.permissions.clone(),
    })
}

#[tauri::command]
pub async fn test_webdav_connection(webdav: WebDavConfig) -> LukitResult<String> {
    sync::test_webdav_connection(&webdav).await
}

#[tauri::command]
pub async fn webdav_sync_push(state: State<'_, AppState>) -> LukitResult<SyncReport> {
    let (paths, cfg) = {
        let guard = state.config.lock().map_err(|_| LukitError::StateLock)?;
        (state.paths.clone(), guard.clone())
    };

    let report = sync::push_sync_bundle(&paths, &cfg, true).await?;

    if let Ok(mut guard) = state.config.lock() {
        guard.webdav.last_sync_at = Some(report.synced_at);
        guard.webdav.last_sync_hash = Some(report.content_hash.clone());
        if report.etag.is_some() {
            guard.webdav.last_sync_etag = report.etag.clone();
        }
        let _ = save_config(&state.paths, &guard);
    }

    Ok(report)
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PullSyncResponse {
    pub config: LukitConfig,
    pub report: SyncReport,
}

/// 同步落盘后统一刷新插件索引，并在全局快捷键或插件快捷键变更时重新注册
fn apply_synced_runtime_changes(
    app: &AppHandle,
    state: &AppState,
    prev_cfg: &LukitConfig,
    next_cfg: &LukitConfig,
) {
    let _ = hot_reload_plugins(app, state);
    if let Ok(mut engine) = state.search_engine.lock() {
        engine.merge_custom_apps(&next_cfg.custom_apps);
        engine.set_custom_regex_rules(&next_cfg.custom_regex_rules);
    }
    #[cfg(desktop)]
    {
        if next_cfg.shortcut != prev_cfg.shortcut
            || next_cfg.plugin_shortcuts != prev_cfg.plugin_shortcuts
        {
            let _ = reregister_all_shortcuts(app, next_cfg);
        }
    }
}

#[tauri::command]
pub async fn webdav_sync_merge(
    app: AppHandle,
    state: State<'_, AppState>,
) -> LukitResult<PullSyncResponse> {
    let (paths, current_cfg) = {
        let guard = state.config.lock().map_err(|_| LukitError::StateLock)?;
        (state.paths.clone(), guard.clone())
    };

    let (merged, report) = sync::smart_sync_bundle(&paths, &current_cfg).await?;

    {
        let mut guard = state.config.lock().map_err(|_| LukitError::StateLock)?;
        *guard = merged.clone();
    }

    if report.local_updated || !report.auto_installed_plugins.is_empty() {
        apply_synced_runtime_changes(&app, &state, &current_cfg, &merged);
    }

    Ok(PullSyncResponse {
        config: merged,
        report,
    })
}

#[tauri::command]
pub async fn webdav_sync_pull(
    app: AppHandle,
    state: State<'_, AppState>,
) -> LukitResult<PullSyncResponse> {
    let (paths, current_cfg) = {
        let guard = state.config.lock().map_err(|_| LukitError::StateLock)?;
        (state.paths.clone(), guard.clone())
    };

    let (merged, report) = sync::pull_sync_bundle(&paths, &current_cfg).await?;

    {
        let mut guard = state.config.lock().map_err(|_| LukitError::StateLock)?;
        *guard = merged.clone();
    }

    apply_synced_runtime_changes(&app, &state, &current_cfg, &merged);

    Ok(PullSyncResponse {
        config: merged,
        report,
    })
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncEncryptionStatus {
    pub configured: bool,
    pub key_file: String,
    pub max_plugin_sync_kb: usize,
}

#[tauri::command]
pub fn get_sync_encryption_status(state: State<'_, AppState>) -> LukitResult<SyncEncryptionStatus> {
    let max_kb = state
        .config
        .lock()
        .map(|c| c.webdav.max_plugin_sync_kb)
        .unwrap_or(sync::DEFAULT_MAX_PLUGIN_SYNC_KB);
    Ok(SyncEncryptionStatus {
        configured: has_master_passphrase(&state.paths),
        key_file: state.paths.sync_key_path().to_string_lossy().to_string(),
        max_plugin_sync_kb: max_kb,
    })
}

#[tauri::command]
pub fn set_sync_encryption_key(
    passphrase: String,
    state: State<'_, AppState>,
) -> LukitResult<bool> {
    set_master_passphrase(&state.paths, &passphrase)?;
    Ok(has_master_passphrase(&state.paths))
}

#[tauri::command]
pub fn encrypt_sync_secret(
    plaintext: String,
    state: State<'_, AppState>,
) -> LukitResult<String> {
    encrypt_secret(&state.paths, &plaintext)
}

#[tauri::command]
pub fn decrypt_sync_secret(
    ciphertext: String,
    state: State<'_, AppState>,
) -> LukitResult<String> {
    decrypt_secret(&state.paths, &ciphertext)
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginSettingsPayload {
    pub schema: Vec<crate::plugin::manifest::PluginSettingField>,
    pub values: serde_json::Map<String, Value>,
    pub secret_previews: serde_json::Map<String, Value>,
}

#[tauri::command]
pub fn get_plugin_settings(
    plugin_id: String,
    state: State<'_, AppState>,
) -> LukitResult<PluginSettingsPayload> {
    validate_plugin_id(&plugin_id)?;
    let manifest_path = state.paths.plugin_dir(&plugin_id).join("manifest.json");
    let raw = fs::read_to_string(&manifest_path)
        .map_err(|_| LukitError::PluginNotEnabled(plugin_id.clone()))?;
    let manifest: PluginManifest = serde_json::from_str(&raw)?;

    let local_data: serde_json::Map<String, Value> = fs::read_to_string(
        state.paths.plugin_dir(&plugin_id).join("data.json"),
    )
    .ok()
    .and_then(|s| serde_json::from_str::<Value>(&s).ok())
    .and_then(|v| v.as_object().cloned())
    .unwrap_or_default();

    let sync_data: serde_json::Map<String, Value> =
        sync::read_plugin_sync_data(&state.paths, &plugin_id)
            .ok()
            .and_then(|v| v.as_object().cloned())
            .unwrap_or_default();

    let secret_meta = secrets::list_plugin_secrets(&state.paths, &plugin_id)?;
    let mut secret_previews = serde_json::Map::new();
    for m in secret_meta {
        secret_previews.insert(m.key, Value::String(m.masked_preview));
    }

    let mut values = serde_json::Map::new();
    for field in &manifest.settings_schema {
        if field.secret {
            // 凭证字段永不向设置 UI 回传明文，仅返回脱敏摘要于 secret_previews
            continue;
        }
        let val = if field.sync {
            sync_data.get(&field.key).cloned()
        } else {
            local_data.get(&field.key).cloned()
        }
        .or_else(|| field.default_value.clone())
        .unwrap_or(Value::Null);
        values.insert(field.key.clone(), val);
    }

    Ok(PluginSettingsPayload {
        schema: manifest.settings_schema,
        values,
        secret_previews,
    })
}

#[tauri::command]
pub fn save_plugin_settings(
    plugin_id: String,
    values: serde_json::Map<String, Value>,
    state: State<'_, AppState>,
) -> LukitResult<PluginSettingsPayload> {
    validate_plugin_id(&plugin_id)?;
    let manifest_path = state.paths.plugin_dir(&plugin_id).join("manifest.json");
    let raw = fs::read_to_string(&manifest_path)
        .map_err(|_| LukitError::PluginNotEnabled(plugin_id.clone()))?;
    let manifest: PluginManifest = serde_json::from_str(&raw)?;

    let local_path = state.paths.plugin_dir(&plugin_id).join("data.json");
    let mut local_data: serde_json::Map<String, Value> = fs::read_to_string(&local_path)
        .ok()
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .and_then(|v| v.as_object().cloned())
        .unwrap_or_default();

    let mut sync_data: serde_json::Map<String, Value> =
        sync::read_plugin_sync_data(&state.paths, &plugin_id)
            .ok()
            .and_then(|v| v.as_object().cloned())
            .unwrap_or_default();

    let mut touched_local = false;
    let mut touched_sync = false;

    for field in &manifest.settings_schema {
        let Some(v) = values.get(&field.key) else {
            continue;
        };
        if field.secret {
            // 仅当用户输入了非空新凭证时更新加密托管库
            if let Some(plain) = v.as_str().map(str::trim).filter(|s| !s.is_empty()) {
                secrets::set_plugin_secret(
                    &state.paths,
                    &plugin_id,
                    &field.key,
                    Some(&field.label),
                    plain,
                )?;
            }
        } else if field.sync {
            sync_data.insert(field.key.clone(), v.clone());
            touched_sync = true;
        } else {
            local_data.insert(field.key.clone(), v.clone());
            touched_local = true;
        }
    }

    if touched_local {
        write_json_atomic(&local_path, &Value::Object(local_data))?;
    }
    if touched_sync {
        let cfg = load_config(&state.paths);
        let max_bytes = sync::max_plugin_sync_bytes(&cfg);
        sync::write_plugin_sync_data(&state.paths, &plugin_id, &Value::Object(sync_data), max_bytes)?;
    }

    get_plugin_settings(plugin_id, state)
}

#[tauri::command]
pub fn set_plugin_secret_from_host(
    plugin_id: String,
    key: String,
    label: Option<String>,
    plaintext: String,
    state: State<'_, AppState>,
) -> LukitResult<SecretMetadata> {
    secrets::set_plugin_secret(&state.paths, &plugin_id, &key, label.as_deref(), &plaintext)
}

#[tauri::command]
pub fn list_plugin_secrets_meta(
    plugin_id: String,
    state: State<'_, AppState>,
) -> LukitResult<Vec<SecretMetadata>> {
    secrets::list_plugin_secrets(&state.paths, &plugin_id)
}

#[tauri::command]
pub fn delete_plugin_secret_from_host(
    plugin_id: String,
    key: String,
    state: State<'_, AppState>,
) -> LukitResult<bool> {
    secrets::delete_plugin_secret(&state.paths, &plugin_id, &key)
}

#[tauri::command]
pub fn get_autostart_status() -> bool {
    crate::autostart::is_autostart_enabled()
}

#[tauri::command]
pub fn set_autostart(
    enabled: bool,
    state: State<'_, AppState>,
) -> LukitResult<LukitConfig> {
    let actual = crate::autostart::set_autostart_enabled(enabled)?;
    let mut cfg = state.config.lock().map_err(|_| LukitError::StateLock)?;
    cfg.launch_at_login = actual;
    save_config(&state.paths, &cfg)?;
    Ok(cfg.clone())
}

const APP_REPO_URL: &str = "https://github.com/taolito/lukit";
const APP_RELEASES_URL: &str = "https://github.com/taolito/lukit/releases";
const APP_ISSUES_URL: &str = "https://github.com/taolito/lukit/issues";
const APP_LATEST_RELEASE_API: &str = "https://api.github.com/repos/taolito/lukit/releases/latest";

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppInfo {
    pub name: String,
    pub version: String,
    pub os: String,
    pub arch: String,
    pub repo_url: String,
    pub releases_url: String,
    pub issues_url: String,
    pub license: String,
    pub data_dir: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateCheckResult {
    pub current_version: String,
    pub latest_version: Option<String>,
    pub has_update: bool,
    pub release_name: Option<String>,
    pub release_notes: Option<String>,
    pub release_url: String,
    pub published_at: Option<String>,
    pub message: String,
}

#[derive(Debug, serde::Deserialize)]
struct GithubLatestRelease {
    tag_name: String,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    body: Option<String>,
    #[serde(default)]
    html_url: Option<String>,
    #[serde(default)]
    published_at: Option<String>,
}

fn parse_semver_tuple(raw: &str) -> Option<(u64, u64, u64)> {
    let clean = raw
        .trim()
        .trim_start_matches('v')
        .trim_start_matches('V')
        .split(['-', '+'])
        .next()?
        .trim();
    let mut parts = clean.split('.');
    let major = parts.next()?.parse::<u64>().ok()?;
    let minor = parts.next().unwrap_or("0").parse::<u64>().ok()?;
    let patch = parts.next().unwrap_or("0").parse::<u64>().ok()?;
    Some((major, minor, patch))
}

fn is_newer_semver(current: &str, candidate: &str) -> bool {
    match (parse_semver_tuple(current), parse_semver_tuple(candidate)) {
        (Some(cur), Some(cand)) => cand > cur,
        _ => candidate.trim().trim_start_matches(['v', 'V'])
            != current.trim().trim_start_matches(['v', 'V']),
    }
}

#[tauri::command]
pub fn get_app_info(state: State<'_, AppState>) -> AppInfo {
    AppInfo {
        name: "Lukit".to_string(),
        version: env!("CARGO_PKG_VERSION").to_string(),
        os: std::env::consts::OS.to_string(),
        arch: std::env::consts::ARCH.to_string(),
        repo_url: APP_REPO_URL.to_string(),
        releases_url: APP_RELEASES_URL.to_string(),
        issues_url: APP_ISSUES_URL.to_string(),
        license: "MIT".to_string(),
        data_dir: state.paths.root.display().to_string(),
    }
}

#[tauri::command]
pub async fn check_app_update() -> LukitResult<UpdateCheckResult> {
    let current = env!("CARGO_PKG_VERSION").to_string();
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(12))
        .user_agent(format!("Lukit/{current}"))
        .build()
        .map_err(LukitError::Network)?;

    let resp = client
        .get(APP_LATEST_RELEASE_API)
        .header("Accept", "application/vnd.github+json")
        .send()
        .await
        .map_err(|e| LukitError::SyncError(format!("检查更新失败，无法连接 GitHub：{e}")))?;

    let status = resp.status();
    if status.as_u16() == 404 {
        return Ok(UpdateCheckResult {
            current_version: current,
            latest_version: None,
            has_update: false,
            release_name: None,
            release_notes: None,
            release_url: APP_RELEASES_URL.to_string(),
            published_at: None,
            message: "仓库暂未发布正式 Release，当前已是最新开发版本".to_string(),
        });
    }
    if !status.is_success() {
        return Err(LukitError::SyncError(format!(
            "检查更新失败（GitHub 返回 HTTP {}）",
            status.as_u16()
        )));
    }

    let release: GithubLatestRelease = resp
        .json()
        .await
        .map_err(|e| LukitError::SyncError(format!("解析版本信息失败：{e}")))?;
    let latest_clean = release
        .tag_name
        .trim()
        .trim_start_matches(['v', 'V'])
        .to_string();
    let has_update = is_newer_semver(&current, &latest_clean);
    let release_url = release
        .html_url
        .filter(|u| !u.trim().is_empty())
        .unwrap_or_else(|| APP_RELEASES_URL.to_string());
    let message = if has_update {
        format!("发现新版本 v{latest_clean}（当前 v{current}）")
    } else {
        format!("当前已是最新版本（v{current}）")
    };

    Ok(UpdateCheckResult {
        current_version: current,
        latest_version: Some(latest_clean),
        has_update,
        release_name: release.name,
        release_notes: release.body.map(|b| b.chars().take(600).collect()),
        release_url,
        published_at: release.published_at,
        message,
    })
}

#[tauri::command]
pub fn open_external_url(url: String) -> LukitResult<()> {
    let safe_url = crate::plugin::gateway::validate_external_url(&url)?;
    crate::plugin::gateway::open_external_url(&safe_url)
}

#[tauri::command]
pub fn open_data_dir(state: State<'_, AppState>) -> LukitResult<()> {
    let dir = &state.paths.root;
    std::fs::create_dir_all(dir)?;
    #[cfg(target_os = "windows")]
    {
        std::process::Command::new("explorer")
            .arg(dir)
            .spawn()?;
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .arg(dir)
            .spawn()?;
    }
    #[cfg(target_os = "linux")]
    {
        std::process::Command::new("xdg-open")
            .arg(dir)
            .spawn()?;
    }
    Ok(())
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalImportResult {
    pub canceled: bool,
    pub upgraded: bool,
    pub plugin: Option<InstalledPluginSummary>,
}

#[tauri::command]
pub async fn import_local_plugin_package(
    app: AppHandle,
    state: State<'_, AppState>,
) -> LukitResult<LocalImportResult> {
    let picked = tauri::async_runtime::spawn_blocking(|| {
        let filters = vec![crate::plugin::gateway::FileDialogFilter {
            name: "Lukit 插件包 (*.zip)".to_string(),
            extensions: vec!["zip".to_string()],
        }];
        crate::plugin::gateway::pick_open_file(Some("选择 Lukit 本地插件包 (.zip)"), &filters)
    })
    .await
    .map_err(|e| LukitError::InvalidPluginAction(format!("打开文件选择器失败：{e}")))??;

    let Some(zip_path) = picked else {
        return Ok(LocalImportResult {
            canceled: true,
            upgraded: false,
            plugin: None,
        });
    };

    let meta = std::fs::metadata(&zip_path)?;
    if meta.len() > 50 * 1024 * 1024 {
        return Err(LukitError::InvalidPluginPackage(
            "本地插件包体积超出 50 MB 上限".to_string(),
        ));
    }

    let bytes = std::fs::read(&zip_path)?;
    let paths = state.paths.clone();
    let (manifest, upgraded) =
        crate::store::install_local_plugin_from_zip_bytes(&paths, &bytes)?;

    let mut enabled = load_enabled_plugins(&paths)?;
    if !enabled.iter().any(|id| id == &manifest.id) {
        enabled.push(manifest.id.clone());
        save_enabled_plugins(&paths, &enabled)?;
    }

    hot_reload_plugins(&app, &state)?;
    window::invalidate_plugin_runtime(&app, &manifest.id);

    let shortcuts = state
        .config
        .lock()
        .map(|c| c.plugin_shortcuts.clone())
        .unwrap_or_default();

    Ok(LocalImportResult {
        canceled: false,
        upgraded,
        plugin: Some(build_installed_summary(manifest, true, &shortcuts)),
    })
}

/// 判断当前时刻是否到达定时同步触发条件
pub fn is_auto_sync_due(webdav: &WebDavConfig, now_unix_secs: u64) -> bool {
    if !webdav.enabled || !webdav.auto_sync_enabled {
        return false;
    }
    if webdav.protocol != "webdav" || webdav.url.trim().is_empty() {
        return false;
    }
    let interval_secs = webdav.auto_sync_interval_minutes.clamp(5, 1440) * 60;
    let last = webdav.last_sync_at.unwrap_or(0);
    now_unix_secs.saturating_sub(last) >= interval_secs
}

fn apply_background_smart_sync(
    app: &AppHandle,
    paths: &LukitPaths,
    current_cfg: &LukitConfig,
) -> LukitResult<SyncReport> {
    use tauri::Emitter;
    let (merged, report) =
        tauri::async_runtime::block_on(sync::smart_sync_bundle(paths, current_cfg))?;

    let state = app.state::<AppState>();
    if let Ok(mut guard) = state.config.lock() {
        *guard = merged.clone();
    }

    if report.local_updated || !report.auto_installed_plugins.is_empty() {
        apply_synced_runtime_changes(app, &state, current_cfg, &merged);
    }

    if !report.skipped {
        let _ = app.emit("lukit:auto-sync-completed", &merged);
        if !report.auto_installed_plugins.is_empty() {
            let msg = format!(
                "已同步云端配置并自动补装插件：{}",
                report.auto_installed_plugins.join("、")
            );
            let _ = app.emit("lukit:sync-notice", &msg);
        } else if report.local_updated {
            let _ = app.emit("lukit:sync-notice", "已从云端合并最新配置");
        }
    }

    Ok(report)
}

/// 后台同步调度器：启动时自动检查拉取/合并，并按设定间隔执行双向智能合并同步（含失败指数退避）
pub fn spawn_background_auto_sync(app: AppHandle) {
    std::thread::spawn(move || {
        const BACKOFF_SECS: [u64; 4] = [120, 300, 900, 1800];
        let mut consecutive_failures: usize = 0;
        let mut next_retry_at: u64 = 0;
        let mut last_endpoint = String::new();

        // 启动后延迟 2 秒自动检查云端配置并执行字段级合并与缺失插件补装
        std::thread::sleep(std::time::Duration::from_secs(2));
        let startup_snapshot = {
            let state = app.state::<AppState>();
            state.config.lock().ok().and_then(|guard| {
                if guard.webdav.enabled
                    && guard.webdav.protocol == "webdav"
                    && !guard.webdav.url.trim().is_empty()
                {
                    last_endpoint = guard.webdav.url.clone();
                    Some((state.paths.clone(), guard.clone()))
                } else {
                    None
                }
            })
        };
        if let Some((paths, cfg)) = startup_snapshot {
            if let Err(err) = apply_background_smart_sync(&app, &paths, &cfg) {
                eprintln!("[lukit] startup auto-sync check failed: {err}");
            }
        }

        loop {
            std::thread::sleep(std::time::Duration::from_secs(60));
            let now_secs = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0);

            let snapshot = {
                let state = app.state::<AppState>();
                let Ok(guard) = state.config.lock() else {
                    continue;
                };
                if guard.webdav.url != last_endpoint {
                    last_endpoint = guard.webdav.url.clone();
                    consecutive_failures = 0;
                    next_retry_at = 0;
                }
                if now_secs < next_retry_at || !is_auto_sync_due(&guard.webdav, now_secs) {
                    continue;
                }
                (state.paths.clone(), guard.clone())
            };

            let (paths, cfg) = snapshot;
            match apply_background_smart_sync(&app, &paths, &cfg) {
                Ok(_) => {
                    consecutive_failures = 0;
                    next_retry_at = 0;
                }
                Err(err) => {
                    let delay = BACKOFF_SECS[consecutive_failures.min(BACKOFF_SECS.len() - 1)];
                    consecutive_failures = consecutive_failures.saturating_add(1);
                    next_retry_at = now_secs.saturating_add(delay);
                    eprintln!("[lukit] background auto-sync failed (retry in {delay}s): {err}");
                }
            }
        }
    });
}

#[cfg(test)]
mod auto_sync_tests {
    use super::*;
    use crate::plugin::manifest::{
        format_shortcut_target, format_shortcut_target_with_mode, parse_shortcut_target_full,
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
}
