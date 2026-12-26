use std::collections::HashSet;
use std::sync::atomic::Ordering;
use std::sync::Mutex;

use tauri::{AppHandle, Emitter, Manager, WebviewWindow};

use super::chrome::hide_window_and_schedule_trim;
use super::{
    ACTIVE_MODAL_DIALOG_COUNT, EVENT_EXIT_PLUGIN, EVENT_MAIN_PINNED_CHANGED,
    POST_DIALOG_GRACE_UNTIL_MS,
    now_ms, LAST_EXTERNAL_HWND, LAST_SHOWN_MS, MAIN_APP_HANDLE, MAIN_HAD_FOREGROUND,
    MAIN_SHOW_GEN, MAIN_VISIBLE, MAIN_WINDOW_LABEL, MAIN_WINDOW_PINNED, PINNED_PLUGIN_WINDOWS,
    PINNED_TRACKER_RUNNING,
};
#[cfg(target_os = "windows")]
use super::LAST_MAIN_RGN_PACKED;

/// 主窗口在尚未拿到首次前台焦点时的激活重试窗口（毫秒）；一旦拿过前台焦点或发生外部点击即刻退出宽限
pub const SHOW_BLUR_GRACE_MS: u64 = 450;
/// 尚未拿到首次前台焦点时允许的最大置前激活重试次数
const MAX_ACTIVATE_RETRIES: u8 = 3;
/// 失焦后二次确认延迟（毫秒）：过滤主窗 HWND 与 WebView2/iframe 子窗口之间的瞬时焦点交接，同时保证外部点击毫秒级响应
pub(super) const BLUR_CONFIRM_DELAY_MS: u64 = 60;
/// 主窗口可见期前台不变式轮询间隔（毫秒）：隐藏时零线程零开销，可见时兜底任何丢失的 WM_ACTIVATE(WA_INACTIVE)
const FOREGROUND_WATCHDOG_INTERVAL_MS: u64 = 100;
/// 系统文件选择框关闭后的焦点归还宽限期（毫秒），避免对话框销毁瞬间误触发失焦隐藏
const POST_MODAL_DIALOG_GRACE_MS: u64 = 650;
/// 全局热键/托盘重复触发防抖窗口（毫秒）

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

/// 延长系统模态对话框（如文件选择框）关闭后的焦点归还宽限期
pub fn extend_modal_dialog_grace(ms: u64) {
    let target = now_ms().saturating_add(ms);
    let mut cur = POST_DIALOG_GRACE_UNTIL_MS.load(Ordering::Acquire);
    while target > cur {
        match POST_DIALOG_GRACE_UNTIL_MS.compare_exchange_weak(
            cur,
            target,
            Ordering::AcqRel,
            Ordering::Acquire,
        ) {
            Ok(_) => break,
            Err(actual) => cur = actual,
        }
    }
}

/// 当前是否有系统文件选择等模态对话框正在打开，或处于其刚关闭后的焦点归还宽限期内
pub fn is_modal_dialog_active() -> bool {
    ACTIVE_MODAL_DIALOG_COUNT.load(Ordering::Acquire) > 0
        || now_ms() < POST_DIALOG_GRACE_UNTIL_MS.load(Ordering::Acquire)
}

/// RAII 守卫：在系统文件选择/保存对话框弹出期间阻止失焦自动隐藏，关闭后平稳归还焦点
pub struct ModalDialogGuard;

pub fn enter_modal_dialog() -> ModalDialogGuard {
    ACTIVE_MODAL_DIALOG_COUNT.fetch_add(1, Ordering::AcqRel);
    ModalDialogGuard
}

impl Drop for ModalDialogGuard {
    fn drop(&mut self) {
        extend_modal_dialog_grace(POST_MODAL_DIALOG_GRACE_MS);
        let prev = ACTIVE_MODAL_DIALOG_COUNT.fetch_sub(1, Ordering::AcqRel);
        if prev <= 1 && MAIN_VISIBLE.load(Ordering::Acquire) {
            if let Some(app) = MAIN_APP_HANDLE.get() {
                let app_for_main = app.clone();
                let _ = app.run_on_main_thread(move || {
                    if !MAIN_VISIBLE.load(Ordering::Acquire) {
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
        }
    }
}

/// 获取适合作为 Windows 原生文件对话框父窗口的 HWND，确保对话框显示在置顶主窗之上且归属清晰
#[cfg(target_os = "windows")]
pub fn active_dialog_owner_hwnd() -> windows_sys::Win32::Foundation::HWND {
    use windows_sys::Win32::System::Threading::GetCurrentProcessId;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetForegroundWindow, GetWindowThreadProcessId, IsWindowVisible,
    };

    unsafe {
        let fg = GetForegroundWindow();
        if !fg.is_null() && IsWindowVisible(fg) != 0 {
            let mut fg_pid: u32 = 0;
            let _ = GetWindowThreadProcessId(fg, &mut fg_pid);
            if fg_pid != 0 && fg_pid == GetCurrentProcessId() {
                return fg;
            }
        }
    }
    if let Some(app) = MAIN_APP_HANDLE.get() {
        if let Some(main_win) = app.get_webview_window(MAIN_WINDOW_LABEL) {
            if main_win.is_visible().unwrap_or(false) {
                if let Ok(raw) = main_win.hwnd() {
                    return raw.0 as windows_sys::Win32::Foundation::HWND;
                }
            }
        }
    }
    std::ptr::null_mut()
}

#[cfg(target_os = "windows")]
unsafe fn is_win32_common_dialog(hwnd: windows_sys::Win32::Foundation::HWND) -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::GetClassNameW;
    let mut class_buf = [0u16; 32];
    let len = GetClassNameW(hwnd, class_buf.as_mut_ptr(), class_buf.len() as i32);
    if len <= 0 {
        return false;
    }
    String::from_utf16_lossy(&class_buf[..len as usize]) == "#32770"
}

#[cfg(target_os = "windows")]
fn is_hwnd_foreground_or_owned(hwnd_raw: isize) -> bool {
    use windows_sys::Win32::System::Threading::GetCurrentProcessId;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetAncestor, GetForegroundWindow, GetParent, GetWindow, GetWindowThreadProcessId, IsChild,
        GA_ROOTOWNER, GW_OWNER,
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
        let mut owned = fg == hwnd
            || IsChild(hwnd, fg) != 0
            || GetAncestor(fg, GA_ROOTOWNER) == hwnd;

        if !owned {
            let mut cur = fg;
            for _ in 0..8 {
                let owner = GetWindow(cur, GW_OWNER);
                let parent = if owner.is_null() { GetParent(cur) } else { owner };
                if parent.is_null() || parent == cur {
                    break;
                }
                if parent == hwnd || IsChild(hwnd, parent) != 0 {
                    owned = true;
                    break;
                }
                cur = parent;
            }
        }

        let is_dialog = is_win32_common_dialog(fg);
        if !owned && is_dialog {
            let mut fg_pid: u32 = 0;
            let _ = GetWindowThreadProcessId(fg, &mut fg_pid);
            if fg_pid != 0 && fg_pid == GetCurrentProcessId() {
                owned = true;
            }
        }

        // 若前台正是归属本窗口的 Windows 原生文件/系统对话框（含 WebView2 <input type="file">），
        // 同步刷新关闭后宽限期，防止对话框关闭切回焦点的瞬间误触发失焦隐藏
        if owned && is_dialog {
            extend_modal_dialog_grace(POST_MODAL_DIALOG_GRACE_MS);
        }

        owned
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
    if is_main_window_pinned() || is_modal_dialog_active() {
        return;
    }
    let expected_gen = current_main_show_gen();
    let app_handle = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(BLUR_CONFIRM_DELAY_MS));
        if current_main_show_gen() != expected_gen
            || !MAIN_VISIBLE.load(Ordering::Acquire)
            || is_main_window_pinned()
            || is_modal_dialog_active()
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
                || is_modal_dialog_active()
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
            let pinned = is_main_window_pinned() || is_modal_dialog_active();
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
                                || is_modal_dialog_active()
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

pub(crate) fn pinned_plugin_set() -> &'static Mutex<HashSet<String>> {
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
pub(crate) fn ensure_pinned_foreground_tracker() {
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
                                        let _ = win.emit_to(win.label(), EVENT_EXIT_PLUGIN, ());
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

fn notify_main_window_pinned_changed(pinned: bool) {
    if let Some(app) = MAIN_APP_HANDLE.get() {
        if let Some(win) = app.get_webview_window(MAIN_WINDOW_LABEL) {
            if pinned {
                let _ = win.set_always_on_top(true);
            }
            let _ = win.emit_to(win.label(), EVENT_MAIN_PINNED_CHANGED, pinned);
        }
    }
}

pub fn set_main_window_pinned(pinned: bool) {
    let prev = MAIN_WINDOW_PINNED.swap(pinned, Ordering::AcqRel);
    if pinned {
        capture_external_foreground_window();
        ensure_pinned_foreground_tracker();
    }
    if prev != pinned {
        notify_main_window_pinned_changed(pinned);
    }
}

/// 原子取消主窗口钉住状态，并返回取消前是否原本处于钉住状态
pub fn take_main_window_pinned() -> bool {
    let was = MAIN_WINDOW_PINNED.swap(false, Ordering::AcqRel);
    if was {
        notify_main_window_pinned_changed(false);
    }
    was
}


/// 轮询等待上一个外部目标窗口真正激活到前台（带超时上限），
/// 避免依赖盲等 sleep 导致目标应用响应慢时丢粘贴、快时白等待。
pub fn wait_for_external_foreground(timeout_ms: u64) -> bool {
    #[cfg(target_os = "windows")]
    {
        use std::time::{Duration, Instant};
        use windows_sys::Win32::Foundation::HWND;
        use windows_sys::Win32::System::Threading::GetCurrentProcessId;
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            GetForegroundWindow, GetWindowThreadProcessId, IsWindow, IsWindowVisible,
        };

        let target_raw = LAST_EXTERNAL_HWND.load(Ordering::Acquire);
        let own_pid = unsafe { GetCurrentProcessId() };
        let deadline = Instant::now() + Duration::from_millis(timeout_ms.max(40));

        loop {
            unsafe {
                let fg = GetForegroundWindow();
                let target_alive = target_raw != 0
                    && IsWindow(target_raw as HWND) != 0
                    && IsWindowVisible(target_raw as HWND) != 0;
                if target_alive {
                    if fg == target_raw as HWND {
                        return true;
                    }
                } else if !fg.is_null() {
                    let mut fg_pid = 0u32;
                    GetWindowThreadProcessId(fg, &mut fg_pid);
                    if fg_pid != 0 && fg_pid != own_pid {
                        return true;
                    }
                }
            }
            if Instant::now() >= deadline {
                return false;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = timeout_ms;
        true
    }
}
