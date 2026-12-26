#[cfg(target_os = "macos")]
use std::process::Command;

use std::path::Path;

use crate::window;

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(in crate::plugin::gateway) struct DesktopWindowInfo {
    pub hwnd: String,
    pub title: String,
    pub process_name: String,
    pub bounds: window::DisplayRect,
    pub z_index: usize,
    pub is_minimized: bool,
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(in crate::plugin::gateway) struct ElementRectInfo {
    pub hwnd: String,
    pub title: String,
    pub class_name: String,
    pub process_name: String,
    pub bounds: window::DisplayRect,
    pub window_bounds: window::DisplayRect,
    /// 探测来源："uia"（Windows UI Automation）或 "win32"（HWND 子控件回退）
    pub source: String,
}

#[cfg(target_os = "windows")]
pub(super) fn win_read_window_text(hwnd: windows_sys::Win32::Foundation::HWND) -> String {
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
pub(super) fn win_read_class_name(hwnd: windows_sys::Win32::Foundation::HWND) -> String {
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
pub(super) fn win_read_process_name(pid: u32) -> String {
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
pub(super) fn win_visible_rect(hwnd: windows_sys::Win32::Foundation::HWND) -> Option<window::DisplayRect> {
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
pub(in crate::plugin::gateway) fn list_desktop_windows(include_minimized: bool) -> Vec<DesktopWindowInfo> {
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
pub(super) fn win_is_cloaked(hwnd: windows_sys::Win32::Foundation::HWND) -> bool {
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
fn win_find_external_window_at(
    x: i32,
    y: i32,
    self_pid: u32,
) -> Option<(windows_sys::Win32::Foundation::HWND, u32)> {
    use windows_sys::Win32::Foundation::{HWND, LPARAM};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetWindowLongW, GetWindowThreadProcessId, IsIconic, IsWindowVisible,
        GWL_EXSTYLE, WS_EX_TOOLWINDOW,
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
        let ex_style = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
        if (ex_style & WS_EX_TOOLWINDOW) != 0 {
            return 1;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, &mut pid);
        if pid == 0 || pid == ctx.self_pid {
            return 1;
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
fn win_inspect_element_uia(
    x: i32,
    y: i32,
    self_pid: u32,
    fallback_root_hwnd: windows_sys::Win32::Foundation::HWND,
) -> Option<ElementRectInfo> {
    use windows::Win32::Foundation::{HWND as WinHwnd, POINT as WinPoint};
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER,
        COINIT_MULTITHREADED,
    };
    use windows::Win32::UI::Accessibility::{
        CUIAutomation, IUIAutomation, IUIAutomationElement,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetAncestor, GA_ROOT};

    struct ComGuard(bool);
    impl Drop for ComGuard {
        fn drop(&mut self) {
            if self.0 {
                unsafe { CoUninitialize() };
            }
        }
    }

    unsafe {
        let hr = CoInitializeEx(None, COINIT_MULTITHREADED);
        let _guard = ComGuard(hr.is_ok());

        let uia: IUIAutomation =
            CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).ok()?;
        let mut elem: IUIAutomationElement = uia.ElementFromPoint(WinPoint { x, y }).ok()?;
        let mut pid = elem
            .CurrentProcessId()
            .ok()
            .filter(|p| *p > 0)
            .map(|p| p as u32)
            .unwrap_or(0);

        // 若全屏截图遮罩处于前台导致 ElementFromPoint 命中 Lukit 自身进程，
        // 则按 Z-Order 穿透找到下方第一个外部窗口，并沿 UIA ControlViewWalker 向下定位最深层包含 (x, y) 的控件
        let mut resolved_root = fallback_root_hwnd;
        if pid == self_pid {
            let (ext_hwnd, ext_pid) = win_find_external_window_at(x, y, self_pid)?;
            resolved_root = ext_hwnd;
            pid = ext_pid;
            elem = uia.ElementFromHandle(WinHwnd(ext_hwnd as _)).ok()?;
            if let Ok(walker) = uia.ControlViewWalker() {
                for _ in 0..10 {
                    let Ok(mut child) = walker.GetFirstChildElement(&elem) else {
                        break;
                    };
                    let mut best_child: Option<(IUIAutomationElement, i64)> = None;
                    let mut scanned = 0usize;
                    loop {
                        if let Ok(r) = child.CurrentBoundingRectangle() {
                            let cw = r.right.saturating_sub(r.left);
                            let ch = r.bottom.saturating_sub(r.top);
                            if cw > 0
                                && ch > 0
                                && x >= r.left
                                && x < r.right
                                && y >= r.top
                                && y < r.bottom
                            {
                                let area = (cw as i64) * (ch as i64);
                                if best_child.as_ref().map(|(_, a)| area < *a).unwrap_or(true) {
                                    best_child = Some((child.clone(), area));
                                }
                            }
                        }
                        scanned += 1;
                        if scanned >= 96 {
                            break;
                        }
                        match walker.GetNextSiblingElement(&child) {
                            Ok(next) => child = next,
                            Err(_) => break,
                        }
                    }
                    if let Some((next_elem, _)) = best_child {
                        elem = next_elem;
                    } else {
                        break;
                    }
                }
            }
        }

        let rect = elem.CurrentBoundingRectangle().ok()?;
        let ew = rect.right.saturating_sub(rect.left);
        let eh = rect.bottom.saturating_sub(rect.top);
        if ew <= 0 || eh <= 0 {
            return None;
        }

        let native_hwnd = elem
            .CurrentNativeWindowHandle()
            .ok()
            .map(|h| h.0 as windows_sys::Win32::Foundation::HWND)
            .filter(|h| !h.is_null());
        let root_hwnd = if let Some(nh) = native_hwnd {
            let root = GetAncestor(nh, GA_ROOT);
            if root.is_null() { nh } else { root }
        } else {
            resolved_root
        };

        let bounds = window::DisplayRect {
            x: rect.left,
            y: rect.top,
            width: ew as u32,
            height: eh as u32,
        };
        let window_bounds = if !root_hwnd.is_null() {
            win_visible_rect(root_hwnd).unwrap_or(bounds)
        } else {
            bounds
        };

        let mut title = elem
            .CurrentName()
            .ok()
            .map(|s| s.to_string())
            .unwrap_or_default();
        if title.is_empty() && !root_hwnd.is_null() {
            title = win_read_window_text(root_hwnd);
        }
        let class_name = elem
            .CurrentClassName()
            .ok()
            .map(|s| s.to_string())
            .unwrap_or_default();
        let hwnd_val = native_hwnd.unwrap_or(root_hwnd);

        Some(ElementRectInfo {
            hwnd: format!("0x{:x}", hwnd_val as usize),
            title,
            class_name,
            process_name: win_read_process_name(pid),
            bounds,
            window_bounds,
            source: "uia".to_string(),
        })
    }
}

/// 探测指定物理屏幕坐标下的最深层可见 UI 元素与所属顶层窗口矩形（Windows 优先 UI Automation 且自动穿透 Lukit 自身遮罩，回退 Win32 子控件）
pub(in crate::plugin::gateway) fn inspect_element_at(x: i32, y: i32) -> Option<ElementRectInfo> {
    #[cfg(target_os = "windows")]
    {
        use windows_sys::Win32::Foundation::{POINT, RECT};
        use windows_sys::Win32::Graphics::Gdi::ScreenToClient;
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            GetAncestor, GetWindowRect, GetWindowThreadProcessId, RealChildWindowFromPoint,
            WindowFromPoint, GA_ROOT,
        };

        unsafe {
            let self_pid = std::process::id();
            let pt = POINT { x, y };
            let mut target = WindowFromPoint(pt);
            let mut root_hwnd = if target.is_null() {
                std::ptr::null_mut()
            } else {
                let root = GetAncestor(target, GA_ROOT);
                if root.is_null() { target } else { root }
            };

            if !root_hwnd.is_null() {
                let mut hit_pid = 0u32;
                GetWindowThreadProcessId(root_hwnd, &mut hit_pid);
                if hit_pid == self_pid {
                    if let Some((ext_hwnd, _)) = win_find_external_window_at(x, y, self_pid) {
                        target = ext_hwnd;
                        root_hwnd = ext_hwnd;
                    } else {
                        target = std::ptr::null_mut();
                        root_hwnd = std::ptr::null_mut();
                    }
                }
            }

            // 优先尝试 Windows UI Automation（支持 Chrome/Edge/Electron/VS Code/WebView2/WPF/UWP 元素级吸附，并自动穿透自身遮罩）
            if let Some(uia_info) = win_inspect_element_uia(x, y, self_pid, root_hwnd) {
                return Some(uia_info);
            }

            if target.is_null() {
                return None;
            }

            // 回退至 Win32 向下探测最深层子控件
            for _ in 0..8 {
                let mut client_pt = pt;
                if ScreenToClient(target, &mut client_pt) == 0 {
                    break;
                }
                let child = RealChildWindowFromPoint(target, client_pt);
                if child.is_null() || child == target {
                    break;
                }
                target = child;
            }

            let mut elem_rect: RECT = std::mem::zeroed();
            if GetWindowRect(target, &mut elem_rect) == 0 {
                return None;
            }
            let ew = elem_rect.right.saturating_sub(elem_rect.left);
            let eh = elem_rect.bottom.saturating_sub(elem_rect.top);
            if ew <= 0 || eh <= 0 {
                return None;
            }
            let bounds = window::DisplayRect {
                x: elem_rect.left,
                y: elem_rect.top,
                width: ew as u32,
                height: eh as u32,
            };
            let window_bounds = win_visible_rect(root_hwnd).unwrap_or(bounds);
            let mut pid = 0u32;
            GetWindowThreadProcessId(root_hwnd, &mut pid);
            let mut title = win_read_window_text(target);
            if title.is_empty() {
                title = win_read_window_text(root_hwnd);
            }
            return Some(ElementRectInfo {
                hwnd: format!("0x{:x}", target as usize),
                title,
                class_name: win_read_class_name(target),
                process_name: win_read_process_name(pid),
                bounds,
                window_bounds,
                source: "win32".to_string(),
            });
        }
    }

    #[cfg(not(target_os = "windows"))]
    {
        let _ = (x, y);
        None
    }
}
