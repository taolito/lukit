use std::collections::HashSet;
use std::sync::atomic::Ordering;
use std::sync::Mutex;

use tauri::{Emitter, Manager};

use crate::window::{
    now_ms, ACTIVE_MODAL_DIALOG_COUNT, EVENT_MAIN_PINNED_CHANGED, LAST_SHOWN_MS, MAIN_APP_HANDLE,
    MAIN_HAD_FOREGROUND, MAIN_SHOW_GEN, MAIN_VISIBLE, MAIN_WINDOW_LABEL, MAIN_WINDOW_PINNED,
    PINNED_PLUGIN_WINDOWS, POST_DIALOG_GRACE_UNTIL_MS,
};

use super::foreground::{
    capture_external_foreground_window, force_activate_window, is_window_foreground_or_owned,
};
use super::watchdog::ensure_pinned_foreground_tracker;

/// 主窗口在尚未拿到首次前台焦点时的激活重试窗口（毫秒）；一旦拿过前台焦点或发生外部点击即刻退出宽限
pub const SHOW_BLUR_GRACE_MS: u64 = 450;
/// 尚未拿到首次前台焦点时允许的最大置前激活重试次数
const MAX_ACTIVATE_RETRIES: u8 = 3;
/// 失焦后二次确认延迟（毫秒）：过滤主窗 HWND 与 WebView2/iframe 子窗口之间的瞬时焦点交接，同时保证外部点击毫秒级响应
pub(in crate::window) const BLUR_CONFIRM_DELAY_MS: u64 = 60;
/// 主窗口可见期前台不变式轮询间隔（毫秒）：隐藏时零线程零开销，可见时兜底任何丢失的 WM_ACTIVATE(WA_INACTIVE)
pub(super) const FOREGROUND_WATCHDOG_INTERVAL_MS: u64 = 100;
/// 系统文件选择框关闭后的焦点归还宽限期（毫秒），避免对话框销毁瞬间误触发失焦隐藏
pub(super) const POST_MODAL_DIALOG_GRACE_MS: u64 = 650;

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

pub(crate) fn pinned_plugin_set() -> &'static Mutex<HashSet<String>> {
    PINNED_PLUGIN_WINDOWS.get_or_init(|| Mutex::new(HashSet::new()))
}

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub(super) fn is_any_window_pinned() -> bool {
    if MAIN_WINDOW_PINNED.load(Ordering::Acquire) {
        return true;
    }
    pinned_plugin_set()
        .lock()
        .map(|s| !s.is_empty())
        .unwrap_or(false)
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
