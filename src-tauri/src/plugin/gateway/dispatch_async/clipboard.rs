use serde_json::{json, Value};
use tauri::AppHandle;

use crate::clipboard_history::ClipboardHistoryStore;
use crate::error::{LukitError, LukitResult};
use crate::paths::LukitPaths;
use crate::window;

use super::super::system_io::{
    attach_encoded_image, hide_windows_on_main_thread_sync,
    parse_image_encoding, restore_external_foreground_on_main_thread_sync, simulate_paste,
    ImageEncoding,
};
use super::super::{validate_blob_key, verify_plugin_permission, write_plugin_blob_bytes};

pub(super) async fn handle(
    app: &AppHandle,
    paths: &LukitPaths,
    history: &ClipboardHistoryStore,
    plugin_id: &str,
    action: &str,
    payload: Value,
) -> LukitResult<Value> {
    match action {
        "clipboardHistory.list" => {
            verify_plugin_permission(paths, plugin_id, "clipboardHistory.read")?;
            let limit = payload.get("limit").and_then(|v| v.as_u64()).unwrap_or(50) as usize;
            let offset = payload.get("offset").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
            let kind = payload.get("kind").and_then(|v| v.as_str());
            let (items, total) = history.list(limit, offset, kind)?;
            Ok(json!({ "items": items, "total": total }))
        }
        "clipboardHistory.search" => {
            verify_plugin_permission(paths, plugin_id, "clipboardHistory.read")?;
            let query = payload.get("query").and_then(|v| v.as_str()).unwrap_or("");
            let limit = payload.get("limit").and_then(|v| v.as_u64()).unwrap_or(50) as usize;
            let items = history.search(query, limit)?;
            Ok(json!({ "items": items }))
        }
        "clipboardHistory.getImage" => {
            verify_plugin_permission(paths, plugin_id, "clipboardHistory.read")?;
            let id = payload
                .get("id")
                .and_then(|v| v.as_str())
                .ok_or_else(|| LukitError::InvalidPluginAction("缺少剪贴板记录 id".into()))?;
            let save_to_blob = payload
                .get("saveToBlob")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty());
            if let Some(key) = save_to_blob {
                verify_plugin_permission(paths, plugin_id, "storage.write")?;
                validate_blob_key(key)?;
            }
            let default_encoding = if save_to_blob.is_some() {
                ImageEncoding::None
            } else {
                ImageEncoding::Both
            };
            let encoding = parse_image_encoding(&payload, default_encoding);
            let full = payload
                .get("full")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let file_index = payload
                .get("fileIndex")
                .and_then(|v| v.as_u64())
                .map(|v| v as usize);
            let preview = history.get_image_preview(id, !full, file_index)?;
            let mut obj = serde_json::Map::new();
            obj.insert("id".into(), json!(id));
            obj.insert("width".into(), json!(preview.width));
            obj.insert("height".into(), json!(preview.height));
            obj.insert("mime".into(), json!(preview.mime));
            obj.insert("sizeBytes".into(), json!(preview.bytes.len()));
            if let Some(key) = save_to_blob {
                let (_, total) = write_plugin_blob_bytes(paths, plugin_id, key, &preview.bytes)?;
                obj.insert("blobKey".into(), json!(key));
                obj.insert("blobTotalBytes".into(), json!(total));
            }
            attach_encoded_image(&mut obj, &preview.mime, &preview.bytes, encoding);
            Ok(Value::Object(obj))
        }
        "clipboardHistory.pin" => {
            verify_plugin_permission(paths, plugin_id, "clipboardHistory.write")?;
            let id = payload
                .get("id")
                .and_then(|v| v.as_str())
                .ok_or_else(|| LukitError::InvalidPluginAction("缺少剪贴板记录 id".into()))?;
            let pinned = payload
                .get("pinned")
                .and_then(|v| v.as_bool())
                .unwrap_or(true);
            let item = history.set_pinned(id, pinned)?;
            Ok(json!({ "item": item }))
        }
        "clipboardHistory.delete" => {
            verify_plugin_permission(paths, plugin_id, "clipboardHistory.write")?;
            let id = payload
                .get("id")
                .and_then(|v| v.as_str())
                .ok_or_else(|| LukitError::InvalidPluginAction("缺少剪贴板记录 id".into()))?;
            let deleted = history.delete(id)?;
            Ok(json!({ "ok": deleted }))
        }
        "clipboardHistory.clear" => {
            verify_plugin_permission(paths, plugin_id, "clipboardHistory.write")?;
            let include_pinned = payload
                .get("includePinned")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let removed = history.clear(include_pinned)?;
            Ok(json!({ "removed": removed }))
        }
        "clipboardHistory.copy" => {
            verify_plugin_permission(paths, plugin_id, "clipboardHistory.read")?;
            let id = payload
                .get("id")
                .and_then(|v| v.as_str())
                .ok_or_else(|| LukitError::InvalidPluginAction("缺少剪贴板记录 id".into()))?;
            let item = history.restore_item_to_clipboard(id)?;
            Ok(json!({ "ok": true, "kind": item.kind }))
        }
        "clipboardHistory.paste" => {
            verify_plugin_permission(paths, plugin_id, "clipboardHistory.read")?;
            verify_plugin_permission(paths, plugin_id, "window.hideAndPaste")?;
            let keep_open = payload
                .get("keepOpen")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let id = payload
                .get("id")
                .and_then(|v| v.as_str())
                .ok_or_else(|| LukitError::InvalidPluginAction("缺少剪贴板记录 id".into()))?;
            let _item = history.restore_item_to_clipboard(id)?;
            let paste_while_open = payload
                .get("pasteWhileOpen")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let mut pasted = false;
            if !keep_open {
                hide_windows_on_main_thread_sync(app, Some(plugin_id));
                let timeout_ms = payload
                    .get("delayMs")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(400)
                    .clamp(40, 1500);
                let _ = window::wait_for_external_foreground(timeout_ms);
                simulate_paste()?;
                pasted = true;
            } else if paste_while_open {
                if restore_external_foreground_on_main_thread_sync(app) {
                    let timeout_ms = payload
                        .get("delayMs")
                        .and_then(|v| v.as_u64())
                        .unwrap_or(300)
                        .clamp(40, 1500);
                    let _ = window::wait_for_external_foreground(timeout_ms);
                    simulate_paste()?;
                    pasted = true;
                }
            }
            Ok(json!({ "ok": true, "keepOpen": keep_open, "pasted": pasted }))
        }
        _ => Err(LukitError::InvalidPluginAction(format!("未知的插件动作：{action}"))),
    }
}
