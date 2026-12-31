//! 为以 `focus: false`（`SW_SHOWNOACTIVATE`）打开且开启 `hideOnBlur: true` 的独立插件窗口提供
//! **100% 纯事件驱动、零轮询、零钩子、零时间窗防抖**的「点击窗口外部自动隐藏 + Esc 键自动隐藏」能力。
//!
//! 原理：
//! - 不抢焦点的悬浮窗口未持有 OS 焦点，因此点击外部不会触发 `WindowEvent::Focused(false)`，
//!   按 `Esc` 也不会送达插件 WebView。
//! - 仅当存在至少一个可见的 `no-activate + hideOnBlur` 窗口时，按需启动单条消息线程并创建一个
//!   `HWND_MESSAGE` 隐藏消息窗口，使用纯阻塞 `GetMessageW` 监听两类 Windows 内核事件：
//!   1. **鼠标外部点击**：`RegisterRawInputDevices(RIDEV_INPUTSINK)` 订阅异步 `WM_INPUT` 鼠标按下事件
//!      （不挂 `WH_MOUSE_LL`、不阻塞系统鼠标流、绝不被超时摘钩，且跨管理员窗口 UIPI 有效）；
//!      仅在按键 `DOWN` 时读取 `GetCursorPos + GetWindowRect`，若落在窗外即通知主线程隐藏；
//!   2. **`Esc` 隐藏**：`RegisterHotKey(MOD_NOREPEAT, VK_ESCAPE)` 注册内核热键，收到 `WM_HOTKEY` 即吞键并隐藏
//!      （仅当系统已有其他程序占用全局裸 `Esc` 时，才退化为键盘 `WM_INPUT` 事件驱动备选，仍保持 0 轮询）。
//! - 窗口隐藏、销毁、被钉住或宿主退出后立即 `PostMessageW` 唤醒消息循环，注销 Raw Input 与热键、
//!   销毁消息窗口并退出线程（空闲 0 线程、0 唤醒、0 系统侵入）。

use tauri::AppHandle;

/// 判断屏幕物理坐标 `(px, py)` 是否位于窗口矩形 `[left, right) × [top, bottom)` 内
#[inline]
#[cfg_attr(not(any(target_os = "windows", test)), allow(dead_code))]
pub(crate) fn is_point_inside_rect(px: i32, py: i32, left: i32, top: i32, right: i32, bottom: i32) -> bool {
    px >= left && px < right && py >= top && py < bottom
}

/// 判断 `RAWMOUSE.usButtonFlags` 是否包含任意鼠标按键按下位（左/右/中/侧键 X1/X2）
#[inline]
#[cfg_attr(not(any(target_os = "windows", test)), allow(dead_code))]
pub(crate) fn is_mouse_button_down_flags(button_flags: u32) -> bool {
    // RI_MOUSE_LEFT_BUTTON_DOWN (0x0001) | RIGHT (0x0004) | MIDDLE (0x0010) | X1 (0x0040) | X2 (0x0100)
    const ANY_DOWN_MASK: u32 = 0x0001 | 0x0004 | 0x0010 | 0x0040 | 0x0100;
    (button_flags & ANY_DOWN_MASK) != 0
}

#[cfg(target_os = "windows")]
mod imp {
    use std::collections::HashMap;
    use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
    use std::sync::{Mutex, Once, OnceLock};

    use tauri::{AppHandle, Manager};
    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        RegisterHotKey, UnregisterHotKey, MOD_NOREPEAT, VK_ESCAPE,
    };
    use windows_sys::Win32::UI::Input::{
        GetRawInputData, RegisterRawInputDevices, HRAWINPUT, RAWINPUT, RAWINPUTDEVICE,
        RAWINPUTHEADER, RIDEV_INPUTSINK, RIDEV_REMOVE, RID_INPUT, RIM_TYPEKEYBOARD, RIM_TYPEMOUSE,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetCursorPos,
        GetMessageW, GetWindowRect, IsWindowVisible, PostMessageW, PostQuitMessage,
        RegisterClassExW, HWND_MESSAGE, MSG, WM_APP, WM_HOTKEY, WM_INPUT, WM_KEYDOWN,
        WM_SYSKEYDOWN, WNDCLASSEXW,
    };

    use super::{is_mouse_button_down_flags, is_point_inside_rect};
    use crate::window::plugin_windows::appearance::hide_window_reliable;
    use crate::window::plugin_windows::state::{
        emit_plugin_window_lifecycle, is_plugin_window_in_taskbar, plugin_blur_map,
    };

    const ESC_HOTKEY_ID: i32 = 0x4C4B_001B; // "LK" + VK_ESCAPE
    const WM_APP_CHECK_IDLE: u32 = WM_APP + 0x31;
    const HID_USAGE_PAGE_GENERIC: u16 = 0x01;
    const HID_USAGE_GENERIC_MOUSE: u16 = 0x02;
    const HID_USAGE_GENERIC_KEYBOARD: u16 = 0x06;

    /// label -> raw HWND as isize
    static WATCHED: OnceLock<Mutex<HashMap<String, isize>>> = OnceLock::new();
    static APP_HANDLE: OnceLock<AppHandle> = OnceLock::new();
    static WATCHER_RUNNING: AtomicBool = AtomicBool::new(false);
    /// 当前活跃隐藏消息窗口 HWND（0 表示尚未创建或已销毁）
    static SINK_HWND: AtomicIsize = AtomicIsize::new(0);
    static REGISTER_CLASS_ONCE: Once = Once::new();

    fn watched() -> &'static Mutex<HashMap<String, isize>> {
        WATCHED.get_or_init(|| Mutex::new(HashMap::new()))
    }

    fn is_watched_empty() -> bool {
        watched().lock().map(|m| m.is_empty()).unwrap_or(true)
    }

    fn sink_class_name_wide() -> &'static [u16] {
        static NAME: OnceLock<Vec<u16>> = OnceLock::new();
        NAME.get_or_init(|| {
            "LukitNoActivateDismissSink\0"
                .encode_utf16()
                .collect()
        })
    }

    fn ensure_sink_window_class(hinst: windows_sys::Win32::Foundation::HMODULE) {
        REGISTER_CLASS_ONCE.call_once(|| unsafe {
            let mut wc: WNDCLASSEXW = std::mem::zeroed();
            wc.cbSize = std::mem::size_of::<WNDCLASSEXW>() as u32;
            wc.lpfnWndProc = Some(sink_wnd_proc);
            wc.hInstance = hinst;
            wc.lpszClassName = sink_class_name_wide().as_ptr();
            let _ = RegisterClassExW(&wc);
        });
    }

    fn notify_sink_check_idle() {
        let raw = SINK_HWND.load(Ordering::Acquire);
        if raw != 0 {
            unsafe {
                let _ = PostMessageW(raw as HWND, WM_APP_CHECK_IDLE, 0, 0);
            }
        }
    }

    fn snapshot_watched() -> Vec<(String, isize)> {
        match watched().lock() {
            Ok(guard) if !guard.is_empty() => guard.iter().map(|(k, &v)| (k.clone(), v)).collect(),
            _ => Vec::new(),
        }
    }

    fn dispatch_outside_click_at_cursor() {
        let mut pt = POINT { x: 0, y: 0 };
        if unsafe { GetCursorPos(&mut pt) } == 0 {
            return;
        }
        let snapshot = snapshot_watched();
        if snapshot.is_empty() {
            return;
        }
        let mut outside_labels = Vec::new();
        for (label, hwnd_raw) in snapshot {
            let hwnd = hwnd_raw as HWND;
            if hwnd.is_null() || unsafe { IsWindowVisible(hwnd) } == 0 {
                continue;
            }
            let mut rect: RECT = unsafe { std::mem::zeroed() };
            if unsafe { GetWindowRect(hwnd, &mut rect) } != 0
                && !is_point_inside_rect(pt.x, pt.y, rect.left, rect.top, rect.right, rect.bottom)
            {
                outside_labels.push(label);
            }
        }
        if !outside_labels.is_empty() {
            if let Some(app) = APP_HANDLE.get() {
                for lbl in outside_labels {
                    let app_for_main = app.clone();
                    let _ = app.run_on_main_thread(move || {
                        dismiss_if_eligible(&app_for_main, &lbl, "blur");
                    });
                }
            }
        }
    }

    fn dispatch_escape_for_watched() {
        let snapshot = snapshot_watched();
        if snapshot.is_empty() {
            return;
        }
        let mut visible_labels = Vec::new();
        for (label, hwnd_raw) in snapshot {
            let hwnd = hwnd_raw as HWND;
            if !hwnd.is_null() && unsafe { IsWindowVisible(hwnd) } != 0 {
                visible_labels.push(label);
            }
        }
        if !visible_labels.is_empty() {
            if let Some(app) = APP_HANDLE.get() {
                for lbl in visible_labels {
                    let app_for_main = app.clone();
                    let _ = app.run_on_main_thread(move || {
                        dismiss_if_eligible(&app_for_main, &lbl, "escape");
                    });
                }
            }
        }
    }

    unsafe extern "system" fn sink_wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        match msg {
            WM_APP_CHECK_IDLE => {
                if is_watched_empty() {
                    PostQuitMessage(0);
                }
                0
            }
            WM_HOTKEY => {
                if wparam as i32 == ESC_HOTKEY_ID {
                    dispatch_escape_for_watched();
                }
                0
            }
            WM_INPUT => {
                let mut raw: RAWINPUT = std::mem::zeroed();
                let mut size = std::mem::size_of::<RAWINPUT>() as u32;
                let hdr_size = std::mem::size_of::<RAWINPUTHEADER>() as u32;
                let copied = GetRawInputData(
                    lparam as HRAWINPUT,
                    RID_INPUT,
                    &mut raw as *mut _ as *mut core::ffi::c_void,
                    &mut size,
                    hdr_size,
                );
                if copied != u32::MAX && copied >= hdr_size {
                    if raw.header.dwType == RIM_TYPEMOUSE {
                        let btn_flags = raw.data.mouse.Anonymous.Anonymous.usButtonFlags as u32;
                        if is_mouse_button_down_flags(btn_flags) {
                            dispatch_outside_click_at_cursor();
                        }
                    } else if raw.header.dwType == RIM_TYPEKEYBOARD {
                        let rk = raw.data.keyboard;
                        if rk.VKey == VK_ESCAPE
                            && matches!(rk.Message, WM_KEYDOWN | WM_SYSKEYDOWN)
                        {
                            dispatch_escape_for_watched();
                        }
                    }
                }
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }

    fn ensure_watcher_thread() {
        if is_watched_empty() {
            return;
        }
        if WATCHER_RUNNING
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return;
        }
        let spawned = std::thread::Builder::new()
            .name("lukit-noactivate-dismiss".into())
            .spawn(move || {
                let hinst = unsafe { GetModuleHandleW(std::ptr::null()) };
                ensure_sink_window_class(hinst);

                let sink = unsafe {
                    CreateWindowExW(
                        0,
                        sink_class_name_wide().as_ptr(),
                        std::ptr::null(),
                        0,
                        0,
                        0,
                        0,
                        0,
                        HWND_MESSAGE,
                        std::ptr::null_mut(),
                        hinst,
                        std::ptr::null(),
                    )
                };
                if sink.is_null() {
                    WATCHER_RUNNING.store(false, Ordering::Release);
                    return;
                }

                SINK_HWND.store(sink as isize, Ordering::Release);

                // 先尝试注册内核热键 Esc（0ms 响应 + 跨管理员窗口 + 吞键）；仅当被外部占用时才加挂键盘 Raw Input
                let esc_hotkey_registered =
                    unsafe { RegisterHotKey(sink, ESC_HOTKEY_ID, MOD_NOREPEAT, VK_ESCAPE as u32) }
                        != 0;
                let mut devices = Vec::with_capacity(2);
                devices.push(RAWINPUTDEVICE {
                    usUsagePage: HID_USAGE_PAGE_GENERIC,
                    usUsage: HID_USAGE_GENERIC_MOUSE,
                    dwFlags: RIDEV_INPUTSINK,
                    hwndTarget: sink,
                });
                if !esc_hotkey_registered {
                    devices.push(RAWINPUTDEVICE {
                        usUsagePage: HID_USAGE_PAGE_GENERIC,
                        usUsage: HID_USAGE_GENERIC_KEYBOARD,
                        dwFlags: RIDEV_INPUTSINK,
                        hwndTarget: sink,
                    });
                }
                let raw_registered = unsafe {
                    RegisterRawInputDevices(
                        devices.as_ptr(),
                        devices.len() as u32,
                        std::mem::size_of::<RAWINPUTDEVICE>() as u32,
                    )
                } != 0;

                // 竞态防护：若线程启动期间窗口已被隐藏/注销，直接跳过消息循环进入清理
                if !is_watched_empty() && (raw_registered || esc_hotkey_registered) {
                    let mut msg: MSG = unsafe { std::mem::zeroed() };
                    while unsafe { GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) } > 0 {
                        unsafe {
                            DispatchMessageW(&msg);
                        }
                    }
                }

                SINK_HWND.store(0, Ordering::Release);

                unsafe {
                    if esc_hotkey_registered {
                        let _ = UnregisterHotKey(sink, ESC_HOTKEY_ID);
                    }
                    if raw_registered {
                        let remove_devs: Vec<RAWINPUTDEVICE> = devices
                            .iter()
                            .map(|d| RAWINPUTDEVICE {
                                usUsagePage: d.usUsagePage,
                                usUsage: d.usUsage,
                                dwFlags: RIDEV_REMOVE,
                                hwndTarget: std::ptr::null_mut(),
                            })
                            .collect();
                        let _ = RegisterRawInputDevices(
                            remove_devs.as_ptr(),
                            remove_devs.len() as u32,
                            std::mem::size_of::<RAWINPUTDEVICE>() as u32,
                        );
                    }
                    let _ = DestroyWindow(sink);
                }

                WATCHER_RUNNING.store(false, Ordering::Release);

                // 双检防竞态：若退出清理瞬间恰好有新窗口注册，立即补拉监听线程
                if !is_watched_empty() {
                    ensure_watcher_thread();
                }
            });
        if spawned.is_err() {
            WATCHER_RUNNING.store(false, Ordering::Release);
        }
    }

    fn dismiss_if_eligible(app: &AppHandle, label: &str, reason: &str) {
        if crate::window::focus::is_modal_dialog_active() {
            return;
        }
        if is_plugin_window_in_taskbar(label) {
            unregister(label);
            return;
        }
        let (should_hide, should_reuse) = plugin_blur_map()
            .lock()
            .ok()
            .and_then(|m| m.get(label).copied())
            .unwrap_or((false, true));
        if !should_hide {
            unregister(label);
            return;
        }
        let Some(win) = app.get_webview_window(label) else {
            unregister(label);
            return;
        };
        if !win.is_visible().unwrap_or(false) {
            unregister(label);
            return;
        }
        unregister(label);
        if should_reuse {
            emit_plugin_window_lifecycle(&win, label, "hidden", reason);
            hide_window_reliable(&win);
            crate::memory::on_plugin_window_hidden(app, label);
        } else {
            let _ = win.close();
        }
    }

    pub(super) fn register(app: &AppHandle, label: &str) {
        let _ = APP_HANDLE.set(app.clone());
        let Some(win) = app.get_webview_window(label) else {
            return;
        };
        let Ok(raw_hwnd) = win.hwnd() else {
            return;
        };
        let hwnd_raw = raw_hwnd.0 as isize;
        if hwnd_raw == 0 {
            return;
        }
        if let Ok(mut map) = watched().lock() {
            map.insert(label.to_string(), hwnd_raw);
        }
        ensure_watcher_thread();
    }

    pub(super) fn unregister(label: &str) {
        let became_empty = if let Ok(mut map) = watched().lock() {
            map.remove(label);
            map.is_empty()
        } else {
            true
        };
        if became_empty {
            notify_sink_check_idle();
        }
    }

    pub(super) fn stop_all() {
        if let Ok(mut map) = watched().lock() {
            map.clear();
        }
        notify_sink_check_idle();
    }
}

pub(in crate::window) fn register_no_activate_blur_watch(app: &AppHandle, label: &str) {
    #[cfg(target_os = "windows")]
    imp::register(app, label);
    #[cfg(not(target_os = "windows"))]
    let _ = (app, label);
}

pub(in crate::window) fn unregister_no_activate_blur_watch(label: &str) {
    #[cfg(target_os = "windows")]
    imp::unregister(label);
    #[cfg(not(target_os = "windows"))]
    let _ = label;
}

pub fn stop_no_activate_blur_watcher() {
    #[cfg(target_os = "windows")]
    imp::stop_all();
}

#[cfg(test)]
mod tests {
    use super::{is_mouse_button_down_flags, is_point_inside_rect};

    #[test]
    fn test_is_point_inside_rect_boundaries_and_negative_monitor_coords() {
        // 标准右侧抽屉矩形
        assert!(is_point_inside_rect(1550, 100, 1550, 100, 1906, 980));
        assert!(is_point_inside_rect(1905, 979, 1550, 100, 1906, 980));
        assert!(!is_point_inside_rect(1549, 100, 1550, 100, 1906, 980));
        assert!(!is_point_inside_rect(1906, 500, 1550, 100, 1906, 980));
        assert!(!is_point_inside_rect(1600, 980, 1550, 100, 1906, 980));
        assert!(!is_point_inside_rect(1600, 99, 1550, 100, 1906, 980));

        // 左侧副屏负坐标场景
        assert!(is_point_inside_rect(-500, 200, -1000, 50, -200, 800));
        assert!(!is_point_inside_rect(-1001, 200, -1000, 50, -200, 800));
    }

    #[test]
    fn test_is_mouse_button_down_flags_only_matches_press_bits() {
        // 仅移动或按键松开（UP）不应触发
        assert!(!is_mouse_button_down_flags(0));
        assert!(!is_mouse_button_down_flags(0x0002)); // RI_MOUSE_LEFT_BUTTON_UP
        assert!(!is_mouse_button_down_flags(0x0008)); // RI_MOUSE_RIGHT_BUTTON_UP
        assert!(!is_mouse_button_down_flags(0x0020)); // RI_MOUSE_MIDDLE_BUTTON_UP
        assert!(!is_mouse_button_down_flags(0x0400)); // RI_MOUSE_WHEEL

        // 五类鼠标键按下（DOWN）均精确触发
        assert!(is_mouse_button_down_flags(0x0001)); // LEFT_DOWN
        assert!(is_mouse_button_down_flags(0x0004)); // RIGHT_DOWN
        assert!(is_mouse_button_down_flags(0x0010)); // MIDDLE_DOWN
        assert!(is_mouse_button_down_flags(0x0040)); // BUTTON_4_DOWN
        assert!(is_mouse_button_down_flags(0x0100)); // BUTTON_5_DOWN
    }
}
