//! 通用共享本地运行时网关分发器（`runtime.listCapabilities` / `runtime.getStatus` / `runtime.invoke` / `runtime.invokeStream`）

use serde_json::{json, Value};
use tauri::AppHandle;

use crate::error::{LukitError, LukitResult};
use crate::paths::LukitPaths;

use super::super::load_enabled_manifest;

fn verify_runtime_invoke_permission(
    manifest: &crate::plugin::manifest::PluginManifest,
    plugin_id: &str,
    capability: &str,
) -> LukitResult<()> {
    let required_perm = format!("runtime.{capability}");
    let allowed = manifest.permissions.iter().any(|p| {
        p == &required_perm
            || p == "runtime.invoke"
            || (capability == "ocr" && p == "ocr.read")
    });
    if !allowed {
        return Err(LukitError::PermissionDenied {
            plugin_id: plugin_id.to_string(),
            permission: required_perm,
        });
    }
    Ok(())
}

pub(super) async fn handle(
    app: &AppHandle,
    paths: &LukitPaths,
    plugin_id: &str,
    source_window_label: &str,
    action: &str,
    payload: Value,
) -> LukitResult<Value> {
    match action {
        "runtime.listCapabilities" => {
            load_enabled_manifest(paths, plugin_id)?;
            let items = crate::store::runtimes::list_runtime_capability_statuses(paths);
            Ok(json!({ "items": items }))
        }
        "runtime.getStatus" => {
            load_enabled_manifest(paths, plugin_id)?;
            let capability = payload
                .get("capability")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| {
                    LukitError::InvalidPluginAction(
                        "runtime.getStatus 缺少非空字符串参数 capability".into(),
                    )
                })?;
            let status = crate::store::runtimes::get_runtime_capability_status(paths, capability);
            Ok(serde_json::to_value(status)?)
        }
        "runtime.invoke" => {
            let manifest = load_enabled_manifest(paths, plugin_id)?;
            let capability = payload
                .get("capability")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| {
                    LukitError::InvalidPluginAction(
                        "runtime.invoke 缺少非空字符串参数 capability".into(),
                    )
                })?
                .to_ascii_lowercase();
            let method = payload
                .get("method")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| {
                    LukitError::InvalidPluginAction(
                        "runtime.invoke 缺少非空字符串参数 method".into(),
                    )
                })?
                .to_string();
            verify_runtime_invoke_permission(&manifest, plugin_id, &capability)?;
            let params = payload.get("params").cloned().unwrap_or_else(|| json!({}));
            let runtime_id = payload
                .get("runtimeId")
                .and_then(|v| v.as_str())
                .map(str::to_string);
            let model_id = payload
                .get("modelId")
                .and_then(|v| v.as_str())
                .map(str::to_string);
            let idle_timeout_secs = payload.get("idleTimeoutSecs").and_then(|v| v.as_u64());
            let timeout_ms = payload.get("timeoutMs").and_then(|v| v.as_u64());
            let paths_cloned = paths.clone();
            tauri::async_runtime::spawn_blocking(move || {
                super::super::runtime_pool::invoke_runtime_capability(
                    &paths_cloned,
                    &capability,
                    &method,
                    &params,
                    runtime_id.as_deref(),
                    model_id.as_deref(),
                    idle_timeout_secs,
                    timeout_ms,
                )
            })
            .await
            .map_err(|e| LukitError::InvalidPluginAction(format!("共享运行时调用线程异常：{e}")))?
        }
        "runtime.invokeStream" => {
            let manifest = load_enabled_manifest(paths, plugin_id)?;
            let capability = payload
                .get("capability")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| {
                    LukitError::InvalidPluginAction(
                        "runtime.invokeStream 缺少非空字符串参数 capability".into(),
                    )
                })?
                .to_ascii_lowercase();
            let method = payload
                .get("method")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| {
                    LukitError::InvalidPluginAction(
                        "runtime.invokeStream 缺少非空字符串参数 method".into(),
                    )
                })?
                .to_string();
            verify_runtime_invoke_permission(&manifest, plugin_id, &capability)?;
            let params = payload.get("params").cloned().unwrap_or_else(|| json!({}));
            let runtime_id = payload
                .get("runtimeId")
                .and_then(|v| v.as_str())
                .map(str::to_string);
            let model_id = payload
                .get("modelId")
                .and_then(|v| v.as_str())
                .map(str::to_string);
            let idle_timeout_secs = payload.get("idleTimeoutSecs").and_then(|v| v.as_u64());
            let stream_idle_ms = payload.get("idleTimeoutMs").and_then(|v| v.as_u64());
            let total_timeout_ms = payload.get("totalTimeoutMs").and_then(|v| v.as_u64());

            let reg = super::super::stream::register_stream(
                Some(app.clone()),
                plugin_id,
                source_window_label,
            )?;
            let stream_id = reg.stream_id.clone();
            let app_owned = app.clone();
            let paths_cloned = paths.clone();
            let pid_owned = plugin_id.to_string();
            let win_owned = source_window_label.to_string();

            tauri::async_runtime::spawn_blocking(move || {
                let _guard = reg.guard;
                let mut seq: u64 = 0;
                let res = super::super::runtime_pool::invoke_runtime_capability_stream(
                    &paths_cloned,
                    &capability,
                    &method,
                    &params,
                    runtime_id.as_deref(),
                    model_id.as_deref(),
                    idle_timeout_secs,
                    stream_idle_ms,
                    total_timeout_ms,
                    &reg.cancelled,
                    |ev| {
                        if reg.cancelled.load(std::sync::atomic::Ordering::Acquire) {
                            return;
                        }
                        seq += 1;
                        let kind = ev
                            .get("stream")
                            .and_then(|v| v.as_str())
                            .unwrap_or("chunk");
                        let data_val = ev.get("data").cloned().unwrap_or(Value::Null);
                        let data_str = data_val
                            .as_str()
                            .map(str::to_string)
                            .unwrap_or_else(|| data_val.to_string());
                        super::super::stream::emit_stream_event(
                            &app_owned,
                            &pid_owned,
                            &win_owned,
                            json!({
                                "streamId": reg.stream_id,
                                "kind": kind,
                                "seq": seq,
                                "data": data_str,
                                "json": data_val,
                                "percent": ev.get("percent").cloned(),
                                "message": ev.get("message").cloned(),
                                "meta": ev.get("meta").cloned(),
                            }),
                        );
                    },
                );
                match res {
                    Ok(result) => {
                        super::super::stream::emit_terminal_stream_event(
                            &app_owned,
                            &pid_owned,
                            &win_owned,
                            &reg.terminal_emitted,
                            json!({
                                "streamId": reg.stream_id,
                                "kind": "done",
                                "result": result,
                            }),
                        );
                    }
                    Err(err) => {
                        super::super::stream::emit_terminal_stream_event(
                            &app_owned,
                            &pid_owned,
                            &win_owned,
                            &reg.terminal_emitted,
                            json!({
                                "streamId": reg.stream_id,
                                "kind": "error",
                                "error": err.to_string(),
                            }),
                        );
                    }
                }
            });

            Ok(json!({ "streamId": stream_id }))
        }
        _ => Err(LukitError::InvalidPluginAction(format!(
            "未知的运行时动作：{action}"
        ))),
    }
}
