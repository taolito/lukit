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
    DesktopWindowInfo, ElementCandidateRect, ElementRectInfo, InspectElementOptions,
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
    use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};

    // 线程生命周期内仅初始化一次 COM、IUIAutomation 与 CacheRequest，并在每次探测中直接复用
    let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    let _com_ok = hr.is_ok();
    let warm_uia = super::window_inspect::WarmUiaContext::new();

    loop {
        let req = slot.take_blocking();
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

/// 快照内预排序节点条目（按 `window_idx` 升序、`area` 升序排列）
struct IndexedNode {
    node_idx: usize,
    window_idx: usize,
    area: u64,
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
            bounds: n.bounds,
        })
        .collect();
    // Z-Order 最前窗口优先；同一窗口内面积最小（最深层叶子控件）优先
    sorted_indices.sort_by_key(|item| (item.window_idx, item.area));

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
) -> Option<SnapshotHitResult> {
    let map = snapshot_store().lock().ok()?;
    let snap = map.get(plugin_id)?;

    let hit = snap
        .sorted_indices
        .iter()
        .find(|item| rect_contains(&item.bounds, x, y))?;
    let node = snap.nodes.get(hit.node_idx)?;
    let win = snap.windows.get(node.window_idx);

    let ancestors = if include_ancestors && max_ancestors > 0 {
        let mut list = Vec::new();
        let mut cur_parent = node.parent_idx;
        let mut offset = -1i32;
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
            Some(list)
        }
    } else {
        None
    };

    let info = ElementRectInfo {
        hwnd: win.map(|w| w.hwnd.clone()).unwrap_or_default(),
        title: win.map(|w| w.title.clone()).unwrap_or_default(),
        class_name: node.class_name.clone().unwrap_or_default(),
        process_name: win.map(|w| w.process_name.clone()).unwrap_or_default(),
        bounds: node.bounds,
        window_bounds: win.map(|w| w.bounds).unwrap_or(node.bounds),
        source: "snapshot".to_string(),
        ancestors,
        siblings: None,
    };

    Some(SnapshotHitResult {
        snapshot_id: snap.snapshot_id.clone(),
        element: info,
        role: node.role.clone(),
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

        let res = hit_test_snapshot("test-probe", 150, 120, true, 4).expect("should hit button");
        assert_eq!(res.element.bounds.width, 200);
        assert_eq!(res.element.source, "snapshot");
        assert_eq!(res.role, "button");
        assert!(!res.truncated);
        assert_eq!(res.element.ancestors.as_ref().map(|v| v.len()), Some(1));

        clear_ui_snapshot("test-probe");
        assert!(hit_test_snapshot("test-probe", 150, 120, false, 0).is_none());
    }
}
