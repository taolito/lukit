use std::sync::atomic::Ordering;

use serde_json::json;
use tauri::{AppHandle, Emitter, Manager, PhysicalPosition, Position, Size, WebviewWindow};

use crate::error::{LukitError, LukitResult};
use super::focus::{
    is_window_foreground_or_owned,
    capture_external_foreground_window, dismiss_windows_start_menu_if_open, force_activate_window,
    mark_window_shown, set_main_window_pinned, spawn_main_foreground_watchdog,
};
use super::layout::find_cursor_monitor;
use super::{
    compute_adaptive_window_metrics, current_main_show_gen, current_main_window_metrics,
    elapsed_since_hidden_ms, mark_window_hidden, now_ms, update_main_window_metrics,
    EVENT_EXIT_PLUGIN, EVENT_HANDOFF_ATTACHMENT, EVENT_INDEX_UPDATED, EVENT_OPEN_PLUGIN,
    EVENT_OPEN_VIEW, EVENT_WINDOW_HIDDEN,
    EVENT_WINDOW_METRICS, EVENT_WINDOW_SHOWN, LAST_MAIN_LOGICAL_HEIGHT_BITS, LAST_TOGGLE_MS,
    MAIN_APP_HANDLE, MAIN_WINDOW_LABEL, TOGGLE_DEBOUNCE_MS,
};
#[cfg(target_os = "windows")]
use super::LAST_MAIN_RGN_PACKED;

/// 将主窗口按当前鼠标所在屏幕分辨率自适应调整外框尺寸，并将默认展开面板中心锚定在屏幕垂直 46% 视觉重心
pub fn position_on_cursor_monitor(window: &WebviewWindow) {
    let target_monitor = find_cursor_monitor(window);

    let Some(monitor) = target_monitor else {
        let _ = window.center();
        return;
    };

    let scale = monitor.scale_factor().max(0.5);
    let area = monitor.work_area();
    let mon_x = area.position.x;
    let mon_y = area.position.y;
    let mon_w = area.size.width as i32;
    let mon_h = area.size.height as i32;

    let work_w_logical = (area.size.width as f64) / scale;
    let work_h_logical = (area.size.height as f64) / scale;
    let metrics = compute_adaptive_window_metrics(work_w_logical, work_h_logical);
    let metrics_changed = update_main_window_metrics(metrics);

    let win_w = (metrics.width * scale).round() as i32;
    let max_h_phys = (metrics.max_height * scale).round() as i32;

    let x = mon_x + ((mon_w - win_w) / 2).max(0);
    // 将默认展开面板中心锚定在工作区垂直 46% 视觉重心（Optical Center），同时按最大高度留出 24px 底边安全留白
    let default_expanded_phys = (metrics.default_expanded_height * scale).round() as i32;
    let optical_center_y = ((mon_h as f64) * 0.46).round() as i32;
    let desired_offset = (optical_center_y - default_expanded_phys / 2).max(0);
    let bottom_margin = (24.0 * scale).round() as i32;
    let max_offset = (mon_h - max_h_phys - bottom_margin).max(0);
    let y = mon_y + desired_offset.min(max_offset);

    // 先移动到目标屏幕，再按目标屏幕真实物理像素设置尺寸，避免在旧屏 DPI 下用 LogicalSize 计算导致跨屏右侧截断
    let _ = window.set_position(Position::Physical(PhysicalPosition::new(x, y)));

    #[cfg(target_os = "windows")]
    {
        let needs_resize = match window.inner_size() {
            Ok(sz) => {
                (sz.width as i32 - win_w).abs() > 2 || (sz.height as i32 - max_h_phys).abs() > 2
            }
            Err(_) => true,
        };
        if needs_resize || metrics_changed {
            let _ = window.set_size(Size::Physical(tauri::PhysicalSize::new(
                win_w.max(100) as u32,
                max_h_phys.max(100) as u32,
            )));
            LAST_MAIN_RGN_PACKED.store(0, Ordering::Release);
        }
        let last_h = f64::from_bits(LAST_MAIN_LOGICAL_HEIGHT_BITS.load(Ordering::Acquire));
        apply_main_window_region_phys(window, last_h, win_w, max_h_phys, scale);
    }

    #[cfg(not(target_os = "windows"))]
    {
        if metrics_changed {
            let last_h = f64::from_bits(LAST_MAIN_LOGICAL_HEIGHT_BITS.load(Ordering::Acquire))
                .clamp(62.0, metrics.max_height);
            let _ = window.set_size(Size::Logical(tauri::LogicalSize::new(
                metrics.width,
                last_h,
            )));
        }
        reapply_main_window_region(window);
    }

    record_main_monitor_fingerprint(&monitor);
    let _ = window.emit_to(window.label(), EVENT_WINDOW_METRICS, metrics);
}

/// 动态更新主窗口可视/可点击高度：
/// - Windows：同屏内保持 HWND 与 WebView2 SwapChain 恒定为当前屏幕自适应最大尺寸，仅通过 SetWindowRgn 更新裁剪区域，
///   消除输入/删除时 1~2 帧的拉伸/压缩抽动，同时保证透明下方区域 100% 点击穿透；
/// - macOS/Linux：直接调整逻辑窗口高度。
#[cfg(target_os = "windows")]
fn apply_main_window_region_phys(
    window: &WebviewWindow,
    logical_height: f64,
    phys_w_hint: i32,
    max_phys_h_hint: i32,
    scale: f64,
) {
    use windows_sys::Win32::Foundation::RECT;
    use windows_sys::Win32::Graphics::Gdi::{CreateRectRgn, DeleteObject, SetWindowRgn};
    use windows_sys::Win32::UI::WindowsAndMessaging::GetWindowRect;

    let metrics = current_main_window_metrics();
    let clamped = logical_height.clamp(62.0, metrics.max_height);
    let safe_scale = if scale.is_finite() && scale > 0.0 { scale } else { 1.0 };

    let mut phys_w = phys_w_hint
        .max((metrics.width * safe_scale).ceil() as i32)
        .max(100);
    let mut max_phys_h = max_phys_h_hint
        .max((metrics.max_height * safe_scale).ceil() as i32)
        .max(100);

    if let Ok(raw_hwnd) = window.hwnd() {
        let hwnd = raw_hwnd.0 as windows_sys::Win32::Foundation::HWND;
        unsafe {
            // 读取实时 HWND 外框物理宽高，确保 SetWindowRgn 横向始终 100% 覆盖窗口宽度、绝不截断右侧
            let mut rect = RECT {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            };
            if GetWindowRect(hwnd, &mut rect) != 0 {
                let rw = rect.right - rect.left;
                let rh = rect.bottom - rect.top;
                if rw >= 100 {
                    phys_w = phys_w.max(rw);
                }
                if rh >= 100 {
                    max_phys_h = max_phys_h.max(rh);
                }
            }
            // 仅留 1px 透明防裁切余量，防止高分屏小数舍入裁切底部 1px 描边
            let target_h = if clamped >= metrics.max_height {
                max_phys_h
            } else {
                ((clamped + 1.0) * safe_scale).ceil() as i32
            }
            .clamp(1, max_phys_h);

            let packed = ((phys_w as u64) << 32) | (target_h as u64);
            if LAST_MAIN_RGN_PACKED.swap(packed, Ordering::AcqRel) == packed {
                return;
            }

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

pub fn set_main_window_visible_height(window: &WebviewWindow, logical_height: f64) {
    let metrics = current_main_window_metrics();
    let clamped = logical_height.clamp(62.0, metrics.max_height);
    LAST_MAIN_LOGICAL_HEIGHT_BITS.store(clamped.to_bits(), Ordering::Release);

    #[cfg(target_os = "windows")]
    {
        let scale = window.scale_factor().unwrap_or(1.0);
        let inner = window
            .inner_size()
            .ok()
            .filter(|sz| sz.width >= 100 && sz.height >= 100);
        let phys_w = inner
            .map(|sz| sz.width as i32)
            .unwrap_or_else(|| (metrics.width * scale).ceil() as i32);
        let max_phys_h = inner
            .map(|sz| sz.height as i32)
            .unwrap_or_else(|| (metrics.max_height * scale).ceil() as i32);
        apply_main_window_region_phys(window, clamped, phys_w, max_phys_h, scale);
    }

    #[cfg(not(target_os = "windows"))]
    {
        let _ = window.set_size(Size::Logical(tauri::LogicalSize::new(
            metrics.width,
            clamped,
        )));
    }
}

#[cfg(target_os = "windows")]
const BORDERLESS_SUBCLASS_ID: usize = 0x4C55_4B49; // "LUKI"

/// 通用无边框窗口非客户区剥离策略（适用于主窗口、全屏透明覆盖层及任意 decorations: false 独立窗口）
#[derive(Debug, Clone, Copy)]
pub struct BorderlessChromeOptions {
    /// 通过 DWMWA_BORDER_COLOR = DWMWA_COLOR_NONE 消除 Windows 11 1px 系统描边
    pub disable_dwm_border: bool,
    /// 通过 DWMWA_WINDOW_CORNER_PREFERENCE = DWMWCP_DONOTROUND 禁用系统圆角裁切（全屏遮罩与透明自定义圆角窗口必备）
    pub disable_rounded_corners: bool,
    /// 是否为进入系统任务栏的窗口：保留 WS_MINIMIZEBOX | WS_SYSMENU 与 WS_EX_APPWINDOW，
    /// 使点击任务栏图标可与正常桌面应用一致地最小化/还原，同时保持完全无边框无标题栏
    pub in_taskbar: bool,
}

impl Default for BorderlessChromeOptions {
    fn default() -> Self {
        Self {
            disable_dwm_border: true,
            disable_rounded_corners: true,
            in_taskbar: false,
        }
    }
}

impl BorderlessChromeOptions {
    pub fn for_window(disable_rounded_corners: bool) -> Self {
        Self {
            disable_dwm_border: true,
            disable_rounded_corners,
            in_taskbar: false,
        }
    }

    pub fn with_taskbar(mut self, in_taskbar: bool) -> Self {
        self.in_taskbar = in_taskbar;
        self
    }
}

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

#[cfg(target_os = "windows")]
const WIN32_TASKBAR_CHROME_STYLE_MASK: u32 = {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        WS_BORDER, WS_CAPTION, WS_DLGFRAME, WS_THICKFRAME,
    };
    WS_CAPTION | WS_THICKFRAME | WS_BORDER | WS_DLGFRAME
};

#[cfg(target_os = "windows")]
const WIN32_CHROME_EXSTYLE_MASK: u32 = {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        WS_EX_CLIENTEDGE, WS_EX_DLGMODALFRAME, WS_EX_STATICEDGE, WS_EX_WINDOWEDGE,
    };
    WS_EX_WINDOWEDGE | WS_EX_CLIENTEDGE | WS_EX_DLGMODALFRAME | WS_EX_STATICEDGE
};

/// Win32 子类化拦截器（必须安装于 HWND 所属主 UI 线程，跨线程调用 SetWindowSubclass 会静默失败）：
/// tao 在每次 show/hide/set_always_on_top/SetWindowPos 时会通过 WindowFlags::apply_diff 重新写入
/// WS_CAPTION | WS_SYSMENU | WS_EX_WINDOWEDGE 并触发非客户区重算，导致无边框/透明窗口出现标题栏与边框。
/// 本子类化在内核消息层永久拦截四处入口：
/// 1) WM_NCCALCSIZE：直接返回 0，将整个窗口矩形归为客户区，非客户区尺寸归零；
/// 2) WM_STYLECHANGING：实时剔除 GWL_STYLE 与 GWL_EXSTYLE 中重新注入的标题栏/边框样式位；
/// 3) WM_NCPAINT：直接返回 0，禁止任何非客户区 GDI 绘制；
/// 4) WM_NCACTIVATE：以 lParam = -1 转发给 tao 与 DefWindowProc，保留焦点事件同时彻底禁绘标题栏。
#[cfg(target_os = "windows")]
unsafe extern "system" fn borderless_chrome_guard_proc(
    hwnd: windows_sys::Win32::Foundation::HWND,
    umsg: u32,
    wparam: windows_sys::Win32::Foundation::WPARAM,
    lparam: windows_sys::Win32::Foundation::LPARAM,
    uidsubclass: usize,
    dwrefdata: usize,
) -> windows_sys::Win32::Foundation::LRESULT {
    use windows_sys::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GWL_EXSTYLE, GWL_STYLE, STYLESTRUCT, WM_NCACTIVATE, WM_NCCALCSIZE, WM_NCDESTROY,
        WM_NCPAINT, WM_STYLECHANGING, WS_CLIPCHILDREN, WS_CLIPSIBLINGS, WS_EX_APPWINDOW,
        WS_EX_TOOLWINDOW, WS_MINIMIZEBOX, WS_POPUP, WS_SYSMENU,
    };
    let in_taskbar = dwrefdata != 0;

    match umsg {
        WM_NCCALCSIZE => 0,
        WM_STYLECHANGING => {
            if lparam != 0 {
                let st = &mut *(lparam as *mut STYLESTRUCT);
                if wparam as i32 == GWL_STYLE {
                    if in_taskbar {
                        st.styleNew = (st.styleNew & !WIN32_TASKBAR_CHROME_STYLE_MASK)
                            | WS_POPUP
                            | WS_MINIMIZEBOX
                            | WS_SYSMENU
                            | WS_CLIPCHILDREN
                            | WS_CLIPSIBLINGS;
                    } else {
                        st.styleNew = (st.styleNew & !WIN32_CHROME_STYLE_MASK)
                            | WS_POPUP
                            | WS_CLIPCHILDREN
                            | WS_CLIPSIBLINGS;
                    }
                } else if wparam as i32 == GWL_EXSTYLE {
                    if in_taskbar {
                        st.styleNew = (st.styleNew & !(WIN32_CHROME_EXSTYLE_MASK | WS_EX_TOOLWINDOW))
                            | WS_EX_APPWINDOW;
                    } else {
                        st.styleNew &= !WIN32_CHROME_EXSTYLE_MASK;
                    }
                }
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

#[cfg(target_os = "windows")]
unsafe fn apply_borderless_chrome_on_ui_thread(
    hwnd: windows_sys::Win32::Foundation::HWND,
    options: BorderlessChromeOptions,
) {
    use windows_sys::Win32::Graphics::Dwm::{
        DwmSetWindowAttribute, DWMWA_BORDER_COLOR, DWMWA_COLOR_NONE,
        DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND,
    };
    use windows_sys::Win32::UI::Shell::SetWindowSubclass;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetWindowLongW, SetWindowLongW, SetWindowPos, GWL_EXSTYLE, GWL_STYLE, SWP_FRAMECHANGED,
        SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, WS_CLIPCHILDREN, WS_CLIPSIBLINGS,
        WS_EX_APPWINDOW, WS_EX_TOOLWINDOW, WS_MINIMIZEBOX, WS_POPUP, WS_SYSMENU,
    };

    // 必须在 HWND 所属 UI 线程调用 SetWindowSubclass，否则 Win32 ComCtl32 会静默返回 FALSE
    let _ = SetWindowSubclass(
        hwnd,
        Some(borderless_chrome_guard_proc),
        BORDERLESS_SUBCLASS_ID,
        usize::from(options.in_taskbar),
    );

    let style = GetWindowLongW(hwnd, GWL_STYLE) as u32;
    let next_style = if options.in_taskbar {
        (style & !WIN32_TASKBAR_CHROME_STYLE_MASK)
            | WS_POPUP
            | WS_MINIMIZEBOX
            | WS_SYSMENU
            | WS_CLIPCHILDREN
            | WS_CLIPSIBLINGS
    } else {
        (style & !WIN32_CHROME_STYLE_MASK) | WS_POPUP | WS_CLIPCHILDREN | WS_CLIPSIBLINGS
    };
    if next_style != style {
        SetWindowLongW(hwnd, GWL_STYLE, next_style as i32);
    }

    let ex_style = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
    let next_ex_style = if options.in_taskbar {
        (ex_style & !(WIN32_CHROME_EXSTYLE_MASK | WS_EX_TOOLWINDOW)) | WS_EX_APPWINDOW
    } else {
        ex_style & !WIN32_CHROME_EXSTYLE_MASK
    };
    if next_ex_style != ex_style {
        SetWindowLongW(hwnd, GWL_EXSTYLE, next_ex_style as i32);
    }

    // 注意：绝不设置 DWMWA_NCRENDERING_POLICY = DWMNCRP_DISABLED，
    // 因为禁用 DWM 非客户区渲染会强制 Windows 回退绘制经典 Basic 蓝灰边框并干扰透明合成。
    if options.disable_dwm_border {
        let color = DWMWA_COLOR_NONE;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_BORDER_COLOR as u32,
            &color as *const _ as *const _,
            std::mem::size_of_val(&color) as u32,
        );
    }

    if options.disable_rounded_corners {
        let corner = DWMWCP_DONOTROUND;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE as u32,
            &corner as *const _ as *const _,
            std::mem::size_of_val(&corner) as u32,
        );
    }

    // 主动触发一次 SWP_FRAMECHANGED，确保 WM_NCCALCSIZE => 0 立即生效并将非客户区尺寸归零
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

/// 线程安全地剥离 Windows 无边框窗口非客户区样式并安装持久化子类化保护：
/// 若当前在 Tokio 工作线程等后台线程中调用（例如 async 命令 window.open），
/// 自动同步切回 HWND 所属主 UI 线程执行，确保 SetWindowSubclass 100% 安装成功。
#[cfg(target_os = "windows")]
pub fn strip_windows_nonclient_chrome_with_options(
    window: &WebviewWindow,
    options: BorderlessChromeOptions,
) {
    use windows_sys::Win32::System::Threading::GetCurrentThreadId;
    use windows_sys::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId;

    if let Ok(raw_hwnd) = window.hwnd() {
        let hwnd_raw = raw_hwnd.0 as usize;
        let hwnd = hwnd_raw as windows_sys::Win32::Foundation::HWND;
        let owner_tid = unsafe { GetWindowThreadProcessId(hwnd, std::ptr::null_mut()) };
        let current_tid = unsafe { GetCurrentThreadId() };

        if owner_tid != 0 && owner_tid == current_tid {
            unsafe {
                apply_borderless_chrome_on_ui_thread(hwnd, options);
            }
        } else {
            let (tx, rx) = std::sync::mpsc::sync_channel::<()>(1);
            let app = window.app_handle().clone();
            if app
                .run_on_main_thread(move || {
                    let h = hwnd_raw as windows_sys::Win32::Foundation::HWND;
                    unsafe {
                        apply_borderless_chrome_on_ui_thread(h, options);
                    }
                    let _ = tx.send(());
                })
                .is_ok()
            {
                let _ = rx.recv_timeout(std::time::Duration::from_millis(500));
            }
        }
    }
}

#[cfg(not(target_os = "windows"))]
pub fn strip_windows_nonclient_chrome_with_options(
    _window: &WebviewWindow,
    _options: BorderlessChromeOptions,
) {
}

pub fn strip_windows_nonclient_chrome(window: &WebviewWindow) {
    strip_windows_nonclient_chrome_with_options(window, BorderlessChromeOptions::default());
}

/// 启动阶段（窗口尚未显示时）一次性剥离非客户区标题栏样式，并按当前屏幕分辨率初始化主窗口外框尺寸，
/// 随后同屏内仅用 SetWindowRgn 动态更新可视与可点击区域，避免运行期 set_size 拉伸抽动与失焦闪现系统标题栏
pub fn init_main_window_fixed_surface(window: &WebviewWindow) {
    let _ = MAIN_APP_HANDLE.set(window.app_handle().clone());
    strip_windows_nonclient_chrome(window);
    let metrics = if let Some(monitor) = find_cursor_monitor(window) {
        let scale = monitor.scale_factor().max(0.5);
        let area = monitor.work_area();
        compute_adaptive_window_metrics(
            (area.size.width as f64) / scale,
            (area.size.height as f64) / scale,
        )
    } else {
        current_main_window_metrics()
    };
    update_main_window_metrics(metrics);
    #[cfg(target_os = "windows")]
    {
        let _ = window.set_size(Size::Logical(tauri::LogicalSize::new(
            metrics.width,
            metrics.max_height,
        )));
    }
    reapply_main_window_region(window);
}

static LAST_MAIN_MONITOR_FP: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn compute_monitor_fingerprint(monitor: &tauri::Monitor) -> u64 {
    let pos = monitor.position();
    let sz = monitor.size();
    let scale = monitor.scale_factor().to_bits();
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for v in [
        pos.x as u64,
        pos.y as u64,
        sz.width as u64,
        sz.height as u64,
        scale,
    ] {
        h ^= v;
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h
}

fn record_main_monitor_fingerprint(monitor: &tauri::Monitor) {
    LAST_MAIN_MONITOR_FP.store(compute_monitor_fingerprint(monitor), Ordering::Release);
}

/// 按主窗口当前所在显示器（跨屏拖拽或 DPI 变更后）重新计算自适应尺寸、更新物理大小与 SetWindowRgn 并通知前端
pub fn sync_main_window_for_current_monitor(
    window: &WebviewWindow,
    scale_override: Option<f64>,
) {
    let monitor_opt = window
        .current_monitor()
        .ok()
        .flatten()
        .or_else(|| find_cursor_monitor(window));
    let Some(monitor) = monitor_opt else {
        reapply_main_window_region(window);
        return;
    };
    record_main_monitor_fingerprint(&monitor);

    let scale = scale_override
        .filter(|s| s.is_finite() && *s > 0.0)
        .unwrap_or_else(|| monitor.scale_factor().max(0.5));
    let area = monitor.work_area();
    let metrics = compute_adaptive_window_metrics(
        (area.size.width as f64) / scale,
        (area.size.height as f64) / scale,
    );
    let metrics_changed = update_main_window_metrics(metrics);
    let win_w = (metrics.width * scale).round().max(100.0) as i32;
    let max_h_phys = (metrics.max_height * scale).round().max(100.0) as i32;

    #[cfg(target_os = "windows")]
    {
        let needs_resize = match window.inner_size() {
            Ok(sz) => {
                (sz.width as i32 - win_w).abs() > 2 || (sz.height as i32 - max_h_phys).abs() > 2
            }
            Err(_) => true,
        };
        if needs_resize || metrics_changed {
            let _ = window.set_size(Size::Physical(tauri::PhysicalSize::new(
                win_w as u32,
                max_h_phys as u32,
            )));
        }
        LAST_MAIN_RGN_PACKED.store(0, Ordering::Release);
        let last_h = f64::from_bits(LAST_MAIN_LOGICAL_HEIGHT_BITS.load(Ordering::Acquire));
        apply_main_window_region_phys(window, last_h, win_w, max_h_phys, scale);
    }

    #[cfg(not(target_os = "windows"))]
    {
        if metrics_changed {
            let last_h = f64::from_bits(LAST_MAIN_LOGICAL_HEIGHT_BITS.load(Ordering::Acquire))
                .clamp(62.0, metrics.max_height);
            let _ = window.set_size(Size::Logical(tauri::LogicalSize::new(
                metrics.width,
                last_h,
            )));
        }
    }

    let _ = window.emit_to(window.label(), EVENT_WINDOW_METRICS, metrics);
}

/// 主窗口移动时检测是否跨屏（即便两屏 DPI 相同但分辨率不同也能及时扩宽窗口与裁剪区域）
pub fn on_main_window_moved(window: &WebviewWindow) {
    let Ok(Some(monitor)) = window.current_monitor() else {
        return;
    };
    let fp = compute_monitor_fingerprint(&monitor);
    let prev = LAST_MAIN_MONITOR_FP.load(Ordering::Acquire);
    if prev == 0 {
        LAST_MAIN_MONITOR_FP.store(fp, Ordering::Release);
        return;
    }
    if fp != prev {
        sync_main_window_for_current_monitor(window, None);
    }
}

/// 主窗口物理尺寸变化后立即同步 SetWindowRgn（防止 DPI 缩放或跨屏扩宽后右侧停留在旧屏窄裁剪区）
pub fn on_main_window_resized(window: &WebviewWindow, width: u32, height: u32) {
    if width < 100 || height < 100 {
        return;
    }
    #[cfg(target_os = "windows")]
    {
        LAST_MAIN_RGN_PACKED.store(0, Ordering::Release);
        let scale = window
            .current_monitor()
            .ok()
            .flatten()
            .map(|m| m.scale_factor())
            .or_else(|| window.scale_factor().ok())
            .unwrap_or(1.0);
        let last_h = f64::from_bits(LAST_MAIN_LOGICAL_HEIGHT_BITS.load(Ordering::Acquire));
        apply_main_window_region_phys(window, last_h, width as i32, height as i32, scale);
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (window, width, height);
    }
}

/// 主窗口 DPI 缩放变化时使用事件给出的最新 scale_factor 立即重算尺寸与裁剪区（避免读取旧 scale_factor）
pub fn on_main_window_scale_changed(window: &WebviewWindow, new_scale: f64) {
    strip_windows_nonclient_chrome(window);
    sync_main_window_for_current_monitor(window, Some(new_scale));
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
    let _ = window.emit_to(window.label(), EVENT_WINDOW_HIDDEN, ());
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
    let _ = window.emit_to(window.label(), EVENT_WINDOW_SHOWN, elapsed_ms);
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
    let _ = window.emit_to(window.label(), EVENT_OPEN_VIEW, view);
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
    let _ = window.emit_to(
        window.label(),
        EVENT_OPEN_PLUGIN,
        json!({
            "pluginId": plugin_id,
            "featureCode": feature_code,
            "route": route,
            "params": params,
        }),
    );
    position_on_cursor_monitor(&window);
    force_activate_window(&window);
    reapply_main_window_region(&window);
    spawn_main_foreground_watchdog(app, &window, expected_gen);
    Ok(())
}

/// 唤起主窗口并将跨插件动作接力负载（文本/图片/文件）投递给主窗口（可直达目标插件或在搜索框展示全部可承接插件）
pub fn emit_handoff_to_launcher(app: &AppHandle, payload: serde_json::Value) -> LukitResult<()> {
    let window = app
        .get_webview_window(MAIN_WINDOW_LABEL)
        .ok_or(LukitError::WindowNotFound)?;

    capture_external_foreground_window();
    dismiss_windows_start_menu_if_open();
    mark_window_shown();
    let expected_gen = current_main_show_gen();
    crate::memory::on_main_window_shown(&window);
    let _ = window.emit_to(window.label(), EVENT_HANDOFF_ATTACHMENT, payload);
    position_on_cursor_monitor(&window);
    force_activate_window(&window);
    reapply_main_window_region(&window);
    spawn_main_foreground_watchdog(app, &window, expected_gen);
    Ok(())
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

/// 退出主窗口当前停靠插件并隐藏主窗口（用于插件切换至独立窗口或主动隐藏主窗的场景，避免下次唤起误留在旧插件）
pub fn hide_launcher_and_exit_plugin(app: &AppHandle) -> LukitResult<()> {
    let window = app
        .get_webview_window(MAIN_WINDOW_LABEL)
        .ok_or(LukitError::WindowNotFound)?;

    let _ = window.emit_to(window.label(), EVENT_EXIT_PLUGIN, ());
    hide_window_and_schedule_trim(app, &window);
    Ok(())
}

pub fn emit_index_updated(app: &AppHandle, app_count: usize) {
    if let Some(window) = app.get_webview_window(MAIN_WINDOW_LABEL) {
        let _ = window.emit_to(window.label(), EVENT_INDEX_UPDATED, app_count);
    }
}
