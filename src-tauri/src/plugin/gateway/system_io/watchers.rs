#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FullscreenStateInfo {
    pub fullscreen: bool,
    pub state: String,
    pub supported: bool,
}

/// 查询当前桌面是否存在全屏独占/演示/忙碌应用（Windows 基于 SHQueryUserNotificationState）
pub fn get_fullscreen_state() -> FullscreenStateInfo {
    #[cfg(target_os = "windows")]
    {
        use windows_sys::Win32::UI::Shell::{
            SHQueryUserNotificationState, QUNS_ACCEPTS_NOTIFICATIONS, QUNS_APP, QUNS_BUSY,
            QUNS_NOT_PRESENT, QUNS_PRESENTATION_MODE, QUNS_QUIET_TIME,
            QUNS_RUNNING_D3D_FULL_SCREEN,
        };
        let mut quns: i32 = 0;
        let hr = unsafe { SHQueryUserNotificationState(&mut quns) };
        if hr >= 0 {
            let (fullscreen, state) = match quns {
                x if x == QUNS_RUNNING_D3D_FULL_SCREEN => (true, "running_d3d_fullscreen"),
                x if x == QUNS_PRESENTATION_MODE => (true, "presentation_mode"),
                x if x == QUNS_BUSY => (true, "busy"),
                x if x == QUNS_NOT_PRESENT => (false, "not_present"),
                x if x == QUNS_ACCEPTS_NOTIFICATIONS => (false, "accepts_notifications"),
                x if x == QUNS_QUIET_TIME => (false, "quiet_time"),
                x if x == QUNS_APP => (false, "app"),
                _ => (false, "unknown"),
            };
            return FullscreenStateInfo {
                fullscreen,
                state: state.to_string(),
                supported: true,
            };
        }
        return FullscreenStateInfo {
            fullscreen: false,
            state: "error".to_string(),
            supported: true,
        };
    }

    #[cfg(not(target_os = "windows"))]
    {
        FullscreenStateInfo {
            fullscreen: false,
            state: "unsupported".to_string(),
            supported: false,
        }
    }
}

pub const EVENT_FULLSCREEN_CHANGED: &str = "lukit://fullscreen-changed";

static FULLSCREEN_WATCHER_WAKE: std::sync::OnceLock<(std::sync::Mutex<u64>, std::sync::Condvar)> =
    std::sync::OnceLock::new();

fn fullscreen_watcher_wake() -> &'static (std::sync::Mutex<u64>, std::sync::Condvar) {
    FULLSCREEN_WATCHER_WAKE
        .get_or_init(|| (std::sync::Mutex::new(0), std::sync::Condvar::new()))
}

/// 当有窗口显示或 Sidecar 启动时唤醒处于零唤醒休眠态的全屏监听器
pub fn notify_fullscreen_watcher() {
    if let Some((lock, cvar)) = FULLSCREEN_WATCHER_WAKE.get() {
        if let Ok(mut seq) = lock.lock() {
            *seq = seq.wrapping_add(1);
            cvar.notify_one();
        }
    }
}

/// 启动 1Hz 后台全屏状态监听器，状态变化时广播给主窗口和全部插件独立窗口；
/// 无可见窗口且无活跃 Sidecar 时通过 Condvar 彻底零唤醒休眠，由窗口显示/Sidecar 启动事件按需唤醒。
pub fn start_fullscreen_watcher(app: tauri::AppHandle) {
    use std::sync::atomic::{AtomicBool, Ordering};
    use tauri::{Emitter, Manager};

    static STARTED: AtomicBool = AtomicBool::new(false);
    if STARTED.swap(true, Ordering::AcqRel) {
        return;
    }

    let _ = std::thread::Builder::new()
        .name("lukit-fullscreen-watcher".into())
        .spawn(move || {
            let mut last = get_fullscreen_state();
            let (lock, cvar) = fullscreen_watcher_wake();
            loop {
                let has_consumer = app
                    .webview_windows()
                    .iter()
                    .any(|(_, w)| w.is_visible().unwrap_or(false))
                    || !crate::plugin::sidecar_sessions::list_all_sidecar_sessions().is_empty();
                if !has_consumer {
                    let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
                    let seen = *guard;
                    // 二次确认避免窗口在检查与加锁间隙刚显示导致漏唤醒
                    let still_idle = !app
                        .webview_windows()
                        .iter()
                        .any(|(_, w)| w.is_visible().unwrap_or(false))
                        && crate::plugin::sidecar_sessions::list_all_sidecar_sessions().is_empty();
                    if still_idle {
                        while *guard == seen {
                            guard = cvar.wait(guard).unwrap_or_else(|e| e.into_inner());
                        }
                    }
                    continue;
                }
                std::thread::sleep(std::time::Duration::from_millis(1000));
                let cur = get_fullscreen_state();
                if cur.fullscreen != last.fullscreen || cur.state != last.state {
                    last = cur.clone();
                    let payload = serde_json::json!({
                        "protocolVersion": 2,
                        "type": "lukit:fullscreen-changed",
                        "fullscreen": cur.fullscreen,
                        "state": cur.state,
                        "supported": cur.supported,
                    });
                    if let Some(main) = app.get_webview_window(crate::window::MAIN_WINDOW_LABEL) {
                        let _ = main.emit_to(main.label(), EVENT_FULLSCREEN_CHANGED, payload.clone());
                    }
                    for (label, win) in app.webview_windows() {
                        if label.starts_with(crate::window::PLUGIN_WIN_PREFIX) {
                            crate::window::dispatch_plugin_window_message(&win, &payload);
                        }
                    }
                    crate::plugin::sidecar_sessions::broadcast_host_event_to_sidecars(
                        None,
                        "fullscreen-changed",
                        serde_json::json!({
                            "fullscreen": cur.fullscreen,
                            "state": cur.state,
                            "supported": cur.supported,
                        }),
                    );
                }
            }
        });
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RectBox {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskbarRectInfo {
    pub supported: bool,
    pub found: bool,
    pub edge: String,
    pub auto_hide: bool,
    pub scale_factor: f64,
    pub bounds: Option<RectBox>,
    pub physical_bounds: Option<RectBox>,
    pub tray_notify_bounds: Option<RectBox>,
    pub physical_tray_notify_bounds: Option<RectBox>,
    pub suggested_overlay_bounds: Option<RectBox>,
}

/// 探测主任务栏与托盘通知区坐标（Windows 基于 Shell_TrayWnd / TrayNotifyWnd / SHAppBarMessage）
pub fn get_taskbar_rect() -> TaskbarRectInfo {
    #[cfg(target_os = "windows")]
    {
        use windows_sys::Win32::Foundation::RECT;
        use windows_sys::Win32::Graphics::Gdi::{
            GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTOPRIMARY,
        };
        use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
        use windows_sys::Win32::UI::Shell::{
            SHAppBarMessage, ABM_GETSTATE, ABS_AUTOHIDE, APPBARDATA,
        };
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            FindWindowExW, FindWindowW, GetWindowRect,
        };

        fn wide_null(s: &str) -> Vec<u16> {
            s.encode_utf16().chain(std::iter::once(0)).collect()
        }

        fn rect_to_box(r: &RECT) -> RectBox {
            RectBox {
                x: r.left,
                y: r.top,
                width: (r.right - r.left).max(0),
                height: (r.bottom - r.top).max(0),
            }
        }

        fn scale_box(b: &RectBox, scale: f64) -> RectBox {
            RectBox {
                x: (b.x as f64 / scale).round() as i32,
                y: (b.y as f64 / scale).round() as i32,
                width: (b.width as f64 / scale).round() as i32,
                height: (b.height as f64 / scale).round() as i32,
            }
        }

        let class_tray = wide_null("Shell_TrayWnd");
        let hwnd = unsafe { FindWindowW(class_tray.as_ptr(), std::ptr::null()) };
        if hwnd.is_null() {
            return TaskbarRectInfo {
                supported: true,
                found: false,
                edge: "bottom".into(),
                auto_hide: false,
                scale_factor: 1.0,
                bounds: None,
                physical_bounds: None,
                tray_notify_bounds: None,
                physical_tray_notify_bounds: None,
                suggested_overlay_bounds: None,
            };
        }

        let dpi = unsafe { GetDpiForWindow(hwnd) };
        let scale = if dpi > 0 { dpi as f64 / 96.0 } else { 1.0 };

        let mut tb_rect: RECT = unsafe { std::mem::zeroed() };
        let got_rect = unsafe { GetWindowRect(hwnd, &mut tb_rect) } != 0;
        let phys_tb = if got_rect {
            Some(rect_to_box(&tb_rect))
        } else {
            None
        };

        let mut mi: MONITORINFO = unsafe { std::mem::zeroed() };
        mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        let hmon = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTOPRIMARY) };
        let got_mon = !hmon.is_null() && unsafe { GetMonitorInfoW(hmon, &mut mi) } != 0;

        let edge = if let (Some(tb), true) = (&phys_tb, got_mon) {
            let mon_w = (mi.rcMonitor.right - mi.rcMonitor.left).max(1);
            let mon_h = (mi.rcMonitor.bottom - mi.rcMonitor.top).max(1);
            if tb.width >= tb.height {
                if tb.y <= mi.rcMonitor.top + mon_h / 4 {
                    "top"
                } else {
                    "bottom"
                }
            } else if tb.x <= mi.rcMonitor.left + mon_w / 4 {
                "left"
            } else {
                "right"
            }
        } else {
            "bottom"
        };

        let mut abd: APPBARDATA = unsafe { std::mem::zeroed() };
        abd.cbSize = std::mem::size_of::<APPBARDATA>() as u32;
        abd.hWnd = hwnd;
        let state_flags = unsafe { SHAppBarMessage(ABM_GETSTATE, &mut abd) };
        let auto_hide = (state_flags & (ABS_AUTOHIDE as usize)) != 0;

        let class_notify = wide_null("TrayNotifyWnd");
        let notify_hwnd = unsafe {
            FindWindowExW(
                hwnd,
                std::ptr::null_mut(),
                class_notify.as_ptr(),
                std::ptr::null(),
            )
        };
        let phys_notify = if !notify_hwnd.is_null() {
            let mut nr: RECT = unsafe { std::mem::zeroed() };
            if unsafe { GetWindowRect(notify_hwnd, &mut nr) } != 0 {
                Some(rect_to_box(&nr))
            } else {
                None
            }
        } else {
            None
        };

        let logical_tb = phys_tb.as_ref().map(|b| scale_box(b, scale));
        let logical_notify = phys_notify.as_ref().map(|b| scale_box(b, scale));

        let suggested_overlay = match (&logical_tb, &logical_notify) {
            (Some(tb), Some(notify)) if edge == "bottom" || edge == "top" => {
                let w = 180.min((notify.x - tb.x).max(96));
                let h = (tb.height - 6).clamp(24, 48);
                Some(RectBox {
                    x: (notify.x - w - 8).max(tb.x + 4),
                    y: tb.y + (tb.height - h) / 2,
                    width: w,
                    height: h,
                })
            }
            (Some(tb), Some(notify)) => {
                let w = (tb.width - 4).clamp(48, 120);
                let h = 48;
                Some(RectBox {
                    x: tb.x + (tb.width - w) / 2,
                    y: (notify.y - h - 8).max(tb.y + 4),
                    width: w,
                    height: h,
                })
            }
            (Some(tb), None) => Some(RectBox {
                x: tb.x + (tb.width - 180).max(0),
                y: tb.y + 4,
                width: 180.min(tb.width.max(24)),
                height: (tb.height - 8).clamp(24, 48),
            }),
            _ => None,
        };

        return TaskbarRectInfo {
            supported: true,
            found: true,
            edge: edge.to_string(),
            auto_hide,
            scale_factor: scale,
            bounds: logical_tb,
            physical_bounds: phys_tb,
            tray_notify_bounds: logical_notify,
            physical_tray_notify_bounds: phys_notify,
            suggested_overlay_bounds: suggested_overlay,
        };
    }

    #[cfg(not(target_os = "windows"))]
    {
        TaskbarRectInfo {
            supported: false,
            found: false,
            edge: "bottom".into(),
            auto_hide: false,
            scale_factor: 1.0,
            bounds: None,
            physical_bounds: None,
            tray_notify_bounds: None,
            physical_tray_notify_bounds: None,
            suggested_overlay_bounds: None,
        }
    }
}


#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskbarAppearanceInfo {
    pub supported: bool,
    /// 系统任务栏主题："dark" | "light"（对应 Windows SystemUsesLightTheme）
    pub taskbar_theme: String,
    /// 应用主题："dark" | "light"（对应 Windows AppsUseLightTheme）
    pub apps_theme: String,
    /// 是否开启任务栏/系统透明效果（EnableTransparency）
    pub transparency_enabled: bool,
    /// 是否在任务栏上显示强调色（ColorPrevalence）
    pub accent_on_taskbar: bool,
    /// 当前系统强调色（#RRGGBB）
    pub accent_color: Option<String>,
}

/// 读取当前 Windows 任务栏深浅色、透明开关与系统强调色（适配 Win10/Win11 混合主题）
pub fn get_taskbar_appearance() -> TaskbarAppearanceInfo {
    #[cfg(target_os = "windows")]
    {
        use windows_sys::Win32::System::Registry::{
            RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD,
        };

        fn wide_null(s: &str) -> Vec<u16> {
            s.encode_utf16().chain(std::iter::once(0)).collect()
        }

        fn read_hkcu_dword(subkey: &str, value_name: &str) -> Option<u32> {
            let sub = wide_null(subkey);
            let val = wide_null(value_name);
            let mut data: u32 = 0;
            let mut size: u32 = std::mem::size_of::<u32>() as u32;
            let status = unsafe {
                RegGetValueW(
                    HKEY_CURRENT_USER,
                    sub.as_ptr(),
                    val.as_ptr(),
                    RRF_RT_REG_DWORD,
                    std::ptr::null_mut(),
                    (&mut data as *mut u32).cast(),
                    &mut size,
                )
            };
            if status == 0 {
                Some(data)
            } else {
                None
            }
        }

        const PERSONALIZE: &str = r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize";
        const DWM_KEY: &str = r"Software\Microsoft\Windows\DWM";

        let sys_light = read_hkcu_dword(PERSONALIZE, "SystemUsesLightTheme").unwrap_or(0) != 0;
        let apps_light = read_hkcu_dword(PERSONALIZE, "AppsUseLightTheme").unwrap_or(0) != 0;
        let transparency = read_hkcu_dword(PERSONALIZE, "EnableTransparency").unwrap_or(1) != 0;
        let color_prevalence = read_hkcu_dword(PERSONALIZE, "ColorPrevalence").unwrap_or(0) != 0;

        let accent_color = read_hkcu_dword(DWM_KEY, "ColorizationColor").map(|argb| {
            let r = (argb >> 16) & 0xFF;
            let g = (argb >> 8) & 0xFF;
            let b = argb & 0xFF;
            format!("#{r:02X}{g:02X}{b:02X}")
        });

        return TaskbarAppearanceInfo {
            supported: true,
            taskbar_theme: if sys_light { "light" } else { "dark" }.to_string(),
            apps_theme: if apps_light { "light" } else { "dark" }.to_string(),
            transparency_enabled: transparency,
            accent_on_taskbar: color_prevalence,
            accent_color,
        };
    }

    #[cfg(not(target_os = "windows"))]
    {
        TaskbarAppearanceInfo {
            supported: false,
            taskbar_theme: "dark".to_string(),
            apps_theme: "dark".to_string(),
            transparency_enabled: true,
            accent_on_taskbar: false,
            accent_color: None,
        }
    }
}

pub const EVENT_DISPLAY_CHANGED: &str = "lukit://display-changed";
pub const EVENT_POWER_EVENT: &str = "lukit://power-event";

fn broadcast_system_event(app: &tauri::AppHandle, tauri_event: &str, payload: serde_json::Value) {
    use tauri::{Emitter, Manager};
    if let Some(main) = app.get_webview_window(crate::window::MAIN_WINDOW_LABEL) {
        let _ = main.emit_to(main.label(), tauri_event, payload.clone());
    }
    for (label, win) in app.webview_windows() {
        if label.starts_with(crate::window::PLUGIN_WIN_PREFIX) {
            crate::window::dispatch_plugin_window_message(&win, &payload);
        }
    }
    let sidecar_ev = match tauri_event {
        EVENT_POWER_EVENT => Some("power-event"),
        EVENT_DISPLAY_CHANGED => Some("display-changed"),
        _ => None,
    };
    if let Some(ev_name) = sidecar_ev {
        crate::plugin::sidecar_sessions::broadcast_host_event_to_sidecars(None, ev_name, payload);
    }
}

/// 启动 Windows 系统级消息监听线程（监听休眠/唤醒 WM_POWERBROADCAST、显示器/DPI/主题变化 WM_DISPLAYCHANGE & WM_SETTINGCHANGE）
pub fn start_system_event_watchers(app: tauri::AppHandle) {
    use std::sync::atomic::{AtomicBool, Ordering};

    static STARTED: AtomicBool = AtomicBool::new(false);
    if STARTED.swap(true, Ordering::AcqRel) {
        return;
    }

    #[cfg(target_os = "windows")]
    {
        use std::sync::OnceLock;
        use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
        use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            CreateWindowExW, DefWindowProcW, DispatchMessageW, GetMessageW, RegisterClassW,
            TranslateMessage, MSG, WM_DISPLAYCHANGE, WM_DPICHANGED, WM_POWERBROADCAST,
            WM_SETTINGCHANGE, WNDCLASSW,
        };

        const PBT_APMSUSPEND: usize = 0x0004;
        const PBT_APMRESUMESUSPEND: usize = 0x0007;
        const PBT_APMPOWERSTATUSCHANGE: usize = 0x000A;
        const PBT_APMRESUMEAUTOMATIC: usize = 0x0012;

        static WATCHER_APP: OnceLock<tauri::AppHandle> = OnceLock::new();
        let _ = WATCHER_APP.set(app);

        unsafe extern "system" fn wnd_proc(
            hwnd: HWND,
            msg: u32,
            wparam: WPARAM,
            lparam: LPARAM,
        ) -> LRESULT {
            if let Some(app_handle) = WATCHER_APP.get() {
                match msg {
                    WM_POWERBROADCAST => {
                        let ev_name = match wparam {
                            PBT_APMSUSPEND => Some("suspend"),
                            PBT_APMRESUMESUSPEND | PBT_APMRESUMEAUTOMATIC => Some("resume"),
                            PBT_APMPOWERSTATUSCHANGE => Some("power-status-change"),
                            _ => None,
                        };
                        if let Some(ev) = ev_name {
                            broadcast_system_event(
                                app_handle,
                                EVENT_POWER_EVENT,
                                serde_json::json!({
                                    "protocolVersion": 2,
                                    "type": "lukit:power-event",
                                    "event": ev,
                                }),
                            );
                        }
                    }
                    WM_DISPLAYCHANGE => {
                        broadcast_system_event(
                            app_handle,
                            EVENT_DISPLAY_CHANGED,
                            serde_json::json!({
                                "protocolVersion": 2,
                                "type": "lukit:display-changed",
                                "reason": "display-change",
                            }),
                        );
                    }
                    WM_DPICHANGED => {
                        broadcast_system_event(
                            app_handle,
                            EVENT_DISPLAY_CHANGED,
                            serde_json::json!({
                                "protocolVersion": 2,
                                "type": "lukit:display-changed",
                                "reason": "dpi-change",
                            }),
                        );
                    }
                    WM_SETTINGCHANGE => {
                        broadcast_system_event(
                            app_handle,
                            EVENT_DISPLAY_CHANGED,
                            serde_json::json!({
                                "protocolVersion": 2,
                                "type": "lukit:display-changed",
                                "reason": "setting-change",
                            }),
                        );
                    }
                    _ => {}
                }
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }

        let _ = std::thread::Builder::new()
            .name("lukit-system-events".into())
            .spawn(move || {
                let class_name: Vec<u16> = "LukitSystemEventWatcher\0".encode_utf16().collect();
                let hinstance = unsafe { GetModuleHandleW(std::ptr::null()) };
                let wc = WNDCLASSW {
                    style: 0,
                    lpfnWndProc: Some(wnd_proc),
                    cbClsExtra: 0,
                    cbWndExtra: 0,
                    hInstance: hinstance,
                    hIcon: std::ptr::null_mut(),
                    hCursor: std::ptr::null_mut(),
                    hbrBackground: std::ptr::null_mut(),
                    lpszMenuName: std::ptr::null(),
                    lpszClassName: class_name.as_ptr(),
                };
                unsafe {
                    RegisterClassW(&wc);
                    // 使用隐藏顶层窗口（而非 HWND_MESSAGE），以便接收系统顶层广播 WM_DISPLAYCHANGE / WM_POWERBROADCAST / WM_SETTINGCHANGE
                    let hwnd = CreateWindowExW(
                        0,
                        class_name.as_ptr(),
                        class_name.as_ptr(),
                        0,
                        0,
                        0,
                        0,
                        0,
                        std::ptr::null_mut(),
                        std::ptr::null_mut(),
                        hinstance,
                        std::ptr::null(),
                    );
                    if !hwnd.is_null() {
                        let mut msg: MSG = std::mem::zeroed();
                        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
                            TranslateMessage(&msg);
                            DispatchMessageW(&msg);
                        }
                    }
                }
            });
    }

    #[cfg(not(target_os = "windows"))]
    {
        let _ = app;
    }
}
