use serde_json::Value;
use tauri::AppHandle;

use crate::error::{LukitError, LukitResult};
use crate::paths::LukitPaths;

use super::super::system_io::{read_selection, SelectionReadOptions};
use super::super::verify_plugin_permission;

pub(super) async fn handle(
    app: &AppHandle,
    paths: &LukitPaths,
    plugin_id: &str,
    action: &str,
    payload: Value,
) -> LukitResult<Value> {
    match action {
        "selection.read" => {
            verify_plugin_permission(paths, plugin_id, "selection.read")?;
            let opts: SelectionReadOptions = if payload.is_null() {
                SelectionReadOptions::default()
            } else {
                serde_json::from_value(payload).map_err(|e| {
                    LukitError::InvalidPluginAction(format!("selection.read 参数解析失败：{e}"))
                })?
            };
            let app_clone = app.clone();
            let result = tauri::async_runtime::spawn_blocking(move || read_selection(&app_clone, opts))
                .await
                .map_err(|e| {
                    LukitError::InvalidPluginAction(format!("读取当前选中文本任务异常：{e}"))
                })??;
            serde_json::to_value(result)
                .map_err(|e| LukitError::InvalidPluginAction(format!("序列化选中文本结果失败：{e}")))
        }
        _ => Err(LukitError::InvalidPluginAction(format!(
            "未知的 selection 动作：{action}"
        ))),
    }
}
