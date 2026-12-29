use std::path::Path;

use serde_json::{json, Value};
use tauri::AppHandle;

use crate::error::{LukitError, LukitResult};
use crate::file_associations;
use crate::paths::LukitPaths;
use crate::plugin::gateway::{load_enabled_manifest, verify_plugin_permission};

use super::super::media_scope::{
    build_media_file_url, build_media_thumb_url, extract_image_metadata,
    grant_dir, grant_file_with_sibling_dir, list_dir_entries, start_dir_watcher,
    stop_dir_watcher, verify_path_authorized,
};
use super::super::system_io::{
    copy_file, decode_image_file_to_rgba, encode_rgba_to_format, move_file, open_with_dialog,
    rename_file, set_wallpaper, show_file_properties, transform_rgba, trash_file,
};

fn require_any_permission(
    paths: &LukitPaths,
    plugin_id: &str,
    candidates: &[&str],
) -> LukitResult<()> {
    let manifest = load_enabled_manifest(paths, plugin_id)?;
    if candidates
        .iter()
        .any(|req| manifest.permissions.iter().any(|p| p == req))
    {
        return Ok(());
    }
    Err(LukitError::PermissionDenied {
        plugin_id: plugin_id.to_string(),
        permission: candidates.join(" | "),
    })
}

fn require_str<'a>(payload: &'a Value, key: &str) -> LukitResult<&'a str> {
    payload
        .get(key)
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| LukitError::InvalidPluginAction(format!("缺少必要参数：{key}")))
}

fn parse_string_vec(payload: &Value, key: &str) -> Vec<String> {
    payload
        .get(key)
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

pub async fn handle(
    app: &AppHandle,
    paths: &LukitPaths,
    plugin_id: &str,
    action: &str,
    payload: Value,
) -> LukitResult<Value> {
    match action {
        "media.getUrls" | "fs.grantSiblingScope" => {
            require_any_permission(
                paths,
                plugin_id,
                &["fs.read", "attachment.read", "media.read"],
            )?;
            let raw_path = require_str(&payload, "filePath")
                .or_else(|_| require_str(&payload, "path"))?;
            let thumb_width = payload
                .get("thumbWidth")
                .and_then(|v| v.as_u64())
                .map(|v| v as u32)
                .unwrap_or(256);

            let file_path = Path::new(raw_path);
            let token = grant_file_with_sibling_dir(plugin_id, file_path)?;
            let canonical = std::fs::canonicalize(file_path).unwrap_or_else(|_| file_path.to_path_buf());
            let dir = canonical
                .parent()
                .map(|p| p.to_string_lossy().to_string())
                .unwrap_or_default();
            Ok(json!({
                "path": canonical.to_string_lossy().to_string(),
                "dir": dir,
                "token": token,
                "fileUrl": build_media_file_url(plugin_id, &token, &canonical),
                "thumbUrl": build_media_thumb_url(plugin_id, &token, &canonical, thumb_width),
            }))
        }
        "fs.listDir" => {
            require_any_permission(
                paths,
                plugin_id,
                &["fs.read", "attachment.read", "media.read"],
            )?;
            let raw_dir = require_str(&payload, "dirPath")
                .or_else(|_| require_str(&payload, "path"))?;
            let grant = payload
                .get("grantIfUnset")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            if grant {
                let _ = grant_dir(plugin_id, Path::new(raw_dir));
            }
            let extensions = parse_string_vec(&payload, "extensions");
            let sort_by = payload
                .get("sortBy")
                .and_then(|v| v.as_str())
                .unwrap_or("name")
                .to_string();
            let descending = payload
                .get("sortOrder")
                .and_then(|v| v.as_str())
                .map(|s| s.eq_ignore_ascii_case("desc"))
                .unwrap_or(false);
            let include_urls = payload
                .get("includeUrls")
                .and_then(|v| v.as_bool())
                .unwrap_or(true);
            let thumb_width = payload
                .get("thumbWidth")
                .and_then(|v| v.as_u64())
                .map(|v| v as u32)
                .unwrap_or(256);

            let pid = plugin_id.to_string();
            let dir_str = raw_dir.to_string();
            let (canonical_dir, items) = tauri::async_runtime::spawn_blocking(move || {
                list_dir_entries(
                    &pid,
                    &dir_str,
                    &extensions,
                    &sort_by,
                    descending,
                    include_urls,
                    thumb_width,
                )
            })
            .await
            .map_err(|e| LukitError::InvalidPluginAction(format!("枚举目录任务异常：{e}")))??;

            Ok(json!({
                "dir": canonical_dir.to_string_lossy().to_string(),
                "total": items.len(),
                "items": items,
            }))
        }
        "fs.watchDir" => {
            require_any_permission(
                paths,
                plugin_id,
                &["fs.read", "attachment.read", "media.read"],
            )?;
            let raw_dir = require_str(&payload, "dirPath")
                .or_else(|_| require_str(&payload, "path"))?;
            let extensions = parse_string_vec(&payload, "extensions");
            let canonical = start_dir_watcher(app.clone(), plugin_id, raw_dir, extensions)?;
            Ok(json!({
                "ok": true,
                "dir": canonical.to_string_lossy().to_string(),
            }))
        }
        "fs.unwatchDir" => {
            load_enabled_manifest(paths, plugin_id)?;
            let dir_opt = payload
                .get("dirPath")
                .or_else(|| payload.get("path"))
                .and_then(|v| v.as_str());
            let stopped = stop_dir_watcher(plugin_id, dir_opt);
            Ok(json!({ "ok": true, "stopped": stopped }))
        }
        "fs.trashFile" => {
            require_any_permission(paths, plugin_id, &["fs.trash", "fs.write"])?;
            let raw_path = require_str(&payload, "filePath")
                .or_else(|_| require_str(&payload, "path"))?;
            let canonical = verify_path_authorized(plugin_id, raw_path)?;
            tauri::async_runtime::spawn_blocking(move || trash_file(&canonical))
                .await
                .map_err(|e| LukitError::InvalidPluginAction(format!("回收站操作异常：{e}")))??;
            Ok(json!({ "ok": true }))
        }
        "fs.renameFile" => {
            verify_plugin_permission(paths, plugin_id, "fs.write")?;
            let raw_path = require_str(&payload, "filePath")
                .or_else(|_| require_str(&payload, "path"))?;
            let new_name = require_str(&payload, "newName")?;
            let canonical = verify_path_authorized(plugin_id, raw_path)?;
            let dest = rename_file(&canonical, new_name)?;
            Ok(json!({
                "ok": true,
                "path": dest.to_string_lossy().to_string(),
                "name": dest.file_name().and_then(|n| n.to_str()).unwrap_or(""),
            }))
        }
        "fs.copyFile" => {
            verify_plugin_permission(paths, plugin_id, "fs.write")?;
            let src_raw = require_str(&payload, "srcPath")
                .or_else(|_| require_str(&payload, "from"))?;
            let dest_raw = require_str(&payload, "destPath")
                .or_else(|_| require_str(&payload, "to"))?;
            let overwrite = payload
                .get("overwrite")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let src = verify_path_authorized(plugin_id, src_raw)?;
            let dest_path = Path::new(dest_raw);
            if !dest_path.is_absolute() {
                return Err(LukitError::InvalidPluginAction(
                    "目标路径必须为绝对路径".into(),
                ));
            }
            let parent = dest_path.parent().ok_or_else(|| {
                LukitError::InvalidPluginAction("目标路径缺少有效的父目录".into())
            })?;
            let _ = verify_path_authorized(plugin_id, &parent.to_string_lossy())?;
            let out = copy_file(&src, dest_path, overwrite)?;
            Ok(json!({ "ok": true, "path": out.to_string_lossy().to_string() }))
        }
        "fs.moveFile" => {
            verify_plugin_permission(paths, plugin_id, "fs.write")?;
            let src_raw = require_str(&payload, "srcPath")
                .or_else(|_| require_str(&payload, "from"))?;
            let dest_raw = require_str(&payload, "destPath")
                .or_else(|_| require_str(&payload, "to"))?;
            let overwrite = payload
                .get("overwrite")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let src = verify_path_authorized(plugin_id, src_raw)?;
            let dest_path = Path::new(dest_raw);
            if !dest_path.is_absolute() {
                return Err(LukitError::InvalidPluginAction(
                    "目标路径必须为绝对路径".into(),
                ));
            }
            let parent = dest_path.parent().ok_or_else(|| {
                LukitError::InvalidPluginAction("目标路径缺少有效的父目录".into())
            })?;
            let _ = verify_path_authorized(plugin_id, &parent.to_string_lossy())?;
            let out = move_file(&src, dest_path, overwrite)?;
            Ok(json!({ "ok": true, "path": out.to_string_lossy().to_string() }))
        }
        "image.getMetadata" => {
            require_any_permission(
                paths,
                plugin_id,
                &["fs.read", "attachment.read", "media.read"],
            )?;
            let raw_path = require_str(&payload, "filePath")
                .or_else(|_| require_str(&payload, "path"))?;
            let canonical = verify_path_authorized(plugin_id, raw_path)?;
            tauri::async_runtime::spawn_blocking(move || {
                let ext = canonical
                    .extension()
                    .and_then(|e| e.to_str())
                    .unwrap_or("");
                if let Some(provider) = super::super::media_scope::provider_for_ext(ext) {
                    provider.extract_metadata(&canonical)
                } else {
                    extract_image_metadata(&canonical)
                }
            })
                .await
                .map_err(|e| LukitError::InvalidPluginAction(format!("解析图片元数据异常：{e}")))?
        }
        "image.save" => {
            verify_plugin_permission(paths, plugin_id, "fs.write")?;
            let src_raw = require_str(&payload, "srcPath")
                .or_else(|_| require_str(&payload, "filePath"))?;
            let dest_raw = payload
                .get("destPath")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(src_raw);
            let src = verify_path_authorized(plugin_id, src_raw)?;
            let dest = Path::new(dest_raw).to_path_buf();
            if !dest.is_absolute() {
                return Err(LukitError::InvalidPluginAction(
                    "目标路径必须为绝对路径".into(),
                ));
            }
            let parent = dest.parent().ok_or_else(|| {
                LukitError::InvalidPluginAction("目标路径缺少有效的父目录".into())
            })?;
            let _ = verify_path_authorized(plugin_id, &parent.to_string_lossy())?;
            let format = payload
                .get("format")
                .and_then(|v| v.as_str())
                .or_else(|| dest.extension().and_then(|e| e.to_str()))
                .unwrap_or("png")
                .to_ascii_lowercase();
            let quality = payload
                .get("quality")
                .and_then(|v| v.as_f64())
                .unwrap_or(0.92)
                .clamp(0.1, 1.0) as f32;
            let rotate_deg = payload
                .get("rotateDeg")
                .and_then(|v| v.as_i64())
                .unwrap_or(0) as i32;
            let flip_h = payload
                .get("flipH")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let flip_v = payload
                .get("flipV")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let crop = payload.get("crop").and_then(|c| {
                let x = c.get("x")?.as_u64()? as u32;
                let y = c.get("y")?.as_u64()? as u32;
                let w = c.get("width")?.as_u64()? as u32;
                let h = c.get("height")?.as_u64()? as u32;
                Some((x, y, w, h))
            });

            let result = tauri::async_runtime::spawn_blocking(move || -> LukitResult<Value> {
                let (w, h, rgba) = decode_image_file_to_rgba(&src)?;
                let (tw, th, transformed) = transform_rgba(w, h, &rgba, rotate_deg, flip_h, flip_v, crop);
                let encoded = encode_rgba_to_format(tw, th, &transformed, &format, quality)?;
                super::super::system_io::write_bytes_atomic(&dest, &encoded)?;
                Ok(json!({
                    "ok": true,
                    "path": dest.to_string_lossy().to_string(),
                    "width": tw,
                    "height": th,
                    "size": encoded.len(),
                    "format": format,
                }))
            })
            .await
            .map_err(|e| LukitError::InvalidPluginAction(format!("保存图片异常：{e}")))??;
            Ok(result)
        }
        "shell.showFileProperties" => {
            verify_plugin_permission(paths, plugin_id, "shell.open")?;
            let raw_path = require_str(&payload, "filePath")
                .or_else(|_| require_str(&payload, "path"))?;
            let canonical = verify_path_authorized(plugin_id, raw_path)?;
            show_file_properties(&canonical)?;
            Ok(json!({ "ok": true }))
        }
        "shell.openWith" => {
            verify_plugin_permission(paths, plugin_id, "shell.open")?;
            let raw_path = require_str(&payload, "filePath")
                .or_else(|_| require_str(&payload, "path"))?;
            let canonical = verify_path_authorized(plugin_id, raw_path)?;
            open_with_dialog(&canonical)?;
            Ok(json!({ "ok": true }))
        }
        "system.setWallpaper" => {
            require_any_permission(
                paths,
                plugin_id,
                &["system.wallpaper", "system.settings"],
            )?;
            let raw_path = require_str(&payload, "filePath")
                .or_else(|_| require_str(&payload, "path"))?;
            let fit_mode = payload
                .get("fitMode")
                .and_then(|v| v.as_str())
                .unwrap_or("fill");
            let canonical = verify_path_authorized(plugin_id, raw_path)?;
            set_wallpaper(&canonical, fit_mode)?;
            Ok(json!({ "ok": true }))
        }
        "fileAssociations.getStatus" => {
            load_enabled_manifest(paths, plugin_id)?;
            Ok(serde_json::to_value(
                file_associations::get_file_association_status(plugin_id),
            )?)
        }
        "dialog.openFile" => {
            require_any_permission(
                paths,
                plugin_id,
                &["dialog.openFile", "fs.read", "attachment.read", "media.read"],
            )?;
            let title = payload.get("title").and_then(|v| v.as_str()).map(|s| s.to_string());
            let filters = super::super::system_io::parse_filters(&payload);
            let grant_sibling = payload
                .get("grantSiblingScope")
                .and_then(|v| v.as_bool())
                .unwrap_or(true);
            let thumb_width = payload
                .get("thumbWidth")
                .and_then(|v| v.as_u64())
                .map(|w| w.clamp(64, 1024) as u32)
                .unwrap_or(256);

            let multiple = payload
                .get("multiple")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);

            let picked = tauri::async_runtime::spawn_blocking(move || {
                super::super::system_io::pick_open_files(title.as_deref(), &filters, multiple)
            })
            .await
            .map_err(|e| LukitError::InvalidPluginAction(format!("打开文件选择框失败：{e}")))??;

            if picked.is_empty() {
                return Ok(json!({ "cancelled": true, "files": [] }));
            }

            let mut files = Vec::with_capacity(picked.len());
            for path in picked {
                let canonical = std::fs::canonicalize(&path).unwrap_or(path);
                let (token, file_url, thumb_url) = if grant_sibling {
                    let tok = grant_file_with_sibling_dir(plugin_id, &canonical)?;
                    let furl = build_media_file_url(plugin_id, &tok, &canonical);
                    let turl = build_media_thumb_url(plugin_id, &tok, &canonical, thumb_width);
                    (Some(tok), Some(furl), Some(turl))
                } else {
                    (None, None, None)
                };
                let name = canonical
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("")
                    .to_string();
                let ext = canonical
                    .extension()
                    .and_then(|e| e.to_str())
                    .unwrap_or("")
                    .to_ascii_lowercase();
                let dir = canonical
                    .parent()
                    .map(|d| d.to_string_lossy().to_string())
                    .unwrap_or_default();
                files.push(json!({
                    "path": canonical.to_string_lossy().to_string(),
                    "name": name,
                    "ext": ext,
                    "dir": dir,
                    "token": token,
                    "fileUrl": file_url,
                    "thumbUrl": thumb_url,
                }));
            }

            Ok(json!({
                "cancelled": false,
                "files": files,
            }))
        }
        "fileAssociations.register" => {
            require_any_permission(
                paths,
                plugin_id,
                &["system.fileAssociation", "system.settings"],
            )?;
            let manifest = load_enabled_manifest(paths, plugin_id)?;
            let mut exts = parse_string_vec(&payload, "extensions");
            if exts.is_empty() {
                for assoc in &manifest.file_associations {
                    exts.extend(assoc.extensions.clone());
                }
            }
            let status = file_associations::register_file_associations(
                plugin_id,
                &manifest.name,
                &exts,
            )?;
            Ok(serde_json::to_value(status)?)
        }
        "fileAssociations.unregister" => {
            require_any_permission(
                paths,
                plugin_id,
                &["system.fileAssociation", "system.settings"],
            )?;
            load_enabled_manifest(paths, plugin_id)?;
            file_associations::unregister_file_associations(plugin_id)?;
            Ok(json!({ "ok": true }))
        }
        "fileAssociations.openDefaultApps" => {
            load_enabled_manifest(paths, plugin_id)?;
            file_associations::open_default_apps_settings()?;
            Ok(json!({ "ok": true }))
        }
        _ => Err(LukitError::InvalidPluginAction(format!(
            "未知的媒体/文件动作：{action}"
        ))),
    }
}
