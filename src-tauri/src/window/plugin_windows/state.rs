use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use serde_json::json;
use tauri::{AppHandle, Emitter, Manager, PhysicalPosition, PhysicalSize, WebviewWindow};

use crate::error::{LukitError, LukitResult};
use crate::window::focus::{force_activate_window, pinned_plugin_set};
use crate::window::{now_ms, EVENT_CLIPBOARD_CHANGED, MAIN_WINDOW_LABEL, PLUGIN_WIN_PREFIX};

use super::appearance::resolve_owned_plugin_window;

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
/// 记录以 focus=false（SW_SHOWNOACTIVATE）打开的插件独立窗口（用于精准管理外部点击监听与置顶，不影响 focus=true 窗口）
static PLUGIN_NO_ACTIVATE_WINDOWS: OnceLock<Mutex<std::collections::HashSet<String>>> = OnceLock::new();
/// 记录进入系统任务栏（skip_taskbar = false）的插件独立窗口：此类窗口不因失焦/点击外部关闭，需按 Esc 或显式关闭
static PLUGIN_TASKBAR_WINDOWS: OnceLock<Mutex<std::collections::HashSet<String>>> = OnceLock::new();
/// 窗口位置/尺寸事件节流状态表：label -> (last_emit_ms, pending_seq)
static PLUGIN_BOUNDS_THROTTLE: OnceLock<Mutex<HashMap<String, (u64, u64)>>> = OnceLock::new();

pub(super) fn plugin_transparent_set() -> &'static Mutex<std::collections::HashSet<String>> {
    PLUGIN_TRANSPARENT_WINDOWS.get_or_init(|| Mutex::new(std::collections::HashSet::new()))
}

pub(super) fn plugin_no_activate_set() -> &'static Mutex<std::collections::HashSet<String>> {
    PLUGIN_NO_ACTIVATE_WINDOWS.get_or_init(|| Mutex::new(std::collections::HashSet::new()))
}

pub(in crate::window) fn plugin_taskbar_set() -> &'static Mutex<std::collections::HashSet<String>> {
    PLUGIN_TASKBAR_WINDOWS.get_or_init(|| Mutex::new(std::collections::HashSet::new()))
}

pub(in crate::window) fn is_plugin_window_in_taskbar(label: &str) -> bool {
    plugin_taskbar_set()
        .lock()
        .ok()
        .map(|s| s.contains(label))
        .unwrap_or(false)
}

pub(super) fn plugin_bounds_throttle_map() -> &'static Mutex<HashMap<String, (u64, u64)>> {
    PLUGIN_BOUNDS_THROTTLE.get_or_init(|| Mutex::new(HashMap::new()))
}

pub(in crate::window) fn plugin_blur_map() -> &'static Mutex<HashMap<String, (bool, bool)>> {
    PLUGIN_WINDOW_BLUR_STATE.get_or_init(|| Mutex::new(HashMap::new()))
}

pub(super) fn plugin_shown_map() -> &'static Mutex<HashMap<String, (u64, u64)>> {
    PLUGIN_WINDOW_SHOWN_STATE.get_or_init(|| Mutex::new(HashMap::new()))
}

pub(super) fn plugin_toggle_map() -> &'static Mutex<HashMap<String, u64>> {
    PLUGIN_WINDOW_TOGGLE_STATE.get_or_init(|| Mutex::new(HashMap::new()))
}

pub(super) fn plugin_owner_map() -> &'static Mutex<HashMap<String, String>> {
    PLUGIN_WINDOW_OWNERS.get_or_init(|| Mutex::new(HashMap::new()))
}

/// 查询独立插件窗口 label 对应的权威归属插件 ID（供 IPC 网关校验调用方身份，防跨插件伪造 pluginId）
pub fn resolve_plugin_window_owner(label: &str) -> Option<String> {
    plugin_owner_map()
        .lock()
        .ok()
        .and_then(|m| m.get(label).cloned())
}

pub fn mark_plugin_window_shown(label: &str, grace_ms: u64) {
    if let Ok(mut map) = plugin_shown_map().lock() {
        map.insert(label.to_string(), (now_ms(), grace_ms));
    }
    // 窗口重新显示时唤醒任务栏置顶保活与全屏监听线程
    if let Some((_, cvar)) = ABOVE_TASKBAR_WINDOWS.get() {
        cvar.notify_one();
    }
    crate::plugin::gateway::notify_fullscreen_watcher();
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

pub(in crate::window) fn should_debounce_plugin_toggle(label: &str) -> bool {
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

static ABOVE_TASKBAR_WINDOWS: OnceLock<(Mutex<std::collections::HashSet<String>>, std::sync::Condvar)> =
    OnceLock::new();
static ABOVE_TASKBAR_WATCHER_STARTED: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

pub(super) fn above_taskbar_state(
) -> &'static (Mutex<std::collections::HashSet<String>>, std::sync::Condvar) {
    ABOVE_TASKBAR_WINDOWS
        .get_or_init(|| (Mutex::new(std::collections::HashSet::new()), std::sync::Condvar::new()))
}

pub(super) fn above_taskbar_set() -> &'static Mutex<std::collections::HashSet<String>> {
    &above_taskbar_state().0
}

pub(super) fn ensure_above_taskbar_watcher(app: &AppHandle) {
    if ABOVE_TASKBAR_WATCHER_STARTED.swap(true, std::sync::atomic::Ordering::AcqRel) {
        return;
    }
    let app_clone = app.clone();
    let _ = std::thread::Builder::new()
        .name("lukit-above-taskbar".into())
        .spawn(move || {
            let (lock, cvar) = above_taskbar_state();
            loop {
                let labels: Vec<String> = {
                    let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
                    loop {
                        // 清理已销毁的窗口标签
                        guard.retain(|lbl| app_clone.get_webview_window(lbl).is_some());
                        let any_visible = guard.iter().any(|lbl| {
                            app_clone
                                .get_webview_window(lbl)
                                .and_then(|w| w.is_visible().ok())
                                .unwrap_or(false)
                        });
                        // 集合为空或所有复用窗口均处于隐藏态时进入零唤醒休眠，由 mark_plugin_window_shown 唤醒
                        if guard.is_empty() || !any_visible {
                            guard = cvar.wait(guard).unwrap_or_else(|e| e.into_inner());
                            continue;
                        }
                        break guard.iter().cloned().collect();
                    }
                };
                std::thread::sleep(std::time::Duration::from_millis(800));
                for lbl in labels {
                    let Some(win) = app_clone.get_webview_window(&lbl) else {
                        if let Ok(mut s) = lock.lock() {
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
    let (lock, cvar) = above_taskbar_state();
    if enabled {
        win.set_always_on_top(true)?;
        if let Ok(mut s) = lock.lock() {
            s.insert(label);
            cvar.notify_one();
        }
        ensure_above_taskbar_watcher(app);
    } else if let Ok(mut s) = lock.lock() {
        s.remove(&label);
    }
    Ok(enabled)
}

pub(in crate::window) fn clear_plugin_window_tracking(label: &str) {
    super::outside_click::unregister_no_activate_blur_watch(label);
    super::hit_region::clear_plugin_window_hit_region(label);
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
    if let Ok(mut set) = plugin_no_activate_set().lock() {
        set.remove(label);
    }
    if let Ok(mut set) = plugin_taskbar_set().lock() {
        set.remove(label);
    }
    if let Ok(mut map) = plugin_bounds_throttle_map().lock() {
        map.remove(label);
    }
    if let Some((lock, _)) = BOUNDS_COALESCER.get() {
        if let Ok(mut pending) = lock.lock() {
            pending.remove(label);
        }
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
            "if (typeof window.__lukitDispatchHostMessage === 'function') {{ window.__lukitDispatchHostMessage({serialized}); }} else {{ try {{ var o = (window.location && window.location.origin && window.location.origin !== 'null') ? window.location.origin : '*'; window.postMessage({serialized}, o); }} catch (_) {{}} }}"
        );
        let _ = win.eval(&script);
    }
}

pub(super) fn emit_plugin_window_lifecycle(win: &WebviewWindow, label: &str, state: &str, reason: &str) {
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

pub(super) fn snapshot_window_bounds_json(win: &WebviewWindow, label: &str, reason: Option<&str>) -> serde_json::Value {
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

struct PendingBoundsFlush {
    seq: u64,
    due: std::time::Instant,
    win: WebviewWindow,
    reason: String,
}

static BOUNDS_COALESCER: OnceLock<(Mutex<HashMap<String, PendingBoundsFlush>>, std::sync::Condvar)> =
    OnceLock::new();
static BOUNDS_COALESCER_STARTED: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

fn bounds_coalescer() -> &'static (Mutex<HashMap<String, PendingBoundsFlush>>, std::sync::Condvar) {
    BOUNDS_COALESCER.get_or_init(|| (Mutex::new(HashMap::new()), std::sync::Condvar::new()))
}

fn ensure_bounds_coalescer() {
    if BOUNDS_COALESCER_STARTED.swap(true, std::sync::atomic::Ordering::AcqRel) {
        return;
    }
    let _ = std::thread::Builder::new()
        .name("lukit-bounds-coalescer".into())
        .spawn(move || {
            let (lock, cvar) = bounds_coalescer();
            loop {
                let due_items: Vec<(String, PendingBoundsFlush)> = {
                    let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
                    loop {
                        if guard.is_empty() {
                            guard = cvar.wait(guard).unwrap_or_else(|e| e.into_inner());
                            continue;
                        }
                        let now = std::time::Instant::now();
                        let earliest = guard.values().map(|e| e.due).min();
                        let Some(earliest) = earliest else {
                            continue;
                        };
                        if earliest > now {
                            let wait = earliest.saturating_duration_since(now);
                            let (next, _) = cvar
                                .wait_timeout(guard, wait)
                                .unwrap_or_else(|e| e.into_inner());
                            guard = next;
                            continue;
                        }
                        let ready_keys: Vec<String> = guard
                            .iter()
                            .filter(|(_, e)| e.due <= now)
                            .map(|(k, _)| k.clone())
                            .collect();
                        let mut out = Vec::with_capacity(ready_keys.len());
                        for k in ready_keys {
                            if let Some(item) = guard.remove(&k) {
                                out.push((k, item));
                            }
                        }
                        break out;
                    }
                };
                for (label_owned, item) in due_items {
                    let is_latest = plugin_bounds_throttle_map()
                        .lock()
                        .ok()
                        .and_then(|mut map| match map.get_mut(&label_owned) {
                            Some(entry) if entry.1 == item.seq => {
                                entry.0 = now_ms();
                                Some(true)
                            }
                            _ => Some(false),
                        })
                        .unwrap_or(false);
                    if !is_latest {
                        continue;
                    }
                    let app_h = item.win.app_handle().clone();
                    let win_c = item.win;
                    let reason_c = item.reason;
                    let _ = app_h.run_on_main_thread(move || {
                        let payload =
                            snapshot_window_bounds_json(&win_c, &label_owned, Some(&reason_c));
                        dispatch_plugin_window_message(&win_c, &payload);
                    });
                }
            }
        });
}

pub(super) fn emit_plugin_window_bounds(win: &WebviewWindow, label: &str, reason: &str) {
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
        if let Some((lock, _)) = BOUNDS_COALESCER.get() {
            if let Ok(mut pending) = lock.lock() {
                pending.remove(label);
            }
        }
        let payload = snapshot_window_bounds_json(win, label, Some(reason));
        dispatch_plugin_window_message(win, &payload);
        return;
    }
    // 单线程尾沿合并：拖动/缩放期间仅覆写最新记录并唤醒单条 Condvar 线程，杜绝高频 spawn OS 线程
    ensure_bounds_coalescer();
    let (lock, cvar) = bounds_coalescer();
    if let Ok(mut pending) = lock.lock() {
        pending.insert(
            label.to_string(),
            PendingBoundsFlush {
                seq,
                due: std::time::Instant::now()
                    + std::time::Duration::from_millis(PLUGIN_BOUNDS_EMIT_INTERVAL_MS),
                win: win.clone(),
                reason: reason.to_string(),
            },
        );
        cvar.notify_one();
    }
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
        let _ = main_win.emit_to(main_win.label(), EVENT_CLIPBOARD_CHANGED, payload.clone());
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
