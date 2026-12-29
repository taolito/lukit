use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

use serde::{Deserialize, Serialize};
use serde_json::json;
use tauri::menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem, Submenu};
use tauri::{AppHandle, Emitter, Manager};

use crate::error::{LukitError, LukitResult};

pub const EVENT_TRAY_MENU_CLICK: &str = "lukit://tray-menu-click";
const MAX_TRAY_ITEMS_PER_PLUGIN: usize = 16;
const MAX_MENU_SUBMENU_DEPTH: usize = 3;
const PLUGIN_TRAY_ID_PREFIX: &str = "plugin-tray::";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginTrayMenuItem {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub label: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub checked: Option<bool>,
    #[serde(default)]
    pub separator: bool,
    #[serde(default)]
    pub submenu: Vec<PluginTrayMenuItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginTrayMenuPatch {
    pub id: String,
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub enabled: Option<bool>,
    #[serde(default)]
    pub checked: Option<bool>,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct PluginTrayEntry {
    plugin_name: String,
    items: Vec<PluginTrayMenuItem>,
}

static PLUGIN_TRAY_MENUS: OnceLock<Mutex<BTreeMap<String, PluginTrayEntry>>> = OnceLock::new();
static TRAY_REBUILD_GEN: AtomicU64 = AtomicU64::new(0);
static TRAY_REBUILD_PENDING: AtomicBool = AtomicBool::new(false);

fn tray_menus() -> &'static Mutex<BTreeMap<String, PluginTrayEntry>> {
    PLUGIN_TRAY_MENUS.get_or_init(|| Mutex::new(BTreeMap::new()))
}

fn normalize_tray_items(items: Vec<PluginTrayMenuItem>, depth: usize) -> Vec<PluginTrayMenuItem> {
    items
        .into_iter()
        .take(MAX_TRAY_ITEMS_PER_PLUGIN)
        .map(|mut item| {
            if depth + 1 >= MAX_MENU_SUBMENU_DEPTH {
                item.submenu.clear();
            } else if !item.submenu.is_empty() {
                item.submenu = normalize_tray_items(item.submenu, depth + 1);
            }
            item
        })
        .collect()
}

fn apply_patches_recursive(
    items: &mut [PluginTrayMenuItem],
    patches: &[PluginTrayMenuPatch],
    matched: &mut usize,
    changed: &mut bool,
) {
    for item in items.iter_mut() {
        if !item.separator && !item.id.is_empty() {
            for patch in patches {
                if patch.id == item.id {
                    *matched += 1;
                    if let Some(ref label) = patch.label {
                        if item.label != *label {
                            item.label = label.clone();
                            *changed = true;
                        }
                    }
                    if let Some(enabled) = patch.enabled {
                        if item.enabled != enabled {
                            item.enabled = enabled;
                            *changed = true;
                        }
                    }
                    if let Some(checked) = patch.checked {
                        if item.checked != Some(checked) {
                            item.checked = Some(checked);
                            *changed = true;
                        }
                    }
                }
            }
        }
        if !item.submenu.is_empty() {
            apply_patches_recursive(&mut item.submenu, patches, matched, changed);
        }
    }
}

/// 为指定插件设置动态托盘快捷子菜单项（每级最多 16 项，支持最多 3 级子菜单），并安全在主线程合并刷新 Lukit 主托盘菜单
pub fn set_plugin_tray_menu(
    app: &AppHandle,
    plugin_id: &str,
    plugin_name: &str,
    items: Vec<PluginTrayMenuItem>,
) -> LukitResult<usize> {
    let normalized = normalize_tray_items(items, 0);
    let count = normalized.len();
    let changed = {
        let mut guard = tray_menus().lock().map_err(|_| LukitError::StateLock)?;
        if normalized.is_empty() {
            guard.remove(plugin_id).is_some()
        } else {
            let new_entry = PluginTrayEntry {
                plugin_name: plugin_name.to_string(),
                items: normalized,
            };
            if guard.get(plugin_id) == Some(&new_entry) {
                false
            } else {
                guard.insert(plugin_id.to_string(), new_entry);
                true
            }
        }
    };
    if changed {
        rebuild_lukit_tray_menu(app)?;
    }
    Ok(count)
}

/// 按菜单项 id 局部更新已注册插件托盘菜单的文案、启用状态或勾选态（支持嵌套子菜单与批量补丁），仅在实际变化时刷新主托盘
pub fn update_plugin_tray_menu_items(
    app: &AppHandle,
    plugin_id: &str,
    patches: &[PluginTrayMenuPatch],
) -> LukitResult<(usize, bool)> {
    if patches.is_empty() {
        return Ok((0, false));
    }
    let mut matched = 0usize;
    let mut changed = false;
    {
        let mut guard = tray_menus().lock().map_err(|_| LukitError::StateLock)?;
        if let Some(entry) = guard.get_mut(plugin_id) {
            apply_patches_recursive(&mut entry.items, patches, &mut matched, &mut changed);
        }
    }
    if changed {
        rebuild_lukit_tray_menu(app)?;
    }
    Ok((matched, changed))
}

/// 清理指定插件注册的动态托盘菜单项（插件退出/强杀/停用时自动调用）
pub fn clear_plugin_tray_menu(app: &AppHandle, plugin_id: &str) {
    let removed = tray_menus()
        .lock()
        .ok()
        .map(|mut g| g.remove(plugin_id).is_some())
        .unwrap_or(false);
    if removed {
        let _ = rebuild_lukit_tray_menu(app);
    }
}

fn append_tray_items_to_submenu(
    app: &AppHandle,
    sub: &Submenu<tauri::Wry>,
    pid: &str,
    items: &[PluginTrayMenuItem],
    depth: usize,
) {
    for item in items.iter().take(MAX_TRAY_ITEMS_PER_PLUGIN) {
        if item.separator {
            if let Ok(s) = PredefinedMenuItem::separator(app) {
                let _ = sub.append(&s);
            }
            continue;
        }
        if !item.submenu.is_empty() && depth + 1 < MAX_MENU_SUBMENU_DEPTH {
            if let Ok(nested) = Submenu::new(app, &item.label, item.enabled) {
                append_tray_items_to_submenu(app, &nested, pid, &item.submenu, depth + 1);
                let _ = sub.append(&nested);
            }
            continue;
        }
        let full_id = format!("{PLUGIN_TRAY_ID_PREFIX}{pid}::{}", item.id);
        if let Some(checked) = item.checked {
            if let Ok(mi) =
                CheckMenuItem::with_id(app, &full_id, &item.label, item.enabled, checked, None::<&str>)
            {
                let _ = sub.append(&mi);
            }
        } else if let Ok(mi) =
            MenuItem::with_id(app, &full_id, &item.label, item.enabled, None::<&str>)
        {
            let _ = sub.append(&mi);
        }
    }
}

/// 必须在主 UI 线程执行的实际托盘菜单重建逻辑（Win32/Cocoa/GTK 菜单句柄具主线程亲和性）
fn rebuild_lukit_tray_menu_on_main_thread(app: &AppHandle) -> LukitResult<()> {
    let Some(tray) = app.tray_by_id("lukit-tray") else {
        return Ok(());
    };
    let hotkey = app
        .try_state::<crate::commands::AppState>()
        .and_then(|s| s.config.lock().ok().map(|c| c.shortcut.clone()))
        .unwrap_or_else(|| "Alt+Space".to_string());

    let toggle_label = format!("显示 / 隐藏 Lukit ({hotkey})");
    let menu = Menu::new(app).map_err(|e| LukitError::InvalidPluginAction(e.to_string()))?;

    let toggle_item = MenuItem::with_id(app, "tray_toggle", &toggle_label, true, None::<&str>)
        .map_err(|e| LukitError::InvalidPluginAction(e.to_string()))?;
    let tm_item = MenuItem::with_id(app, "tray_task_manager", "任务管理", true, None::<&str>)
        .map_err(|e| LukitError::InvalidPluginAction(e.to_string()))?;
    let _ = menu.append(&toggle_item);
    let _ = menu.append(&tm_item);

    let snapshot: Vec<(String, PluginTrayEntry)> = tray_menus()
        .lock()
        .ok()
        .map(|g| g.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
        .unwrap_or_default();

    if !snapshot.is_empty() {
        if let Ok(sep) = PredefinedMenuItem::separator(app) {
            let _ = menu.append(&sep);
        }
        for (pid, entry) in snapshot {
            let Ok(sub) = Submenu::new(app, &entry.plugin_name, true) else {
                continue;
            };
            append_tray_items_to_submenu(app, &sub, &pid, &entry.items, 0);
            let _ = menu.append(&sub);
        }
    }

    if let Ok(sep) = PredefinedMenuItem::separator(app) {
        let _ = menu.append(&sep);
    }
    let settings_item = MenuItem::with_id(app, "tray_settings", "软件设置", true, None::<&str>)
        .map_err(|e| LukitError::InvalidPluginAction(e.to_string()))?;
    let rescan_item = MenuItem::with_id(app, "tray_rescan", "重新扫描本地应用", true, None::<&str>)
        .map_err(|e| LukitError::InvalidPluginAction(e.to_string()))?;
    let quit_item = MenuItem::with_id(app, "tray_quit", "退出 Lukit", true, None::<&str>)
        .map_err(|e| LukitError::InvalidPluginAction(e.to_string()))?;
    let _ = menu.append(&settings_item);
    let _ = menu.append(&rescan_item);
    let _ = menu.append(&quit_item);

    tray.set_menu(Some(menu))
        .map_err(|e| LukitError::InvalidPluginAction(e.to_string()))?;
    Ok(())
}

/// 线程安全且合并防抖地调度 Lukit 主系统托盘右键菜单重建：
/// 始终切回主 UI 线程创建并替换原生菜单，避免 Windows 后台线程操作 HMENU 引发崩溃，
/// 并通过代数计数器合并高频并发更新、杜绝死锁与状态丢失。
pub fn rebuild_lukit_tray_menu(app: &AppHandle) -> LukitResult<()> {
    TRAY_REBUILD_GEN.fetch_add(1, Ordering::AcqRel);
    if TRAY_REBUILD_PENDING.swap(true, Ordering::AcqRel) {
        return Ok(());
    }

    let app_handle = app.clone();
    if let Err(err) = app.run_on_main_thread(move || loop {
        let gen_before = TRAY_REBUILD_GEN.load(Ordering::Acquire);
        if let Err(err) = rebuild_lukit_tray_menu_on_main_thread(&app_handle) {
            eprintln!("[lukit] rebuild_lukit_tray_menu failed: {err}");
        }
        if TRAY_REBUILD_GEN.load(Ordering::Acquire) == gen_before {
            TRAY_REBUILD_PENDING.store(false, Ordering::Release);
            if TRAY_REBUILD_GEN.load(Ordering::Acquire) == gen_before {
                break;
            }
            if TRAY_REBUILD_PENDING.swap(true, Ordering::AcqRel) {
                break;
            }
        }
    }) {
        TRAY_REBUILD_PENDING.store(false, Ordering::Release);
        return Err(LukitError::InvalidPluginAction(err.to_string()));
    }
    Ok(())
}

/// 分发插件托盘菜单点击事件至对应插件的所有独立窗口及主窗口停靠 iframe
pub fn handle_tray_menu_event(app: &AppHandle, event_id: &str) -> bool {
    let Some(rest) = event_id.strip_prefix(PLUGIN_TRAY_ID_PREFIX) else {
        return false;
    };
    let Some((plugin_id, item_id)) = rest.split_once("::") else {
        return false;
    };
    let payload = json!({
        "protocolVersion": 2,
        "type": "lukit:tray-menu-click",
        "pluginId": plugin_id,
        "itemId": item_id,
    });
    if let Some(main) = app.get_webview_window(crate::window::MAIN_WINDOW_LABEL) {
        let _ = main.emit_to(main.label(), EVENT_TRAY_MENU_CLICK, payload.clone());
    }
    let prefix = crate::window::plugin_window_prefix(plugin_id);
    for (label, win) in app.webview_windows() {
        if label.starts_with(&prefix) {
            crate::window::dispatch_plugin_window_message(&win, &payload);
        }
    }
    crate::plugin::sidecar_sessions::broadcast_host_event_to_sidecars(
        Some(plugin_id),
        "tray-menu-click",
        json!({
            "pluginId": plugin_id,
            "itemId": item_id,
        }),
    );
    true
}

const CTX_MENU_ID_PREFIX: &str = "plugin-ctx::";
const MAX_CTX_MENU_ITEMS: usize = 32;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginContextMenuItem {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub label: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub checked: Option<bool>,
    #[serde(default)]
    pub separator: bool,
    #[serde(default)]
    pub submenu: Vec<PluginContextMenuItem>,
}

static CTX_MENU_SEQ: AtomicU64 = AtomicU64::new(1);
static CTX_MENU_WAITERS: OnceLock<Mutex<BTreeMap<u64, std::sync::mpsc::SyncSender<String>>>> =
    OnceLock::new();

fn ctx_waiters() -> &'static Mutex<BTreeMap<u64, std::sync::mpsc::SyncSender<String>>> {
    CTX_MENU_WAITERS.get_or_init(|| Mutex::new(BTreeMap::new()))
}

struct CtxMenuWaiterGuard(u64);

impl Drop for CtxMenuWaiterGuard {
    fn drop(&mut self) {
        if let Ok(mut guard) = ctx_waiters().lock() {
            guard.remove(&self.0);
        }
    }
}

/// 处理来自 Tauri app.on_menu_event 的插件原生右键菜单点击事件
pub fn handle_context_menu_event(_app: &AppHandle, event_id: &str) -> bool {
    let Some(rest) = event_id.strip_prefix(CTX_MENU_ID_PREFIX) else {
        return false;
    };
    let Some((seq_str, item_id)) = rest.split_once("::") else {
        return false;
    };
    let Ok(seq) = seq_str.parse::<u64>() else {
        return false;
    };
    if let Ok(mut guard) = ctx_waiters().lock() {
        if let Some(tx) = guard.remove(&seq) {
            let _ = tx.try_send(item_id.to_string());
        }
    }
    true
}

fn append_ctx_items_to_submenu(
    app: &AppHandle,
    sub: &Submenu<tauri::Wry>,
    seq: u64,
    items: &[PluginContextMenuItem],
    depth: usize,
) {
    for item in items.iter().take(MAX_CTX_MENU_ITEMS) {
        if item.separator {
            if let Ok(s) = PredefinedMenuItem::separator(app) {
                let _ = sub.append(&s);
            }
            continue;
        }
        if !item.submenu.is_empty() && depth + 1 < MAX_MENU_SUBMENU_DEPTH {
            if let Ok(nested) = Submenu::new(app, &item.label, item.enabled) {
                append_ctx_items_to_submenu(app, &nested, seq, &item.submenu, depth + 1);
                let _ = sub.append(&nested);
            }
            continue;
        }
        let full_id = format!("{CTX_MENU_ID_PREFIX}{seq}::{}", item.id);
        if let Some(checked) = item.checked {
            if let Ok(mi) =
                CheckMenuItem::with_id(app, &full_id, &item.label, item.enabled, checked, None::<&str>)
            {
                let _ = sub.append(&mi);
            }
        } else if let Ok(mi) =
            MenuItem::with_id(app, &full_id, &item.label, item.enabled, None::<&str>)
        {
            let _ = sub.append(&mi);
        }
    }
}

/// 在指定插件独立窗口（或主窗口）的光标处弹出原生系统右键菜单（突破小尺寸悬浮窗边界裁切），返回用户选中的 item.id 或 None
pub async fn show_plugin_context_menu(
    app: &AppHandle,
    plugin_id: &str,
    label_opt: Option<&str>,
    items: Vec<PluginContextMenuItem>,
    x_opt: Option<f64>,
    y_opt: Option<f64>,
) -> LukitResult<Option<String>> {
    if items.is_empty() {
        return Ok(None);
    }
    let target_win = match crate::window::resolve_owned_plugin_window(app, plugin_id, label_opt) {
        Ok(w) => w,
        Err(_) => app
            .get_webview_window(crate::window::MAIN_WINDOW_LABEL)
            .ok_or_else(|| LukitError::InvalidPluginAction("未找到可弹出右键菜单的目标窗口".into()))?,
    };

    let seq = CTX_MENU_SEQ.fetch_add(1, Ordering::Relaxed);
    let (res_tx, res_rx) = std::sync::mpsc::sync_channel::<String>(1);
    {
        let mut guard = ctx_waiters().lock().map_err(|_| LukitError::StateLock)?;
        while guard.len() >= 64 {
            let _ = guard.pop_first();
        }
        guard.insert(seq, res_tx);
    }
    let _waiter_guard = CtxMenuWaiterGuard(seq);

    let app_clone = app.clone();
    let (tx, rx) = std::sync::mpsc::channel::<LukitResult<()>>();

    app.run_on_main_thread(move || {
        let res = (|| -> LukitResult<()> {
            let menu = Menu::new(&app_clone)
                .map_err(|e| LukitError::InvalidPluginAction(e.to_string()))?;
            for item in items.iter().take(MAX_CTX_MENU_ITEMS) {
                if item.separator {
                    if let Ok(s) = PredefinedMenuItem::separator(&app_clone) {
                        let _ = menu.append(&s);
                    }
                    continue;
                }
                if !item.submenu.is_empty() {
                    if let Ok(sub) = Submenu::new(&app_clone, &item.label, item.enabled) {
                        append_ctx_items_to_submenu(&app_clone, &sub, seq, &item.submenu, 0);
                        let _ = menu.append(&sub);
                    }
                    continue;
                }
                let full_id = format!("{CTX_MENU_ID_PREFIX}{seq}::{}", item.id);
                if let Some(checked) = item.checked {
                    if let Ok(mi) = CheckMenuItem::with_id(
                        &app_clone,
                        &full_id,
                        &item.label,
                        item.enabled,
                        checked,
                        None::<&str>,
                    ) {
                        let _ = menu.append(&mi);
                    }
                } else if let Ok(mi) = MenuItem::with_id(
                    &app_clone,
                    &full_id,
                    &item.label,
                    item.enabled,
                    None::<&str>,
                ) {
                    let _ = menu.append(&mi);
                }
            }

            if let (Some(x), Some(y)) = (x_opt, y_opt) {
                target_win
                    .popup_menu_at(&menu, tauri::LogicalPosition::new(x, y))
                    .map_err(|e| LukitError::InvalidPluginAction(e.to_string()))?;
            } else {
                target_win
                    .popup_menu(&menu)
                    .map_err(|e| LukitError::InvalidPluginAction(e.to_string()))?;
            }
            Ok(())
        })();
        let _ = tx.send(res);
    })
    .map_err(|e| LukitError::InvalidPluginAction(e.to_string()))?;

    let selected = tauri::async_runtime::spawn_blocking(move || -> LukitResult<Option<String>> {
        let popup_res = rx
            .recv()
            .map_err(|_| LukitError::InvalidPluginAction("原生右键菜单通道异常".into()))?;
        popup_res?;
        Ok(res_rx
            .recv_timeout(std::time::Duration::from_millis(250))
            .ok())
    })
    .await
    .map_err(|e| LukitError::InvalidPluginAction(format!("原生右键菜单任务异常：{e}")))??;
    drop(_waiter_guard);
    Ok(selected)
}
