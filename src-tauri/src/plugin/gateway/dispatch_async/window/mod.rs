mod controls;
mod layout;

use serde_json::{json, Value};
use tauri::{AppHandle, Manager};

use crate::error::{LukitError, LukitResult};
use crate::paths::LukitPaths;
use crate::window;

use super::super::{load_enabled_manifest, verify_plugin_permission};

pub(in crate::plugin::gateway::dispatch_async) async fn handle(
    app: &AppHandle,
    paths: &LukitPaths,
    plugin_id: &str,
    action: &str,
    payload: Value,
) -> LukitResult<Value> {
    match action {
        "window.open" | "window.prewarm" => {
            handle_open_or_prewarm(app, paths, plugin_id, action == "window.prewarm", payload)
        }
        "window.setLayout" | "window.getLayout" => {
            layout::handle(app, paths, plugin_id, action, payload)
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
        _ => controls::handle(app, paths, plugin_id, action, payload).await,
    }
}

fn handle_open_or_prewarm(
    app: &AppHandle,
    paths: &LukitPaths,
    plugin_id: &str,
    is_prewarm: bool,
    payload: Value,
) -> LukitResult<Value> {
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
    let declared_spec = declared_page.window_mode.as_ref().ok_or_else(|| {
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
    let entry = match payload
        .get("entry")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(raw_entry) => {
            if !crate::plugin::manifest::is_safe_relative_entry(raw_entry) {
                return Err(LukitError::InvalidPluginAction(
                    "window.open 的 entry 路径不安全".to_string(),
                ));
            }
            raw_entry.to_string()
        }
        None => default_entry,
    };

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
    let exclude_from_capture = payload.get("excludeFromCapture").and_then(|v| v.as_bool());
    let ignore_cursor_events = payload.get("ignoreCursorEvents").and_then(|v| v.as_bool());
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

    let mut opts = window::PluginWindowOptions {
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
        taskbar_group: payload
            .get("taskbarGroup")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string),
        taskbar_icon: payload
            .get("taskbarIcon")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty() && crate::plugin::manifest::is_safe_relative_entry(s))
            .map(str::to_string),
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
    let mut merged_spec = declared_spec.clone();
    if let Some(state) = app.try_state::<crate::commands::AppState>() {
        if let Ok(cfg) = state.config.lock() {
            let fc_key =
                crate::config::plugin_window_override_key(plugin_id, opts.feature_code.as_deref());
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
    if opts.taskbar_group.is_none() {
        opts.taskbar_group = merged_spec.taskbar_group.clone();
    }
    if opts.taskbar_icon.is_none() {
        opts.taskbar_icon = merged_spec.taskbar_icon.clone();
    }
    // 强约束：仅当插件在 manifest.json 的 windowMode 中显式声明 skipTaskbar: false 时，才允许进入系统任务栏
    if declared_spec.skip_taskbar != Some(false) {
        opts.skip_taskbar = Some(true);
        opts.taskbar_group = None;
        opts.taskbar_icon = None;
    } else if opts.skip_taskbar == Some(false) {
        // 进入系统任务栏的独立窗口不因失焦/点击外部关闭，需按 Esc 或显式关闭
        opts.hide_on_blur = Some(false);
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
    if has_overlay_perm {
        if opts.exclude_from_capture.is_none() {
            opts.exclude_from_capture = merged_spec.exclude_from_capture;
        }
        if opts.ignore_cursor_events.is_none() {
            opts.ignore_cursor_events = merged_spec.ignore_cursor_events;
        }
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
