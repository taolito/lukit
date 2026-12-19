use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::Serialize;
use serde_json::json;
use tauri::{
    AppHandle, Emitter, Manager, Monitor, PhysicalPosition, PhysicalSize, Position, Size,
    WebviewUrl, WebviewWindow, WebviewWindowBuilder, WindowEvent,
};

use crate::error::{LukitError, LukitResult};
use crate::plugin::manifest::{validate_plugin_id, PluginManifest, PluginWindowSpec};
use crate::plugin::protocol::build_plugin_entry_url;

pub const MAIN_WINDOW_LABEL: &str = "main";
pub const EVENT_WINDOW_SHOWN: &str = "lukit://window-shown";
pub const EVENT_WINDOW_HIDDEN: &str = "lukit://window-hidden";
pub const EVENT_INDEX_UPDATED: &str = "lukit://index-updated";
pub const EVENT_OPEN_VIEW: &str = "lukit://open-view";
pub const EVENT_OPEN_PLUGIN: &str = "lukit://open-plugin";
pub const EVENT_EXIT_PLUGIN: &str = "lukit://exit-plugin";
pub const EVENT_CLIPBOARD_CHANGED: &str = "lukit://clipboard-changed";
pub const EVENT_PLUGIN_INVALIDATED: &str = "lukit://plugin-invalidated";
pub const EVENT_THEME_CHANGED: &str = "lukit://theme-changed";

pub const PLUGIN_WIN_PREFIX: &str = "plugin-win-";
pub const MAX_WINDOWS_PER_PLUGIN: usize = 2;

const WINDOW_LOGICAL_WIDTH: f64 = 760.0;
/// 主窗口在 Windows 上固定保持最大逻辑高度，通过 Win32 SetWindowRgn 动态裁剪可视/可点击区域，
/// 彻底避免每次输入/删除调用 SetWindowPos 导致 WebView2 DirectComposition SwapChain 重建与拉伸抽动
pub const MAIN_WINDOW_FIXED_HEIGHT: f64 = 492.0;
static LAST_MAIN_LOGICAL_HEIGHT_BITS: AtomicU64 = AtomicU64::new(187.0f64.to_bits());
#[cfg(target_os = "windows")]
static LAST_MAIN_RGN_PACKED: AtomicU64 = AtomicU64::new(0);

static LAST_HIDDEN_MS: AtomicU64 = AtomicU64::new(0);
static LAST_SHOWN_MS: AtomicU64 = AtomicU64::new(0);
static MAIN_SHOW_GEN: AtomicU64 = AtomicU64::new(0);
static MAIN_VISIBLE: AtomicBool = AtomicBool::new(false);
static MAIN_HAD_FOREGROUND: AtomicBool = AtomicBool::new(false);
static LAST_TOGGLE_MS: AtomicU64 = AtomicU64::new(0);
static MAIN_WINDOW_PINNED: AtomicBool = AtomicBool::new(false);
static LAST_EXTERNAL_HWND: AtomicIsize = AtomicIsize::new(0);
static PINNED_TRACKER_RUNNING: AtomicBool = AtomicBool::new(false);
static PINNED_PLUGIN_WINDOWS: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
static MAIN_APP_HANDLE: OnceLock<AppHandle> = OnceLock::new();

/// 主窗口在尚未拿到首次前台焦点时的激活重试窗口（毫秒）；一旦拿过前台焦点或发生外部点击即刻退出宽限
pub const SHOW_BLUR_GRACE_MS: u64 = 450;
/// 尚未拿到首次前台焦点时允许的最大置前激活重试次数
const MAX_ACTIVATE_RETRIES: u8 = 3;
/// 失焦后二次确认延迟（毫秒）：过滤主窗 HWND 与 WebView2/iframe 子窗口之间的瞬时焦点交接，同时保证外部点击毫秒级响应
const BLUR_CONFIRM_DELAY_MS: u64 = 60;
/// 主窗口可见期前台不变式轮询间隔（毫秒）：隐藏时零线程零开销，可见时兜底任何丢失的 WM_ACTIVATE(WA_INACTIVE)
const FOREGROUND_WATCHDOG_INTERVAL_MS: u64 = 100;
/// 全局热键/托盘重复触发防抖窗口（毫秒）
const TOGGLE_DEBOUNCE_MS: u64 = 100;

/// 纯状态决策：根据当前显示阶段决定“未处于前台”时应采取的动作（可单测）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnfocusedAction {
    /// 保持打开（已固定、关闭失焦隐藏，或系统 UIPI 暂时限制前台切换且无外部点击）
    KeepOpen,
    /// 尚未获得首次前台焦点且在激活宽限内（且无外部鼠标点击），补发置前激活
    RetryActivate,
    /// 确认焦点已离开主窗（或用户点击了主窗外部），立即隐藏
    Hide,
}

pub fn decide_unfocused_action(
    hide_on_blur: bool,
    pinned: bool,
    had_foreground: bool,
    elapsed_since_show_ms: u64,
    retry_count: u8,
    external_mouse_down: bool,
) -> UnfocusedAction {
    if !hide_on_blur || pinned {
        return UnfocusedAction::KeepOpen;
    }
    if had_foreground || external_mouse_down {
        return UnfocusedAction::Hide;
    }
    if retry_count < MAX_ACTIVATE_RETRIES && elapsed_since_show_ms < SHOW_BLUR_GRACE_MS {
        return UnfocusedAction::RetryActivate;
    }
    // 若始终未拿到首次前台（例如此前粘贴目标是管理员权限窗口受 UIPI 限制）且用户未点击外部，
    // 绝不静默自杀隐藏窗口导致“快捷键无法打开”，而是保持置顶可见直至用户点击内部或点击外部
    UnfocusedAction::KeepOpen
}

pub fn mark_window_shown() {
    MAIN_SHOW_GEN.fetch_add(1, Ordering::AcqRel);
    MAIN_VISIBLE.store(true, Ordering::Release);
    MAIN_HAD_FOREGROUND.store(false, Ordering::Release);
    LAST_SHOWN_MS.store(now_ms(), Ordering::Relaxed);
}

pub fn mark_main_had_foreground() {
    MAIN_HAD_FOREGROUND.store(true, Ordering::Release);
}

pub fn main_had_foreground() -> bool {
    MAIN_HAD_FOREGROUND.load(Ordering::Acquire)
}

pub fn current_main_show_gen() -> u64 {
    MAIN_SHOW_GEN.load(Ordering::Acquire)
}

pub fn elapsed_since_shown_ms() -> u64 {
    let last = LAST_SHOWN_MS.load(Ordering::Relaxed);
    if last == 0 {
        return u64::MAX;
    }
    now_ms().saturating_sub(last)
}

/// 仅在“尚未获得首次前台焦点”且处于极短激活宽限内返回 true；一旦曾获得前台焦点，外部点击立刻生效
pub fn is_within_show_grace_period() -> bool {
    if main_had_foreground() {
        return false;
    }
    elapsed_since_shown_ms() < SHOW_BLUR_GRACE_MS
}

#[cfg(target_os = "windows")]
fn is_hwnd_foreground_or_owned(hwnd_raw: isize) -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetAncestor, GetForegroundWindow, IsChild, GA_ROOTOWNER,
    };
    if hwnd_raw == 0 {
        return false;
    }
    let hwnd = hwnd_raw as windows_sys::Win32::Foundation::HWND;
    unsafe {
        let fg = GetForegroundWindow();
        if fg.is_null() {
            return false;
        }
        if fg == hwnd || IsChild(hwnd, fg) != 0 {
            return true;
        }
        GetAncestor(fg, GA_ROOTOWNER) == hwnd
    }
}

#[cfg(target_os = "windows")]
fn is_any_mouse_button_down() -> bool {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        GetAsyncKeyState, VK_LBUTTON, VK_MBUTTON, VK_RBUTTON,
    };
    unsafe {
        ((GetAsyncKeyState(VK_LBUTTON as i32) as u16 & 0x8000) != 0)
            || ((GetAsyncKeyState(VK_RBUTTON as i32) as u16 & 0x8000) != 0)
            || ((GetAsyncKeyState(VK_MBUTTON as i32) as u16 & 0x8000) != 0)
    }
}

#[cfg(not(target_os = "windows"))]
fn is_any_mouse_button_down() -> bool {
    false
}

/// 判断鼠标指针当前是否位于目标窗口的可视区域内（用于精准区分点击主窗内部与点击主窗外部）
#[cfg(target_os = "windows")]
fn is_cursor_inside_hwnd(hwnd_raw: isize) -> bool {
    use windows_sys::Win32::Foundation::{POINT, RECT};
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetCursorPos, GetWindowRect};
    if hwnd_raw == 0 {
        return false;
    }
    let hwnd = hwnd_raw as windows_sys::Win32::Foundation::HWND;
    unsafe {
        let mut pt = POINT { x: 0, y: 0 };
        let mut rect = RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        if GetCursorPos(&mut pt) == 0 || GetWindowRect(hwnd, &mut rect) == 0 {
            return false;
        }
        let packed = LAST_MAIN_RGN_PACKED.load(Ordering::Acquire);
        let vis_h = if packed != 0 {
            (packed & 0xFFFF_FFFF) as i32
        } else {
            rect.bottom - rect.top
        };
        let bottom = (rect.top + vis_h).min(rect.bottom);
        pt.x >= rect.left && pt.x < rect.right && pt.y >= rect.top && pt.y < bottom
    }
}

#[cfg(not(target_os = "windows"))]
fn is_cursor_inside_hwnd(_hwnd_raw: isize) -> bool {
    false
}

/// 判断目标窗口（或其 WebView2 / 跨源 iframe 子窗口与所属弹窗）当前是否仍处于系统前台
#[cfg(target_os = "windows")]
pub fn is_window_foreground_or_owned(window: &WebviewWindow) -> bool {
    let Ok(raw_hwnd) = window.hwnd() else {
        return window.is_focused().unwrap_or(false);
    };
    is_hwnd_foreground_or_owned(raw_hwnd.0 as isize)
}

#[cfg(not(target_os = "windows"))]
pub fn is_window_foreground_or_owned(window: &WebviewWindow) -> bool {
    window.is_focused().unwrap_or(false)
}

fn read_hide_on_blur(app: &AppHandle) -> bool {
    app.try_state::<crate::commands::AppState>()
        .and_then(|s| s.config.lock().ok().map(|c| c.window.hide_on_blur))
        .unwrap_or(true)
}

/// 主窗口收到原生失焦事件后做短延迟二次校验：不盲目吞掉事件，仅过滤仍属于主窗/WebView2 子窗口的内部焦点交接
pub fn schedule_main_blur_hide(app: &AppHandle) {
    if is_main_window_pinned() {
        return;
    }
    let expected_gen = current_main_show_gen();
    let app_handle = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(BLUR_CONFIRM_DELAY_MS));
        if current_main_show_gen() != expected_gen
            || !MAIN_VISIBLE.load(Ordering::Acquire)
            || is_main_window_pinned()
        {
            return;
        }
        if !read_hide_on_blur(&app_handle) {
            return;
        }
        let app_for_main = app_handle.clone();
        let _ = app_handle.run_on_main_thread(move || {
            if current_main_show_gen() != expected_gen
                || !MAIN_VISIBLE.load(Ordering::Acquire)
                || is_main_window_pinned()
            {
                return;
            }
            let Some(main_win) = app_for_main.get_webview_window(MAIN_WINDOW_LABEL) else {
                return;
            };
            if !main_win.is_visible().unwrap_or(false) {
                return;
            }
            if is_window_foreground_or_owned(&main_win) {
                mark_main_had_foreground();
                return;
            }
            #[cfg(target_os = "windows")]
            let external_click = is_any_mouse_button_down()
                && main_win
                    .hwnd()
                    .map(|h| !is_cursor_inside_hwnd(h.0 as isize))
                    .unwrap_or(true);
            #[cfg(not(target_os = "windows"))]
            let external_click = is_any_mouse_button_down();

            // 仅当已拿到过前台焦点后失焦、或用户确实点击了主窗外部时立即隐藏；未拿到首次前台时交由看门狗补激活
            if matches!(
                decide_unfocused_action(
                    true,
                    false,
                    main_had_foreground(),
                    elapsed_since_shown_ms(),
                    0,
                    external_click,
                ),
                UnfocusedAction::Hide
            ) {
                hide_window_and_schedule_trim(&app_for_main, &main_win);
            }
        });
    });
}

/// 主窗口可见期的前台不变式守护线程（仅在窗口可见时运行，隐藏即刻退出、零后台开销）：
/// 确保“可见 + 开启失焦隐藏 + 未固定”时，窗口要么真正持有系统前台焦点（光标在搜索框），要么在失焦后可靠关闭。
pub fn spawn_main_foreground_watchdog(app: &AppHandle, window: &WebviewWindow, expected_gen: u64) {
    #[cfg(target_os = "windows")]
    let hwnd_raw: isize = window.hwnd().map(|h| h.0 as isize).unwrap_or(0);
    #[cfg(not(target_os = "windows"))]
    let _ = window;

    let app_handle = app.clone();
    std::thread::spawn(move || {
        let mut retry_count: u8 = 0;
        let mut unfocused_ticks: u8 = 0;

        loop {
            std::thread::sleep(std::time::Duration::from_millis(
                FOREGROUND_WATCHDOG_INTERVAL_MS,
            ));
            if current_main_show_gen() != expected_gen || !MAIN_VISIBLE.load(Ordering::Acquire) {
                break;
            }

            #[cfg(target_os = "windows")]
            let fg_owned = is_hwnd_foreground_or_owned(hwnd_raw);
            #[cfg(not(target_os = "windows"))]
            let fg_owned = app_handle
                .get_webview_window(MAIN_WINDOW_LABEL)
                .map(|w| w.is_focused().unwrap_or(false))
                .unwrap_or(false);

            if fg_owned {
                mark_main_had_foreground();
                unfocused_ticks = 0;
                continue;
            }

            let hide_on_blur = read_hide_on_blur(&app_handle);
            let pinned = is_main_window_pinned();
            #[cfg(target_os = "windows")]
            let external_click = is_any_mouse_button_down() && !is_cursor_inside_hwnd(hwnd_raw);
            #[cfg(not(target_os = "windows"))]
            let external_click = is_any_mouse_button_down();

            let action = decide_unfocused_action(
                hide_on_blur,
                pinned,
                main_had_foreground(),
                elapsed_since_shown_ms(),
                retry_count,
                external_click,
            );

            match action {
                UnfocusedAction::KeepOpen => {
                    unfocused_ticks = 0;
                }
                UnfocusedAction::RetryActivate => {
                    retry_count = retry_count.saturating_add(1);
                    let app_for_main = app_handle.clone();
                    let _ = app_handle.run_on_main_thread(move || {
                        if current_main_show_gen() != expected_gen
                            || !MAIN_VISIBLE.load(Ordering::Acquire)
                        {
                            return;
                        }
                        if let Some(main_win) = app_for_main.get_webview_window(MAIN_WINDOW_LABEL) {
                            if main_win.is_visible().unwrap_or(false)
                                && !is_window_foreground_or_owned(&main_win)
                            {
                                force_activate_window(&main_win);
                            }
                        }
                    });
                }
                UnfocusedAction::Hide => {
                    unfocused_ticks = unfocused_ticks.saturating_add(1);
                    if unfocused_ticks >= 1 {
                        let app_for_main = app_handle.clone();
                        let _ = app_handle.run_on_main_thread(move || {
                            if current_main_show_gen() != expected_gen
                                || !MAIN_VISIBLE.load(Ordering::Acquire)
                                || is_main_window_pinned()
                                || !read_hide_on_blur(&app_for_main)
                            {
                                return;
                            }
                            if let Some(main_win) =
                                app_for_main.get_webview_window(MAIN_WINDOW_LABEL)
                            {
                                if main_win.is_visible().unwrap_or(false)
                                    && !is_window_foreground_or_owned(&main_win)
                                {
                                    hide_window_and_schedule_trim(&app_for_main, &main_win);
                                }
                            }
                        });
                        break;
                    }
                }
            }
        }
    });
}
/// 独立插件窗口首次冷创建后的焦点稳定保护期（毫秒）：覆盖 WebView2 子窗口初始化与热键释放时的瞬时假失焦
pub const PLUGIN_COLD_BLUR_GRACE_MS: u64 = 500;
/// 独立插件窗口复现显示后的焦点稳定保护期（毫秒）
pub const PLUGIN_WARM_BLUR_GRACE_MS: u64 = 320;
/// 独立插件窗口切换快捷键防抖窗口（毫秒）
const PLUGIN_TOGGLE_DEBOUNCE_MS: u64 = 120;

/// 独立插件窗口失焦隐藏状态表：label -> (hide_on_blur, reusable)
static PLUGIN_WINDOW_BLUR_STATE: OnceLock<Mutex<HashMap<String, (bool, bool)>>> = OnceLock::new();
/// 独立插件窗口显示保护期记录：label -> (shown_ms, grace_ms)
static PLUGIN_WINDOW_SHOWN_STATE: OnceLock<Mutex<HashMap<String, (u64, u64)>>> = OnceLock::new();
/// 独立插件窗口防抖记录：label -> last_toggle_ms
static PLUGIN_WINDOW_TOGGLE_STATE: OnceLock<Mutex<HashMap<String, u64>>> = OnceLock::new();
/// 独立插件窗口归属表：label -> plugin_id（供剪贴板广播等跨窗口事件做严格权限隔离）
static PLUGIN_WINDOW_OWNERS: OnceLock<Mutex<HashMap<String, String>>> = OnceLock::new();

fn plugin_blur_map() -> &'static Mutex<HashMap<String, (bool, bool)>> {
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

fn clear_plugin_window_tracking(label: &str) {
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
}

/// 跨平台可靠前台激活窗口：在 Windows 上绕过 Foreground Lock，确保窗口稳定置前并把焦点交给 WebView2
pub fn force_activate_window(window: &WebviewWindow) {
    if window.is_minimized().unwrap_or(false) {
        let _ = window.unminimize();
    }
    let _ = window.show();

    #[cfg(target_os = "windows")]
    {
        use windows_sys::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
            GetAsyncKeyState, SendInput, SetActiveWindow, SetFocus, INPUT, INPUT_0,
            INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, VK_RMENU,
        };
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            AllowSetForegroundWindow, BringWindowToTop, GetForegroundWindow,
            GetWindowThreadProcessId, IsIconic, SetForegroundWindow, SetWindowPos, ShowWindow,
            ASFW_ANY, HWND_TOPMOST, SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW, SW_RESTORE, SW_SHOW,
        };

        if let Ok(raw_hwnd) = window.hwnd() {
            let hwnd = raw_hwnd.0 as windows_sys::Win32::Foundation::HWND;
            unsafe {
                let _ = AllowSetForegroundWindow(ASFW_ANY);
                if IsIconic(hwnd) != 0 {
                    ShowWindow(hwnd, SW_RESTORE);
                }
                ShowWindow(hwnd, SW_SHOW);
                let _ = SetWindowPos(
                    hwnd,
                    HWND_TOPMOST,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW,
                );
                let _ = SetForegroundWindow(hwnd);

                if GetForegroundWindow() != hwnd {
                    let fg_hwnd = GetForegroundWindow();
                    let fg_tid = if !fg_hwnd.is_null() {
                        GetWindowThreadProcessId(fg_hwnd, std::ptr::null_mut())
                    } else {
                        0
                    };
                    let win_tid = GetWindowThreadProcessId(hwnd, std::ptr::null_mut());
                    let cur_tid = GetCurrentThreadId();
                    let attach_src = if win_tid != 0 { win_tid } else { cur_tid };
                    let attached = fg_tid != 0
                        && fg_tid != attach_src
                        && AttachThreadInput(attach_src, fg_tid, 1) != 0;
                    BringWindowToTop(hwnd);
                    let _ = SetForegroundWindow(hwnd);
                    let _ = SetActiveWindow(hwnd);
                    let _ = SetFocus(hwnd);
                    if attached {
                        AttachThreadInput(attach_src, fg_tid, 0);
                    }
                }

                // 若仍被 Windows 前台锁（Foreground Lock）拦截（例如刚通过 Ctrl+V 粘贴到外部应用后立刻唤起），
                // 使用严格成对的原子 SendInput(VK_RMENU DOWN + UP) 解除前台锁：
                // 仅当右 Alt 未按下时发送，且 DOWN/UP 始终同批成对发出，绝对不会出现 Alt 键粘滞导致全局快捷键失效
                if GetForegroundWindow() != hwnd {
                    let ralt_down = (GetAsyncKeyState(VK_RMENU as i32) as u16 & 0x8000) != 0;
                    if !ralt_down {
                        let inputs = [
                            INPUT {
                                r#type: INPUT_KEYBOARD,
                                Anonymous: INPUT_0 {
                                    ki: KEYBDINPUT {
                                        wVk: VK_RMENU,
                                        wScan: 0,
                                        dwFlags: KEYEVENTF_EXTENDEDKEY,
                                        time: 0,
                                        dwExtraInfo: 0,
                                    },
                                },
                            },
                            INPUT {
                                r#type: INPUT_KEYBOARD,
                                Anonymous: INPUT_0 {
                                    ki: KEYBDINPUT {
                                        wVk: VK_RMENU,
                                        wScan: 0,
                                        dwFlags: KEYEVENTF_EXTENDEDKEY | KEYEVENTF_KEYUP,
                                        time: 0,
                                        dwExtraInfo: 0,
                                    },
                                },
                            },
                        ];
                        let _ = SendInput(
                            inputs.len() as u32,
                            inputs.as_ptr(),
                            std::mem::size_of::<INPUT>() as i32,
                        );
                    }
                    BringWindowToTop(hwnd);
                    let _ = SetForegroundWindow(hwnd);
                    let _ = SetActiveWindow(hwnd);
                } else {
                    BringWindowToTop(hwnd);
                    let _ = SetActiveWindow(hwnd);
                }
            }
        }
    }

    let _ = window.set_focus();
    crate::memory::focus_webview_controller(window);
    if window.label() == MAIN_WINDOW_LABEL && is_window_foreground_or_owned(window) {
        mark_main_had_foreground();
    }
}

fn pinned_plugin_set() -> &'static Mutex<HashSet<String>> {
    PINNED_PLUGIN_WINDOWS.get_or_init(|| Mutex::new(HashSet::new()))
}

fn is_any_window_pinned() -> bool {
    if MAIN_WINDOW_PINNED.load(Ordering::Acquire) {
        return true;
    }
    pinned_plugin_set()
        .lock()
        .map(|s| !s.is_empty())
        .unwrap_or(false)
}

/// 判断进程可执行文件名是否属于 Windows 开始菜单 / 系统搜索 / Shell 浮层宿主
pub fn is_windows_start_menu_process_name(exe_path_or_name: &str) -> bool {
    let base = exe_path_or_name
        .rsplit(|c| c == '\\' || c == '/')
        .next()
        .unwrap_or(exe_path_or_name)
        .to_ascii_lowercase();
    matches!(
        base.as_str(),
        "startmenuexperiencehost.exe"
            | "searchhost.exe"
            | "searchapp.exe"
            | "searchui.exe"
            | "shellexperiencehost.exe"
    )
}

/// 使用 Windows 官方 IAppVisibility::IsLauncherVisible() COM 接口检测开始菜单是否处于打开状态
#[cfg(target_os = "windows")]
fn is_windows_start_menu_visible() -> bool {
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CLSCTX_ALL, COINIT_APARTMENTTHREADED,
    };
    use windows::Win32::UI::Shell::{AppVisibility, IAppVisibility};

    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        match CoCreateInstance::<_, IAppVisibility>(&AppVisibility, None, CLSCTX_ALL) {
            Ok(av) => av.IsLauncherVisible().map(|b| b.as_bool()).unwrap_or(false),
            Err(_) => false,
        }
    }
}

#[cfg(target_os = "windows")]
unsafe fn is_windows_start_menu_hwnd(hwnd: windows_sys::Win32::Foundation::HWND) -> bool {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetClassNameW, GetWindowThreadProcessId};

    if hwnd.is_null() {
        return false;
    }
    let mut class_buf = [0u16; 128];
    let class_len = GetClassNameW(hwnd, class_buf.as_mut_ptr(), class_buf.len() as i32);
    let class_name = if class_len > 0 {
        String::from_utf16_lossy(&class_buf[..class_len as usize])
    } else {
        String::new()
    };

    let mut pid: u32 = 0;
    let _ = GetWindowThreadProcessId(hwnd, &mut pid);
    if pid == 0 {
        return false;
    }
    let proc_handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
    if !proc_handle.is_null() {
        let mut buf = [0u16; 512];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(proc_handle, 0, buf.as_mut_ptr(), &mut len) != 0;
        CloseHandle(proc_handle);
        if ok && len > 0 {
            let exe_path = String::from_utf16_lossy(&buf[..len as usize]);
            if is_windows_start_menu_process_name(&exe_path) {
                return true;
            }
            let base = exe_path
                .rsplit(|c| c == '\\' || c == '/')
                .next()
                .unwrap_or(&exe_path)
                .to_ascii_lowercase();
            if base == "explorer.exe" {
                return matches!(
                    class_name.as_str(),
                    "Shell_TrayWnd"
                        | "Shell_SecondaryTrayWnd"
                        | "Xaml_WindowedPopupClass"
                        | "TopLevelWindowForOverflowXamlIsland"
                        | "NotifyIconOverflowWindow"
                );
            }
            return false;
        }
    }

    matches!(
        class_name.as_str(),
        "Windows.UI.Core.CoreWindow"
            | "Xaml_WindowedPopupClass"
            | "TopLevelWindowForOverflowXamlIsland"
    )
}

#[cfg(target_os = "windows")]
unsafe fn is_any_modifier_key_down() -> bool {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        GetAsyncKeyState, VK_CONTROL, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT,
    };
    for vk in [VK_CONTROL, VK_MENU, VK_SHIFT, VK_LWIN, VK_RWIN] {
        if (GetAsyncKeyState(vk as i32) as u16 & 0x8000) != 0 {
            return true;
        }
    }
    false
}

#[cfg(target_os = "windows")]
unsafe fn send_paired_key_tap(vk: u16, extended: bool) {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_EXTENDEDKEY,
        KEYEVENTF_KEYUP,
    };
    let down_flags = if extended { KEYEVENTF_EXTENDEDKEY } else { 0 };
    let up_flags = down_flags | KEYEVENTF_KEYUP;
    let inputs = [
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: vk,
                    wScan: 0,
                    dwFlags: down_flags,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        },
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: vk,
                    wScan: 0,
                    dwFlags: up_flags,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        },
    ];
    let _ = SendInput(
        inputs.len() as u32,
        inputs.as_ptr(),
        std::mem::size_of::<INPUT>() as i32,
    );
}

/// 若当前 Windows 开始菜单（或系统搜索/Shell 浮层）处于打开状态，先可靠关闭开始菜单并等待其彻底收起，
/// 再显示并置前 Lukit，避免开始菜单异步收起抢回前台焦点导致闪退。
#[cfg(target_os = "windows")]
pub fn dismiss_windows_start_menu_if_open() {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_ESCAPE, VK_RMENU};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        FindWindowW, GetForegroundWindow, GetShellWindow, IsWindowVisible, SetForegroundWindow,
    };

    unsafe {
        let fg = GetForegroundWindow();
        let start_visible = is_windows_start_menu_visible();
        let fg_is_shell = !fg.is_null() && IsWindowVisible(fg) != 0 && is_windows_start_menu_hwnd(fg);
        if !start_visible && !fg_is_shell {
            return;
        }

        let mut shell_wnd = GetShellWindow();
        if shell_wnd.is_null() {
            let progman: Vec<u16> = "Progman\0".encode_utf16().collect();
            shell_wnd = FindWindowW(progman.as_ptr(), std::ptr::null());
        }

        // 1. 先通过成对 SendInput(VK_RMENU) 解除 Windows 前台锁，再将前台切换至桌面壳层窗口以触发开始菜单原生关闭
        let focus_desktop = |target_wnd: windows_sys::Win32::Foundation::HWND| {
            if !target_wnd.is_null() {
                let ralt_down = (GetAsyncKeyState(VK_RMENU as i32) as u16 & 0x8000) != 0;
                if !ralt_down {
                    send_paired_key_tap(VK_RMENU, true);
                }
                let _ = SetForegroundWindow(target_wnd);
            }
        };
        focus_desktop(shell_wnd);

        // 2. 轮询等待开始菜单真正关闭（同时校验 IAppVisibility::IsLauncherVisible 与前台窗口）：
        // 若仍在打开且用户已松开快捷键修饰键，则补发一次硬件级 Esc 强制关闭，结束后留出 60ms 稳定缓冲
        let mut sent_escape = false;
        for step in 0..28 {
            std::thread::sleep(std::time::Duration::from_millis(15));
            let still_start = is_windows_start_menu_visible();
            let cur_fg = GetForegroundWindow();
            let still_shell_fg =
                !cur_fg.is_null() && IsWindowVisible(cur_fg) != 0 && is_windows_start_menu_hwnd(cur_fg);
            if !still_start && !still_shell_fg {
                std::thread::sleep(std::time::Duration::from_millis(60));
                break;
            }
            if step >= 3 && !sent_escape && !is_any_modifier_key_down() {
                send_paired_key_tap(VK_ESCAPE, false);
                sent_escape = true;
            }
            if step == 10 {
                focus_desktop(shell_wnd);
            }
        }
    }
}

#[cfg(not(target_os = "windows"))]
pub fn dismiss_windows_start_menu_if_open() {}

/// 捕获当前非 Lukit 且非桌面/任务栏/开始菜单壳层的外部前台窗口句柄，用于钉住状态下的“保窗粘贴”焦点归还
#[cfg(target_os = "windows")]
pub fn capture_external_foreground_window() {
    use windows_sys::Win32::System::Threading::GetCurrentProcessId;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetClassNameW, GetForegroundWindow, GetWindowThreadProcessId, IsWindowVisible,
    };

    unsafe {
        let fg = GetForegroundWindow();
        if fg.is_null() || IsWindowVisible(fg) == 0 {
            return;
        }
        let mut fg_pid: u32 = 0;
        let _ = GetWindowThreadProcessId(fg, &mut fg_pid);
        let self_pid = GetCurrentProcessId();
        if fg_pid == 0 || fg_pid == self_pid {
            return;
        }
        if is_windows_start_menu_hwnd(fg) {
            return;
        }
        // 排除任务栏与桌面外壳窗口，避免点击任务栏后覆盖真正需要粘贴的目标编辑器句柄
        let mut class_buf = [0u16; 64];
        let len = GetClassNameW(fg, class_buf.as_mut_ptr(), class_buf.len() as i32);
        if len > 0 {
            let class_name = String::from_utf16_lossy(&class_buf[..len as usize]);
            if matches!(
                class_name.as_str(),
                "Shell_TrayWnd"
                    | "Shell_SecondaryTrayWnd"
                    | "Progman"
                    | "WorkerW"
                    | "NotifyIconOverflowWindow"
            ) {
                return;
            }
        }
        LAST_EXTERNAL_HWND.store(fg as isize, Ordering::Release);
    }
}

#[cfg(not(target_os = "windows"))]
pub fn capture_external_foreground_window() {}

/// 保持钉住的置顶窗口可见，仅将系统键盘前景焦点可靠归还给上一个外部输入框窗口
#[cfg(target_os = "windows")]
pub fn restore_external_foreground_window() -> bool {
    use windows_sys::Win32::System::Threading::{
        AttachThreadInput, GetCurrentProcessId, GetCurrentThreadId,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        AllowSetForegroundWindow, GetForegroundWindow, GetWindowThreadProcessId, IsIconic,
        IsWindow, IsWindowVisible, SetForegroundWindow, ASFW_ANY,
    };

    let hwnd_raw = LAST_EXTERNAL_HWND.load(Ordering::Acquire);
    if hwnd_raw == 0 {
        return false;
    }
    let target = hwnd_raw as windows_sys::Win32::Foundation::HWND;
    unsafe {
        if IsWindow(target) == 0 || IsWindowVisible(target) == 0 || IsIconic(target) != 0 {
            return false;
        }
        let mut target_pid: u32 = 0;
        let target_tid = GetWindowThreadProcessId(target, &mut target_pid);
        if target_pid == 0 || target_pid == GetCurrentProcessId() {
            return false;
        }

        let _ = AllowSetForegroundWindow(ASFW_ANY);
        let _ = SetForegroundWindow(target);

        if GetForegroundWindow() != target && target_tid != 0 {
            let cur_tid = GetCurrentThreadId();
            let attached =
                cur_tid != target_tid && AttachThreadInput(cur_tid, target_tid, 1) != 0;
            let _ = SetForegroundWindow(target);
            if attached {
                AttachThreadInput(cur_tid, target_tid, 0);
            }
        }

        let fg = GetForegroundWindow();
        fg == target || is_hwnd_foreground_or_owned(hwnd_raw)
    }
}

#[cfg(not(target_os = "windows"))]
pub fn restore_external_foreground_window() -> bool {
    false
}

/// 当存在任意钉住的主窗口或独立插件窗口时，轻量追踪用户切换过的外部前台窗口；
/// 同时在钉住主窗口保窗粘贴把焦点交还外部输入框后，若鼠标仍悬停在主窗内按 Esc，也能可靠退出插件。
/// 无钉住窗口时自动退出，零后台开销。
fn ensure_pinned_foreground_tracker() {
    #[cfg(target_os = "windows")]
    {
        if !is_any_window_pinned() {
            return;
        }
        if PINNED_TRACKER_RUNNING
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return;
        }
        std::thread::spawn(|| {
            use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_ESCAPE};
            let mut prev_esc_down = false;
            loop {
                if !is_any_window_pinned() {
                    break;
                }
                capture_external_foreground_window();

                let esc_down =
                    unsafe { (GetAsyncKeyState(VK_ESCAPE as i32) as u16 & 0x8000) != 0 };
                if esc_down && !prev_esc_down && is_main_window_pinned() {
                    if let Some(app) = MAIN_APP_HANDLE.get() {
                        if let Some(main_win) = app.get_webview_window(MAIN_WINDOW_LABEL) {
                            let main_hwnd =
                                main_win.hwnd().map(|h| h.0 as isize).unwrap_or(0);
                            if main_hwnd != 0
                                && main_win.is_visible().unwrap_or(false)
                                && !is_hwnd_foreground_or_owned(main_hwnd)
                                && is_cursor_inside_hwnd(main_hwnd)
                            {
                                let app_for_main = app.clone();
                                let _ = app.run_on_main_thread(move || {
                                    set_main_window_pinned(false);
                                    if let Some(win) =
                                        app_for_main.get_webview_window(MAIN_WINDOW_LABEL)
                                    {
                                        force_activate_window(&win);
                                        let _ = win.emit(EVENT_EXIT_PLUGIN, ());
                                    }
                                });
                            }
                        }
                    }
                }
                prev_esc_down = esc_down;

                std::thread::sleep(std::time::Duration::from_millis(60));
            }
            PINNED_TRACKER_RUNNING.store(false, Ordering::Release);
            // 防止退出瞬间刚好有新钉住请求漏启
            if is_any_window_pinned() {
                ensure_pinned_foreground_tracker();
            }
        });
    }
}

pub fn is_main_window_pinned() -> bool {
    MAIN_WINDOW_PINNED.load(Ordering::Acquire)
}

pub fn set_main_window_pinned(pinned: bool) {
    MAIN_WINDOW_PINNED.store(pinned, Ordering::Release);
    if pinned {
        capture_external_foreground_window();
        ensure_pinned_foreground_tracker();
    }
}

/// 原子取消主窗口钉住状态，并返回取消前是否原本处于钉住状态
pub fn take_main_window_pinned() -> bool {
    MAIN_WINDOW_PINNED.swap(false, Ordering::AcqRel)
}

/// 向独立插件窗口直接派发与内嵌 iframe 100% 同构的宿主消息（window.postMessage）
pub fn dispatch_plugin_window_message(win: &WebviewWindow, payload: &serde_json::Value) {
    if let Ok(serialized) = serde_json::to_string(payload) {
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
            "type": "lukit:lifecycle",
            "state": state,
            "reason": reason,
            "pinned": pinned,
        }),
    );
}

/// 剪贴板新增记录后主动推送给已授权 clipboardHistory.read 的活跃插件（主界面 + 可见独立窗口）
pub fn broadcast_clipboard_changed(app: &AppHandle, item_id: &str, kind: &str, updated_at: u64) {
    let payload = json!({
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
pub fn merge_plugin_window_spec(
    base: &PluginWindowSpec,
    ov: &PluginWindowSpec,
) -> PluginWindowSpec {
    let mut merged = base.clone();
    if !ov.mode.trim().is_empty() {
        merged.mode = ov.mode.clone();
    }
    if ov.entry.is_some() {
        merged.entry = ov.entry.clone();
    }
    if ov.width_percent.is_some() {
        merged.width_percent = ov.width_percent;
        merged.width = None;
    } else if ov.width.is_some() {
        merged.width = ov.width;
        merged.width_percent = None;
    }
    if ov.height_percent.is_some() {
        merged.height_percent = ov.height_percent;
        merged.height = None;
    } else if ov.height.is_some() {
        merged.height = ov.height;
        merged.height_percent = None;
    }
    if ov.anchor.is_some() {
        merged.anchor = ov.anchor.clone();
    }
    if ov.x.is_some() {
        merged.x = ov.x;
        merged.x_percent = None;
    } else if ov.x_percent.is_some() {
        merged.x_percent = ov.x_percent;
        merged.x = None;
    }
    if ov.y.is_some() {
        merged.y = ov.y;
        merged.y_percent = None;
    } else if ov.y_percent.is_some() {
        merged.y_percent = ov.y_percent;
        merged.y = None;
    }
    if ov.offset_x.is_some() {
        merged.offset_x = ov.offset_x;
    }
    if ov.offset_y.is_some() {
        merged.offset_y = ov.offset_y;
    }
    if ov.margin.is_some() {
        merged.margin = ov.margin;
    }
    if ov.transparent.is_some() {
        merged.transparent = ov.transparent;
    }
    if ov.always_on_top.is_some() {
        merged.always_on_top = ov.always_on_top;
    }
    if ov.hide_on_blur.is_some() {
        merged.hide_on_blur = ov.hide_on_blur;
    }
    if ov.hide_main_window.is_some() {
        merged.hide_main_window = ov.hide_main_window;
    }
    if ov.decorations.is_some() {
        merged.decorations = ov.decorations;
    }
    if ov.resizable.is_some() {
        merged.resizable = ov.resizable;
    }
    if ov.skip_taskbar.is_some() {
        merged.skip_taskbar = ov.skip_taskbar;
    }
    if ov.reusable.is_some() {
        merged.reusable = ov.reusable;
    }
    merged
}

/// 若匹配的插件独立窗口已存在，立即将新布局应用到该窗口
pub fn apply_plugin_window_layout(
    app: &AppHandle,
    plugin_id: &str,
    label_opt: Option<&str>,
    spec: &PluginWindowSpec,
) -> LukitResult<Option<PluginWindowInfo>> {
    validate_plugin_id(plugin_id)?;
    let mode = validate_window_mode(&spec.mode)?;
    let prefix = plugin_window_prefix(plugin_id);
    let target_label = match label_opt.map(str::trim).filter(|s| !s.is_empty()) {
        Some(raw) if raw.starts_with(&prefix) => raw.to_string(),
        Some(raw) => build_plugin_window_label(plugin_id, Some(raw)),
        None => build_plugin_window_label(plugin_id, None),
    };
    let Some(win) = app.get_webview_window(&target_label) else {
        return Ok(None);
    };
    let cursor_pos = find_cursor_position_from_app(app);
    let layout = WindowLayoutSpec::from_spec(spec);
    if let Some(mon) = find_cursor_monitor_from_app(app) {
        let pos = mon.position();
        let size = mon.size();
        let work = mon.work_area();
        let (x, y, width, height) = compute_plugin_window_rect_with_layout(
            mode,
            pos.x,
            pos.y,
            size.width,
            size.height,
            work.position.x,
            work.position.y,
            work.size.width,
            work.size.height,
            mon.scale_factor(),
            &layout,
            cursor_pos,
        );
        let _ = win.set_size(Size::Physical(PhysicalSize::new(width, height)));
        let _ = win.set_position(Position::Physical(PhysicalPosition::new(x, y)));
    }
    if let Some(hide_on_blur) = spec.hide_on_blur {
        if let Ok(mut map) = plugin_blur_map().lock() {
            let reusable = spec
                .reusable
                .or_else(|| map.get(&target_label).map(|(_, r)| *r))
                .unwrap_or(true);
            map.insert(target_label.clone(), (hide_on_blur, reusable));
        }
    }
    Ok(Some(snapshot_window_info(&win, mode)))
}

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
}

#[derive(Debug, Clone, Default)]
pub struct WindowLayoutSpec {
    pub width: Option<f64>,
    pub height: Option<f64>,
    pub width_percent: Option<f64>,
    pub height_percent: Option<f64>,
    pub anchor: Option<String>,
    pub x: Option<f64>,
    pub y: Option<f64>,
    pub x_percent: Option<f64>,
    pub y_percent: Option<f64>,
    pub offset_x: Option<f64>,
    pub offset_y: Option<f64>,
    pub margin: Option<f64>,
}

impl WindowLayoutSpec {
    pub fn from_spec(spec: &PluginWindowSpec) -> Self {
        Self {
            width: spec.width,
            height: spec.height,
            width_percent: spec.width_percent,
            height_percent: spec.height_percent,
            anchor: spec.anchor.clone(),
            x: spec.x,
            y: spec.y,
            x_percent: spec.x_percent,
            y_percent: spec.y_percent,
            offset_x: spec.offset_x,
            offset_y: spec.offset_y,
            margin: spec.margin,
        }
    }
}

#[derive(Debug, Clone)]
pub struct PluginWindowOptions {
    pub mode: String,
    pub entry: String,
    pub label_suffix: Option<String>,
    pub feature_code: Option<String>,
    pub title: Option<String>,
    pub layout: WindowLayoutSpec,
    pub transparent: Option<bool>,
    pub always_on_top: Option<bool>,
    pub hide_on_blur: Option<bool>,
    pub hide_main_window: bool,
    pub decorations: Option<bool>,
    pub resizable: Option<bool>,
    pub skip_taskbar: Option<bool>,
    pub reusable: Option<bool>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginWindowInfo {
    pub label: String,
    pub mode: String,
    pub visible: bool,
    pub width: u32,
    pub height: u32,
    pub x: i32,
    pub y: i32,
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

pub fn mark_window_hidden() {
    MAIN_VISIBLE.store(false, Ordering::Release);
    MAIN_HAD_FOREGROUND.store(false, Ordering::Release);
    LAST_HIDDEN_MS.store(now_ms(), Ordering::Relaxed);
}

pub fn elapsed_since_hidden_ms() -> u64 {
    let last = LAST_HIDDEN_MS.load(Ordering::Relaxed);
    if last == 0 {
        return u64::MAX;
    }
    now_ms().saturating_sub(last)
}

fn sanitize_label_part(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .take(40)
        .collect();
    if cleaned.is_empty() {
        "main".to_string()
    } else {
        cleaned
    }
}

/// 生成插件独立窗口的隔离前缀，保证插件 A 无法操作插件 B 或主窗口
pub fn plugin_window_prefix(plugin_id: &str) -> String {
    format!("{PLUGIN_WIN_PREFIX}{}-", sanitize_label_part(plugin_id))
}

/// 生成合法的 Tauri 独立插件窗口标签：plugin-win-<plugin_id>-<suffix>
pub fn build_plugin_window_label(plugin_id: &str, suffix: Option<&str>) -> String {
    let part = suffix
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(sanitize_label_part)
        .unwrap_or_else(|| "main".to_string());
    format!("{}{}", plugin_window_prefix(plugin_id), part)
}

/// 校验独立窗口模式是否合法（支持预设模式与 custom 自定义尺寸/锚点定位）
pub fn validate_window_mode(mode: &str) -> LukitResult<&'static str> {
    match mode.trim() {
        "fullscreen-overlay" => Ok("fullscreen-overlay"),
        "floating" => Ok("floating"),
        "custom" | "" => Ok("custom"),
        other => Err(LukitError::InvalidPluginAction(format!(
            "不支持的独立窗口模式：{other}（支持 fullscreen-overlay / floating / custom）"
        ))),
    }
}

/// 查找当前鼠标所在的显示器（回退到当前窗口所在屏或主屏）
pub fn find_cursor_monitor(window: &WebviewWindow) -> Option<Monitor> {
    window
        .cursor_position()
        .ok()
        .and_then(|cursor| {
            let monitors = window.available_monitors().ok()?;
            monitors.into_iter().find(|m| {
                let pos = m.position();
                let size = m.size();
                let left = pos.x as f64;
                let top = pos.y as f64;
                let right = left + size.width as f64;
                let bottom = top + size.height as f64;
                cursor.x >= left && cursor.x < right && cursor.y >= top && cursor.y < bottom
            })
        })
        .or_else(|| window.current_monitor().ok().flatten())
        .or_else(|| window.primary_monitor().ok().flatten())
}

fn find_cursor_monitor_from_app(app: &AppHandle) -> Option<Monitor> {
    if let Some(main_win) = app.get_webview_window(MAIN_WINDOW_LABEL) {
        return find_cursor_monitor(&main_win);
    }
    app.primary_monitor().ok().flatten()
}

fn find_cursor_position_from_app(app: &AppHandle) -> Option<(i32, i32)> {
    let win = app
        .get_webview_window(MAIN_WINDOW_LABEL)
        .or_else(|| app.webview_windows().into_values().next())?;
    let pos = win.cursor_position().ok()?;
    Some((pos.x.round() as i32, pos.y.round() as i32))
}

/// 根据独立窗口模式与自定义布局声明（百分比尺寸 / 逻辑像素 / 相对锚点 / 百分比坐标 / 边距偏移）计算物理位置与尺寸
#[allow(clippy::too_many_arguments)]
pub fn compute_plugin_window_rect_with_layout(
    mode: &str,
    mon_x: i32,
    mon_y: i32,
    mon_w: u32,
    mon_h: u32,
    work_x: i32,
    work_y: i32,
    work_w: u32,
    work_h: u32,
    scale: f64,
    layout: &WindowLayoutSpec,
    cursor_pos: Option<(i32, i32)>,
) -> (i32, i32, u32, u32) {
    let safe_scale = if scale.is_finite() && scale > 0.25 {
        scale
    } else {
        1.0
    };

    let has_custom_geom = layout.width_percent.is_some()
        || layout.height_percent.is_some()
        || layout.anchor.is_some()
        || layout.x_percent.is_some()
        || layout.y_percent.is_some()
        || layout.x.is_some()
        || layout.y.is_some();

    if mode == "fullscreen-overlay" && !has_custom_geom && layout.width.is_none() && layout.height.is_none() {
        return (mon_x, mon_y, mon_w.max(320), mon_h.max(240));
    }

    let safe_work_w = work_w.max(320);
    let safe_work_h = work_h.max(240);

    let default_w = match mode {
        "fullscreen-overlay" => mon_w.max(320),
        _ => (720.0 * safe_scale).round() as u32,
    };
    let default_h = match mode {
        "fullscreen-overlay" => mon_h.max(240),
        _ => (480.0 * safe_scale).round() as u32,
    };

    let raw_w = if let Some(wp) = layout.width_percent.filter(|v| v.is_finite()) {
        ((safe_work_w as f64) * (wp.clamp(5.0, 100.0) / 100.0)).round() as u32
    } else if let Some(lw) = layout.width.filter(|v| v.is_finite()) {
        (lw.clamp(160.0, 4096.0) * safe_scale).round() as u32
    } else {
        default_w
    };

    let raw_h = if let Some(hp) = layout.height_percent.filter(|v| v.is_finite()) {
        ((safe_work_h as f64) * (hp.clamp(5.0, 100.0) / 100.0)).round() as u32
    } else if let Some(lh) = layout.height.filter(|v| v.is_finite()) {
        (lh.clamp(100.0, 2160.0) * safe_scale).round() as u32
    } else {
        default_h
    };

    let max_w = if mode == "fullscreen-overlay" { mon_w.max(320) } else { safe_work_w };
    let max_h = if mode == "fullscreen-overlay" { mon_h.max(240) } else { safe_work_h };
    let w = raw_w.clamp(160, max_w);
    let h = raw_h.clamp(100, max_h);

    let margin_px = (layout.margin.unwrap_or(0.0).clamp(0.0, 200.0) * safe_scale).round() as i32;
    let avail_w = (safe_work_w as i32 - w as i32).max(0);
    let avail_h = (safe_work_h as i32 - h as i32).max(0);
    let dx = (layout.offset_x.unwrap_or(0.0) * safe_scale).round() as i32;
    let dy = (layout.offset_y.unwrap_or(0.0) * safe_scale).round() as i32;
    let anchor = layout
        .anchor
        .as_deref()
        .map(str::trim)
        .map(str::to_ascii_lowercase);

    let min_x = work_x + margin_px.min(avail_w);
    let max_x = work_x + (avail_w - margin_px).max(0);
    let min_y = work_y + margin_px.min(avail_h);
    let max_y = work_y + (avail_h - margin_px).max(0);

    let final_x = if let Some(lx) = layout.x.filter(|v| v.is_finite()) {
        work_x + (lx * safe_scale).round() as i32 + dx
    } else if let Some(xp) = layout.x_percent.filter(|v| v.is_finite()) {
        work_x + ((avail_w as f64) * (xp.clamp(0.0, 100.0) / 100.0)).round() as i32 + dx
    } else if anchor.as_deref() == Some("cursor") {
        if let Some((cx, _)) = cursor_pos {
            (cx + dx).clamp(min_x, max_x.max(min_x))
        } else {
            work_x + avail_w / 2 + dx
        }
    } else {
        let base_x = match anchor.as_deref() {
            Some("left" | "top-left" | "bottom-left") => min_x,
            Some("right" | "top-right" | "bottom-right") => max_x,
            _ => work_x + avail_w / 2,
        };
        base_x + dx
    };

    let final_y = if let Some(ly) = layout.y.filter(|v| v.is_finite()) {
        work_y + (ly * safe_scale).round() as i32 + dy
    } else if let Some(yp) = layout.y_percent.filter(|v| v.is_finite()) {
        work_y + ((avail_h as f64) * (yp.clamp(0.0, 100.0) / 100.0)).round() as i32 + dy
    } else if anchor.as_deref() == Some("cursor") {
        if let Some((_, cy)) = cursor_pos {
            (cy + dy).clamp(min_y, max_y.max(min_y))
        } else {
            work_y + avail_h / 2 + dy
        }
    } else {
        let base_y = match anchor.as_deref() {
            Some("top" | "top-left" | "top-right") => min_y,
            Some("bottom" | "bottom-left" | "bottom-right") => max_y,
            _ => work_y + avail_h / 2,
        };
        base_y + dy
    };

    (final_x, final_y, w, h)
}

/// 兼容便捷入口：根据基础位置与宽高计算独立窗口物理坐标
#[cfg(test)]
#[allow(clippy::too_many_arguments)]
pub fn compute_plugin_window_rect(
    mode: &str,
    mon_x: i32,
    mon_y: i32,
    mon_w: u32,
    mon_h: u32,
    work_x: i32,
    work_y: i32,
    work_w: u32,
    work_h: u32,
    scale: f64,
    width_opt: Option<f64>,
    height_opt: Option<f64>,
    x_opt: Option<f64>,
    y_opt: Option<f64>,
) -> (i32, i32, u32, u32) {
    let layout = WindowLayoutSpec {
        width: width_opt,
        height: height_opt,
        x: x_opt,
        y: y_opt,
        ..WindowLayoutSpec::default()
    };
    compute_plugin_window_rect_with_layout(
        mode, mon_x, mon_y, mon_w, mon_h, work_x, work_y, work_w, work_h, scale, &layout, None,
    )
}

fn build_standalone_init_script(
    plugin_id: &str,
    label: &str,
    mode: &str,
    feature_code: Option<&str>,
    theme: &str,
    material: &str,
) -> String {
    let ctx = json!({
        "pluginId": plugin_id,
        "label": label,
        "mode": mode,
        "featureCode": feature_code,
    });
    let initial_theme = json!({
        "theme": theme,
        "material": material,
    });
    let esc_guard = if mode == "fullscreen-overlay" {
        r#"
  window.addEventListener("keydown", function(e) {
    if (e.key === "Escape") {
      try {
        window.__lukitNativeInvoke("window.close", { label: ctx.label });
      } catch (_) {}
    }
  }, true);
"#
    } else {
        ""
    };

    format!(
        r#"(function() {{
  var ctx = {ctx};
  var themeState = {initial_theme};
  function resolveTheme(mode) {{
    if (mode === "light" || mode === "dark") return mode;
    return window.matchMedia && window.matchMedia("(prefers-color-scheme: dark)").matches ? "dark" : "light";
  }}
  function buildThemeMsg() {{
    var resolved = resolveTheme(themeState.theme);
    return {{
      type: "lukit:theme",
      theme: resolved,
      resolvedTheme: resolved,
      rawTheme: themeState.theme || "dark",
      material: themeState.material || "mica"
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
  publishTheme();
  window.addEventListener("DOMContentLoaded", publishTheme, {{ once: true }});
  window.__LUKIT_STANDALONE__ = ctx;
  window.__lukitNativeInvoke = function(action, payload) {{
    if (!window.__TAURI_INTERNALS__ || typeof window.__TAURI_INTERNALS__.invoke !== "function") {{
      return Promise.reject(new Error("Lukit standalone IPC bridge unavailable"));
    }}
    return window.__TAURI_INTERNALS__.invoke("plugin_invoke", {{
      pluginId: ctx.pluginId,
      action: action,
      payload: payload || {{}}
    }});
  }};{esc_guard}
}})();"#,
    )
}

fn snapshot_window_info(win: &WebviewWindow, mode_hint: &str) -> PluginWindowInfo {
    let pos = win.outer_position().unwrap_or(PhysicalPosition::new(0, 0));
    let size = win.outer_size().unwrap_or(PhysicalSize::new(0, 0));
    let visible = win.is_visible().unwrap_or(false);
    PluginWindowInfo {
        label: win.label().to_string(),
        mode: mode_hint.to_string(),
        visible,
        width: size.width,
        height: size.height,
        x: pos.x,
        y: pos.y,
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
    let label = build_plugin_window_label(plugin_id, opts.label_suffix.as_deref());
    let cursor_pos = find_cursor_position_from_app(app);

    // 若同名独立窗口已存在，按配置隐藏主窗并在隐藏态或 cursor 锚点时重定位后可靠置前聚焦
    if let Some(existing) = app.get_webview_window(&label) {
        if opts.hide_main_window {
            let _ = hide_launcher(app);
        }
        let is_cursor_anchor = opts
            .layout
            .anchor
            .as_deref()
            .map(|a| a.trim().eq_ignore_ascii_case("cursor"))
            .unwrap_or(false);
        if is_cursor_anchor || !existing.is_visible().unwrap_or(false) {
            if let Some(mon) = find_cursor_monitor_from_app(app) {
                let pos = mon.position();
                let size = mon.size();
                let work = mon.work_area();
                let (x, y, width, height) = compute_plugin_window_rect_with_layout(
                    mode,
                    pos.x,
                    pos.y,
                    size.width,
                    size.height,
                    work.position.x,
                    work.position.y,
                    work.size.width,
                    work.size.height,
                    mon.scale_factor(),
                    &opts.layout,
                    cursor_pos,
                );
                let _ = existing.set_size(Size::Physical(PhysicalSize::new(width, height)));
                let _ = existing.set_position(Position::Physical(PhysicalPosition::new(x, y)));
            }
        }
        mark_plugin_window_shown(&label, PLUGIN_WARM_BLUR_GRACE_MS);
        force_activate_window(&existing);
        let _ = existing.emit(EVENT_WINDOW_SHOWN, 0u64);
        emit_plugin_window_lifecycle(&existing, &label, "shown", "open");
        return Ok(snapshot_window_info(&existing, mode));
    }

    // 限制单个插件最多同时开启 MAX_WINDOWS_PER_PLUGIN 个独立窗口，防止资源滥用
    let prefix = plugin_window_prefix(plugin_id);
    let existing_count = app
        .webview_windows()
        .keys()
        .filter(|k| k.starts_with(&prefix))
        .count();
    if existing_count >= MAX_WINDOWS_PER_PLUGIN {
        return Err(LukitError::InvalidPluginAction(format!(
            "插件 {plugin_id} 最多同时打开 {MAX_WINDOWS_PER_PLUGIN} 个独立窗口，请先关闭已有窗口"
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

    let (mon_x, mon_y, mon_w, mon_h, work_x, work_y, work_w, work_h, scale) =
        if let Some(mon) = find_cursor_monitor_from_app(app) {
            let pos = mon.position();
            let size = mon.size();
            let work = mon.work_area();
            (
                pos.x,
                pos.y,
                size.width,
                size.height,
                work.position.x,
                work.position.y,
                work.size.width,
                work.size.height,
                mon.scale_factor(),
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

    let transparent = match mode {
        "fullscreen-overlay" => true,
        _ => opts.transparent.unwrap_or(false),
    };
    let always_on_top = match mode {
        "fullscreen-overlay" | "custom" => opts.always_on_top.unwrap_or(true),
        _ => opts.always_on_top.unwrap_or(false),
    };
    let decorations = match mode {
        "fullscreen-overlay" => false,
        "custom" => opts.decorations.unwrap_or(false),
        _ => opts.decorations.unwrap_or(true),
    };
    let resizable = opts.resizable.unwrap_or(mode == "floating");
    let skip_taskbar = opts.skip_taskbar.unwrap_or(mode != "floating");
    let shadow = mode != "fullscreen-overlay";
    let hide_on_blur = opts.hide_on_blur.unwrap_or(false);

    let title = opts
        .title
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| format!("Lukit · {plugin_id}"));

    let (cur_theme, cur_material) = app
        .try_state::<crate::commands::AppState>()
        .and_then(|s| s.config.lock().ok().map(|c| (c.theme.clone(), c.material.clone())))
        .unwrap_or_else(|| ("dark".to_string(), "mica".to_string()));
    let init_script = build_standalone_init_script(
        plugin_id,
        &label,
        mode,
        opts.feature_code.as_deref(),
        &cur_theme,
        &cur_material,
    );

    #[allow(unused_mut)]
    let mut builder = WebviewWindowBuilder::new(app, &label, WebviewUrl::External(parsed_url))
        .title(&title)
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
        builder = builder.additional_browser_args(crate::memory::LOW_MEM_BROWSER_ARGS);
    }
    let win = builder.build()?;
    if !decorations {
        strip_windows_nonclient_chrome(&win);
    }
    crate::memory::configure_webview_low_memory(&win);

    let _ = win.set_size(Size::Physical(PhysicalSize::new(width, height)));
    let _ = win.set_position(Position::Physical(PhysicalPosition::new(x, y)));

    let reuse_on_blur = opts
        .reusable
        .unwrap_or_else(|| matches!(mode, "fullscreen-overlay" | "custom"));
    if let Ok(mut map) = plugin_blur_map().lock() {
        map.insert(label.clone(), (hide_on_blur, reuse_on_blur));
    }
    if let Ok(mut owners) = plugin_owner_map().lock() {
        owners.insert(label.clone(), plugin_id.to_string());
    }
    {
        let win_clone = win.clone();
        let label_for_event = label.clone();
        win.on_window_event(move |event| match event {
            WindowEvent::Focused(false) => {
                capture_external_foreground_window();
                if is_plugin_window_within_grace(&label_for_event) {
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
                    if is_plugin_window_within_grace(&lbl_check) {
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
                            || !win_check.is_visible().unwrap_or(false)
                            || is_window_foreground_or_owned(&win_check)
                        {
                            return;
                        }
                        if should_reuse {
                            emit_plugin_window_lifecycle(&win_check, &lbl_check, "hidden", "blur");
                            let _ = win_check.hide();
                        } else {
                            let _ = win_check.close();
                        }
                    });
                });
            }
            WindowEvent::Destroyed => {
                clear_plugin_window_tracking(&label_for_event);
            }
            _ => {}
        });
    }

    mark_plugin_window_shown(&label, PLUGIN_COLD_BLUR_GRACE_MS);
    force_activate_window(&win);
    let _ = win.emit(EVENT_WINDOW_SHOWN, 0u64);

    Ok(PluginWindowInfo {
        label,
        mode: mode.to_string(),
        visible: true,
        width,
        height,
        x,
        y,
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
    if let Some(main) = app.get_webview_window("main") {
        let _ = main.emit(EVENT_PLUGIN_INVALIDATED, plugin_id);
    }
}

/// 调整指定插件独立窗口的位置与尺寸（逻辑像素）
pub fn set_plugin_window_bounds(
    app: &AppHandle,
    plugin_id: &str,
    label_opt: Option<&str>,
    x: Option<f64>,
    y: Option<f64>,
    width: Option<f64>,
    height: Option<f64>,
) -> LukitResult<PluginWindowInfo> {
    validate_plugin_id(plugin_id)?;
    let prefix = plugin_window_prefix(plugin_id);
    let target_label = match label_opt.map(str::trim).filter(|s| !s.is_empty()) {
        Some(raw) if raw.starts_with(&prefix) => raw.to_string(),
        Some(raw) => build_plugin_window_label(plugin_id, Some(raw)),
        None => build_plugin_window_label(plugin_id, None),
    };

    let win = app
        .get_webview_window(&target_label)
        .ok_or_else(|| LukitError::InvalidPluginAction(format!("未找到插件窗口：{target_label}")))?;

    let scale = win.scale_factor().unwrap_or(1.0);
    if let (Some(w), Some(h)) = (width, height) {
        let pw = (w.clamp(160.0, 3840.0) * scale).round() as u32;
        let ph = (h.clamp(100.0, 2160.0) * scale).round() as u32;
        win.set_size(Size::Physical(PhysicalSize::new(pw, ph)))?;
    }
    if let (Some(lx), Some(ly)) = (x, y) {
        let px = (lx * scale).round() as i32;
        let py = (ly * scale).round() as i32;
        win.set_position(Position::Physical(PhysicalPosition::new(px, py)))?;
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
        if let Some(mon) = find_cursor_monitor_from_app(app) {
            let pos = mon.position();
            let size = mon.size();
            let work = mon.work_area();
            let (x, y, width, height) = compute_plugin_window_rect_with_layout(
                mode,
                pos.x,
                pos.y,
                size.width,
                size.height,
                work.position.x,
                work.position.y,
                work.size.width,
                work.size.height,
                mon.scale_factor(),
                &layout,
                cursor_pos,
            );
            let _ = existing.set_size(Size::Physical(PhysicalSize::new(width, height)));
            let _ = existing.set_position(Position::Physical(PhysicalPosition::new(x, y)));
        }
        mark_plugin_window_shown(&target_label, PLUGIN_WARM_BLUR_GRACE_MS);
        force_activate_window(&existing);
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
        transparent: spec.transparent,
        always_on_top: spec.always_on_top,
        hide_on_blur: spec.hide_on_blur,
        hide_main_window: spec.hide_main_window.unwrap_or(true),
        decorations: spec.decorations,
        resizable: spec.resizable,
        skip_taskbar: spec.skip_taskbar,
        reusable: spec.reusable,
    };

    open_plugin_window(app, &manifest.id, opts)?;
    Ok(true)
}

/// 将主窗口定位到当前鼠标所在屏幕的水平居中、垂直靠上（顶部 20%）位置
pub fn position_on_cursor_monitor(window: &WebviewWindow) {
    let target_monitor = find_cursor_monitor(window);

    let Some(monitor) = target_monitor else {
        let _ = window.center();
        return;
    };

    let scale = monitor.scale_factor();
    let area = monitor.work_area();
    let mon_x = area.position.x;
    let mon_y = area.position.y;
    let mon_w = area.size.width as i32;
    let mon_h = area.size.height as i32;

    let win_w = (WINDOW_LOGICAL_WIDTH * scale).round() as i32;
    let x = mon_x + ((mon_w - win_w) / 2).max(0);
    // 顶部约 20% 处（中间靠上），为下方展开的结果网格、插件或设置界面留出充足空间
    let y = mon_y + ((mon_h as f64) * 0.20).round() as i32;

    let _ = window.set_position(Position::Physical(PhysicalPosition::new(x, y)));
    reapply_main_window_region(window);
}

/// 动态更新主窗口可视/可点击高度：
/// - Windows：保持 HWND 与 WebView2 SwapChain 恒定 760×492 不缩放，仅通过 SetWindowRgn 更新裁剪区域，
///   消除输入/删除时 1~2 帧的拉伸/压缩抽动，同时保证透明下方区域 100% 点击穿透；
/// - macOS/Linux：直接调整逻辑窗口高度。
pub fn set_main_window_visible_height(window: &WebviewWindow, logical_height: f64) {
    let clamped = logical_height.clamp(62.0, MAIN_WINDOW_FIXED_HEIGHT);
    LAST_MAIN_LOGICAL_HEIGHT_BITS.store(clamped.to_bits(), Ordering::Release);

    #[cfg(target_os = "windows")]
    {
        use windows_sys::Win32::Graphics::Gdi::{CreateRectRgn, DeleteObject, SetWindowRgn};

        let scale = window.scale_factor().unwrap_or(1.0);
        let inner = window
            .inner_size()
            .ok()
            .filter(|sz| sz.width >= 100 && sz.height >= 100);
        let phys_w = inner
            .map(|sz| sz.width as i32)
            .unwrap_or_else(|| (WINDOW_LOGICAL_WIDTH * scale).ceil() as i32)
            .max(100);
        let max_phys_h = inner
            .map(|sz| sz.height as i32)
            .unwrap_or_else(|| (MAIN_WINDOW_FIXED_HEIGHT * scale).ceil() as i32)
            .max(100);
        // 留出 2px 透明余量防止高分屏（125%/150%）小数舍入裁切底部 1px 圆角描边
        let target_h = if clamped >= MAIN_WINDOW_FIXED_HEIGHT {
            max_phys_h
        } else {
            ((clamped + 2.0) * scale).ceil() as i32
        }
        .clamp(1, max_phys_h);

        let packed = ((phys_w as u64) << 32) | (target_h as u64);
        if LAST_MAIN_RGN_PACKED.swap(packed, Ordering::AcqRel) == packed {
            return;
        }

        if let Ok(raw_hwnd) = window.hwnd() {
            let hwnd = raw_hwnd.0 as windows_sys::Win32::Foundation::HWND;
            unsafe {
                let hrgn = CreateRectRgn(0, 0, phys_w, target_h);
                if !hrgn.is_null() {
                    // SetWindowRgn 成功时由系统接管 hrgn 生命周期；仅失败时需手动释放
                    if SetWindowRgn(hwnd, hrgn, 1) == 0 {
                        let _ = DeleteObject(hrgn);
                    }
                }
            }
        }
    }

    #[cfg(not(target_os = "windows"))]
    {
        let _ = window.set_size(Size::Logical(tauri::LogicalSize::new(
            WINDOW_LOGICAL_WIDTH,
            clamped,
        )));
    }
}

#[cfg(target_os = "windows")]
const BORDERLESS_SUBCLASS_ID: usize = 0x4C55_4B49; // "LUKI"

#[cfg(target_os = "windows")]
const WIN32_CHROME_STYLE_MASK: u32 = {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        WS_BORDER, WS_CAPTION, WS_DLGFRAME, WS_MAXIMIZEBOX, WS_MINIMIZEBOX, WS_SYSMENU,
        WS_THICKFRAME,
    };
    WS_CAPTION
        | WS_THICKFRAME
        | WS_MINIMIZEBOX
        | WS_MAXIMIZEBOX
        | WS_SYSMENU
        | WS_BORDER
        | WS_DLGFRAME
};

/// Win32 子类化拦截器：
/// tao 在每次 show/hide/set_always_on_top 时会通过 WindowFlags::apply_diff 重新写入 WS_CAPTION | WS_SYSMENU，
/// 配合 SetWindowRgn 后会导致拖动、输入或切换焦点时 DefWindowProc 闪现经典白色标题栏。
/// 本子类化在内核消息层永久拦截三处入口：
/// 1) WM_STYLECHANGING：实时剔除 tao 重新注入的标题栏/系统菜单样式位；
/// 2) WM_NCPAINT：直接返回 0，禁止任何非客户区 GDI 绘制；
/// 3) WM_NCACTIVATE：以 lParam = -1 转发给 tao 与 DefWindowProc，保留焦点事件同时彻底禁绘标题栏。
#[cfg(target_os = "windows")]
unsafe extern "system" fn borderless_chrome_guard_proc(
    hwnd: windows_sys::Win32::Foundation::HWND,
    umsg: u32,
    wparam: windows_sys::Win32::Foundation::WPARAM,
    lparam: windows_sys::Win32::Foundation::LPARAM,
    uidsubclass: usize,
    _dwrefdata: usize,
) -> windows_sys::Win32::Foundation::LRESULT {
    use windows_sys::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GWL_STYLE, STYLESTRUCT, WM_NCACTIVATE, WM_NCDESTROY, WM_NCPAINT, WM_STYLECHANGING,
        WS_CLIPCHILDREN, WS_CLIPSIBLINGS, WS_POPUP,
    };

    match umsg {
        WM_STYLECHANGING => {
            if wparam as i32 == GWL_STYLE && lparam != 0 {
                let st = &mut *(lparam as *mut STYLESTRUCT);
                st.styleNew = (st.styleNew & !WIN32_CHROME_STYLE_MASK)
                    | WS_POPUP
                    | WS_CLIPCHILDREN
                    | WS_CLIPSIBLINGS;
            }
            DefSubclassProc(hwnd, umsg, wparam, lparam)
        }
        WM_NCPAINT => 0,
        WM_NCACTIVATE => DefSubclassProc(hwnd, umsg, wparam, -1),
        WM_NCDESTROY => {
            let _ = RemoveWindowSubclass(hwnd, Some(borderless_chrome_guard_proc), uidsubclass);
            DefSubclassProc(hwnd, umsg, wparam, lparam)
        }
        _ => DefSubclassProc(hwnd, umsg, wparam, lparam),
    }
}

/// 彻底剥离 Windows 无边框窗口残余的 WS_CAPTION / WS_SYSMENU / 边框样式位并安装持久化子类化保护，
/// 杜绝 tao 重写 GWL_STYLE 或拖动/输入/失焦时系统 DefWindowProc 闪现经典白色控制栏
#[cfg(target_os = "windows")]
pub fn strip_windows_nonclient_chrome(window: &WebviewWindow) {
    use windows_sys::Win32::UI::Shell::SetWindowSubclass;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetWindowLongW, SetWindowLongW, SetWindowPos, GWL_STYLE, SWP_FRAMECHANGED,
        SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, WS_CLIPCHILDREN, WS_CLIPSIBLINGS,
        WS_POPUP,
    };

    if let Ok(raw_hwnd) = window.hwnd() {
        let hwnd = raw_hwnd.0 as windows_sys::Win32::Foundation::HWND;
        unsafe {
            let _ = SetWindowSubclass(
                hwnd,
                Some(borderless_chrome_guard_proc),
                BORDERLESS_SUBCLASS_ID,
                0,
            );
            let style = GetWindowLongW(hwnd, GWL_STYLE) as u32;
            let next_style =
                (style & !WIN32_CHROME_STYLE_MASK) | WS_POPUP | WS_CLIPCHILDREN | WS_CLIPSIBLINGS;
            if next_style != style {
                SetWindowLongW(hwnd, GWL_STYLE, next_style as i32);
                let _ = SetWindowPos(
                    hwnd,
                    std::ptr::null_mut(),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
                );
            }
        }
    }
}

#[cfg(not(target_os = "windows"))]
pub fn strip_windows_nonclient_chrome(_window: &WebviewWindow) {}

/// 启动阶段（窗口尚未显示时）一次性剥离非客户区标题栏样式并将 Windows 主窗口固定为最大逻辑高度 760×492，
/// 随后仅用 SetWindowRgn 动态更新可视与可点击区域，避免运行期 set_size 拉伸抽动与失焦闪现系统标题栏
pub fn init_main_window_fixed_surface(window: &WebviewWindow) {
    let _ = MAIN_APP_HANDLE.set(window.app_handle().clone());
    strip_windows_nonclient_chrome(window);
    #[cfg(target_os = "windows")]
    {
        let _ = window.set_size(Size::Logical(tauri::LogicalSize::new(
            WINDOW_LOGICAL_WIDTH,
            MAIN_WINDOW_FIXED_HEIGHT,
        )));
    }
    reapply_main_window_region(window);
}

/// 在启动、跨屏移动或 DPI 缩放变化时重新应用当前主窗口裁剪区域
pub fn reapply_main_window_region(window: &WebviewWindow) {
    #[cfg(target_os = "windows")]
    {
        LAST_MAIN_RGN_PACKED.store(0, Ordering::Release);
    }
    let last_h = f64::from_bits(LAST_MAIN_LOGICAL_HEIGHT_BITS.load(Ordering::Acquire));
    set_main_window_visible_height(window, last_h);
}

/// 统一隐藏主窗口并通知前端释放瞬时缓存、调度后台 WebView2 低内存休眠
pub fn hide_window_and_schedule_trim(app: &AppHandle, window: &WebviewWindow) {
    set_main_window_pinned(false);
    mark_window_hidden();
    let _ = window.emit(EVENT_WINDOW_HIDDEN, ());
    let _ = window.hide();
    crate::memory::on_main_window_hidden(app);
}

pub fn show_launcher(app: &AppHandle) -> LukitResult<()> {
    let window = app
        .get_webview_window(MAIN_WINDOW_LABEL)
        .ok_or(LukitError::WindowNotFound)?;

    capture_external_foreground_window();
    dismiss_windows_start_menu_if_open();
    let elapsed_ms = elapsed_since_hidden_ms();
    mark_window_shown();
    let expected_gen = current_main_show_gen();
    crate::memory::on_main_window_shown(&window);
    position_on_cursor_monitor(&window);
    force_activate_window(&window);
    reapply_main_window_region(&window);
    spawn_main_foreground_watchdog(app, &window, expected_gen);
    let _ = window.emit(EVENT_WINDOW_SHOWN, elapsed_ms);
    Ok(())
}

pub fn show_launcher_view(app: &AppHandle, view: &str) -> LukitResult<()> {
    let window = app
        .get_webview_window(MAIN_WINDOW_LABEL)
        .ok_or(LukitError::WindowNotFound)?;

    capture_external_foreground_window();
    dismiss_windows_start_menu_if_open();
    mark_window_shown();
    let expected_gen = current_main_show_gen();
    crate::memory::on_main_window_shown(&window);
    position_on_cursor_monitor(&window);
    force_activate_window(&window);
    reapply_main_window_region(&window);
    spawn_main_foreground_watchdog(app, &window, expected_gen);
    let _ = window.emit(EVENT_OPEN_VIEW, view);
    Ok(())
}

/// 唤起主窗口并直接进入指定插件的停靠视图（支持可选 route 与 params 跨窗口传参）
pub fn emit_open_plugin_with_route(
    app: &AppHandle,
    plugin_id: &str,
    feature_code: &str,
    route: Option<&str>,
    params: Option<serde_json::Value>,
) -> LukitResult<()> {
    let window = app
        .get_webview_window(MAIN_WINDOW_LABEL)
        .ok_or(LukitError::WindowNotFound)?;

    capture_external_foreground_window();
    dismiss_windows_start_menu_if_open();
    mark_window_shown();
    let expected_gen = current_main_show_gen();
    crate::memory::on_main_window_shown(&window);
    position_on_cursor_monitor(&window);
    force_activate_window(&window);
    reapply_main_window_region(&window);
    spawn_main_foreground_watchdog(app, &window, expected_gen);
    let _ = window.emit(
        EVENT_OPEN_PLUGIN,
        json!({
            "pluginId": plugin_id,
            "featureCode": feature_code,
            "route": route,
            "params": params,
        }),
    );
    Ok(())
}

/// 唤起主窗口并直接进入指定插件的停靠视图（供未声明独立窗口的插件快捷键直达使用）
pub fn emit_open_plugin(app: &AppHandle, plugin_id: &str, feature_code: &str) -> LukitResult<()> {
    emit_open_plugin_with_route(app, plugin_id, feature_code, None, None)
}

pub fn toggle_launcher(app: &AppHandle) -> LukitResult<()> {
    let now = now_ms();
    let prev = LAST_TOGGLE_MS.load(Ordering::Relaxed);
    if prev != 0 && now.saturating_sub(prev) < TOGGLE_DEBOUNCE_MS {
        return Ok(());
    }
    LAST_TOGGLE_MS.store(now, Ordering::Relaxed);

    let window = app
        .get_webview_window(MAIN_WINDOW_LABEL)
        .ok_or(LukitError::WindowNotFound)?;

    let visible = window.is_visible()?;
    let focused = is_window_foreground_or_owned(&window);
    let minimized = window.is_minimized().unwrap_or(false);

    // 仅当主窗口确实可见、未最小化且处于前台聚焦状态时才隐藏；若失焦/被遮挡/最小化，则重新拉起置前
    if visible && !minimized && focused {
        hide_window_and_schedule_trim(app, &window);
    } else {
        show_launcher(app)?;
    }
    Ok(())
}

pub fn hide_launcher(app: &AppHandle) -> LukitResult<()> {
    let window = app
        .get_webview_window(MAIN_WINDOW_LABEL)
        .ok_or(LukitError::WindowNotFound)?;

    hide_window_and_schedule_trim(app, &window);
    Ok(())
}

pub fn emit_index_updated(app: &AppHandle, app_count: usize) {
    if let Some(window) = app.get_webview_window(MAIN_WINDOW_LABEL) {
        let _ = window.emit(EVENT_INDEX_UPDATED, app_count);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_plugin_window_label_isolation() {
        assert_eq!(
            build_plugin_window_label("com.lukit.snap", None),
            "plugin-win-com_lukit_snap-main"
        );
        assert_eq!(
            build_plugin_window_label("clipboard-dock", Some("bar 1")),
            "plugin-win-clipboard-dock-bar_1"
        );
        assert!(build_plugin_window_label("snap", Some("overlay"))
            .starts_with(&plugin_window_prefix("snap")));
    }

    #[test]
    fn test_compute_plugin_window_rect_modes() {
        // fullscreen-overlay 覆盖完整显示器区域（含任务栏）
        assert_eq!(
            compute_plugin_window_rect(
                "fullscreen-overlay",
                1920,
                0,
                2560,
                1440,
                1920,
                0,
                2560,
                1392,
                1.5,
                None,
                None,
                None,
                None
            ),
            (1920, 0, 2560, 1440)
        );

        // floating 默认居中
        assert_eq!(
            compute_plugin_window_rect(
                "floating",
                0,
                0,
                1920,
                1080,
                0,
                0,
                1920,
                1040,
                1.0,
                Some(800.0),
                Some(500.0),
                None,
                None
            ),
            (560, 270, 800, 500)
        );
    }

    #[test]
    fn test_merge_plugin_window_spec_overrides_anchor_and_clears_conflicting_size() {
        let base = PluginWindowSpec {
            mode: "custom".to_string(),
            anchor: Some("right".to_string()),
            width: Some(360.0),
            height_percent: Some(92.0),
            hide_on_blur: Some(true),
            ..PluginWindowSpec::default_custom()
        };
        let ov = PluginWindowSpec {
            mode: "custom".to_string(),
            anchor: Some("bottom".to_string()),
            width_percent: Some(85.0),
            height: Some(320.0),
            ..PluginWindowSpec::default_custom()
        };
        let merged = merge_plugin_window_spec(&base, &ov);
        assert_eq!(merged.anchor.as_deref(), Some("bottom"));
        assert_eq!(merged.width_percent, Some(85.0));
        assert_eq!(merged.width, None);
        assert_eq!(merged.height, Some(320.0));
        assert_eq!(merged.height_percent, None);
        assert_eq!(merged.hide_on_blur, Some(true));
    }

    #[test]
    fn test_show_grace_period_blocks_immediate_transient_blur() {
        mark_window_shown();
        assert!(is_within_show_grace_period());
        // 一旦拿到过前台焦点，立即结束激活宽限，确保“打开瞬间点击外部”能立刻隐藏
        mark_main_had_foreground();
        assert!(!is_within_show_grace_period());

        // 决策状态机覆盖全部边界场景：
        // 1. 刚打开已拿到前台焦点，50ms 时用户点击外部 -> 立即隐藏（不吞事件）
        assert_eq!(
            decide_unfocused_action(true, false, true, 50, 0, false),
            UnfocusedAction::Hide
        );
        // 2. 刚打开尚未拿到前台焦点、未达重试上限、未点外部、在宽限内 -> 允许补发置前激活
        assert_eq!(
            decide_unfocused_action(true, false, false, 80, 0, false),
            UnfocusedAction::RetryActivate
        );
        // 3. 刚打开但用户正在外部点击鼠标 -> 不抢回焦点，直接隐藏
        assert_eq!(
            decide_unfocused_action(true, false, false, 80, 0, true),
            UnfocusedAction::Hide
        );
        // 4. 达到重试上限或超过宽限且用户未点击外部（例如管理员窗口 UIPI 限制）-> 保持置顶可见而非静默自杀隐藏
        assert_eq!(
            decide_unfocused_action(true, false, false, 120, 3, false),
            UnfocusedAction::KeepOpen
        );
        assert_eq!(
            decide_unfocused_action(true, false, false, 500, 1, false),
            UnfocusedAction::KeepOpen
        );
        // 5. 即使处于 UIPI 保持可见状态，只要用户点击外部立即隐藏
        assert_eq!(
            decide_unfocused_action(true, false, false, 500, 3, true),
            UnfocusedAction::Hide
        );
        // 6. 窗口固定或关闭失焦隐藏 -> 保持打开
        assert_eq!(
            decide_unfocused_action(true, true, true, 50, 0, false),
            UnfocusedAction::KeepOpen
        );
        assert_eq!(
            decide_unfocused_action(false, false, true, 50, 0, false),
            UnfocusedAction::KeepOpen
        );
    }

    #[test]
    fn start_menu_process_detection_matches_shell_hosts_only() {
        assert!(is_windows_start_menu_process_name(
            r"C:\Windows\SystemApps\Microsoft.Windows.StartMenuExperienceHost_cw5n1h2txyewy\StartMenuExperienceHost.exe"
        ));
        assert!(is_windows_start_menu_process_name("SearchHost.exe"));
        assert!(is_windows_start_menu_process_name("ShellExperienceHost.exe"));
        assert!(!is_windows_start_menu_process_name(
            r"C:\Windows\System32
otepad.exe"
        ));
        assert!(!is_windows_start_menu_process_name("SystemSettings.exe"));
    }

    #[test]
    fn test_plugin_window_grace_and_debounce_lifecycle() {
        let label = "plugin-win-clipboard-main";
        clear_plugin_window_tracking(label);
        assert!(!is_plugin_window_within_grace(label));
        mark_plugin_window_shown(label, PLUGIN_COLD_BLUR_GRACE_MS);
        assert!(is_plugin_window_within_grace(label));
        assert!(!should_debounce_plugin_toggle(label));
        assert!(should_debounce_plugin_toggle(label));
        clear_plugin_window_tracking(label);
        assert!(!is_plugin_window_within_grace(label));
    }

    #[test]
    fn test_main_window_pin_toggle() {
        set_main_window_pinned(true);
        assert!(is_main_window_pinned());
        set_main_window_pinned(false);
        assert!(!is_main_window_pinned());
    }

    #[test]
    fn test_validate_window_mode() {
        assert_eq!(validate_window_mode("fullscreen-overlay").unwrap(), "fullscreen-overlay");
        assert_eq!(validate_window_mode("floating").unwrap(), "floating");
        assert_eq!(validate_window_mode("custom").unwrap(), "custom");
        assert_eq!(validate_window_mode("").unwrap(), "custom");
        assert!(validate_window_mode("bottom-dock").is_err());
        assert!(validate_window_mode("modal").is_err());
    }

    #[test]
    fn test_compute_custom_percent_and_anchor_layout() {
        // 自定义底部 60% 宽 x 30% 高 + 12px 边距
        let layout_bottom = WindowLayoutSpec {
            width_percent: Some(60.0),
            height_percent: Some(30.0),
            anchor: Some("bottom".to_string()),
            margin: Some(12.0),
            ..WindowLayoutSpec::default()
        };
        assert_eq!(
            compute_plugin_window_rect_with_layout(
                "custom", 0, 0, 2000, 1100, 0, 0, 2000, 1000, 1.0, &layout_bottom, None
            ),
            (400, 688, 1200, 300)
        );

        // 右上角固定像素 400x300 + 16px 边距
        let layout_tr = WindowLayoutSpec {
            width: Some(400.0),
            height: Some(300.0),
            anchor: Some("top-right".to_string()),
            margin: Some(16.0),
            ..WindowLayoutSpec::default()
        };
        assert_eq!(
            compute_plugin_window_rect_with_layout(
                "custom", 0, 0, 1920, 1080, 0, 0, 1920, 1040, 1.0, &layout_tr, None
            ),
            (1504, 16, 400, 300)
        );

        // 相对百分比位置 xPercent=100, yPercent=50（右侧垂直居中）
        let layout_pct = WindowLayoutSpec {
            width_percent: Some(25.0),
            height_percent: Some(50.0),
            x_percent: Some(100.0),
            y_percent: Some(50.0),
            ..WindowLayoutSpec::default()
        };
        assert_eq!(
            compute_plugin_window_rect_with_layout(
                "custom", 0, 0, 2000, 1000, 0, 0, 2000, 1000, 1.0, &layout_pct, None
            ),
            (1500, 250, 500, 500)
        );

        // 鼠标位置锚点 cursor：常规位置 + 偏移
        let layout_cursor = WindowLayoutSpec {
            width: Some(300.0),
            height: Some(200.0),
            anchor: Some("cursor".to_string()),
            offset_x: Some(12.0),
            offset_y: Some(12.0),
            margin: Some(12.0),
            ..WindowLayoutSpec::default()
        };
        assert_eq!(
            compute_plugin_window_rect_with_layout(
                "custom", 0, 0, 1920, 1080, 0, 0, 1920, 1040, 1.0, &layout_cursor, Some((600, 400))
            ),
            (612, 412, 300, 200)
        );

        // 鼠标靠近右下角时自动夹紧在工作区内（不溢出屏幕）
        assert_eq!(
            compute_plugin_window_rect_with_layout(
                "custom", 0, 0, 1920, 1080, 0, 0, 1920, 1040, 1.0, &layout_cursor, Some((1880, 1000))
            ),
            (1608, 828, 300, 200)
        );
    }
}
