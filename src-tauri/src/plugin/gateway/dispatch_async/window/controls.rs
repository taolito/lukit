use std::borrow::Cow;

use serde_json::{json, Value};
use tauri::AppHandle;

use crate::error::{LukitError, LukitResult};
use crate::paths::LukitPaths;
use crate::window;

use super::super::super::system_io::{
    self, decode_image_base64_to_rgba, hide_windows_on_main_thread_sync,
    restore_external_foreground_on_main_thread_sync, simulate_paste,
};
use super::super::super::{load_enabled_manifest, verify_plugin_permission};

pub(super) async fn handle(
    app: &AppHandle,
    paths: &LukitPaths,
    plugin_id: &str,
    action: &str,
    payload: Value,
) -> LukitResult<Value> {
    match action {
        "window.close" => {
            load_enabled_manifest(paths, plugin_id)?;
            let label = payload.get("label").and_then(|v| v.as_str());
            let closed = window::close_plugin_windows(app, plugin_id, label)?;
            Ok(json!({ "ok": true, "closed": closed }))
        }
        "window.setBounds" => {
            verify_plugin_permission(paths, plugin_id, "window.create")?;
            let label = payload.get("label").and_then(|v| v.as_str());
            let x = payload.get("x").and_then(|v| v.as_f64());
            let y = payload.get("y").and_then(|v| v.as_f64());
            let width = payload.get("width").and_then(|v| v.as_f64());
            let height = payload.get("height").and_then(|v| v.as_f64());
            let physical = payload
                .get("unit")
                .and_then(|v| v.as_str())
                .map(|s| s.trim().eq_ignore_ascii_case("physical"))
                .unwrap_or(false);
            let info = window::set_plugin_window_bounds(
                app, plugin_id, label, x, y, width, height, physical,
            )?;
            Ok(serde_json::to_value(info)?)
        }
        "window.getBounds" => {
            verify_plugin_permission(paths, plugin_id, "window.create")?;
            let label = payload.get("label").and_then(|v| v.as_str());
            window::get_plugin_window_bounds(app, plugin_id, label)
        }
        "window.setIgnoreCursorEvents" => {
            verify_plugin_permission(paths, plugin_id, "window.overlay")?;
            let label = payload.get("label").and_then(|v| v.as_str());
            let ignore = payload
                .get("ignore")
                .and_then(|v| v.as_bool())
                .unwrap_or(true);
            let applied =
                window::set_plugin_window_ignore_cursor_events(app, plugin_id, label, ignore)?;
            Ok(json!({ "ok": true, "ignore": applied }))
        }
        "window.setHitTestRects" => {
            verify_plugin_permission(paths, plugin_id, "window.create")?;
            let label = payload.get("label").and_then(|v| v.as_str());
            let space = window::HitCoordSpace::parse(
                payload
                    .get("coordinateSpace")
                    .or_else(|| payload.get("unit"))
                    .and_then(|v| v.as_str()),
            );
            let rects_opt: Option<Vec<window::HitTestRect>> = match payload.get("rects") {
                None | Some(Value::Null) => None,
                Some(raw) => Some(serde_json::from_value(raw.clone()).map_err(|e| {
                    LukitError::InvalidPluginAction(format!(
                        "window.setHitTestRects rects 格式无效：{e}"
                    ))
                })?),
            };
            let count =
                window::set_plugin_window_hit_test_rects(app, plugin_id, label, rects_opt, space)?;
            Ok(json!({ "ok": true, "count": count }))
        }
        "window.startDragging" => {
            verify_plugin_permission(paths, plugin_id, "window.create")?;
            let label = payload.get("label").and_then(|v| v.as_str());
            window::start_plugin_window_dragging(app, plugin_id, label)?;
            Ok(json!({ "ok": true }))
        }
        "window.setAlwaysOnTop" => {
            verify_plugin_permission(paths, plugin_id, "window.create")?;
            let label = payload.get("label").and_then(|v| v.as_str());
            let always_on_top = payload
                .get("alwaysOnTop")
                .and_then(|v| v.as_bool())
                .unwrap_or(true);
            let above_taskbar = payload.get("aboveTaskbar").and_then(|v| v.as_bool());
            let applied = window::set_plugin_window_always_on_top(
                app,
                plugin_id,
                label,
                always_on_top,
                above_taskbar,
            )?;
            Ok(json!({
                "ok": true,
                "alwaysOnTop": applied,
                "aboveTaskbar": above_taskbar.unwrap_or(false) && applied,
            }))
        }
        "window.showContextMenu" => {
            load_enabled_manifest(paths, plugin_id)?;
            let label = payload.get("label").and_then(|v| v.as_str());
            let x = payload.get("x").and_then(|v| v.as_f64());
            let y = payload.get("y").and_then(|v| v.as_f64());
            let items: Vec<crate::plugin::plugin_tray::PluginContextMenuItem> = payload
                .get("items")
                .cloned()
                .ok_or_else(|| {
                    LukitError::InvalidPluginAction("window.showContextMenu 缺少 items 数组".into())
                })
                .and_then(|v| {
                    serde_json::from_value(v).map_err(|e| {
                        LukitError::InvalidPluginAction(format!(
                            "window.showContextMenu items 格式无效：{e}"
                        ))
                    })
                })?;
            let selected_id = crate::plugin::plugin_tray::show_plugin_context_menu(
                app, plugin_id, label, items, x, y,
            )
            .await?;
            Ok(json!({ "selectedId": selected_id }))
        }
        "window.setExcludeFromCapture" => {
            verify_plugin_permission(paths, plugin_id, "window.overlay")?;
            let label = payload.get("label").and_then(|v| v.as_str());
            let exclude = payload
                .get("exclude")
                .and_then(|v| v.as_bool())
                .unwrap_or(true);
            let applied =
                window::set_plugin_window_exclude_from_capture(app, plugin_id, label, exclude)?;
            Ok(json!({ "ok": true, "exclude": exclude, "applied": applied }))
        }
        "window.setOpacity" => {
            verify_plugin_permission(paths, plugin_id, "window.create")?;
            let label = payload.get("label").and_then(|v| v.as_str());
            let opacity = payload
                .get("opacity")
                .and_then(|v| v.as_f64())
                .unwrap_or(1.0);
            let applied = window::set_plugin_window_opacity(app, plugin_id, label, opacity)?;
            Ok(json!({ "ok": true, "opacity": applied }))
        }
        "window.postMessage" => {
            verify_plugin_permission(paths, plugin_id, "window.create")?;
            let target_label = payload
                .get("targetLabel")
                .or_else(|| payload.get("label"))
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| {
                    LukitError::InvalidPluginAction("window.postMessage 缺少 targetLabel".into())
                })?;
            let from_label = payload.get("from").and_then(|v| v.as_str());
            let msg_payload = payload.get("payload").cloned().unwrap_or(Value::Null);
            window::post_message_to_plugin_window(
                app,
                plugin_id,
                target_label,
                from_label,
                msg_payload,
            )?;
            Ok(json!({ "ok": true, "targetLabel": target_label }))
        }
        "window.list" => {
            load_enabled_manifest(paths, plugin_id)?;
            let items = window::list_plugin_windows(app, plugin_id)?;
            Ok(json!({ "items": items }))
        }
        "window.hide" => {
            load_enabled_manifest(paths, plugin_id)?;
            let label = payload
                .get("label")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let target = payload
                .get("target")
                .and_then(|v| v.as_str())
                .unwrap_or_else(|| if label.is_some() { "plugin" } else { "main" });
            if target == "plugin" {
                window::hide_plugin_window(app, plugin_id, label)?;
                Ok(json!({ "ok": true, "target": "plugin", "label": label }))
            } else {
                window::hide_launcher_and_exit_plugin(app)?;
                Ok(json!({ "ok": true, "target": "main" }))
            }
        }
        "window.setPinned" => {
            load_enabled_manifest(paths, plugin_id)?;
            let pinned = payload
                .get("pinned")
                .and_then(|v| v.as_bool())
                .unwrap_or(true);
            let label = payload.get("label").and_then(|v| v.as_str());
            let target = payload
                .get("target")
                .and_then(|v| v.as_str())
                .unwrap_or_else(|| if label.is_some() { "plugin" } else { "main" });
            if target == "plugin" {
                window::set_plugin_window_pinned(app, plugin_id, label, pinned)?;
            } else {
                window::set_main_window_pinned(pinned);
            }
            Ok(json!({ "ok": true, "target": target, "pinned": pinned }))
        }
        "window.getPinned" => {
            load_enabled_manifest(paths, plugin_id)?;
            let label = payload.get("label").and_then(|v| v.as_str());
            let target = payload
                .get("target")
                .and_then(|v| v.as_str())
                .unwrap_or_else(|| if label.is_some() { "plugin" } else { "main" });
            let pinned = if target == "plugin" {
                window::get_plugin_window_pinned(plugin_id, label)
            } else {
                window::is_main_window_pinned()
            };
            Ok(json!({ "target": target, "pinned": pinned }))
        }
        "window.openMain" => {
            let manifest = load_enabled_manifest(paths, plugin_id)?;
            let feature_code = payload
                .get("featureCode")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .or_else(|| manifest.features.first().map(|f| f.code.as_str()))
                .unwrap_or("default");
            let route = payload
                .get("route")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let params = payload.get("params").cloned();
            let close_self = payload
                .get("closeSelf")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            if close_self {
                let label = payload.get("label").and_then(|v| v.as_str());
                let _ = window::close_plugin_windows(app, plugin_id, label);
            }
            window::emit_open_plugin_with_route(app, plugin_id, feature_code, route, params)?;
            Ok(json!({ "ok": true }))
        }
        "host.handoff" => handle_handoff(app, paths, plugin_id, payload).await,
        "window.hideAndPaste" => handle_hide_and_paste(app, paths, plugin_id, payload).await,
        "window.setFullscreen" => {
            load_enabled_manifest(paths, plugin_id)?;
            let label = payload.get("label").and_then(|v| v.as_str());
            let fullscreen = payload
                .get("fullscreen")
                .and_then(|v| v.as_bool())
                .unwrap_or(true);
            let win = window::resolve_owned_plugin_window(app, plugin_id, label)?;
            win.set_fullscreen(fullscreen)
                .map_err(|e| LukitError::InvalidPluginAction(format!("切换全屏失败：{e}")))?;
            Ok(json!({ "ok": true, "fullscreen": fullscreen }))
        }
        "window.isFullscreen" => {
            load_enabled_manifest(paths, plugin_id)?;
            let label = payload.get("label").and_then(|v| v.as_str());
            let win = window::resolve_owned_plugin_window(app, plugin_id, label)?;
            let fullscreen = win.is_fullscreen().unwrap_or(false);
            Ok(json!({ "fullscreen": fullscreen }))
        }
        "window.maximize" => {
            load_enabled_manifest(paths, plugin_id)?;
            let label = payload.get("label").and_then(|v| v.as_str());
            let win = window::resolve_owned_plugin_window(app, plugin_id, label)?;
            win.maximize()
                .map_err(|e| LukitError::InvalidPluginAction(format!("最大化窗口失败：{e}")))?;
            Ok(json!({ "ok": true }))
        }
        "window.unmaximize" => {
            load_enabled_manifest(paths, plugin_id)?;
            let label = payload.get("label").and_then(|v| v.as_str());
            let win = window::resolve_owned_plugin_window(app, plugin_id, label)?;
            win.unmaximize()
                .map_err(|e| LukitError::InvalidPluginAction(format!("还原窗口失败：{e}")))?;
            Ok(json!({ "ok": true }))
        }
        "window.isMaximized" => {
            load_enabled_manifest(paths, plugin_id)?;
            let label = payload.get("label").and_then(|v| v.as_str());
            let win = window::resolve_owned_plugin_window(app, plugin_id, label)?;
            let maximized = win.is_maximized().unwrap_or(false);
            Ok(json!({ "maximized": maximized }))
        }
        "window.minimize" => {
            load_enabled_manifest(paths, plugin_id)?;
            let label = payload.get("label").and_then(|v| v.as_str());
            let win = window::resolve_owned_plugin_window(app, plugin_id, label)?;
            win.minimize()
                .map_err(|e| LukitError::InvalidPluginAction(format!("最小化窗口失败：{e}")))?;
            Ok(json!({ "ok": true }))
        }
        "window.setTitle" => {
            load_enabled_manifest(paths, plugin_id)?;
            let label = payload.get("label").and_then(|v| v.as_str());
            let title = payload.get("title").and_then(|v| v.as_str()).unwrap_or("");
            let win = window::resolve_owned_plugin_window(app, plugin_id, label)?;
            win.set_title(title)
                .map_err(|e| LukitError::InvalidPluginAction(format!("设置窗口标题失败：{e}")))?;
            Ok(json!({ "ok": true }))
        }
        _ => Err(LukitError::InvalidPluginAction(format!(
            "未知的插件动作：{action}"
        ))),
    }
}

async fn handle_handoff(
    app: &AppHandle,
    paths: &LukitPaths,
    plugin_id: &str,
    payload: Value,
) -> LukitResult<Value> {
    load_enabled_manifest(paths, plugin_id)?;
    let target_plugin_id = payload
        .get("targetPluginId")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    if let Some(ref target_id) = target_plugin_id {
        load_enabled_manifest(paths, target_id)?;
    }
    let feature_code = payload
        .get("featureCode")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let route = payload
        .get("route")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let params = payload.get("params").cloned();

    let inferred_kind = payload
        .get("kind")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_ascii_lowercase())
        .unwrap_or_else(|| {
            if payload.get("frameId").and_then(|v| v.as_str()).is_some()
                || payload.get("dataUrl").and_then(|v| v.as_str()).is_some()
                || payload.get("base64").and_then(|v| v.as_str()).is_some()
            {
                "image".to_string()
            } else if payload.get("paths").and_then(|v| v.as_array()).is_some() {
                "files".to_string()
            } else {
                "text".to_string()
            }
        });

    let attachment = match inferred_kind.as_str() {
        "text" => {
            let text = payload
                .get("text")
                .and_then(|v| v.as_str())
                .ok_or_else(|| {
                    LukitError::InvalidPluginAction("host.handoff(text) 缺少字符串参数 text".into())
                })?;
            if text.len() > 2 * 1024 * 1024 {
                return Err(LukitError::InvalidPluginAction(
                    "host.handoff 文本长度超出 2 MiB 安全上限".into(),
                ));
            }
            json!({
                "kind": "text",
                "text": text,
            })
        }
        "image" => {
            let frame_id = payload
                .get("frameId")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            let crop_region = if frame_id.is_some() {
                system_io::parse_frame_crop_region(&payload)?
            } else {
                None
            };
            let raw_img = if frame_id.is_none() {
                Some(
                    payload
                        .get("dataUrl")
                        .or_else(|| payload.get("base64"))
                        .and_then(|v| v.as_str())
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .ok_or_else(|| {
                            LukitError::InvalidPluginAction(
                                "host.handoff(image) 需要提供 frameId、dataUrl 或 base64".into(),
                            )
                        })?
                        .to_string(),
                )
            } else {
                None
            };
            let pid_owned = plugin_id.to_string();
            let (w, h, data_url) = tauri::async_runtime::spawn_blocking(
                move || -> LukitResult<(u32, u32, String)> {
                    if let Some(fid) = frame_id {
                        let (w, h, rgba) =
                            system_io::resolve_frame_rgba(&pid_owned, &fid, crop_region)?;
                        let b64 = system_io::rgba_to_png_base64(w, h, &rgba)?;
                        Ok((w, h, format!("data:image/png;base64,{b64}")))
                    } else {
                        let raw = raw_img.unwrap_or_default();
                        let (w, h, rgba) = decode_image_base64_to_rgba(&raw)?;
                        let data_url = if raw.starts_with("data:image/") {
                            raw
                        } else {
                            let b64 = system_io::rgba_to_png_base64(w, h, &rgba)?;
                            format!("data:image/png;base64,{b64}")
                        };
                        Ok((w, h, data_url))
                    }
                },
            )
            .await
            .map_err(|e| {
                LukitError::InvalidPluginAction(format!("host.handoff 图片编码任务异常：{e}"))
            })??;
            json!({
                "kind": "image",
                "width": w,
                "height": h,
                "thumbDataUrl": data_url,
                "dataUrl": data_url,
                "filePath": Value::Null,
            })
        }
        "files" => {
            let raw_paths: Vec<String> = payload
                .get("paths")
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|v| v.as_str().map(str::trim))
                        .filter(|s| !s.is_empty())
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default();
            if raw_paths.is_empty() {
                return Err(LukitError::InvalidPluginAction(
                    "host.handoff(files) 缺少非空 paths 数组".into(),
                ));
            }
            let mut files = Vec::with_capacity(raw_paths.len().min(64));
            for raw in raw_paths.into_iter().take(64) {
                // 安全校验：仅允许接力调用方插件已在附件白名单或媒体作用域内被授权的路径，严防任意文件路径探测/泄露
                let authorized_path =
                    super::super::super::attachment::verify_path_in_attachment_scope(
                        plugin_id, &raw,
                    )
                    .or_else(|| {
                        super::super::super::media_scope::verify_path_authorized(plugin_id, &raw)
                            .ok()
                    })
                    .ok_or_else(|| LukitError::PermissionDenied {
                        plugin_id: plugin_id.to_string(),
                        permission: format!("host.handoff.file({raw})"),
                    })?;
                let meta = std::fs::metadata(&authorized_path).ok();
                let is_dir = meta.as_ref().map(|m| m.is_dir()).unwrap_or(false);
                let size = meta
                    .as_ref()
                    .map(|m| if is_dir { 0 } else { m.len() })
                    .unwrap_or(0);
                let name = authorized_path
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_else(|| raw.clone());
                let ext = authorized_path
                    .extension()
                    .map(|e| e.to_string_lossy().to_ascii_lowercase())
                    .unwrap_or_default();
                files.push(json!({
                    "path": raw,
                    "name": name,
                    "ext": ext,
                    "isDir": is_dir,
                    "size": size,
                }));
            }
            json!({
                "kind": "files",
                "files": files,
            })
        }
        other => {
            return Err(LukitError::InvalidPluginAction(format!(
                "host.handoff 不支持的负载类型：{other}（仅支持 text | image | files）"
            )));
        }
    };

    let close_self = payload
        .get("closeSelf")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    if close_self {
        let label = payload.get("label").and_then(|v| v.as_str());
        let _ = window::close_plugin_windows(app, plugin_id, label);
    }

    window::emit_handoff_to_launcher(
        app,
        json!({
            "sourcePluginId": plugin_id,
            "attachment": attachment,
            "targetPluginId": target_plugin_id,
            "featureCode": feature_code,
            "route": route,
            "params": params,
        }),
    )?;
    Ok(json!({
        "ok": true,
        "kind": inferred_kind,
        "targetPluginId": target_plugin_id,
    }))
}

async fn handle_hide_and_paste(
    app: &AppHandle,
    paths: &LukitPaths,
    plugin_id: &str,
    payload: Value,
) -> LukitResult<Value> {
    verify_plugin_permission(paths, plugin_id, "window.hideAndPaste")?;
    let app_owned = app.clone();
    let pid_owned = plugin_id.to_string();
    tauri::async_runtime::spawn_blocking(move || -> LukitResult<Value> {
        let keep_open = payload
            .get("keepOpen")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        if let Some(text) = payload.get("text").and_then(|v| v.as_str()) {
            let mut clipboard =
                arboard::Clipboard::new().map_err(|e| LukitError::Clipboard(e.to_string()))?;
            clipboard
                .set_text(text.to_string())
                .map_err(|e| LukitError::Clipboard(e.to_string()))?;
        } else if let Some(frame_id) = payload
            .get("frameId")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let crop_region = system_io::parse_frame_crop_region(&payload)?;
            let (w, h, rgba) = system_io::resolve_frame_rgba(&pid_owned, frame_id, crop_region)?;
            let mut clipboard =
                arboard::Clipboard::new().map_err(|e| LukitError::Clipboard(e.to_string()))?;
            clipboard
                .set_image(arboard::ImageData {
                    width: w as usize,
                    height: h as usize,
                    bytes: Cow::Owned(rgba),
                })
                .map_err(|e| LukitError::Clipboard(e.to_string()))?;
        } else if let Some(img_raw) = payload
            .get("dataUrl")
            .or_else(|| payload.get("base64"))
            .and_then(|v| v.as_str())
        {
            let (w, h, rgba) = decode_image_base64_to_rgba(img_raw)?;
            let mut clipboard =
                arboard::Clipboard::new().map_err(|e| LukitError::Clipboard(e.to_string()))?;
            clipboard
                .set_image(arboard::ImageData {
                    width: w as usize,
                    height: h as usize,
                    bytes: Cow::Owned(rgba),
                })
                .map_err(|e| LukitError::Clipboard(e.to_string()))?;
        }
        let paste_while_open = payload
            .get("pasteWhileOpen")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let mut pasted = false;
        if !keep_open {
            hide_windows_on_main_thread_sync(&app_owned, Some(&pid_owned));
            let timeout_ms = payload
                .get("delayMs")
                .and_then(|v| v.as_u64())
                .unwrap_or(400)
                .clamp(40, 1500);
            let _ = window::wait_for_external_foreground(timeout_ms);
            simulate_paste()?;
            pasted = true;
        } else if paste_while_open && restore_external_foreground_on_main_thread_sync(&app_owned) {
            let timeout_ms = payload
                .get("delayMs")
                .and_then(|v| v.as_u64())
                .unwrap_or(300)
                .clamp(40, 1500);
            let _ = window::wait_for_external_foreground(timeout_ms);
            simulate_paste()?;
            pasted = true;
        }
        Ok(json!({ "ok": true, "keepOpen": keep_open, "pasted": pasted }))
    })
    .await
    .map_err(|e| LukitError::InvalidPluginAction(format!("hideAndPaste 任务异常：{e}")))?
}
