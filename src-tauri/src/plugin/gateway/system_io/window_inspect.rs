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

/// `screen.inspectElementAt` 可选扩展参数（向后兼容：未传时保持轻量单元素探测）
#[derive(Debug, Clone, Default, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(in crate::plugin::gateway) struct InspectElementOptions {
    /// 是否顺带返回命中元素的可见祖先链矩形（自底向上）
    #[serde(default)]
    pub include_ancestors: bool,
    /// 是否顺带返回同父级（或最近列表容器）可见兄弟节点矩形
    #[serde(default)]
    pub include_siblings: bool,
    /// 最大祖先返回数量（默认 24，上限 64）
    #[serde(default)]
    pub max_ancestors: Option<usize>,
    /// 最大兄弟返回数量（默认 48，上限 128）
    #[serde(default)]
    pub max_siblings: Option<usize>,
    /// 穿透自身遮罩向下钻取最大深度（默认 24，上限 64）
    #[serde(default)]
    pub max_depth: Option<usize>,
    /// 单次 UIA 扩展采集时间预算（毫秒，默认 35，上限 150）
    #[serde(default)]
    pub time_budget_ms: Option<u64>,
}

impl InspectElementOptions {
    pub(crate) fn resolved_max_ancestors(&self) -> usize {
        self.max_ancestors.unwrap_or(24).clamp(1, 64)
    }
    pub(crate) fn resolved_max_siblings(&self) -> usize {
        self.max_siblings.unwrap_or(48).clamp(1, 128)
    }
    pub(crate) fn resolved_max_depth(&self) -> usize {
        self.max_depth.unwrap_or(24).clamp(4, 64)
    }
    pub(crate) fn resolved_time_budget_ms(&self) -> u64 {
        self.time_budget_ms.unwrap_or(35).clamp(5, 150)
    }
}

/// 祖先链或同级兄弟元素的轻量候选矩形
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(in crate::plugin::gateway) struct ElementCandidateRect {
    pub bounds: window::DisplayRect,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub control_type_id: Option<i32>,
    /// 相对命中元素的层级偏移：祖先为 -1/-2/...；兄弟为 0（同父级）或 -1/-2（自动上溯至最近多子项容器）
    pub depth_offset: i32,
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
    /// 可选：从命中元素向上追溯的可见祖先链矩形（仅 includeAncestors=true 时返回）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ancestors: Option<Vec<ElementCandidateRect>>,
    /// 可选：同父级（或最近多子项容器）的可见兄弟节点矩形（仅 includeSiblings=true 时返回）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub siblings: Option<Vec<ElementCandidateRect>>,
}

/// 将矩形裁剪到指定可见视口内；无交集或零面积返回 None
pub(in crate::plugin::gateway) fn clip_rect_to_viewport(
    rect: window::DisplayRect,
    viewport: window::DisplayRect,
) -> Option<window::DisplayRect> {
    let r_right = rect.x.saturating_add(rect.width as i32);
    let r_bottom = rect.y.saturating_add(rect.height as i32);
    let v_right = viewport.x.saturating_add(viewport.width as i32);
    let v_bottom = viewport.y.saturating_add(viewport.height as i32);

    let left = rect.x.max(viewport.x);
    let top = rect.y.max(viewport.y);
    let right = r_right.min(v_right);
    let bottom = r_bottom.min(v_bottom);

    let w = right.saturating_sub(left);
    let h = bottom.saturating_sub(top);
    if w <= 0 || h <= 0 {
        return None;
    }
    Some(window::DisplayRect {
        x: left,
        y: top,
        width: w as u32,
        height: h as u32,
    })
}

/// 去重候选矩形（跳过零面积、与主命中框重合以及重复坐标的节点），保持原始顺序
pub(in crate::plugin::gateway) fn dedup_candidate_rects(
    items: Vec<ElementCandidateRect>,
    exclude_bounds: Option<window::DisplayRect>,
    limit: usize,
) -> Vec<ElementCandidateRect> {
    let mut out = Vec::with_capacity(items.len().min(limit));
    let mut seen: std::collections::HashSet<(i32, i32, u32, u32)> =
        std::collections::HashSet::with_capacity(items.len().min(limit) + 1);
    if let Some(ex) = exclude_bounds {
        seen.insert((ex.x, ex.y, ex.width, ex.height));
    }
    for item in items {
        if out.len() >= limit {
            break;
        }
        let b = item.bounds;
        if b.width == 0 || b.height == 0 {
            continue;
        }
        if seen.insert((b.x, b.y, b.width, b.height)) {
            out.push(item);
        }
    }
    out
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
    opts: &InspectElementOptions,
) -> Option<ElementRectInfo> {
    use std::time::{Duration, Instant};
    use windows::Win32::Foundation::{HWND as WinHwnd, POINT as WinPoint};
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER,
        COINIT_MULTITHREADED,
    };
    use windows::Win32::UI::Accessibility::{
        CUIAutomation, IUIAutomation, IUIAutomationCacheRequest, IUIAutomationElement, TreeScope,
        TreeScope_Children, TreeScope_Element, UIA_BoundingRectanglePropertyId,
        UIA_ControlTypePropertyId, UIA_IsOffscreenPropertyId, UIA_ProcessIdPropertyId,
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

    let deadline = Instant::now() + Duration::from_millis(opts.resolved_time_budget_ms());
    let max_depth = opts.resolved_max_depth();
    let max_ancestors = opts.resolved_max_ancestors();
    let max_siblings = opts.resolved_max_siblings();

    unsafe {
        let hr = CoInitializeEx(None, COINIT_MULTITHREADED);
        let _guard = ComGuard(hr.is_ok());

        let uia: IUIAutomation =
            CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).ok()?;

        // 批量缓存请求（Element + Direct Children），将每层子节点遍历压缩为单次跨进程 COM 往返
        let children_cache_req: Option<IUIAutomationCacheRequest> = (|| {
            let req = uia.CreateCacheRequest().ok()?;
            req.AddProperty(UIA_BoundingRectanglePropertyId).ok()?;
            req.AddProperty(UIA_ControlTypePropertyId).ok()?;
            req.AddProperty(UIA_IsOffscreenPropertyId).ok()?;
            req.SetTreeScope(TreeScope(TreeScope_Element.0 | TreeScope_Children.0))
                .ok()?;
            if let Ok(cond) = uia.ControlViewCondition() {
                let _ = req.SetTreeFilter(&cond);
            }
            Some(req)
        })();

        let elem_cache_req: Option<IUIAutomationCacheRequest> = (|| {
            let req = uia.CreateCacheRequest().ok()?;
            req.AddProperty(UIA_BoundingRectanglePropertyId).ok()?;
            req.AddProperty(UIA_ControlTypePropertyId).ok()?;
            req.AddProperty(UIA_IsOffscreenPropertyId).ok()?;
            req.AddProperty(UIA_ProcessIdPropertyId).ok()?;
            req.SetTreeScope(TreeScope_Element).ok()?;
            Some(req)
        })();

        let mut elem: IUIAutomationElement = uia.ElementFromPoint(WinPoint { x, y }).ok()?;
        let mut pid = elem
            .CurrentProcessId()
            .ok()
            .filter(|p| *p > 0)
            .map(|p| p as u32)
            .unwrap_or(0);

        // 若全屏截图遮罩处于前台导致 ElementFromPoint 命中 Lukit 自身进程，
        // 则按 Z-Order 穿透找到下方第一个外部窗口，并沿 UIA 批量 CacheRequest 向下定位最深层包含 (x, y) 的控件
        let mut resolved_root = fallback_root_hwnd;
        if pid == self_pid {
            let (ext_hwnd, ext_pid) = win_find_external_window_at(x, y, self_pid)?;
            resolved_root = ext_hwnd;
            pid = ext_pid;
            elem = uia.ElementFromHandle(WinHwnd(ext_hwnd as _)).ok()?;

            if let Some(ref creq) = children_cache_req {
                for _ in 0..max_depth {
                    if Instant::now() >= deadline {
                        break;
                    }
                    let Ok(cached_parent) = elem.BuildUpdatedCache(creq) else {
                        break;
                    };
                    let Ok(children) = cached_parent.GetCachedChildren() else {
                        break;
                    };
                    let count = children.Length().unwrap_or(0).max(0) as usize;
                    let mut best_child: Option<(IUIAutomationElement, i64)> = None;
                    for i in 0..count.min(192) {
                        let Ok(child) = children.GetElement(i as i32) else {
                            continue;
                        };
                        if child
                            .CachedIsOffscreen()
                            .map(|b| b.as_bool())
                            .unwrap_or(false)
                        {
                            continue;
                        }
                        if let Ok(r) = child.CachedBoundingRectangle() {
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
                                    best_child = Some((child, area));
                                }
                            }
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

        // 按需采集祖先链与同父级（或最近多子项容器）可见兄弟矩形，受 time_budget_ms 严格保护
        let mut ancestors_out: Option<Vec<ElementCandidateRect>> = None;
        let mut siblings_out: Option<Vec<ElementCandidateRect>> = None;

        if (opts.include_ancestors || opts.include_siblings) && Instant::now() < deadline {
            if let (Ok(walker), Some(ref ereq)) = (uia.ControlViewWalker(), &elem_cache_req) {
                let mut raw_ancestors: Vec<ElementCandidateRect> = Vec::new();
                let mut parent_handles: Vec<(IUIAutomationElement, i32)> = Vec::new();
                let mut cur = elem.clone();
                let walk_limit = if opts.include_ancestors {
                    max_ancestors
                } else {
                    3
                };

                for step in 1..=walk_limit {
                    if Instant::now() >= deadline {
                        break;
                    }
                    let Ok(parent) = walker.GetParentElementBuildCache(&cur, ereq) else {
                        break;
                    };
                    let parent_pid = parent
                        .CachedProcessId()
                        .ok()
                        .filter(|p| *p > 0)
                        .map(|p| p as u32)
                        .unwrap_or(0);
                    if pid != 0 && parent_pid != 0 && parent_pid != pid {
                        break;
                    }
                    if step <= 3 {
                        parent_handles.push((parent.clone(), -((step - 1) as i32)));
                    }

                    if opts.include_ancestors {
                        let offscreen = parent
                            .CachedIsOffscreen()
                            .map(|b| b.as_bool())
                            .unwrap_or(false);
                        if !offscreen {
                            if let Ok(pr) = parent.CachedBoundingRectangle() {
                                let pw = pr.right.saturating_sub(pr.left);
                                let ph = pr.bottom.saturating_sub(pr.top);
                                if pw > 0 && ph > 0 {
                                    let raw_rect = window::DisplayRect {
                                        x: pr.left,
                                        y: pr.top,
                                        width: pw as u32,
                                        height: ph as u32,
                                    };
                                    if let Some(clipped) =
                                        clip_rect_to_viewport(raw_rect, window_bounds)
                                    {
                                        let ct_id =
                                            parent.CachedControlType().map(|ct| ct.0).unwrap_or(0);
                                        let role =
                                            super::uia_snapshot::map_uia_control_type_to_role(
                                                ct_id,
                                            );
                                        raw_ancestors.push(ElementCandidateRect {
                                            bounds: clipped,
                                            role: Some(role.to_string()),
                                            control_type_id: if ct_id > 0 { Some(ct_id) } else { None },
                                            depth_offset: -(step as i32),
                                        });
                                    }
                                }
                            }
                        }
                    }

                    cur = parent;
                }

                if opts.include_ancestors {
                    ancestors_out = Some(dedup_candidate_rects(
                        raw_ancestors,
                        Some(bounds),
                        max_ancestors,
                    ));
                }

                if opts.include_siblings {
                    let mut best_siblings: Vec<ElementCandidateRect> = Vec::new();
                    if let Some(ref creq) = children_cache_req {
                        for (parent_elem, depth_offset) in parent_handles {
                            if Instant::now() >= deadline {
                                break;
                            }
                            let Ok(cached_parent) = parent_elem.BuildUpdatedCache(creq) else {
                                continue;
                            };
                            let Ok(children) = cached_parent.GetCachedChildren() else {
                                continue;
                            };
                            let count = children.Length().unwrap_or(0).max(0) as usize;
                            let mut level_items: Vec<ElementCandidateRect> =
                                Vec::with_capacity(count.min(max_siblings));
                            let scan_cap = (max_siblings * 4).min(256);

                            for i in 0..count.min(scan_cap) {
                                if level_items.len() >= max_siblings || Instant::now() >= deadline {
                                    break;
                                }
                                let Ok(child) = children.GetElement(i as i32) else {
                                    continue;
                                };
                                if child
                                    .CachedIsOffscreen()
                                    .map(|b| b.as_bool())
                                    .unwrap_or(false)
                                {
                                    continue;
                                }
                                let Ok(cr) = child.CachedBoundingRectangle() else {
                                    continue;
                                };
                                let cw = cr.right.saturating_sub(cr.left);
                                let ch = cr.bottom.saturating_sub(cr.top);
                                if cw <= 0 || ch <= 0 {
                                    continue;
                                }
                                let raw_rect = window::DisplayRect {
                                    x: cr.left,
                                    y: cr.top,
                                    width: cw as u32,
                                    height: ch as u32,
                                };
                                let Some(clipped) = clip_rect_to_viewport(raw_rect, window_bounds)
                                else {
                                    continue;
                                };
                                let ct_id = child.CachedControlType().map(|ct| ct.0).unwrap_or(0);
                                let role =
                                    super::uia_snapshot::map_uia_control_type_to_role(ct_id);
                                level_items.push(ElementCandidateRect {
                                    bounds: clipped,
                                    role: Some(role.to_string()),
                                    control_type_id: if ct_id > 0 { Some(ct_id) } else { None },
                                    depth_offset,
                                });
                            }

                            let deduped =
                                dedup_candidate_rects(level_items, Some(bounds), max_siblings);
                            if deduped.len() > best_siblings.len() {
                                best_siblings = deduped;
                            }
                            // 命中层已有 >= 2 个可见兄弟（例如列表行/表格行）即停止上溯
                            if best_siblings.len() >= 2 {
                                break;
                            }
                        }
                    }
                    siblings_out = Some(best_siblings);
                }
            }
        }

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
            ancestors: ancestors_out,
            siblings: siblings_out,
        })
    }
}

/// 探测指定物理屏幕坐标下的最深层可见 UI 元素与所属顶层窗口矩形（Windows 优先 UI Automation 且自动穿透 Lukit 自身遮罩，回退 Win32 子控件）
pub(in crate::plugin::gateway) fn inspect_element_at(
    x: i32,
    y: i32,
    opts: &InspectElementOptions,
) -> Option<ElementRectInfo> {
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
            if let Some(uia_info) = win_inspect_element_uia(x, y, self_pid, root_hwnd, opts) {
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
                ancestors: if opts.include_ancestors { Some(Vec::new()) } else { None },
                siblings: if opts.include_siblings { Some(Vec::new()) } else { None },
            });
        }
    }

    #[cfg(not(target_os = "windows"))]
    {
        let _ = (x, y, opts);
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(x: i32, y: i32, width: u32, height: u32) -> window::DisplayRect {
        window::DisplayRect { x, y, width, height }
    }

    #[test]
    fn test_clip_rect_to_viewport() {
        let vp = r(100, 100, 500, 400);
        // 部分相交自动裁剪
        assert_eq!(clip_rect_to_viewport(r(50, 120, 200, 100), vp), Some(r(100, 120, 150, 100)));
        // 完全离屏返回 None
        assert_eq!(clip_rect_to_viewport(r(700, 120, 100, 50), vp), None);
    }

    #[test]
    fn test_dedup_candidate_rects_excludes_hit_and_duplicates() {
        let hit = r(10, 10, 100, 30);
        let items = vec![
            ElementCandidateRect { bounds: hit, role: Some("text".into()), control_type_id: None, depth_offset: 0 },
            ElementCandidateRect { bounds: r(10, 40, 100, 30), role: Some("listItem".into()), control_type_id: Some(50007), depth_offset: 0 },
            ElementCandidateRect { bounds: r(10, 40, 100, 30), role: Some("listItem".into()), control_type_id: Some(50007), depth_offset: 0 },
            ElementCandidateRect { bounds: r(10, 70, 100, 30), role: Some("listItem".into()), control_type_id: Some(50007), depth_offset: 0 },
        ];
        let out = dedup_candidate_rects(items, Some(hit), 10);
        assert_eq!(out.len(), 2);
        assert_eq!(out[0].bounds, r(10, 40, 100, 30));
        assert_eq!(out[1].bounds, r(10, 70, 100, 30));
    }

    #[test]
    fn test_inspect_element_options_clamps_bounds() {
        let opts = InspectElementOptions {
            include_ancestors: true,
            include_siblings: true,
            max_ancestors: Some(999),
            max_siblings: Some(0),
            max_depth: Some(2),
            time_budget_ms: Some(9999),
        };
        assert_eq!(opts.resolved_max_ancestors(), 64);
        assert_eq!(opts.resolved_max_siblings(), 1);
        assert_eq!(opts.resolved_max_depth(), 4);
        assert_eq!(opts.resolved_time_budget_ms(), 150);
    }
}
