use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use tauri::{AppHandle, Manager, WebviewWindow};

use crate::window::MAIN_WINDOW_LABEL;

/// 主窗口隐藏后进入低内存休眠的延迟（秒）：避免高频 Alt+Space 反复切窗时产生唤醒抖动
pub const IDLE_SUSPEND_DELAY_SECS: u64 = 15;

/// 供 WebView2 启动参数复用的低内存浏览器开关（禁用未使用的 Edge 后台服务并限制渲染进程数）
#[cfg(target_os = "windows")]
pub const LOW_MEM_BROWSER_ARGS: &str = "--disable-features=msSmartScreenProtection,Translate,OptimizationHints,MediaRouter --disable-background-networking --disable-component-update --disable-domain-reliability --disable-sync --disable-extensions --renderer-process-limit=2";

static MAIN_WINDOW_GENERATION: AtomicU64 = AtomicU64::new(0);

fn next_generation() -> u64 {
    MAIN_WINDOW_GENERATION.fetch_add(1, Ordering::AcqRel) + 1
}

fn is_current_generation(expected: u64) -> bool {
    MAIN_WINDOW_GENERATION.load(Ordering::Acquire) == expected
}

/// 主窗口即将显示：立即取消待执行的后台休眠任务并恢复 WebView2 正常内存等级
pub fn on_main_window_shown(window: &WebviewWindow) {
    let _ = next_generation();
    resume_webview_normal(window);
}

/// 主窗口隐藏后调度延迟休眠与工作集裁剪
pub fn on_main_window_hidden(app: &AppHandle) {
    let expected_gen = next_generation();
    let app_handle = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(IDLE_SUSPEND_DELAY_SECS));
        if !is_current_generation(expected_gen) {
            return;
        }
        let Some(win) = app_handle.get_webview_window(MAIN_WINDOW_LABEL) else {
            return;
        };
        if win.is_visible().unwrap_or(true) {
            return;
        }

        // 1. 释放 Rust 侧图标内存缓存（保留磁盘 PNG 二级缓存，重新唤起时毫秒级回读）
        crate::scanner::icon::clear_icon_mem_cache();

        // 2. Windows WebView2 降为低内存目标等级并暂停渲染器
        suspend_webview_low_memory(&win);

        // 3. 裁剪宿主进程物理工作集
        trim_current_process_working_set();
    });
}

#[cfg(target_os = "windows")]
fn resume_webview_normal(window: &WebviewWindow) {
    use webview2_com::Microsoft::Web::WebView2::Win32::{
        ICoreWebView2_19, ICoreWebView2_3, COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL,
    };
    use windows_core::Interface;

    let _ = window.with_webview(|wv| unsafe {
        if let Ok(core) = wv.controller().CoreWebView2() {
            if let Ok(wv3) = core.cast::<ICoreWebView2_3>() {
                let _ = wv3.Resume();
            }
            if let Ok(wv19) = core.cast::<ICoreWebView2_19>() {
                let _ = wv19.SetMemoryUsageTargetLevel(
                    COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL,
                );
            }
        }
    });
}

#[cfg(not(target_os = "windows"))]
fn resume_webview_normal(_window: &WebviewWindow) {}

#[cfg(target_os = "windows")]
fn suspend_webview_low_memory(window: &WebviewWindow) {
    use webview2_com::Microsoft::Web::WebView2::Win32::{
        ICoreWebView2_19, ICoreWebView2_3, COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW,
    };
    use webview2_com::TrySuspendCompletedHandler;
    use windows_core::Interface;

    let _ = window.with_webview(|wv| unsafe {
        if let Ok(core) = wv.controller().CoreWebView2() {
            if let Ok(wv19) = core.cast::<ICoreWebView2_19>() {
                let _ = wv19
                    .SetMemoryUsageTargetLevel(COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW);
            }
            if let Ok(wv3) = core.cast::<ICoreWebView2_3>() {
                let handler = TrySuspendCompletedHandler::create(Box::new(|_, _| Ok(())));
                let _ = wv3.TrySuspend(&handler);
            }
        }
    });
}

#[cfg(not(target_os = "windows"))]
fn suspend_webview_low_memory(_window: &WebviewWindow) {}

#[cfg(target_os = "windows")]
pub fn trim_current_process_working_set() {
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, SetProcessWorkingSetSize};
    unsafe {
        let _ = SetProcessWorkingSetSize(GetCurrentProcess(), usize::MAX, usize::MAX);
    }
}

#[cfg(not(target_os = "windows"))]
pub fn trim_current_process_working_set() {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_generation_counter_cancels_stale_suspend() {
        let g1 = next_generation();
        assert!(is_current_generation(g1));
        let g2 = next_generation();
        assert!(!is_current_generation(g1));
        assert!(is_current_generation(g2));
    }
}
