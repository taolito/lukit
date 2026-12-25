use serde_json::{json, Value};
use tauri::{AppHandle, Manager};

use crate::error::{LukitError, LukitResult};
use crate::paths::LukitPaths;
use crate::window;

use super::super::system_io::{
    get_fullscreen_state, get_taskbar_appearance, get_taskbar_rect,
};
use super::super::{load_enabled_manifest, verify_plugin_permission};

pub(super) async fn handle(
    app: &AppHandle,
    paths: &LukitPaths,
    plugin_id: &str,
    action: &str,
    payload: Value,
) -> LukitResult<Value> {
    match action {
        "shortcuts.list" => {
            load_enabled_manifest(paths, plugin_id)?;
            let state = app.state::<crate::commands::AppState>();
            let cfg = state.config.lock().map_err(|_| LukitError::StateLock)?;
            let mut items = Vec::new();
            for (target_key, hotkey) in &cfg.plugin_shortcuts {
                let (pid, fc, open_mode) =
                    crate::plugin::manifest::parse_shortcut_target_full(target_key);
                if pid == plugin_id {
                    items.push(json!({
                        "targetKey": target_key,
                        "featureCode": fc,
                        "openMode": open_mode,
                        "hotkey": hotkey,
                    }));
                }
            }
            items.sort_by(|a, b| {
                a.get("targetKey")
                    .and_then(|v| v.as_str())
                    .cmp(&b.get("targetKey").and_then(|v| v.as_str()))
            });
            Ok(json!({ "items": items }))
        }
        "shortcuts.bind" => {
            load_enabled_manifest(paths, plugin_id)?;
            let hotkey = payload
                .get("hotkey")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| {
                    LukitError::InvalidPluginAction("shortcuts.bind 需要提供非空的 hotkey".to_string())
                })?;
            let feature_code = payload
                .get("featureCode")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let open_mode = payload
                .get("openMode")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let state = app.state::<crate::commands::AppState>();
            let (updated, target_key) = crate::commands::bind_plugin_shortcut_internal(
                app,
                &state,
                plugin_id,
                feature_code,
                open_mode,
                Some(hotkey),
            )?;
            let canonical = updated
                .plugin_shortcuts
                .get(&target_key)
                .cloned()
                .unwrap_or_else(|| hotkey.to_string());
            Ok(json!({
                "ok": true,
                "targetKey": target_key,
                "featureCode": feature_code,
                "openMode": crate::plugin::manifest::normalize_shortcut_open_mode(open_mode),
                "hotkey": canonical,
            }))
        }
        "shortcuts.unbind" => {
            load_enabled_manifest(paths, plugin_id)?;
            let (feature_code, open_mode) = if let Some(raw_target) = payload
                .get("targetKey")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                let (pid, fc, mode) =
                    crate::plugin::manifest::parse_shortcut_target_full(raw_target);
                if pid != plugin_id {
                    return Err(LukitError::PermissionDenied {
                        plugin_id: plugin_id.to_string(),
                        permission: "shortcuts.unbind(cross-plugin)".to_string(),
                    });
                }
                (fc.map(str::to_string), mode.map(str::to_string))
            } else {
                (
                    payload
                        .get("featureCode")
                        .and_then(|v| v.as_str())
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string),
                    payload
                        .get("openMode")
                        .and_then(|v| v.as_str())
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string),
                )
            };
            let state = app.state::<crate::commands::AppState>();
            let (_, target_key) = crate::commands::bind_plugin_shortcut_internal(
                app,
                &state,
                plugin_id,
                feature_code.as_deref(),
                open_mode.as_deref(),
                None,
            )?;
            Ok(json!({
                "ok": true,
                "targetKey": target_key,
            }))
        }
        "screen.listDisplays" => {
            load_enabled_manifest(paths, plugin_id)?;
            let snapshot = window::list_displays_snapshot(app);
            let cursor_val = snapshot
                .cursor
                .map(|(x, y)| json!({ "x": x, "y": y }))
                .unwrap_or(Value::Null);
            Ok(json!({
                "cursor": cursor_val,
                "cursorDisplayId": snapshot.cursor_display_id,
                "virtualBounds": snapshot.virtual_bounds,
                "displays": snapshot.displays,
            }))
        }
        "screen.getTaskbarRect" => {
            load_enabled_manifest(paths, plugin_id)?;
            let info = tauri::async_runtime::spawn_blocking(get_taskbar_rect)
                .await
                .map_err(|e| LukitError::InvalidPluginAction(format!("任务栏探测任务异常：{e}")))?;
            Ok(serde_json::to_value(info)?)
        }
        "system.getFullscreenState" => {
            load_enabled_manifest(paths, plugin_id)?;
            let info = tauri::async_runtime::spawn_blocking(get_fullscreen_state)
                .await
                .map_err(|e| LukitError::InvalidPluginAction(format!("全屏状态探测异常：{e}")))?;
            Ok(serde_json::to_value(info)?)
        }
        "system.getTaskbarAppearance" => {
            load_enabled_manifest(paths, plugin_id)?;
            let info = tauri::async_runtime::spawn_blocking(get_taskbar_appearance)
                .await
                .map_err(|e| LukitError::InvalidPluginAction(format!("任务栏外观探测异常：{e}")))?;
            Ok(serde_json::to_value(info)?)
        }
        "system.getPrivilegeStatus" => {
            load_enabled_manifest(paths, plugin_id)?;
            let elevated = crate::plugin::sidecar_sessions::is_process_elevated();
            let platform = std::env::consts::OS;
            let can_read_hardware_sensors = if platform == "windows" { elevated } else { true };
            Ok(json!({
                "elevated": elevated,
                "platform": platform,
                "canReadHardwareSensors": can_read_hardware_sensors,
            }))
        }
        "tray.setMenu" => {
            let manifest = verify_plugin_permission(paths, plugin_id, "tray.menu")?;
            let items: Vec<crate::plugin::plugin_tray::PluginTrayMenuItem> = payload
                .get("items")
                .cloned()
                .ok_or_else(|| LukitError::InvalidPluginAction("tray.setMenu 缺少 items 数组".into()))
                .and_then(|v| {
                    serde_json::from_value(v).map_err(|e| {
                        LukitError::InvalidPluginAction(format!("tray.setMenu items 格式无效：{e}"))
                    })
                })?;
            let count = crate::plugin::plugin_tray::set_plugin_tray_menu(
                app,
                plugin_id,
                &manifest.name,
                items,
            )?;
            Ok(json!({ "ok": true, "count": count }))
        }
        "tray.updateMenuItem" => {
            verify_plugin_permission(paths, plugin_id, "tray.menu")?;
            let patches: Vec<crate::plugin::plugin_tray::PluginTrayMenuPatch> =
                if let Some(items_val) = payload.get("items").cloned() {
                    serde_json::from_value(items_val).map_err(|e| {
                        LukitError::InvalidPluginAction(format!(
                            "tray.updateMenuItem items 格式无效：{e}"
                        ))
                    })?
                } else {
                    let single: crate::plugin::plugin_tray::PluginTrayMenuPatch =
                        serde_json::from_value(payload.clone()).map_err(|e| {
                            LukitError::InvalidPluginAction(format!(
                                "tray.updateMenuItem 参数格式无效：{e}"
                            ))
                        })?;
                    vec![single]
                };
            let (updated, changed) = crate::plugin::plugin_tray::update_plugin_tray_menu_items(
                app, plugin_id, &patches,
            )?;
            Ok(json!({ "ok": true, "updated": updated, "changed": changed }))
        }
        "tray.clearMenu" => {
            verify_plugin_permission(paths, plugin_id, "tray.menu")?;
            crate::plugin::plugin_tray::clear_plugin_tray_menu(app, plugin_id);
            Ok(json!({ "ok": true }))
        }
        "autostart.getStatus" => {
            let manifest = load_enabled_manifest(paths, plugin_id)?;
            let spec = manifest.autostart.as_ref();
            let allowed = spec.map(|s| s.allow).unwrap_or(false);
            let enabled = app
                .try_state::<crate::commands::AppState>()
                .and_then(|s| s.config.lock().ok().map(|c| c.plugin_autostart.iter().any(|id| id == plugin_id)))
                .unwrap_or(false);
            Ok(json!({
                "declared": spec.is_some(),
                "allowed": allowed,
                "enabled": allowed && enabled,
                "mode": spec.map(|s| s.mode.clone()),
                "pageId": spec.and_then(|s| s.page_id.clone()),
                "delayMs": spec.and_then(|s| s.delay_ms).unwrap_or(2000),
            }))
        }
        "autostart.openSettings" => {
            load_enabled_manifest(paths, plugin_id)?;
            window::show_launcher_view(app, "task-manager")?;
            Ok(json!({ "ok": true }))
        }
        _ => Err(LukitError::InvalidPluginAction(format!("未知的插件动作：{action}"))),
    }
}
