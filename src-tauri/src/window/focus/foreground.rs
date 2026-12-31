#[cfg(target_os = "windows")]
use std::sync::atomic::Ordering;

use tauri::WebviewWindow;

use crate::window::MAIN_WINDOW_LABEL;
#[cfg(target_os = "windows")]
use crate::window::{LAST_EXTERNAL_HWND, LAST_MAIN_RGN_PACKED};

#[cfg(target_os = "windows")]
use super::start_menu::is_windows_start_menu_hwnd;
use super::state::mark_main_had_foreground;
#[cfg(target_os = "windows")]
use super::state::{extend_modal_dialog_grace, POST_MODAL_DIALOG_GRACE_MS};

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
pub(super) fn is_hwnd_foreground_or_owned(hwnd_raw: isize) -> bool {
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
pub(super) fn is_any_mouse_button_down() -> bool {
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
pub(super) fn is_any_mouse_button_down() -> bool {
    false
}

/// 判断鼠标指针当前是否位于目标窗口的可视区域内（用于精准区分点击主窗内部与点击主窗外部）
#[cfg(target_os = "windows")]
pub(super) fn is_cursor_inside_hwnd(hwnd_raw: isize) -> bool {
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
#[allow(dead_code)]
pub(super) fn is_cursor_inside_hwnd(_hwnd_raw: isize) -> bool {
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
            AllowSetForegroundWindow, BringWindowToTop, GetForegroundWindow, GetWindowLongW,
            GetWindowThreadProcessId, IsIconic, SetForegroundWindow, SetWindowPos, ShowWindow,
            ASFW_ANY, GWL_EXSTYLE, HWND_NOTOPMOST, HWND_TOPMOST, SWP_NOMOVE, SWP_NOSIZE,
            SWP_SHOWWINDOW, SW_RESTORE, SW_SHOW, WS_EX_TOPMOST,
        };

        if let Ok(raw_hwnd) = window.hwnd() {
            let hwnd = raw_hwnd.0 as windows_sys::Win32::Foundation::HWND;
            unsafe {
                let was_topmost = (GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST) != 0;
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
                // 仅对原本非置顶窗口执行临时置前抬升后立刻撤销 HWND_TOPMOST，
                // 避免普通任务栏窗口或 alwaysOnTop=false 窗口被永久钉死在前台
                if !was_topmost {
                    let _ = SetWindowPos(
                        hwnd,
                        HWND_NOTOPMOST,
                        0,
                        0,
                        0,
                        0,
                        SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW,
                    );
                }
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
