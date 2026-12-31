use serde_json::{json, Value};
use tauri::{AppHandle, Manager};

use crate::error::{LukitError, LukitResult};
use crate::paths::LukitPaths;
use crate::window;

use super::super::super::{load_enabled_manifest, verify_plugin_permission};

pub(super) fn handle(
    app: &AppHandle,
    paths: &LukitPaths,
    plugin_id: &str,
    action: &str,
    payload: Value,
) -> LukitResult<Value> {
    match action {
        "window.setLayout" => {
            let manifest = verify_plugin_permission(paths, plugin_id, "window.create")?;
            let feature_code = payload
                .get("featureCode")
                .and_then(|v| v.as_str())
                .or_else(|| payload.get("pageId").and_then(|v| v.as_str()))
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let base_spec = feature_code
                .and_then(|fc| {
                    manifest
                        .pages
                        .iter()
                        .find(|p| p.id.trim() == fc && p.kind.trim().eq_ignore_ascii_case("window"))
                        .and_then(|p| p.window_mode.as_ref())
                })
                .or_else(|| {
                    feature_code
                        .and_then(|fc| manifest.features.iter().find(|f| f.code == fc))
                        .and_then(|f| f.window_mode.as_ref())
                })
                .or(manifest.window_mode.as_ref())
                .cloned()
                .unwrap_or_else(crate::plugin::manifest::PluginWindowSpec::default_custom);
            let mode_str = payload
                .get("mode")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(base_spec.mode.as_str());
            let valid_mode = window::validate_window_mode(mode_str)?;
            let exclude_from_capture = payload.get("excludeFromCapture").and_then(|v| v.as_bool());
            let ignore_cursor_events = payload.get("ignoreCursorEvents").and_then(|v| v.as_bool());
            if valid_mode == "fullscreen-overlay"
                || exclude_from_capture == Some(true)
                || ignore_cursor_events == Some(true)
            {
                verify_plugin_permission(paths, plugin_id, "window.overlay")?;
            }
            let entry = match payload
                .get("entry")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                Some(raw_entry) => {
                    if !crate::plugin::manifest::is_safe_relative_entry(raw_entry) {
                        return Err(LukitError::InvalidPluginAction(
                            "window.setLayout 的 entry 路径不安全".to_string(),
                        ));
                    }
                    Some(raw_entry.to_string())
                }
                None => None,
            };
            let manifest_allows_taskbar = base_spec.skip_taskbar == Some(false);
            let requested_skip_taskbar = payload.get("skipTaskbar").and_then(|v| v.as_bool());
            let effective_skip_taskbar = if manifest_allows_taskbar {
                requested_skip_taskbar
            } else if requested_skip_taskbar == Some(false) {
                Some(true)
            } else {
                requested_skip_taskbar
            };
            let ov = crate::plugin::manifest::PluginWindowSpec {
                mode: valid_mode.to_string(),
                entry,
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
                hide_on_blur: if effective_skip_taskbar == Some(false)
                    || (manifest_allows_taskbar && effective_skip_taskbar.is_none())
                {
                    Some(false)
                } else {
                    payload.get("hideOnBlur").and_then(|v| v.as_bool())
                },
                hide_main_window: payload.get("hideMainWindow").and_then(|v| v.as_bool()),
                decorations: payload.get("decorations").and_then(|v| v.as_bool()),
                resizable: payload.get("resizable").and_then(|v| v.as_bool()),
                skip_taskbar: effective_skip_taskbar,
                taskbar_group: if manifest_allows_taskbar {
                    payload
                        .get("taskbarGroup")
                        .and_then(|v| v.as_str())
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string)
                } else {
                    None
                },
                taskbar_icon: if manifest_allows_taskbar {
                    payload
                        .get("taskbarIcon")
                        .and_then(|v| v.as_str())
                        .map(str::trim)
                        .filter(|s| !s.is_empty() && crate::plugin::manifest::is_safe_relative_entry(s))
                        .map(str::to_string)
                } else {
                    None
                },
                reusable: payload.get("reusable").and_then(|v| v.as_bool()),
                shadow: payload.get("shadow").and_then(|v| v.as_bool()),
                focus: payload.get("focus").and_then(|v| v.as_bool()),
                exclude_from_capture,
                ignore_cursor_events,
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
                .or_else(|| payload.get("pageId").and_then(|v| v.as_str()))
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
        _ => Err(LukitError::InvalidPluginAction(format!(
            "未知的窗口布局动作：{action}"
        ))),
    }
}
