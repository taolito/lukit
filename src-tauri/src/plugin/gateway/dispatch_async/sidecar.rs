use serde_json::{json, Value};
use tauri::AppHandle;

use crate::error::{LukitError, LukitResult};
use crate::paths::LukitPaths;

use super::super::verify_plugin_permission;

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
        _ => Err(LukitError::InvalidPluginAction(format!("未知的插件动作：{action}"))),
    }
}
