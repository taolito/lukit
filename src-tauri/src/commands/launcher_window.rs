use serde_json::Value;
use tauri::{AppHandle, Manager, State};

use crate::error::{LukitError, LukitResult};
use crate::plugin::gateway::dispatch_plugin_action_async;
use crate::scanner;
use crate::window;

use super::{require_main_window, resolve_authorized_plugin_caller, AppState};

#[tauri::command]
pub async fn plugin_invoke(
    plugin_id: String,
    action: String,
    payload: Value,
    window: tauri::WebviewWindow,
    app: AppHandle,
    state: State<'_, AppState>,
) -> LukitResult<Value> {
    let owner = window::resolve_plugin_window_owner(window.label());
    let authorized_plugin_id =
        resolve_authorized_plugin_caller(window.label(), &plugin_id, owner.as_deref())?;
    // 纵深防御：独立插件窗口调用 plugin_invoke 时必须仍停留在自身插件源，杜绝外站跳出后借权
    if window.label() != window::MAIN_WINDOW_LABEL {
        let on_own_origin = window
            .url()
            .ok()
            .map(|u| crate::plugin::protocol::is_plugin_origin_url(u.as_str(), &authorized_plugin_id))
            .unwrap_or(false);
        if !on_own_origin {
            return Err(LukitError::PermissionDenied {
                plugin_id: authorized_plugin_id,
                permission: "plugin.invoke(foreign-origin)".to_string(),
            });
        }
    }
    let paths = state.paths.clone();
    let history = state.clipboard_history.clone();
    dispatch_plugin_action_async(
        &app,
        &paths,
        &history,
        &authorized_plugin_id,
        window.label(),
        &action,
        payload,
    )
    .await
}

/// 主窗口卸载内嵌插件 iframe 时主动取消其主窗活跃流，并在无存活独立窗时回收目录监听、媒体作用域与截屏帧
#[tauri::command]
pub fn cleanup_plugin_embedded_session(
    plugin_id: String,
    window: tauri::WebviewWindow,
    app: AppHandle,
) -> LukitResult<usize> {
    require_main_window(&window, "cleanup_plugin_embedded_session")?;
    crate::plugin::manifest::validate_plugin_id(&plugin_id)?;
    let cancelled = crate::plugin::gateway::stream::cancel_plugin_window_streams(
        &plugin_id,
        window::MAIN_WINDOW_LABEL,
    );
    let remaining_windows = window::list_plugin_windows(&app, &plugin_id)
        .map(|list| list.len())
        .unwrap_or(0);
    if remaining_windows == 0 {
        crate::plugin::gateway::media_scope::clear_plugin_media_scope(&plugin_id);
        let _ = crate::plugin::capture_frames::release_capture_frame(&plugin_id, None);
    }
    Ok(cancelled)
}

#[tauri::command]
pub fn set_main_window_pinned(
    window: tauri::WebviewWindow,
    app: AppHandle,
    pinned: bool,
) -> LukitResult<bool> {
    require_main_window(&window, "set_main_window_pinned")?;
    crate::window::set_main_window_pinned(pinned);
    if pinned {
        if let Some(main_win) = app.get_webview_window(window::MAIN_WINDOW_LABEL) {
            let _ = main_win.set_always_on_top(true);
        }
    }
    Ok(crate::window::is_main_window_pinned())
}

#[tauri::command]
pub fn get_main_window_pinned(window: tauri::WebviewWindow) -> LukitResult<bool> {
    require_main_window(&window, "get_main_window_pinned")?;
    Ok(crate::window::is_main_window_pinned())
}

#[tauri::command]
pub fn unpin_main_window(window: tauri::WebviewWindow) -> LukitResult<bool> {
    require_main_window(&window, "unpin_main_window")?;
    Ok(crate::window::take_main_window_pinned())
}

#[tauri::command]
pub fn hide_window(
    window: tauri::WebviewWindow,
    app: AppHandle,
    from_blur: Option<bool>,
) -> LukitResult<()> {
    require_main_window(&window, "hide_window")?;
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
pub async fn get_app_icon(
    exec: String,
    window: tauri::WebviewWindow,
    state: State<'_, AppState>,
) -> LukitResult<Option<String>> {
    require_main_window(&window, "get_app_icon")?;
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
    window: tauri::WebviewWindow,
    state: State<'_, AppState>,
) -> LukitResult<std::collections::HashMap<String, Option<String>>> {
    require_main_window(&window, "get_app_icons_batch")?;
    let icon_cache_dir = state.paths.cache_dir.join("icons");
    let map = tauri::async_runtime::spawn_blocking(move || {
        scanner::icon::extract_app_icons_batch(&execs, &icon_cache_dir)
    })
    .await
    .unwrap_or_default();
    Ok(map)
}

#[tauri::command]
pub fn resize_window(
    height: f64,
    window: tauri::WebviewWindow,
    app: AppHandle,
) -> LukitResult<()> {
    require_main_window(&window, "resize_window")?;
    if let Some(win) = app.get_webview_window("main") {
        crate::window::set_main_window_visible_height(&win, height);
    }
    Ok(())
}

#[tauri::command]
pub fn get_main_window_metrics(
    window: tauri::WebviewWindow,
) -> LukitResult<crate::window::MainWindowMetrics> {
    require_main_window(&window, "get_main_window_metrics")?;
    Ok(crate::window::current_main_window_metrics())
}
