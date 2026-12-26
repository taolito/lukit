use serde::Serialize;
use serde_json::Value;
use tauri::{AppHandle, Manager, State};

use crate::clipboard_history::ClipboardAttachment;
use crate::config::{record_recent_id, save_config, LukitConfig};
use crate::error::{LukitError, LukitResult};
use crate::plugin::gateway::dispatch_plugin_action_async;
use crate::scanner;
use crate::search::engine::{SearchAttachmentContext, SearchOptions, SearchResult, SearchableTarget};
use crate::window;

use super::{
    manifest_allows_standalone_window, resolve_plugin_session, run_app_scan_now,
    schedule_frecency_cache_flush, AppState, ExecuteResponse, IndexStats,
};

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

    if item.id == "cmd:task-manager" {
        return Ok(ExecuteResponse {
            item_id: item.id,
            message: "已打开任务管理".to_string(),
            should_hide: false,
            open_view: Some("task-manager".to_string()),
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
                            let _ = window::hide_launcher_and_exit_plugin(&app);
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
                        let _ = win.emit_to(
                            win.label(),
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
pub fn set_main_window_pinned(app: AppHandle, pinned: bool) -> bool {
    crate::window::set_main_window_pinned(pinned);
    if pinned {
        if let Some(main_win) = app.get_webview_window(window::MAIN_WINDOW_LABEL) {
            let _ = main_win.set_always_on_top(true);
        }
    }
    crate::window::is_main_window_pinned()
}

#[tauri::command]
pub fn get_main_window_pinned() -> bool {
    crate::window::is_main_window_pinned()
}

#[tauri::command]
pub fn unpin_main_window() -> bool {
    crate::window::take_main_window_pinned()
}

#[tauri::command]
pub fn hide_window(app: AppHandle, from_blur: Option<bool>) -> LukitResult<()> {
    if from_blur.unwrap_or(false) {
        if window::is_main_window_pinned()
            || window::is_modal_dialog_active()
            || window::is_within_show_grace_period()
        {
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
pub fn get_main_window_metrics() -> crate::window::MainWindowMetrics {
    crate::window::current_main_window_metrics()
}
