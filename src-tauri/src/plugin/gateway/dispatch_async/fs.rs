use base64::{engine::general_purpose::STANDARD as BASE64_STANDARD, Engine};
use serde_json::{json, Value};

use crate::error::{LukitError, LukitResult};
use crate::paths::LukitPaths;

use super::super::system_io::{
    list_authorized_dirs, pick_directory, register_authorized_dir, revoke_authorized_dir,
    rgba_to_png_bytes_with_compression, strip_base64_prefix, write_file_in_authorized_dir,
    PngCompression,
};
use super::super::{load_enabled_manifest, verify_plugin_permission};

pub(super) async fn handle(
    paths: &LukitPaths,
    plugin_id: &str,
    action: &str,
    payload: Value,
) -> LukitResult<Value> {
    match action {
        "fs.pickDirectory" => {
            let manifest = load_enabled_manifest(paths, plugin_id)?;
            let allowed = manifest
                .permissions
                .iter()
                .any(|p| p == "dialog.saveFile" || p == "fs.write");
            if !allowed {
                return Err(LukitError::PermissionDenied {
                    plugin_id: plugin_id.to_string(),
                    permission: "fs.write".to_string(),
                });
            }
            let title = payload
                .get("title")
                .and_then(|v| v.as_str())
                .map(str::to_string);
            let picked = tauri::async_runtime::spawn_blocking(move || pick_directory(title.as_deref()))
                .await
                .map_err(|e| LukitError::InvalidPluginAction(format!("目录选择框异常：{e}")))??;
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
            let allowed = manifest
                .permissions
                .iter()
                .any(|p| p == "fs.read" || p == "fs.write");
            if !allowed {
                return Err(LukitError::PermissionDenied {
                    plugin_id: plugin_id.to_string(),
                    permission: "fs.read".to_string(),
                });
            }
            let items = list_authorized_dirs(paths, plugin_id)?;
            Ok(json!({ "items": items }))
        }
        "fs.revokeDirectory" => {
            verify_plugin_permission(paths, plugin_id, "fs.write")?;
            let dir_id = payload
                .get("dirId")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| LukitError::InvalidPluginAction("fs.revokeDirectory 缺少 dirId".into()))?;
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
                .ok_or_else(|| LukitError::InvalidPluginAction("fs.writeAuthorizedFile 缺少 dirId".into()))?;
            let file_name = payload
                .get("fileName")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| LukitError::InvalidPluginAction("fs.writeAuthorizedFile 缺少 fileName".into()))?;
            let overwrite = payload
                .get("overwrite")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);

            let bytes: Vec<u8> = if let Some(frame_id) = payload
                .get("frameId")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                let frame = crate::plugin::capture_frames::get_capture_frame(plugin_id, frame_id)
                    .ok_or_else(|| {
                        LukitError::InvalidPluginAction(format!("未找到或已过期的截屏帧：{frame_id}"))
                    })?;
                if frame.format == "raw_rgba" {
                    rgba_to_png_bytes_with_compression(
                        frame.width,
                        frame.height,
                        &frame.bytes,
                        PngCompression::Balanced,
                    )?
                } else {
                    frame.bytes
                }
            } else if let Some(raw_b64) = payload
                .get("dataUrl")
                .or_else(|| payload.get("base64"))
                .and_then(|v| v.as_str())
            {
                let clean = strip_base64_prefix(raw_b64);
                BASE64_STANDARD.decode(clean).map_err(|e| {
                    LukitError::InvalidPluginAction(format!("Base64 解码失败：{e}"))
                })?
            } else if let Some(text) = payload.get("text").and_then(|v| v.as_str()) {
                text.as_bytes().to_vec()
            } else {
                return Err(LukitError::InvalidPluginAction(
                    "fs.writeAuthorizedFile 必须传入 frameId、base64、dataUrl 或 text".into(),
                ));
            };

            let (path, final_name, written) = write_file_in_authorized_dir(
                paths,
                plugin_id,
                dir_id,
                file_name,
                &bytes,
                overwrite,
            )?;
            Ok(json!({
                "ok": true,
                "path": path.to_string_lossy(),
                "fileName": final_name,
                "bytesWritten": written,
            }))
        }
        _ => Err(LukitError::InvalidPluginAction(format!("未知的插件动作：{action}"))),
    }
}
