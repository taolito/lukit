use serde_json::{json, Value};
use tauri::AppHandle;

use crate::error::{LukitError, LukitResult};
use crate::paths::LukitPaths;

use super::super::{is_shell_command_allowed, load_enabled_manifest, verify_plugin_permission};

pub(super) async fn handle(
    app: &AppHandle,
    paths: &LukitPaths,
    plugin_id: &str,
    action: &str,
    payload: Value,
) -> LukitResult<Value> {
    match action {
        "sidecar.spawn" | "sidecar.ensure" => {
            let manifest = verify_plugin_permission(paths, plugin_id, "sidecar.exec")?;
            let spec = manifest.sidecar.ok_or_else(|| {
                LukitError::InvalidPluginAction("该插件未在 manifest.json 中声明 sidecar".into())
            })?;
            let args: Vec<String> = payload
                .get("args")
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|v| v.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default();
            let env_map: std::collections::HashMap<String, String> = payload
                .get("env")
                .and_then(|v| v.as_object())
                .map(|obj| {
                    obj.iter()
                        .filter_map(|(k, v)| v.as_str().map(|s| (k.clone(), s.to_string())))
                        .collect()
                })
                .unwrap_or_default();
            let runtime_events: Vec<String> = payload
                .get("events")
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|v| v.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default();
            let restart_policy = crate::plugin::sidecar_sessions::SidecarRestartPolicy::parse(
                payload.get("restartPolicy").and_then(|v| v.as_str()),
            );
            let info = if action == "sidecar.ensure" {
                crate::plugin::sidecar_sessions::ensure_sidecar_session(
                    app,
                    paths,
                    plugin_id,
                    &spec,
                    &args,
                    &env_map,
                    restart_policy,
                    &runtime_events,
                )?
            } else {
                crate::plugin::sidecar_sessions::spawn_sidecar_session_with_events(
                    app,
                    paths,
                    plugin_id,
                    &spec,
                    &args,
                    &env_map,
                    restart_policy,
                    &runtime_events,
                )?
            };
            Ok(serde_json::to_value(info)?)
        }
        "sidecar.send" => {
            verify_plugin_permission(paths, plugin_id, "sidecar.exec")?;
            let session_id = payload
                .get("sessionId")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| LukitError::InvalidPluginAction("sidecar.send 缺少 sessionId".into()))?;
            let line = if let Some(s) = payload.get("data").and_then(|v| v.as_str()) {
                s.to_string()
            } else if let Some(j) = payload.get("json") {
                serde_json::to_string(j)?
            } else {
                return Err(LukitError::InvalidPluginAction(
                    "sidecar.send 必须传入 data 或 json".into(),
                ));
            };
            crate::plugin::sidecar_sessions::send_sidecar_session(plugin_id, session_id, &line)?;
            Ok(json!({ "ok": true, "sessionId": session_id }))
        }
        "sidecar.kill" => {
            verify_plugin_permission(paths, plugin_id, "sidecar.exec")?;
            let session_id = payload.get("sessionId").and_then(|v| v.as_str());
            let killed = crate::plugin::sidecar_sessions::kill_sidecar_sessions(plugin_id, session_id);
            Ok(json!({ "ok": true, "killed": killed }))
        }
        "sidecar.list" => {
            verify_plugin_permission(paths, plugin_id, "sidecar.exec")?;
            let items = crate::plugin::sidecar_sessions::list_sidecar_sessions(plugin_id);
            Ok(json!({ "items": items }))
        }
        "sidecar.invoke" => {
            let manifest = verify_plugin_permission(paths, plugin_id, "sidecar.exec")?;
            let spec = manifest.sidecar.ok_or_else(|| {
                LukitError::InvalidPluginAction("该插件未在 manifest.json 中声明 sidecar".into())
            })?;
            let method = payload
                .get("method")
                .and_then(|v| v.as_str())
                .filter(|s| !s.trim().is_empty())
                .ok_or_else(|| {
                    LukitError::InvalidPluginAction("sidecar.invoke 缺少字符串参数 method".into())
                })?
                .to_string();
            let params = payload.get("params").cloned().unwrap_or_else(|| json!({}));
            let bin_dir = paths.plugin_bin_dir(plugin_id);
            let timeout_ms = spec.timeout_ms.unwrap_or(15_000).clamp(1_000, 60_000);
            let resolved_entry = spec
                .resolve_entry()
                .ok_or_else(|| {
                    LukitError::InvalidPluginAction(format!(
                        "当前平台（{}-{}）未配置可用的 Sidecar 入口文件",
                        std::env::consts::OS,
                        std::env::consts::ARCH
                    ))
                })?
                .to_string();

            let paths_cloned = paths.clone();
            let pid_owned = plugin_id.to_string();
            tauri::async_runtime::spawn_blocking(move || {
                invoke_oneshot_sidecar_rpc(
                    &paths_cloned,
                    &pid_owned,
                    &bin_dir,
                    &resolved_entry,
                    &method,
                    params,
                    timeout_ms,
                )
            })
            .await
            .map_err(|e| LukitError::InvalidPluginAction(format!("Sidecar 调用线程异常：{e}")))?
        }
        "shell.exec" => {
            let manifest = load_enabled_manifest(paths, plugin_id)?;
            let command = payload
                .get("command")
                .and_then(|v| v.as_str())
                .filter(|s| !s.trim().is_empty())
                .ok_or_else(|| {
                    LukitError::InvalidPluginAction("shell.exec 缺少参数 command".into())
                })?
                .to_string();
            if !is_shell_command_allowed(&manifest.permissions, &command) {
                return Err(LukitError::PermissionDenied {
                    plugin_id: plugin_id.to_string(),
                    permission: format!("shell.exec:{command}"),
                });
            }
            let args: Vec<String> = payload
                .get("args")
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|v| v.as_str().map(String::from))
                        .collect()
                })
                .unwrap_or_default();
            let timeout_ms = payload
                .get("timeoutMs")
                .and_then(|v| v.as_u64())
                .unwrap_or(15_000)
                .clamp(500, 60_000);
            // 默认将工作目录固定为插件沙箱目录（绝不继承宿主安装目录或 System32）；
            // 若显式传入 cwd，必须位于该插件已获用户授权的可信目录作用域内。
            let resolved_cwd: std::path::PathBuf = if let Some(raw_cwd) = payload
                .get("cwd")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                let canon = super::media_fs::verify_trusted_path_origin(paths, plugin_id, raw_cwd)?;
                if !canon.is_dir() {
                    return Err(LukitError::InvalidPluginAction(
                        "shell.exec 的 cwd 必须是有效目录".into(),
                    ));
                }
                std::path::PathBuf::from(
                    super::super::system_io::strip_windows_verbatim_prefix(&canon),
                )
            } else {
                let plugin_dir = paths.plugin_dir(plugin_id);
                let base = if plugin_dir.is_dir() {
                    plugin_dir
                } else {
                    paths.plugins_dir.clone()
                };
                std::path::PathBuf::from(
                    super::super::system_io::strip_windows_verbatim_prefix(&base),
                )
            };

            let has_wildcard_shell = manifest.permissions.iter().any(|p| p == "shell.exec");
            let plugin_dir_for_exclusion = paths.plugin_dir(plugin_id);
            let exec_target = if has_wildcard_shell {
                command
            } else {
                let resolved_path = super::super::resolve_shell_exec_from_path(
                    &command,
                    &[&plugin_dir_for_exclusion, &resolved_cwd],
                )?;
                super::super::system_io::strip_windows_verbatim_prefix(&resolved_path)
            };

            tauri::async_runtime::spawn_blocking(move || {
                run_bounded_command(&exec_target, &args, Some(&resolved_cwd), None, timeout_ms)
            })
            .await
            .map_err(|e| LukitError::InvalidPluginAction(format!("shell.exec 线程异常：{e}")))?
        }
        _ => Err(LukitError::InvalidPluginAction(format!("未知的插件动作：{action}"))),
    }
}

const MAX_ONESHOT_STDOUT_BYTES: u64 = 4 * 1024 * 1024;
const MAX_ONESHOT_STDERR_BYTES: u64 = 256 * 1024;

/// 并发读取 stdout/stderr（杜绝 >64KB Pipe 缓冲区死锁）、绑定 Job Object 防孤儿并执行硬超时控制
fn run_bounded_child(
    mut child: std::process::Child,
    stdin_payload: Option<&[u8]>,
    timeout_ms: u64,
    label: &str,
) -> LukitResult<(std::process::ExitStatus, Vec<u8>, Vec<u8>)> {
    use std::io::{Read, Write};
    use std::time::{Duration, Instant};

    crate::plugin::sidecar_sessions::assign_child_to_host_job(&child);

    if let Some(bytes) = stdin_payload {
        if let Some(mut stdin) = child.stdin.take() {
            stdin.write_all(bytes)?;
            stdin.write_all(b"\n")?;
        }
    } else {
        drop(child.stdin.take());
    }

    let stdout_handle = child.stdout.take().map(|out| {
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = out.take(MAX_ONESHOT_STDOUT_BYTES).read_to_end(&mut buf);
            buf
        })
    });
    let stderr_handle = child.stderr.take().map(|err| {
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = err.take(MAX_ONESHOT_STDERR_BYTES).read_to_end(&mut buf);
            buf
        })
    });

    let start = Instant::now();
    let status = loop {
        if let Some(s) = child.try_wait()? {
            break s;
        }
        if start.elapsed() > Duration::from_millis(timeout_ms) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(LukitError::InvalidPluginAction(format!(
                "{label} 执行超时（>{timeout_ms} ms）"
            )));
        }
        std::thread::sleep(Duration::from_millis(12));
    };

    let stdout_buf = stdout_handle
        .and_then(|h| h.join().ok())
        .unwrap_or_default();
    let stderr_buf = stderr_handle
        .and_then(|h| h.join().ok())
        .unwrap_or_default();
    Ok((status, stdout_buf, stderr_buf))
}

pub(crate) fn invoke_oneshot_sidecar_rpc(
    paths: &LukitPaths,
    plugin_id: &str,
    bin_dir: &std::path::Path,
    resolved_entry: &str,
    method: &str,
    params: Value,
    timeout_ms: u64,
) -> LukitResult<Value> {
    use std::process::{Command, Stdio};

    let canonical_bin_dir = std::fs::canonicalize(bin_dir)
        .map_err(|_| LukitError::InvalidPluginAction("插件 bin 目录不存在".into()))?;
    let entry_path = std::fs::canonicalize(bin_dir.join(resolved_entry)).map_err(|_| {
        LukitError::InvalidPluginAction(format!("Sidecar 可执行文件不存在：{resolved_entry}"))
    })?;
    if !entry_path.starts_with(&canonical_bin_dir) {
        return Err(LukitError::InvalidPluginAction(
            "Sidecar 路径越界：必须位于插件 bin/ 目录内".into(),
        ));
    }

    let rpc_req = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": method,
        "params": params,
    });
    let req_bytes = serde_json::to_vec(&rpc_req)?;

    let clean_cwd = super::super::system_io::strip_windows_verbatim_prefix(&canonical_bin_dir);
    let mut cmd = Command::new(&entry_path);
    cmd.current_dir(&clean_cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for (k, v) in crate::plugin::sidecar_sessions::build_plugin_sidecar_base_env(paths, plugin_id) {
        cmd.env(k, v);
    }
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }

    let child = cmd.spawn()?;
    let (status, stdout_buf, stderr_buf) =
        run_bounded_child(child, Some(&req_bytes), timeout_ms, "Sidecar 调用")?;

    if !status.success() {
        let err_msg = String::from_utf8_lossy(&stderr_buf).trim().to_string();
        return Err(LukitError::InvalidPluginAction(format!(
            "Sidecar 退出异常（code {:?}）：{}",
            status.code(),
            err_msg
        )));
    }

    let parsed: Value = serde_json::from_slice(&stdout_buf)
        .or_else(|first_err| {
            let text = String::from_utf8_lossy(&stdout_buf);
            text.lines()
                .rev()
                .map(str::trim)
                .find(|line| line.starts_with('{'))
                .and_then(|line| serde_json::from_str::<Value>(line).ok())
                .ok_or(first_err)
        })
        .map_err(|e| {
            LukitError::InvalidPluginAction(format!("Sidecar 返回非合法 JSON-RPC 响应：{e}"))
        })?;
    if let Some(rpc_err) = parsed.get("error") {
        return Err(LukitError::InvalidPluginAction(format!(
            "Sidecar RPC 错误：{rpc_err}"
        )));
    }
    Ok(parsed.get("result").cloned().unwrap_or(parsed))
}

fn run_bounded_command(
    command: &str,
    args: &[String],
    cwd: Option<&std::path::Path>,
    stdin_payload: Option<&[u8]>,
    timeout_ms: u64,
) -> LukitResult<Value> {
    use std::process::{Command, Stdio};

    let mut cmd = Command::new(command);
    cmd.args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(dir) = cwd {
        cmd.current_dir(dir);
    }
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }

    let child = cmd.spawn()?;
    let (status, stdout_buf, stderr_buf) =
        run_bounded_child(child, stdin_payload, timeout_ms, "shell.exec")?;
    Ok(json!({
        "status": status.code(),
        "stdout": String::from_utf8_lossy(&stdout_buf),
        "stderr": String::from_utf8_lossy(&stderr_buf),
    }))
}
