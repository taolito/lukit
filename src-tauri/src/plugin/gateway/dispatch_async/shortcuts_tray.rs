use serde_json::{json, Value};
use tauri::{AppHandle, Manager};

use crate::error::{LukitError, LukitResult};
use crate::paths::LukitPaths;
use crate::window;

use super::super::system_io::{
    get_fullscreen_state, get_taskbar_appearance, get_taskbar_rect,
};
use super::super::{load_enabled_manifest, verify_plugin_permission};

const HOST_CAPABILITY_FEATURES: &[&str] = &[
    "lifecycle.ephemeral",
    "feature.directWindowEntry",
    "host.handoff",
    "runtime.registry",
    "runtime.invoke",
    "feature.headlessEntry",
    "host.deepLink",
    "ui.probeSnapshot",
    "sidecar.sessions",
    "media.scope",
    "fileAssociations",
    "stream.http",
    "stream.runtime",
    "search.inlineIndex",
    "search.inlineSidecar",
];

const HOST_SUPPORTED_ACTIONS: &[&str] = &[
    "attachment.listFiles",
    "attachment.readFile",
    "attachment.stat",
    "autostart.getStatus",
    "autostart.openSettings",
    "clipboard.read",
    "clipboard.readFiles",
    "clipboard.readImage",
    "clipboard.write",
    "clipboard.writeFiles",
    "clipboard.writeImage",
    "clipboard.writeImageFile",
    "clipboardHistory.clear",
    "clipboardHistory.copy",
    "clipboardHistory.delete",
    "clipboardHistory.getImage",
    "clipboardHistory.list",
    "clipboardHistory.paste",
    "clipboardHistory.pin",
    "clipboardHistory.search",
    "codec.compress",
    "codec.decompress",
    "crypto.decrypt",
    "crypto.encrypt",
    "crypto.hash",
    "crypto.hmac",
    "dialog.openFile",
    "dialog.pickSavePath",
    "dialog.saveFile",
    "dialog.writeSaveTarget",
    "fileAssociations.getStatus",
    "fileAssociations.openDefaultApps",
    "fileAssociations.register",
    "fileAssociations.unregister",
    "fs.copyFile",
    "fs.grantSiblingScope",
    "fs.listAuthorizedDirs",
    "fs.listDir",
    "fs.moveFile",
    "fs.pickDirectory",
    "fs.read",
    "fs.renameFile",
    "fs.revokeDirectory",
    "fs.trashFile",
    "fs.unwatchDir",
    "fs.watchDir",
    "fs.write",
    "fs.writeAuthorizedFile",
    "host.getCapabilities",
    "host.handoff",
    "http.fetch",
    "http.fetchStream",
    "image.getMetadata",
    "image.save",
    "input.sendWheel",
    "media.getUrls",
    "notification.send",
    "ocr.getCapabilities",
    "ocr.recognize",
    "runtime.getStatus",
    "runtime.invoke",
    "runtime.invokeStream",
    "runtime.listCapabilities",
    "screen.capture",
    "screen.cropFrame",
    "screen.getCursor",
    "screen.getTaskbarRect",
    "screen.getUiTreeSnapshot",
    "screen.inspectElementAt",
    "screen.listDisplays",
    "screen.listWindows",
    "screen.releaseFrame",
    "search.clearInlineItems",
    "search.setInlineItems",
    "secrets.delete",
    "secrets.get",
    "secrets.list",
    "secrets.requestInput",
    "selection.read",
    "shell.exec",
    "shell.openExternal",
    "shell.openWith",
    "shell.revealInExplorer",
    "shell.showFileProperties",
    "shortcuts.bind",
    "shortcuts.list",
    "shortcuts.unbind",
    "sidecar.ensure",
    "sidecar.invoke",
    "sidecar.kill",
    "sidecar.list",
    "sidecar.send",
    "sidecar.spawn",
    "storage.deleteBlob",
    "storage.listBlobs",
    "storage.readBlob",
    "storage.writeBlob",
    "stream.cancel",
    "sync.delete",
    "sync.quota",
    "sync.read",
    "sync.write",
    "system.getFullscreenState",
    "system.getPrivilegeStatus",
    "system.getTaskbarAppearance",
    "system.setWallpaper",
    "theme.get",
    "tray.clearMenu",
    "tray.setMenu",
    "tray.updateMenuItem",
    "ui.clearSnapshot",
    "ui.hitTest",
    "ui.inspectAt",
    "ui.notify",
    "ui.probeSnapshot",
    "window.close",
    "window.getBounds",
    "window.getLayout",
    "window.getPinned",
    "window.hide",
    "window.hideAndPaste",
    "window.isFullscreen",
    "window.isMaximized",
    "window.list",
    "window.maximize",
    "window.minimize",
    "window.open",
    "window.openMain",
    "window.postMessage",
    "window.prewarm",
    "window.setAlwaysOnTop",
    "window.setBounds",
    "window.setExcludeFromCapture",
    "window.setFullscreen",
    "window.setHitTestRects",
    "window.setIgnoreCursorEvents",
    "window.setLayout",
    "window.setOpacity",
    "window.setPinned",
    "window.setTitle",
    "window.showContextMenu",
    "window.startDragging",
    "window.unmaximize",
];

fn build_shortcut_list_item(
    target_key: &str,
    plugin_id: &str,
    feature_code: Option<&str>,
    open_mode: Option<&str>,
    shortcut: &str,
) -> Value {
    json!({
        "target": target_key,
        "pluginId": plugin_id,
        "featureCode": feature_code,
        "openMode": open_mode,
        "shortcut": shortcut,
    })
}

fn parse_shortcut_bind_payload(payload: &Value) -> LukitResult<(&str, Option<&str>, Option<&str>)> {
    let shortcut = payload
        .get("shortcut")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            LukitError::InvalidPluginAction("shortcuts.bind 需要提供非空的 shortcut".to_string())
        })?;
    let feature_code = payload
        .get("featureCode")
        .or_else(|| payload.get("pageId"))
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let open_mode = payload
        .get("openMode")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty());
    Ok((shortcut, feature_code, open_mode))
}

fn parse_shortcut_unbind_payload(
    plugin_id: &str,
    payload: &Value,
) -> LukitResult<(Option<String>, Option<String>)> {
    if let Some(raw_target) = payload
        .get("target")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let (pid, fc, mode) = crate::plugin::manifest::parse_shortcut_target_full(raw_target);
        if pid != plugin_id {
            return Err(LukitError::PermissionDenied {
                plugin_id: plugin_id.to_string(),
                permission: "shortcuts.unbind(cross-plugin)".to_string(),
            });
        }
        return Ok((fc.map(str::to_string), mode.map(str::to_string)));
    }
    Ok((
        payload
            .get("featureCode")
            .or_else(|| payload.get("pageId"))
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
    ))
}

pub(super) async fn handle(
    app: &AppHandle,
    paths: &LukitPaths,
    plugin_id: &str,
    action: &str,
    payload: Value,
) -> LukitResult<Value> {
    match action {
        "host.getCapabilities" => {
            load_enabled_manifest(paths, plugin_id)?;
            Ok(json!({
                "hostVersion": env!("CARGO_PKG_VERSION"),
                "protocolVersion": 2,
                "platform": std::env::consts::OS,
                "arch": std::env::consts::ARCH,
                "features": HOST_CAPABILITY_FEATURES,
                "actions": HOST_SUPPORTED_ACTIONS,
                "runtimeCapabilities": crate::store::runtimes::registered_capability_names(),
            }))
        }
        "secrets.requestInput" => {
            let manifest = load_enabled_manifest(paths, plugin_id)?;
            let can_manage = manifest
                .permissions
                .iter()
                .any(|p| p == "secrets.manage" || p == "secrets.use");
            if !can_manage {
                return Err(LukitError::PermissionDenied {
                    plugin_id: plugin_id.to_string(),
                    permission: "secrets.manage".to_string(),
                });
            }
            let key = payload
                .get("key")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| {
                    LukitError::InvalidPluginAction("secrets.requestInput 缺少参数 key".into())
                })?;
            crate::secrets::validate_secret_key(key)?;
            let label = payload
                .get("label")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(key)
                .to_string();
            let description = payload
                .get("description")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(
                    "该凭证将由 Lukit 宿主使用 AES-256-GCM 隔离加密托管，仅存本地且不向插件暴露明文。",
                )
                .to_string();
            let placeholder = payload
                .get("placeholder")
                .and_then(|v| v.as_str())
                .unwrap_or("输入 API Key、Token 或密码...")
                .to_string();

            let (request_id, rx) = crate::secrets::register_secret_prompt()?;
            let was_main_visible = app
                .get_webview_window(window::MAIN_WINDOW_LABEL)
                .and_then(|w| w.is_visible().ok())
                .unwrap_or(false);
            let prompt_payload = json!({
                "requestId": request_id,
                "pluginId": plugin_id,
                "key": key,
                "label": label,
                "description": description,
                "placeholder": placeholder,
            });
            crate::window::emit_to_main(app, "lukit://request-secret-input", prompt_payload);
            let modal_guard = crate::window::enter_modal_dialog();
            let app_for_show = app.clone();
            let _ = app.run_on_main_thread(move || {
                let _ = window::show_launcher(&app_for_show);
            });

            let req_id_wait = request_id.clone();
            let wait_res = tauri::async_runtime::spawn_blocking(move || {
                rx.recv_timeout(std::time::Duration::from_secs(180))
            })
            .await
            .ok()
            .and_then(|r| r.ok());

            drop(modal_guard);
            crate::secrets::cancel_secret_prompt(&req_id_wait);
            if !was_main_visible {
                let app_for_hide = app.clone();
                let _ = app.run_on_main_thread(move || {
                    let _ = window::hide_launcher(&app_for_hide);
                });
            }
            Ok(wait_res.unwrap_or_else(|| json!({ "saved": false, "canceled": true })))
        }
        "shortcuts.list" => {
            load_enabled_manifest(paths, plugin_id)?;
            let state = app.state::<crate::commands::AppState>();
            let cfg = state.config.lock().map_err(|_| LukitError::StateLock)?;
            let mut items = Vec::new();
            for (target_key, shortcut) in &cfg.plugin_shortcuts {
                let (pid, fc, open_mode) =
                    crate::plugin::manifest::parse_shortcut_target_full(target_key);
                if pid == plugin_id {
                    items.push(build_shortcut_list_item(
                        target_key,
                        plugin_id,
                        fc,
                        open_mode,
                        shortcut,
                    ));
                }
            }
            items.sort_by(|a, b| {
                a.get("target")
                    .and_then(|v| v.as_str())
                    .cmp(&b.get("target").and_then(|v| v.as_str()))
            });
            Ok(json!({ "items": items }))
        }
        "shortcuts.bind" => {
            load_enabled_manifest(paths, plugin_id)?;
            let (shortcut, feature_code, open_mode) = parse_shortcut_bind_payload(&payload)?;
            #[cfg(desktop)]
            {
                let (_, canonical) = crate::hotkey::parse_hotkey(shortcut)?;
                if crate::hotkey::is_reserved_system_hotkey(&canonical) {
                    return Err(LukitError::InvalidHotkey(format!(
                        "禁止插件绑定系统保留快捷键：{canonical}"
                    )));
                }
            }
            let state = app.state::<crate::commands::AppState>();
            {
                const MAX_SHORTCUTS_PER_PLUGIN: usize = 8;
                let cfg = state.config.lock().map_err(|_| LukitError::StateLock)?;
                let existing_for_plugin = cfg
                    .plugin_shortcuts
                    .keys()
                    .filter(|k| {
                        let (pid, fc, _) = crate::plugin::manifest::parse_shortcut_target_full(k);
                        pid == plugin_id && fc != feature_code
                    })
                    .count();
                if existing_for_plugin >= MAX_SHORTCUTS_PER_PLUGIN {
                    return Err(LukitError::InvalidPluginAction(format!(
                        "插件 {plugin_id} 绑定的全局快捷键数量已达上限（最多 {MAX_SHORTCUTS_PER_PLUGIN} 个）"
                    )));
                }
            }
            let (updated, target) = crate::commands::bind_plugin_shortcut_internal(
                app,
                &state,
                plugin_id,
                feature_code,
                open_mode,
                Some(shortcut),
            )?;
            let canonical = updated
                .plugin_shortcuts
                .get(&target)
                .cloned()
                .unwrap_or_else(|| shortcut.to_string());
            Ok(json!({
                "ok": true,
                "target": target,
                "shortcut": canonical,
                "featureCode": feature_code,
                "openMode": crate::plugin::manifest::normalize_shortcut_open_mode(open_mode),
            }))
        }
        "shortcuts.unbind" => {
            load_enabled_manifest(paths, plugin_id)?;
            let (feature_code, open_mode) = parse_shortcut_unbind_payload(plugin_id, &payload)?;
            let state = app.state::<crate::commands::AppState>();
            let (_, target) = crate::commands::bind_plugin_shortcut_internal(
                app,
                &state,
                plugin_id,
                feature_code.as_deref(),
                open_mode.as_deref(),
                None,
            )?;
            Ok(json!({
                "ok": true,
                "target": target,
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn test_host_supported_actions_sorted_unique_and_complete() {
        let mut seen = HashSet::new();
        for pair in HOST_SUPPORTED_ACTIONS.windows(2) {
            assert!(
                pair[0] < pair[1],
                "HOST_SUPPORTED_ACTIONS must be strictly sorted and unique: '{}' vs '{}'",
                pair[0],
                pair[1]
            );
        }
        for action in HOST_SUPPORTED_ACTIONS {
            assert!(seen.insert(*action));
        }
        for required in [
            "host.getCapabilities",
            "host.handoff",
            "runtime.listCapabilities",
            "runtime.getStatus",
            "runtime.invoke",
            "ocr.recognize",
            "sidecar.ensure",
            "window.open",
        ] {
            assert!(
                seen.contains(required),
                "HOST_SUPPORTED_ACTIONS missing required action: {required}"
            );
        }
    }

    #[test]
    fn test_shortcut_bind_payload_uses_canonical_sdk_schema_and_page_id() {
        let (sc, fc, mode) = parse_shortcut_bind_payload(&json!({
            "shortcut": "Alt+A",
            "featureCode": "capture",
            "openMode": "window",
        }))
        .expect("canonical bind payload should succeed");
        assert_eq!(sc, "Alt+A");
        assert_eq!(fc, Some("capture"));
        assert_eq!(mode, Some("window"));

        let (sc2, fc2, mode2) = parse_shortcut_bind_payload(&json!({
            "shortcut": "Ctrl+Shift+S",
            "pageId": "overlay",
        }))
        .expect("pageId alias should succeed");
        assert_eq!(sc2, "Ctrl+Shift+S");
        assert_eq!(fc2, Some("overlay"));
        assert_eq!(mode2, None);

        assert!(parse_shortcut_bind_payload(&json!({ "hotkey": "Alt+A" })).is_err());
        assert!(parse_shortcut_bind_payload(&json!({ "shortcut": "   " })).is_err());
    }

    #[test]
    fn test_shortcut_unbind_payload_uses_target_and_blocks_cross_plugin() {
        let (fc, mode) = parse_shortcut_unbind_payload(
            "screenshot",
            &json!({ "target": "screenshot:capture@window" }),
        )
        .expect("same-plugin target should succeed");
        assert_eq!(fc.as_deref(), Some("capture"));
        assert_eq!(mode.as_deref(), Some("window"));

        let (fc2, mode2) = parse_shortcut_unbind_payload(
            "screenshot",
            &json!({ "pageId": "pin", "openMode": "window" }),
        )
        .expect("pageId fallback should succeed");
        assert_eq!(fc2.as_deref(), Some("pin"));
        assert_eq!(mode2.as_deref(), Some("window"));

        let cross = parse_shortcut_unbind_payload(
            "screenshot",
            &json!({ "target": "other-plugin:capture" }),
        );
        assert!(matches!(cross, Err(LukitError::PermissionDenied { .. })));
    }

    #[test]
    fn test_shortcut_list_item_matches_sdk_binding_shape() {
        let item = build_shortcut_list_item(
            "screenshot:capture",
            "screenshot",
            Some("capture"),
            Some("window"),
            "Alt+A",
        );
        assert_eq!(item["target"], "screenshot:capture");
        assert_eq!(item["pluginId"], "screenshot");
        assert_eq!(item["featureCode"], "capture");
        assert_eq!(item["openMode"], "window");
        assert_eq!(item["shortcut"], "Alt+A");
        assert!(item.get("targetKey").is_none());
        assert!(item.get("hotkey").is_none());
    }
}
