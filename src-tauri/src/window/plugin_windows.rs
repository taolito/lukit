use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use serde_json::json;
use tauri::{
    AppHandle, Emitter, Manager, PhysicalPosition, PhysicalSize, Position, Size, WebviewUrl,
    WebviewWindow, WebviewWindowBuilder, WindowEvent,
};

use crate::error::{LukitError, LukitResult};
use crate::plugin::manifest::{validate_plugin_id, PluginManifest};
use crate::plugin::protocol::build_plugin_entry_url;
use crate::plugin::manifest::PluginWindowSpec;
use super::chrome::{hide_launcher, strip_windows_nonclient_chrome_with_options, BorderlessChromeOptions};
use super::EVENT_WINDOW_SHOWN;
use super::focus::{
    BLUR_CONFIRM_DELAY_MS, is_window_foreground_or_owned,
    capture_external_foreground_window, ensure_pinned_foreground_tracker, force_activate_window,
    pinned_plugin_set,
};
use super::layout::{
    apply_window_physical_bounds, build_plugin_window_label,
    compute_plugin_window_rect_with_layout,
    find_cursor_position_from_app, plugin_window_prefix, validate_window_mode, PluginWindowInfo,
    PluginWindowOptions, WindowLayoutSpec,
};
use super::{
    now_ms, EVENT_CLIPBOARD_CHANGED, EVENT_PLUGIN_INVALIDATED, EVENT_THEME_CHANGED,
    MAIN_WINDOW_LABEL, MAX_WINDOWS_PER_PLUGIN, PLUGIN_WIN_PREFIX,
};

/// 独立插件窗口首次冷创建后的焦点稳定保护期（毫秒）：覆盖 WebView2 子窗口初始化与热键释放时的瞬时假失焦
pub const PLUGIN_COLD_BLUR_GRACE_MS: u64 = 500;
/// 独立插件窗口复现显示后的焦点稳定保护期（毫秒）
pub const PLUGIN_WARM_BLUR_GRACE_MS: u64 = 320;
/// 独立插件窗口切换快捷键防抖窗口（毫秒）
const PLUGIN_TOGGLE_DEBOUNCE_MS: u64 = 120;
/// 独立插件窗口移动/缩放事件向 WebView 派发的最小节流间隔（毫秒，兼顾跟手与末帧精准落位）
const PLUGIN_BOUNDS_EMIT_INTERVAL_MS: u64 = 32;

/// 独立插件窗口失焦隐藏状态表：label -> (hide_on_blur, reusable)
static PLUGIN_WINDOW_BLUR_STATE: OnceLock<Mutex<HashMap<String, (bool, bool)>>> = OnceLock::new();
/// 独立插件窗口显示保护期记录：label -> (shown_ms, grace_ms)
static PLUGIN_WINDOW_SHOWN_STATE: OnceLock<Mutex<HashMap<String, (u64, u64)>>> = OnceLock::new();
/// 独立插件窗口防抖记录：label -> last_toggle_ms
static PLUGIN_WINDOW_TOGGLE_STATE: OnceLock<Mutex<HashMap<String, u64>>> = OnceLock::new();
/// 独立插件窗口归属表：label -> plugin_id（供剪贴板广播等跨窗口事件做严格权限隔离）
static PLUGIN_WINDOW_OWNERS: OnceLock<Mutex<HashMap<String, String>>> = OnceLock::new();
/// 记录以 transparent=true 创建的插件独立窗口（Windows DirectComposition 透明窗避免叠加 WS_EX_LAYERED+LWA_ALPHA 破坏每像素 Alpha）
static PLUGIN_TRANSPARENT_WINDOWS: OnceLock<Mutex<std::collections::HashSet<String>>> = OnceLock::new();
/// 窗口位置/尺寸事件节流状态表：label -> (last_emit_ms, pending_seq)
static PLUGIN_BOUNDS_THROTTLE: OnceLock<Mutex<HashMap<String, (u64, u64)>>> = OnceLock::new();

fn plugin_transparent_set() -> &'static Mutex<std::collections::HashSet<String>> {
    PLUGIN_TRANSPARENT_WINDOWS.get_or_init(|| Mutex::new(std::collections::HashSet::new()))
}

fn plugin_bounds_throttle_map() -> &'static Mutex<HashMap<String, (u64, u64)>> {
    PLUGIN_BOUNDS_THROTTLE.get_or_init(|| Mutex::new(HashMap::new()))
}

pub(super) fn plugin_blur_map() -> &'static Mutex<HashMap<String, (bool, bool)>> {
    PLUGIN_WINDOW_BLUR_STATE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn plugin_shown_map() -> &'static Mutex<HashMap<String, (u64, u64)>> {
    PLUGIN_WINDOW_SHOWN_STATE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn plugin_toggle_map() -> &'static Mutex<HashMap<String, u64>> {
    PLUGIN_WINDOW_TOGGLE_STATE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn plugin_owner_map() -> &'static Mutex<HashMap<String, String>> {
    PLUGIN_WINDOW_OWNERS.get_or_init(|| Mutex::new(HashMap::new()))
}

pub fn mark_plugin_window_shown(label: &str, grace_ms: u64) {
    if let Ok(mut map) = plugin_shown_map().lock() {
        map.insert(label.to_string(), (now_ms(), grace_ms));
    }
}

pub fn is_plugin_window_within_grace(label: &str) -> bool {
    let Ok(map) = plugin_shown_map().lock() else {
        return false;
    };
    let Some(&(shown_ms, grace_ms)) = map.get(label) else {
        return false;
    };
    now_ms().saturating_sub(shown_ms) < grace_ms
}

fn should_debounce_plugin_toggle(label: &str) -> bool {
    let now = now_ms();
    let Ok(mut map) = plugin_toggle_map().lock() else {
        return false;
    };
    if let Some(&prev) = map.get(label) {
        if now.saturating_sub(prev) < PLUGIN_TOGGLE_DEBOUNCE_MS {
            return true;
        }
    }
    map.insert(label.to_string(), now);
    false
}

static ABOVE_TASKBAR_WINDOWS: OnceLock<Mutex<std::collections::HashSet<String>>> = OnceLock::new();
static ABOVE_TASKBAR_WATCHER_STARTED: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

fn above_taskbar_set() -> &'static Mutex<std::collections::HashSet<String>> {
    ABOVE_TASKBAR_WINDOWS.get_or_init(|| Mutex::new(std::collections::HashSet::new()))
}

fn ensure_above_taskbar_watcher(app: &AppHandle) {
    if ABOVE_TASKBAR_WATCHER_STARTED.swap(true, std::sync::atomic::Ordering::AcqRel) {
        return;
    }
    let app_clone = app.clone();
    let _ = std::thread::Builder::new()
        .name("lukit-above-taskbar".into())
        .spawn(move || loop {
            std::thread::sleep(std::time::Duration::from_millis(800));
            let labels: Vec<String> = above_taskbar_set()
                .lock()
                .ok()
                .map(|s| s.iter().cloned().collect())
                .unwrap_or_default();
            if labels.is_empty() {
                continue;
            }
            for lbl in labels {
                let Some(win) = app_clone.get_webview_window(&lbl) else {
                    if let Ok(mut s) = above_taskbar_set().lock() {
                        s.remove(&lbl);
                    }
                    continue;
                };
                if !win.is_visible().unwrap_or(false) {
                    continue;
                }
                #[cfg(target_os = "windows")]
                {
                    if let Ok(hwnd) = win.hwnd() {
                        use windows_sys::Win32::UI::WindowsAndMessaging::{
                            SetWindowPos, HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOMOVE,
                            SWP_NOOWNERZORDER, SWP_NOSIZE,
                        };
                        unsafe {
                            SetWindowPos(
                                hwnd.0 as _,
                                HWND_TOPMOST,
                                0,
                                0,
                                0,
                                0,
                                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER,
                            );
                        }
                    }
                }
            }
        });
}

/// 开启或关闭指定插件独立窗口的“任务栏之上置顶保活”（防 Win+D 或点击任务栏时被盖住）
pub fn set_plugin_window_above_taskbar(
    app: &AppHandle,
    plugin_id: &str,
    label_opt: Option<&str>,
    enabled: bool,
) -> LukitResult<bool> {
    let win = resolve_owned_plugin_window(app, plugin_id, label_opt)?;
    let label = win.label().to_string();
    if enabled {
        win.set_always_on_top(true)?;
        if let Ok(mut s) = above_taskbar_set().lock() {
            s.insert(label);
        }
        ensure_above_taskbar_watcher(app);
    } else if let Ok(mut s) = above_taskbar_set().lock() {
        s.remove(&label);
    }
    Ok(enabled)
}

fn clear_plugin_window_tracking(label: &str) {
    if let Ok(mut s) = above_taskbar_set().lock() {
        s.remove(label);
    }
    if let Ok(mut map) = plugin_blur_map().lock() {
        map.remove(label);
    }
    if let Ok(mut map) = plugin_shown_map().lock() {
        map.remove(label);
    }
    if let Ok(mut map) = plugin_toggle_map().lock() {
        map.remove(label);
    }
    if let Ok(mut set) = pinned_plugin_set().lock() {
        set.remove(label);
    }
    if let Ok(mut owners) = plugin_owner_map().lock() {
        owners.remove(label);
    }
    if let Ok(mut set) = plugin_transparent_set().lock() {
        set.remove(label);
    }
    if let Ok(mut map) = plugin_bounds_throttle_map().lock() {
        map.remove(label);
    }
    crate::memory::on_plugin_window_destroyed(label);
}


/// 向独立插件窗口直接派发与内嵌 iframe 100% 同构的宿主消息（window.postMessage）
pub fn dispatch_plugin_window_message(win: &WebviewWindow, payload: &serde_json::Value) {
    let mut normalized = payload.clone();
    if let Some(obj) = normalized.as_object_mut() {
        obj.entry("protocolVersion".to_string())
            .or_insert_with(|| serde_json::Value::from(2));
    }
    if let Ok(serialized) = serde_json::to_string(&normalized) {
        let script = format!(
            "if (typeof window.__lukitDispatchHostMessage === 'function') {{ window.__lukitDispatchHostMessage({serialized}); }} else {{ try {{ window.postMessage({serialized}, '*'); }} catch (_) {{}} }}"
        );
        let _ = win.eval(&script);
    }
}

fn emit_plugin_window_lifecycle(win: &WebviewWindow, label: &str, state: &str, reason: &str) {
    let pinned = pinned_plugin_set()
        .lock()
        .ok()
        .map(|s| s.contains(label))
        .unwrap_or(false);
    dispatch_plugin_window_message(
        win,
        &json!({
            "protocolVersion": 2,
            "type": "lukit:lifecycle",
            "state": state,
            "reason": reason,
            "pinned": pinned,
        }),
    );
}

fn snapshot_window_bounds_json(win: &WebviewWindow, label: &str, reason: Option<&str>) -> serde_json::Value {
    let scale = win
        .scale_factor()
        .ok()
        .filter(|s| s.is_finite() && *s > 0.0)
        .unwrap_or(1.0);
    let pos = win.outer_position().unwrap_or(PhysicalPosition::new(0, 0));
    let size = win.outer_size().unwrap_or(PhysicalSize::new(0, 0));
    let visible = win.is_visible().unwrap_or(false);
    let mut obj = json!({
        "protocolVersion": 2,
        "type": "lukit:window-bounds",
        "label": label,
        "visible": visible,
        "scaleFactor": scale,
        "x": (pos.x as f64 / scale).round() as i32,
        "y": (pos.y as f64 / scale).round() as i32,
        "width": (size.width as f64 / scale).round() as u32,
        "height": (size.height as f64 / scale).round() as u32,
        "physicalX": pos.x,
        "physicalY": pos.y,
        "physicalWidth": size.width,
        "physicalHeight": size.height,
    });
    if let Some(r) = reason {
        if let Some(map) = obj.as_object_mut() {
            map.insert("reason".to_string(), json!(r));
        }
    }
    obj
}

fn emit_plugin_window_bounds(win: &WebviewWindow, label: &str, reason: &str) {
    let now = now_ms();
    let (should_emit_now, seq) = {
        let Ok(mut map) = plugin_bounds_throttle_map().lock() else {
            let payload = snapshot_window_bounds_json(win, label, Some(reason));
            dispatch_plugin_window_message(win, &payload);
            return;
        };
        let entry = map.entry(label.to_string()).or_insert((0, 0));
        entry.1 = entry.1.saturating_add(1);
        let seq = entry.1;
        if now.saturating_sub(entry.0) >= PLUGIN_BOUNDS_EMIT_INTERVAL_MS {
            entry.0 = now;
            (true, seq)
        } else {
            (false, seq)
        }
    };
    if should_emit_now {
        let payload = snapshot_window_bounds_json(win, label, Some(reason));
        dispatch_plugin_window_message(win, &payload);
        return;
    }
    // 尾沿合并：确保拖拽/缩放停止后的最终坐标与尺寸在 1 帧后精准送达插件
    let win_clone = win.clone();
    let label_owned = label.to_string();
    let reason_owned = reason.to_string();
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(PLUGIN_BOUNDS_EMIT_INTERVAL_MS));
        let is_latest = {
            let Ok(mut map) = plugin_bounds_throttle_map().lock() else {
                return;
            };
            match map.get_mut(&label_owned) {
                Some(entry) if entry.1 == seq => {
                    entry.0 = now_ms();
                    true
                }
                _ => false,
            }
        };
        if !is_latest {
            return;
        }
        let app_h = win_clone.app_handle().clone();
        let _ = app_h.run_on_main_thread(move || {
            let payload = snapshot_window_bounds_json(&win_clone, &label_owned, Some(&reason_owned));
            dispatch_plugin_window_message(&win_clone, &payload);
        });
    });
}

/// 读取指定插件独立窗口的实时逻辑坐标与物理坐标（支持记忆悬浮窗位置）
pub fn get_plugin_window_bounds(
    app: &AppHandle,
    plugin_id: &str,
    label_opt: Option<&str>,
) -> LukitResult<serde_json::Value> {
    let win = resolve_owned_plugin_window(app, plugin_id, label_opt)?;
    let label = win.label().to_string();
    Ok(snapshot_window_bounds_json(&win, &label, None))
}

/// 供任务管理器按 label 显示并聚焦指定插件独立窗口
pub fn focus_plugin_window_by_label(app: &AppHandle, label: &str) -> LukitResult<bool> {
    if !label.starts_with(PLUGIN_WIN_PREFIX) {
        return Err(LukitError::InvalidPluginAction("仅允许聚焦插件独立窗口".into()));
    }
    let Some(win) = app.get_webview_window(label) else {
        return Ok(false);
    };
    crate::memory::on_plugin_window_shown(&win, label, None);
    mark_plugin_window_shown(label, PLUGIN_WARM_BLUR_GRACE_MS);
    force_activate_window(&win);
    Ok(true)
}

/// 剪贴板新增记录后主动推送给已授权 clipboardHistory.read 的活跃插件（主界面 + 可见独立窗口）
pub fn broadcast_clipboard_changed(app: &AppHandle, item_id: &str, kind: &str, updated_at: u64) {
    let payload = json!({
        "protocolVersion": 2,
        "type": "lukit:clipboard-changed",
        "id": item_id,
        "kind": kind,
        "updatedAt": updated_at,
    });
    if let Some(main_win) = app.get_webview_window(MAIN_WINDOW_LABEL) {
        let _ = main_win.emit(EVENT_CLIPBOARD_CHANGED, payload.clone());
    }
    let Some(state) = app.try_state::<crate::commands::AppState>() else {
        return;
    };
    let owner_snapshot: Vec<(String, String)> = plugin_owner_map()
        .lock()
        .ok()
        .map(|m| m.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
        .unwrap_or_default();
    for (label, plugin_id) in owner_snapshot {
        let Some(win) = app.get_webview_window(&label) else {
            continue;
        };
        if !win.is_visible().unwrap_or(false) {
            continue;
        }
        if crate::plugin::gateway::verify_plugin_permission(
            &state.paths,
            &plugin_id,
            "clipboardHistory.read",
        )
        .is_ok()
        {
            dispatch_plugin_window_message(&win, &payload);
        }
    }
}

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
            let _ = win.emit(EVENT_THEME_CHANGED, payload.clone());
            let _ = win.eval(&eval_js);
        }
    }
    crate::plugin::sidecar_sessions::broadcast_host_event_to_sidecars(
        None,
        "theme-changed",
        payload,
    );
}



fn build_standalone_init_script(
    plugin_id: &str,
    label: &str,
    mode: &str,
    feature_code: Option<&str>,
    theme: &str,
    material: &str,
    reusable: bool,
) -> String {
    let ctx = json!({
        "pluginId": plugin_id,
        "label": label,
        "mode": mode,
        "featureCode": feature_code,
        "reusable": reusable,
    });
    let initial_theme = json!({
        "theme": theme,
        "material": material,
    });
    let esc_guard = if mode == "fullscreen-overlay" {
        r#"
  var lastEscAt = 0;
  window.addEventListener("keydown", function(e) {
    if (e.key !== "Escape") return;
    var now = Date.now();
    // 若插件已调用 preventDefault()（例如退出当前标注工具/文本框），放行一次；
    // 但若 600ms 内连续双击 Esc，则强制执行防卡死退出兜底。
    if (e.defaultPrevented && now - lastEscAt > 600) {
      lastEscAt = now;
      return;
    }
    lastEscAt = 0;
    try {
      if (ctx.reusable) {
        window.__lukitNativeInvoke("window.hide", { label: ctx.label, target: "plugin" });
      } else {
        window.__lukitNativeInvoke("window.close", { label: ctx.label });
      }
    } catch (_) {}
  }, false);
"#
    } else {
        ""
    };

    format!(
        r##"(function() {{
  var ctx = {ctx};
  var themeState = {initial_theme};
  function resolveTheme(mode) {{
    if (mode === "light" || mode === "dark") return mode;
    return window.matchMedia && window.matchMedia("(prefers-color-scheme: dark)").matches ? "dark" : "light";
  }}
  function buildThemeMsg() {{
    var resolved = resolveTheme(themeState.theme);
    var accent = typeof themeState.accent === "string" && themeState.accent
      ? themeState.accent
      : (resolved === "light" ? "#0b66c3" : "#68c6f8");
    return {{
      protocolVersion: 2,
      type: "lukit:theme",
      theme: resolved,
      resolvedTheme: resolved,
      rawTheme: themeState.theme || "dark",
      material: themeState.material || "mica",
      accent: accent
    }};
  }}
  function publishTheme() {{
    var msg = buildThemeMsg();
    window.__LUKIT_THEME__ = msg;
    if (document.documentElement) {{
      document.documentElement.setAttribute("data-resolved-theme", msg.resolvedTheme);
      document.documentElement.setAttribute("data-material", msg.material);
    }}
    try {{ window.postMessage(msg, "*"); }} catch (_) {{}}
  }}
  window.__lukitDispatchHostMessage = function(msg) {{
    if (!msg || typeof msg !== "object") return;
    try {{ window.postMessage(msg, "*"); }} catch (_) {{}}
  }};
  window.__lukitApplyTheme = function(next) {{
    if (next && typeof next === "object") {{
      if (typeof next.theme === "string") themeState.theme = next.theme;
      if (typeof next.material === "string") themeState.material = next.material;
    }}
    publishTheme();
  }};
  if (window.matchMedia) {{
    try {{
      window.matchMedia("(prefers-color-scheme: dark)").addEventListener("change", function() {{
        if (themeState.theme === "system") publishTheme();
      }});
    }} catch (_) {{}}
  }}
  var standaloneEnterSeq = 0;
  function publishFeature() {{
    if (!ctx.featureCode) return;
    try {{
      var resolved = themeState.theme === "system"
        ? (window.matchMedia && window.matchMedia("(prefers-color-scheme: light)").matches ? "light" : "dark")
        : themeState.theme;
      window.postMessage({{
        protocolVersion: 2,
        type: "lukit:enter",
        enterSeq: ++standaloneEnterSeq,
        pluginId: ctx.pluginId,
        featureCode: ctx.featureCode,
        name: "",
        version: "",
        route: null,
        params: null,
        attachment: null,
        attachmentSeq: null,
        input: {{ value: "", rev: 0, source: "enter" }},
        theme: {{
          theme: resolved,
          resolvedTheme: resolved,
          material: themeState.material || "mica",
          accent: (typeof themeState.accent === "string" && themeState.accent)
            ? themeState.accent
            : (resolved === "light" ? "#0b66c3" : "#68c6f8")
        }},
        visible: true,
        pinned: false,
        standalone: true
      }}, "*");
    }} catch (_) {{}}
  }}
  window.__lukitApplyFeature = function(nextFeatureCode) {{
    if (typeof nextFeatureCode === "string" && nextFeatureCode.trim()) {{
      ctx.featureCode = nextFeatureCode.trim();
      publishFeature();
    }}
  }};
  publishTheme();
  window.addEventListener("DOMContentLoaded", function() {{
    publishTheme();
    publishFeature();
  }}, {{ once: true }});
  window.__LUKIT_STANDALONE__ = ctx;
  window.__lukitNativeInvoke = function(action, payload) {{
    if (action === "context.get") {{
      return Promise.resolve({{
        standalone: true,
        pluginId: ctx.pluginId,
        featureCode: ctx.featureCode || null,
        label: ctx.label,
        mode: ctx.mode
      }});
    }}
    if (!window.__TAURI_INTERNALS__ || typeof window.__TAURI_INTERNALS__.invoke !== "function") {{
      return Promise.reject(new Error("Lukit standalone IPC bridge unavailable"));
    }}
    return window.__TAURI_INTERNALS__.invoke("plugin_invoke", {{
      pluginId: ctx.pluginId,
      action: action,
      payload: payload || {{}}
    }});
  }};{esc_guard}
}})();"##,
    )
}

pub(super) fn snapshot_window_info(win: &WebviewWindow, mode_hint: &str) -> PluginWindowInfo {
    let pos = win.outer_position().unwrap_or(PhysicalPosition::new(0, 0));
    let size = win.outer_size().unwrap_or(PhysicalSize::new(0, 0));
    let visible = win.is_visible().unwrap_or(false);
    let scale_factor = win
        .scale_factor()
        .ok()
        .filter(|s| s.is_finite() && *s > 0.0)
        .unwrap_or(1.0);
    PluginWindowInfo {
        label: win.label().to_string(),
        mode: mode_hint.to_string(),
        visible,
        width: size.width,
        height: size.height,
        x: pos.x,
        y: pos.y,
        scale_factor,
    }
}

/// 打开或聚焦插件的独立窗口（支持 fullscreen-overlay / floating / custom）
pub fn open_plugin_window(
    app: &AppHandle,
    plugin_id: &str,
    opts: PluginWindowOptions,
) -> LukitResult<PluginWindowInfo> {
    validate_plugin_id(plugin_id)?;
    capture_external_foreground_window();
    let mode = validate_window_mode(&opts.mode)?;
    let perf_profile = crate::memory::WindowPerformanceProfile::resolve(
        opts.performance_profile.as_deref(),
        mode,
    );
    let label = build_plugin_window_label(plugin_id, opts.label_suffix.as_deref());
    let cursor_pos = find_cursor_position_from_app(app);
    let transparent = match mode {
        "fullscreen-overlay" => true,
        _ => opts.transparent.unwrap_or(false),
    };
    let decorations = match mode {
        "fullscreen-overlay" => false,
        "custom" => opts.decorations.unwrap_or(false),
        _ => opts.decorations.unwrap_or(true),
    };

    // 若同名独立窗口已存在，按配置隐藏主窗并在隐藏态或 cursor 锚点时重定位后可靠置前聚焦
    if let Some(existing) = app.get_webview_window(&label) {
        if opts.hide_main_window {
            let _ = hide_launcher(app);
        }
        if !decorations {
            strip_windows_nonclient_chrome_with_options(
                &existing,
                BorderlessChromeOptions::for_window(mode == "fullscreen-overlay" || transparent),
            );
        }
        let is_cursor_anchor = opts
            .layout
            .anchor
            .as_deref()
            .map(|a| a.trim().eq_ignore_ascii_case("cursor"))
            .unwrap_or(false);
        if is_cursor_anchor
            || opts.display_target.is_some()
            || !existing.is_visible().unwrap_or(false)
        {
            let snapshot = super::layout::list_displays_snapshot(app);
            if let Some(target) =
                super::layout::resolve_display_target(&snapshot, opts.display_target.as_deref())
            {
                let (x, y, width, height) = compute_plugin_window_rect_with_layout(
                    mode,
                    target.bounds.x,
                    target.bounds.y,
                    target.bounds.width,
                    target.bounds.height,
                    target.work_area.x,
                    target.work_area.y,
                    target.work_area.width,
                    target.work_area.height,
                    target.scale_factor,
                    &opts.layout,
                    cursor_pos,
                );
                apply_window_physical_bounds(&existing, x, y, width, height);
            }
        }
        if let Some(exclude) = opts.exclude_from_capture {
            let _ = apply_window_exclude_from_capture(&existing, exclude);
        }
        if let Some(ignore) = opts.ignore_cursor_events {
            let _ = existing.set_ignore_cursor_events(ignore);
        }
        if let Some(opacity) = opts.opacity {
            let _ = apply_window_opacity(&existing, opacity);
        }
        crate::memory::on_plugin_window_shown(&existing, &label, Some(perf_profile));
        mark_plugin_window_shown(&label, PLUGIN_WARM_BLUR_GRACE_MS);
        if opts.focus.unwrap_or(true) {
            force_activate_window(&existing);
        } else {
            show_window_no_activate(&existing);
        }
        if let Some(fc) = opts.feature_code.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            if let Ok(fc_json) = serde_json::to_string(fc) {
                let _ = existing.eval(&format!(
                    "window.__lukitApplyFeature && window.__lukitApplyFeature({fc_json});"
                ));
            }
        }
        let _ = existing.emit(EVENT_WINDOW_SHOWN, 0u64);
        emit_plugin_window_lifecycle(&existing, &label, "shown", "open");
        return Ok(snapshot_window_info(&existing, mode));
    }

    // 限制单个插件同时开启的独立窗口上限，防止资源滥用
    let max_allowed = opts.max_windows.unwrap_or(MAX_WINDOWS_PER_PLUGIN);
    let prefix = plugin_window_prefix(plugin_id);
    let existing_count = app
        .webview_windows()
        .keys()
        .filter(|k| k.starts_with(&prefix))
        .count();
    if existing_count >= max_allowed {
        return Err(LukitError::InvalidPluginAction(format!(
            "插件 {plugin_id} 最多同时打开 {max_allowed} 个独立窗口，请先关闭已有窗口"
        )));
    }

    if opts.hide_main_window {
        let _ = hide_launcher(app);
    }

    let entry_file = if opts.entry.trim().is_empty() {
        "index.html"
    } else {
        opts.entry.trim()
    };
    let entry_url_str = build_plugin_entry_url(plugin_id, entry_file);
    let parsed_url = tauri::Url::parse(&entry_url_str).map_err(|e| {
        LukitError::InvalidPluginAction(format!("构造插件独立窗口入口 URL 失败：{e}"))
    })?;

    let snapshot = super::layout::list_displays_snapshot(app);
    let (mon_x, mon_y, mon_w, mon_h, work_x, work_y, work_w, work_h, scale) =
        if let Some(target) =
            super::layout::resolve_display_target(&snapshot, opts.display_target.as_deref())
        {
            (
                target.bounds.x,
                target.bounds.y,
                target.bounds.width,
                target.bounds.height,
                target.work_area.x,
                target.work_area.y,
                target.work_area.width,
                target.work_area.height,
                target.scale_factor,
            )
        } else {
            (0, 0, 1920, 1080, 0, 0, 1920, 1040, 1.0)
        };

    let (x, y, width, height) = compute_plugin_window_rect_with_layout(
        mode,
        mon_x,
        mon_y,
        mon_w,
        mon_h,
        work_x,
        work_y,
        work_w,
        work_h,
        scale,
        &opts.layout,
        cursor_pos,
    );

    let always_on_top = match mode {
        "fullscreen-overlay" | "custom" => opts.always_on_top.unwrap_or(true),
        _ => opts.always_on_top.unwrap_or(false),
    };
    let resizable = opts.resizable.unwrap_or(mode == "floating");
    let skip_taskbar = opts.skip_taskbar.unwrap_or(mode != "floating");
    let shadow = opts
        .shadow
        .unwrap_or(!transparent && mode != "fullscreen-overlay");
    let hide_on_blur = opts.hide_on_blur.unwrap_or(false);

    let title = opts
        .title
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| format!("Lukit · {plugin_id}"));

    let (cur_theme, cur_material) = app
        .try_state::<crate::commands::AppState>()
        .and_then(|s| s.config.lock().ok().map(|c| (c.theme.clone(), c.material.clone())))
        .unwrap_or_else(|| ("dark".to_string(), "mica".to_string()));
    let reusable_flag = opts
        .reusable
        .unwrap_or_else(|| matches!(mode, "fullscreen-overlay" | "custom"));
    let init_script = build_standalone_init_script(
        plugin_id,
        &label,
        mode,
        opts.feature_code.as_deref(),
        &cur_theme,
        &cur_material,
        reusable_flag,
    );

    #[allow(unused_mut)]
    let safe_scale = if scale.is_finite() && scale > 0.0 { scale } else { 1.0 };
    let logical_w = (width as f64 / safe_scale).max(1.0);
    let logical_h = (height as f64 / safe_scale).max(1.0);

    let mut builder = WebviewWindowBuilder::new(app, &label, WebviewUrl::External(parsed_url))
        .title(&title)
        .inner_size(logical_w, logical_h)
        .decorations(decorations)
        .transparent(transparent)
        .always_on_top(always_on_top)
        .skip_taskbar(skip_taskbar)
        .resizable(resizable)
        .shadow(shadow)
        .visible(false)
        .initialization_script(&init_script);
    #[cfg(target_os = "windows")]
    {
        builder = builder.additional_browser_args(crate::memory::WEBVIEW_BROWSER_ARGS);
    }
    let win = builder.build()?;
    if !decorations {
        strip_windows_nonclient_chrome_with_options(
            &win,
            BorderlessChromeOptions::for_window(mode == "fullscreen-overlay" || transparent),
        );
    }
    crate::memory::on_plugin_window_created(&win, &label, perf_profile);

    apply_window_physical_bounds(&win, x, y, width, height);

    let reuse_on_blur = opts
        .reusable
        .unwrap_or_else(|| matches!(mode, "fullscreen-overlay" | "custom"));
    if let Ok(mut map) = plugin_blur_map().lock() {
        map.insert(label.clone(), (hide_on_blur, reuse_on_blur));
    }
    if let Ok(mut owners) = plugin_owner_map().lock() {
        owners.insert(label.clone(), plugin_id.to_string());
    }
    if transparent {
        if let Ok(mut set) = plugin_transparent_set().lock() {
            set.insert(label.clone());
        }
    }
    {
        let win_clone = win.clone();
        let label_for_event = label.clone();
        win.on_window_event(move |event| match event {
            WindowEvent::Focused(false) => {
                capture_external_foreground_window();
                if is_plugin_window_within_grace(&label_for_event)
                    || super::focus::is_modal_dialog_active()
                {
                    return;
                }
                let shown_stamp = plugin_shown_map()
                    .lock()
                    .ok()
                    .and_then(|m| m.get(&label_for_event).map(|(ts, _)| *ts))
                    .unwrap_or(0);
                let win_check = win_clone.clone();
                let lbl_check = label_for_event.clone();
                std::thread::spawn(move || {
                    std::thread::sleep(std::time::Duration::from_millis(BLUR_CONFIRM_DELAY_MS));
                    if is_plugin_window_within_grace(&lbl_check)
                        || super::focus::is_modal_dialog_active()
                    {
                        return;
                    }
                    let current_stamp = plugin_shown_map()
                        .lock()
                        .ok()
                        .and_then(|m| m.get(&lbl_check).map(|(ts, _)| *ts))
                        .unwrap_or(0);
                    if current_stamp != shown_stamp {
                        return;
                    }
                    let (should_hide, should_reuse) = plugin_blur_map()
                        .lock()
                        .ok()
                        .and_then(|m| m.get(&lbl_check).copied())
                        .unwrap_or((false, true));
                    if !should_hide {
                        return;
                    }
                    let app_h = win_check.app_handle().clone();
                    let _ = app_h.run_on_main_thread(move || {
                        if is_plugin_window_within_grace(&lbl_check)
                            || super::focus::is_modal_dialog_active()
                            || !win_check.is_visible().unwrap_or(false)
                            || is_window_foreground_or_owned(&win_check)
                        {
                            return;
                        }
                        if should_reuse {
                            emit_plugin_window_lifecycle(&win_check, &lbl_check, "hidden", "blur");
                            let _ = win_check.hide();
                            crate::memory::on_plugin_window_hidden(win_check.app_handle(), &lbl_check);
                        } else {
                            let _ = win_check.close();
                        }
                    });
                });
            }
            WindowEvent::Moved(_) => {
                emit_plugin_window_bounds(&win_clone, &label_for_event, "moved");
            }
            WindowEvent::Resized(_) => {
                emit_plugin_window_bounds(&win_clone, &label_for_event, "resized");
            }
            WindowEvent::Destroyed => {
                clear_plugin_window_tracking(&label_for_event);
            }
            _ => {}
        });
    }

    if let Some(exclude) = opts.exclude_from_capture {
        let _ = apply_window_exclude_from_capture(&win, exclude);
    }
    if let Some(ignore) = opts.ignore_cursor_events {
        let _ = win.set_ignore_cursor_events(ignore);
    }
    if let Some(opacity) = opts.opacity {
        let _ = apply_window_opacity(&win, opacity);
    }

    mark_plugin_window_shown(&label, PLUGIN_COLD_BLUR_GRACE_MS);
    if opts.focus.unwrap_or(true) {
        force_activate_window(&win);
    } else {
        show_window_no_activate(&win);
    }
    let _ = win.emit(EVENT_WINDOW_SHOWN, 0u64);

    Ok(PluginWindowInfo {
        label,
        mode: mode.to_string(),
        visible: true,
        width,
        height,
        x,
        y,
        scale_factor: safe_scale,
    })
}

/// 关闭指定插件的某个独立窗口或全部独立窗口（严格按插件前缀隔离）
pub fn close_plugin_windows(
    app: &AppHandle,
    plugin_id: &str,
    label_opt: Option<&str>,
) -> LukitResult<usize> {
    validate_plugin_id(plugin_id)?;
    let prefix = plugin_window_prefix(plugin_id);
    let mut closed = 0usize;

    if let Some(target_raw) = label_opt.map(str::trim).filter(|s| !s.is_empty()) {
        let target_label = if target_raw.starts_with(&prefix) {
            target_raw.to_string()
        } else {
            build_plugin_window_label(plugin_id, Some(target_raw))
        };
        if !target_label.starts_with(&prefix) {
            return Err(LukitError::PermissionDenied {
                plugin_id: plugin_id.to_string(),
                permission: "window.close(cross-plugin)".to_string(),
            });
        }
        if let Some(win) = app.get_webview_window(&target_label) {
            let _ = win.close();
            closed += 1;
        }
        return Ok(closed);
    }

    let targets: Vec<WebviewWindow> = app
        .webview_windows()
        .into_iter()
        .filter(|(label, _)| label.starts_with(&prefix))
        .map(|(_, win)| win)
        .collect();
    for win in targets {
        let _ = win.close();
        closed += 1;
    }
    Ok(closed)
}

/// 插件安装、覆盖升级、停用或卸载时，销毁该插件已复用的独立窗口并通知主窗口清理 LRU 保活池
pub fn invalidate_plugin_runtime(app: &AppHandle, plugin_id: &str) {
    let _ = close_plugin_windows(app, plugin_id, None);
    let _ = crate::plugin::capture_frames::release_capture_frame(plugin_id, None);
    let _ = crate::plugin::sidecar_sessions::kill_sidecar_sessions(plugin_id, None);
    crate::plugin::plugin_tray::clear_plugin_tray_menu(app, plugin_id);
    if let Some(main) = app.get_webview_window("main") {
        let _ = main.emit(EVENT_PLUGIN_INVALIDATED, plugin_id);
    }
}

/// 隐藏指定插件的独立窗口（保留 WebView 实例以便下次瞬时热复用，严格按插件前缀隔离）
pub fn hide_plugin_window(
    app: &AppHandle,
    plugin_id: &str,
    label_opt: Option<&str>,
) -> LukitResult<bool> {
    let win = resolve_owned_plugin_window(app, plugin_id, label_opt)?;
    let label = win.label().to_string();
    let _ = set_plugin_window_pinned(app, plugin_id, Some(&label), false);
    emit_plugin_window_lifecycle(&win, &label, "hidden", "api");
    win.hide()?;
    crate::memory::on_plugin_window_hidden(app, &label);
    Ok(true)
}

/// 调整指定插件独立窗口的位置与尺寸（支持逻辑像素或物理像素 unit:"physical"，尺寸范围 24×24 至 16384×8192）
pub fn set_plugin_window_bounds(
    app: &AppHandle,
    plugin_id: &str,
    label_opt: Option<&str>,
    x: Option<f64>,
    y: Option<f64>,
    width: Option<f64>,
    height: Option<f64>,
    physical: bool,
) -> LukitResult<PluginWindowInfo> {
    let win = resolve_owned_plugin_window(app, plugin_id, label_opt)?;
    let scale = if physical {
        1.0
    } else {
        win.scale_factor()
            .ok()
            .filter(|s| s.is_finite() && *s > 0.0)
            .unwrap_or(1.0)
    };

    let next_size = if width.is_some() || height.is_some() {
        let cur = win.outer_size().unwrap_or(PhysicalSize::new(320, 240));
        let pw = width
            .filter(|v| v.is_finite())
            .map(|w| (w.clamp(24.0, 16384.0) * scale).round() as u32)
            .unwrap_or(cur.width);
        let ph = height
            .filter(|v| v.is_finite())
            .map(|h| (h.clamp(24.0, 8192.0) * scale).round() as u32)
            .unwrap_or(cur.height);
        Some((pw.max(24), ph.max(24)))
    } else {
        None
    };

    let next_pos = if x.is_some() || y.is_some() {
        let cur = win.outer_position().unwrap_or(PhysicalPosition::new(0, 0));
        let px = x
            .filter(|v| v.is_finite())
            .map(|lx| (lx * scale).round() as i32)
            .unwrap_or(cur.x);
        let py = y
            .filter(|v| v.is_finite())
            .map(|ly| (ly * scale).round() as i32)
            .unwrap_or(cur.y);
        Some((px, py))
    } else {
        None
    };

    match (next_pos, next_size) {
        (Some((px, py)), Some((pw, ph))) => {
            apply_window_physical_bounds(&win, px, py, pw, ph);
        }
        (None, Some((pw, ph))) => {
            win.set_size(Size::Physical(PhysicalSize::new(pw, ph)))?;
        }
        (Some((px, py)), None) => {
            win.set_position(Position::Physical(PhysicalPosition::new(px, py)))?;
        }
        (None, None) => {}
    }

    Ok(snapshot_window_info(&win, "custom"))
}

/// 列出当前插件已打开的全部独立窗口
pub fn list_plugin_windows(app: &AppHandle, plugin_id: &str) -> LukitResult<Vec<PluginWindowInfo>> {
    validate_plugin_id(plugin_id)?;
    let prefix = plugin_window_prefix(plugin_id);
    let mut list: Vec<PluginWindowInfo> = app
        .webview_windows()
        .into_iter()
        .filter(|(label, _)| label.starts_with(&prefix))
        .map(|(_, win)| snapshot_window_info(&win, "standalone"))
        .collect();
    list.sort_by(|a, b| a.label.cmp(&b.label));
    Ok(list)
}

/// 由全局快捷键或搜索触发：按插件或指定功能切换独立窗口（该目标窗口已开则关，未开则开）
pub fn toggle_plugin_window_for_manifest(
    app: &AppHandle,
    manifest: &PluginManifest,
    feature_code: Option<&str>,
    spec: &PluginWindowSpec,
) -> LukitResult<bool> {
    let clean_feature = feature_code.map(str::trim).filter(|s| !s.is_empty());
    let target_label = build_plugin_window_label(&manifest.id, clean_feature);
    let mode = validate_window_mode(&spec.mode)?;
    let reusable = spec
        .reusable
        .unwrap_or_else(|| matches!(mode, "fullscreen-overlay" | "custom"));
    let layout = WindowLayoutSpec::from_spec(spec);

    if should_debounce_plugin_toggle(&target_label) {
        return Ok(false);
    }

    if let Some(existing) = app.get_webview_window(&target_label) {
        let visible = existing.is_visible().unwrap_or(false);
        let focused = is_window_foreground_or_owned(&existing);
        let minimized = existing.is_minimized().unwrap_or(false);
        // 仅当独立窗口确实可见、未最小化且处于前台聚焦态时才按热键隐藏；若被其他窗口遮挡或失焦，则直接拉起置前
        if visible && !minimized && focused {
            if reusable {
                let _ = set_plugin_window_pinned(app, &manifest.id, Some(&target_label), false);
                emit_plugin_window_lifecycle(&existing, &target_label, "hidden", "toggle");
                let _ = existing.hide();
            } else {
                let _ = existing.close();
            }
            return Ok(false);
        }
        capture_external_foreground_window();
        // 已预热/隐藏的高频独立窗口：直接重定位到当前光标所在屏幕并瞬时显示（免冷启 WebView2）
        if spec.hide_main_window.unwrap_or(true) {
            let _ = hide_launcher(app);
        }
        let cursor_pos = find_cursor_position_from_app(app);
        let snapshot = super::layout::list_displays_snapshot(app);
        if let Some(target) =
            super::layout::resolve_display_target(&snapshot, spec.display.as_deref())
        {
            let (x, y, width, height) = compute_plugin_window_rect_with_layout(
                mode,
                target.bounds.x,
                target.bounds.y,
                target.bounds.width,
                target.bounds.height,
                target.work_area.x,
                target.work_area.y,
                target.work_area.width,
                target.work_area.height,
                target.scale_factor,
                &layout,
                cursor_pos,
            );
            apply_window_physical_bounds(&existing, x, y, width, height);
        }
        if let Some(exclude) = spec.exclude_from_capture {
            let _ = apply_window_exclude_from_capture(&existing, exclude);
        }
        if let Some(ignore) = spec.ignore_cursor_events {
            let _ = existing.set_ignore_cursor_events(ignore);
        }
        if let Some(opacity) = spec.opacity {
            let _ = apply_window_opacity(&existing, opacity);
        }
        mark_plugin_window_shown(&target_label, PLUGIN_WARM_BLUR_GRACE_MS);
        if spec.focus.unwrap_or(true) {
            force_activate_window(&existing);
        } else {
            show_window_no_activate(&existing);
        }
        let _ = existing.emit(EVENT_WINDOW_SHOWN, 0u64);
        emit_plugin_window_lifecycle(&existing, &target_label, "shown", "toggle");
        return Ok(true);
    }

    let entry = spec
        .entry
        .clone()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| {
            if manifest.entry.ends_with(".html") {
                manifest.entry.clone()
            } else {
                "index.html".to_string()
            }
        });

    let feature_title = clean_feature
        .and_then(|fc| manifest.features.iter().find(|f| f.code == fc))
        .map(|f| {
            if f.explain.is_empty() {
                manifest.name.clone()
            } else {
                format!("{} · {}", manifest.name, f.explain)
            }
        })
        .unwrap_or_else(|| manifest.name.clone());

    let opts = PluginWindowOptions {
        mode: mode.to_string(),
        entry,
        label_suffix: clean_feature.map(str::to_string),
        feature_code: clean_feature.map(str::to_string),
        title: Some(feature_title),
        layout,
        display_target: spec.display.clone(),
        transparent: spec.transparent,
        always_on_top: spec.always_on_top,
        hide_on_blur: spec.hide_on_blur,
        hide_main_window: spec.hide_main_window.unwrap_or(true),
        decorations: spec.decorations,
        resizable: spec.resizable,
        skip_taskbar: spec.skip_taskbar,
        reusable: spec.reusable,
        shadow: spec.shadow,
        focus: spec.focus,
        exclude_from_capture: spec.exclude_from_capture,
        ignore_cursor_events: spec.ignore_cursor_events,
        opacity: spec.opacity,
        max_windows: Some(if manifest.permissions.iter().any(|p| p == "window.overlay") {
            super::MAX_OVERLAY_WINDOWS_PER_PLUGIN
        } else {
            MAX_WINDOWS_PER_PLUGIN
        }),
        performance_profile: spec.performance_profile.clone(),
    };

    open_plugin_window(app, &manifest.id, opts)?;
    Ok(true)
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

fn show_window_no_activate(win: &WebviewWindow) {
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

fn apply_window_exclude_from_capture(win: &WebviewWindow, exclude: bool) -> bool {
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

fn apply_window_opacity(win: &WebviewWindow, opacity: f64) -> f64 {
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
