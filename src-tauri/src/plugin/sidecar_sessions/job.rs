use std::collections::HashMap;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::json;
use tauri::{AppHandle, Manager};

use crate::error::LukitResult;
use crate::paths::LukitPaths;

/// 优雅退出等待上限（毫秒）：先写 lukit:shutdown 并关闭 stdin 触发 EOF，超时后再强杀
const SIDECAR_GRACEFUL_SHUTDOWN_TIMEOUT_MS: u64 = 300;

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
pub(crate) fn assign_child_to_host_job(child: &Child) {
    use std::os::windows::io::AsRawHandle;
    use std::sync::OnceLock;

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
pub(crate) fn assign_child_to_host_job(_child: &Child) {}

/// 为所有插件 Sidecar 启动路径（长驻会话、一次性 RPC、无头动作、Kind B 行内预览）构造统一的基础宿主环境变量
pub(crate) fn build_plugin_sidecar_base_env(
    paths: &LukitPaths,
    plugin_id: &str,
) -> Vec<(String, String)> {
    let plugin_dir = paths.plugin_dir(plugin_id);
    let plugin_data_dir = paths.plugin_data_dir(plugin_id);
    let _ = std::fs::create_dir_all(&plugin_data_dir);
    vec![
        ("LUKIT_PLUGIN_ID".to_string(), plugin_id.to_string()),
        (
            "LUKIT_PLUGIN_DIR".to_string(),
            plugin_dir.to_string_lossy().to_string(),
        ),
        (
            "LUKIT_PLUGIN_DATA_DIR".to_string(),
            plugin_data_dir.to_string_lossy().to_string(),
        ),
        (
            "LUKIT_DATA_ROOT".to_string(),
            paths.root.to_string_lossy().to_string(),
        ),
        (
            "LUKIT_HOST_VERSION".to_string(),
            env!("CARGO_PKG_VERSION").to_string(),
        ),
        (
            "LUKIT_ELEVATED".to_string(),
            if is_process_elevated() { "1" } else { "0" }.to_string(),
        ),
        ("LUKIT_SIDECAR_PROTOCOL".to_string(), "2".to_string()),
    ]
}

/// 为 Sidecar 组装环境变量：保留调用方传入项，并注入标准只读宿主上下文环境变量（LUKIT_*）
pub(super) fn build_sidecar_env(
    app: &AppHandle,
    paths: &LukitPaths,
    plugin_id: &str,
    caller_env: &HashMap<String, String>,
) -> HashMap<String, String> {
    let mut env = caller_env.clone();
    for (k, v) in build_plugin_sidecar_base_env(paths, plugin_id) {
        env.insert(k, v);
    }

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

    env.insert("LUKIT_THEME".to_string(), theme);
    env.insert("LUKIT_MATERIAL".to_string(), material);
    if !accent.is_empty() {
        env.insert("LUKIT_ACCENT".to_string(), accent);
    }
    env
}

pub(super) fn spawn_child_process(
    entry_path: &PathBuf,
    canonical_bin_dir: &PathBuf,
    args: &[String],
    env_map: &HashMap<String, String>,
) -> LukitResult<Child> {
    let clean_cwd = crate::plugin::gateway::strip_windows_verbatim_prefix(canonical_bin_dir);
    let mut cmd = Command::new(entry_path);
    cmd.current_dir(&clean_cwd)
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

pub(super) fn write_line_to_stdin(
    stdin_arc: &Arc<Mutex<Option<ChildStdin>>>,
    line: &str,
) -> bool {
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
pub(super) fn terminate_session_gracefully(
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
