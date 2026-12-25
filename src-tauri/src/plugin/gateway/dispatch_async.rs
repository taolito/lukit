use std::fs;
use base64::{engine::general_purpose::STANDARD as BASE64_STANDARD, Engine};
use super::system_io::{decode_png_bytes_to_rgba, rgba_to_png_bytes_with_compression, strip_base64_prefix};
use super::ocr;
use super::system_io::{
    capture_screen_raw_rgba_bytes, get_fullscreen_state, get_taskbar_appearance, get_taskbar_rect, inspect_element_at, list_authorized_dirs, list_desktop_windows,
    parse_capture_format, pick_directory, register_authorized_dir, revoke_authorized_dir,
    simulate_mouse_wheel, write_file_in_authorized_dir, CaptureFormat,
};
use std::borrow::Cow;
use std::time::Duration;

use serde_json::{json, Value};
use tauri::{AppHandle, Manager};

use crate::clipboard_history::ClipboardHistoryStore;
use crate::error::{LukitError, LukitResult};
use crate::paths::LukitPaths;
use crate::window;

use super::dispatch_sync::dispatch_plugin_action;
use super::http::handle_http_fetch;
use super::notification::handle_notification_send;
use super::system_io::{
    attach_encoded_image, capture_screen_png_bytes, decode_image_base64_to_rgba,
    hide_windows_on_main_thread_sync, parse_capture_region, parse_image_encoding,
    parse_png_compression, restore_external_foreground_on_main_thread_sync, simulate_paste,
    CaptureRegion, ImageEncoding, PngCompression,
};
use super::{
    load_enabled_manifest, validate_blob_key, verify_plugin_permission, write_plugin_blob_bytes,
};

/// 异步统一入口：支持网络代理、窗口联动、剪贴板历史及屏幕截图
pub async fn dispatch_plugin_action_async(
    app: &AppHandle,
    paths: &LukitPaths,
    history: &ClipboardHistoryStore,
    plugin_id: &str,
    action: &str,
    payload: Value,
) -> LukitResult<Value> {
    match action {
        "http.fetch" => handle_http_fetch(paths, plugin_id, payload).await,
        "notification.send" => handle_notification_send(paths, plugin_id, payload, true).await,
        "ui.notify" => handle_notification_send(paths, plugin_id, payload, false).await,
        "window.open" => {
            let manifest = verify_plugin_permission(paths, plugin_id, "window.create")?;
            let requested_page_id = payload
                .get("pageId")
                .and_then(|v| v.as_str())
                .or_else(|| payload.get("featureCode").and_then(|v| v.as_str()))
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| {
                    LukitError::InvalidPluginAction(
                        "window.open 必须传入已在 manifest.json 的 pages 中声明的 pageId".to_string(),
                    )
                })?;
            let declared_page =
                crate::plugin::manifest::find_declared_window_page(&manifest, requested_page_id)?;
            let declared_spec = declared_page
                .window_mode
                .as_ref()
                .ok_or_else(|| {
                    LukitError::InvalidPluginAction(format!(
                        "独立窗口页面「{requested_page_id}」缺少 windowMode 声明"
                    ))
                })?;
            let mode = payload
                .get("mode")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(declared_spec.mode.as_str());
            let valid_mode = window::validate_window_mode(mode)?;
            if valid_mode == "fullscreen-overlay" {
                verify_plugin_permission(paths, plugin_id, "window.overlay")?;
            }
            let default_entry = declared_page
                .entry
                .clone()
                .or_else(|| declared_spec.entry.clone())
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| {
                    if manifest.entry.ends_with(".html") {
                        manifest.entry.clone()
                    } else {
                        "index.html".to_string()
                    }
                });
            let entry = payload
                .get("entry")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .unwrap_or(default_entry);

            let layout = window::WindowLayoutSpec {
                width: payload.get("width").and_then(|v| v.as_f64()),
                height: payload.get("height").and_then(|v| v.as_f64()),
                width_percent: payload.get("widthPercent").and_then(|v| v.as_f64()),
                height_percent: payload.get("heightPercent").and_then(|v| v.as_f64()),
                anchor: payload
                    .get("anchor")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string),
                x: payload.get("x").and_then(|v| v.as_f64()),
                y: payload.get("y").and_then(|v| v.as_f64()),
                x_percent: payload.get("xPercent").and_then(|v| v.as_f64()),
                y_percent: payload.get("yPercent").and_then(|v| v.as_f64()),
                offset_x: payload.get("offsetX").and_then(|v| v.as_f64()),
                offset_y: payload.get("offsetY").and_then(|v| v.as_f64()),
                margin: payload.get("margin").and_then(|v| v.as_f64()),
            };

            let instance_id = payload
                .get("instanceId")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let focus = payload.get("focus").and_then(|v| v.as_bool());
            let exclude_from_capture = payload
                .get("excludeFromCapture")
                .and_then(|v| v.as_bool());
            let ignore_cursor_events = payload
                .get("ignoreCursorEvents")
                .and_then(|v| v.as_bool());
            let opacity = payload.get("opacity").and_then(|v| v.as_f64());

            if instance_id.is_some()
                || exclude_from_capture == Some(true)
                || ignore_cursor_events == Some(true)
            {
                verify_plugin_permission(paths, plugin_id, "window.overlay")?;
            }

            let explicit_label = payload
                .get("label")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let computed_label_suffix = match (explicit_label, instance_id) {
                (Some(lbl), Some(inst)) => Some(format!("{lbl}-{inst}")),
                (None, Some(inst)) => Some(format!("{}-{inst}", declared_page.id)),
                (Some(lbl), None) => Some(lbl.to_string()),
                (None, None) => None,
            };
            let has_overlay_perm = manifest.permissions.iter().any(|p| p == "window.overlay");
            let max_windows = if has_overlay_perm {
                window::MAX_OVERLAY_WINDOWS_PER_PLUGIN
            } else {
                window::MAX_WINDOWS_PER_PLUGIN
            };

            let opts = window::PluginWindowOptions {
                mode: valid_mode.to_string(),
                entry,
                label_suffix: computed_label_suffix,
                feature_code: Some(declared_page.id.clone()),
                title: payload
                    .get("title")
                    .and_then(|v| v.as_str())
                    .map(str::to_string)
                    .or_else(|| Some(manifest.name.clone())),
                layout,
                display_target: payload
                    .get("display")
                    .or_else(|| payload.get("displayId"))
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string),
                transparent: payload.get("transparent").and_then(|v| v.as_bool()),
                always_on_top: payload.get("alwaysOnTop").and_then(|v| v.as_bool()),
                hide_on_blur: payload.get("hideOnBlur").and_then(|v| v.as_bool()),
                hide_main_window: payload
                    .get("hideMainWindow")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(true),
                decorations: payload.get("decorations").and_then(|v| v.as_bool()),
                resizable: payload.get("resizable").and_then(|v| v.as_bool()),
                skip_taskbar: payload.get("skipTaskbar").and_then(|v| v.as_bool()),
                reusable: payload.get("reusable").and_then(|v| v.as_bool()),
                shadow: payload.get("shadow").and_then(|v| v.as_bool()),
                focus,
                exclude_from_capture,
                ignore_cursor_events,
                opacity,
                max_windows: Some(max_windows),
                performance_profile: payload
                    .get("performanceProfile")
                    .and_then(|v| v.as_str())
                    .and_then(crate::memory::WindowPerformanceProfile::normalize_str)
                    .map(str::to_string),
            };
            // 合并 manifest 静态声明与插件保存的运行时布局覆盖（window.setLayout）
            let mut opts = opts;
            let mut merged_spec = declared_spec.clone();
            if let Some(state) = app.try_state::<crate::commands::AppState>() {
                if let Ok(cfg) = state.config.lock() {
                    let fc_key = crate::config::plugin_window_override_key(
                        plugin_id,
                        opts.feature_code.as_deref(),
                    );
                    if let Some(ov) = cfg
                        .plugin_window_overrides
                        .get(&fc_key)
                        .or_else(|| cfg.plugin_window_overrides.get(plugin_id))
                    {
                        merged_spec = window::merge_plugin_window_spec(&merged_spec, ov);
                    }
                }
            }
            let has_explicit_geom = opts.layout.anchor.is_some()
                || opts.layout.width.is_some()
                || opts.layout.width_percent.is_some()
                || opts.layout.height.is_some()
                || opts.layout.height_percent.is_some()
                || opts.layout.x.is_some()
                || opts.layout.y.is_some();
            if !has_explicit_geom {
                opts.layout = window::WindowLayoutSpec::from_spec(&merged_spec);
            }
            // 非几何类静态窗口属性无论是否传入自定义坐标均按需从 manifest 兜底继承
            if opts.hide_on_blur.is_none() {
                opts.hide_on_blur = merged_spec.hide_on_blur;
            }
            if opts.always_on_top.is_none() {
                opts.always_on_top = merged_spec.always_on_top;
            }
            if opts.transparent.is_none() {
                opts.transparent = merged_spec.transparent;
            }
            if opts.decorations.is_none() {
                opts.decorations = merged_spec.decorations;
            }
            if opts.resizable.is_none() {
                opts.resizable = merged_spec.resizable;
            }
            if opts.skip_taskbar.is_none() {
                opts.skip_taskbar = merged_spec.skip_taskbar;
            }
            if opts.reusable.is_none() {
                opts.reusable = merged_spec.reusable;
            }
            if opts.shadow.is_none() {
                opts.shadow = merged_spec.shadow;
            }
            if opts.focus.is_none() {
                opts.focus = merged_spec.focus;
            }
            if opts.exclude_from_capture.is_none() {
                opts.exclude_from_capture = merged_spec.exclude_from_capture;
            }
            if opts.ignore_cursor_events.is_none() {
                opts.ignore_cursor_events = merged_spec.ignore_cursor_events;
            }
            if opts.opacity.is_none() {
                opts.opacity = merged_spec.opacity;
            }
            if opts.display_target.is_none() {
                opts.display_target = merged_spec.display.clone();
            }
            if opts.performance_profile.is_none() {
                opts.performance_profile = merged_spec.performance_profile.clone();
            }
            if opts.exclude_from_capture == Some(true) || opts.ignore_cursor_events == Some(true) {
                verify_plugin_permission(paths, plugin_id, "window.overlay")?;
            }
            let above_taskbar = payload
                .get("aboveTaskbar")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let info = window::open_plugin_window(app, plugin_id, opts)?;
            if above_taskbar {
                let _ = window::set_plugin_window_above_taskbar(app, plugin_id, Some(&info.label), true);
            }
            Ok(serde_json::to_value(info)?)
        }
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
                app, plugin_id, label, always_on_top, above_taskbar,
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
                .ok_or_else(|| LukitError::InvalidPluginAction("window.showContextMenu 缺少 items 数组".into()))
                .and_then(|v| {
                    serde_json::from_value(v).map_err(|e| {
                        LukitError::InvalidPluginAction(format!("window.showContextMenu items 格式无效：{e}"))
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
            let msg_payload = payload
                .get("payload")
                .cloned()
                .unwrap_or(Value::Null);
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
                window::hide_launcher(app)?;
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
        "window.setLayout" => {
            let manifest = verify_plugin_permission(paths, plugin_id, "window.create")?;
            let feature_code = payload
                .get("featureCode")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let mode_str = payload
                .get("mode")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("custom");
            let valid_mode = window::validate_window_mode(mode_str)?;
            if valid_mode == "fullscreen-overlay" {
                verify_plugin_permission(paths, plugin_id, "window.overlay")?;
            }
            let ov = crate::plugin::manifest::PluginWindowSpec {
                mode: valid_mode.to_string(),
                entry: payload.get("entry").and_then(|v| v.as_str()).map(str::to_string),
                width: payload.get("width").and_then(|v| v.as_f64()),
                height: payload.get("height").and_then(|v| v.as_f64()),
                width_percent: payload.get("widthPercent").and_then(|v| v.as_f64()),
                height_percent: payload.get("heightPercent").and_then(|v| v.as_f64()),
                anchor: payload.get("anchor").and_then(|v| v.as_str()).map(str::to_string),
                x: payload.get("x").and_then(|v| v.as_f64()),
                y: payload.get("y").and_then(|v| v.as_f64()),
                x_percent: payload.get("xPercent").and_then(|v| v.as_f64()),
                y_percent: payload.get("yPercent").and_then(|v| v.as_f64()),
                offset_x: payload.get("offsetX").and_then(|v| v.as_f64()),
                offset_y: payload.get("offsetY").and_then(|v| v.as_f64()),
                margin: payload.get("margin").and_then(|v| v.as_f64()),
                transparent: payload.get("transparent").and_then(|v| v.as_bool()),
                always_on_top: payload.get("alwaysOnTop").and_then(|v| v.as_bool()),
                hide_on_blur: payload.get("hideOnBlur").and_then(|v| v.as_bool()),
                hide_main_window: payload.get("hideMainWindow").and_then(|v| v.as_bool()),
                decorations: payload.get("decorations").and_then(|v| v.as_bool()),
                resizable: payload.get("resizable").and_then(|v| v.as_bool()),
                skip_taskbar: payload.get("skipTaskbar").and_then(|v| v.as_bool()),
                reusable: payload.get("reusable").and_then(|v| v.as_bool()),
                shadow: payload.get("shadow").and_then(|v| v.as_bool()),
                focus: payload.get("focus").and_then(|v| v.as_bool()),
                exclude_from_capture: payload.get("excludeFromCapture").and_then(|v| v.as_bool()),
                ignore_cursor_events: payload.get("ignoreCursorEvents").and_then(|v| v.as_bool()),
                opacity: payload.get("opacity").and_then(|v| v.as_f64()),
                display: payload
                    .get("display")
                    .or_else(|| payload.get("displayId"))
                    .and_then(|v| v.as_str())
                    .map(str::to_string),
                performance_profile: payload
                    .get("performanceProfile")
                    .and_then(|v| v.as_str())
                    .and_then(crate::memory::WindowPerformanceProfile::normalize_str)
                    .map(str::to_string),
            };
            let key = crate::config::plugin_window_override_key(plugin_id, feature_code);
            let base_spec = feature_code
                .and_then(|fc| manifest.features.iter().find(|f| f.code == fc))
                .and_then(|f| f.window_mode.as_ref())
                .or(manifest.window_mode.as_ref())
                .cloned()
                .unwrap_or_else(crate::plugin::manifest::PluginWindowSpec::default_custom);
            let merged = window::merge_plugin_window_spec(&base_spec, &ov);

            let state = app.state::<crate::commands::AppState>();
            {
                let mut cfg = state.config.lock().map_err(|_| LukitError::StateLock)?;
                cfg.plugin_window_overrides.insert(key.clone(), ov);
                crate::config::save_config(paths, &cfg)?;
            }
            let label = payload.get("label").and_then(|v| v.as_str()).or(feature_code);
            let applied = window::apply_plugin_window_layout(app, plugin_id, label, &merged)?;
            Ok(json!({ "ok": true, "key": key, "applied": applied }))
        }
        "window.getLayout" => {
            load_enabled_manifest(paths, plugin_id)?;
            let feature_code = payload
                .get("featureCode")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let key = crate::config::plugin_window_override_key(plugin_id, feature_code);
            let state = app.state::<crate::commands::AppState>();
            let layout = state
                .config
                .lock()
                .map_err(|_| LukitError::StateLock)?
                .plugin_window_overrides
                .get(&key)
                .cloned();
            Ok(json!({ "key": key, "layout": layout }))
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
        "theme.get" => {
            load_enabled_manifest(paths, plugin_id)?;
            let state = app.state::<crate::commands::AppState>();
            let (theme, material) = {
                let cfg = state.config.lock().map_err(|_| LukitError::StateLock)?;
                (cfg.theme.clone(), cfg.material.clone())
            };
            Ok(json!({
                "theme": theme,
                "material": material,
            }))
        }
        "window.hideAndPaste" => {
            verify_plugin_permission(paths, plugin_id, "window.hideAndPaste")?;
            let keep_open = payload
                .get("keepOpen")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            if let Some(text) = payload.get("text").and_then(|v| v.as_str()) {
                let mut clipboard = arboard::Clipboard::new()
                    .map_err(|e| LukitError::Clipboard(e.to_string()))?;
                clipboard
                    .set_text(text.to_string())
                    .map_err(|e| LukitError::Clipboard(e.to_string()))?;
            } else if let Some(frame_id) = payload
                .get("frameId")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                let frame = crate::plugin::capture_frames::get_capture_frame(plugin_id, frame_id)
                    .ok_or_else(|| {
                        LukitError::InvalidPluginAction(format!(
                            "未找到或已过期的截屏帧：{frame_id}"
                        ))
                    })?;
                let (w, h, rgba) = if frame.format == "raw_rgba" {
                    (frame.width, frame.height, frame.bytes)
                } else {
                    super::system_io::decode_png_bytes_to_rgba(&frame.bytes)?
                };
                let mut clipboard = arboard::Clipboard::new()
                    .map_err(|e| LukitError::Clipboard(e.to_string()))?;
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
                let mut clipboard = arboard::Clipboard::new()
                    .map_err(|e| LukitError::Clipboard(e.to_string()))?;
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
                hide_windows_on_main_thread_sync(app, Some(plugin_id));
                let timeout_ms = payload
                    .get("delayMs")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(400)
                    .clamp(40, 1500);
                let _ = window::wait_for_external_foreground(timeout_ms);
                simulate_paste()?;
                pasted = true;
            } else if paste_while_open {
                if restore_external_foreground_on_main_thread_sync(app) {
                    let timeout_ms = payload
                        .get("delayMs")
                        .and_then(|v| v.as_u64())
                        .unwrap_or(300)
                        .clamp(40, 1500);
                    let _ = window::wait_for_external_foreground(timeout_ms);
                    simulate_paste()?;
                    pasted = true;
                }
            }
            Ok(json!({ "ok": true, "keepOpen": keep_open, "pasted": pasted }))
        }
        "clipboardHistory.list" => {
            verify_plugin_permission(paths, plugin_id, "clipboardHistory.read")?;
            let limit = payload.get("limit").and_then(|v| v.as_u64()).unwrap_or(50) as usize;
            let offset = payload.get("offset").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
            let kind = payload.get("kind").and_then(|v| v.as_str());
            let (items, total) = history.list(limit, offset, kind)?;
            Ok(json!({ "items": items, "total": total }))
        }
        "clipboardHistory.search" => {
            verify_plugin_permission(paths, plugin_id, "clipboardHistory.read")?;
            let query = payload.get("query").and_then(|v| v.as_str()).unwrap_or("");
            let limit = payload.get("limit").and_then(|v| v.as_u64()).unwrap_or(50) as usize;
            let items = history.search(query, limit)?;
            Ok(json!({ "items": items }))
        }
        "clipboardHistory.getImage" => {
            verify_plugin_permission(paths, plugin_id, "clipboardHistory.read")?;
            let id = payload
                .get("id")
                .and_then(|v| v.as_str())
                .ok_or_else(|| LukitError::InvalidPluginAction("缺少剪贴板记录 id".into()))?;
            let save_to_blob = payload
                .get("saveToBlob")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty());
            if let Some(key) = save_to_blob {
                verify_plugin_permission(paths, plugin_id, "storage.write")?;
                validate_blob_key(key)?;
            }
            let default_encoding = if save_to_blob.is_some() {
                ImageEncoding::None
            } else {
                ImageEncoding::Both
            };
            let encoding = parse_image_encoding(&payload, default_encoding);
            let full = payload
                .get("full")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let file_index = payload
                .get("fileIndex")
                .and_then(|v| v.as_u64())
                .map(|v| v as usize);
            let preview = history.get_image_preview(id, !full, file_index)?;
            let mut obj = serde_json::Map::new();
            obj.insert("id".into(), json!(id));
            obj.insert("width".into(), json!(preview.width));
            obj.insert("height".into(), json!(preview.height));
            obj.insert("mime".into(), json!(preview.mime));
            obj.insert("sizeBytes".into(), json!(preview.bytes.len()));
            if let Some(key) = save_to_blob {
                let (_, total) = write_plugin_blob_bytes(paths, plugin_id, key, &preview.bytes)?;
                obj.insert("blobKey".into(), json!(key));
                obj.insert("blobTotalBytes".into(), json!(total));
            }
            attach_encoded_image(&mut obj, &preview.mime, &preview.bytes, encoding);
            Ok(Value::Object(obj))
        }
        "clipboardHistory.pin" => {
            verify_plugin_permission(paths, plugin_id, "clipboardHistory.write")?;
            let id = payload
                .get("id")
                .and_then(|v| v.as_str())
                .ok_or_else(|| LukitError::InvalidPluginAction("缺少剪贴板记录 id".into()))?;
            let pinned = payload
                .get("pinned")
                .and_then(|v| v.as_bool())
                .unwrap_or(true);
            let item = history.set_pinned(id, pinned)?;
            Ok(json!({ "item": item }))
        }
        "clipboardHistory.delete" => {
            verify_plugin_permission(paths, plugin_id, "clipboardHistory.write")?;
            let id = payload
                .get("id")
                .and_then(|v| v.as_str())
                .ok_or_else(|| LukitError::InvalidPluginAction("缺少剪贴板记录 id".into()))?;
            let deleted = history.delete(id)?;
            Ok(json!({ "ok": deleted }))
        }
        "clipboardHistory.clear" => {
            verify_plugin_permission(paths, plugin_id, "clipboardHistory.write")?;
            let include_pinned = payload
                .get("includePinned")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let removed = history.clear(include_pinned)?;
            Ok(json!({ "removed": removed }))
        }
        "clipboardHistory.copy" => {
            verify_plugin_permission(paths, plugin_id, "clipboardHistory.read")?;
            let id = payload
                .get("id")
                .and_then(|v| v.as_str())
                .ok_or_else(|| LukitError::InvalidPluginAction("缺少剪贴板记录 id".into()))?;
            let item = history.restore_item_to_clipboard(id)?;
            Ok(json!({ "ok": true, "kind": item.kind }))
        }
        "clipboardHistory.paste" => {
            verify_plugin_permission(paths, plugin_id, "clipboardHistory.read")?;
            verify_plugin_permission(paths, plugin_id, "window.hideAndPaste")?;
            let keep_open = payload
                .get("keepOpen")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let id = payload
                .get("id")
                .and_then(|v| v.as_str())
                .ok_or_else(|| LukitError::InvalidPluginAction("缺少剪贴板记录 id".into()))?;
            let _item = history.restore_item_to_clipboard(id)?;
            let paste_while_open = payload
                .get("pasteWhileOpen")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let mut pasted = false;
            if !keep_open {
                hide_windows_on_main_thread_sync(app, Some(plugin_id));
                let timeout_ms = payload
                    .get("delayMs")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(400)
                    .clamp(40, 1500);
                let _ = window::wait_for_external_foreground(timeout_ms);
                simulate_paste()?;
                pasted = true;
            } else if paste_while_open {
                if restore_external_foreground_on_main_thread_sync(app) {
                    let timeout_ms = payload
                        .get("delayMs")
                        .and_then(|v| v.as_u64())
                        .unwrap_or(300)
                        .clamp(40, 1500);
                    let _ = window::wait_for_external_foreground(timeout_ms);
                    simulate_paste()?;
                    pasted = true;
                }
            }
            Ok(json!({ "ok": true, "keepOpen": keep_open, "pasted": pasted }))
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
        "screen.capture" => {
            verify_plugin_permission(paths, plugin_id, "screen.capture")?;
            let hide_window = payload
                .get("hideWindow")
                .and_then(|v| v.as_bool())
                .unwrap_or(true);
            let restore_window = payload
                .get("restoreWindow")
                .and_then(|v| v.as_bool())
                .unwrap_or(true);
            let interactive = payload
                .get("interactive")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let explicit_region = parse_capture_region(&payload);
            let display_id_param = payload
                .get("displayId")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let target_param = payload
                .get("target")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty());

            // 在隐藏窗口前采集光标与多屏布局快照，确保多屏与高分屏对齐准确
            let snapshot = window::list_displays_snapshot(app);

            let (resolved_target, resolved_display_id, resolved_bounds, resolved_scale, cap_region) =
                if let Some(r) = explicit_region {
                    let cx = r.x.saturating_add((r.width / 2) as i32);
                    let cy = r.y.saturating_add((r.height / 2) as i32);
                    let matched = snapshot.displays.iter().find(|d| {
                        cx >= d.bounds.x
                            && cx < d.bounds.x.saturating_add(d.bounds.width as i32)
                            && cy >= d.bounds.y
                            && cy < d.bounds.y.saturating_add(d.bounds.height as i32)
                    });
                    let scale = matched
                        .or_else(|| snapshot.displays.iter().find(|d| d.is_primary))
                        .map(|d| d.scale_factor)
                        .unwrap_or(1.0);
                    let bounds = window::DisplayRect {
                        x: r.x,
                        y: r.y,
                        width: r.width,
                        height: r.height,
                    };
                    (
                        "region".to_string(),
                        matched.map(|d| d.id.clone()),
                        bounds,
                        scale,
                        Some(r),
                    )
                } else {
                    let selector = match (target_param, display_id_param) {
                        (Some(t), Some(did)) if t.eq_ignore_ascii_case("display") => Some(did),
                        (Some(t), _) => Some(t),
                        (None, Some(did)) => Some(did),
                        (None, None) => Some("cursor"),
                    };
                    let target_label = if target_param
                        .map(|t| t.eq_ignore_ascii_case("virtual"))
                        .unwrap_or(false)
                    {
                        "virtual"
                    } else if target_param
                        .map(|t| t.eq_ignore_ascii_case("primary"))
                        .unwrap_or(false)
                    {
                        "primary"
                    } else if display_id_param.is_some() {
                        "display"
                    } else {
                        "cursor"
                    };

                    if let Some(resolved) = window::resolve_display_target(&snapshot, selector) {
                        let b = resolved.bounds;
                        let cr = if interactive {
                            None
                        } else {
                            Some(CaptureRegion {
                                x: b.x,
                                y: b.y,
                                width: b.width,
                                height: b.height,
                            })
                        };
                        (
                            target_label.to_string(),
                            resolved.id,
                            b,
                            resolved.scale_factor,
                            cr,
                        )
                    } else {
                        let vb = snapshot.virtual_bounds;
                        (
                            "virtual".to_string(),
                            None,
                            vb,
                            1.0,
                            None,
                        )
                    }
                };

            let compression = parse_png_compression(&payload, PngCompression::Fast);
            let capture_format = parse_capture_format(&payload);
            let save_to_blob = payload
                .get("saveToBlob")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            if let Some(ref key) = save_to_blob {
                verify_plugin_permission(paths, plugin_id, "storage.write")?;
                validate_blob_key(key)?;
            }
            let default_encoding = if save_to_blob.is_some() {
                ImageEncoding::None
            } else if capture_format == CaptureFormat::RawRgba {
                ImageEncoding::Frame
            } else {
                ImageEncoding::DataUrl
            };
            let encoding = parse_image_encoding(&payload, default_encoding);
            let hide_delay_ms = payload
                .get("hideDelayMs")
                .and_then(|v| v.as_u64())
                .unwrap_or(40)
                .clamp(0, 1000);

            let was_visible = if hide_window {
                hide_windows_on_main_thread_sync(app, None)
            } else {
                false
            };

            let app_for_cap = app.clone();
            let result = tauri::async_runtime::spawn_blocking(move || {
                if was_visible {
                    // 仅当隐藏前确实可见时才轮询等待窗口隐藏完成，并留出极短合成器刷新余量（默认 40ms，替代硬编码 160ms）
                    let poll_deadline =
                        std::time::Instant::now() + Duration::from_millis(60);
                    while std::time::Instant::now() < poll_deadline {
                        let still_visible = app_for_cap
                            .get_webview_window(window::MAIN_WINDOW_LABEL)
                            .and_then(|w| w.is_visible().ok())
                            .unwrap_or(false);
                        if !still_visible {
                            break;
                        }
                        std::thread::sleep(Duration::from_millis(8));
                    }
                    if hide_delay_ms > 0 {
                        std::thread::sleep(Duration::from_millis(hide_delay_ms));
                    }
                }
                match capture_format {
                    CaptureFormat::Png => capture_screen_png_bytes(cap_region, interactive, compression),
                    CaptureFormat::RawRgba => capture_screen_raw_rgba_bytes(cap_region, interactive),
                }
            })
            .await
            .map_err(|e| LukitError::InvalidPluginAction(format!("截屏后台任务异常：{e}")))?;

            if hide_window && restore_window && was_visible {
                let app_for_main = app.clone();
                let _ = app.run_on_main_thread(move || {
                    let _ = window::show_launcher(&app_for_main);
                });
            }

            let (width, height, cap_bytes) = result?;
            let (mime, format_str) = match capture_format {
                CaptureFormat::Png => ("image/png", "png"),
                CaptureFormat::RawRgba => ("application/octet-stream", "raw_rgba"),
            };
            let final_bounds = if interactive {
                window::DisplayRect {
                    x: resolved_bounds.x,
                    y: resolved_bounds.y,
                    width,
                    height,
                }
            } else {
                resolved_bounds
            };

            let mut obj = serde_json::Map::new();
            obj.insert("width".into(), json!(width));
            obj.insert("height".into(), json!(height));
            obj.insert("mime".into(), json!(mime));
            obj.insert("format".into(), json!(format_str));
            obj.insert("sizeBytes".into(), json!(cap_bytes.len()));
            obj.insert("target".into(), json!(resolved_target));
            obj.insert("displayId".into(), json!(resolved_display_id));
            obj.insert("scaleFactor".into(), json!(resolved_scale));
            obj.insert("bounds".into(), json!(final_bounds));
            obj.insert("displays".into(), json!(snapshot.displays));

            if let Some(ref key) = save_to_blob {
                let (_, total) = write_plugin_blob_bytes(paths, plugin_id, key, &cap_bytes)?;
                obj.insert("blobKey".into(), json!(key));
                obj.insert("blobTotalBytes".into(), json!(total));
            }
            if encoding == ImageEncoding::Frame {
                let (frame_id, total_bytes) = crate::plugin::capture_frames::put_capture_frame(
                    plugin_id,
                    width,
                    height,
                    mime,
                    format_str,
                    cap_bytes,
                );
                let frame_url = crate::plugin::protocol::build_plugin_entry_url(
                    plugin_id,
                    &format!("_capture/{frame_id}"),
                );
                obj.insert("frameId".into(), json!(frame_id));
                obj.insert("frameUrl".into(), json!(frame_url));
                obj.insert("frameTotalBytes".into(), json!(total_bytes));
            } else {
                attach_encoded_image(&mut obj, mime, &cap_bytes, encoding);
            }
            Ok(Value::Object(obj))
        }
        "screen.getCursor" => {
            load_enabled_manifest(paths, plugin_id)?;
            let snapshot = window::list_displays_snapshot(app);
            let cursor_val = snapshot
                .cursor
                .map(|(x, y)| json!({ "x": x, "y": y }))
                .unwrap_or(Value::Null);
            Ok(json!({
                "cursor": cursor_val,
                "cursorDisplayId": snapshot.cursor_display_id,
            }))
        }
        "screen.cropFrame" => {
            verify_plugin_permission(paths, plugin_id, "screen.capture")?;
            let frame_id = payload
                .get("frameId")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| LukitError::InvalidPluginAction("screen.cropFrame 缺少 frameId".into()))?;
            let x = payload.get("x").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
            let y = payload.get("y").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
            let width = payload
                .get("width")
                .and_then(|v| v.as_u64())
                .ok_or_else(|| LukitError::InvalidPluginAction("screen.cropFrame 缺少 width".into()))?
                as u32;
            let height = payload
                .get("height")
                .and_then(|v| v.as_u64())
                .ok_or_else(|| LukitError::InvalidPluginAction("screen.cropFrame 缺少 height".into()))?
                as u32;
            let frame = crate::plugin::capture_frames::get_capture_frame(plugin_id, frame_id)
                .ok_or_else(|| {
                    LukitError::InvalidPluginAction(format!("未找到或已过期的截屏帧：{frame_id}"))
                })?;
            let (src_w, src_h, src_rgba) = if frame.format == "raw_rgba" {
                (frame.width, frame.height, frame.bytes)
            } else {
                decode_png_bytes_to_rgba(&frame.bytes)?
            };
            let (out_w, out_h, cropped_rgba) =
                crate::plugin::capture_frames::crop_rgba_bytes(src_w, src_h, &src_rgba, x, y, width, height)
                    .map_err(LukitError::InvalidPluginAction)?;
            let size_bytes = cropped_rgba.len();
            let (new_frame_id, total_bytes) = crate::plugin::capture_frames::put_capture_frame(
                plugin_id,
                out_w,
                out_h,
                "application/octet-stream",
                "raw_rgba",
                cropped_rgba,
            );
            let frame_url = crate::plugin::protocol::build_plugin_entry_url(
                plugin_id,
                &format!("_capture/{new_frame_id}"),
            );
            Ok(json!({
                "frameId": new_frame_id,
                "frameUrl": frame_url,
                "width": out_w,
                "height": out_h,
                "format": "raw_rgba",
                "mime": "application/octet-stream",
                "sizeBytes": size_bytes,
                "frameTotalBytes": total_bytes,
            }))
        }
        "screen.releaseFrame" => {
            verify_plugin_permission(paths, plugin_id, "screen.capture")?;
            let all = payload.get("all").and_then(|v| v.as_bool()).unwrap_or(false);
            let frame_id = if all {
                None
            } else {
                payload.get("frameId").and_then(|v| v.as_str())
            };
            let released = crate::plugin::capture_frames::release_capture_frame(plugin_id, frame_id);
            Ok(json!({ "ok": true, "released": released }))
        }
        "screen.listWindows" => {
            verify_plugin_permission(paths, plugin_id, "screen.capture")?;
            let include_minimized = payload
                .get("includeMinimized")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let windows = tauri::async_runtime::spawn_blocking(move || {
                list_desktop_windows(include_minimized)
            })
            .await
            .map_err(|e| LukitError::InvalidPluginAction(format!("窗口枚举任务异常：{e}")))?;
            Ok(json!({ "windows": windows }))
        }
        "screen.inspectElementAt" => {
            verify_plugin_permission(paths, plugin_id, "screen.capture")?;
            let x = payload
                .get("x")
                .and_then(|v| v.as_i64())
                .ok_or_else(|| LukitError::InvalidPluginAction("screen.inspectElementAt 缺少坐标 x".into()))?
                as i32;
            let y = payload
                .get("y")
                .and_then(|v| v.as_i64())
                .ok_or_else(|| LukitError::InvalidPluginAction("screen.inspectElementAt 缺少坐标 y".into()))?
                as i32;
            let element = tauri::async_runtime::spawn_blocking(move || inspect_element_at(x, y))
                .await
                .map_err(|e| LukitError::InvalidPluginAction(format!("元素探测任务异常：{e}")))?;
            Ok(json!({ "element": element }))
        }
        "ocr.recognize" => {
            verify_plugin_permission(paths, plugin_id, "ocr.read")?;
            let lang = payload
                .get("lang")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);

            // 支持四种输入来源：零拷贝 frameId | 私有 Blob blobKey | base64 | dataUrl
            let (width, height, rgba) = if let Some(frame_id) = payload
                .get("frameId")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                let frame = crate::plugin::capture_frames::get_capture_frame(plugin_id, frame_id)
                    .ok_or_else(|| {
                        LukitError::InvalidPluginAction(format!(
                            "未找到或已过期的截屏帧：{frame_id}"
                        ))
                    })?;
                if frame.format == "raw_rgba" {
                    (frame.width, frame.height, frame.bytes)
                } else {
                    decode_png_bytes_to_rgba(&frame.bytes)?
                }
            } else if let Some(blob_key) = payload
                .get("blobKey")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                verify_plugin_permission(paths, plugin_id, "storage.read")?;
                validate_blob_key(blob_key)?;
                let blob_path = paths.plugin_blobs_dir(plugin_id).join(blob_key);
                let bytes = fs::read(&blob_path).map_err(|_| {
                    LukitError::InvalidPluginAction(format!("未找到指定 Blob：{blob_key}"))
                })?;
                decode_png_bytes_to_rgba(&bytes)?
            } else if let Some(raw_b64) = payload
                .get("dataUrl")
                .or_else(|| payload.get("base64"))
                .and_then(|v| v.as_str())
                .filter(|s| !s.trim().is_empty())
            {
                let clean = strip_base64_prefix(raw_b64);
                let bytes = BASE64_STANDARD.decode(clean).map_err(|e| {
                    LukitError::InvalidPluginAction(format!("OCR 图片 Base64 解码失败：{e}"))
                })?;
                decode_png_bytes_to_rgba(&bytes)?
            } else {
                return Err(LukitError::InvalidPluginAction(
                    "ocr.recognize 必须传入 frameId、blobKey、base64 或 dataUrl 之一".into(),
                ));
            };

            let res = tauri::async_runtime::spawn_blocking(move || {
                ocr::recognize_rgba(width, height, &rgba, lang.as_deref())
            })
            .await
            .map_err(|e| LukitError::InvalidPluginAction(format!("OCR 后台任务异常：{e}")))??;
            Ok(serde_json::to_value(res)?)
        }
        "input.sendWheel" => {
            verify_plugin_permission(paths, plugin_id, "input.simulate")?;
            let x = payload.get("x").and_then(|v| v.as_i64()).map(|v| v as i32);
            let y = payload.get("y").and_then(|v| v.as_i64()).map(|v| v as i32);
            let delta_y = payload
                .get("deltaY")
                .and_then(|v| v.as_i64())
                .unwrap_or(0) as i32;
            let delta_x = payload
                .get("deltaX")
                .and_then(|v| v.as_i64())
                .unwrap_or(0) as i32;
            tauri::async_runtime::spawn_blocking(move || simulate_mouse_wheel(x, y, delta_y, delta_x))
                .await
                .map_err(|e| LukitError::InvalidPluginAction(format!("滚轮注入任务异常：{e}")))??;
            Ok(json!({ "ok": true, "deltaY": delta_y, "deltaX": delta_x }))
        }
        "fs.pickDirectory" => {
            let manifest = load_enabled_manifest(paths, plugin_id)?;
            let allowed = manifest
                .permissions
                .iter()
                .any(|p| p == "dialog.saveFile" || p == "fs.write");
            if !allowed {
                return Err(LukitError::PermissionDenied {
                    plugin_id: plugin_id.to_string(),
                    permission: "fs.write".to_string(),
                });
            }
            let title = payload
                .get("title")
                .and_then(|v| v.as_str())
                .map(str::to_string);
            let picked = tauri::async_runtime::spawn_blocking(move || pick_directory(title.as_deref()))
                .await
                .map_err(|e| LukitError::InvalidPluginAction(format!("目录选择框异常：{e}")))??;
            match picked {
                Some(dir) => {
                    let entry = register_authorized_dir(paths, plugin_id, &dir)?;
                    Ok(json!({
                        "canceled": false,
                        "dirId": entry.dir_id,
                        "path": entry.path,
                        "name": entry.name,
                        "createdAt": entry.created_at,
                    }))
                }
                None => Ok(json!({ "canceled": true })),
            }
        }
        "fs.listAuthorizedDirs" => {
            let manifest = load_enabled_manifest(paths, plugin_id)?;
            let allowed = manifest
                .permissions
                .iter()
                .any(|p| p == "fs.read" || p == "fs.write");
            if !allowed {
                return Err(LukitError::PermissionDenied {
                    plugin_id: plugin_id.to_string(),
                    permission: "fs.read".to_string(),
                });
            }
            let items = list_authorized_dirs(paths, plugin_id)?;
            Ok(json!({ "items": items }))
        }
        "fs.revokeDirectory" => {
            verify_plugin_permission(paths, plugin_id, "fs.write")?;
            let dir_id = payload
                .get("dirId")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| LukitError::InvalidPluginAction("fs.revokeDirectory 缺少 dirId".into()))?;
            let revoked = revoke_authorized_dir(paths, plugin_id, dir_id)?;
            Ok(json!({ "ok": true, "revoked": revoked }))
        }
        "fs.writeAuthorizedFile" => {
            verify_plugin_permission(paths, plugin_id, "fs.write")?;
            let dir_id = payload
                .get("dirId")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| LukitError::InvalidPluginAction("fs.writeAuthorizedFile 缺少 dirId".into()))?;
            let file_name = payload
                .get("fileName")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| LukitError::InvalidPluginAction("fs.writeAuthorizedFile 缺少 fileName".into()))?;
            let overwrite = payload
                .get("overwrite")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);

            let bytes: Vec<u8> = if let Some(frame_id) = payload
                .get("frameId")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                let frame = crate::plugin::capture_frames::get_capture_frame(plugin_id, frame_id)
                    .ok_or_else(|| {
                        LukitError::InvalidPluginAction(format!("未找到或已过期的截屏帧：{frame_id}"))
                    })?;
                if frame.format == "raw_rgba" {
                    rgba_to_png_bytes_with_compression(
                        frame.width,
                        frame.height,
                        &frame.bytes,
                        PngCompression::Balanced,
                    )?
                } else {
                    frame.bytes
                }
            } else if let Some(raw_b64) = payload
                .get("dataUrl")
                .or_else(|| payload.get("base64"))
                .and_then(|v| v.as_str())
            {
                let clean = strip_base64_prefix(raw_b64);
                BASE64_STANDARD.decode(clean).map_err(|e| {
                    LukitError::InvalidPluginAction(format!("Base64 解码失败：{e}"))
                })?
            } else if let Some(text) = payload.get("text").and_then(|v| v.as_str()) {
                text.as_bytes().to_vec()
            } else {
                return Err(LukitError::InvalidPluginAction(
                    "fs.writeAuthorizedFile 必须传入 frameId、base64、dataUrl 或 text".into(),
                ));
            };

            let (path, final_name, written) = write_file_in_authorized_dir(
                paths,
                plugin_id,
                dir_id,
                file_name,
                &bytes,
                overwrite,
            )?;
            Ok(json!({
                "ok": true,
                "path": path.to_string_lossy(),
                "fileName": final_name,
                "bytesWritten": written,
            }))
        }
        "sidecar.spawn" | "sidecar.ensure" => {
            let manifest = verify_plugin_permission(paths, plugin_id, "sidecar.exec")?;
            let spec = manifest.sidecar.ok_or_else(|| {
                LukitError::InvalidPluginAction("该插件未在 manifest.json 中声明 sidecar".into())
            })?;
            let args: Vec<String> = payload
                .get("args")
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|v| v.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default();
            let env_map: std::collections::HashMap<String, String> = payload
                .get("env")
                .and_then(|v| v.as_object())
                .map(|obj| {
                    obj.iter()
                        .filter_map(|(k, v)| v.as_str().map(|s| (k.clone(), s.to_string())))
                        .collect()
                })
                .unwrap_or_default();
            let runtime_events: Vec<String> = payload
                .get("events")
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|v| v.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default();
            let restart_policy = crate::plugin::sidecar_sessions::SidecarRestartPolicy::parse(
                payload.get("restartPolicy").and_then(|v| v.as_str()),
            );
            let info = if action == "sidecar.ensure" {
                crate::plugin::sidecar_sessions::ensure_sidecar_session(
                    app,
                    paths,
                    plugin_id,
                    &spec,
                    &args,
                    &env_map,
                    restart_policy,
                    &runtime_events,
                )?
            } else {
                crate::plugin::sidecar_sessions::spawn_sidecar_session_with_events(
                    app,
                    paths,
                    plugin_id,
                    &spec,
                    &args,
                    &env_map,
                    restart_policy,
                    &runtime_events,
                )?
            };
            Ok(serde_json::to_value(info)?)
        }
        "sidecar.send" => {
            verify_plugin_permission(paths, plugin_id, "sidecar.exec")?;
            let session_id = payload
                .get("sessionId")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| LukitError::InvalidPluginAction("sidecar.send 缺少 sessionId".into()))?;
            let line = if let Some(s) = payload.get("data").and_then(|v| v.as_str()) {
                s.to_string()
            } else if let Some(j) = payload.get("json") {
                serde_json::to_string(j)?
            } else {
                return Err(LukitError::InvalidPluginAction(
                    "sidecar.send 必须传入 data 或 json".into(),
                ));
            };
            crate::plugin::sidecar_sessions::send_sidecar_session(plugin_id, session_id, &line)?;
            Ok(json!({ "ok": true, "sessionId": session_id }))
        }
        "sidecar.kill" => {
            verify_plugin_permission(paths, plugin_id, "sidecar.exec")?;
            let session_id = payload.get("sessionId").and_then(|v| v.as_str());
            let killed = crate::plugin::sidecar_sessions::kill_sidecar_sessions(plugin_id, session_id);
            Ok(json!({ "ok": true, "killed": killed }))
        }
        "sidecar.list" => {
            verify_plugin_permission(paths, plugin_id, "sidecar.exec")?;
            let items = crate::plugin::sidecar_sessions::list_sidecar_sessions(plugin_id);
            Ok(json!({ "items": items }))
        }
        _ => dispatch_plugin_action(paths, plugin_id, action, payload),
    }
}
