#[cfg(target_os = "windows")]
use std::path::Path;

#[cfg(target_os = "windows")]
use crate::window;

use super::types::DesktopWindowInfo;

#[cfg(target_os = "windows")]
pub(in crate::plugin::gateway::system_io) fn win_read_window_text(
    hwnd: windows_sys::Win32::Foundation::HWND,
) -> String {
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetWindowTextLengthW, GetWindowTextW};
    unsafe {
        let len = GetWindowTextLengthW(hwnd);
        if len <= 0 {
            return String::new();
        }
        let mut buf = vec![0u16; (len as usize) + 1];
        let copied = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
        if copied <= 0 {
            return String::new();
        }
        String::from_utf16_lossy(&buf[..copied as usize]).trim().to_string()
    }
}

#[cfg(target_os = "windows")]
pub(in crate::plugin::gateway::system_io) fn win_read_class_name(
    hwnd: windows_sys::Win32::Foundation::HWND,
) -> String {
    use windows_sys::Win32::UI::WindowsAndMessaging::GetClassNameW;
    unsafe {
        let mut buf = [0u16; 256];
        let copied = GetClassNameW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
        if copied <= 0 {
            return String::new();
        }
        String::from_utf16_lossy(&buf[..copied as usize]).trim().to_string()
    }
}

#[cfg(target_os = "windows")]
pub(in crate::plugin::gateway::system_io) fn win_read_process_name(pid: u32) -> String {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    if pid == 0 {
        return String::new();
    }
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            return String::new();
        }
        let mut buf = [0u16; 512];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(handle, 0, buf.as_mut_ptr(), &mut len);
        CloseHandle(handle);
        if ok == 0 || len == 0 {
            return String::new();
        }
        let full = String::from_utf16_lossy(&buf[..len as usize]);
        Path::new(&full)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("")
            .to_string()
    }
}

#[cfg(target_os = "windows")]
pub(in crate::plugin::gateway::system_io) fn win_visible_rect(
    hwnd: windows_sys::Win32::Foundation::HWND,
) -> Option<window::DisplayRect> {
    use windows_sys::Win32::Foundation::RECT;
    use windows_sys::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_EXTENDED_FRAME_BOUNDS};
    use windows_sys::Win32::UI::WindowsAndMessaging::GetWindowRect;
    unsafe {
        let mut rect: RECT = std::mem::zeroed();
        let hr = DwmGetWindowAttribute(
            hwnd,
            DWMWA_EXTENDED_FRAME_BOUNDS as u32,
            &mut rect as *mut RECT as *mut _,
            std::mem::size_of::<RECT>() as u32,
        );
        if hr != 0 && GetWindowRect(hwnd, &mut rect) == 0 {
            return None;
        }
        let w = rect.right.saturating_sub(rect.left);
        let h = rect.bottom.saturating_sub(rect.top);
        if w <= 0 || h <= 0 {
            return None;
        }
        Some(window::DisplayRect {
            x: rect.left,
            y: rect.top,
            width: w as u32,
            height: h as u32,
        })
    }
}

/// 按 Z-order 枚举当前桌面可见顶层窗口（自动过滤 Lukit 自身与 UWP 隐身窗口），供截图智能窗口吸附使用
pub(in crate::plugin::gateway) fn list_desktop_windows(
    include_minimized: bool,
) -> Vec<DesktopWindowInfo> {
    #[cfg(target_os = "windows")]
    {
        use windows_sys::Win32::Foundation::{BOOL, HWND, LPARAM};
        use windows_sys::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            EnumWindows, GetWindowLongW, GetWindowThreadProcessId, IsIconic, IsWindowVisible,
            GWL_EXSTYLE, WS_EX_TOOLWINDOW,
        };

        struct EnumCtx {
            self_pid: u32,
            include_minimized: bool,
            items: Vec<DesktopWindowInfo>,
        }

        unsafe extern "system" fn enum_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
            let ctx = &mut *(lparam as *mut EnumCtx);
            if IsWindowVisible(hwnd) == 0 {
                return 1;
            }
            let mut pid = 0u32;
            GetWindowThreadProcessId(hwnd, &mut pid);
            if pid == ctx.self_pid {
                return 1;
            }
            let ex_style = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
            if (ex_style & WS_EX_TOOLWINDOW) != 0 {
                return 1;
            }
            let is_minimized = IsIconic(hwnd) != 0;
            if is_minimized && !ctx.include_minimized {
                return 1;
            }
            let mut cloaked: u32 = 0;
            let _ = DwmGetWindowAttribute(
                hwnd,
                DWMWA_CLOAKED as u32,
                &mut cloaked as *mut u32 as *mut _,
                std::mem::size_of::<u32>() as u32,
            );
            if cloaked != 0 {
                return 1;
            }
            let Some(bounds) = win_visible_rect(hwnd) else {
                return 1;
            };
            if bounds.width < 8 || bounds.height < 8 {
                return 1;
            }
            let title = win_read_window_text(hwnd);
            if title.is_empty() {
                return 1;
            }
            let z_index = ctx.items.len();
            ctx.items.push(DesktopWindowInfo {
                hwnd: format!("0x{:x}", hwnd as usize),
                title,
                process_name: win_read_process_name(pid),
                bounds,
                z_index,
                is_minimized,
            });
            1
        }

        let mut ctx = EnumCtx {
            self_pid: std::process::id(),
            include_minimized,
            items: Vec::with_capacity(32),
        };
        unsafe {
            EnumWindows(Some(enum_proc), &mut ctx as *mut EnumCtx as LPARAM);
        }
        return ctx.items;
    }

    #[cfg(not(target_os = "windows"))]
    {
        let _ = include_minimized;
        Vec::new()
    }
}

#[cfg(target_os = "windows")]
pub(in crate::plugin::gateway::system_io) fn win_is_cloaked(
    hwnd: windows_sys::Win32::Foundation::HWND,
) -> bool {
    use windows_sys::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
    let mut cloaked: u32 = 0;
    unsafe {
        let _ = DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED as u32,
            &mut cloaked as *mut u32 as *mut _,
            std::mem::size_of::<u32>() as u32,
        );
    }
    cloaked != 0
}

#[cfg(target_os = "windows")]
pub(in crate::plugin::gateway::system_io) fn win_dpi_ratio_for_hwnd(
    hwnd: windows_sys::Win32::Foundation::HWND,
) -> Option<f64> {
    use windows_sys::Win32::Foundation::POINT;
    use windows_sys::Win32::Graphics::Gdi::{
        MonitorFromPoint, MonitorFromWindow, MONITOR_DEFAULTTONEAREST, MONITOR_DEFAULTTOPRIMARY,
    };
    use windows_sys::Win32::UI::HiDpi::{GetDpiForMonitor, GetDpiForWindow, MDT_EFFECTIVE_DPI};

    unsafe {
        let primary_mon = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
        let mut p_dpi_x = 0u32;
        let mut p_dpi_y = 0u32;
        if primary_mon.is_null()
            || GetDpiForMonitor(primary_mon, MDT_EFFECTIVE_DPI, &mut p_dpi_x, &mut p_dpi_y) != 0
            || p_dpi_x == 0
        {
            return None;
        }

        let mut w_dpi_x = 0u32;
        let mut w_dpi_y = 0u32;
        let win_mon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        if win_mon.is_null()
            || GetDpiForMonitor(win_mon, MDT_EFFECTIVE_DPI, &mut w_dpi_x, &mut w_dpi_y) != 0
            || w_dpi_x == 0
        {
            w_dpi_x = GetDpiForWindow(hwnd);
        }
        if w_dpi_x == 0 || w_dpi_x == p_dpi_x {
            return None;
        }
        Some(p_dpi_x as f64 / w_dpi_x as f64)
    }
}

#[cfg(target_os = "windows")]
pub(super) fn win_find_external_window_at(
    x: i32,
    y: i32,
    self_pid: u32,
) -> Option<(windows_sys::Win32::Foundation::HWND, u32)> {
    use windows_sys::Win32::Foundation::{HWND, LPARAM};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetWindowLongW, GetWindowTextLengthW, GetWindowThreadProcessId, IsIconic,
        IsWindowVisible, GWL_EXSTYLE, WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT,
    };

    struct FindCtx {
        x: i32,
        y: i32,
        self_pid: u32,
        found: Option<(HWND, u32)>,
    }

    unsafe extern "system" fn enum_proc(hwnd: HWND, lparam: LPARAM) -> i32 {
        let ctx = &mut *(lparam as *mut FindCtx);
        if IsWindowVisible(hwnd) == 0 || IsIconic(hwnd) != 0 || win_is_cloaked(hwnd) {
            return 1;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, &mut pid);
        if pid == 0 || pid == ctx.self_pid {
            return 1;
        }
        let cls = win_read_class_name(hwnd);
        if cls == "Progman" || cls == "WorkerW" {
            return 1;
        }
        let is_taskbar = cls == "Shell_TrayWnd" || cls == "Shell_SecondaryTrayWnd";
        let ex_style = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
        if !is_taskbar {
            if (ex_style & (WS_EX_TOOLWINDOW | WS_EX_TRANSPARENT)) != 0 {
                return 1;
            }
            if GetWindowTextLengthW(hwnd) <= 0 {
                return 1;
            }
        }
        if let Some(r) = win_visible_rect(hwnd) {
            if ctx.x >= r.x
                && ctx.x < r.x.saturating_add(r.width as i32)
                && ctx.y >= r.y
                && ctx.y < r.y.saturating_add(r.height as i32)
            {
                ctx.found = Some((hwnd, pid));
                return 0;
            }
        }
        1
    }

    let mut ctx = FindCtx {
        x,
        y,
        self_pid,
        found: None,
    };
    unsafe {
        EnumWindows(Some(enum_proc), &mut ctx as *mut FindCtx as LPARAM);
    }
    ctx.found
}

#[cfg(target_os = "windows")]
fn win_is_empty_compositor_class(class_name: &str) -> bool {
    matches!(
        class_name,
        "Intermediate D3D Window"
            | "DirectCompositionChildWindow"
            | "D3DProxyWindow"
            | "MMUIRenderSubWindowHW"
    )
}

/// 在已命中的外部顶层窗口下，收集所有包含 `(x, y)` 的可见子 HWND（排除无 UIA 子树的合成/D3D 壳层），
/// 按面积升序排列，便于直接从 `Chrome_RenderWidgetHostHWND` 等真实内容子窗口切入 UIA 树。
#[cfg(target_os = "windows")]
pub(super) fn win_find_candidate_child_hwnds_at(
    root_hwnd: windows_sys::Win32::Foundation::HWND,
    x: i32,
    y: i32,
) -> Vec<windows_sys::Win32::Foundation::HWND> {
    use windows_sys::Win32::Foundation::{BOOL, HWND, LPARAM, RECT};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumChildWindows, GetWindowRect, IsWindowVisible,
    };

    struct ChildFindCtx {
        x: i32,
        y: i32,
        items: Vec<(HWND, i64)>,
    }

    unsafe extern "system" fn enum_child_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let ctx = &mut *(lparam as *mut ChildFindCtx);
        if IsWindowVisible(hwnd) == 0 {
            return 1;
        }
        let mut rect: RECT = std::mem::zeroed();
        if GetWindowRect(hwnd, &mut rect) == 0 {
            return 1;
        }
        let cw = rect.right.saturating_sub(rect.left);
        let ch = rect.bottom.saturating_sub(rect.top);
        if cw < 8 || ch < 8 {
            return 1;
        }
        if ctx.x < rect.left || ctx.x >= rect.right || ctx.y < rect.top || ctx.y >= rect.bottom {
            return 1;
        }
        let cls = win_read_class_name(hwnd);
        if win_is_empty_compositor_class(&cls) {
            return 1;
        }
        let area = (cw as i64).saturating_mul(ch as i64);
        ctx.items.push((hwnd, area));
        1
    }

    let mut ctx = ChildFindCtx {
        x,
        y,
        items: Vec::with_capacity(8),
    };
    unsafe {
        EnumChildWindows(
            root_hwnd,
            Some(enum_child_proc),
            &mut ctx as *mut ChildFindCtx as LPARAM,
        );
    }
    ctx.items.sort_by_key(|(_, area)| *area);
    ctx.items.into_iter().map(|(h, _)| h).take(4).collect()
}
