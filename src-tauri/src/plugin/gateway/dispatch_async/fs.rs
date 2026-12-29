use base64::{engine::general_purpose::STANDARD as BASE64_STANDARD, Engine};
use serde_json::{json, Value};

use crate::error::{LukitError, LukitResult};
use crate::paths::LukitPaths;

use super::super::system_io::{
    list_authorized_dirs, parse_filters, parse_frame_crop_region, parse_png_compression,
    pick_directory, pick_save_file, register_authorized_dir, register_save_target,
    resolve_frame_png_bytes, revoke_authorized_dir, strip_base64_prefix, take_save_target,
    write_bytes_atomic, write_file_in_authorized_dir, FrameCropRegion, PngCompression,
};
use super::super::{load_enabled_manifest, verify_plugin_permission};

enum FileWriteSource {
    Frame {
        frame_id: String,
        region: Option<FrameCropRegion>,
        compression: PngCompression,
    },
    Base64(String),
    Text(String),
}

fn parse_write_source(
    payload: &Value,
    default_compression: PngCompression,
) -> LukitResult<Option<FileWriteSource>> {
    if let Some(frame_id) = payload
        .get("frameId")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let region = parse_frame_crop_region(payload)?;
        let compression = parse_png_compression(payload, default_compression);
        return Ok(Some(FileWriteSource::Frame {
            frame_id: frame_id.to_string(),
            region,
            compression,
        }));
    }
    if let Some(raw_b64) = payload
        .get("base64")
        .or_else(|| payload.get("dataUrl"))
        .and_then(|v| v.as_str())
        .filter(|s| !s.trim().is_empty())
    {
        return Ok(Some(FileWriteSource::Base64(raw_b64.to_string())));
    }
    if let Some(text) = payload.get("text").and_then(|v| v.as_str()) {
        return Ok(Some(FileWriteSource::Text(text.to_string())));
    }
    Ok(None)
}

fn materialize_write_bytes(plugin_id: &str, source: FileWriteSource) -> LukitResult<Vec<u8>> {
    let bytes = match source {
        FileWriteSource::Frame {
            frame_id,
            region,
            compression,
        } => resolve_frame_png_bytes(plugin_id, &frame_id, region, compression)?,
        FileWriteSource::Base64(raw_b64) => BASE64_STANDARD
            .decode(strip_base64_prefix(&raw_b64))
            .map_err(|e| LukitError::InvalidPluginAction(format!("Base64 解码失败：{e}")))?,
        FileWriteSource::Text(text) => text.into_bytes(),
    };
    const MAX_WRITE_BYTES: usize = 50 * 1024 * 1024;
    if bytes.len() > MAX_WRITE_BYTES {
        return Err(LukitError::InvalidPluginAction(
            "单次写入文件超过 50 MB 上限".into(),
        ));
    }
    Ok(bytes)
}

pub(super) async fn handle(
    paths: &LukitPaths,
    plugin_id: &str,
    action: &str,
    payload: Value,
) -> LukitResult<Value> {
    match action {
        "dialog.pickSavePath" => {
            verify_plugin_permission(paths, plugin_id, "dialog.saveFile")?;
            let title = payload
                .get("title")
                .and_then(|v| v.as_str())
                .map(str::to_string);
            let default_name = payload
                .get("defaultName")
                .and_then(|v| v.as_str())
                .map(str::to_string);
            let filters = parse_filters(&payload);
            let picked = tauri::async_runtime::spawn_blocking(move || {
                pick_save_file(title.as_deref(), default_name.as_deref(), &filters)
            })
            .await
            .map_err(|e| LukitError::InvalidPluginAction(format!("保存路径选择框异常：{e}")))??;
            match picked {
                Some(path) => {
                    let file_name = path
                        .file_name()
                        .map(|n| n.to_string_lossy().to_string())
                        .unwrap_or_default();
                    let path_str = path.to_string_lossy().to_string();
                    let save_token = register_save_target(plugin_id, path);
                    Ok(json!({
                        "canceled": false,
                        "saveToken": save_token,
                        "path": path_str,
                        "fileName": file_name,
                    }))
                }
                None => Ok(json!({ "canceled": true })),
            }
        }
        "dialog.writeSaveTarget" => {
            verify_plugin_permission(paths, plugin_id, "dialog.saveFile")?;
            let save_token = payload
                .get("saveToken")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| {
                    LukitError::InvalidPluginAction("dialog.writeSaveTarget 缺少 saveToken".into())
                })?;
            let keep_token = payload
                .get("keepToken")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let source = parse_write_source(&payload, PngCompression::Balanced)?.ok_or_else(|| {
                LukitError::InvalidPluginAction(
                    "dialog.writeSaveTarget 必须传入 frameId、base64、dataUrl 或 text".into(),
                )
            })?;
            let target_path = take_save_target(plugin_id, save_token, keep_token)?;
            let pid = plugin_id.to_string();
            let (path_str, file_name, written) = tauri::async_runtime::spawn_blocking(
                move || -> LukitResult<(String, String, usize)> {
                    let bytes = materialize_write_bytes(&pid, source)?;
                    write_bytes_atomic(&target_path, &bytes)?;
                    let file_name = target_path
                        .file_name()
                        .map(|n| n.to_string_lossy().to_string())
                        .unwrap_or_default();
                    Ok((
                        target_path.to_string_lossy().to_string(),
                        file_name,
                        bytes.len(),
                    ))
                },
            )
            .await
            .map_err(|e| LukitError::InvalidPluginAction(format!("写入保存目标任务异常：{e}")))??;
            Ok(json!({
                "ok": true,
                "path": path_str,
                "fileName": file_name,
                "bytesWritten": written,
            }))
        }
        "dialog.saveFile" => {
            verify_plugin_permission(paths, plugin_id, "dialog.saveFile")?;
            let source = parse_write_source(&payload, PngCompression::Balanced)?;
            // 若传入 frameId，在弹窗前先校验帧存在性，避免用户选完路径才报错
            if let Some(FileWriteSource::Frame { ref frame_id, .. }) = source {
                if crate::plugin::capture_frames::get_capture_frame(plugin_id, frame_id).is_none() {
                    return Err(LukitError::InvalidPluginAction(format!(
                        "未找到或已过期的截屏帧：{frame_id}"
                    )));
                }
            }
            let target_path = if let Some(save_token) = payload
                .get("saveToken")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                let keep_token = payload
                    .get("keepToken")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                Some(take_save_target(plugin_id, save_token, keep_token)?)
            } else {
                let title = payload
                    .get("title")
                    .and_then(|v| v.as_str())
                    .map(str::to_string);
                let default_name = payload
                    .get("defaultName")
                    .and_then(|v| v.as_str())
                    .map(str::to_string);
                let filters = parse_filters(&payload);
                tauri::async_runtime::spawn_blocking(move || {
                    pick_save_file(title.as_deref(), default_name.as_deref(), &filters)
                })
                .await
                .map_err(|e| LukitError::InvalidPluginAction(format!("文件保存框异常：{e}")))??
            };

            let Some(path) = target_path else {
                return Ok(json!({ "canceled": true }));
            };
            let pid = plugin_id.to_string();
            let (path_str, written_bytes) = tauri::async_runtime::spawn_blocking(
                move || -> LukitResult<(String, usize)> {
                    let written = if let Some(src) = source {
                        let bytes = materialize_write_bytes(&pid, src)?;
                        write_bytes_atomic(&path, &bytes)?;
                        bytes.len()
                    } else {
                        0
                    };
                    Ok((path.to_string_lossy().to_string(), written))
                },
            )
            .await
            .map_err(|e| LukitError::InvalidPluginAction(format!("保存文件任务异常：{e}")))??;
            Ok(json!({
                "canceled": false,
                "path": path_str,
                "bytesWritten": written_bytes,
            }))
        }
        "fs.pickDirectory" => {
            let manifest = load_enabled_manifest(paths, plugin_id)?;
            let allowed = manifest.permissions.iter().any(|p| {
                p == "fs.read"
                    || p == "fs.write"
                    || p == "dialog.openFile"
                    || p == "dialog.saveFile"
            });
            if !allowed {
                return Err(LukitError::PermissionDenied {
                    plugin_id: plugin_id.to_string(),
                    permission: "fs.read | fs.write | dialog.openFile | dialog.saveFile"
                        .to_string(),
                });
            }
            let title = payload
                .get("title")
                .and_then(|v| v.as_str())
                .map(str::to_string);
            let picked =
                tauri::async_runtime::spawn_blocking(move || pick_directory(title.as_deref()))
                    .await
                    .map_err(|e| {
                        LukitError::InvalidPluginAction(format!("目录选择框异常：{e}"))
                    })??;
            match picked {
                Some(dir) => {
                    let entry = register_authorized_dir(paths, plugin_id, &dir)?;
                    Ok(json!({
                        "canceled": false,
                        "dirId": entry.dir_id,
                        "path": entry.path,
                        "name": entry.name,
                        "createdAt": entry.created_at,
                    }))
                }
                None => Ok(json!({ "canceled": true })),
            }
        }
        "fs.listAuthorizedDirs" => {
            let manifest = load_enabled_manifest(paths, plugin_id)?;
            let allowed = manifest.permissions.iter().any(|p| {
                p == "fs.read"
                    || p == "fs.write"
                    || p == "dialog.openFile"
                    || p == "dialog.saveFile"
            });
            if !allowed {
                return Err(LukitError::PermissionDenied {
                    plugin_id: plugin_id.to_string(),
                    permission: "fs.read | fs.write | dialog.openFile | dialog.saveFile"
                        .to_string(),
                });
            }
            let items = list_authorized_dirs(paths, plugin_id)?;
            Ok(json!({ "items": items }))
        }
        "fs.revokeDirectory" => {
            let manifest = load_enabled_manifest(paths, plugin_id)?;
            let allowed = manifest.permissions.iter().any(|p| {
                p == "fs.read"
                    || p == "fs.write"
                    || p == "dialog.openFile"
                    || p == "dialog.saveFile"
            });
            if !allowed {
                return Err(LukitError::PermissionDenied {
                    plugin_id: plugin_id.to_string(),
                    permission: "fs.read | fs.write | dialog.openFile | dialog.saveFile"
                        .to_string(),
                });
            }
            let dir_id = payload
                .get("dirId")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| {
                    LukitError::InvalidPluginAction("fs.revokeDirectory 缺少 dirId".into())
                })?;
            let revoked = revoke_authorized_dir(paths, plugin_id, dir_id)?;
            Ok(json!({ "ok": true, "revoked": revoked }))
        }
        "fs.writeAuthorizedFile" => {
            verify_plugin_permission(paths, plugin_id, "fs.write")?;
            let dir_id = payload
                .get("dirId")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| {
                    LukitError::InvalidPluginAction("fs.writeAuthorizedFile 缺少 dirId".into())
                })?
                .to_string();
            let file_name = payload
                .get("fileName")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| {
                    LukitError::InvalidPluginAction("fs.writeAuthorizedFile 缺少 fileName".into())
                })?
                .to_string();
            let overwrite = payload
                .get("overwrite")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let source = parse_write_source(&payload, PngCompression::Balanced)?.ok_or_else(|| {
                LukitError::InvalidPluginAction(
                    "fs.writeAuthorizedFile 必须传入 frameId、base64、dataUrl 或 text".into(),
                )
            })?;

            let paths_cloned = paths.clone();
            let pid = plugin_id.to_string();
            let (path, final_name, written) = tauri::async_runtime::spawn_blocking(move || {
                let bytes = materialize_write_bytes(&pid, source)?;
                write_file_in_authorized_dir(
                    &paths_cloned,
                    &pid,
                    &dir_id,
                    &file_name,
                    &bytes,
                    overwrite,
                )
            })
            .await
            .map_err(|e| LukitError::InvalidPluginAction(format!("写入授权文件任务异常：{e}")))??;
            Ok(json!({
                "ok": true,
                "path": super::super::system_io::strip_windows_verbatim_prefix(&path),
                "fileName": final_name,
                "bytesWritten": written,
            }))
        }
        _ => Err(LukitError::InvalidPluginAction(format!("未知的插件动作：{action}"))),
    }
}
