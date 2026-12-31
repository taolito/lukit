use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use serde::Serialize;
use tauri::{AppHandle, Manager};

use crate::config::{load_enabled_plugins, save_config, LukitConfig};
use crate::error::{LukitError, LukitResult};
use crate::paths::LukitPaths;
use crate::plugin::manifest::{resolve_declared_pages, scan_installed_manifests};
use crate::window::{self, PluginWindowOptions, WindowLayoutSpec};

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskManagerHostInfo {
    pub pid: u32,
    pub memory_bytes: u64,
    pub cpu_percent: f64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskManagerSidecarEntry {
    pub session_id: String,
    pub pid: u32,
    pub memory_bytes: u64,
    pub cpu_percent: f64,
    pub started_at_ms: u64,
    pub restart_policy: String,
    pub restart_count: u32,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskManagerWindowEntry {
    pub label: String,
    pub mode: String,
    pub visible: bool,
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskManagerPluginEntry {
    pub plugin_id: String,
    pub name: String,
    pub version: String,
    pub enabled: bool,
    pub autostart_allowed: bool,
    pub autostart_enabled: bool,
    pub autostart_mode: Option<String>,
    pub status: String,
    pub windows: Vec<TaskManagerWindowEntry>,
    pub sidecars: Vec<TaskManagerSidecarEntry>,
    pub frame_count: usize,
    pub frame_bytes: usize,
    pub total_memory_bytes: u64,
    pub total_cpu_percent: f64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskManagerSnapshot {
    pub host: TaskManagerHostInfo,
    pub plugins: Vec<TaskManagerPluginEntry>,
    pub total_sidecars: usize,
    pub total_windows: usize,
    pub total_frame_bytes: usize,
    pub sampled_at_ms: u64,
}

static CPU_PREV_SAMPLES: OnceLock<Mutex<HashMap<u32, (u64, Instant)>>> = OnceLock::new();

fn cpu_samples() -> &'static Mutex<HashMap<u32, (u64, Instant)>> {
    CPU_PREV_SAMPLES.get_or_init(|| Mutex::new(HashMap::new()))
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// 采样指定 PID 的内存（Working Set 字节数）与实时 CPU 占用百分比
pub fn sample_process_metrics(pid: u32) -> (u64, f64) {
    #[cfg(target_os = "windows")]
    {
        use windows_sys::Win32::Foundation::{CloseHandle, FILETIME};
        use windows_sys::Win32::System::ProcessStatus::{
            K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS,
        };
        use windows_sys::Win32::System::Threading::{
            GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_VM_READ,
        };

        unsafe {
            let mut handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_VM_READ, 0, pid);
            if handle.is_null() {
                handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            }
            if handle.is_null() {
                return (0, 0.0);
            }

            let mut mem_bytes = 0u64;
            let mut pmc: PROCESS_MEMORY_COUNTERS = std::mem::zeroed();
            pmc.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
            if K32GetProcessMemoryInfo(handle, &mut pmc, pmc.cb) != 0 {
                mem_bytes = pmc.WorkingSetSize as u64;
            }

            let mut cpu_pct = 0.0f64;
            let mut creation: FILETIME = std::mem::zeroed();
            let mut exit: FILETIME = std::mem::zeroed();
            let mut kernel: FILETIME = std::mem::zeroed();
            let mut user: FILETIME = std::mem::zeroed();
            if GetProcessTimes(handle, &mut creation, &mut exit, &mut kernel, &mut user) != 0 {
                let k100 = ((kernel.dwHighDateTime as u64) << 32) | (kernel.dwLowDateTime as u64);
                let u100 = ((user.dwHighDateTime as u64) << 32) | (user.dwLowDateTime as u64);
                let total_100ns = k100.saturating_add(u100);
                let now = Instant::now();
                let cores = std::thread::available_parallelism()
                    .map(|n| n.get() as f64)
                    .unwrap_or(1.0)
                    .max(1.0);
                if let Ok(mut guard) = cpu_samples().lock() {
                    if let Some((prev_100ns, prev_at)) = guard.get(&pid).copied() {
                        let dt_secs = now.duration_since(prev_at).as_secs_f64();
                        if dt_secs > 0.05 {
                            let delta_secs = total_100ns.saturating_sub(prev_100ns) as f64 * 1e-7;
                            cpu_pct = ((delta_secs / (dt_secs * cores)) * 100.0).clamp(0.0, 100.0);
                        }
                    }
                    guard.insert(pid, (total_100ns, now));
                }
            }

            CloseHandle(handle);
            (mem_bytes, (cpu_pct * 10.0).round() / 10.0)
        }
    }

    #[cfg(not(target_os = "windows"))]
    {
        let _ = pid;
        (0, 0.0)
    }
}

/// 采集当前 Lukit 宿主与所有插件的实时运行态与资源占用快照（供类浏览器任务管理器展示）
pub fn collect_task_manager_snapshot(
    app: &AppHandle,
    paths: &LukitPaths,
    cfg: &LukitConfig,
) -> TaskManagerSnapshot {
    let host_pid = std::process::id();
    let (host_mem, host_cpu) = sample_process_metrics(host_pid);
    let host = TaskManagerHostInfo {
        pid: host_pid,
        memory_bytes: host_mem,
        cpu_percent: host_cpu,
    };

    let manifests = scan_installed_manifests(paths);
    let enabled_ids = load_enabled_plugins(paths).unwrap_or_default();
    let all_sidecars = crate::plugin::sidecar_sessions::list_all_sidecar_sessions();
    let frame_stats = crate::plugin::capture_frames::snapshot_plugin_frame_stats();

    let mut sidecars_by_plugin: HashMap<String, Vec<TaskManagerSidecarEntry>> = HashMap::new();
    let mut live_pids: std::collections::HashSet<u32> = std::collections::HashSet::new();
    live_pids.insert(host_pid);
    for (plugin_id, info) in all_sidecars {
        live_pids.insert(info.pid);
        let (mem, cpu) = sample_process_metrics(info.pid);
        sidecars_by_plugin
            .entry(plugin_id)
            .or_default()
            .push(TaskManagerSidecarEntry {
                session_id: info.session_id,
                pid: info.pid,
                memory_bytes: mem,
                cpu_percent: cpu,
                started_at_ms: info.started_at_ms,
                restart_policy: info.restart_policy,
                restart_count: info.restart_count,
            });
    }
    if let Ok(mut samples) = cpu_samples().lock() {
        samples.retain(|pid, _| live_pids.contains(pid));
    }

    let mut total_sidecars = 0usize;
    let mut total_windows = 0usize;
    let mut total_frame_bytes = 0usize;
    let mut plugins = Vec::with_capacity(manifests.len());

    for m in manifests {
        let windows_raw = window::list_plugin_windows(app, &m.id).unwrap_or_default();
        let windows: Vec<TaskManagerWindowEntry> = windows_raw
            .into_iter()
            .map(|w| TaskManagerWindowEntry {
                label: w.label,
                mode: w.mode,
                visible: w.visible,
                width: w.width,
                height: w.height,
            })
            .collect();
        let sidecars = sidecars_by_plugin.remove(&m.id).unwrap_or_default();
        let (frame_count, frame_bytes) = frame_stats.get(&m.id).copied().unwrap_or((0, 0));

        total_windows += windows.len();
        total_sidecars += sidecars.len();
        total_frame_bytes += frame_bytes;

        let sidecar_mem: u64 = sidecars.iter().map(|s| s.memory_bytes).sum();
        let sidecar_cpu: f64 = sidecars.iter().map(|s| s.cpu_percent).sum();
        let total_memory_bytes = sidecar_mem.saturating_add(frame_bytes as u64);
        let total_cpu_percent = (sidecar_cpu * 10.0).round() / 10.0;

        let status = if !sidecars.is_empty() || windows.iter().any(|w| w.visible) {
            "running"
        } else if !windows.is_empty() || frame_count > 0 {
            "warm"
        } else {
            "idle"
        };

        let autostart_allowed = m.autostart.as_ref().map(|a| a.allow).unwrap_or(false);
        let autostart_enabled = autostart_allowed && cfg.plugin_autostart.iter().any(|id| id == &m.id);
        let autostart_mode = m.autostart.as_ref().map(|a| a.mode.clone());

        let is_enabled = enabled_ids.iter().any(|id| id == &m.id);
        plugins.push(TaskManagerPluginEntry {
            plugin_id: m.id,
            name: m.name,
            version: m.version,
            enabled: is_enabled,
            autostart_allowed,
            autostart_enabled,
            autostart_mode,
            status: status.to_string(),
            windows,
            sidecars,
            frame_count,
            frame_bytes,
            total_memory_bytes,
            total_cpu_percent,
        });
    }

    // 活跃运行中的插件优先排在顶部，其次按内存占用降序
    plugins.sort_by(|a, b| {
        let rank = |s: &str| match s {
            "running" => 0,
            "warm" => 1,
            _ => 2,
        };
        rank(&a.status)
            .cmp(&rank(&b.status))
            .then_with(|| b.total_memory_bytes.cmp(&a.total_memory_bytes))
            .then_with(|| a.name.cmp(&b.name))
    });

    TaskManagerSnapshot {
        host,
        plugins,
        total_sidecars,
        total_windows,
        total_frame_bytes,
        sampled_at_ms: now_ms(),
    }
}

/// 强制终止指定插件的全部运行态（销毁独立窗口、强杀 Sidecar、清理帧缓存与托盘菜单、移出主窗 LRU 保活池）
pub fn force_kill_plugin_runtime(
    app: &AppHandle,
    paths: &LukitPaths,
    plugin_id: &str,
    disable_autostart: bool,
) -> LukitResult<()> {
    window::invalidate_plugin_runtime(app, plugin_id);
    if disable_autostart {
        if let Some(state) = app.try_state::<crate::commands::AppState>() {
            let mut cfg = state.config.lock().map_err(|_| LukitError::StateLock)?;
            let before = cfg.plugin_autostart.len();
            cfg.plugin_autostart.retain(|id| id != plugin_id);
            if cfg.plugin_autostart.len() != before {
                save_config(paths, &cfg)?;
            }
        }
    }
    Ok(())
}

/// 判定插件是否满足自启动资格（已启用 + 在 plugin_autostart 名单内 + manifest.autostart.allow = true）
fn is_autostart_eligible(
    manifest: &crate::plugin::manifest::PluginManifest,
    enabled_ids: &[String],
    autostart_ids: &[String],
) -> bool {
    enabled_ids.iter().any(|id| id == &manifest.id)
        && autostart_ids.iter().any(|id| id == &manifest.id)
        && manifest.autostart.as_ref().map(|a| a.allow).unwrap_or(false)
}

/// 静默拉起单个已授权自启动的常驻插件（sidecar / window 双模式共用，绝不抢占前台焦点、绝不打扰主窗）
fn launch_single_autostart_plugin(
    app: &AppHandle,
    paths: &LukitPaths,
    manifest: &crate::plugin::manifest::PluginManifest,
    overrides: &HashMap<String, crate::plugin::manifest::PluginWindowSpec>,
) {
    let Some(auto_spec) = manifest.autostart.as_ref() else {
        return;
    };
    if auto_spec.mode.eq_ignore_ascii_case("sidecar") {
        if let Some(sc_spec) = manifest.sidecar.as_ref() {
            if manifest.permissions.iter().any(|p| p == "sidecar.exec") {
                // 若已有活跃同插件 Sidecar 会话在运行则不重复拉起
                if !crate::plugin::sidecar_sessions::list_sidecar_sessions(&manifest.id).is_empty() {
                    return;
                }
                let policy = crate::plugin::sidecar_sessions::SidecarRestartPolicy::parse(
                    auto_spec.restart_policy.as_deref(),
                );
                let _ = crate::plugin::sidecar_sessions::spawn_sidecar_session(
                    app,
                    paths,
                    &manifest.id,
                    sc_spec,
                    &auto_spec.args,
                    &HashMap::new(),
                    policy,
                );
            }
        }
        return;
    }

    // window 模式：静默拉起独立悬浮窗（无焦点、不隐藏/不打扰主窗）
    if !manifest.permissions.iter().any(|p| p == "window.create") {
        return;
    }
    let declared_pages = resolve_declared_pages(manifest);
    let target_page = auto_spec
        .page_id
        .as_deref()
        .and_then(|pid| declared_pages.iter().find(|p| p.id == pid && p.kind == "window"))
        .or_else(|| declared_pages.iter().find(|p| p.kind == "window"));
    let mut spec = target_page
        .and_then(|p| p.window_mode.clone())
        .or_else(|| manifest.window_mode.clone())
        .unwrap_or_else(crate::plugin::manifest::PluginWindowSpec::default_custom);
    let fc_key = crate::config::plugin_window_override_key(
        &manifest.id,
        target_page.map(|p| p.id.as_str()),
    );
    if let Some(ov) = overrides.get(&fc_key).or_else(|| overrides.get(&manifest.id)) {
        spec = window::merge_plugin_window_spec(&spec, ov);
    }
    if !crate::commands::manifest_allows_standalone_window(manifest, &spec.mode) {
        return;
    }
    let entry = target_page
        .and_then(|p| p.entry.clone())
        .or_else(|| spec.entry.clone())
        .filter(|s| crate::plugin::manifest::is_safe_relative_entry(s))
        .unwrap_or_else(|| {
            if crate::plugin::manifest::is_safe_relative_entry(&manifest.entry) {
                manifest.entry.clone()
            } else {
                "index.html".to_string()
            }
        });
    let has_overlay_perm = manifest.permissions.iter().any(|p| p == "window.overlay");
    let expected_label = window::build_plugin_window_label(
        &manifest.id,
        target_page.map(|p| p.id.as_str()),
    );
    // 更新覆盖时旧窗口 `win.close()` 为异步销毁，短暂等待旧窗口彻底释放后再建新窗，防止命中垂死窗口句柄
    for _ in 0..20 {
        if app.get_webview_window(&expected_label).is_none() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(30));
    }
    let opts = PluginWindowOptions {
        mode: spec.mode.clone(),
        entry,
        label_suffix: target_page.map(|p| p.id.clone()),
        feature_code: target_page.map(|p| p.id.clone()),
        title: Some(manifest.name.clone()),
        layout: WindowLayoutSpec::from_spec(&spec),
        display_target: spec.display.clone(),
        transparent: spec.transparent,
        always_on_top: spec.always_on_top,
        hide_on_blur: if spec.skip_taskbar == Some(false) {
            Some(false)
        } else {
            spec.hide_on_blur
        },
        hide_main_window: false,
        decorations: spec.decorations,
        resizable: spec.resizable,
        skip_taskbar: spec.skip_taskbar.or(Some(true)),
        taskbar_group: spec.taskbar_group.clone(),
        taskbar_icon: spec.taskbar_icon.clone(),
        reusable: spec.reusable.or(Some(true)),
        shadow: spec.shadow,
        focus: Some(false),
        exclude_from_capture: if has_overlay_perm {
            spec.exclude_from_capture
        } else {
            None
        },
        ignore_cursor_events: if has_overlay_perm {
            spec.ignore_cursor_events
        } else {
            None
        },
        opacity: spec.opacity,
        max_windows: Some(if has_overlay_perm {
            window::MAX_OVERLAY_WINDOWS_PER_PLUGIN
        } else {
            window::MAX_WINDOWS_PER_PLUGIN
        }),
        performance_profile: spec.performance_profile.clone(),
        params: None,
        silent_prewarm: false,
    };
    let _ = window::open_plugin_window(app, &manifest.id, opts);
}

/// 插件升级覆盖、自动更新、本地导入或重新启用后，自动重新拉起其中已配置自启动的插件（绝不阻塞安装命令）
pub fn relaunch_autostart_plugins_if_enabled(app: AppHandle, plugin_ids: Vec<String>) {
    let mut unique_ids: Vec<String> = Vec::new();
    for id in plugin_ids {
        let trimmed = id.trim();
        if !trimmed.is_empty() && !unique_ids.iter().any(|x| x == trimmed) {
            unique_ids.push(trimmed.to_string());
        }
    }
    if unique_ids.is_empty() {
        return;
    }
    let _ = std::thread::Builder::new()
        .name("lukit-autostart-relaunch".into())
        .spawn(move || {
            // 留出极短窗口让旧 Sidecar 进程退出、Windows 文件锁与旧窗口彻底回收
            std::thread::sleep(std::time::Duration::from_millis(200));
            let Some(state) = app.try_state::<crate::commands::AppState>() else {
                return;
            };
            let (paths, autostart_ids, overrides) = {
                let Ok(cfg) = state.config.lock() else {
                    return;
                };
                (
                    state.paths.clone(),
                    cfg.plugin_autostart.clone(),
                    cfg.plugin_window_overrides.clone(),
                )
            };
            if autostart_ids.is_empty() {
                return;
            }
            let enabled_ids = load_enabled_plugins(&paths).unwrap_or_default();
            let manifests = scan_installed_manifests(&paths);
            for target_id in unique_ids {
                let Some(manifest) = manifests.iter().find(|m| m.id == target_id) else {
                    continue;
                };
                if !is_autostart_eligible(manifest, &enabled_ids, &autostart_ids) {
                    continue;
                }
                launch_single_autostart_plugin(&app, &paths, manifest, &overrides);
            }
        });
}

/// Lukit 启动收敛后延迟静默拉起用户已授权自启动的常驻型插件（绝不抢占前台焦点、绝不弹出主搜索框）
pub fn schedule_autostart_plugins(app: AppHandle) {
    std::thread::spawn(move || {
        // 等待 Lukit 主窗与托盘初始化收敛，避免拖慢冷启动速度
        std::thread::sleep(std::time::Duration::from_millis(1200));
        let Some(state) = app.try_state::<crate::commands::AppState>() else {
            return;
        };
        let (paths, autostart_ids, overrides) = {
            let Ok(cfg) = state.config.lock() else {
                return;
            };
            (
                state.paths.clone(),
                cfg.plugin_autostart.clone(),
                cfg.plugin_window_overrides.clone(),
            )
        };
        if autostart_ids.is_empty() {
            return;
        }
        let manifests = scan_installed_manifests(&paths);
        let enabled_ids = load_enabled_plugins(&paths).unwrap_or_default();
        let mut pending: Vec<(u64, crate::plugin::manifest::PluginManifest)> = manifests
            .into_iter()
            .filter(|m| is_autostart_eligible(m, &enabled_ids, &autostart_ids))
            .map(|m| {
                let delay = m
                    .autostart
                    .as_ref()
                    .and_then(|a| a.delay_ms)
                    .unwrap_or(0)
                    .min(15_000);
                (delay, m)
            })
            .collect();
        // 按 delayMs 升序并按相对启动时刻等待差值，避免单个高延迟插件阻塞其他自启动插件
        pending.sort_by_key(|(delay, _)| *delay);
        let schedule_start = Instant::now();
        for (target_delay_ms, manifest) in pending {
            let target_delay = std::time::Duration::from_millis(target_delay_ms);
            let elapsed = schedule_start.elapsed();
            if target_delay > elapsed {
                std::thread::sleep(target_delay - elapsed);
            }
            launch_single_autostart_plugin(&app, &paths, &manifest, &overrides);
        }
    });
}

/// 开启或关闭指定插件的随 Lukit 自动启动权限（持久化至 config.json）
pub fn set_plugin_autostart(
    paths: &LukitPaths,
    cfg: &mut LukitConfig,
    plugin_id: &str,
    enabled: bool,
) -> LukitResult<bool> {
    if enabled {
        let manifests = scan_installed_manifests(paths);
        let Some(m) = manifests.into_iter().find(|m| m.id == plugin_id) else {
            return Err(LukitError::InvalidPluginAction(format!("未找到插件：{plugin_id}")));
        };
        let allowed = m.autostart.as_ref().map(|a| a.allow).unwrap_or(false);
        if !allowed {
            return Err(LukitError::InvalidPluginAction(
                "该插件未在 manifest.json 中声明允许自启动".into(),
            ));
        }
        if !cfg.plugin_autostart.iter().any(|id| id == plugin_id) {
            cfg.plugin_autostart.push(plugin_id.to_string());
        }
    } else {
        cfg.plugin_autostart.retain(|id| id != plugin_id);
    }
    save_config(paths, cfg)?;
    Ok(enabled)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plugin::manifest::{PluginAutostartSpec, PluginManifest};

    fn dummy_manifest(id: &str, allow_autostart: Option<bool>) -> PluginManifest {
        let mut m: PluginManifest = serde_json::from_value(serde_json::json!({
            "id": id,
            "name": "Demo",
            "version": "1.0.0"
        }))
        .expect("valid dummy manifest");
        m.autostart = allow_autostart.map(|allow| PluginAutostartSpec {
            allow,
            mode: "window".to_string(),
            page_id: None,
            delay_ms: None,
            args: Vec::new(),
            restart_policy: None,
        });
        m
    }

    #[test]
    fn autostart_eligibility_requires_enabled_configured_and_manifest_allow() {
        let enabled = vec!["monitor".to_string(), "disabled-allow".to_string()];
        let autostart = vec!["monitor".to_string(), "unenabled".to_string(), "no-manifest".to_string()];

        assert!(is_autostart_eligible(
            &dummy_manifest("monitor", Some(true)),
            &enabled,
            &autostart
        ));
        assert!(!is_autostart_eligible(
            &dummy_manifest("unenabled", Some(true)),
            &enabled,
            &autostart
        ));
        assert!(!is_autostart_eligible(
            &dummy_manifest("disabled-allow", Some(true)),
            &enabled,
            &autostart
        ));
        assert!(!is_autostart_eligible(
            &dummy_manifest("monitor", Some(false)),
            &enabled,
            &autostart
        ));
        assert!(!is_autostart_eligible(
            &dummy_manifest("no-manifest", None),
            &enabled,
            &autostart
        ));
    }
}
