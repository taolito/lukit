use std::collections::{HashMap, HashSet};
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
/// 优雅退出等待上限（毫秒）：先写 lukit:shutdown 并关闭 stdin 触发 EOF，超时后再强杀
const SIDECAR_GRACEFUL_SHUTDOWN_TIMEOUT_MS: u64 = 300;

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

/// 检测当前 Lukit 宿主进程是否以管理员 / root 权限运行
#[cfg(target_os = "windows")]
pub fn is_process_elevated() -> bool {
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
    use windows_sys::Win32::Security::{
        GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY,
    };
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

    unsafe {
        let mut token: HANDLE = std::ptr::null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 || token.is_null() {
            return false;
        }
        let mut elevation: TOKEN_ELEVATION = std::mem::zeroed();
        let mut ret_len: u32 = 0;
        let ok = GetTokenInformation(
            token,
            TokenElevation,
            &mut elevation as *mut _ as *mut _,
            std::mem::size_of::<TOKEN_ELEVATION>() as u32,
            &mut ret_len,
        );
        CloseHandle(token);
        ok != 0 && elevation.TokenIsElevated != 0
    }
}

#[cfg(unix)]
pub fn is_process_elevated() -> bool {
    extern "C" {
        fn geteuid() -> u32;
    }
    unsafe { geteuid() == 0 }
}

#[cfg(not(any(target_os = "windows", unix)))]
pub fn is_process_elevated() -> bool {
    false
}

/// Windows 进程级 Job Object：绑定 JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE，
/// 确保即使宿主异常崩溃或被强杀，所有 Sidecar 子进程也会由内核自动清理，绝不残留孤儿进程。
#[cfg(target_os = "windows")]
fn assign_child_to_host_job(child: &Child) {
    use std::os::windows::io::AsRawHandle;

    #[repr(C)]
    struct JobObjectBasicLimitInformation {
        per_process_user_time_limit: i64,
        per_job_user_time_limit: i64,
        limit_flags: u32,
        minimum_working_set_size: usize,
        maximum_working_set_size: usize,
        active_process_limit: u32,
        affinity: usize,
        priority_class: u32,
        scheduling_class: u32,
    }

    #[repr(C)]
    struct IoCounters {
        read_operation_count: u64,
        write_operation_count: u64,
        other_operation_count: u64,
        read_transfer_count: u64,
        write_transfer_count: u64,
        other_transfer_count: u64,
    }

    #[repr(C)]
    struct JobObjectExtendedLimitInformation {
        basic_limit_information: JobObjectBasicLimitInformation,
        io_info: IoCounters,
        process_memory_limit: usize,
        job_memory_limit: usize,
        peak_process_memory_used: usize,
        peak_job_memory_used: usize,
    }

    const JOB_OBJECT_EXTENDED_LIMIT_INFORMATION_CLASS: i32 = 9;
    const JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE: u32 = 0x0000_2000;

    #[link(name = "kernel32")]
    extern "system" {
        fn CreateJobObjectW(
            lp_job_attributes: *const std::ffi::c_void,
            lp_name: *const u16,
        ) -> *mut std::ffi::c_void;
        fn SetInformationJobObject(
            h_job: *mut std::ffi::c_void,
            job_object_information_class: i32,
            lp_job_object_information: *const std::ffi::c_void,
            cb_job_object_information_length: u32,
        ) -> i32;
        fn AssignProcessToJobObject(
            h_job: *mut std::ffi::c_void,
            h_process: *mut std::ffi::c_void,
        ) -> i32;
    }

    static HOST_JOB_HANDLE: OnceLock<usize> = OnceLock::new();
    let job_ptr = *HOST_JOB_HANDLE.get_or_init(|| unsafe {
        let handle = CreateJobObjectW(std::ptr::null(), std::ptr::null());
        if handle.is_null() {
            return 0;
        }
        let mut info: JobObjectExtendedLimitInformation = std::mem::zeroed();
        info.basic_limit_information.limit_flags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        let ok = SetInformationJobObject(
            handle,
            JOB_OBJECT_EXTENDED_LIMIT_INFORMATION_CLASS,
            &info as *const _ as *const _,
            std::mem::size_of::<JobObjectExtendedLimitInformation>() as u32,
        );
        if ok == 0 {
            return 0;
        }
        handle as usize
    });

    if job_ptr != 0 {
        unsafe {
            let _ = AssignProcessToJobObject(job_ptr as *mut _, child.as_raw_handle() as *mut _);
        }
    }
}

#[cfg(not(target_os = "windows"))]
fn assign_child_to_host_job(_child: &Child) {}

fn emit_sidecar_event(app: &AppHandle, plugin_id: &str, payload: Value) {
    if let Some(main) = app.get_webview_window(crate::window::MAIN_WINDOW_LABEL) {
        let _ = main.emit_to(main.label(), EVENT_SIDECAR_EVENT, payload.clone());
    }
    let prefix = crate::window::plugin_window_prefix(plugin_id);
    for (label, win) in app.webview_windows() {
        if label.starts_with(&prefix) {
            crate::window::dispatch_plugin_window_message(&win, &payload);
        }
    }
}

/// 为 Sidecar 组装环境变量：保留调用方传入项，并注入标准只读宿主上下文环境变量（LUKIT_*）
fn build_sidecar_env(
    app: &AppHandle,
    paths: &LukitPaths,
    plugin_id: &str,
    caller_env: &HashMap<String, String>,
) -> HashMap<String, String> {
    let mut env = caller_env.clone();
    let plugin_dir = paths.plugin_dir(plugin_id);
    let plugin_dir_str = plugin_dir.to_string_lossy().to_string();
    let plugin_data_dir = paths.plugin_data_dir(plugin_id);
    let _ = std::fs::create_dir_all(&plugin_data_dir);
    let plugin_data_dir_str = plugin_data_dir.to_string_lossy().to_string();

    let (theme, material) = app
        .try_state::<crate::commands::AppState>()
        .and_then(|s| {
            s.config
                .lock()
                .ok()
                .map(|c| (c.theme.clone(), c.material.clone()))
        })
        .unwrap_or_else(|| ("dark".to_string(), "mica".to_string()));

    let accent = crate::plugin::gateway::get_taskbar_appearance()
        .accent_color
        .unwrap_or_default();

    env.insert("LUKIT_PLUGIN_ID".to_string(), plugin_id.to_string());
    env.insert("LUKIT_PLUGIN_DIR".to_string(), plugin_dir_str);
    env.insert("LUKIT_PLUGIN_DATA_DIR".to_string(), plugin_data_dir_str);
    env.insert("LUKIT_THEME".to_string(), theme);
    env.insert("LUKIT_MATERIAL".to_string(), material);
    if !accent.is_empty() {
        env.insert("LUKIT_ACCENT".to_string(), accent);
    }
    env.insert(
        "LUKIT_ELEVATED".to_string(),
        if is_process_elevated() { "1" } else { "0" }.to_string(),
    );
    env.insert("LUKIT_SIDECAR_PROTOCOL".to_string(), "2".to_string());
    env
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
    let child = cmd.spawn()?;
    assign_child_to_host_job(&child);
    Ok(child)
}

fn write_line_to_stdin(stdin_arc: &Arc<Mutex<Option<ChildStdin>>>, line: &str) -> bool {
    let Ok(mut guard) = stdin_arc.lock() else {
        return false;
    };
    let Some(stdin) = guard.as_mut() else {
        return false;
    };
    if stdin.write_all(line.as_bytes()).is_err() {
        return false;
    }
    if !line.ends_with('\n') && stdin.write_all(b"\n").is_err() {
        return false;
    }
    stdin.flush().is_ok()
}

/// 优雅终止单个 Sidecar：发送 lukit:shutdown JSON 帧 → 关闭 stdin 触发 EOF → 等待最多 300ms → 超时强杀
fn terminate_session_gracefully(
    stdin_arc: &Arc<Mutex<Option<ChildStdin>>>,
    child_arc: &Arc<Mutex<Child>>,
    reason: &str,
) {
    let shutdown_line = json!({
        "protocolVersion": 2,
        "type": "lukit:shutdown",
        "reason": reason,
    })
    .to_string();

    if let Ok(mut guard) = stdin_arc.lock() {
        if let Some(mut stdin) = guard.take() {
            let _ = stdin.write_all(shutdown_line.as_bytes());
            let _ = stdin.write_all(b"\n");
            let _ = stdin.flush();
            drop(stdin);
        }
    }

    let deadline = Instant::now() + Duration::from_millis(SIDECAR_GRACEFUL_SHUTDOWN_TIMEOUT_MS);
    loop {
        let exited = child_arc
            .lock()
            .ok()
            .and_then(|mut c| c.try_wait().ok().flatten())
            .is_some();
        if exited {
            return;
        }
        if Instant::now() >= deadline {
            break;
        }
        std::thread::sleep(Duration::from_millis(15));
    }

    if let Ok(mut child) = child_arc.lock() {
        let _ = child.kill();
        let _ = child.wait();
    }
}

/// 处理 Sidecar 通过 stdout 发送的反向宿主控制帧（`{"type":"lukit:host-call","action":"...","payload":{...},"requestId":"..."}`）
/// 即使插件处于 0-WebView 无头常驻态，也可安全唤起主面板/设置页、推送系统通知、更新托盘菜单或调用标准网关能力。
fn handle_sidecar_host_call(
    app: &AppHandle,
    plugin_id: &str,
    stdin_arc: &Arc<Mutex<Option<ChildStdin>>>,
    msg: &Value,
) {
    let request_id = msg.get("requestId").cloned().unwrap_or(Value::Null);
    let action = msg
        .get("action")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .unwrap_or("")
        .to_string();
    let payload = msg.get("payload").cloned().unwrap_or_else(|| json!({}));

    let app_c = app.clone();
    let pid_owned = plugin_id.to_string();
    let stdin_c = Arc::clone(stdin_arc);

    tauri::async_runtime::spawn(async move {
        let result: LukitResult<Value> = async {
            if action.is_empty() {
                return Err(LukitError::InvalidPluginAction(
                    "lukit:host-call 缺少 action".into(),
                ));
            }
            // 禁止 Sidecar 递归操控自身会话生命周期（防止 fork 炸弹）
            if matches!(
                action.as_str(),
                "sidecar.spawn" | "sidecar.ensure" | "sidecar.kill" | "sidecar.send"
            ) {
                return Err(LukitError::PermissionDenied {
                    plugin_id: pid_owned.clone(),
                    permission: format!("sidecar.hostCall({action})"),
                });
            }

            let (paths, history) = app_c
                .try_state::<crate::commands::AppState>()
                .map(|s| (s.paths.clone(), s.clipboard_history.clone()))
                .ok_or_else(|| LukitError::InvalidPluginAction("宿主路径状态不可用".into()))?;

            match action.as_str() {
                "host.openPlugin" | "ui.openMain" => {
                    let manifest =
                        crate::plugin::cache::get_enabled_manifest_cached(&paths, &pid_owned)?;
                    let requested_page = payload
                        .get("pageId")
                        .or_else(|| payload.get("featureCode"))
                        .and_then(|v| v.as_str())
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string);
                    let effective_feature = requested_page
                        .or_else(|| {
                            crate::plugin::manifest::resolve_declared_pages(&manifest)
                                .into_iter()
                                .find(|p| p.kind == "main" && p.default)
                                .map(|p| p.id)
                        })
                        .or_else(|| manifest.features.first().map(|f| f.code.clone()))
                        .unwrap_or_else(|| "default".to_string());
                    let route = payload
                        .get("route")
                        .and_then(|v| v.as_str())
                        .map(str::to_string);
                    let params = payload.get("params").cloned();
                    let app_main = app_c.clone();
                    let pid_main = pid_owned.clone();
                    let _ = app_c.run_on_main_thread(move || {
                        let _ = crate::window::emit_open_plugin_with_route(
                            &app_main,
                            &pid_main,
                            &effective_feature,
                            route.as_deref(),
                            params,
                        );
                    });
                    Ok(json!({ "ok": true }))
                }
                "host.openSettings" | "ui.openSettings" => {
                    let _ =
                        crate::plugin::cache::get_enabled_manifest_cached(&paths, &pid_owned)?;
                    let params = payload.get("params").cloned();
                    let app_main = app_c.clone();
                    let pid_main = pid_owned.clone();
                    let _ = app_c.run_on_main_thread(move || {
                        let _ = crate::window::emit_open_plugin_with_route(
                            &app_main,
                            &pid_main,
                            "__settings__",
                            None,
                            params,
                        );
                    });
                    Ok(json!({ "ok": true }))
                }
                _ => {
                    crate::plugin::gateway::dispatch_plugin_action_async(
                        &app_c,
                        &paths,
                        &history,
                        &pid_owned,
                        &action,
                        payload,
                    )
                    .await
                }
            }
        }
        .await;

        let reply = match result {
            Ok(val) => json!({
                "protocolVersion": 2,
                "type": "lukit:host-reply",
                "requestId": request_id,
                "action": action,
                "ok": true,
                "result": val,
            }),
            Err(err) => json!({
                "protocolVersion": 2,
                "type": "lukit:host-reply",
                "requestId": request_id,
                "action": action,
                "ok": false,
                "error": err.to_string(),
            }),
        };
        if let Ok(line) = serde_json::to_string(&reply) {
            let _ = write_line_to_stdin(&stdin_c, &line);
        }
    });
}

fn attach_stdio_readers(
    app: &AppHandle,
    plugin_id: &str,
    session_id: &str,
    stdin_arc: Arc<Mutex<Option<ChildStdin>>>,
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
                if let Some(ref val) = parsed_json {
                    if val.get("type").and_then(|v| v.as_str()) == Some("lukit:host-call") {
                        handle_sidecar_host_call(&app_c, &pid_str, &stdin_arc, val);
                        continue;
                    }
                }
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
    // 串行化单实例检查与进程拉起，彻底消除 autostart 与主面板同时触发时的竞态双开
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
                                // 会话在重启间隙已被终止清理，立即优雅终止新进程
                                terminate_session_gracefully(&stdin_arc, &next_child_arc, "aborted");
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
/// `target_plugin_id` 为 `Some(id)` 时仅推送给该插件（例如托盘子菜单点击），为 `None` 时广播给所有订阅该事件的插件。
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
