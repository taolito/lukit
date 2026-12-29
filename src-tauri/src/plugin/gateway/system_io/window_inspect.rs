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
        self.time_budget_ms.unwrap_or(35).clamp(5, 250)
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
fn win_is_empty_compositor_class(class_name: &str) -> bool {
    matches!(
        class_name,
        "Intermediate D3D Window" | "DirectCompositionChildWindow" | "D3DProxyWindow"
    )
}

/// 在已命中的外部顶层窗口下，收集所有包含 `(x, y)` 的可见子 HWND（排除无 UIA 子树的合成/D3D 壳层），
/// 按面积升序排列，便于直接从 `Chrome_RenderWidgetHostHWND` 等真实内容子窗口切入 UIA 树。
#[cfg(target_os = "windows")]
fn win_find_candidate_child_hwnds_at(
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

#[cfg(target_os = "windows")]
pub(super) struct WarmUiaContext {
    pub(super) uia: windows::Win32::UI::Accessibility::IUIAutomation,
    pub(super) children_cache_req:
        Option<windows::Win32::UI::Accessibility::IUIAutomationCacheRequest>,
    pub(super) elem_cache_req:
        Option<windows::Win32::UI::Accessibility::IUIAutomationCacheRequest>,
}

#[cfg(target_os = "windows")]
impl WarmUiaContext {
    /// 假定调用线程已完成 `CoInitializeEx`，一次性创建复用的 `IUIAutomation` 与 `CacheRequest`。
    pub(super) fn new() -> Option<Self> {
        use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
        use windows::Win32::UI::Accessibility::{
            CUIAutomation, IUIAutomation, IUIAutomationCacheRequest, TreeScope,
            TreeScope_Children, TreeScope_Element, UIA_BoundingRectanglePropertyId,
            UIA_ControlTypePropertyId, UIA_IsOffscreenPropertyId, UIA_ProcessIdPropertyId,
        };

        unsafe {
            let uia: IUIAutomation =
                CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).ok()?;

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

            Some(Self {
                uia,
                children_cache_req,
                elem_cache_req,
            })
        }
    }
}

#[cfg(target_os = "windows")]
fn is_drillable_container_role(role: &str) -> bool {
    matches!(
        role,
        "window"
            | "document"
            | "pane"
            | "group"
            | "custom"
            | "list"
            | "listItem"
            | "tree"
            | "treeItem"
            | "dataGrid"
            | "table"
            | "tab"
            | "toolbar"
            | "menu"
            | "unknown"
    )
}

#[cfg(target_os = "windows")]
fn is_same_bounds_layout_wrapper(role: &str) -> bool {
    matches!(role, "pane" | "group" | "custom" | "unknown")
}

#[cfg(target_os = "windows")]
struct DrillCandidate {
    elem: windows::Win32::UI::Accessibility::IUIAutomationElement,
    rect: windows::Win32::Foundation::RECT,
    area: i64,
    role: &'static str,
    child_idx: usize,
}

#[cfg(target_os = "windows")]
fn rect_area(r: windows::Win32::Foundation::RECT) -> i64 {
    let cw = r.right.saturating_sub(r.left).max(0) as i64;
    let ch = r.bottom.saturating_sub(r.top).max(0) as i64;
    cw.saturating_mul(ch)
}

#[cfg(target_os = "windows")]
fn rects_equal(a: windows::Win32::Foundation::RECT, b: windows::Win32::Foundation::RECT) -> bool {
    a.left == b.left && a.top == b.top && a.right == b.right && a.bottom == b.bottom
}

#[cfg(target_os = "windows")]
unsafe fn collect_containing_children(
    parent: &windows::Win32::UI::Accessibility::IUIAutomationElement,
    creq: &windows::Win32::UI::Accessibility::IUIAutomationCacheRequest,
    x: i32,
    y: i32,
) -> Vec<DrillCandidate> {
    let Ok(cached_parent) = parent.BuildUpdatedCache(creq) else {
        return Vec::new();
    };
    let Ok(children) = cached_parent.GetCachedChildren() else {
        return Vec::new();
    };
    let count = children.Length().unwrap_or(0).max(0) as usize;
    let mut out: Vec<DrillCandidate> = Vec::new();

    for i in 0..count.min(512) {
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
        let Ok(r) = child.CachedBoundingRectangle() else {
            continue;
        };
        let cw = r.right.saturating_sub(r.left);
        let ch = r.bottom.saturating_sub(r.top);
        if cw < 4 || ch < 4 {
            continue;
        }
        if x >= r.left && x < r.right && y >= r.top && y < r.bottom {
            let area = (cw as i64).saturating_mul(ch as i64);
            let ct_id = child.CachedControlType().map(|ct| ct.0).unwrap_or(0);
            let role = super::uia_snapshot::map_uia_control_type_to_role(ct_id);
            out.push(DrillCandidate {
                elem: child,
                rect: r,
                area,
                role,
                child_idx: i,
            });
        }
    }

    // 面积升序优先；同面积保持自然树顺序，并配合外层有限回溯避免落入末尾空覆盖层死胡同
    out.sort_by_key(|c| (c.area, c.child_idx));
    out
}

#[cfg(target_os = "windows")]
struct DrillSearchState<'a> {
    ctx: &'a WarmUiaContext,
    creq: &'a windows::Win32::UI::Accessibility::IUIAutomationCacheRequest,
    x: i32,
    y: i32,
    max_depth: usize,
    max_visits: usize,
    deadline: std::time::Instant,
    visits: usize,
    best_elem: windows::Win32::UI::Accessibility::IUIAutomationElement,
    best_area: i64,
    best_depth: usize,
}

#[cfg(target_os = "windows")]
unsafe fn drill_down_dfs(
    state: &mut DrillSearchState<'_>,
    elem: &windows::Win32::UI::Accessibility::IUIAutomationElement,
    cur_rect: Option<windows::Win32::Foundation::RECT>,
    cur_area: i64,
    cur_role: &str,
    effective_depth: usize,
    same_bounds_streak: usize,
) {
    use std::time::Instant;

    const MAX_BRANCHES_PER_LEVEL: usize = 4;

    if cur_area > 0
        && (cur_area < state.best_area
            || (cur_area == state.best_area
                && effective_depth > state.best_depth
                && !is_same_bounds_layout_wrapper(cur_role)))
    {
        state.best_elem = elem.clone();
        state.best_area = cur_area;
        state.best_depth = effective_depth;
    }

    if effective_depth >= state.max_depth
        || state.visits >= state.max_visits
        || Instant::now() >= state.deadline
    {
        return;
    }

    state.visits += 1;
    let candidates = collect_containing_children(elem, state.creq, state.x, state.y);
    if candidates.is_empty() {
        return;
    }

    for cand in candidates.into_iter().take(MAX_BRANCHES_PER_LEVEL) {
        if state.visits >= state.max_visits || Instant::now() >= state.deadline {
            break;
        }
        // 防止异常 UIA 提供程序返回自身造成死循环
        if state
            .ctx
            .uia
            .CompareElements(elem, &cand.elem)
            .map(|b| b.as_bool())
            .unwrap_or(false)
        {
            continue;
        }

        let same_bounds = cur_rect.map(|cr| rects_equal(cand.rect, cr)).unwrap_or(false);
        let (next_depth, next_streak) =
            if same_bounds && is_same_bounds_layout_wrapper(cand.role) {
                if same_bounds_streak >= 16 {
                    continue;
                }
                (effective_depth, same_bounds_streak + 1)
            } else {
                (effective_depth + 1, 0)
            };

        drill_down_dfs(
            state,
            &cand.elem,
            Some(cand.rect),
            cand.area,
            cand.role,
            next_depth,
            next_streak,
        );

        // 若本分支已成功穿透当前容器并命中更小控件，则无需再尝试同层更大/同尺寸的兄弟分支；
        // 若本分支只是同尺寸空壳死胡同（best_area 未缩小），则自动回溯继续尝试下一个兄弟。
        if cur_area > 0 && state.best_area < cur_area {
            break;
        }
    }
}

#[cfg(target_os = "windows")]
unsafe fn drill_down_to_point(
    elem: windows::Win32::UI::Accessibility::IUIAutomationElement,
    ctx: &WarmUiaContext,
    x: i32,
    y: i32,
    max_depth: usize,
    deadline: std::time::Instant,
) -> (windows::Win32::UI::Accessibility::IUIAutomationElement, i64) {
    let cur_rect = elem.CurrentBoundingRectangle().ok();
    let cur_area = cur_rect.map(rect_area).unwrap_or(i64::MAX);
    let Some(creq) = ctx.children_cache_req.as_ref() else {
        return (elem, cur_area);
    };

    let init_role = elem
        .CurrentControlType()
        .map(|ct| super::uia_snapshot::map_uia_control_type_to_role(ct.0))
        .unwrap_or("unknown");

    let mut state = DrillSearchState {
        ctx,
        creq,
        x,
        y,
        max_depth,
        max_visits: max_depth.saturating_mul(2).clamp(32, 64),
        deadline,
        visits: 0,
        best_elem: elem.clone(),
        best_area: cur_area,
        best_depth: 0,
    };

    drill_down_dfs(&mut state, &elem, cur_rect, cur_area, init_role, 0, 0);
    (state.best_elem, state.best_area)
}

#[cfg(target_os = "windows")]
fn win_inspect_element_uia(
    x: i32,
    y: i32,
    self_pid: u32,
    fallback_root_hwnd: windows_sys::Win32::Foundation::HWND,
    opts: &InspectElementOptions,
    warm: Option<&WarmUiaContext>,
) -> Option<ElementRectInfo> {
    use std::time::{Duration, Instant};
    use windows::Win32::Foundation::{HWND as WinHwnd, POINT as WinPoint};
    use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};
    use windows::Win32::UI::Accessibility::IUIAutomationElement;
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetAncestor, GA_ROOT};

    struct ComGuard(bool);
    impl Drop for ComGuard {
        fn drop(&mut self) {
            if self.0 {
                unsafe { CoUninitialize() };
            }
        }
    }

    let max_depth = opts.resolved_max_depth();
    let max_ancestors = opts.resolved_max_ancestors();
    let max_siblings = opts.resolved_max_siblings();
    // 拆分下钻预算与祖先/兄弟扩展采集预算：下钻至少 80ms，确保 Chromium 15+ 层深 DOM 不被腰斩
    let drill_budget_ms = opts.resolved_time_budget_ms().max(80);
    let extra_budget_ms = opts.resolved_time_budget_ms();

    unsafe {
        let mut _com_guard = ComGuard(false);
        let owned_ctx: Option<WarmUiaContext>;
        let ctx: &WarmUiaContext = if let Some(w) = warm {
            w
        } else {
            let hr = CoInitializeEx(None, COINIT_MULTITHREADED);
            _com_guard.0 = hr.is_ok();
            owned_ctx = WarmUiaContext::new();
            owned_ctx.as_ref()?
        };

        let uia = &ctx.uia;
        let children_cache_req = &ctx.children_cache_req;
        let elem_cache_req = &ctx.elem_cache_req;

        let mut elem: IUIAutomationElement = uia.ElementFromPoint(WinPoint { x, y }).ok()?;
        let mut pid = elem
            .CurrentProcessId()
            .ok()
            .filter(|p| *p > 0)
            .map(|p| p as u32)
            .unwrap_or(0);

        let drill_deadline = Instant::now() + Duration::from_millis(drill_budget_ms);

        // 若全屏截图遮罩处于前台导致 ElementFromPoint 命中 Lukit 自身进程，
        // 则按 Z-Order 穿透找到下方第一个外部窗口，优先从最深层非合成子 HWND（如 Chrome_RenderWidgetHostHWND）切入，
        // 沿 ControlView 执行带有限回溯的 DFS 下钻；若子 HWND 无更深命中则回退从顶层窗口下钻。
        let mut resolved_root = fallback_root_hwnd;
        if pid == self_pid {
            let (ext_hwnd, ext_pid) = win_find_external_window_at(x, y, self_pid)?;
            resolved_root = ext_hwnd;
            pid = ext_pid;

            let mut best_penetrated: Option<(IUIAutomationElement, i64)> = None;
            let child_hwnds = win_find_candidate_child_hwnds_at(ext_hwnd, x, y);
            for child_hwnd in child_hwnds {
                if Instant::now() >= drill_deadline {
                    break;
                }
                let Ok(child_root) = uia.ElementFromHandle(WinHwnd(child_hwnd as _)) else {
                    continue;
                };
                let child_root_area = child_root
                    .CurrentBoundingRectangle()
                    .ok()
                    .map(rect_area)
                    .unwrap_or(i64::MAX);
                let (drilled, drilled_area) =
                    drill_down_to_point(child_root, ctx, x, y, max_depth, drill_deadline);
                if drilled_area < child_root_area {
                    best_penetrated = Some((drilled, drilled_area));
                    break;
                }
                if best_penetrated
                    .as_ref()
                    .map(|(_, a)| drilled_area < *a)
                    .unwrap_or(true)
                {
                    best_penetrated = Some((drilled, drilled_area));
                }
            }

            // 若子 HWND 未能钻出比自身更小的控件，则再从顶层 HWND 兜底下钻并择优
            let root_elem = uia.ElementFromHandle(WinHwnd(ext_hwnd as _)).ok();
            let needs_root_fallback = match (&best_penetrated, &root_elem) {
                (None, _) => true,
                (Some((_, area)), Some(re)) => {
                    let re_area = re
                        .CurrentBoundingRectangle()
                        .ok()
                        .map(rect_area)
                        .unwrap_or(i64::MAX);
                    *area >= re_area / 2 && Instant::now() < drill_deadline
                }
                _ => false,
            };

            if needs_root_fallback {
                if let Some(re) = root_elem {
                    let (drilled, drilled_area) =
                        drill_down_to_point(re, ctx, x, y, max_depth, drill_deadline);
                    if best_penetrated
                        .as_ref()
                        .map(|(_, a)| drilled_area < *a)
                        .unwrap_or(true)
                    {
                        best_penetrated = Some((drilled, drilled_area));
                    }
                }
            }

            elem = best_penetrated?.0;
        } else {
            // 非穿透模式若 ElementFromPoint 落在容器（如 list/group/document/pane），
            // 允许通过 ControlView 带回溯下钻到更具体的子控件（如网页列表项 <a> / Hyperlink）
            let hit_role = elem
                .CurrentControlType()
                .map(|ct| super::uia_snapshot::map_uia_control_type_to_role(ct.0))
                .unwrap_or("unknown");
            if is_drillable_container_role(hit_role) {
                elem = drill_down_to_point(elem, ctx, x, y, max_depth, drill_deadline).0;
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

        // 独立时间预算采集祖先链与同父级可见兄弟矩形，不受下钻阶段已消耗时间挤压
        let extra_deadline = Instant::now() + Duration::from_millis(extra_budget_ms);
        let mut ancestors_out: Option<Vec<ElementCandidateRect>> = None;
        let mut siblings_out: Option<Vec<ElementCandidateRect>> = None;

        if (opts.include_ancestors || opts.include_siblings) && Instant::now() < extra_deadline {
            if let (Ok(walker), Some(ref ereq)) = (uia.ControlViewWalker(), elem_cache_req) {
                let mut raw_ancestors: Vec<ElementCandidateRect> = Vec::new();
                let mut parent_handles: Vec<(IUIAutomationElement, i32)> = Vec::new();
                let mut cur = elem.clone();
                let walk_limit = if opts.include_ancestors {
                    max_ancestors
                } else {
                    3
                };

                for step in 1..=walk_limit {
                    if Instant::now() >= extra_deadline {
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
                            if Instant::now() >= extra_deadline {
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
                                if level_items.len() >= max_siblings || Instant::now() >= extra_deadline {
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
        return inspect_element_at_with_uia(x, y, opts, None);
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (x, y, opts);
        None
    }
}

#[cfg(target_os = "windows")]
pub(super) fn inspect_element_at_with_uia(
    x: i32,
    y: i32,
    opts: &InspectElementOptions,
    warm: Option<&WarmUiaContext>,
) -> Option<ElementRectInfo> {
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
            if let Some(uia_info) = win_inspect_element_uia(x, y, self_pid, root_hwnd, opts, warm) {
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
        assert_eq!(opts.resolved_time_budget_ms(), 250);
    }
}
