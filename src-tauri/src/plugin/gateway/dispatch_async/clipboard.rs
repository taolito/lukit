use std::borrow::Cow;
use std::fs;

use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use base64::Engine;
use serde_json::{json, Value};
use tauri::AppHandle;

use crate::clipboard_history::ClipboardHistoryStore;
use crate::error::{LukitError, LukitResult};
use crate::paths::LukitPaths;
use crate::window;

use super::super::system_io::{
    attach_encoded_image, decode_image_base64_to_rgba, hide_windows_on_main_thread_sync,
    parse_frame_crop_region, parse_image_encoding, parse_png_compression, resolve_frame_png_bytes,
    resolve_frame_rgba, restore_external_foreground_on_main_thread_sync, simulate_paste,
    strip_base64_prefix, write_bytes_atomic, ImageEncoding, PngCompression,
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
        "clipboard.writeImage" => {
            verify_plugin_permission(paths, plugin_id, "clipboard.writeImage")?;
            let crop_region = parse_frame_crop_region(&payload)?;
            let frame_id = payload
                .get("frameId")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            let raw_b64 = if frame_id.is_none() {
                Some(
                    payload
                        .get("dataUrl")
                        .or_else(|| payload.get("base64"))
                        .and_then(|v| v.as_str())
                        .filter(|s| !s.trim().is_empty())
                        .ok_or_else(|| {
                            LukitError::InvalidPluginAction(
                                "clipboard.writeImage 缺少 frameId、base64 或 dataUrl 参数".into(),
                            )
                        })?
                        .to_string(),
                )
            } else {
                None
            };
            let pid = plugin_id.to_string();
            let (width, height) = tauri::async_runtime::spawn_blocking(move || -> LukitResult<(u32, u32)> {
                let (w, h, rgba) = if let Some(fid) = frame_id {
                    resolve_frame_rgba(&pid, &fid, crop_region)?
                } else {
                    decode_image_base64_to_rgba(raw_b64.as_deref().unwrap_or_default())?
                };
                let mut clipboard = arboard::Clipboard::new()
                    .map_err(|e| LukitError::Clipboard(e.to_string()))?;
                clipboard
                    .set_image(arboard::ImageData {
                        width: w as usize,
                        height: h as usize,
                        bytes: Cow::Owned(rgba),
                    })
                    .map_err(|e| LukitError::Clipboard(e.to_string()))?;
                Ok((w, h))
            })
            .await
            .map_err(|e| LukitError::InvalidPluginAction(format!("写入图片剪贴板任务异常：{e}")))??;
            Ok(json!({ "ok": true, "width": width, "height": height }))
        }
        "clipboard.writeImageFile" => {
            verify_plugin_permission(paths, plugin_id, "clipboard.write")?;
            let crop_region = parse_frame_crop_region(&payload)?;
            // 临时剪贴板图片文件默认采用 Fast 压缩以最小化复制延迟，同时支持调用方按需覆盖 compression
            let compression = parse_png_compression(&payload, PngCompression::Fast);
            let raw_name = payload
                .get("fileName")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let ts = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis())
                .unwrap_or(0);
            let safe_name = match raw_name {
                Some(n)
                    if n.len() <= 160
                        && !n.contains('/')
                        && !n.contains('\\')
                        && !n.contains("..")
                        && !n.chars().any(|c| {
                            c.is_control()
                                || matches!(c, '<' | '>' | ':' | '"' | '|' | '?' | '*')
                        }) =>
                {
                    n.to_string()
                }
                _ => format!("lukit_capture_{ts}.png"),
            };

            let frame_id = payload
                .get("frameId")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            let raw_b64 = if frame_id.is_none() {
                Some(
                    payload
                        .get("dataUrl")
                        .or_else(|| payload.get("base64"))
                        .and_then(|v| v.as_str())
                        .filter(|s| !s.trim().is_empty())
                        .ok_or_else(|| {
                            LukitError::InvalidPluginAction(
                                "clipboard.writeImageFile 必须传入 frameId、base64 或 dataUrl".into(),
                            )
                        })?
                        .to_string(),
                )
            } else {
                None
            };

            let tmp_dir = paths.plugin_dir(plugin_id).join(".clipboard-tmp");
            let pid = plugin_id.to_string();
            let (path_str, final_name, written) = tauri::async_runtime::spawn_blocking(
                move || -> LukitResult<(String, String, usize)> {
                    let bytes = if let Some(fid) = frame_id {
                        resolve_frame_png_bytes(&pid, &fid, crop_region, compression)?
                    } else {
                        let raw = raw_b64.as_deref().unwrap_or_default();
                        BASE64_STANDARD
                            .decode(strip_base64_prefix(raw))
                            .map_err(|e| {
                                LukitError::InvalidPluginAction(format!("图片 Base64 解码失败：{e}"))
                            })?
                    };

                    if bytes.len() > 50 * 1024 * 1024 {
                        return Err(LukitError::InvalidPluginAction(
                            "剪贴板临时图片文件不能超过 50 MB".into(),
                        ));
                    }
                    fs::create_dir_all(&tmp_dir)?;
                    // 仅保留最近 20 个临时文件，防止磁盘膨胀
                    if let Ok(entries) = fs::read_dir(&tmp_dir) {
                        let mut files: Vec<(std::path::PathBuf, std::time::SystemTime)> = entries
                            .flatten()
                            .filter_map(|e| {
                                let p = e.path();
                                let m = e.metadata().ok()?;
                                if m.is_file() {
                                    Some((
                                        p,
                                        m.modified().unwrap_or(std::time::SystemTime::UNIX_EPOCH),
                                    ))
                                } else {
                                    None
                                }
                            })
                            .collect();
                        if files.len() >= 20 {
                            files.sort_by_key(|(_, t)| *t);
                            for (old_path, _) in files.iter().take(files.len() - 19) {
                                let _ = fs::remove_file(old_path);
                            }
                        }
                    }
                    let target_path = tmp_dir.join(&safe_name);
                    write_bytes_atomic(&target_path, &bytes)?;
                    let path_str =
                        super::super::system_io::strip_windows_verbatim_prefix(&target_path);
                    crate::clipboard_history::write_clipboard_files_native(&[path_str.clone()])?;
                    Ok((path_str, safe_name, bytes.len()))
                },
            )
            .await
            .map_err(|e| LukitError::InvalidPluginAction(format!("写入图片文件剪贴板任务异常：{e}")))??;
            Ok(json!({
                "ok": true,
                "path": path_str,
                "fileName": final_name,
                "bytesWritten": written,
            }))
        }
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
            let id = payload
                .get("id")
                .and_then(|v| v.as_str())
                .ok_or_else(|| LukitError::InvalidPluginAction("缺少剪贴板记录 id".into()))?
                .to_string();
            let keep_open = payload
                .get("keepOpen")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let paste_while_open = payload
                .get("pasteWhileOpen")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let delay_ms_opt = payload.get("delayMs").and_then(|v| v.as_u64());
            let app_owned = app.clone();
            let history_owned = history.clone();
            let pid_owned = plugin_id.to_string();
            tauri::async_runtime::spawn_blocking(move || -> LukitResult<Value> {
                let _item = history_owned.restore_item_to_clipboard(&id)?;
                let mut pasted = false;
                if !keep_open {
                    hide_windows_on_main_thread_sync(&app_owned, Some(&pid_owned));
                    let timeout_ms = delay_ms_opt.unwrap_or(400).clamp(40, 1500);
                    let _ = window::wait_for_external_foreground(timeout_ms);
                    simulate_paste()?;
                    pasted = true;
                } else if paste_while_open {
                    if restore_external_foreground_on_main_thread_sync(&app_owned) {
                        let timeout_ms = delay_ms_opt.unwrap_or(300).clamp(40, 1500);
                        let _ = window::wait_for_external_foreground(timeout_ms);
                        simulate_paste()?;
                        pasted = true;
                    }
                }
                Ok(json!({ "ok": true, "keepOpen": keep_open, "pasted": pasted }))
            })
            .await
            .map_err(|e| LukitError::InvalidPluginAction(format!("剪贴板历史粘贴任务异常：{e}")))?
        }
        _ => Err(LukitError::InvalidPluginAction(format!("未知的插件动作：{action}"))),
    }
}
