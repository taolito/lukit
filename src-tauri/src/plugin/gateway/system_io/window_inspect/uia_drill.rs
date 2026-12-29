#[cfg(target_os = "windows")]
use crate::window;

#[cfg(target_os = "windows")]
use super::types::{detect_document_origin_offset, role_specificity};
#[cfg(target_os = "windows")]
use super::win32::{
    win_dpi_ratio_for_hwnd, win_find_candidate_child_hwnds_at, win_visible_rect,
};

#[cfg(target_os = "windows")]
pub(in crate::plugin::gateway::system_io) struct WarmUiaContext {
    pub(super) uia: windows::Win32::UI::Accessibility::IUIAutomation,
    pub(super) children_cache_req:
        Option<windows::Win32::UI::Accessibility::IUIAutomationCacheRequest>,
    pub(super) elem_cache_req:
        Option<windows::Win32::UI::Accessibility::IUIAutomationCacheRequest>,
}

#[cfg(target_os = "windows")]
impl WarmUiaContext {
    /// 假定调用线程已完成 `CoInitializeEx`，一次性创建复用的 `IUIAutomation` 与 `CacheRequest`。
    pub(in crate::plugin::gateway::system_io) fn new() -> Option<Self> {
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
pub(super) fn is_drillable_container_role(role: &str) -> bool {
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
    spec: u8,
    child_idx: usize,
    offset: (i32, i32),
}

#[cfg(target_os = "windows")]
pub(super) fn display_rect_to_win_rect(r: window::DisplayRect) -> windows::Win32::Foundation::RECT {
    windows::Win32::Foundation::RECT {
        left: r.x,
        top: r.y,
        right: r.x.saturating_add(r.width as i32),
        bottom: r.y.saturating_add(r.height as i32),
    }
}

#[cfg(target_os = "windows")]
fn win_rect_to_display_rect(
    r: windows::Win32::Foundation::RECT,
) -> Option<window::DisplayRect> {
    let w = r.right.saturating_sub(r.left);
    let h = r.bottom.saturating_sub(r.top);
    if w <= 0 || h <= 0 {
        return None;
    }
    Some(window::DisplayRect {
        x: r.left,
        y: r.top,
        width: w as u32,
        height: h as u32,
    })
}

#[cfg(target_os = "windows")]
pub(super) fn shift_win_rect(
    r: windows::Win32::Foundation::RECT,
    offset: (i32, i32),
) -> windows::Win32::Foundation::RECT {
    if offset == (0, 0) {
        return r;
    }
    windows::Win32::Foundation::RECT {
        left: r.left.saturating_add(offset.0),
        top: r.top.saturating_add(offset.1),
        right: r.right.saturating_add(offset.0),
        bottom: r.bottom.saturating_add(offset.1),
    }
}

#[cfg(target_os = "windows")]
fn clipped_rect_area(
    r: windows::Win32::Foundation::RECT,
    clip: Option<windows::Win32::Foundation::RECT>,
) -> i64 {
    let (left, top, right, bottom) = if let Some(c) = clip {
        (
            r.left.max(c.left),
            r.top.max(c.top),
            r.right.min(c.right),
            r.bottom.min(c.bottom),
        )
    } else {
        (r.left, r.top, r.right, r.bottom)
    };
    let cw = right.saturating_sub(left).max(0) as i64;
    let ch = bottom.saturating_sub(top).max(0) as i64;
    cw.saturating_mul(ch)
}

#[cfg(target_os = "windows")]
pub(super) fn win_rect_contains_point(
    r: windows::Win32::Foundation::RECT,
    x: i32,
    y: i32,
) -> bool {
    x >= r.left && x < r.right && y >= r.top && y < r.bottom
}

#[cfg(target_os = "windows")]
fn rects_equal(a: windows::Win32::Foundation::RECT, b: windows::Win32::Foundation::RECT) -> bool {
    a.left == b.left && a.top == b.top && a.right == b.right && a.bottom == b.bottom
}

#[cfg(target_os = "windows")]
unsafe fn collect_containing_children(
    parent: &windows::Win32::UI::Accessibility::IUIAutomationElement,
    creq: &windows::Win32::UI::Accessibility::IUIAutomationCacheRequest,
    parent_rect: Option<windows::Win32::Foundation::RECT>,
    parent_offset: (i32, i32),
    dpi_ratio: Option<f64>,
    clip: Option<windows::Win32::Foundation::RECT>,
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
    let ref_parent_display = parent_rect.or(clip).and_then(win_rect_to_display_rect);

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
        let Ok(raw_r) = child.CachedBoundingRectangle() else {
            continue;
        };
        let cw = raw_r.right.saturating_sub(raw_r.left);
        let ch = raw_r.bottom.saturating_sub(raw_r.top);
        if cw < 4 || ch < 4 {
            continue;
        }
        let ct_id = child.CachedControlType().map(|ct| ct.0).unwrap_or(0);
        let role = super::super::uia_snapshot::map_uia_control_type_to_role(ct_id);
        let child_offset = if parent_offset == (0, 0) && role == "document" {
            match (win_rect_to_display_rect(raw_r), ref_parent_display) {
                (Some(dr), Some(pr)) => detect_document_origin_offset(dr, pr, dpi_ratio),
                _ => (0, 0),
            }
        } else {
            parent_offset
        };
        let r = shift_win_rect(raw_r, child_offset);
        if win_rect_contains_point(r, x, y) {
            let area = clipped_rect_area(r, clip);
            if area <= 0 {
                continue;
            }
            let spec = role_specificity(role);
            out.push(DrillCandidate {
                elem: child,
                rect: r,
                area,
                role,
                spec,
                child_idx: i,
                offset: child_offset,
            });
        }
    }

    out.sort_by_key(|c| (c.area, std::cmp::Reverse(c.spec), c.child_idx));
    out
}

#[cfg(target_os = "windows")]
struct DrillSearchState<'a> {
    ctx: &'a WarmUiaContext,
    creq: &'a windows::Win32::UI::Accessibility::IUIAutomationCacheRequest,
    clip: Option<windows::Win32::Foundation::RECT>,
    dpi_ratio: Option<f64>,
    x: i32,
    y: i32,
    max_depth: usize,
    max_visits: usize,
    deadline: std::time::Instant,
    visits: usize,
    best_elem: windows::Win32::UI::Accessibility::IUIAutomationElement,
    best_area: i64,
    best_spec: u8,
    best_depth: usize,
    best_role: &'static str,
    best_offset: (i32, i32),
}

#[cfg(target_os = "windows")]
unsafe fn drill_down_dfs(
    state: &mut DrillSearchState<'_>,
    elem: &windows::Win32::UI::Accessibility::IUIAutomationElement,
    cur_rect: Option<windows::Win32::Foundation::RECT>,
    cur_area: i64,
    cur_role: &'static str,
    cur_offset: (i32, i32),
    effective_depth: usize,
    same_bounds_streak: usize,
) {
    use std::time::Instant;

    const MAX_BRANCHES_PER_LEVEL: usize = 8;

    let cur_spec = role_specificity(cur_role);
    let is_better = cur_area > 0
        && (cur_area < state.best_area
            || (cur_area == state.best_area
                && (cur_spec > state.best_spec
                    || (cur_spec == state.best_spec
                        && effective_depth > state.best_depth
                        && !is_same_bounds_layout_wrapper(cur_role)))));
    if is_better {
        state.best_elem = elem.clone();
        state.best_area = cur_area;
        state.best_spec = cur_spec;
        state.best_depth = effective_depth;
        state.best_role = cur_role;
        state.best_offset = cur_offset;
    }

    if effective_depth >= state.max_depth
        || state.visits >= state.max_visits
        || Instant::now() >= state.deadline
    {
        return;
    }

    state.visits += 1;
    let candidates = collect_containing_children(
        elem,
        state.creq,
        cur_rect,
        cur_offset,
        state.dpi_ratio,
        state.clip,
        state.x,
        state.y,
    );
    if candidates.is_empty() {
        return;
    }

    for cand in candidates.into_iter().take(MAX_BRANCHES_PER_LEVEL) {
        if state.visits >= state.max_visits || Instant::now() >= state.deadline {
            break;
        }
        if state
            .ctx
            .uia
            .CompareElements(elem, &cand.elem)
            .map(|b| b.as_bool())
            .unwrap_or(false)
        {
            continue;
        }

        let near_same_bounds = cur_rect
            .map(|cr| {
                rects_equal(cand.rect, cr)
                    || (cur_area > 0
                        && cand.area.saturating_mul(100) >= cur_area.saturating_mul(92)
                        && cand.area <= cur_area.saturating_mul(105) / 100)
            })
            .unwrap_or(false);
        let (next_depth, next_streak) =
            if near_same_bounds && is_same_bounds_layout_wrapper(cand.role) {
                if same_bounds_streak >= 24 {
                    continue;
                }
                (effective_depth, same_bounds_streak + 1)
            } else {
                (effective_depth + 1, 0)
            };

        let area_before_branch = state.best_area;
        let spec_before_branch = state.best_spec;
        let depth_before_branch = state.best_depth;

        drill_down_dfs(
            state,
            &cand.elem,
            Some(cand.rect),
            cand.area,
            cand.role,
            cand.offset,
            next_depth,
            next_streak,
        );

        let drilled_inside_cand = state.best_area < cand.area;
        let hit_semantic_leaf = !is_drillable_container_role(cand.role)
            && (state.best_area < area_before_branch
                || (state.best_area == area_before_branch
                    && (state.best_spec > spec_before_branch
                        || state.best_depth > depth_before_branch)));
        if drilled_inside_cand || hit_semantic_leaf {
            break;
        }
    }
}

#[cfg(target_os = "windows")]
#[allow(clippy::too_many_arguments)]
pub(super) unsafe fn drill_down_to_point(
    elem: windows::Win32::UI::Accessibility::IUIAutomationElement,
    ctx: &WarmUiaContext,
    clip: Option<windows::Win32::Foundation::RECT>,
    dpi_ratio: Option<f64>,
    init_offset: (i32, i32),
    x: i32,
    y: i32,
    max_depth: usize,
    deadline: std::time::Instant,
) -> (
    windows::Win32::UI::Accessibility::IUIAutomationElement,
    i64,
    &'static str,
    (i32, i32),
) {
    let cur_rect = elem
        .CurrentBoundingRectangle()
        .ok()
        .map(|r| shift_win_rect(r, init_offset));
    let cur_area = cur_rect
        .map(|r| clipped_rect_area(r, clip))
        .filter(|&a| a > 0)
        .unwrap_or(i64::MAX);
    let init_role = elem
        .CurrentControlType()
        .map(|ct| super::super::uia_snapshot::map_uia_control_type_to_role(ct.0))
        .unwrap_or("unknown");
    let Some(creq) = ctx.children_cache_req.as_ref() else {
        return (elem, cur_area, init_role, init_offset);
    };

    let mut state = DrillSearchState {
        ctx,
        creq,
        clip,
        dpi_ratio,
        x,
        y,
        max_depth,
        max_visits: max_depth.saturating_mul(3).clamp(64, 160),
        deadline,
        visits: 0,
        best_elem: elem.clone(),
        best_area: cur_area,
        best_spec: role_specificity(init_role),
        best_depth: 0,
        best_role: init_role,
        best_offset: init_offset,
    };

    drill_down_dfs(
        &mut state,
        &elem,
        cur_rect,
        cur_area,
        init_role,
        init_offset,
        0,
        0,
    );
    (state.best_elem, state.best_area, state.best_role, state.best_offset)
}

#[cfg(target_os = "windows")]
pub(super) unsafe fn penetrate_external_window_uia(
    uia: &windows::Win32::UI::Accessibility::IUIAutomation,
    ctx: &WarmUiaContext,
    ext_hwnd: windows_sys::Win32::Foundation::HWND,
    x: i32,
    y: i32,
    max_depth: usize,
    drill_deadline: std::time::Instant,
) -> Option<(
    windows::Win32::UI::Accessibility::IUIAutomationElement,
    i64,
    &'static str,
    (i32, i32),
)> {
    use std::time::Instant;
    use windows::Win32::Foundation::{HWND as WinHwnd, RECT};
    use windows::Win32::UI::Accessibility::IUIAutomationElement;
    use windows_sys::Win32::Foundation::RECT as SysRect;
    use windows_sys::Win32::UI::WindowsAndMessaging::GetWindowRect;

    let ext_clip = win_visible_rect(ext_hwnd).map(display_rect_to_win_rect);
    let dpi_ratio = win_dpi_ratio_for_hwnd(ext_hwnd);

    let is_better_hit = |cand_area: i64,
                         cand_role: &str,
                         cur: &Option<(IUIAutomationElement, i64, &'static str, (i32, i32))>|
     -> bool {
        match cur {
            None => true,
            Some((_, best_a, best_r, _)) => {
                cand_area < *best_a
                    || (cand_area == *best_a
                        && role_specificity(cand_role) > role_specificity(best_r))
            }
        }
    };

    let mut best_penetrated: Option<(IUIAutomationElement, i64, &'static str, (i32, i32))> = None;
    let child_hwnds = win_find_candidate_child_hwnds_at(ext_hwnd, x, y);
    for child_hwnd in child_hwnds {
        if Instant::now() >= drill_deadline {
            break;
        }
        let Ok(child_root) = uia.ElementFromHandle(WinHwnd(child_hwnd as _)) else {
            continue;
        };
        let Ok(raw_child_rect) = child_root.CurrentBoundingRectangle() else {
            continue;
        };
        let mut sys_rect: SysRect = std::mem::zeroed();
        let win32_child_ref = if GetWindowRect(child_hwnd, &mut sys_rect) != 0 {
            win_rect_to_display_rect(RECT {
                left: sys_rect.left,
                top: sys_rect.top,
                right: sys_rect.right,
                bottom: sys_rect.bottom,
            })
        } else {
            ext_clip.and_then(win_rect_to_display_rect)
        };
        let init_offset = match (win_rect_to_display_rect(raw_child_rect), win32_child_ref) {
            (Some(dr), Some(pr)) => detect_document_origin_offset(dr, pr, dpi_ratio),
            _ => (0, 0),
        };
        let child_rect = shift_win_rect(raw_child_rect, init_offset);
        if !win_rect_contains_point(child_rect, x, y) {
            continue;
        }
        let child_root_area = clipped_rect_area(child_rect, ext_clip);
        let (drilled, drilled_area, drilled_role, drilled_offset) = drill_down_to_point(
            child_root,
            ctx,
            ext_clip,
            dpi_ratio,
            init_offset,
            x,
            y,
            max_depth,
            drill_deadline,
        );
        if is_better_hit(drilled_area, drilled_role, &best_penetrated) {
            best_penetrated = Some((drilled, drilled_area, drilled_role, drilled_offset));
        }
        if drilled_area < child_root_area
            && !super::super::ui_probe::is_coarse_container_role(drilled_role)
        {
            break;
        }
    }

    let root_elem = uia.ElementFromHandle(WinHwnd(ext_hwnd as _)).ok();
    let needs_root_fallback = match (&best_penetrated, &root_elem) {
        (None, _) => true,
        (Some((_, area, role, _)), Some(re)) => {
            let re_area = re
                .CurrentBoundingRectangle()
                .ok()
                .map(|r| clipped_rect_area(r, ext_clip))
                .unwrap_or(i64::MAX);
            (super::super::ui_probe::is_coarse_container_role(role) || *area >= re_area / 2)
                && Instant::now() < drill_deadline
        }
        _ => false,
    };

    if needs_root_fallback {
        if let Some(re) = root_elem {
            let (drilled, drilled_area, drilled_role, drilled_offset) = drill_down_to_point(
                re,
                ctx,
                ext_clip,
                dpi_ratio,
                (0, 0),
                x,
                y,
                max_depth,
                drill_deadline,
            );
            if is_better_hit(drilled_area, drilled_role, &best_penetrated) {
                best_penetrated = Some((drilled, drilled_area, drilled_role, drilled_offset));
            }
        }
    }

    best_penetrated
}
