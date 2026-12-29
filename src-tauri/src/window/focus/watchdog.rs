use std::sync::atomic::Ordering;

#[cfg(target_os = "windows")]
use tauri::Emitter;
use tauri::{AppHandle, Manager, WebviewWindow};

use crate::window::chrome::hide_window_and_schedule_trim;
#[cfg(target_os = "windows")]
use crate::window::{EVENT_EXIT_PLUGIN, MAIN_APP_HANDLE, PINNED_TRACKER_RUNNING};
use crate::window::{MAIN_VISIBLE, MAIN_WINDOW_LABEL};

#[cfg(target_os = "windows")]
use super::foreground::{
    capture_external_foreground_window, is_cursor_inside_hwnd, is_hwnd_foreground_or_owned,
};
use super::foreground::{
    force_activate_window, is_any_mouse_button_down, is_window_foreground_or_owned,
};
#[cfg(target_os = "windows")]
use super::state::{is_any_window_pinned, set_main_window_pinned};
use super::state::{
    current_main_show_gen, decide_unfocused_action, elapsed_since_shown_ms, is_main_window_pinned,
    is_modal_dialog_active, main_had_foreground, mark_main_had_foreground, UnfocusedAction,
    BLUR_CONFIRM_DELAY_MS, FOREGROUND_WATCHDOG_INTERVAL_MS,
};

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
