use serde_json::json;
use tauri::{AppHandle, Emitter, Manager, WebviewWindow};

use crate::error::{LukitError, LukitResult};
use crate::plugin::manifest::validate_plugin_id;
use crate::window::focus::{capture_external_foreground_window, ensure_pinned_foreground_tracker, pinned_plugin_set};
use crate::window::layout::{build_plugin_window_label, plugin_window_prefix};
use crate::window::{EVENT_THEME_CHANGED, PLUGIN_WIN_PREFIX};

use super::state::{
    above_taskbar_set, dispatch_plugin_window_message, plugin_blur_map, plugin_transparent_set,
    set_plugin_window_above_taskbar,
};

pub fn get_plugin_window_pinned(plugin_id: &str, label_opt: Option<&str>) -> bool {
    let prefix = plugin_window_prefix(plugin_id);
    let target_label = match label_opt.map(str::trim).filter(|s| !s.is_empty()) {
        Some(raw) if raw.starts_with(&prefix) => raw.to_string(),
        Some(raw) => build_plugin_window_label(plugin_id, Some(raw)),
        None => build_plugin_window_label(plugin_id, None),
    };
    plugin_blur_map()
        .lock()
        .ok()
        .and_then(|m| m.get(&target_label).copied())
        .map(|(hide_on_blur, _)| !hide_on_blur)
        .unwrap_or(false)
}

pub fn set_plugin_window_pinned(
    app: &AppHandle,
    plugin_id: &str,
    label_opt: Option<&str>,
    pinned: bool,
) -> LukitResult<bool> {
    validate_plugin_id(plugin_id)?;
    let prefix = plugin_window_prefix(plugin_id);
    let target_label = match label_opt.map(str::trim).filter(|s| !s.is_empty()) {
        Some(raw) if raw.starts_with(&prefix) => raw.to_string(),
        Some(raw) => build_plugin_window_label(plugin_id, Some(raw)),
        None => build_plugin_window_label(plugin_id, None),
    };
    if !target_label.starts_with(&prefix) {
        return Err(LukitError::PermissionDenied {
            plugin_id: plugin_id.to_string(),
            permission: "window.setPinned(cross-plugin)".to_string(),
        });
    }
    if let Ok(mut map) = plugin_blur_map().lock() {
        let reusable = map.get(&target_label).map(|(_, r)| *r).unwrap_or(true);
        map.insert(target_label.clone(), (!pinned, reusable));
    }
    if let Ok(mut set) = pinned_plugin_set().lock() {
        if pinned {
            set.insert(target_label.clone());
        } else {
            set.remove(&target_label);
        }
    }
    if let Some(win) = app.get_webview_window(&target_label) {
        if pinned {
            let _ = win.set_always_on_top(true);
        }
        dispatch_plugin_window_message(
            &win,
            &json!({
                "protocolVersion": 2,
                "type": "lukit:pinned-changed",
                "pinned": pinned,
            }),
        );
    }
    if pinned {
        capture_external_foreground_window();
        ensure_pinned_foreground_tracker();
    }
    Ok(pinned)
}

/// 将运行时覆盖布局合并到基础 PluginWindowSpec 上（通用能力，供所有插件独立窗口复用）

/// 广播主程序主题与表面材质变更至所有已打开的独立插件窗口
pub fn broadcast_theme_changed(app: &AppHandle, theme: &str, material: &str) {
    let payload = json!({
        "theme": theme,
        "material": material,
    });
    let eval_js = format!(
        "window.__lukitApplyTheme && window.__lukitApplyTheme({});",
        payload
    );
    for (label, win) in app.webview_windows() {
        if label.starts_with(PLUGIN_WIN_PREFIX) {
            let _ = win.emit_to(&label, EVENT_THEME_CHANGED, payload.clone());
            let _ = win.eval(&eval_js);
        }
    }
    crate::plugin::sidecar_sessions::broadcast_host_event_to_sidecars(
        None,
        "theme-changed",
        payload,
    );
}




pub(crate) fn resolve_owned_plugin_window(
    app: &AppHandle,
    plugin_id: &str,
    label_opt: Option<&str>,
) -> LukitResult<WebviewWindow> {
    validate_plugin_id(plugin_id)?;
    let prefix = plugin_window_prefix(plugin_id);
    let target_label = match label_opt.map(str::trim).filter(|s| !s.is_empty()) {
        Some(raw) if raw.starts_with(&prefix) => raw.to_string(),
        Some(raw) => build_plugin_window_label(plugin_id, Some(raw)),
        None => build_plugin_window_label(plugin_id, None),
    };
    if !target_label.starts_with(&prefix) {
        return Err(LukitError::PermissionDenied {
            plugin_id: plugin_id.to_string(),
            permission: "window.control(cross-plugin)".to_string(),
        });
    }
    app.get_webview_window(&target_label)
        .ok_or_else(|| LukitError::InvalidPluginAction(format!("未找到插件窗口：{target_label}")))
}

pub(super) fn show_window_no_activate(win: &WebviewWindow) {
    #[cfg(target_os = "windows")]
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::{ShowWindow, SW_SHOWNOACTIVATE};
        if let Ok(hwnd) = win.hwnd() {
            unsafe {
                ShowWindow(hwnd.0 as _, SW_SHOWNOACTIVATE);
            }
            return;
        }
    }
    let _ = win.show();
}

pub(super) fn apply_window_exclude_from_capture(win: &WebviewWindow, exclude: bool) -> bool {
    #[cfg(target_os = "windows")]
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            SetWindowDisplayAffinity, WDA_EXCLUDEFROMCAPTURE, WDA_NONE,
        };
        if let Ok(hwnd) = win.hwnd() {
            let affinity = if exclude {
                WDA_EXCLUDEFROMCAPTURE
            } else {
                WDA_NONE
            };
            let ok = unsafe { SetWindowDisplayAffinity(hwnd.0 as _, affinity) };
            return ok != 0;
        }
    }
    let _ = (win, exclude);
    false
}

pub(super) fn apply_window_opacity(win: &WebviewWindow, opacity: f64) -> f64 {
    let clamped = if opacity.is_finite() {
        opacity.clamp(0.05, 1.0)
    } else {
        1.0
    };
    let is_transparent = plugin_transparent_set()
        .lock()
        .ok()
        .map(|s| s.contains(win.label()))
        .unwrap_or(false);
    if is_transparent {
        // 透明 WebView2（DirectComposition）窗口不强制叠加 WS_EX_LAYERED+LWA_ALPHA，避免圆角/阴影黑边，改由根层 CSS 与事件同步
        let js = format!("document.documentElement&&(document.documentElement.style.opacity='{clamped:.4}');");
        let _ = win.eval(&js);
        dispatch_plugin_window_message(
            win,
            &json!({
                "protocolVersion": 2,
                "type": "lukit:window-opacity",
                "label": win.label(),
                "opacity": clamped,
            }),
        );
        return clamped;
    }
    #[cfg(target_os = "windows")]
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            GetWindowLongW, SetLayeredWindowAttributes, SetWindowLongW, GWL_EXSTYLE, LWA_ALPHA,
            WS_EX_LAYERED,
        };
        if let Ok(hwnd) = win.hwnd() {
            let alpha = (clamped * 255.0).round().clamp(13.0, 255.0) as u8;
            unsafe {
                let ex_style = GetWindowLongW(hwnd.0 as _, GWL_EXSTYLE);
                if (ex_style as u32 & WS_EX_LAYERED) == 0 {
                    SetWindowLongW(hwnd.0 as _, GWL_EXSTYLE, ex_style | (WS_EX_LAYERED as i32));
                }
                SetLayeredWindowAttributes(hwnd.0 as _, 0, alpha, LWA_ALPHA);
            }
        }
    }
    dispatch_plugin_window_message(
        win,
        &json!({
            "protocolVersion": 2,
            "type": "lukit:window-opacity",
            "label": win.label(),
            "opacity": clamped,
        }),
    );
    clamped
}

/// 切换指定插件独立窗口的鼠标穿透状态（用于贴图穿透、长截图/录屏选区框穿透滚动）
pub fn set_plugin_window_ignore_cursor_events(
    app: &AppHandle,
    plugin_id: &str,
    label_opt: Option<&str>,
    ignore: bool,
) -> LukitResult<bool> {
    let win = resolve_owned_plugin_window(app, plugin_id, label_opt)?;
    win.set_ignore_cursor_events(ignore)?;
    Ok(ignore)
}

/// 启动无边框插件独立窗口的原生拖拽（避免 JS 轮询 setBounds 掉帧）
pub fn start_plugin_window_dragging(
    app: &AppHandle,
    plugin_id: &str,
    label_opt: Option<&str>,
) -> LukitResult<()> {
    let win = resolve_owned_plugin_window(app, plugin_id, label_opt)?;
    win.start_dragging()?;
    Ok(())
}

/// 动态切换插件独立窗口的置顶状态
pub fn set_plugin_window_always_on_top(
    app: &AppHandle,
    plugin_id: &str,
    label_opt: Option<&str>,
    always_on_top: bool,
    above_taskbar: Option<bool>,
) -> LukitResult<bool> {
    let win = resolve_owned_plugin_window(app, plugin_id, label_opt)?;
    let label = win.label().to_string();
    win.set_always_on_top(always_on_top)?;
    if !always_on_top {
        if let Ok(mut s) = above_taskbar_set().lock() {
            s.remove(&label);
        }
    } else if let Some(keep) = above_taskbar {
        set_plugin_window_above_taskbar(app, plugin_id, Some(&label), keep)?;
    }
    Ok(always_on_top)
}

/// 动态设置插件独立窗口是否从系统截屏/录屏中排除（Windows WDA_EXCLUDEFROMCAPTURE）
pub fn set_plugin_window_exclude_from_capture(
    app: &AppHandle,
    plugin_id: &str,
    label_opt: Option<&str>,
    exclude: bool,
) -> LukitResult<bool> {
    let win = resolve_owned_plugin_window(app, plugin_id, label_opt)?;
    Ok(apply_window_exclude_from_capture(&win, exclude))
}

/// 动态调整插件独立窗口整体不透明度（0.05..=1.0）
pub fn set_plugin_window_opacity(
    app: &AppHandle,
    plugin_id: &str,
    label_opt: Option<&str>,
    opacity: f64,
) -> LukitResult<f64> {
    let win = resolve_owned_plugin_window(app, plugin_id, label_opt)?;
    Ok(apply_window_opacity(&win, opacity))
}

/// 同插件多独立窗口之间的点对点消息传递（严格校验目标窗口归属）
pub fn post_message_to_plugin_window(
    app: &AppHandle,
    plugin_id: &str,
    target_label: &str,
    from_label: Option<&str>,
    payload: serde_json::Value,
) -> LukitResult<bool> {
    let win = resolve_owned_plugin_window(app, plugin_id, Some(target_label))?;
    let msg = serde_json::json!({
        "type": "lukit:window-message",
        "pluginId": plugin_id,
        "from": from_label,
        "target": win.label(),
        "payload": payload,
    });
    dispatch_plugin_window_message(&win, &msg);
    Ok(true)
}
