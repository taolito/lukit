use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::Write;
use std::process::{Child, ChildStdin};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::Serialize;
use serde_json::{json, Value};
use tauri::AppHandle;

use crate::error::{LukitError, LukitResult};
use crate::paths::LukitPaths;
use crate::plugin::manifest::PluginSidecarSpec;

use super::host_call::{attach_stdio_readers, emit_sidecar_event};
use super::job::{
    build_sidecar_env, spawn_child_process, terminate_session_gracefully, write_line_to_stdin,
};

const MAX_SIDECAR_SESSIONS_PER_PLUGIN: usize = 2;
/// 5 分钟内最多自动重启 3 次，超过即熔断，防止崩溃循环占满 CPU
const MAX_RESTARTS_PER_WINDOW: usize = 3;
const RESTART_WINDOW_SECS: u64 = 300;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SidecarRestartPolicy {
    Never,
    OnFailure,
}

impl SidecarRestartPolicy {
    pub fn parse(raw: Option<&str>) -> Self {
        match raw.map(str::trim).unwrap_or("") {
            "on-failure" | "onFailure" | "always" => Self::OnFailure,
            _ => Self::Never,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Never => "never",
            Self::OnFailure => "on-failure",
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SidecarSessionInfo {
    pub session_id: String,
    pub pid: u32,
    pub started_at_ms: u64,
    pub restart_policy: String,
    pub restart_count: u32,
    /// 为 true 表示本次调用复用了已存在的活跃会话（singleton 或 sidecar.ensure 幂等命中）
    #[serde(default)]
    pub reused: bool,
}

struct RunningSidecarSession {
    plugin_id: String,
    pid: u32,
    started_at_ms: u64,
    restart_policy: SidecarRestartPolicy,
    restart_count: u32,
    subscribed_events: HashSet<String>,
    intentional_kill: Arc<AtomicBool>,
    stdin: Arc<Mutex<Option<ChildStdin>>>,
    child: Arc<Mutex<Child>>,
}

static SIDECAR_SESSIONS: OnceLock<Mutex<HashMap<String, RunningSidecarSession>>> = OnceLock::new();
static SIDECAR_SPAWN_LOCK: OnceLock<Mutex<()>> = OnceLock::new();
static SESSION_SEQ: AtomicU64 = AtomicU64::new(1);

fn sessions_map() -> &'static Mutex<HashMap<String, RunningSidecarSession>> {
    SIDECAR_SESSIONS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn spawn_lock() -> &'static Mutex<()> {
    SIDECAR_SPAWN_LOCK.get_or_init(|| Mutex::new(()))
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn collect_subscribed_events(spec_events: &[String], runtime_events: &[String]) -> HashSet<String> {
    spec_events
        .iter()
        .chain(runtime_events.iter())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

fn find_existing_session_info(plugin_id: &str) -> Option<SidecarSessionInfo> {
    let guard = sessions_map().lock().ok()?;
    guard
        .iter()
        .find(|(_, e)| e.plugin_id == plugin_id)
        .map(|(sid, e)| SidecarSessionInfo {
            session_id: sid.clone(),
            pid: e.pid,
            started_at_ms: e.started_at_ms,
            restart_policy: e.restart_policy.as_str().to_string(),
            restart_count: e.restart_count,
            reused: true,
        })
}

/// 零轮询等待子进程退出（Windows 复制进程句柄后 WaitForSingleObject(INFINITE) 阻塞，0 CPU 唤醒；失败或非 Windows 回退轮询）
fn wait_for_child_exit(child_arc: &Arc<Mutex<Child>>) -> Option<i32> {
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::Foundation::{CloseHandle, DuplicateHandle, HANDLE};
        use windows_sys::Win32::System::Threading::{
            GetCurrentProcess, WaitForSingleObject, INFINITE,
        };
        const SYNCHRONIZE: u32 = 0x0010_0000;

        let dup_handle: Option<HANDLE> = {
            let Ok(mut child) = child_arc.lock() else {
                return None;
            };
            if let Ok(Some(status)) = child.try_wait() {
                return status.code();
            }
            let raw = child.as_raw_handle() as HANDLE;
            let mut dup: HANDLE = std::ptr::null_mut();
            let cur = unsafe { GetCurrentProcess() };
            let ok = unsafe { DuplicateHandle(cur, raw, cur, &mut dup, SYNCHRONIZE, 0, 0) };
            if ok != 0 && !dup.is_null() {
                Some(dup)
            } else {
                None
            }
        };

        if let Some(h) = dup_handle {
            unsafe {
                let _ = WaitForSingleObject(h, INFINITE);
                let _ = CloseHandle(h);
            }
            if let Ok(mut child) = child_arc.lock() {
                if let Ok(Some(status)) = child.try_wait() {
                    return status.code();
                }
                return child.wait().ok().and_then(|s| s.code());
            }
            return None;
        }
    }

    loop {
        let maybe_status = child_arc
            .lock()
            .ok()
            .and_then(|mut c| c.try_wait().ok().flatten());
        if let Some(status) = maybe_status {
            return status.code();
        }
        std::thread::sleep(Duration::from_millis(80));
    }
}

/// 幂等确保指定插件至少有一个活跃的流式 Sidecar 会话：
/// 若已存在活跃会话则直接原子复用（`reused: true`），否则创建新会话。
#[allow(clippy::too_many_arguments)]
pub fn ensure_sidecar_session(
    app: &AppHandle,
    paths: &LukitPaths,
    plugin_id: &str,
    spec: &PluginSidecarSpec,
    args: &[String],
    env_map: &HashMap<String, String>,
    restart_policy: SidecarRestartPolicy,
    runtime_events: &[String],
) -> LukitResult<SidecarSessionInfo> {
    spawn_sidecar_session_inner(
        app,
        paths,
        plugin_id,
        spec,
        args,
        env_map,
        restart_policy,
        runtime_events,
        true,
    )
}

/// 启动受控的长驻流式 Sidecar 会话（支持 singleton 幂等复用、on-failure 指数退避自愈与 5 分钟 3 次熔断）
pub fn spawn_sidecar_session(
    app: &AppHandle,
    paths: &LukitPaths,
    plugin_id: &str,
    spec: &PluginSidecarSpec,
    args: &[String],
    env_map: &HashMap<String, String>,
    restart_policy: SidecarRestartPolicy,
) -> LukitResult<SidecarSessionInfo> {
    spawn_sidecar_session_inner(
        app,
        paths,
        plugin_id,
        spec,
        args,
        env_map,
        restart_policy,
        &[],
        spec.singleton,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn spawn_sidecar_session_with_events(
    app: &AppHandle,
    paths: &LukitPaths,
    plugin_id: &str,
    spec: &PluginSidecarSpec,
    args: &[String],
    env_map: &HashMap<String, String>,
    restart_policy: SidecarRestartPolicy,
    runtime_events: &[String],
) -> LukitResult<SidecarSessionInfo> {
    spawn_sidecar_session_inner(
        app,
        paths,
        plugin_id,
        spec,
        args,
        env_map,
        restart_policy,
        runtime_events,
        spec.singleton,
    )
}

#[allow(clippy::too_many_arguments)]
fn spawn_sidecar_session_inner(
    app: &AppHandle,
    paths: &LukitPaths,
    plugin_id: &str,
    spec: &PluginSidecarSpec,
    args: &[String],
    env_map: &HashMap<String, String>,
    restart_policy: SidecarRestartPolicy,
    runtime_events: &[String],
    reuse_existing: bool,
) -> LukitResult<SidecarSessionInfo> {
    let _spawn_guard = spawn_lock()
        .lock()
        .map_err(|_| LukitError::InvalidPluginAction("Sidecar 启动锁异常".into()))?;

    if reuse_existing {
        if let Some(existing) = find_existing_session_info(plugin_id) {
            return Ok(existing);
        }
    }

    let bin_dir = paths.plugin_bin_dir(plugin_id);
    let canonical_bin_dir = fs::canonicalize(&bin_dir)
        .map_err(|_| LukitError::InvalidPluginAction("插件 bin 目录不存在".into()))?;
    let resolved_entry = spec.resolve_entry().ok_or_else(|| {
        LukitError::InvalidPluginAction(format!(
            "当前平台（{}-{}）未配置可用的 Sidecar 入口文件",
            std::env::consts::OS,
            std::env::consts::ARCH
        ))
    })?;
    let entry_path = fs::canonicalize(bin_dir.join(resolved_entry)).map_err(|_| {
        LukitError::InvalidPluginAction(format!("Sidecar 可执行文件不存在：{resolved_entry}"))
    })?;
    if !entry_path.starts_with(&canonical_bin_dir) {
        return Err(LukitError::InvalidPluginAction(
            "Sidecar 路径越界：必须位于插件 bin/ 目录内".into(),
        ));
    }

    if let Ok(guard) = sessions_map().lock() {
        let active = guard
            .values()
            .filter(|s| s.plugin_id == plugin_id)
            .count();
        if active >= MAX_SIDECAR_SESSIONS_PER_PLUGIN {
            return Err(LukitError::InvalidPluginAction(format!(
                "插件 {plugin_id} 最多同时运行 {MAX_SIDECAR_SESSIONS_PER_PLUGIN} 个流式 Sidecar 会话"
            )));
        }
    }

    let enriched_env = build_sidecar_env(app, paths, plugin_id, env_map);
    let subscribed_events = collect_subscribed_events(&spec.events, runtime_events);

    let mut child = spawn_child_process(&entry_path, &canonical_bin_dir, args, &enriched_env)?;
    let pid = child.id();
    let stdin = child.stdin.take();
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();

    let session_id = format!("sc-{}", SESSION_SEQ.fetch_add(1, Ordering::Relaxed));
    let started_at_ms = now_ms();
    let child_arc = Arc::new(Mutex::new(child));
    let stdin_arc = Arc::new(Mutex::new(stdin));
    let intentional_kill = Arc::new(AtomicBool::new(false));

    if let Ok(mut guard) = sessions_map().lock() {
        guard.insert(
            session_id.clone(),
            RunningSidecarSession {
                plugin_id: plugin_id.to_string(),
                pid,
                started_at_ms,
                restart_policy,
                restart_count: 0,
                subscribed_events,
                intentional_kill: Arc::clone(&intentional_kill),
                stdin: Arc::clone(&stdin_arc),
                child: Arc::clone(&child_arc),
            },
        );
    }
    crate::plugin::gateway::notify_fullscreen_watcher();

    attach_stdio_readers(
        app,
        plugin_id,
        &session_id,
        Arc::clone(&stdin_arc),
        stdout,
        stderr,
    );

    // 退出与失败自愈监控线程
    {
        let app_c = app.clone();
        let paths_c = paths.clone();
        let pid_str = plugin_id.to_string();
        let sid = session_id.clone();
        let args_owned = args.to_vec();
        let caller_env_owned = env_map.clone();
        std::thread::spawn(move || {
            let mut current_child = child_arc;
            let mut recent_restarts: Vec<Instant> = Vec::new();
            let mut total_restarts: u32 = 0;

            loop {
                let exit_code = wait_for_child_exit(&current_child);

                let was_killed = intentional_kill.load(Ordering::Acquire);
                let is_failure = exit_code != Some(0);
                if was_killed || restart_policy != SidecarRestartPolicy::OnFailure || !is_failure {
                    if let Ok(mut guard) = sessions_map().lock() {
                        guard.remove(&sid);
                    }
                    emit_sidecar_event(
                        &app_c,
                        &pid_str,
                        json!({
                            "type": "lukit:sidecar-event",
                            "pluginId": pid_str,
                            "sessionId": sid,
                            "event": "exit",
                            "code": exit_code,
                            "circuitBroken": false,
                        }),
                    );
                    break;
                }

                let now = Instant::now();
                recent_restarts.retain(|t| now.duration_since(*t).as_secs() < RESTART_WINDOW_SECS);
                if recent_restarts.len() >= MAX_RESTARTS_PER_WINDOW {
                    if let Ok(mut guard) = sessions_map().lock() {
                        guard.remove(&sid);
                    }
                    emit_sidecar_event(
                        &app_c,
                        &pid_str,
                        json!({
                            "type": "lukit:sidecar-event",
                            "pluginId": pid_str,
                            "sessionId": sid,
                            "event": "exit",
                            "code": exit_code,
                            "circuitBroken": true,
                        }),
                    );
                    break;
                }

                let attempt = recent_restarts.len() + 1;
                let delay_ms = 1000u64 << recent_restarts.len();
                recent_restarts.push(now);

                emit_sidecar_event(
                    &app_c,
                    &pid_str,
                    json!({
                        "type": "lukit:sidecar-event",
                        "pluginId": pid_str,
                        "sessionId": sid,
                        "event": "restarting",
                        "code": exit_code,
                        "attempt": attempt,
                        "delayMs": delay_ms,
                    }),
                );

                let steps = (delay_ms / 100).max(1);
                let mut aborted = false;
                for _ in 0..steps {
                    if intentional_kill.load(Ordering::Acquire) {
                        aborted = true;
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(100));
                }
                if aborted {
                    if let Ok(mut guard) = sessions_map().lock() {
                        guard.remove(&sid);
                    }
                    break;
                }

                let refreshed_env =
                    build_sidecar_env(&app_c, &paths_c, &pid_str, &caller_env_owned);
                match spawn_child_process(
                    &entry_path,
                    &canonical_bin_dir,
                    &args_owned,
                    &refreshed_env,
                ) {
                    Ok(mut next_child) => {
                        let new_pid = next_child.id();
                        let next_stdin = next_child.stdin.take();
                        let next_stdout = next_child.stdout.take();
                        let next_stderr = next_child.stderr.take();
                        let next_child_arc = Arc::new(Mutex::new(next_child));
                        total_restarts = total_restarts.saturating_add(1);

                        if let Ok(mut s_guard) = stdin_arc.lock() {
                            *s_guard = next_stdin;
                        }
                        if let Ok(mut guard) = sessions_map().lock() {
                            if let Some(entry) = guard.get_mut(&sid) {
                                entry.pid = new_pid;
                                entry.started_at_ms = now_ms();
                                entry.restart_count = total_restarts;
                                entry.child = Arc::clone(&next_child_arc);
                            } else {
                                terminate_session_gracefully(
                                    &stdin_arc,
                                    &next_child_arc,
                                    "aborted",
                                );
                                break;
                            }
                        }

                        attach_stdio_readers(
                            &app_c,
                            &pid_str,
                            &sid,
                            Arc::clone(&stdin_arc),
                            next_stdout,
                            next_stderr,
                        );
                        emit_sidecar_event(
                            &app_c,
                            &pid_str,
                            json!({
                                "type": "lukit:sidecar-event",
                                "pluginId": pid_str,
                                "sessionId": sid,
                                "event": "restarted",
                                "pid": new_pid,
                                "restartCount": total_restarts,
                            }),
                        );
                        current_child = next_child_arc;
                    }
                    Err(err) => {
                        if let Ok(mut guard) = sessions_map().lock() {
                            guard.remove(&sid);
                        }
                        emit_sidecar_event(
                            &app_c,
                            &pid_str,
                            json!({
                                "type": "lukit:sidecar-event",
                                "pluginId": pid_str,
                                "sessionId": sid,
                                "event": "exit",
                                "code": exit_code,
                                "data": format!("Sidecar 自动重启失败：{err}"),
                                "circuitBroken": true,
                            }),
                        );
                        break;
                    }
                }
            }
        });
    }

    Ok(SidecarSessionInfo {
        session_id,
        pid,
        started_at_ms,
        restart_policy: restart_policy.as_str().to_string(),
        restart_count: 0,
        reused: false,
    })
}

/// 向已声明订阅对应事件的活跃 Sidecar 推送标准化宿主事件 JSON-Line（`lukit:host-event`）。
pub fn broadcast_host_event_to_sidecars(
    target_plugin_id: Option<&str>,
    event_name: &str,
    payload: Value,
) {
    let targets: Vec<Arc<Mutex<Option<ChildStdin>>>> = {
        let Ok(guard) = sessions_map().lock() else {
            return;
        };
        guard
            .values()
            .filter(|e| {
                if let Some(pid) = target_plugin_id {
                    if e.plugin_id != pid {
                        return false;
                    }
                }
                e.subscribed_events.contains("*") || e.subscribed_events.contains(event_name)
            })
            .map(|e| Arc::clone(&e.stdin))
            .collect()
    };

    if targets.is_empty() {
        return;
    }

    let line = json!({
        "protocolVersion": 2,
        "type": "lukit:host-event",
        "event": event_name,
        "payload": payload,
    })
    .to_string();

    std::thread::spawn(move || {
        for stdin_arc in targets {
            let _ = write_line_to_stdin(&stdin_arc, &line);
        }
    });
}

/// 向指定插件归属的流式 Sidecar 会话写入一行指令
pub fn send_sidecar_session(plugin_id: &str, session_id: &str, line: &str) -> LukitResult<()> {
    let stdin_arc = {
        let guard = sessions_map()
            .lock()
            .map_err(|_| LukitError::InvalidPluginAction("Sidecar 会话锁异常".into()))?;
        let entry = guard.get(session_id).ok_or_else(|| {
            LukitError::InvalidPluginAction(format!("未找到运行中的 Sidecar 会话：{session_id}"))
        })?;
        if entry.plugin_id != plugin_id {
            return Err(LukitError::PermissionDenied {
                plugin_id: plugin_id.to_string(),
                permission: "sidecar.send(cross-plugin)".to_string(),
            });
        }
        Arc::clone(&entry.stdin)
    };

    let mut stdin_guard = stdin_arc
        .lock()
        .map_err(|_| LukitError::InvalidPluginAction("Sidecar stdin 锁异常".into()))?;
    let stdin = stdin_guard
        .as_mut()
        .ok_or_else(|| LukitError::InvalidPluginAction("Sidecar stdin 已关闭".into()))?;
    stdin.write_all(line.as_bytes())?;
    if !line.ends_with('\n') {
        stdin.write_all(b"\n")?;
    }
    stdin.flush()?;
    Ok(())
}

/// 优雅终止指定插件的单个或全部流式 Sidecar 会话
pub fn kill_sidecar_sessions(plugin_id: &str, session_id: Option<&str>) -> usize {
    let targets: Vec<(Arc<Mutex<Option<ChildStdin>>>, Arc<Mutex<Child>>)> = {
        let Ok(mut guard) = sessions_map().lock() else {
            return 0;
        };
        if let Some(sid) = session_id.map(str::trim).filter(|s| !s.is_empty()) {
            let owned = guard
                .get(sid)
                .map(|e| e.plugin_id == plugin_id)
                .unwrap_or(false);
            if !owned {
                return 0;
            }
            guard
                .remove(sid)
                .map(|e| {
                    e.intentional_kill.store(true, Ordering::Release);
                    vec![(e.stdin, e.child)]
                })
                .unwrap_or_default()
        } else {
            let ids: Vec<String> = guard
                .iter()
                .filter(|(_, e)| e.plugin_id == plugin_id)
                .map(|(k, _)| k.clone())
                .collect();
            ids.into_iter()
                .filter_map(|id| {
                    guard.remove(&id).map(|e| {
                        e.intentional_kill.store(true, Ordering::Release);
                        (e.stdin, e.child)
                    })
                })
                .collect()
        }
    };

    let count = targets.len();
    for (stdin_arc, child_arc) in targets {
        terminate_session_gracefully(&stdin_arc, &child_arc, "plugin-stop");
    }
    count
}

/// 宿主退出时并行优雅清理全部插件的活跃 Sidecar 会话（总耗时上限约 300ms）
pub fn kill_all_sidecar_sessions(reason: &str) -> usize {
    let targets: Vec<(Arc<Mutex<Option<ChildStdin>>>, Arc<Mutex<Child>>)> = {
        let Ok(mut guard) = sessions_map().lock() else {
            return 0;
        };
        guard
            .drain()
            .map(|(_, e)| {
                e.intentional_kill.store(true, Ordering::Release);
                (e.stdin, e.child)
            })
            .collect()
    };

    let count = targets.len();
    if count == 0 {
        return 0;
    }

    let reason_owned = reason.to_string();
    let handles: Vec<_> = targets
        .into_iter()
        .map(|(stdin_arc, child_arc)| {
            let r = reason_owned.clone();
            std::thread::spawn(move || {
                terminate_session_gracefully(&stdin_arc, &child_arc, &r);
            })
        })
        .collect();
    for h in handles {
        let _ = h.join();
    }
    count
}

/// 列出指定插件当前活跃的流式 Sidecar 会话
pub fn list_sidecar_sessions(plugin_id: &str) -> Vec<SidecarSessionInfo> {
    let Ok(guard) = sessions_map().lock() else {
        return Vec::new();
    };
    guard
        .iter()
        .filter(|(_, e)| e.plugin_id == plugin_id)
        .map(|(sid, e)| SidecarSessionInfo {
            session_id: sid.clone(),
            pid: e.pid,
            started_at_ms: e.started_at_ms,
            restart_policy: e.restart_policy.as_str().to_string(),
            restart_count: e.restart_count,
            reused: false,
        })
        .collect()
}

/// 列出全部插件当前活跃的流式 Sidecar 会话（供任务管理器采集 PID/CPU/内存）
pub fn list_all_sidecar_sessions() -> Vec<(String, SidecarSessionInfo)> {
    let Ok(guard) = sessions_map().lock() else {
        return Vec::new();
    };
    guard
        .iter()
        .map(|(sid, e)| {
            (
                e.plugin_id.clone(),
                SidecarSessionInfo {
                    session_id: sid.clone(),
                    pid: e.pid,
                    started_at_ms: e.started_at_ms,
                    restart_policy: e.restart_policy.as_str().to_string(),
                    restart_count: e.restart_count,
                    reused: false,
                },
            )
        })
        .collect()
}
