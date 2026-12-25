use std::collections::HashMap;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::Serialize;
use serde_json::{json, Value};
use tauri::{AppHandle, Emitter, Manager};

use crate::error::{LukitError, LukitResult};
use crate::paths::LukitPaths;
use crate::plugin::manifest::PluginSidecarSpec;

pub const EVENT_SIDECAR_EVENT: &str = "lukit://sidecar-event";
const MAX_SIDECAR_SESSIONS_PER_PLUGIN: usize = 2;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SidecarSessionInfo {
    pub session_id: String,
    pub pid: u32,
    pub started_at_ms: u64,
}

struct RunningSidecarSession {
    plugin_id: String,
    pid: u32,
    started_at_ms: u64,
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
    // 1. 推送给主窗口（由 PluginHostView 转发给当前停靠 iframe）
    if let Some(main) = app.get_webview_window(crate::window::MAIN_WINDOW_LABEL) {
        let _ = main.emit(EVENT_SIDECAR_EVENT, payload.clone());
    }
    // 2. 推送给该插件打开的所有独立窗口（使用统一转义后的窗口前缀，兼容含点号的域名型 plugin_id）
    let prefix = crate::window::plugin_window_prefix(plugin_id);
    for (label, win) in app.webview_windows() {
        if label.starts_with(&prefix) {
            crate::window::dispatch_plugin_window_message(&win, &payload);
        }
    }
}

/// 启动受控的长驻流式 Sidecar 会话（用于录屏、持续键鼠监听等长生命周期任务）
pub fn spawn_sidecar_session(
    app: &AppHandle,
    paths: &LukitPaths,
    plugin_id: &str,
    spec: &PluginSidecarSpec,
    args: &[String],
    env_map: &HashMap<String, String>,
) -> LukitResult<SidecarSessionInfo> {
    let bin_dir = paths.plugin_bin_dir(plugin_id);
    let canonical_bin_dir = fs::canonicalize(&bin_dir)
        .map_err(|_| LukitError::InvalidPluginAction("插件 bin 目录不存在".into()))?;
    let entry_path = fs::canonicalize(bin_dir.join(&spec.entry)).map_err(|_| {
        LukitError::InvalidPluginAction(format!("Sidecar 可执行文件不存在：{}", spec.entry))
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

    let mut cmd = Command::new(&entry_path);
    cmd.current_dir(&canonical_bin_dir)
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

    let mut child = cmd.spawn()?;
    let pid = child.id();
    let stdin = child.stdin.take();
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();

    let session_id = format!("sc-{}", SESSION_SEQ.fetch_add(1, Ordering::Relaxed));
    let started_at_ms = now_ms();
    let child_arc = Arc::new(Mutex::new(child));
    let stdin_arc = Arc::new(Mutex::new(stdin));

    if let Ok(mut guard) = sessions_map().lock() {
        guard.insert(
            session_id.clone(),
            RunningSidecarSession {
                plugin_id: plugin_id.to_string(),
                pid,
                started_at_ms,
                stdin: stdin_arc,
                child: Arc::clone(&child_arc),
            },
        );
    }

    // stdout 逐行读取并推送（自动尝试解析 JSON-Lines）
    if let Some(out) = stdout {
        let app_c = app.clone();
        let pid_str = plugin_id.to_string();
        let sid = session_id.clone();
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

    // stderr 逐行读取并推送
    if let Some(err) = stderr {
        let app_c = app.clone();
        let pid_str = plugin_id.to_string();
        let sid = session_id.clone();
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

    // 退出监控线程：自动清理会话表并派发 exit 事件
    {
        let app_c = app.clone();
        let pid_str = plugin_id.to_string();
        let sid = session_id.clone();
        std::thread::spawn(move || {
            let exit_code = loop {
                let maybe_status = child_arc
                    .lock()
                    .ok()
                    .and_then(|mut c| c.try_wait().ok().flatten());
                if let Some(status) = maybe_status {
                    break status.code();
                }
                std::thread::sleep(std::time::Duration::from_millis(80));
            };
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
                }),
            );
        });
    }

    Ok(SidecarSessionInfo {
        session_id,
        pid,
        started_at_ms,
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
                .map(|e| vec![e.child])
                .unwrap_or_default()
        } else {
            let ids: Vec<String> = guard
                .iter()
                .filter(|(_, e)| e.plugin_id == plugin_id)
                .map(|(k, _)| k.clone())
                .collect();
            ids.into_iter()
                .filter_map(|id| guard.remove(&id).map(|e| e.child))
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
    let mut items: Vec<SidecarSessionInfo> = guard
        .iter()
        .filter(|(_, e)| e.plugin_id == plugin_id)
        .map(|(sid, e)| SidecarSessionInfo {
            session_id: sid.clone(),
            pid: e.pid,
            started_at_ms: e.started_at_ms,
        })
        .collect();
    items.sort_by_key(|i| i.started_at_ms);
    items
}

/// 列出全部插件当前活跃的流式 Sidecar 会话（供任务管理器采集进程资源使用）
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
                },
            )
        })
        .collect()
}
