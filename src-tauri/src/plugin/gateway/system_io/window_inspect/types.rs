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
    /// 命中元素自身的跨平台归一化语义角色（如 hyperlink / listItem / button / text / group）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
    /// 命中元素自身的平台原生控件类型 ID（Windows 下为 UIA_CONTROLTYPE_ID）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub control_type_id: Option<i32>,
    /// 可选：从命中元素向上追溯的可见祖先链矩形（仅 includeAncestors=true 时返回）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ancestors: Option<Vec<ElementCandidateRect>>,
    /// 可选：同父级（或最近多子项容器）的可见兄弟节点矩形（仅 includeSiblings=true 时返回）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub siblings: Option<Vec<ElementCandidateRect>>,
}

/// 跨平台语义角色精细度（用于同面积重叠节点择优：交互/叶子控件 > 结构容器 > 纯布局壳层）
pub(in crate::plugin::gateway::system_io) fn role_specificity(role: &str) -> u8 {
    match role {
        "text" | "image" | "button" | "splitButton" | "hyperlink" | "listItem" | "treeItem"
        | "dataItem" | "menuItem" | "tabItem" | "edit" | "combobox" | "checkbox" | "radio"
        | "slider" | "spinner" | "headerItem" | "progressBar" => 2,
        "list" | "tree" | "table" | "dataGrid" | "toolbar" | "menu" | "menuBar" | "tab"
        | "header" | "titleBar" | "statusBar" | "appBar" | "document" => 1,
        _ => 0,
    }
}

/// 当 UIA 下钻最终停留在纵向列表容器（如网页侧边栏任务列表）且光标位于某行右侧留白处时，
/// 检查容器内是否存在 >= 3 个纵向整齐排列、左对齐且不重叠的可见行项；
/// 若光标 Y 落在唯一一行的纵向区间内，推导对齐容器内边距的整行矩形与全部同行兄弟矩形。
pub(in crate::plugin::gateway::system_io) fn infer_vertical_list_row_at_point(
    container_bounds: window::DisplayRect,
    container_role: &str,
    children: &[ElementCandidateRect],
    x: i32,
    y: i32,
) -> Option<(window::DisplayRect, Vec<ElementCandidateRect>)> {
    let c_right = container_bounds.x.saturating_add(container_bounds.width as i32);
    let c_bottom = container_bounds.y.saturating_add(container_bounds.height as i32);
    if x < container_bounds.x || x >= c_right || y < container_bounds.y || y >= c_bottom {
        return None;
    }
    let is_explicit_list = matches!(
        container_role,
        "list" | "tree" | "menu" | "dataGrid" | "table"
    );
    if !is_explicit_list {
        if container_bounds.width > 640
            || !matches!(container_role, "group" | "pane" | "custom" | "unknown")
        {
            return None;
        }
    }
    if container_bounds.height < 80 || children.len() < 3 {
        return None;
    }

    let mut valid: Vec<(i32, i32, i32, i32)> = Vec::with_capacity(children.len());
    for ch in children {
        let r_role = ch.role.as_deref().unwrap_or("");
        if matches!(r_role, "scrollBar" | "separator" | "thumb" | "toolTip" | "window") {
            continue;
        }
        let b = ch.bounds;
        if b.width < 16 || b.height < 14 || b.height > 120 {
            continue;
        }
        if b.height.saturating_mul(2) >= container_bounds.height {
            continue;
        }
        let bx2 = b.x.saturating_add(b.width as i32);
        let by2 = b.y.saturating_add(b.height as i32);
        valid.push((b.x, b.y, bx2, by2));
    }
    if valid.len() < 3 {
        return None;
    }
    valid.sort_by_key(|&(x1, y1, _, _)| (y1, x1));

    let mut bands: Vec<(i32, i32, i32, i32)> = Vec::with_capacity(valid.len());
    for (x1, y1, x2, y2) in valid {
        if let Some(last) = bands.last_mut() {
            let ov = last.3.min(y2).saturating_sub(last.1.max(y1));
            let min_h = (last.3 - last.1).min(y2 - y1).max(1);
            let merged_h = last.3.max(y2).saturating_sub(last.1.min(y1));
            if ov.saturating_mul(2) >= min_h && merged_h <= 120 {
                last.0 = last.0.min(x1);
                last.1 = last.1.min(y1);
                last.2 = last.2.max(x2);
                last.3 = last.3.max(y2);
                continue;
            }
        }
        bands.push((x1, y1, x2, y2));
    }
    if bands.len() < 3 {
        return None;
    }

    let mut xs: Vec<i32> = bands.iter().map(|b| b.0).collect();
    xs.sort_unstable();
    let med_x = xs[xs.len() / 2];

    let mut aligned: Vec<(i32, i32, i32, i32)> = Vec::with_capacity(bands.len());
    let mut prev_bottom = i32::MIN;
    for b in bands {
        let bh = b.3.saturating_sub(b.1);
        if bh < 16 || bh > 120 {
            continue;
        }
        if (b.0 - med_x).abs() <= 36 && b.1 >= prev_bottom.saturating_sub(6) {
            prev_bottom = prev_bottom.max(b.3);
            aligned.push(b);
        }
    }
    if aligned.len() < 3 {
        return None;
    }

    let mut hit_idx: Option<usize> = None;
    let mut best_center_dist = i32::MAX;
    for (idx, &(_, y1, _, y2)) in aligned.iter().enumerate() {
        if y >= y1.saturating_sub(3) && y < y2.saturating_add(3) {
            let cy = y1.saturating_add(y2) / 2;
            let d = (y - cy).abs();
            if d < best_center_dist {
                best_center_dist = d;
                hit_idx = Some(idx);
            }
        }
    }
    let hit_i = hit_idx?;

    let left_inset = med_x.saturating_sub(container_bounds.x).clamp(0, 24);
    let base_left = container_bounds.x.saturating_add(left_inset);
    let base_right = c_right.saturating_sub(left_inset);

    let make_row_rect = |band: (i32, i32, i32, i32), ensure_x: bool| -> Option<window::DisplayRect> {
        let mut rx1 = base_left.min(band.0).max(container_bounds.x);
        let mut rx2 = base_right.max(band.2).min(c_right);
        if ensure_x {
            if x < rx1 {
                rx1 = container_bounds.x;
            }
            if x >= rx2 {
                rx2 = c_right;
            }
        }
        let ry1 = band.1.max(container_bounds.y);
        let ry2 = band.3.min(c_bottom);
        let rw = rx2.saturating_sub(rx1);
        let rh = ry2.saturating_sub(ry1);
        if rw < 32 || rh < 16 {
            return None;
        }
        Some(window::DisplayRect {
            x: rx1,
            y: ry1,
            width: rw as u32,
            height: rh as u32,
        })
    };

    let matched_rect = make_row_rect(aligned[hit_i], true)?;
    let mut siblings = Vec::with_capacity(aligned.len().saturating_sub(1));
    for (idx, &band) in aligned.iter().enumerate() {
        if idx == hit_i {
            continue;
        }
        if let Some(r) = make_row_rect(band, false) {
            siblings.push(ElementCandidateRect {
                bounds: r,
                role: Some("listItem".to_string()),
                control_type_id: Some(50007),
                depth_offset: 0,
            });
        }
    }
    Some((matched_rect, siblings))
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

/// 纠正异构多屏混合 DPI 下 Chromium/Edge/Electron `Document` 节点（CT=50030）原点偏移：
/// Chromium 在副屏 DPI 与主屏不同时，会将 `Document` 及其后代坐标的原点 `(x, y)` 乘以 `primary_dpi / monitor_dpi`，
/// 但宽高与内部相对偏移保持 1.0x 物理像素，导致 `intersect_rect` 裁掉左侧边栏、点命中偏离千余像素。
pub(in crate::plugin::gateway::system_io) fn detect_document_origin_offset(
    doc_rect: window::DisplayRect,
    parent_rect: window::DisplayRect,
    dpi_ratio: Option<f64>,
) -> (i32, i32) {
    if doc_rect.width == 0
        || doc_rect.height == 0
        || parent_rect.width == 0
        || parent_rect.height == 0
    {
        return (0, 0);
    }
    let p_right = parent_rect.x.saturating_add(parent_rect.width as i32);
    let p_bottom = parent_rect.y.saturating_add(parent_rect.height as i32);
    let d_right = doc_rect.x.saturating_add(doc_rect.width as i32);
    let d_bottom = doc_rect.y.saturating_add(doc_rect.height as i32);

    if doc_rect.x >= parent_rect.x.saturating_sub(16)
        && doc_rect.y >= parent_rect.y.saturating_sub(16)
        && d_right <= p_right.saturating_add(16)
        && d_bottom <= p_bottom.saturating_add(16)
    {
        return (0, 0);
    }

    let fits_parent = |ex: i32, ey: i32| -> bool {
        let er = ex.saturating_add(doc_rect.width as i32);
        let eb = ey.saturating_add(doc_rect.height as i32);
        ex >= parent_rect.x.saturating_sub(24)
            && ey >= parent_rect.y.saturating_sub(24)
            && er <= p_right.saturating_add(24)
            && eb <= p_bottom.saturating_add(24)
    };

    if let Some(ratio) = dpi_ratio {
        if ratio.is_finite() && (ratio - 1.0).abs() > 0.01 {
            let est_x = (doc_rect.x as f64 / ratio).round() as i32;
            let est_y = (doc_rect.y as f64 / ratio).round() as i32;
            if fits_parent(est_x, est_y) {
                return (
                    est_x.saturating_sub(doc_rect.x),
                    est_y.saturating_sub(doc_rect.y),
                );
            }
            let alt_x = (doc_rect.x as f64 * ratio).round() as i32;
            let alt_y = (doc_rect.y as f64 * ratio).round() as i32;
            if fits_parent(alt_x, alt_y) {
                return (
                    alt_x.saturating_sub(doc_rect.x),
                    alt_y.saturating_sub(doc_rect.y),
                );
            }
        }
    }

    if doc_rect.width <= parent_rect.width.saturating_add(24)
        && doc_rect.height <= parent_rect.height.saturating_add(24)
        && (doc_rect.width as u64).saturating_mul(10)
            >= (parent_rect.width as u64).saturating_mul(9)
        && (doc_rect.height as u64).saturating_mul(10)
            >= (parent_rect.height as u64).saturating_mul(9)
    {
        let est_x = parent_rect
            .x
            .saturating_add(((parent_rect.width as i32 - doc_rect.width as i32) / 2).max(0));
        let est_y = parent_rect.y;
        return (
            est_x.saturating_sub(doc_rect.x),
            est_y.saturating_sub(doc_rect.y),
        );
    }

    (0, 0)
}
