//! 通用宿主 UI 探测服务（`UiProbeService`）：
//! - **P0-2 常驻 UIA 工作线程**：进程内只初始化一次 `CoInitializeEx` / `IUIAutomation` / `CacheRequest`，
//!   并通过 `latest-wins` 单槽队列自动丢弃过期鼠标坐标，彻底消除重复 COM 初始化与积压卡顿。
//! - **P1 内存空间索引**：将 `UiTreeSnapshotResult` 扁平化并按 `(window_idx asc, area asc)` 排序，
//!   鼠标移动时纯内存微秒级 hit-test（零跨进程 COM 往返），未命中时再按需回退常驻 UIA 线程。
//! - **P2 通用复用**：面向截图、取色器、窗口吸附、元素拾取、自动化/辅助功能插件统一提供底座能力。

use std::collections::HashMap;
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::window;

use super::uia_snapshot::{UiTreeNode, UiTreeSnapshotResult};
#[cfg(not(target_os = "windows"))]
use super::window_inspect::inspect_element_at;
use super::window_inspect::{
    dedup_candidate_rects, infer_vertical_list_row_at_point, role_specificity, DesktopWindowInfo,
    ElementCandidateRect, ElementRectInfo, InspectElementOptions,
};

struct PendingProbe {
    x: i32,
    y: i32,
    opts: InspectElementOptions,
    reply: Sender<Option<ElementRectInfo>>,
}

struct LatestWinsSlot {
    pending: Mutex<Option<PendingProbe>>,
    cvar: Condvar,
}

impl LatestWinsSlot {
    fn new() -> Self {
        Self {
            pending: Mutex::new(None),
            cvar: Condvar::new(),
        }
    }

    fn submit(&self, req: PendingProbe) {
        let mut guard = self.pending.lock().unwrap_or_else(|e| e.into_inner());
        // 丢弃尚未开始执行的旧请求（其 reply Sender 被 drop，等待方立即收到 RecvError -> None）
        if let Some(stale) = guard.replace(req) {
            drop(stale);
        }
        self.cvar.notify_one();
    }

    fn take_blocking(&self) -> PendingProbe {
        let mut guard = self.pending.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            if let Some(req) = guard.take() {
                return req;
            }
            guard = self.cvar.wait(guard).unwrap_or_else(|e| e.into_inner());
        }
    }

    #[cfg(target_os = "windows")]
    fn take_with_idle_timeout(&self, idle_timeout: std::time::Duration) -> Option<PendingProbe> {
        let mut guard = self.pending.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(req) = guard.take() {
            return Some(req);
        }
        let (mut guard, _) = self
            .cvar
            .wait_timeout(guard, idle_timeout)
            .unwrap_or_else(|e| e.into_inner());
        guard.take()
    }
}

struct PersistentUiaWorker {
    slot: Arc<LatestWinsSlot>,
}

fn uia_worker() -> &'static PersistentUiaWorker {
    static WORKER: OnceLock<PersistentUiaWorker> = OnceLock::new();
    WORKER.get_or_init(|| {
        let slot = Arc::new(LatestWinsSlot::new());
        let slot_bg = Arc::clone(&slot);
        let _ = std::thread::Builder::new()
            .name("lukit-ui-probe".to_string())
            .spawn(move || {
                #[cfg(target_os = "windows")]
                run_windows_uia_worker(slot_bg);
                #[cfg(not(target_os = "windows"))]
                run_generic_worker(slot_bg);
            });
        PersistentUiaWorker { slot }
    })
}

#[cfg(not(target_os = "windows"))]
fn run_generic_worker(slot: Arc<LatestWinsSlot>) {
    loop {
        let req = slot.take_blocking();
        let res = inspect_element_at(req.x, req.y, &req.opts);
        let _ = req.reply.send(res);
    }
}

#[cfg(target_os = "windows")]
fn run_windows_uia_worker(slot: Arc<LatestWinsSlot>) {
    use std::time::Duration;
    use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};

    const UIA_IDLE_RELEASE_TIMEOUT: Duration = Duration::from_secs(300);

    // 线程内按需初始化 COM / IUIAutomation / CacheRequest，连续探测复用，空闲 5 分钟后自动释放
    let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    let _com_ok = hr.is_ok();
    let mut warm_uia: Option<super::window_inspect::WarmUiaContext> = None;

    loop {
        let req_opt = if warm_uia.is_some() {
            slot.take_with_idle_timeout(UIA_IDLE_RELEASE_TIMEOUT)
        } else {
            Some(slot.take_blocking())
        };
        let Some(req) = req_opt else {
            warm_uia = None;
            continue;
        };
        if warm_uia.is_none() {
            warm_uia = super::window_inspect::WarmUiaContext::new();
        }
        let res = super::window_inspect::inspect_element_at_with_uia(
            req.x,
            req.y,
            &req.opts,
            warm_uia.as_ref(),
        );
        let _ = req.reply.send(res);
    }

    #[allow(unreachable_code)]
    if _com_ok {
        unsafe { CoUninitialize() };
    }
}

/// 通过常驻 UIA 工作线程执行 `latest-wins` 探测：
/// 快速连续调用时，过期请求会被新坐标覆盖并立即返回 `None`，避免队列积压。
pub(in crate::plugin::gateway) fn probe_element_at_latest(
    x: i32,
    y: i32,
    opts: InspectElementOptions,
) -> Option<ElementRectInfo> {
    let (tx, rx) = mpsc::channel();
    uia_worker().slot.submit(PendingProbe {
        x,
        y,
        opts,
        reply: tx,
    });
    rx.recv().ok().flatten()
}

/// 快照内预排序节点条目（按 `window_idx` 升序、`area` 升序、语义精细度降序、深度降序排列）
struct IndexedNode {
    node_idx: usize,
    window_idx: usize,
    area: u64,
    specificity: u8,
    depth: u8,
    bounds: window::DisplayRect,
}

pub(in crate::plugin::gateway) struct StoredSnapshotMeta {
    pub snapshot_id: String,
    pub node_count: usize,
    pub window_count: usize,
    pub elapsed_ms: u64,
    pub source: String,
    pub truncated: bool,
}

pub(in crate::plugin::gateway) struct SnapshotHitResult {
    pub snapshot_id: String,
    pub element: ElementRectInfo,
    pub role: String,
    pub truncated: bool,
}

pub(in crate::plugin::gateway) fn is_coarse_container_role(role: &str) -> bool {
    matches!(
        role,
        "window"
            | "document"
            | "pane"
            | "group"
            | "list"
            | "custom"
            | "tree"
            | "dataGrid"
            | "table"
            | "unknown"
    )
}

struct IndexedUiSnapshot {
    snapshot_id: String,
    truncated: bool,
    windows: Vec<DesktopWindowInfo>,
    nodes: Vec<UiTreeNode>,
    sorted_indices: Vec<IndexedNode>,
}

fn snapshot_store() -> &'static Mutex<HashMap<String, IndexedUiSnapshot>> {
    static STORE: OnceLock<Mutex<HashMap<String, IndexedUiSnapshot>>> = OnceLock::new();
    STORE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn rect_contains(r: &window::DisplayRect, x: i32, y: i32) -> bool {
    let right = r.x.saturating_add(r.width as i32);
    let bottom = r.y.saturating_add(r.height as i32);
    r.width > 0 && r.height > 0 && x >= r.x && x < right && y >= r.y && y < bottom
}

/// 将采集到的 `UiTreeSnapshotResult` 建立内存空间索引并按插件隔离缓存
pub(in crate::plugin::gateway) fn store_ui_snapshot(
    plugin_id: &str,
    snapshot: UiTreeSnapshotResult,
) -> StoredSnapshotMeta {
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let snapshot_id = format!("uisnap-{ts}");
    let node_count = snapshot.nodes.len();
    let window_count = snapshot.windows.len();
    let elapsed_ms = snapshot.elapsed_ms;
    let source = snapshot.source;
    let truncated = snapshot.truncated;

    let mut sorted_indices: Vec<IndexedNode> = snapshot
        .nodes
        .iter()
        .enumerate()
        .filter(|(_, n)| n.bounds.width > 0 && n.bounds.height > 0)
        .map(|(idx, n)| IndexedNode {
            node_idx: idx,
            window_idx: n.window_idx,
            area: (n.bounds.width as u64).saturating_mul(n.bounds.height as u64),
            specificity: role_specificity(&n.role),
            depth: n.depth,
            bounds: n.bounds,
        })
        .collect();
    // Z-Order 最前窗口优先；同窗口内面积最小优先；同面积优先高语义控件（如 hyperlink/listItem 优先于同尺寸 group）与更深层节点
    sorted_indices.sort_by_key(|item| {
        (
            item.window_idx,
            item.area,
            std::cmp::Reverse(item.specificity),
            std::cmp::Reverse(item.depth),
        )
    });

    let entry = IndexedUiSnapshot {
        snapshot_id: snapshot_id.clone(),
        truncated,
        windows: snapshot.windows,
        nodes: snapshot.nodes,
        sorted_indices,
    };

    if let Ok(mut map) = snapshot_store().lock() {
        map.insert(plugin_id.to_string(), entry);
    }

    StoredSnapshotMeta {
        snapshot_id,
        node_count,
        window_count,
        elapsed_ms,
        source,
        truncated,
    }
}

/// 纯内存微秒级 hit-test：零跨进程 COM 往返，直接返回 Z-Order 最前且面积最小的命中节点
pub(in crate::plugin::gateway) fn hit_test_snapshot(
    plugin_id: &str,
    x: i32,
    y: i32,
    include_ancestors: bool,
    max_ancestors: usize,
    include_siblings: bool,
    max_siblings: usize,
) -> Option<SnapshotHitResult> {
    let map = snapshot_store().lock().ok()?;
    let snap = map.get(plugin_id)?;

    let hit = snap
        .sorted_indices
        .iter()
        .find(|item| rect_contains(&item.bounds, x, y))?;
    let node = snap.nodes.get(hit.node_idx)?;
    let win = snap.windows.get(node.window_idx);

    let mut final_bounds = node.bounds;
    let mut final_role = node.role.clone();
    let mut final_ct_id = node.control_type_id;
    let mut promoted_container_anc: Option<ElementCandidateRect> = None;
    let mut inferred_siblings: Option<Vec<ElementCandidateRect>> = None;

    // 若命中快照中的粗粒度列表容器，且其直接子节点构成整齐纵向列表，则在光标所处行留白处推导精确列表行
    if is_coarse_container_role(&node.role) {
        let hit_id = hit.node_idx as i32;
        let direct_children: Vec<ElementCandidateRect> = snap
            .nodes
            .iter()
            .filter(|n| n.parent_idx == hit_id && n.window_idx == node.window_idx)
            .map(|n| ElementCandidateRect {
                bounds: n.bounds,
                role: Some(n.role.clone()),
                control_type_id: n.control_type_id,
                depth_offset: 0,
            })
            .collect();
        if let Some((row_rect, row_sibs)) =
            infer_vertical_list_row_at_point(node.bounds, &node.role, &direct_children, x, y)
        {
            promoted_container_anc = Some(ElementCandidateRect {
                bounds: node.bounds,
                role: Some(node.role.clone()),
                control_type_id: node.control_type_id,
                depth_offset: -1,
            });
            final_bounds = row_rect;
            final_role = "listItem".to_string();
            final_ct_id = Some(50007);
            inferred_siblings = Some(row_sibs);
        }
    }

    let ancestors = if include_ancestors && max_ancestors > 0 {
        let mut list = Vec::new();
        let mut offset = -1i32;
        if let Some(c_anc) = promoted_container_anc {
            list.push(c_anc);
            offset = -2;
        }
        let mut cur_parent = node.parent_idx;
        while cur_parent >= 0 && list.len() < max_ancestors {
            let Some(pnode) = snap.nodes.get(cur_parent as usize) else {
                break;
            };
            list.push(ElementCandidateRect {
                bounds: pnode.bounds,
                role: Some(pnode.role.clone()),
                control_type_id: pnode.control_type_id,
                depth_offset: offset,
            });
            cur_parent = pnode.parent_idx;
            offset -= 1;
        }
        if list.is_empty() {
            None
        } else {
            Some(dedup_candidate_rects(list, Some(final_bounds), max_ancestors))
        }
    } else {
        None
    };

    let siblings = if include_siblings && max_siblings > 0 {
        if let Some(row_sibs) = inferred_siblings {
            Some(dedup_candidate_rects(row_sibs, Some(final_bounds), max_siblings))
        } else {
            let mut best: Vec<ElementCandidateRect> = Vec::new();
            let mut cur_parent = node.parent_idx;
            for step in 0..3i32 {
                if cur_parent < 0 {
                    break;
                }
                let raw_sibs: Vec<ElementCandidateRect> = snap
                    .nodes
                    .iter()
                    .filter(|n| n.parent_idx == cur_parent && n.window_idx == node.window_idx)
                    .map(|n| ElementCandidateRect {
                        bounds: n.bounds,
                        role: Some(n.role.clone()),
                        control_type_id: n.control_type_id,
                        depth_offset: -step,
                    })
                    .collect();
                let deduped = dedup_candidate_rects(raw_sibs, Some(final_bounds), max_siblings);
                if deduped.len() > best.len() {
                    best = deduped;
                }
                if best.len() >= 2 {
                    break;
                }
                cur_parent = snap
                    .nodes
                    .get(cur_parent as usize)
                    .map(|p| p.parent_idx)
                    .unwrap_or(-1);
            }
            if best.is_empty() { None } else { Some(best) }
        }
    } else {
        None
    };

    let info = ElementRectInfo {
        hwnd: win.map(|w| w.hwnd.clone()).unwrap_or_default(),
        title: win.map(|w| w.title.clone()).unwrap_or_default(),
        class_name: node.class_name.clone().unwrap_or_default(),
        process_name: win.map(|w| w.process_name.clone()).unwrap_or_default(),
        bounds: final_bounds,
        window_bounds: win.map(|w| w.bounds).unwrap_or(final_bounds),
        source: "snapshot".to_string(),
        role: Some(final_role.clone()),
        control_type_id: final_ct_id,
        ancestors,
        siblings,
    };

    Some(SnapshotHitResult {
        snapshot_id: snap.snapshot_id.clone(),
        element: info,
        role: final_role,
        truncated: snap.truncated,
    })
}

/// 释放指定插件缓存的 UI 快照索引
pub(in crate::plugin::gateway) fn clear_ui_snapshot(plugin_id: &str) {
    if let Ok(mut map) = snapshot_store().lock() {
        map.remove(plugin_id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_rect(x: i32, y: i32, w: u32, h: u32) -> window::DisplayRect {
        window::DisplayRect {
            x,
            y,
            width: w,
            height: h,
        }
    }

    #[test]
    fn test_snapshot_spatial_index_z_order_and_smallest_area() {
        let win0 = DesktopWindowInfo {
            hwnd: "0x1".into(),
            title: "Front".into(),
            process_name: "app.exe".into(),
            bounds: mk_rect(0, 0, 800, 600),
            is_minimized: false,
            z_index: 0,
        };
        let snap = UiTreeSnapshotResult {
            platform: "test".into(),
            source: "uia".into(),
            elapsed_ms: 5,
            truncated: false,
            viewport: mk_rect(0, 0, 1920, 1080),
            windows: vec![win0],
            nodes: vec![
                UiTreeNode {
                    id: 0,
                    parent_idx: -1,
                    window_idx: 0,
                    depth: 0,
                    bounds: mk_rect(0, 0, 800, 600),
                    role: "window".into(),
                    control_type_id: None,
                    name: Some("Front".into()),
                    class_name: None,
                },
                UiTreeNode {
                    id: 1,
                    parent_idx: 0,
                    window_idx: 0,
                    depth: 1,
                    bounds: mk_rect(100, 100, 200, 80),
                    role: "button".into(),
                    control_type_id: Some(50000),
                    name: Some("OK".into()),
                    class_name: None,
                },
            ],
        };

        let meta = store_ui_snapshot("test-probe", snap);
        assert_eq!(meta.node_count, 2);

        let res = hit_test_snapshot("test-probe", 150, 120, true, 4, false, 0).expect("should hit button");
        assert_eq!(res.element.bounds.width, 200);
        assert_eq!(res.element.source, "snapshot");
        assert_eq!(res.role, "button");
        assert_eq!(res.element.role.as_deref(), Some("button"));
        assert_eq!(res.element.control_type_id, Some(50000));
        assert!(!res.truncated);
        assert_eq!(res.element.ancestors.as_ref().map(|v| v.len()), Some(1));

        clear_ui_snapshot("test-probe");
        assert!(hit_test_snapshot("test-probe", 150, 120, false, 0, false, 0).is_none());
    }

    #[test]
    fn test_snapshot_prefers_semantic_role_on_equal_area_and_infers_list_row_blank() {
        let win0 = DesktopWindowInfo {
            hwnd: "0x2".into(),
            title: "Gemini".into(),
            process_name: "msedge.exe".into(),
            bounds: mk_rect(0, 0, 1280, 800),
            is_minimized: false,
            z_index: 0,
        };
        let snap = UiTreeSnapshotResult {
            platform: "test".into(),
            source: "uia".into(),
            elapsed_ms: 4,
            truncated: false,
            viewport: mk_rect(0, 0, 1280, 800),
            windows: vec![win0],
            nodes: vec![
                UiTreeNode {
                    id: 0,
                    parent_idx: -1,
                    window_idx: 0,
                    depth: 0,
                    bounds: mk_rect(0, 0, 1280, 800),
                    role: "window".into(),
                    control_type_id: Some(50032),
                    name: None,
                    class_name: None,
                },
                UiTreeNode {
                    id: 1,
                    parent_idx: 0,
                    window_idx: 0,
                    depth: 1,
                    bounds: mk_rect(0, 80, 260, 500),
                    role: "group".into(),
                    control_type_id: Some(50026),
                    name: None,
                    class_name: None,
                },
                // 行 1：同面积 group + hyperlink 重叠，hyperlink 应胜出
                UiTreeNode {
                    id: 2,
                    parent_idx: 1,
                    window_idx: 0,
                    depth: 2,
                    bounds: mk_rect(12, 100, 120, 28),
                    role: "group".into(),
                    control_type_id: Some(50026),
                    name: None,
                    class_name: None,
                },
                UiTreeNode {
                    id: 3,
                    parent_idx: 2,
                    window_idx: 0,
                    depth: 3,
                    bounds: mk_rect(12, 100, 120, 28),
                    role: "hyperlink".into(),
                    control_type_id: Some(50005),
                    name: None,
                    class_name: None,
                },
                UiTreeNode {
                    id: 4,
                    parent_idx: 1,
                    window_idx: 0,
                    depth: 2,
                    bounds: mk_rect(12, 136, 130, 28),
                    role: "hyperlink".into(),
                    control_type_id: Some(50005),
                    name: None,
                    class_name: None,
                },
                UiTreeNode {
                    id: 5,
                    parent_idx: 1,
                    window_idx: 0,
                    depth: 2,
                    bounds: mk_rect(12, 172, 100, 28),
                    role: "hyperlink".into(),
                    control_type_id: Some(50005),
                    name: None,
                    class_name: None,
                },
            ],
        };

        store_ui_snapshot("test-list-blank", snap);

        // 同面积重叠处：hyperlink 优先于 group
        let hit_link = hit_test_snapshot("test-list-blank", 50, 110, true, 8, false, 0)
            .expect("should hit hyperlink");
        assert_eq!(hit_link.role, "hyperlink");
        assert_eq!(hit_link.element.control_type_id, Some(50005));

        // 列表项右侧留白处 (210, 150)：推导为整行 listItem，而非 260x500 整片任务区
        let hit_blank = hit_test_snapshot("test-list-blank", 210, 150, true, 8, true, 16)
            .expect("should infer list row on blank area");
        assert_eq!(hit_blank.role, "listItem");
        assert_eq!(hit_blank.element.bounds, mk_rect(12, 136, 236, 28));
        assert_eq!(hit_blank.element.siblings.as_ref().map(|v| v.len()), Some(2));
        // 原列表容器保留在祖先链中，支持滚轮/Tab 切换整片任务区
        assert!(hit_blank
            .element
            .ancestors
            .as_ref()
            .map(|a| a.iter().any(|c| c.bounds == mk_rect(0, 80, 260, 500)))
            .unwrap_or(false));

        clear_ui_snapshot("test-list-blank");
    }
}
