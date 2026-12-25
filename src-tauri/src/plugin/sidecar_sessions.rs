use std::collections::HashMap;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::Serialize;
use serde_json::{json, Value};
use tauri::{AppHandle, Emitter, Manager};

use crate::error::{LukitError, LukitResult};
use crate::paths::LukitPaths;
use crate::plugin::manifest::PluginSidecarSpec;

pub const EVENT_SIDECAR_EVENT: &str = "lukit://sidecar-event";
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
}

struct RunningSidecarSession {
    plugin_id: String,
    pid: u32,
    started_at_ms: u64,
    restart_policy: SidecarRestartPolicy,
    restart_count: u32,
    intentional_kill: Arc<AtomicBool>,
    stdin: Arc<Mutex<Option<ChildStdin>>>,
    child: Arc<Mutex<Child>>,
}

static SIDECAR_SESSIONS: OnceLock<Mutex<HashMap<String, RunningSidecarSession>>> = OnceLock::new();
static SESSION_SEQ: AtomicU64 = AtomicU64::new(1);

fn sessions_map() -> &'static Mutex<HashMap<String, RunningSidecarSession>> {
    SIDECAR_SESSIONS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn emit_sidecar_event(app: &AppHandle, plugin_id: &str, payload: Value) {
    if let Some(main) = app.get_webview_window(crate::window::MAIN_WINDOW_LABEL) {
        let _ = main.emit(EVENT_SIDECAR_EVENT, payload.clone());
    }
    let prefix = crate::window::plugin_window_prefix(plugin_id);
    for (label, win) in app.webview_windows() {
        if label.starts_with(&prefix) {
            crate::window::dispatch_plugin_window_message(&win, &payload);
        }
    }
}

fn spawn_child_process(
    entry_path: &PathBuf,
    canonical_bin_dir: &PathBuf,
    args: &[String],
    env_map: &HashMap<String, String>,
) -> LukitResult<Child> {
    let mut cmd = Command::new(entry_path);
    cmd.current_dir(canonical_bin_dir)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for (k, v) in env_map {
        if !k.trim().is_empty() {
            cmd.env(k.trim(), v);
        }
    }
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    Ok(cmd.spawn()?)
}

fn attach_stdio_readers(
    app: &AppHandle,
    plugin_id: &str,
    session_id: &str,
    stdout: Option<std::process::ChildStdout>,
    stderr: Option<std::process::ChildStderr>,
) {
    if let Some(out) = stdout {
        let app_c = app.clone();
        let pid_str = plugin_id.to_string();
        let sid = session_id.to_string();
        std::thread::spawn(move || {
            let reader = BufReader::new(out);
            for line in reader.lines().map_while(Result::ok) {
                let parsed_json = serde_json::from_str::<Value>(&line).ok();
                emit_sidecar_event(
                    &app_c,
                    &pid_str,
                    json!({
                        "type": "lukit:sidecar-event",
                        "pluginId": pid_str,
                        "sessionId": sid,
                        "event": "stdout",
                        "data": line,
                        "json": parsed_json,
                    }),
                );
            }
        });
    }

    if let Some(err) = stderr {
        let app_c = app.clone();
        let pid_str = plugin_id.to_string();
        let sid = session_id.to_string();
        std::thread::spawn(move || {
            let reader = BufReader::new(err);
            for line in reader.lines().map_while(Result::ok) {
                emit_sidecar_event(
                    &app_c,
                    &pid_str,
                    json!({
                        "type": "lukit:sidecar-event",
                        "pluginId": pid_str,
                        "sessionId": sid,
                        "event": "stderr",
                        "data": line,
                    }),
                );
            }
        });
    }
}

/// 启动受控的长驻流式 Sidecar 会话（支持 on-failure 指数退避自愈与 5 分钟 3 次熔断）
pub fn spawn_sidecar_session(
    app: &AppHandle,
    paths: &LukitPaths,
    plugin_id: &str,
    spec: &PluginSidecarSpec,
    args: &[String],
    env_map: &HashMap<String, String>,
    restart_policy: SidecarRestartPolicy,
) -> LukitResult<SidecarSessionInfo> {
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

    let mut child = spawn_child_process(&entry_path, &canonical_bin_dir, args, env_map)?;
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
                intentional_kill: Arc::clone(&intentional_kill),
                stdin: Arc::clone(&stdin_arc),
                child: Arc::clone(&child_arc),
            },
        );
    }

    attach_stdio_readers(app, plugin_id, &session_id, stdout, stderr);

    // 退出与失败自愈监控线程
    {
        let app_c = app.clone();
        let pid_str = plugin_id.to_string();
        let sid = session_id.clone();
        let args_owned = args.to_vec();
        let env_owned = env_map.clone();
        std::thread::spawn(move || {
            let mut current_child = child_arc;
            let mut recent_restarts: Vec<Instant> = Vec::new();
            let mut total_restarts: u32 = 0;

            loop {
                let exit_code = loop {
                    let maybe_status = current_child
                        .lock()
                        .ok()
                        .and_then(|mut c| c.try_wait().ok().flatten());
                    if let Some(status) = maybe_status {
                        break status.code();
                    }
                    std::thread::sleep(Duration::from_millis(80));
                };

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

                // 滚动窗口熔断检查（5 分钟内最多重启 3 次）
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
                let delay_ms = 1000u64 << recent_restarts.len(); // 1s, 2s, 4s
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

                // 分片等待退避时间，确保强杀时能立刻中止重启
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

                match spawn_child_process(&entry_path, &canonical_bin_dir, &args_owned, &env_owned) {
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
                                // 会话在重启间隙已被强杀清理，立即终止新进程
                                if let Ok(mut c) = next_child_arc.lock() {
                                    let _ = c.kill();
                                    let _ = c.wait();
                                }
                                break;
                            }
                        }

                        attach_stdio_readers(&app_c, &pid_str, &sid, next_stdout, next_stderr);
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
    })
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

/// 终止指定插件的单个或全部流式 Sidecar 会话
pub fn kill_sidecar_sessions(plugin_id: &str, session_id: Option<&str>) -> usize {
    let targets: Vec<Arc<Mutex<Child>>> = {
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
                    vec![e.child]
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
                        e.child
                    })
                })
                .collect()
        }
    };

    let count = targets.len();
    for child_arc in targets {
        if let Ok(mut child) = child_arc.lock() {
            let _ = child.kill();
            let _ = child.wait();
        }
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
                },
            )
        })
        .collect()
}
