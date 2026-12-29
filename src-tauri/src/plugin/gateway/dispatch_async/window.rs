use std::borrow::Cow;

use serde_json::{json, Value};
use tauri::{AppHandle, Manager};

use crate::error::{LukitError, LukitResult};
use crate::paths::LukitPaths;
use crate::window;

use super::super::system_io::{self, decode_image_base64_to_rgba,
    hide_windows_on_main_thread_sync, restore_external_foreground_on_main_thread_sync,
    simulate_paste,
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
        "window.open" | "window.prewarm" => {
            let is_prewarm = action == "window.prewarm";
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
                params: payload.get("params").cloned(),
                silent_prewarm: is_prewarm,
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
            if is_prewarm {
                opts.reusable = Some(true);
                opts.hide_main_window = false;
                opts.focus = Some(false);
            }
            if opts.exclude_from_capture == Some(true) || opts.ignore_cursor_events == Some(true) {
                verify_plugin_permission(paths, plugin_id, "window.overlay")?;
            }
            let above_taskbar = payload
                .get("aboveTaskbar")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let info = window::open_plugin_window(app, plugin_id, opts)?;
            if above_taskbar && !is_prewarm {
                let _ = window::set_plugin_window_above_taskbar(app, plugin_id, Some(&info.label), true);
            }
            Ok(serde_json::to_value(info)?)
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
                let crop_region = system_io::parse_frame_crop_region(&payload)?;
                let (w, h, rgba) = system_io::resolve_frame_rgba(plugin_id, frame_id, crop_region)?;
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
            let title = payload
                .get("title")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let win = window::resolve_owned_plugin_window(app, plugin_id, label)?;
            win.set_title(title)
                .map_err(|e| LukitError::InvalidPluginAction(format!("设置窗口标题失败：{e}")))?;
            Ok(json!({ "ok": true }))
        }
        _ => Err(LukitError::InvalidPluginAction(format!("未知的插件动作：{action}"))),
    }
}
