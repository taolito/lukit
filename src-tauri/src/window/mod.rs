use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

use tauri::AppHandle;

pub mod chrome;
pub mod focus;
pub mod layout;
pub mod plugin_windows;

#[cfg(test)]
mod tests;

pub use chrome::*;
pub use focus::*;
pub use layout::*;
pub use plugin_windows::*;

pub const MAIN_WINDOW_LABEL: &str = "main";

/// 仅向主启动器窗口投递宿主内部事件，杜绝全局 app.emit 泄露给独立插件窗口
pub fn emit_to_main<S: serde::Serialize + Clone>(app: &AppHandle, event: &str, payload: S) {
    use tauri::{Emitter, Manager};
    if let Some(main_win) = app.get_webview_window(MAIN_WINDOW_LABEL) {
        let _ = main_win.emit_to(main_win.label(), event, payload);
    }
}
pub const EVENT_WINDOW_SHOWN: &str = "lukit://window-shown";
pub const EVENT_WINDOW_HIDDEN: &str = "lukit://window-hidden";
pub const EVENT_INDEX_UPDATED: &str = "lukit://index-updated";
pub const EVENT_OPEN_VIEW: &str = "lukit://open-view";
pub const EVENT_OPEN_PLUGIN: &str = "lukit://open-plugin";
pub const EVENT_EXIT_PLUGIN: &str = "lukit://exit-plugin";
pub const EVENT_HANDOFF_ATTACHMENT: &str = "lukit://handoff-attachment";
pub const EVENT_CLIPBOARD_CHANGED: &str = "lukit://clipboard-changed";
pub const EVENT_PLUGIN_INVALIDATED: &str = "lukit://plugin-invalidated";
pub const EVENT_MAIN_PINNED_CHANGED: &str = "lukit://main-pinned-changed";
pub const EVENT_WINDOW_METRICS: &str = "lukit://window-metrics";

pub const PLUGIN_WIN_PREFIX: &str = "plugin-win-";
pub const MAX_WINDOWS_PER_PLUGIN: usize = 2;
/// 拥有 window.overlay 权限的插件（如截图/多图贴图）允许同时开启更多独立悬浮窗
pub const MAX_OVERLAY_WINDOWS_PER_PLUGIN: usize = 16;

pub(crate) const WINDOW_LOGICAL_WIDTH: f64 = 820.0;
/// 主窗口在 Windows 上固定保持当前屏幕的最大逻辑高度，通过 Win32 SetWindowRgn 动态裁剪可视/可点击区域，
/// 彻底避免每次输入/删除或插件动态调高调用 SetWindowPos 导致 WebView2 DirectComposition SwapChain 重建与拉伸抽动
pub const MAIN_WINDOW_FIXED_HEIGHT: f64 = 640.0;
pub(crate) const DEFAULT_EXPANDED_HEIGHT: f64 = 520.0;

/// 当前屏幕自适应计算出的主窗口逻辑尺寸（单位：逻辑像素）
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MainWindowMetrics {
    pub width: f64,
    pub max_height: f64,
    pub default_expanded_height: f64,
}

impl Default for MainWindowMetrics {
    fn default() -> Self {
        Self {
            width: WINDOW_LOGICAL_WIDTH,
            max_height: MAIN_WINDOW_FIXED_HEIGHT,
            default_expanded_height: DEFAULT_EXPANDED_HEIGHT,
        }
    }
}

/// 按人体工学与桌面中央视野聚焦原则，根据当前显示器逻辑工作区自适应计算最舒适的窗口尺寸：
/// - 宽度约占工作区 42%，限制在 [760, 880]（无需转头即可一眼扫视，保持紧凑悬浮感）
/// - 默认展开高度约占工作区 50%，限制在 [460, 560]（宽高比约 1.5~1.6 黄金比例）
/// - 最大高度约占工作区 60%，限制在 [560, 660]（留出充足桌面上下文呼吸感，不压迫视野）
pub fn compute_adaptive_window_metrics(work_w_logical: f64, work_h_logical: f64) -> MainWindowMetrics {
    if !work_w_logical.is_finite()
        || !work_h_logical.is_finite()
        || work_w_logical <= 0.0
        || work_h_logical <= 0.0
    {
        return MainWindowMetrics::default();
    }

    let safe_max_w = (work_w_logical - 32.0).max(640.0);
    let width = (work_w_logical * 0.42)
        .round()
        .clamp(760.0, 880.0)
        .min(safe_max_w);

    let safe_max_h = (work_h_logical - 48.0).max(440.0);
    let max_height = (work_h_logical * 0.60)
        .round()
        .clamp(560.0, 660.0)
        .min(safe_max_h);

    let default_expanded_height = (work_h_logical * 0.50)
        .round()
        .clamp(460.0, 560.0)
        .min(max_height);

    MainWindowMetrics {
        width,
        max_height,
        default_expanded_height,
    }
}

pub(crate) static CURRENT_MAIN_WIDTH_BITS: AtomicU64 =
    AtomicU64::new(WINDOW_LOGICAL_WIDTH.to_bits());
pub(crate) static CURRENT_MAIN_MAX_HEIGHT_BITS: AtomicU64 =
    AtomicU64::new(MAIN_WINDOW_FIXED_HEIGHT.to_bits());
pub(crate) static CURRENT_MAIN_EXPANDED_HEIGHT_BITS: AtomicU64 =
    AtomicU64::new(DEFAULT_EXPANDED_HEIGHT.to_bits());

pub fn current_main_window_metrics() -> MainWindowMetrics {
    MainWindowMetrics {
        width: f64::from_bits(CURRENT_MAIN_WIDTH_BITS.load(Ordering::Acquire)),
        max_height: f64::from_bits(CURRENT_MAIN_MAX_HEIGHT_BITS.load(Ordering::Acquire)),
        default_expanded_height: f64::from_bits(
            CURRENT_MAIN_EXPANDED_HEIGHT_BITS.load(Ordering::Acquire),
        ),
    }
}

pub(crate) fn update_main_window_metrics(metrics: MainWindowMetrics) -> bool {
    let prev_w = CURRENT_MAIN_WIDTH_BITS.swap(metrics.width.to_bits(), Ordering::AcqRel);
    let prev_h = CURRENT_MAIN_MAX_HEIGHT_BITS.swap(metrics.max_height.to_bits(), Ordering::AcqRel);
    let prev_exp = CURRENT_MAIN_EXPANDED_HEIGHT_BITS
        .swap(metrics.default_expanded_height.to_bits(), Ordering::AcqRel);
    prev_w != metrics.width.to_bits()
        || prev_h != metrics.max_height.to_bits()
        || prev_exp != metrics.default_expanded_height.to_bits()
}

pub(crate) static LAST_MAIN_LOGICAL_HEIGHT_BITS: AtomicU64 = AtomicU64::new(187.0f64.to_bits());
#[cfg(target_os = "windows")]
pub(crate) static LAST_MAIN_RGN_PACKED: AtomicU64 = AtomicU64::new(0);

pub(crate) static LAST_HIDDEN_MS: AtomicU64 = AtomicU64::new(0);
pub(crate) static LAST_SHOWN_MS: AtomicU64 = AtomicU64::new(0);
pub(crate) static MAIN_SHOW_GEN: AtomicU64 = AtomicU64::new(0);
pub(crate) static MAIN_VISIBLE: AtomicBool = AtomicBool::new(false);
pub(crate) static MAIN_HAD_FOREGROUND: AtomicBool = AtomicBool::new(false);
pub(crate) static LAST_TOGGLE_MS: AtomicU64 = AtomicU64::new(0);
pub(crate) static MAIN_WINDOW_PINNED: AtomicBool = AtomicBool::new(false);
pub(crate) static ACTIVE_MODAL_DIALOG_COUNT: AtomicUsize = AtomicUsize::new(0);
pub(crate) static POST_DIALOG_GRACE_UNTIL_MS: AtomicU64 = AtomicU64::new(0);
pub(crate) static LAST_EXTERNAL_HWND: AtomicIsize = AtomicIsize::new(0);
pub(crate) static PINNED_TRACKER_RUNNING: AtomicBool = AtomicBool::new(false);
pub(crate) static PINNED_PLUGIN_WINDOWS: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
pub(crate) static MAIN_APP_HANDLE: OnceLock<AppHandle> = OnceLock::new();

pub(crate) const TOGGLE_DEBOUNCE_MS: u64 = 100;

pub(crate) fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

pub fn mark_window_hidden() {
    MAIN_VISIBLE.store(false, Ordering::Release);
    MAIN_HAD_FOREGROUND.store(false, Ordering::Release);
    LAST_HIDDEN_MS.store(now_ms(), Ordering::Relaxed);
}

pub fn elapsed_since_hidden_ms() -> u64 {
    let last = LAST_HIDDEN_MS.load(Ordering::Relaxed);
    if last == 0 {
        return u64::MAX;
    }
    now_ms().saturating_sub(last)
}
