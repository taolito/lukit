use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

use tauri::{AppHandle, Manager, WebviewWindow};

use crate::window::MAIN_WINDOW_LABEL;

/// 窗口隐藏后进入低内存收敛的延迟（秒）：避免高频切窗时产生唤醒抖动
pub const IDLE_SUSPEND_DELAY_SECS: u64 = 15;

/// `High` 性能档位（如全屏截图遮罩）隐藏后的二段深度空闲收敛延迟（秒）：
/// 前 120s 保持 Normal 确保连续截屏零抖动，长时闲置后仍降级 Low 并裁剪工作集，贯彻“用完即走”
pub const HIGH_PROFILE_DEEP_IDLE_SECS: u64 = 120;

/// 主窗口创建后做一次轻量启动收敛的延迟（秒），仅在全部窗口均处于隐藏态时裁剪工作集
pub const STARTUP_CONVERGENCE_DELAY_SECS: u64 = 4;

/// 供主窗口（tauri.conf.json）与全部独立插件窗口共享的 WebView2 浏览器启动参数。
/// 注意：Windows 下同一 userDataFolder 内的 WebView2 必须传入完全一致的 additionalBrowserArgs。
/// 相比早期极严苛低内存参数：
/// - 移除 `--in-process-gpu`，恢复独立 GPU 合成进程，避免 4K 透明遮罩与高频交互抢占浏览器主线程；
/// - 将 V8 老生代堆上限由 48MB 放宽至 256MB，避免 4K 截屏/WASM/OCR/大文档触发持续 Full GC；
/// - 将渲染进程数上限放宽至 6、磁盘/媒体缓存放宽至 16MB，多独立插件窗并行互不阻塞；
/// - 保留无用 Edge 后台服务禁用项，静态空闲内存依然由动态生命周期策略收敛。
#[cfg(target_os = "windows")]
pub const WEBVIEW_BROWSER_ARGS: &str = concat!(
    "--disable-features=msSmartScreenProtection,Translate,OptimizationHints,MediaRouter ",
    "--disable-background-networking ",
    "--disable-component-update ",
    "--disable-domain-reliability ",
    "--disable-sync ",
    "--disable-extensions ",
    "--renderer-process-limit=6 ",
    "--disk-cache-size=16777216 ",
    "--media-cache-size=16777216 ",
    "--js-flags=--max-old-space-size=256"
);

/// 向后兼容别名（与 WEBVIEW_BROWSER_ARGS 保持完全一致）
#[cfg(target_os = "windows")]
#[allow(dead_code)]
pub const LOW_MEM_BROWSER_ARGS: &str = WEBVIEW_BROWSER_ARGS;

/// WebView2 运行时内存目标等级
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WebviewMemoryLevel {
    /// 活跃交互态：保留 GPU 图块/字形缓存与正常 V8 分配节奏，确保操作跟手
    Normal,
    /// 后台空闲态：主动回收渲染缓存与堆内存，压低常驻占用
    Low,
}

/// 窗口性能档位（可扩展、向后兼容）：
/// - `balanced`（默认）：显示时 Normal（流畅跟手），隐藏空闲 15s 后降级 Low 并按需裁剪工作集；
/// - `high`（fullscreen-overlay 自动默认）：显示与热复用期间常驻 Normal，避免 4K 遮罩/媒体编辑/高频动效窗因 GC 或缓存驱逐掉帧；
/// - `low-memory`：常驻 Low 内存等级，适合轻量桌面挂件或低频状态监控条。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WindowPerformanceProfile {
    #[default]
    Balanced,
    High,
    LowMemory,
}

impl WindowPerformanceProfile {
    /// 解析可选的 `performanceProfile` 字符串；未指定或遇到未知未来值时按窗口模式平滑降级，保证前后兼容。
    pub fn resolve(raw: Option<&str>, mode: &str) -> Self {
        match raw.map(str::trim).filter(|s| !s.is_empty()) {
            Some(v) if v.eq_ignore_ascii_case("high") || v.eq_ignore_ascii_case("performance") => {
                Self::High
            }
            Some(v)
                if v.eq_ignore_ascii_case("low-memory")
                    || v.eq_ignore_ascii_case("low_memory")
                    || v.eq_ignore_ascii_case("low") =>
            {
                Self::LowMemory
            }
            Some(v)
                if v.eq_ignore_ascii_case("balanced")
                    || v.eq_ignore_ascii_case("normal")
                    || v.eq_ignore_ascii_case("default") =>
            {
                Self::Balanced
            }
            _ => {
                if mode.eq_ignore_ascii_case("fullscreen-overlay") {
                    Self::High
                } else {
                    Self::Balanced
                }
            }
        }
    }

    pub fn normalize_str(raw: &str) -> Option<&'static str> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return None;
        }
        if trimmed.eq_ignore_ascii_case("high") || trimmed.eq_ignore_ascii_case("performance") {
            Some("high")
        } else if trimmed.eq_ignore_ascii_case("low-memory")
            || trimmed.eq_ignore_ascii_case("low_memory")
            || trimmed.eq_ignore_ascii_case("low")
        {
            Some("low-memory")
        } else if trimmed.eq_ignore_ascii_case("balanced")
            || trimmed.eq_ignore_ascii_case("normal")
            || trimmed.eq_ignore_ascii_case("default")
        {
            Some("balanced")
        } else {
            None
        }
    }

    pub fn active_memory_level(self) -> WebviewMemoryLevel {
        match self {
            Self::LowMemory => WebviewMemoryLevel::Low,
            Self::Balanced | Self::High => WebviewMemoryLevel::Normal,
        }
    }

    pub fn idle_memory_level(self) -> WebviewMemoryLevel {
        match self {
            Self::High => WebviewMemoryLevel::Normal,
            Self::Balanced | Self::LowMemory => WebviewMemoryLevel::Low,
        }
    }

    /// 长时深度闲置（>= HIGH_PROFILE_DEEP_IDLE_SECS）的目标内存等级：所有档位最终均收敛至 Low
    pub fn deep_idle_memory_level(self) -> WebviewMemoryLevel {
        let _ = self;
        WebviewMemoryLevel::Low
    }
}

static MAIN_WINDOW_GENERATION: AtomicU64 = AtomicU64::new(0);
static ALL_IDLE_GENERATION: AtomicU64 = AtomicU64::new(0);
static PLUGIN_WINDOW_PROFILES: OnceLock<Mutex<HashMap<String, WindowPerformanceProfile>>> =
    OnceLock::new();
static PLUGIN_WINDOW_GENERATIONS: OnceLock<Mutex<HashMap<String, u64>>> = OnceLock::new();

fn plugin_profiles_map() -> &'static Mutex<HashMap<String, WindowPerformanceProfile>> {
    PLUGIN_WINDOW_PROFILES.get_or_init(|| Mutex::new(HashMap::new()))
}

fn plugin_generations_map() -> &'static Mutex<HashMap<String, u64>> {
    PLUGIN_WINDOW_GENERATIONS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn next_generation() -> u64 {
    MAIN_WINDOW_GENERATION.fetch_add(1, Ordering::AcqRel) + 1
}

fn is_current_generation(expected: u64) -> bool {
    MAIN_WINDOW_GENERATION.load(Ordering::Acquire) == expected
}

fn next_all_idle_generation() -> u64 {
    ALL_IDLE_GENERATION.fetch_add(1, Ordering::AcqRel) + 1
}

fn is_current_all_idle_generation(expected: u64) -> bool {
    ALL_IDLE_GENERATION.load(Ordering::Acquire) == expected
}

/// 全部窗口均已不可见时的统一深度空闲回收：释放图标/资产/缩略图/截屏帧缓存与 DXGI/D3D11 设备并裁剪工作集
fn release_idle_caches_and_trim(trim_target: Option<&WebviewWindow>) {
    crate::scanner::icon::clear_icon_mem_cache();
    crate::plugin::capture_frames::purge_expired_frames();
    crate::plugin::protocol::clear_asset_cache();
    crate::plugin::gateway::media_scope::clear_all_thumb_cache();
    crate::plugin::gateway::clear_pinned_http_clients();
    crate::plugin::gateway::release_dxgi_state();
    trim_process_tree_working_set(trim_target);
}

fn next_plugin_generation(label: &str) -> u64 {
    let Ok(mut map) = plugin_generations_map().lock() else {
        return 0;
    };
    let next = map.get(label).copied().unwrap_or(0).saturating_add(1);
    map.insert(label.to_string(), next);
    next
}

fn is_current_plugin_generation(label: &str, expected: u64) -> bool {
    plugin_generations_map()
        .lock()
        .ok()
        .and_then(|m| m.get(label).copied())
        == Some(expected)
}

fn has_visible_plugin_window(app: &AppHandle) -> bool {
    app.webview_windows()
        .iter()
        .any(|(label, win)| label != MAIN_WINDOW_LABEL && win.is_visible().unwrap_or(false))
}

fn has_any_visible_window(app: &AppHandle) -> bool {
    app.webview_windows()
        .values()
        .any(|win| win.is_visible().unwrap_or(false))
}

/// 初始化 WebView2 透明底色并设置初始内存目标等级
#[cfg(target_os = "windows")]
pub fn configure_webview_surface(window: &WebviewWindow, level: WebviewMemoryLevel) {
    use webview2_com::Microsoft::Web::WebView2::Win32::{
        ICoreWebView2Controller2, ICoreWebView2_19, COREWEBVIEW2_COLOR,
        COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW, COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL,
    };
    use windows_core::Interface;

    let target_level = match level {
        WebviewMemoryLevel::Normal => COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL,
        WebviewMemoryLevel::Low => COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW,
    };

    let _ = window.with_webview(move |wv| unsafe {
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
                let _ = wv19.SetMemoryUsageTargetLevel(target_level);
            }
        }
    });
}

#[cfg(not(target_os = "windows"))]
pub fn configure_webview_surface(_window: &WebviewWindow, _level: WebviewMemoryLevel) {}

/// 动态切换 WebView2 内存目标等级（不重复修改背景色）
#[cfg(target_os = "windows")]
pub fn set_webview_memory_level(window: &WebviewWindow, level: WebviewMemoryLevel) {
    use webview2_com::Microsoft::Web::WebView2::Win32::{
        ICoreWebView2_19, COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW,
        COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL,
    };
    use windows_core::Interface;

    let target_level = match level {
        WebviewMemoryLevel::Normal => COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL,
        WebviewMemoryLevel::Low => COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW,
    };

    let _ = window.with_webview(move |wv| unsafe {
        if let Ok(core) = wv.controller().CoreWebView2() {
            if let Ok(wv19) = core.cast::<ICoreWebView2_19>() {
                let _ = wv19.SetMemoryUsageTargetLevel(target_level);
            }
        }
    });
}

#[cfg(not(target_os = "windows"))]
pub fn set_webview_memory_level(_window: &WebviewWindow, _level: WebviewMemoryLevel) {}

/// 主窗口即将显示：立即取消待执行的后台降级任务，唤醒渲染器并提升至 NORMAL 内存等级保证跟手度
pub fn on_main_window_shown(window: &WebviewWindow) {
    let _ = next_generation();
    let _ = next_all_idle_generation();
    resume_webview(window, WebviewMemoryLevel::Normal);
    crate::plugin::gateway::notify_fullscreen_watcher();
}

enum IdleTaskKind {
    StartupConvergence,
    MainHidden { expected_gen: u64 },
    PluginHidden {
        label: String,
        expected_gen: u64,
        profile: WindowPerformanceProfile,
        deep: bool,
    },
    DestroyedAllIdle { expected_gen: u64 },
}

struct ScheduledIdleTask {
    due: Instant,
    app: AppHandle,
    kind: IdleTaskKind,
}

static IDLE_SCHEDULER: OnceLock<(Mutex<Vec<ScheduledIdleTask>>, Condvar)> = OnceLock::new();
static IDLE_SCHEDULER_STARTED: AtomicBool = AtomicBool::new(false);

fn idle_scheduler() -> &'static (Mutex<Vec<ScheduledIdleTask>>, Condvar) {
    IDLE_SCHEDULER.get_or_init(|| (Mutex::new(Vec::new()), Condvar::new()))
}

fn run_idle_task(task: ScheduledIdleTask) {
    let app_handle = task.app;
    match task.kind {
        IdleTaskKind::StartupConvergence => {
            let Some(win) = app_handle.get_webview_window(MAIN_WINDOW_LABEL) else {
                trim_current_process_working_set();
                return;
            };
            if win.is_visible().unwrap_or(false) || has_visible_plugin_window(&app_handle) {
                return;
            }
            set_webview_memory_level(&win, WebviewMemoryLevel::Low);
            trim_process_tree_working_set(Some(&win));
        }
        IdleTaskKind::MainHidden { expected_gen } => {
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
            crate::scanner::icon::clear_icon_mem_cache();
            crate::plugin::capture_frames::purge_expired_frames();
            set_webview_memory_level(&win, WebviewMemoryLevel::Low);
            if has_visible_plugin_window(&app_handle) {
                trim_current_process_working_set();
            } else {
                release_idle_caches_and_trim(Some(&win));
            }
        }
        IdleTaskKind::PluginHidden {
            label,
            expected_gen,
            profile,
            deep,
        } => {
            if !is_current_plugin_generation(&label, expected_gen) {
                return;
            }
            let Some(win) = app_handle.get_webview_window(&label) else {
                return;
            };
            if win.is_visible().unwrap_or(false) {
                return;
            }
            if deep {
                set_webview_memory_level(&win, profile.deep_idle_memory_level());
                if !has_any_visible_window(&app_handle) {
                    release_idle_caches_and_trim(Some(&win));
                }
                return;
            }
            set_webview_memory_level(&win, profile.idle_memory_level());
            if profile.idle_memory_level() == profile.deep_idle_memory_level() {
                if !has_any_visible_window(&app_handle) {
                    release_idle_caches_and_trim(Some(&win));
                }
                return;
            }
            if !has_any_visible_window(&app_handle) {
                trim_process_tree_working_set(Some(&win));
            }
            let extra_secs = HIGH_PROFILE_DEEP_IDLE_SECS.saturating_sub(IDLE_SUSPEND_DELAY_SECS);
            if extra_secs > 0 {
                schedule_idle_task(
                    Duration::from_secs(extra_secs),
                    app_handle,
                    IdleTaskKind::PluginHidden {
                        label,
                        expected_gen,
                        profile,
                        deep: true,
                    },
                );
            } else {
                set_webview_memory_level(&win, profile.deep_idle_memory_level());
                if !has_any_visible_window(&app_handle) {
                    release_idle_caches_and_trim(Some(&win));
                }
            }
        }
        IdleTaskKind::DestroyedAllIdle { expected_gen } => {
            if !is_current_all_idle_generation(expected_gen) || has_any_visible_window(&app_handle) {
                return;
            }
            let main_win = app_handle.get_webview_window(MAIN_WINDOW_LABEL);
            release_idle_caches_and_trim(main_win.as_ref());
        }
    }
}

fn schedule_idle_task(delay: Duration, app: AppHandle, kind: IdleTaskKind) {
    let (lock, cvar) = idle_scheduler();
    if let Ok(mut queue) = lock.lock() {
        queue.push(ScheduledIdleTask {
            due: Instant::now() + delay,
            app,
            kind,
        });
        cvar.notify_one();
    }
    if IDLE_SCHEDULER_STARTED
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        return;
    }
    let _ = std::thread::Builder::new()
        .name("lukit-idle-scheduler".into())
        .spawn(move || {
            let (lock, cvar) = idle_scheduler();
            loop {
                let due_tasks: Vec<ScheduledIdleTask> = {
                    let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
                    loop {
                        if guard.is_empty() {
                            guard = cvar.wait(guard).unwrap_or_else(|e| e.into_inner());
                            continue;
                        }
                        let next_due = guard.iter().map(|t| t.due).min().unwrap();
                        let now = Instant::now();
                        if next_due > now {
                            let (next, _) = cvar
                                .wait_timeout(guard, next_due - now)
                                .unwrap_or_else(|e| e.into_inner());
                            guard = next;
                            continue;
                        }
                        let mut ready = Vec::new();
                        let mut pending = Vec::new();
                        for task in guard.drain(..) {
                            if task.due <= now {
                                ready.push(task);
                            } else {
                                pending.push(task);
                            }
                        }
                        *guard = pending;
                        break ready;
                    }
                };
                for task in due_tasks {
                    run_idle_task(task);
                }
            }
        });
}

/// 主窗口创建后调度一次轻量启动收敛：仅当全部窗口都处于隐藏态（如静默自启动）时才降级并裁剪工作集
pub fn schedule_startup_convergence(app: &AppHandle) {
    schedule_idle_task(
        Duration::from_secs(STARTUP_CONVERGENCE_DELAY_SECS),
        app.clone(),
        IdleTaskKind::StartupConvergence,
    );
}

/// 主窗口隐藏后调度延迟降级与工作集裁剪：
/// 若此时仍有独立插件窗口可见（例如截图遮罩、贴图窗、浮窗），仅降级主窗自身而不裁剪共享 WebView2 进程树，
/// 彻底避免插件交互中途因共享进程被强行换出物理内存而卡顿掉帧。
pub fn on_main_window_hidden(app: &AppHandle) {
    let expected_gen = next_generation();
    schedule_idle_task(
        Duration::from_secs(IDLE_SUSPEND_DELAY_SECS),
        app.clone(),
        IdleTaskKind::MainHidden { expected_gen },
    );
}

/// 独立插件窗口首次创建：记录性能档位并按活跃态等级初始化表面与内存策略
pub fn on_plugin_window_created(
    window: &WebviewWindow,
    label: &str,
    profile: WindowPerformanceProfile,
) {
    if let Ok(mut map) = plugin_profiles_map().lock() {
        map.insert(label.to_string(), profile);
    }
    let _ = next_plugin_generation(label);
    configure_webview_surface(window, profile.active_memory_level());
}

/// 独立插件窗口显示/复用唤醒：取消待执行的空闲降级并恢复至该档位的活跃内存等级
pub fn on_plugin_window_shown(
    window: &WebviewWindow,
    label: &str,
    profile_override: Option<WindowPerformanceProfile>,
) {
    let profile = {
        let mut guard = plugin_profiles_map().lock().ok();
        if let Some(ref mut map) = guard {
            if let Some(ov) = profile_override {
                map.insert(label.to_string(), ov);
                ov
            } else {
                map.get(label).copied().unwrap_or_default()
            }
        } else {
            profile_override.unwrap_or_default()
        }
    };
    let _ = next_plugin_generation(label);
    let _ = next_all_idle_generation();
    resume_webview(window, profile.active_memory_level());
    crate::plugin::gateway::notify_fullscreen_watcher();
}

/// 独立插件窗口隐藏（热复用待机）：
/// - 一段收敛（15s）：Balanced / LowMemory 降为 Low，全部窗口均隐藏时释放缓存/DXGI 并裁剪工作集；High 保持 Normal 避免连续操作抖动；
/// - 二段收敛（120s）：High 档位长时闲置后同样降为 Low、释放缓存/DXGI 并裁剪工作集，杜绝“用完即走”场景长期占内存。
pub fn on_plugin_window_hidden(app: &AppHandle, label: &str) {
    let expected_gen = next_plugin_generation(label);
    let profile = plugin_profiles_map()
        .lock()
        .ok()
        .and_then(|m| m.get(label).copied())
        .unwrap_or_default();
    schedule_idle_task(
        Duration::from_secs(IDLE_SUSPEND_DELAY_SECS),
        app.clone(),
        IdleTaskKind::PluginHidden {
            label: label.to_string(),
            expected_gen,
            profile,
            deep: false,
        },
    );
}

/// 独立插件窗口销毁：清理档位与代次追踪表
pub fn on_plugin_window_destroyed(label: &str) {
    if let Ok(mut map) = plugin_profiles_map().lock() {
        map.remove(label);
    }
    if let Ok(mut map) = plugin_generations_map().lock() {
        map.remove(label);
    }
}

/// 非复用独立插件窗口销毁后：若此时全部窗口（含主窗）均不可见，调度一次 15s 空闲收敛回收 DXGI/缓存与工作集
pub fn schedule_idle_convergence_after_plugin_destroy(app: &AppHandle) {
    if has_any_visible_window(app) {
        return;
    }
    let expected_gen = next_all_idle_generation();
    schedule_idle_task(
        Duration::from_secs(IDLE_SUSPEND_DELAY_SECS),
        app.clone(),
        IdleTaskKind::DestroyedAllIdle { expected_gen },
    );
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

/// 仅恢复 WebView2 控制器可见性而不触发 MoveFocus（专供 focus: false / SW_SHOWNOACTIVATE 窗口）
#[cfg(target_os = "windows")]
pub fn ensure_webview_visible_no_focus(window: &WebviewWindow) {
    let _ = window.with_webview(|wv| unsafe {
        let _ = wv.controller().SetIsVisible(true);
    });
}

#[cfg(not(target_os = "windows"))]
pub fn ensure_webview_visible_no_focus(_window: &WebviewWindow) {}

#[cfg(target_os = "windows")]
fn resume_webview(window: &WebviewWindow, level: WebviewMemoryLevel) {
    use webview2_com::Microsoft::Web::WebView2::Win32::{
        ICoreWebView2_19, ICoreWebView2_3, COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW,
        COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL,
    };
    use windows_core::Interface;

    let target_level = match level {
        WebviewMemoryLevel::Normal => COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL,
        WebviewMemoryLevel::Low => COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW,
    };

    let _ = window.with_webview(move |wv| unsafe {
        let controller = wv.controller();
        let _ = controller.SetIsVisible(true);
        if let Ok(core) = controller.CoreWebView2() {
            if let Ok(wv3) = core.cast::<ICoreWebView2_3>() {
                let _ = wv3.Resume();
            }
            if let Ok(wv19) = core.cast::<ICoreWebView2_19>() {
                let _ = wv19.SetMemoryUsageTargetLevel(target_level);
            }
        }
    });
}

#[cfg(not(target_os = "windows"))]
fn resume_webview(_window: &WebviewWindow, _level: WebviewMemoryLevel) {}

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

    #[test]
    fn test_performance_profile_resolve_and_compatibility() {
        assert_eq!(
            WindowPerformanceProfile::resolve(None, "fullscreen-overlay"),
            WindowPerformanceProfile::High
        );
        assert_eq!(
            WindowPerformanceProfile::resolve(None, "custom"),
            WindowPerformanceProfile::Balanced
        );
        assert_eq!(
            WindowPerformanceProfile::resolve(Some("high"), "floating"),
            WindowPerformanceProfile::High
        );
        assert_eq!(
            WindowPerformanceProfile::resolve(Some("low-memory"), "fullscreen-overlay"),
            WindowPerformanceProfile::LowMemory
        );
        // 未知未来值平滑降级，不报错
        assert_eq!(
            WindowPerformanceProfile::resolve(Some("ultra-future"), "custom"),
            WindowPerformanceProfile::Balanced
        );
        assert_eq!(
            WindowPerformanceProfile::Balanced.active_memory_level(),
            WebviewMemoryLevel::Normal
        );
        assert_eq!(
            WindowPerformanceProfile::Balanced.idle_memory_level(),
            WebviewMemoryLevel::Low
        );
        assert_eq!(
            WindowPerformanceProfile::High.idle_memory_level(),
            WebviewMemoryLevel::Normal
        );
        assert_eq!(
            WindowPerformanceProfile::High.deep_idle_memory_level(),
            WebviewMemoryLevel::Low
        );
        assert_eq!(
            WindowPerformanceProfile::LowMemory.active_memory_level(),
            WebviewMemoryLevel::Low
        );
    }
}
