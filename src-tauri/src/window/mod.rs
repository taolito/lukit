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
pub const EVENT_WINDOW_SHOWN: &str = "lukit://window-shown";
pub const EVENT_WINDOW_HIDDEN: &str = "lukit://window-hidden";
pub const EVENT_INDEX_UPDATED: &str = "lukit://index-updated";
pub const EVENT_OPEN_VIEW: &str = "lukit://open-view";
pub const EVENT_OPEN_PLUGIN: &str = "lukit://open-plugin";
pub const EVENT_EXIT_PLUGIN: &str = "lukit://exit-plugin";
pub const EVENT_CLIPBOARD_CHANGED: &str = "lukit://clipboard-changed";
pub const EVENT_PLUGIN_INVALIDATED: &str = "lukit://plugin-invalidated";
pub const EVENT_THEME_CHANGED: &str = "lukit://theme-changed";
pub const EVENT_MAIN_PINNED_CHANGED: &str = "lukit://main-pinned-changed";

pub const PLUGIN_WIN_PREFIX: &str = "plugin-win-";
pub const MAX_WINDOWS_PER_PLUGIN: usize = 2;
/// 拥有 window.overlay 权限的插件（如截图/多图贴图）允许同时开启更多独立悬浮窗
pub const MAX_OVERLAY_WINDOWS_PER_PLUGIN: usize = 16;

pub(crate) const WINDOW_LOGICAL_WIDTH: f64 = 760.0;
/// 主窗口在 Windows 上固定保持最大逻辑高度，通过 Win32 SetWindowRgn 动态裁剪可视/可点击区域，
/// 彻底避免每次输入/删除或插件动态调高调用 SetWindowPos 导致 WebView2 DirectComposition SwapChain 重建与拉伸抽动
pub const MAIN_WINDOW_FIXED_HEIGHT: f64 = 640.0;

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
