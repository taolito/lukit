#[cfg(target_os = "windows")]
use crate::window;

use super::types::{ElementRectInfo, InspectElementOptions};
#[cfg(target_os = "windows")]
use super::types::{
    clip_rect_to_viewport, dedup_candidate_rects, infer_vertical_list_row_at_point,
    role_specificity, ElementCandidateRect,
};
#[cfg(target_os = "windows")]
use super::uia_drill::{
    display_rect_to_win_rect, drill_down_to_point, is_drillable_container_role,
    penetrate_external_window_uia, shift_win_rect, win_rect_contains_point, WarmUiaContext,
};
#[cfg(target_os = "windows")]
use super::win32::{
    win_dpi_ratio_for_hwnd, win_find_external_window_at, win_read_class_name,
    win_read_process_name, win_read_window_text, win_visible_rect,
};

#[cfg(target_os = "windows")]
fn win_inspect_element_uia(
    x: i32,
    y: i32,
    self_pid: u32,
    penetrate_self: bool,
    fallback_root_hwnd: windows_sys::Win32::Foundation::HWND,
    opts: &InspectElementOptions,
    warm: Option<&WarmUiaContext>,
) -> Option<ElementRectInfo> {
    use std::time::{Duration, Instant};
    use windows::Win32::Foundation::POINT as WinPoint;
    use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};
    use windows::Win32::UI::Accessibility::IUIAutomationElement;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetAncestor, GetWindowThreadProcessId, GA_ROOT,
    };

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
        let drill_deadline = Instant::now() + Duration::from_millis(drill_budget_ms);

        let mut resolved_root = fallback_root_hwnd;
        let mut pid: u32 = 0;
        let mut elem_offset: (i32, i32) = (0, 0);
        let elem: IUIAutomationElement;

        let mut do_penetrate = penetrate_self;
        let mut direct_elem: Option<IUIAutomationElement> = None;

        if !do_penetrate {
            if let Ok(hit) = uia.ElementFromPoint(WinPoint { x, y }) {
                let hit_pid = hit
                    .CurrentProcessId()
                    .ok()
                    .filter(|p| *p > 0)
                    .map(|p| p as u32)
                    .unwrap_or(0);
                let hit_root_is_self = hit
                    .CurrentNativeWindowHandle()
                    .ok()
                    .map(|h| h.0 as windows_sys::Win32::Foundation::HWND)
                    .filter(|h| !h.is_null())
                    .map(|nh| {
                        let root = GetAncestor(nh, GA_ROOT);
                        let check_h = if root.is_null() { nh } else { root };
                        let mut rpid = 0u32;
                        GetWindowThreadProcessId(check_h, &mut rpid);
                        rpid == self_pid
                    })
                    .unwrap_or(false);
                if hit_pid == self_pid || hit_root_is_self {
                    do_penetrate = true;
                } else {
                    pid = hit_pid;
                    direct_elem = Some(hit);
                }
            } else {
                do_penetrate = true;
            }
        }

        if !do_penetrate
            && !resolved_root.is_null()
            && win_dpi_ratio_for_hwnd(resolved_root).is_some()
        {
            let root_cls = win_read_class_name(resolved_root);
            if root_cls.starts_with("Chrome_WidgetWin") {
                do_penetrate = true;
            }
        }

        if do_penetrate {
            let (ext_hwnd, ext_pid) = if !fallback_root_hwnd.is_null() {
                let mut fpid = 0u32;
                GetWindowThreadProcessId(fallback_root_hwnd, &mut fpid);
                if fpid != 0 && fpid != self_pid {
                    (fallback_root_hwnd, fpid)
                } else {
                    win_find_external_window_at(x, y, self_pid)?
                }
            } else {
                win_find_external_window_at(x, y, self_pid)?
            };
            resolved_root = ext_hwnd;
            pid = ext_pid;
            let (drilled, _, _, offset) =
                penetrate_external_window_uia(uia, ctx, ext_hwnd, x, y, max_depth, drill_deadline)?;
            elem = drilled;
            elem_offset = offset;
        } else {
            let mut hit_elem = direct_elem?;
            let hit_role = hit_elem
                .CurrentControlType()
                .map(|ct| super::super::uia_snapshot::map_uia_control_type_to_role(ct.0))
                .unwrap_or("unknown");
            let hit_rect_ok = hit_elem
                .CurrentBoundingRectangle()
                .ok()
                .map(|r| win_rect_contains_point(r, x, y))
                .unwrap_or(false);
            if !hit_rect_ok && !resolved_root.is_null() {
                if let Some((drilled, _, _, offset)) = penetrate_external_window_uia(
                    uia,
                    ctx,
                    resolved_root,
                    x,
                    y,
                    max_depth,
                    drill_deadline,
                ) {
                    hit_elem = drilled;
                    elem_offset = offset;
                }
            } else if is_drillable_container_role(hit_role) {
                let win_clip = if !resolved_root.is_null() {
                    win_visible_rect(resolved_root).map(display_rect_to_win_rect)
                } else {
                    None
                };
                let dpi_ratio = if !resolved_root.is_null() {
                    win_dpi_ratio_for_hwnd(resolved_root)
                } else {
                    None
                };
                let (drilled, drilled_area, drilled_role, drilled_offset) = drill_down_to_point(
                    hit_elem,
                    ctx,
                    win_clip,
                    dpi_ratio,
                    (0, 0),
                    x,
                    y,
                    max_depth,
                    drill_deadline,
                );
                hit_elem = drilled;
                elem_offset = drilled_offset;

                if super::super::ui_probe::is_coarse_container_role(drilled_role)
                    && !resolved_root.is_null()
                    && Instant::now() < drill_deadline
                {
                    if let Some((p_elem, p_area, p_role, p_offset)) = penetrate_external_window_uia(
                        uia,
                        ctx,
                        resolved_root,
                        x,
                        y,
                        max_depth,
                        drill_deadline,
                    ) {
                        if p_area < drilled_area
                            || (p_area == drilled_area
                                && role_specificity(p_role) > role_specificity(drilled_role))
                        {
                            hit_elem = p_elem;
                            elem_offset = p_offset;
                        }
                    }
                }
            }
            elem = hit_elem;
        }

        let rect = shift_win_rect(elem.CurrentBoundingRectangle().ok()?, elem_offset);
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

        let raw_bounds = window::DisplayRect {
            x: rect.left,
            y: rect.top,
            width: ew as u32,
            height: eh as u32,
        };
        let window_bounds = if !root_hwnd.is_null() {
            win_visible_rect(root_hwnd).unwrap_or(raw_bounds)
        } else {
            raw_bounds
        };
        let mut bounds = clip_rect_to_viewport(raw_bounds, window_bounds).unwrap_or(raw_bounds);
        let elem_ct_id = elem.CurrentControlType().map(|ct| ct.0).unwrap_or(0);
        let elem_role = super::super::uia_snapshot::map_uia_control_type_to_role(elem_ct_id);
        let mut final_ct_id = elem_ct_id;
        let mut final_role = elem_role;

        let extra_deadline = Instant::now() + Duration::from_millis(extra_budget_ms);
        let mut promoted_container_ancestor: Option<ElementCandidateRect> = None;
        let mut inferred_row_siblings: Option<Vec<ElementCandidateRect>> = None;

        if super::super::ui_probe::is_coarse_container_role(elem_role)
            && Instant::now() < extra_deadline
        {
            if let Some(ref creq) = children_cache_req {
                if let Ok(cached_container) = elem.BuildUpdatedCache(creq) {
                    if let Ok(children) = cached_container.GetCachedChildren() {
                        let count = children.Length().unwrap_or(0).max(0) as usize;
                        let mut container_children: Vec<ElementCandidateRect> =
                            Vec::with_capacity(count.min(128));
                        for i in 0..count.min(256) {
                            if Instant::now() >= extra_deadline {
                                break;
                            }
                            let Ok(ch) = children.GetElement(i as i32) else {
                                continue;
                            };
                            if ch
                                .CachedIsOffscreen()
                                .map(|b| b.as_bool())
                                .unwrap_or(false)
                            {
                                continue;
                            }
                            let Ok(raw_cr) = ch.CachedBoundingRectangle() else {
                                continue;
                            };
                            let cr = shift_win_rect(raw_cr, elem_offset);
                            let cw = cr.right.saturating_sub(cr.left);
                            let ch_h = cr.bottom.saturating_sub(cr.top);
                            if cw <= 0 || ch_h <= 0 {
                                continue;
                            }
                            let raw_cr_disp = window::DisplayRect {
                                x: cr.left,
                                y: cr.top,
                                width: cw as u32,
                                height: ch_h as u32,
                            };
                            let Some(clipped) = clip_rect_to_viewport(raw_cr_disp, window_bounds)
                            else {
                                continue;
                            };
                            let ct = ch.CachedControlType().map(|c| c.0).unwrap_or(0);
                            let r = super::super::uia_snapshot::map_uia_control_type_to_role(ct);
                            container_children.push(ElementCandidateRect {
                                bounds: clipped,
                                role: Some(r.to_string()),
                                control_type_id: if ct > 0 { Some(ct) } else { None },
                                depth_offset: 0,
                            });
                        }
                        if let Some((row_rect, row_sibs)) = infer_vertical_list_row_at_point(
                            bounds,
                            elem_role,
                            &container_children,
                            x,
                            y,
                        ) {
                            promoted_container_ancestor = Some(ElementCandidateRect {
                                bounds,
                                role: Some(elem_role.to_string()),
                                control_type_id: if elem_ct_id > 0 { Some(elem_ct_id) } else { None },
                                depth_offset: -1,
                            });
                            bounds = row_rect;
                            final_role = "listItem";
                            final_ct_id = 50007;
                            inferred_row_siblings = Some(row_sibs);
                        }
                    }
                }
            }
        }

        let mut ancestors_out: Option<Vec<ElementCandidateRect>> = None;
        let mut siblings_out: Option<Vec<ElementCandidateRect>> = None;

        if opts.include_ancestors || opts.include_siblings {
            let mut raw_ancestors: Vec<ElementCandidateRect> = Vec::new();
            let anc_offset_shift: i32 = if let Some(container_anc) = promoted_container_ancestor {
                if opts.include_ancestors {
                    raw_ancestors.push(container_anc);
                }
                1
            } else {
                0
            };

            if Instant::now() < extra_deadline {
                if let (Ok(walker), Some(ref ereq)) = (uia.ControlViewWalker(), elem_cache_req) {
                    let mut parent_handles: Vec<(IUIAutomationElement, i32, (i32, i32))> =
                        Vec::new();
                    let mut cur = elem.clone();
                    let mut cur_anc_offset = if elem_role == "document" {
                        (0, 0)
                    } else {
                        elem_offset
                    };
                    let walk_limit = if opts.include_ancestors {
                        max_ancestors
                    } else {
                        5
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
                        let parent_ct_id = parent.CachedControlType().map(|ct| ct.0).unwrap_or(0);
                        let parent_role =
                            super::super::uia_snapshot::map_uia_control_type_to_role(parent_ct_id);
                        if step <= 5 {
                            parent_handles.push((
                                parent.clone(),
                                -((step - 1) as i32),
                                cur_anc_offset,
                            ));
                        }

                        if opts.include_ancestors {
                            let offscreen = parent
                                .CachedIsOffscreen()
                                .map(|b| b.as_bool())
                                .unwrap_or(false);
                            if !offscreen {
                                if let Ok(raw_pr) = parent.CachedBoundingRectangle() {
                                    let pr = shift_win_rect(raw_pr, cur_anc_offset);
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
                                            raw_ancestors.push(ElementCandidateRect {
                                                bounds: clipped,
                                                role: Some(parent_role.to_string()),
                                                control_type_id: if parent_ct_id > 0 {
                                                    Some(parent_ct_id)
                                                } else {
                                                    None
                                                },
                                                depth_offset: -((step as i32) + anc_offset_shift),
                                            });
                                        }
                                    }
                                }
                            }
                        }

                        if parent_role == "document" {
                            cur_anc_offset = (0, 0);
                        }
                        cur = parent;
                    }

                    if opts.include_siblings && inferred_row_siblings.is_none() {
                        let mut best_siblings: Vec<ElementCandidateRect> = Vec::new();
                        if let Some(ref creq) = children_cache_req {
                            for (parent_elem, depth_offset, child_offset) in parent_handles {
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
                                let scan_cap = (max_siblings * 4).min(512);

                                for i in 0..count.min(scan_cap) {
                                    if level_items.len() >= max_siblings
                                        || Instant::now() >= extra_deadline
                                    {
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
                                    let Ok(raw_cr) = child.CachedBoundingRectangle() else {
                                        continue;
                                    };
                                    let cr = shift_win_rect(raw_cr, child_offset);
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
                                    let Some(clipped) =
                                        clip_rect_to_viewport(raw_rect, window_bounds)
                                    else {
                                        continue;
                                    };
                                    let ct_id = child.CachedControlType().map(|ct| ct.0).unwrap_or(0);
                                    let role =
                                        super::super::uia_snapshot::map_uia_control_type_to_role(
                                            ct_id,
                                        );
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
                                if best_siblings.len() >= 2 {
                                    break;
                                }
                            }
                        }
                        siblings_out = Some(best_siblings);
                    }
                }
            }

            if opts.include_ancestors && !raw_ancestors.is_empty() {
                ancestors_out = Some(dedup_candidate_rects(
                    raw_ancestors,
                    Some(bounds),
                    max_ancestors,
                ));
            }
            if opts.include_siblings {
                if let Some(row_sibs) = inferred_row_siblings {
                    siblings_out = Some(dedup_candidate_rects(
                        row_sibs,
                        Some(bounds),
                        max_siblings,
                    ));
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
            role: Some(final_role.to_string()),
            control_type_id: if final_ct_id > 0 { Some(final_ct_id) } else { None },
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
pub(in crate::plugin::gateway::system_io) fn inspect_element_at_with_uia(
    x: i32,
    y: i32,
    opts: &InspectElementOptions,
    warm: Option<&WarmUiaContext>,
) -> Option<ElementRectInfo> {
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

        let mut penetrate_self = false;
        if !root_hwnd.is_null() {
            let mut hit_pid = 0u32;
            GetWindowThreadProcessId(root_hwnd, &mut hit_pid);
            if hit_pid == self_pid {
                penetrate_self = true;
                if let Some((ext_hwnd, _)) = win_find_external_window_at(x, y, self_pid) {
                    target = ext_hwnd;
                    root_hwnd = ext_hwnd;
                } else {
                    target = std::ptr::null_mut();
                    root_hwnd = std::ptr::null_mut();
                }
            }
        }

        if let Some(uia_info) =
            win_inspect_element_uia(x, y, self_pid, penetrate_self, root_hwnd, opts, warm)
        {
            return Some(uia_info);
        }

        if target.is_null() {
            return None;
        }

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
        Some(ElementRectInfo {
            hwnd: format!("0x{:x}", target as usize),
            title,
            class_name: win_read_class_name(target),
            process_name: win_read_process_name(pid),
            bounds,
            window_bounds,
            source: "win32".to_string(),
            role: Some("pane".to_string()),
            control_type_id: None,
            ancestors: if opts.include_ancestors { Some(Vec::new()) } else { None },
            siblings: if opts.include_siblings { Some(Vec::new()) } else { None },
        })
    }
}
