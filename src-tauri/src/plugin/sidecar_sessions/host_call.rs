use std::io::{BufRead, BufReader};
use std::process::ChildStdin;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use serde_json::{json, Value};
use tauri::{AppHandle, Emitter, Manager};

use crate::error::{LukitError, LukitResult};

use super::job::write_line_to_stdin;

pub const EVENT_SIDECAR_EVENT: &str = "lukit://sidecar-event";
const MAX_SIDECAR_LINE_BYTES: usize = 4 * 1024 * 1024;
const MAX_CONCURRENT_HOST_CALLS_PER_SESSION: usize = 8;

/// 有界按行读取 Sidecar stdout/stderr，防止恶意或异常子进程输出超大无换行流打爆宿主内存
fn read_bounded_sidecar_line<R: BufRead>(
    reader: &mut R,
    max_bytes: usize,
) -> std::io::Result<Option<String>> {
    let mut buf = Vec::new();
    let mut truncated = false;
    loop {
        let available = reader.fill_buf()?;
        if available.is_empty() {
            if buf.is_empty() {
                return Ok(None);
            }
            return Ok(Some(String::from_utf8_lossy(&buf).into_owned()));
        }
        if let Some(nl_pos) = available.iter().position(|&b| b == b'\n') {
            if !truncated {
                let take = nl_pos.min(max_bytes.saturating_sub(buf.len()));
                buf.extend_from_slice(&available[..take]);
            }
            reader.consume(nl_pos + 1);
            if buf.last() == Some(&b'\r') {
                buf.pop();
            }
            return Ok(Some(String::from_utf8_lossy(&buf).into_owned()));
        }
        let chunk_len = available.len();
        if !truncated {
            let rem = max_bytes.saturating_sub(buf.len());
            if chunk_len <= rem {
                buf.extend_from_slice(available);
            } else {
                buf.extend_from_slice(&available[..rem]);
                truncated = true;
            }
        }
        reader.consume(chunk_len);
    }
}

struct InFlightGuard(Arc<AtomicUsize>);
impl Drop for InFlightGuard {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

pub(super) fn emit_sidecar_event(app: &AppHandle, plugin_id: &str, payload: Value) {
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

/// 处理 Sidecar 通过 stdout 发送的反向宿主控制帧（`{"type":"lukit:host-call","action":"...","payload":{...},"requestId":"..."}`）
/// 即使插件处于 0-WebView 无头常驻态，也可安全唤起主面板/设置页、推送系统通知、更新托盘菜单或调用标准网关能力。
fn handle_sidecar_host_call(
    app: &AppHandle,
    plugin_id: &str,
    stdin_arc: &Arc<Mutex<Option<ChildStdin>>>,
    in_flight: &Arc<AtomicUsize>,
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

    let prev = in_flight.fetch_add(1, Ordering::AcqRel);
    if prev >= MAX_CONCURRENT_HOST_CALLS_PER_SESSION {
        in_flight.fetch_sub(1, Ordering::AcqRel);
        let reply = json!({
            "protocolVersion": 2,
            "type": "lukit:host-reply",
            "requestId": request_id,
            "action": action,
            "ok": false,
            "error": format!("lukit:host-call 并发数超出上限（最多 {MAX_CONCURRENT_HOST_CALLS_PER_SESSION} 个在途请求）"),
        });
        if let Ok(line) = serde_json::to_string(&reply) {
            let _ = write_line_to_stdin(stdin_arc, &line);
        }
        return;
    }
    let flight_guard = InFlightGuard(Arc::clone(in_flight));

    let app_c = app.clone();
    let pid_owned = plugin_id.to_string();
    let stdin_c = Arc::clone(stdin_arc);

    tauri::async_runtime::spawn(async move {
        let _flight_guard = flight_guard;
        let result: LukitResult<Value> = async {
            if action.is_empty() {
                return Err(LukitError::InvalidPluginAction(
                    "lukit:host-call 缺少 action".into(),
                ));
            }
            // 禁止无头后台 Sidecar 递归操控自身会话/拉起子进程（防 fork 炸弹）或执行前台抢占/交互弹窗/键鼠注入高危动作
            if matches!(
                action.as_str(),
                "sidecar.spawn"
                    | "sidecar.ensure"
                    | "sidecar.kill"
                    | "sidecar.send"
                    | "sidecar.invoke"
                    | "shell.exec"
                    | "window.open"
                    | "window.prewarm"
                    | "window.hideAndPaste"
                    | "input.sendWheel"
                    | "host.handoff"
                    | "dialog.openFile"
                    | "dialog.saveFile"
                    | "dialog.pickSavePath"
                    | "fs.pickDirectory"
                    | "secrets.requestInput"
                    | "http.fetchStream"
                    | "runtime.invokeStream"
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
                        crate::window::MAIN_WINDOW_LABEL,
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

pub(super) fn attach_stdio_readers(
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
            let mut reader = BufReader::new(out);
            let in_flight = Arc::new(AtomicUsize::new(0));
            while let Ok(Some(line)) = read_bounded_sidecar_line(&mut reader, MAX_SIDECAR_LINE_BYTES) {
                let parsed_json = serde_json::from_str::<Value>(&line).ok();
                if let Some(ref val) = parsed_json {
                    if val.get("type").and_then(|v| v.as_str()) == Some("lukit:host-call") {
                        handle_sidecar_host_call(&app_c, &pid_str, &stdin_arc, &in_flight, val);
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
            const MAX_STDERR_PER_SEC: usize = 200;
            let mut reader = BufReader::new(err);
            let mut win_start = std::time::Instant::now();
            let mut sent_in_win = 0usize;
            let mut suppressed = 0usize;
            while let Ok(Some(line)) = read_bounded_sidecar_line(&mut reader, MAX_SIDECAR_LINE_BYTES) {
                if win_start.elapsed() >= std::time::Duration::from_secs(1) {
                    if suppressed > 0 {
                        emit_sidecar_event(
                            &app_c,
                            &pid_str,
                            json!({
                                "type": "lukit:sidecar-event",
                                "pluginId": pid_str,
                                "sessionId": sid,
                                "event": "stderr",
                                "data": format!("[lukit] stderr 限流已合并 {suppressed} 行高频日志"),
                            }),
                        );
                        suppressed = 0;
                    }
                    win_start = std::time::Instant::now();
                    sent_in_win = 0;
                }
                if sent_in_win >= MAX_STDERR_PER_SEC {
                    suppressed = suppressed.saturating_add(1);
                    continue;
                }
                sent_in_win += 1;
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn test_read_bounded_sidecar_line_truncates_oversized_line_and_advances() {
        let data = b"abcdef0123456789\r\nok\n";
        let mut reader = BufReader::new(Cursor::new(&data[..]));
        let line1 = read_bounded_sidecar_line(&mut reader, 6)
            .expect("read line 1")
            .expect("some line 1");
        assert_eq!(line1, "abcdef");
        let line2 = read_bounded_sidecar_line(&mut reader, 6)
            .expect("read line 2")
            .expect("some line 2");
        assert_eq!(line2, "ok");
        assert!(read_bounded_sidecar_line(&mut reader, 6)
            .expect("read eof")
            .is_none());
    }
}
