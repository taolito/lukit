use std::time::{Duration, Instant};

use crate::window;

use super::window_inspect::DesktopWindowInfo;

/// 通用全屏 / 区域 UI 控件树快照请求参数（面向截图吸附、元素审查、RPA/辅助插件复用）
#[derive(Debug, Clone, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(in crate::plugin::gateway) struct UiTreeSnapshotOptions {
    /// 可选物理像素裁剪区域；省略时默认使用当前虚拟桌面边界
    #[serde(default)]
    pub bounds: Option<window::DisplayRect>,
    /// 按 Z-Order 最多遍历的可见顶层窗口数量（默认 8，范围 1..=32）
    #[serde(default)]
    pub max_windows: Option<usize>,
    /// 单窗口 UIA 树最大遍历深度（默认 16，范围 1..=32）
    #[serde(default)]
    pub max_depth: Option<u8>,
    /// 全局最大返回节点数上限（默认 1200，范围 64..=5000）
    #[serde(default)]
    pub max_nodes: Option<usize>,
    /// 硬性耗时预算（毫秒，默认 120ms，范围 20..=2000），超时后优雅截断并标记 truncated=true
    #[serde(default)]
    pub timeout_ms: Option<u64>,
    /// 是否附带节点可访问性名称（name）与类名（className），默认 false 以最小化 IPC 体积与耗时
    #[serde(default)]
    pub include_names: Option<bool>,
    /// 是否包含离屏节点（IsOffscreen=true），默认 false
    #[serde(default)]
    pub include_offscreen: Option<bool>,
    /// 最小子元素宽高（物理像素，默认 4，范围 1..=64）
    #[serde(default)]
    pub min_size: Option<u32>,
    /// 是否纳入任务栏（Shell_TrayWnd / Shell_SecondaryTrayWnd），默认 true
    #[serde(default)]
    pub include_taskbar: Option<bool>,
}

impl Default for UiTreeSnapshotOptions {
    fn default() -> Self {
        Self {
            bounds: None,
            max_windows: None,
            max_depth: None,
            max_nodes: None,
            timeout_ms: None,
            include_names: None,
            include_offscreen: None,
            min_size: None,
            include_taskbar: None,
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct SanitizedOptions {
    viewport: window::DisplayRect,
    max_windows: usize,
    max_depth: u8,
    max_nodes: usize,
    timeout_ms: u64,
    include_names: bool,
    include_offscreen: bool,
    min_size: u32,
    include_taskbar: bool,
}

impl UiTreeSnapshotOptions {
    fn sanitize(&self, default_viewport: window::DisplayRect) -> SanitizedOptions {
        SanitizedOptions {
            viewport: self.bounds.unwrap_or(default_viewport),
            max_windows: self.max_windows.unwrap_or(8).clamp(1, 32),
            max_depth: self.max_depth.unwrap_or(24).clamp(1, 40),
            max_nodes: self.max_nodes.unwrap_or(3600).clamp(64, 6000),
            timeout_ms: self.timeout_ms.unwrap_or(360).clamp(20, 2000),
            include_names: self.include_names.unwrap_or(false),
            include_offscreen: self.include_offscreen.unwrap_or(false),
            min_size: self.min_size.unwrap_or(4).clamp(1, 64),
            include_taskbar: self.include_taskbar.unwrap_or(true),
        }
    }
}

/// 扁平化 UI 树节点（带 parentIdx / windowIdx，便于前端 0ms 建立空间索引并沿父链逐级回溯）
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(in crate::plugin::gateway) struct UiTreeNode {
    pub id: usize,
    /// 父节点在 nodes 数组中的下标；顶层窗口根节点为 -1
    pub parent_idx: i32,
    /// 所属窗口在 windows 数组中的下标（直接反映 Z-Order 层级，0 为最前）
    pub window_idx: usize,
    /// 相对窗口根节点的深度（0 为窗口自身）
    pub depth: u8,
    /// 物理屏幕坐标矩形（已裁剪至父窗口与 viewport 范围内）
    pub bounds: window::DisplayRect,
    /// 跨平台归一化语义角色（如 window / button / text / image / pane / listItem 等）
    pub role: String,
    /// 平台原生控件类型 ID（Windows 下为 UIA_CONTROLTYPE_ID，如 50000=Button）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub control_type_id: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub class_name: Option<String>,
}

/// 全屏 / 区域 UI 树快照结果
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(in crate::plugin::gateway) struct UiTreeSnapshotResult {
    pub platform: String,
    /// 数据来源："uia" | "win32" | "unsupported"
    pub source: String,
    pub elapsed_ms: u64,
    pub truncated: bool,
    pub viewport: window::DisplayRect,
    pub windows: Vec<DesktopWindowInfo>,
    pub nodes: Vec<UiTreeNode>,
}

fn intersect_rect(a: window::DisplayRect, b: window::DisplayRect) -> Option<window::DisplayRect> {
    let left = a.x.max(b.x);
    let top = a.y.max(b.y);
    let a_right = a.x.saturating_add(a.width as i32);
    let a_bottom = a.y.saturating_add(a.height as i32);
    let b_right = b.x.saturating_add(b.width as i32);
    let b_bottom = b.y.saturating_add(b.height as i32);
    let right = a_right.min(b_right);
    let bottom = a_bottom.min(b_bottom);
    if right <= left || bottom <= top {
        return None;
    }
    Some(window::DisplayRect {
        x: left,
        y: top,
        width: (right - left) as u32,
        height: (bottom - top) as u32,
    })
}

fn rect_contains(outer: window::DisplayRect, inner: window::DisplayRect) -> bool {
    let o_right = outer.x.saturating_add(outer.width as i32);
    let o_bottom = outer.y.saturating_add(outer.height as i32);
    let i_right = inner.x.saturating_add(inner.width as i32);
    let i_bottom = inner.y.saturating_add(inner.height as i32);
    inner.x >= outer.x && inner.y >= outer.y && i_right <= o_right && i_bottom <= o_bottom
}

fn truncate_text(raw: &str, max_chars: usize) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let mut out = String::new();
    for (idx, ch) in trimmed.chars().enumerate() {
        if idx >= max_chars {
            break;
        }
        out.push(ch);
    }
    Some(out)
}

/// 将 Windows UIA_CONTROLTYPE_ID（50000..=50040）映射为跨平台统一语义角色
pub(crate) fn map_uia_control_type_to_role(control_type_id: i32) -> &'static str {
    match control_type_id {
        50000 => "button",
        50001 => "calendar",
        50002 => "checkbox",
        50003 => "combobox",
        50004 => "edit",
        50005 => "hyperlink",
        50006 => "image",
        50007 => "listItem",
        50008 => "list",
        50009 => "menu",
        50010 => "menuBar",
        50011 => "menuItem",
        50012 => "progressBar",
        50013 => "radio",
        50014 => "scrollBar",
        50015 => "slider",
        50016 => "spinner",
        50017 => "statusBar",
        50018 => "tab",
        50019 => "tabItem",
        50020 => "text",
        50021 => "toolbar",
        50022 => "toolTip",
        50023 => "tree",
        50024 => "treeItem",
        50025 => "custom",
        50026 => "group",
        50027 => "thumb",
        50028 => "dataGrid",
        50029 => "dataItem",
        50030 => "document",
        50031 => "splitButton",
        50032 => "window",
        50033 => "pane",
        50034 => "header",
        50035 => "headerItem",
        50036 => "table",
        50037 => "titleBar",
        50038 => "separator",
        50039 => "semanticZoom",
        50040 => "appBar",
        _ => "unknown",
    }
}

fn is_layout_wrapper_role(role: &str) -> bool {
    matches!(role, "pane" | "group" | "custom" | "unknown")
}

fn is_leaf_prune_role(role: &str) -> bool {
    matches!(role, "text" | "image" | "separator" | "thumb" | "scrollBar" | "toolTip")
}

/// 一次性抓取当前屏幕/视口内可见窗口与 UI 控件树快照
pub(in crate::plugin::gateway) fn capture_ui_tree_snapshot(
    opts: &UiTreeSnapshotOptions,
    default_viewport: window::DisplayRect,
) -> UiTreeSnapshotResult {
    let started = Instant::now();
    let cfg = opts.sanitize(default_viewport);

    #[cfg(target_os = "windows")]
    {
        return capture_ui_tree_snapshot_windows(cfg, started);
    }

    #[cfg(not(target_os = "windows"))]
    {
        let platform = if cfg!(target_os = "macos") {
            "macos"
        } else if cfg!(target_os = "linux") {
            "linux"
        } else {
            "unknown"
        };
        UiTreeSnapshotResult {
            platform: platform.to_string(),
            source: "unsupported".to_string(),
            elapsed_ms: started.elapsed().as_millis() as u64,
            truncated: false,
            viewport: cfg.viewport,
            windows: Vec::new(),
            nodes: Vec::new(),
        }
    }
}

#[cfg(target_os = "windows")]
struct CandidateWindow {
    hwnd: windows_sys::Win32::Foundation::HWND,
    info: DesktopWindowInfo,
    clipped_bounds: window::DisplayRect,
    is_opaque_occluder: bool,
    is_taskbar: bool,
}

#[cfg(target_os = "windows")]
fn collect_candidate_windows_windows(cfg: SanitizedOptions) -> Vec<CandidateWindow> {
    use windows_sys::Win32::Foundation::{BOOL, HWND, LPARAM};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetWindowLongW, GetWindowThreadProcessId, IsIconic, IsWindowVisible,
        GWL_EXSTYLE, WS_EX_LAYERED, WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT,
    };

    use super::window_inspect::{
        win_is_cloaked, win_read_class_name, win_read_process_name, win_read_window_text,
        win_visible_rect,
    };

    struct EnumCtx {
        self_pid: u32,
        cfg: SanitizedOptions,
        items: Vec<CandidateWindow>,
    }

    unsafe extern "system" fn enum_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let ctx = &mut *(lparam as *mut EnumCtx);
        if IsWindowVisible(hwnd) == 0 || IsIconic(hwnd) != 0 || win_is_cloaked(hwnd) {
            return 1;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, &mut pid);
        if pid == 0 || pid == ctx.self_pid {
            return 1;
        }

        let class_name = win_read_class_name(hwnd);
        let is_taskbar =
            class_name == "Shell_TrayWnd" || class_name == "Shell_SecondaryTrayWnd";
        let ex_style = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
        if !is_taskbar {
            if (ex_style & WS_EX_TOOLWINDOW) != 0 {
                return 1;
            }
        } else if !ctx.cfg.include_taskbar {
            return 1;
        }

        let Some(bounds) = win_visible_rect(hwnd) else {
            return 1;
        };
        if bounds.width < 8 || bounds.height < 8 {
            return 1;
        }
        let Some(clipped_bounds) = intersect_rect(bounds, ctx.cfg.viewport) else {
            return 1;
        };
        if clipped_bounds.width < 8 || clipped_bounds.height < 8 {
            return 1;
        }

        let mut title = win_read_window_text(hwnd);
        if title.is_empty() {
            if is_taskbar {
                title = "任务栏".to_string();
            } else {
                return 1;
            }
        }

        // 跳过 Windows 桌面底层壳（Progman / WorkerW）作为普通窗口干扰，保留干净应用窗口与任务栏
        if class_name == "Progman" || class_name == "WorkerW" {
            return 1;
        }

        let z_index = ctx.items.len();
        let is_opaque_occluder =
            !is_taskbar && (ex_style & (WS_EX_LAYERED | WS_EX_TRANSPARENT)) == 0;

        ctx.items.push(CandidateWindow {
            hwnd,
            info: DesktopWindowInfo {
                hwnd: format!("0x{:x}", hwnd as usize),
                title,
                process_name: win_read_process_name(pid),
                bounds,
                z_index,
                is_minimized: false,
            },
            clipped_bounds,
            is_opaque_occluder,
            is_taskbar,
        });
        1
    }

    let mut ctx = EnumCtx {
        self_pid: std::process::id(),
        cfg,
        items: Vec::with_capacity(24),
    };
    unsafe {
        EnumWindows(Some(enum_proc), &mut ctx as *mut EnumCtx as LPARAM);
    }

    // Z-Order 遮挡剔除：若低层窗口完全被单个高层不透明窗口覆盖，则无需遍历其 UIA 树
    let mut occluders: Vec<window::DisplayRect> = Vec::new();
    let mut visible_candidates: Vec<CandidateWindow> = Vec::with_capacity(cfg.max_windows);
    for mut cand in ctx.items {
        if occluders
            .iter()
            .any(|occ| rect_contains(*occ, cand.clipped_bounds))
        {
            continue;
        }
        if cand.is_opaque_occluder {
            occluders.push(cand.clipped_bounds);
        }
        cand.info.z_index = visible_candidates.len();
        visible_candidates.push(cand);
        if visible_candidates.len() >= cfg.max_windows {
            break;
        }
    }
    visible_candidates
}

#[cfg(target_os = "windows")]
fn collect_win32_child_rects_fallback(
    root_hwnd: windows_sys::Win32::Foundation::HWND,
    window_idx: usize,
    parent_idx: i32,
    parent_bounds: window::DisplayRect,
    cfg: SanitizedOptions,
    nodes: &mut Vec<UiTreeNode>,
    deadline: Instant,
    truncated: &mut bool,
) {
    use windows_sys::Win32::Foundation::{BOOL, HWND, LPARAM, RECT};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumChildWindows, GetWindowRect, IsWindowVisible,
    };

    use super::window_inspect::{win_read_class_name, win_read_window_text};

    struct ChildCtx<'a> {
        window_idx: usize,
        parent_idx: i32,
        parent_bounds: window::DisplayRect,
        cfg: SanitizedOptions,
        nodes: &'a mut Vec<UiTreeNode>,
        deadline: Instant,
        truncated: &'a mut bool,
    }

    unsafe extern "system" fn enum_child_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let ctx = &mut *(lparam as *mut ChildCtx<'_>);
        if ctx.nodes.len() >= ctx.cfg.max_nodes || Instant::now() >= ctx.deadline {
            *ctx.truncated = true;
            return 0;
        }
        if IsWindowVisible(hwnd) == 0 {
            return 1;
        }
        let mut rect: RECT = std::mem::zeroed();
        if GetWindowRect(hwnd, &mut rect) == 0 {
            return 1;
        }
        let rw = rect.right.saturating_sub(rect.left);
        let rh = rect.bottom.saturating_sub(rect.top);
        if rw <= 0 || rh <= 0 {
            return 1;
        }
        let raw = window::DisplayRect {
            x: rect.left,
            y: rect.top,
            width: rw as u32,
            height: rh as u32,
        };
        let Some(clipped) = intersect_rect(raw, ctx.parent_bounds) else {
            return 1;
        };
        if clipped.width < ctx.cfg.min_size || clipped.height < ctx.cfg.min_size {
            return 1;
        }
        if clipped == ctx.parent_bounds {
            return 1;
        }
        let id = ctx.nodes.len();
        let (name, class_name) = if ctx.cfg.include_names {
            (
                truncate_text(&win_read_window_text(hwnd), 120),
                truncate_text(&win_read_class_name(hwnd), 80),
            )
        } else {
            (None, None)
        };
        ctx.nodes.push(UiTreeNode {
            id,
            parent_idx: ctx.parent_idx,
            window_idx: ctx.window_idx,
            depth: 1,
            bounds: clipped,
            role: "pane".to_string(),
            control_type_id: None,
            name,
            class_name,
        });
        1
    }

    let mut ctx = ChildCtx {
        window_idx,
        parent_idx,
        parent_bounds,
        cfg,
        nodes,
        deadline,
        truncated,
    };
    unsafe {
        EnumChildWindows(root_hwnd, Some(enum_child_proc), &mut ctx as *mut ChildCtx<'_> as LPARAM);
    }
}

#[cfg(target_os = "windows")]
fn capture_ui_tree_snapshot_windows(
    cfg: SanitizedOptions,
    started: Instant,
) -> UiTreeSnapshotResult {
    use std::collections::VecDeque;

    use windows::Win32::Foundation::HWND as WinHwnd;
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER,
        COINIT_MULTITHREADED,
    };
    use windows::Win32::UI::Accessibility::{
        CUIAutomation, IUIAutomation, IUIAutomationCacheRequest, IUIAutomationElement,
        TreeScope, TreeScope_Children, TreeScope_Element, UIA_BoundingRectanglePropertyId,
        UIA_ClassNamePropertyId, UIA_ControlTypePropertyId, UIA_IsOffscreenPropertyId,
        UIA_NamePropertyId,
    };

    struct ComGuard(bool);
    impl Drop for ComGuard {
        fn drop(&mut self) {
            if self.0 {
                unsafe { CoUninitialize() };
            }
        }
    }

    let deadline = started + Duration::from_millis(cfg.timeout_ms);
    let candidates = collect_candidate_windows_windows(cfg);
    let windows_out: Vec<DesktopWindowInfo> = candidates.iter().map(|c| c.info.clone()).collect();
    let mut nodes: Vec<UiTreeNode> = Vec::with_capacity(cfg.max_nodes.min(512));
    let mut truncated = false;
    let mut used_uia = false;

    unsafe {
        let hr = CoInitializeEx(None, COINIT_MULTITHREADED);
        let _guard = ComGuard(hr.is_ok());

        let uia_opt: Option<(IUIAutomation, IUIAutomationCacheRequest)> = (|| {
            let uia: IUIAutomation =
                CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).ok()?;
            let req: IUIAutomationCacheRequest = uia.CreateCacheRequest().ok()?;
            req.AddProperty(UIA_BoundingRectanglePropertyId).ok()?;
            req.AddProperty(UIA_ControlTypePropertyId).ok()?;
            req.AddProperty(UIA_IsOffscreenPropertyId).ok()?;
            if cfg.include_names {
                let _ = req.AddProperty(UIA_NamePropertyId);
                let _ = req.AddProperty(UIA_ClassNamePropertyId);
            }
            req.SetTreeScope(TreeScope(TreeScope_Element.0 | TreeScope_Children.0))
                .ok()?;
            if let Ok(cond) = uia.ControlViewCondition() {
                let _ = req.SetTreeFilter(&cond);
            }
            Some((uia, req))
        })();

        // 预先注册所有顶层窗口根节点（保持精确 Z-Order window_idx 与 root_id 对应）
        let mut root_ids: Vec<usize> = Vec::with_capacity(candidates.len());
        for (win_idx, cand) in candidates.iter().enumerate() {
            if nodes.len() >= cfg.max_nodes {
                truncated = true;
                break;
            }
            let root_id = nodes.len();
            nodes.push(UiTreeNode {
                id: root_id,
                parent_idx: -1,
                window_idx: win_idx,
                depth: 0,
                bounds: cand.clipped_bounds,
                role: "window".to_string(),
                control_type_id: Some(50032),
                name: if cfg.include_names {
                    truncate_text(&cand.info.title, 120)
                } else {
                    None
                },
                class_name: None,
            });
            root_ids.push(root_id);
        }

        // 优先遍历真实应用窗口，任务栏（Shell_TrayWnd / Shell_SecondaryTrayWnd）放最后：
        // 避免 Windows 11 副屏任务栏 XAML UIA 耗时 600ms+ 饿死全部应用窗口，同时不让任务栏抢占完整深度预算！
        let mut app_indices: Vec<usize> = Vec::with_capacity(root_ids.len());
        let mut tb_indices: Vec<usize> = Vec::with_capacity(2);
        for win_idx in 0..root_ids.len() {
            if candidates[win_idx].is_taskbar {
                tb_indices.push(win_idx);
            } else {
                app_indices.push(win_idx);
            }
        }
        let total_app_windows = app_indices.len();
        let mut traverse_order: Vec<(usize, bool, usize)> = Vec::with_capacity(root_ids.len());
        for (app_rank, win_idx) in app_indices.into_iter().enumerate() {
            traverse_order.push((win_idx, false, app_rank));
        }
        for (tb_rank, win_idx) in tb_indices.into_iter().enumerate() {
            traverse_order.push((win_idx, true, tb_rank));
        }

        for (win_idx, is_taskbar, rank) in traverse_order {
            let cand = &candidates[win_idx];
            let root_id = root_ids[win_idx];
            if nodes.len() >= cfg.max_nodes {
                truncated = true;
                break;
            }
            let now = Instant::now();
            if now >= deadline {
                truncated = true;
                break;
            }
            let remaining_ms = deadline.saturating_duration_since(now).as_millis() as u64;
            if is_taskbar && remaining_ms < 30 {
                continue;
            }

            // 单窗口软时间片：确保多屏前景窗口（如主屏微信 + 副屏 Edge）均能分得充足预算，
            // 不会被单个慢速窗口耗尽全局 budget。
            let win_budget_ms = if is_taskbar {
                remaining_ms.min(35)
            } else {
                let rem_apps = total_app_windows.saturating_sub(rank).max(1) as u64;
                let fair = remaining_ms / rem_apps;
                fair.max(110).min(180).min(remaining_ms)
            };
            let win_deadline = (now + Duration::from_millis(win_budget_ms)).min(deadline);

            let before_count = nodes.len();
            let win_dpi_ratio = super::window_inspect::win_dpi_ratio_for_hwnd(cand.hwnd);

            if let Some((ref uia, ref cache_req)) = uia_opt {
                if let Ok(root_elem) =
                    uia.ElementFromHandleBuildCache(WinHwnd(cand.hwnd as _), cache_req)
                {
                    used_uia = true;
                    // 多屏环境下前 4 个未遮挡应用窗口均给予完整深度预算，确保各屏前景窗口都能穿透到列表项；
                    // 任务栏与更深层背景窗口收窄深度，防止浪费节点预算。
                    let win_max_depth = if is_taskbar {
                        cfg.max_depth.min(4)
                    } else if rank < 4 {
                        cfg.max_depth
                    } else {
                        cfg.max_depth.min(8)
                    };
                    // BFS 队列：(元素, 父节点在 nodes 中的下标, 有效深度, 实际步数防环, 父节点裁剪矩形, 是否已缓存子列表, 混合DPI原点平移)
                    let mut queue: VecDeque<(
                        IUIAutomationElement,
                        i32,
                        u8,
                        u8,
                        window::DisplayRect,
                        bool,
                        (i32, i32),
                    )> = VecDeque::with_capacity(64);
                    queue.push_back((
                        root_elem,
                        root_id as i32,
                        0,
                        0,
                        cand.clipped_bounds,
                        true,
                        (0, 0),
                    ));

                    let max_raw_steps: u8 = if is_taskbar {
                        16
                    } else if rank < 4 {
                        96
                    } else {
                        48
                    };
                    while let Some((
                        elem,
                        parent_idx,
                        depth,
                        raw_steps,
                        parent_bounds,
                        children_cached,
                        cur_offset,
                    )) = queue.pop_front()
                    {
                        if nodes.len() >= cfg.max_nodes || Instant::now() >= win_deadline {
                            truncated = true;
                            break;
                        }
                        if depth >= win_max_depth || raw_steps >= max_raw_steps {
                            continue;
                        }

                        let cached_parent = if children_cached {
                            elem
                        } else {
                            match elem.BuildUpdatedCache(cache_req) {
                                Ok(updated) => updated,
                                Err(_) => continue,
                            }
                        };

                        let Ok(children) = cached_parent.GetCachedChildren() else {
                            continue;
                        };
                        let count = children.Length().unwrap_or(0);
                        for i in 0..count {
                            if nodes.len() >= cfg.max_nodes || Instant::now() >= win_deadline {
                                truncated = true;
                                break;
                            }
                            let Ok(child) = children.GetElement(i) else {
                                continue;
                            };

                            if !cfg.include_offscreen {
                                if let Ok(offscreen) = child.CachedIsOffscreen() {
                                    if offscreen.as_bool() {
                                        continue;
                                    }
                                }
                            }

                            let Ok(rect) = child.CachedBoundingRectangle() else {
                                continue;
                            };
                            let cw = rect.right.saturating_sub(rect.left);
                            let ch = rect.bottom.saturating_sub(rect.top);
                            if cw <= 0 || ch <= 0 {
                                continue;
                            }
                            let ctrl_type_id = child
                                .CachedControlType()
                                .map(|ct| ct.0)
                                .unwrap_or(0);
                            let role = map_uia_control_type_to_role(ctrl_type_id);
                            let raw_rect = window::DisplayRect {
                                x: rect.left,
                                y: rect.top,
                                width: cw as u32,
                                height: ch as u32,
                            };
                            let child_offset = if cur_offset == (0, 0) && role == "document" {
                                super::window_inspect::detect_document_origin_offset(
                                    raw_rect,
                                    parent_bounds,
                                    win_dpi_ratio,
                                )
                            } else {
                                cur_offset
                            };
                            let adjusted_rect = window::DisplayRect {
                                x: raw_rect.x.saturating_add(child_offset.0),
                                y: raw_rect.y.saturating_add(child_offset.1),
                                width: raw_rect.width,
                                height: raw_rect.height,
                            };
                            let Some(clipped) = intersect_rect(adjusted_rect, parent_bounds) else {
                                continue;
                            };
                            if clipped.width < cfg.min_size || clipped.height < cfg.min_size {
                                continue;
                            }

                            let next_depth = depth.saturating_add(1);
                            let next_raw_steps = raw_steps.saturating_add(1);

                            // 若子节点与父节点尺寸近乎一致（>= 95%）且仅为纯布局容器（pane/group/custom），跳过冗余节点且不消耗有效深度
                            let parent_area = (parent_bounds.width as u64)
                                .saturating_mul(parent_bounds.height as u64);
                            let child_area = (clipped.width as u64)
                                .saturating_mul(clipped.height as u64);
                            let near_same_bounds = clipped == parent_bounds
                                || (parent_area > 0
                                    && child_area.saturating_mul(100)
                                        >= parent_area.saturating_mul(95));
                            if near_same_bounds && is_layout_wrapper_role(role) {
                                if depth < win_max_depth && next_raw_steps < max_raw_steps {
                                    queue.push_back((
                                        child,
                                        parent_idx,
                                        depth,
                                        next_raw_steps,
                                        clipped,
                                        false,
                                        child_offset,
                                    ));
                                }
                                continue;
                            }

                            let node_id = nodes.len();
                            let (name, class_name) = if cfg.include_names {
                                (
                                    child
                                        .CachedName()
                                        .ok()
                                        .and_then(|s| truncate_text(&s.to_string(), 120)),
                                    child
                                        .CachedClassName()
                                        .ok()
                                        .and_then(|s| truncate_text(&s.to_string(), 80)),
                                )
                            } else {
                                (None, None)
                            };

                            nodes.push(UiTreeNode {
                                id: node_id,
                                parent_idx,
                                window_idx: win_idx,
                                depth: next_depth,
                                bounds: clipped,
                                role: role.to_string(),
                                control_type_id: if ctrl_type_id > 0 {
                                    Some(ctrl_type_id)
                                } else {
                                    None
                                },
                                name,
                                class_name,
                            });

                            if next_depth < win_max_depth
                                && next_raw_steps < max_raw_steps
                                && !is_leaf_prune_role(role)
                            {
                                queue.push_back((
                                    child,
                                    node_id as i32,
                                    next_depth,
                                    next_raw_steps,
                                    clipped,
                                    false,
                                    child_offset,
                                ));
                            }
                        }
                    }
                }
            }

            // 若 UIA 对该窗口未产出任何子节点（如老旧自绘/Win32 子控件窗口），回退 EnumChildWindows 补充
            if nodes.len() == before_count
                && nodes.len() < cfg.max_nodes
                && Instant::now() < win_deadline
            {
                collect_win32_child_rects_fallback(
                    cand.hwnd,
                    win_idx,
                    root_id as i32,
                    cand.clipped_bounds,
                    cfg,
                    &mut nodes,
                    win_deadline,
                    &mut truncated,
                );
            }
        }
    }

    UiTreeSnapshotResult {
        platform: "windows".to_string(),
        source: if used_uia { "uia" } else { "win32" }.to_string(),
        elapsed_ms: started.elapsed().as_millis() as u64,
        truncated,
        viewport: cfg.viewport,
        windows: windows_out,
        nodes,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn intersect_and_contains_geometry_work() {
        let viewport = window::DisplayRect {
            x: 0,
            y: 0,
            width: 1920,
            height: 1080,
        };
        let partially_outside = window::DisplayRect {
            x: -50,
            y: 100,
            width: 200,
            height: 300,
        };
        let clipped = intersect_rect(partially_outside, viewport).unwrap();
        assert_eq!(
            clipped,
            window::DisplayRect {
                x: 0,
                y: 100,
                width: 150,
                height: 300,
            }
        );
        assert!(rect_contains(viewport, clipped));
        assert!(!rect_contains(clipped, viewport));
        assert!(intersect_rect(
            viewport,
            window::DisplayRect {
                x: 1920,
                y: 0,
                width: 100,
                height: 100
            }
        )
        .is_none());
    }

    #[test]
    fn options_sanitize_clamps_bounds() {
        let default_vp = window::DisplayRect {
            x: 0,
            y: 0,
            width: 2560,
            height: 1440,
        };
        let opts = UiTreeSnapshotOptions {
            max_windows: Some(999),
            max_depth: Some(0),
            max_nodes: Some(10),
            timeout_ms: Some(5),
            min_size: Some(200),
            ..Default::default()
        };
        let s = opts.sanitize(default_vp);
        assert_eq!(s.max_windows, 32);
        assert_eq!(s.max_depth, 1);
        assert_eq!(s.max_nodes, 64);
        assert_eq!(s.timeout_ms, 20);
        assert_eq!(s.min_size, 64);
        assert!(s.include_taskbar);
        assert!(!s.include_names);
    }

    #[test]
    fn uia_control_type_mapping_covers_core_roles() {
        assert_eq!(map_uia_control_type_to_role(50000), "button");
        assert_eq!(map_uia_control_type_to_role(50006), "image");
        assert_eq!(map_uia_control_type_to_role(50020), "text");
        assert_eq!(map_uia_control_type_to_role(50032), "window");
        assert_eq!(map_uia_control_type_to_role(50033), "pane");
        assert_eq!(map_uia_control_type_to_role(99999), "unknown");
    }
}
