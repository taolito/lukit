use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use tauri::{AppHandle, Manager, WebviewWindow};

use crate::window::MAIN_WINDOW_LABEL;

/// 主窗口隐藏后进入低内存休眠的延迟（秒）：避免高频 Alt+Space 反复切窗时产生唤醒抖动
pub const IDLE_SUSPEND_DELAY_SECS: u64 = 15;

/// 主窗口创建后做一次轻量平滑收敛的延迟（秒），削平冷启动初期内存脉冲
pub const STARTUP_CONVERGENCE_DELAY_SECS: u64 = 4;

/// 供 WebView2 启动参数复用的低内存浏览器开关：
/// 禁用未使用的 Edge 后台服务、合并 GPU 进程、限制 V8 老生代堆和缓存上限，保持内存曲线平稳
#[cfg(target_os = "windows")]
pub const LOW_MEM_BROWSER_ARGS: &str = concat!(
    "--disable-features=msSmartScreenProtection,Translate,OptimizationHints,MediaRouter ",
    "--disable-background-networking ",
    "--disable-component-update ",
    "--disable-domain-reliability ",
    "--disable-sync ",
    "--disable-extensions ",
    "--renderer-process-limit=2 ",
    "--in-process-gpu ",
    "--disk-cache-size=1048576 ",
    "--media-cache-size=1048576 ",
    "--js-flags=--max-old-space-size=48"
);

static MAIN_WINDOW_GENERATION: AtomicU64 = AtomicU64::new(0);

fn next_generation() -> u64 {
    MAIN_WINDOW_GENERATION.fetch_add(1, Ordering::AcqRel) + 1
}

fn is_current_generation(expected: u64) -> bool {
    MAIN_WINDOW_GENERATION.load(Ordering::Acquire) == expected
}

/// 将 WebView2 内存目标等级常驻设为 LOW，避免启动器场景下按浏览器标准扩张内存
#[cfg(target_os = "windows")]
pub fn configure_webview_low_memory(window: &WebviewWindow) {
    use webview2_com::Microsoft::Web::WebView2::Win32::{
        ICoreWebView2Controller2, ICoreWebView2_19, COREWEBVIEW2_COLOR,
        COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW,
    };
    use windows_core::Interface;

    let _ = window.with_webview(|wv| unsafe {
        let controller = wv.controller();
        // 显式将 WebView2 默认底色设为完全透明，彻底消除窗口缩放/重绘时的 1 帧白底闪烁
        if let Ok(ctrl2) = controller.cast::<ICoreWebView2Controller2>() {
            let _ = ctrl2.SetDefaultBackgroundColor(COREWEBVIEW2_COLOR {
                A: 0,
                R: 0,
                G: 0,
                B: 0,
            });
        }
        if let Ok(core) = controller.CoreWebView2() {
            if let Ok(wv19) = core.cast::<ICoreWebView2_19>() {
                let _ = wv19
                    .SetMemoryUsageTargetLevel(COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW);
            }
        }
    });
}

#[cfg(not(target_os = "windows"))]
pub fn configure_webview_low_memory(_window: &WebviewWindow) {}

/// 主窗口即将显示：立即取消待执行的后台休眠任务，唤醒渲染器并保持 LOW 内存等级
pub fn on_main_window_shown(window: &WebviewWindow) {
    let _ = next_generation();
    resume_webview_low_memory(window);
}

/// 主窗口创建后调度一次轻量启动收敛，削平首屏 JIT 与初始化带来的瞬态内存峰值
pub fn schedule_startup_convergence(app: &AppHandle) {
    let app_handle = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(STARTUP_CONVERGENCE_DELAY_SECS));
        let Some(win) = app_handle.get_webview_window(MAIN_WINDOW_LABEL) else {
            trim_current_process_working_set();
            return;
        };
        configure_webview_low_memory(&win);
        trim_process_tree_working_set(Some(&win));
    });
}

/// 主窗口隐藏后调度延迟休眠与全进程树工作集裁剪
pub fn on_main_window_hidden(app: &AppHandle) {
    let expected_gen = next_generation();
    let app_handle = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(IDLE_SUSPEND_DELAY_SECS));
        if !is_current_generation(expected_gen) {
            return;
        }
        let Some(win) = app_handle.get_webview_window(MAIN_WINDOW_LABEL) else {
            trim_current_process_working_set();
            return;
        };
        if win.is_visible().unwrap_or(true) {
            return;
        }

        // 1. 释放 Rust 侧图标内存缓存（保留磁盘 PNG 二级缓存，重新唤起时毫秒级回读）
        crate::scanner::icon::clear_icon_mem_cache();

        // 2. Windows WebView2 保持 LOW 内存等级并在 UI 线程二次校验不可见后安全暂停渲染器
        suspend_webview_low_memory(&win, expected_gen);

        // 3. 裁剪宿主进程与 WebView2 子进程树的物理工作集
        trim_process_tree_working_set(Some(&win));
    });
}

/// 唤醒并显式恢复 WebView2 控制器可见性与焦点（消除 TrySuspend 后透明空白或焦点丢失）
#[cfg(target_os = "windows")]
pub fn focus_webview_controller(window: &WebviewWindow) {
    use webview2_com::Microsoft::Web::WebView2::Win32::{
        ICoreWebView2_3, COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC,
    };
    use windows_core::Interface;

    let _ = window.with_webview(|wv| unsafe {
        let controller = wv.controller();
        let _ = controller.SetIsVisible(true);
        if let Ok(core) = controller.CoreWebView2() {
            if let Ok(wv3) = core.cast::<ICoreWebView2_3>() {
                let _ = wv3.Resume();
            }
        }
        let _ = controller.MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC);
    });
}

#[cfg(not(target_os = "windows"))]
pub fn focus_webview_controller(_window: &WebviewWindow) {}

#[cfg(target_os = "windows")]
fn resume_webview_low_memory(window: &WebviewWindow) {
    use webview2_com::Microsoft::Web::WebView2::Win32::{
        ICoreWebView2_19, ICoreWebView2_3, COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW,
    };
    use windows_core::Interface;

    let _ = window.with_webview(|wv| unsafe {
        let controller = wv.controller();
        let _ = controller.SetIsVisible(true);
        if let Ok(core) = controller.CoreWebView2() {
            if let Ok(wv3) = core.cast::<ICoreWebView2_3>() {
                let _ = wv3.Resume();
            }
            if let Ok(wv19) = core.cast::<ICoreWebView2_19>() {
                let _ = wv19
                    .SetMemoryUsageTargetLevel(COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW);
            }
        }
    });
}

#[cfg(not(target_os = "windows"))]
fn resume_webview_low_memory(_window: &WebviewWindow) {}

#[cfg(target_os = "windows")]
fn suspend_webview_low_memory(window: &WebviewWindow, expected_gen: u64) {
    use webview2_com::Microsoft::Web::WebView2::Win32::{
        ICoreWebView2_19, ICoreWebView2_3, COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW,
    };
    use webview2_com::TrySuspendCompletedHandler;
    use windows_core::Interface;

    let win_check = window.clone();
    let _ = window.with_webview(move |wv| unsafe {
        // 在 UI 线程执行前再次校验代数与窗口可见性，杜绝“刚呼出就被延迟休眠任务挂起”的竞态
        if !is_current_generation(expected_gen) || win_check.is_visible().unwrap_or(true) {
            return;
        }
        let controller = wv.controller();
        // 按 WebView2 官方规范：调用 TrySuspend 前必须先将控制器设为不可见
        let _ = controller.SetIsVisible(false);
        if let Ok(core) = controller.CoreWebView2() {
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
fn suspend_webview_low_memory(_window: &WebviewWindow, _expected_gen: u64) {}

#[cfg(target_os = "windows")]
pub fn trim_current_process_working_set() {
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, SetProcessWorkingSetSize};
    unsafe {
        let _ = SetProcessWorkingSetSize(GetCurrentProcess(), usize::MAX, usize::MAX);
    }
}

#[cfg(not(target_os = "windows"))]
pub fn trim_current_process_working_set() {}

/// 裁剪当前宿主进程以及关联 WebView2 进程树的物理工作集
#[cfg(target_os = "windows")]
pub fn trim_process_tree_working_set(window: Option<&WebviewWindow>) {
    use std::collections::HashSet;
    use std::sync::{Arc, Mutex};
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };
    use windows_sys::Win32::System::Threading::{
        GetCurrentProcessId, OpenProcess, SetProcessWorkingSetSize,
        PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SET_QUOTA,
    };

    trim_current_process_working_set();

    let self_pid = unsafe { GetCurrentProcessId() };
    let mut root_pids = vec![self_pid];

    if let Some(win) = window {
        let browser_pid_slot: Arc<Mutex<Option<u32>>> = Arc::new(Mutex::new(None));
        let slot_clone = browser_pid_slot.clone();
        let _ = win.with_webview(move |wv| unsafe {
            if let Ok(core) = wv.controller().CoreWebView2() {
                let mut pid = 0u32;
                if core.BrowserProcessId(&mut pid).is_ok() && pid != 0 {
                    if let Ok(mut guard) = slot_clone.lock() {
                        *guard = Some(pid);
                    }
                }
            }
        });
        let browser_pid = browser_pid_slot.lock().ok().and_then(|g| *g);
        if let Some(bpid) = browser_pid {
            if !root_pids.contains(&bpid) {
                root_pids.push(bpid);
            }
        }
    }

    let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if snapshot == INVALID_HANDLE_VALUE || snapshot.is_null() {
        return;
    }

    let mut pairs: Vec<(u32, u32)> = Vec::new();
    unsafe {
        let mut entry: PROCESSENTRY32W = std::mem::zeroed();
        entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        if Process32FirstW(snapshot, &mut entry) != 0 {
            loop {
                pairs.push((entry.th32ProcessID, entry.th32ParentProcessID));
                if Process32NextW(snapshot, &mut entry) == 0 {
                    break;
                }
            }
        }
        CloseHandle(snapshot);
    }

    let targets = collect_descendant_pids(&root_pids, &pairs);
    let mut trimmed = HashSet::new();
    for pid in targets {
        if pid == 0 || pid == self_pid || !trimmed.insert(pid) {
            continue;
        }
        unsafe {
            let handle = OpenProcess(
                PROCESS_SET_QUOTA | PROCESS_QUERY_LIMITED_INFORMATION,
                0,
                pid,
            );
            if !handle.is_null() {
                let _ = SetProcessWorkingSetSize(handle, usize::MAX, usize::MAX);
                CloseHandle(handle);
            }
        }
    }
}

#[cfg(not(target_os = "windows"))]
pub fn trim_process_tree_working_set(_window: Option<&WebviewWindow>) {}

/// 从进程快照 `(pid, ppid)` 列表中收集根节点及所有后代进程 PID
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub(crate) fn collect_descendant_pids(roots: &[u32], pairs: &[(u32, u32)]) -> Vec<u32> {
    use std::collections::HashSet;
    let mut set: HashSet<u32> = roots.iter().copied().filter(|&p| p != 0).collect();
    loop {
        let mut changed = false;
        for &(pid, ppid) in pairs {
            if pid != 0 && set.contains(&ppid) && set.insert(pid) {
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    let mut out: Vec<u32> = set.into_iter().collect();
    out.sort_unstable();
    out
}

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

    #[test]
    fn test_collect_descendant_pids_finds_full_webview_tree() {
        let pairs = vec![
            (100, 1),   // Lukit host
            (200, 100), // WebView2 Browser
            (201, 200), // WebView2 Renderer
            (202, 200), // WebView2 Network
            (203, 201), // Nested utility
            (999, 1),   // Unrelated process
        ];
        let tree = collect_descendant_pids(&[100], &pairs);
        assert_eq!(tree, vec![100, 200, 201, 202, 203]);
    }
}
