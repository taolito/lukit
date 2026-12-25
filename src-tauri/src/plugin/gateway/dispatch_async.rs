use super::system_io::{capture_screen_raw_rgba_bytes, inspect_element_at, list_desktop_windows, parse_capture_format, CaptureFormat};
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
            };
            // 若调用方未显式传入尺寸/锚点，自动合并该插件保存的运行时布局覆盖（window.setLayout）
            let mut opts = opts;
            let has_explicit_geom = opts.layout.anchor.is_some()
                || opts.layout.width.is_some()
                || opts.layout.width_percent.is_some()
                || opts.layout.height.is_some()
                || opts.layout.height_percent.is_some()
                || opts.layout.x.is_some()
                || opts.layout.y.is_some();
            if !has_explicit_geom {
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
                opts.layout = window::WindowLayoutSpec::from_spec(&merged_spec);
                if opts.hide_on_blur.is_none() {
                    opts.hide_on_blur = merged_spec.hide_on_blur;
                }
                if opts.always_on_top.is_none() {
                    opts.always_on_top = merged_spec.always_on_top;
                }
                if opts.transparent.is_none() {
                    opts.transparent = merged_spec.transparent;
                }
                if opts.reusable.is_none() {
                    opts.reusable = merged_spec.reusable;
                }
                if opts.shadow.is_none() {
                    opts.shadow = merged_spec.shadow;
                }
            }
            let info = window::open_plugin_window(app, plugin_id, opts)?;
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
            let info = window::set_plugin_window_bounds(app, plugin_id, label, x, y, width, height)?;
            Ok(serde_json::to_value(info)?)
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
            let applied =
                window::set_plugin_window_always_on_top(app, plugin_id, label, always_on_top)?;
            Ok(json!({ "ok": true, "alwaysOnTop": applied }))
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
            window::hide_launcher(app)?;
            Ok(json!({ "ok": true }))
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
        _ => dispatch_plugin_action(paths, plugin_id, action, payload),
    }
}

