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
    copy_file, decode_image_file_to_rgba, encode_rgba_to_format, list_authorized_dirs, move_file,
    open_with_dialog, rename_file, set_wallpaper, show_file_properties,
    strip_windows_verbatim_prefix, transform_rgba, trash_file,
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

/// 校验插件传入的磁盘路径是否已具备可信用户授权来源：
/// 1) 当前会话媒体作用域（经由 dialog.openFile / DragDrop / 系统文件关联授予）；
/// 2) 当前会话附件白名单（经由主搜索框粘贴/拖入授予）；
/// 3) 持久化授权目录表（经由 fs.pickDirectory 授予）。
/// 杜绝插件凭空传入任意路径自我授权读写全盘文件。
pub(super) fn verify_trusted_path_origin(
    paths: &LukitPaths,
    plugin_id: &str,
    raw_path: &str,
) -> LukitResult<std::path::PathBuf> {
    if let Ok(canonical) = verify_path_authorized(plugin_id, raw_path) {
        return Ok(canonical);
    }
    if let Some(canonical) =
        super::super::attachment::verify_path_in_attachment_scope(plugin_id, raw_path)
    {
        return Ok(canonical);
    }
    let canonical = std::fs::canonicalize(Path::new(raw_path.trim()))
        .map_err(|e| LukitError::InvalidPluginAction(format!("文件或目录不存在：{e}")))?;
    if let Ok(auth_dirs) = list_authorized_dirs(paths, plugin_id) {
        for entry in auth_dirs {
            if let Ok(dir_canon) = std::fs::canonicalize(&entry.path) {
                if canonical.starts_with(&dir_canon) {
                    return Ok(canonical);
                }
            }
        }
    }
    Err(LukitError::PermissionDenied {
        plugin_id: plugin_id.to_string(),
        permission: "media.scope(untrusted-path)".to_string(),
    })
}

/// 校验写入/复制/移动的目标路径安全落于插件已授权作用域内：
/// 禁止 `..` 组件、要求单一合法文件名、经由 `canonical_parent.join(file_name)` 重构并拦截已存在的符号链接目标。
fn resolve_authorized_dest_path(plugin_id: &str, dest_raw: &str) -> LukitResult<std::path::PathBuf> {
    use std::path::Component;

    let dest_path = Path::new(dest_raw.trim());
    if !dest_path.is_absolute() {
        return Err(LukitError::InvalidPluginAction(
            "目标路径必须为绝对路径".into(),
        ));
    }
    if dest_path
        .components()
        .any(|c| matches!(c, Component::ParentDir))
    {
        return Err(LukitError::InvalidPluginAction(
            "目标路径禁止包含相对跳级段 ..".into(),
        ));
    }
    let file_name = dest_path
        .file_name()
        .and_then(|n| n.to_str())
        .map(str::trim)
        .filter(|s| !s.is_empty() && *s != "." && *s != "..")
        .ok_or_else(|| LukitError::InvalidPluginAction("目标路径缺少合法文件名".into()))?;
    let parent = dest_path
        .parent()
        .ok_or_else(|| LukitError::InvalidPluginAction("目标路径缺少有效的父目录".into()))?;
    let canonical_parent = verify_path_authorized(plugin_id, &parent.to_string_lossy())?;
    let safe_dest = canonical_parent.join(file_name);
    if let Ok(meta) = std::fs::symlink_metadata(&safe_dest) {
        if meta.file_type().is_symlink() {
            return Err(LukitError::PermissionDenied {
                plugin_id: plugin_id.to_string(),
                permission: "media.scope(symlink-dest)".to_string(),
            });
        }
    }
    Ok(safe_dest)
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

            let canonical = verify_trusted_path_origin(paths, plugin_id, raw_path)?;
            let token = grant_file_with_sibling_dir(plugin_id, &canonical)?;
            let dir = canonical
                .parent()
                .map(strip_windows_verbatim_prefix)
                .unwrap_or_default();
            Ok(json!({
                "path": strip_windows_verbatim_prefix(&canonical),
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
                // 仅允许将已在可信来源（持久化授权目录或会话附件）内的目录回填到媒体作用域，严禁凭空自授权
                if let Ok(trusted_dir) = verify_trusted_path_origin(paths, plugin_id, raw_dir) {
                    if trusted_dir.is_dir() {
                        let _ = grant_dir(plugin_id, &trusted_dir);
                    }
                }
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
                "dir": strip_windows_verbatim_prefix(&canonical_dir),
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
                "dir": strip_windows_verbatim_prefix(&canonical),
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
            let new_name = require_str(&payload, "newName")?.to_string();
            let canonical = verify_path_authorized(plugin_id, raw_path)?;
            let dest = tauri::async_runtime::spawn_blocking(move || rename_file(&canonical, &new_name))
                .await
                .map_err(|e| LukitError::InvalidPluginAction(format!("重命名任务异常：{e}")))??;
            Ok(json!({
                "ok": true,
                "path": strip_windows_verbatim_prefix(&dest),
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
            let dest_path = resolve_authorized_dest_path(plugin_id, dest_raw)?;
            let out = tauri::async_runtime::spawn_blocking(move || copy_file(&src, &dest_path, overwrite))
                .await
                .map_err(|e| LukitError::InvalidPluginAction(format!("复制文件任务异常：{e}")))??;
            Ok(json!({ "ok": true, "path": strip_windows_verbatim_prefix(&out) }))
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
            let dest_path = resolve_authorized_dest_path(plugin_id, dest_raw)?;
            let out = tauri::async_runtime::spawn_blocking(move || move_file(&src, &dest_path, overwrite))
                .await
                .map_err(|e| LukitError::InvalidPluginAction(format!("移动文件任务异常：{e}")))??;
            Ok(json!({ "ok": true, "path": strip_windows_verbatim_prefix(&out) }))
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
            let dest = resolve_authorized_dest_path(plugin_id, dest_raw)?;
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
                    "path": strip_windows_verbatim_prefix(&dest),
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
            tauri::async_runtime::spawn_blocking(move || show_file_properties(&canonical))
                .await
                .map_err(|e| LukitError::InvalidPluginAction(format!("打开文件属性异常：{e}")))??;
            Ok(json!({ "ok": true }))
        }
        "shell.openWith" => {
            verify_plugin_permission(paths, plugin_id, "shell.open")?;
            let raw_path = require_str(&payload, "filePath")
                .or_else(|_| require_str(&payload, "path"))?;
            let canonical = verify_path_authorized(plugin_id, raw_path)?;
            tauri::async_runtime::spawn_blocking(move || open_with_dialog(&canonical))
                .await
                .map_err(|e| LukitError::InvalidPluginAction(format!("打开方式对话框异常：{e}")))??;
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
                .unwrap_or("fill")
                .to_string();
            let canonical = verify_path_authorized(plugin_id, raw_path)?;
            tauri::async_runtime::spawn_blocking(move || set_wallpaper(&canonical, &fit_mode))
                .await
                .map_err(|e| LukitError::InvalidPluginAction(format!("设置壁纸异常：{e}")))??;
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
                    .map(strip_windows_verbatim_prefix)
                    .unwrap_or_default();
                files.push(json!({
                    "path": strip_windows_verbatim_prefix(&canonical),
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

#[cfg(test)]
mod tests {
    use super::{resolve_authorized_dest_path, verify_trusted_path_origin};
    use crate::paths::LukitPaths;
    use crate::plugin::gateway::attachment::{
        clear_plugin_attachment_scope, set_plugin_attachment_scope,
    };
    use crate::plugin::gateway::media_scope::{clear_plugin_media_scope, grant_dir};

    #[test]
    fn test_resolve_authorized_dest_path_blocks_parent_dir_traversal() {
        let tmp = std::env::temp_dir().join(format!(
            "lukit_dest_guard_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&tmp);
        let auth_dir = tmp.join("allowed");
        std::fs::create_dir_all(&auth_dir).unwrap();
        let pid = "test-dest-guard";
        clear_plugin_media_scope(pid);
        grant_dir(pid, &auth_dir).unwrap();

        let ok_dest = auth_dir.join("out.png");
        assert!(resolve_authorized_dest_path(pid, &ok_dest.to_string_lossy()).is_ok());

        let dotdot_end = format!("{}\\..", auth_dir.to_string_lossy());
        assert!(resolve_authorized_dest_path(pid, &dotdot_end).is_err());

        let dotdot_mid = format!("{}\\sub\\..\\..\\evil.png", auth_dir.to_string_lossy());
        assert!(resolve_authorized_dest_path(pid, &dotdot_mid).is_err());

        let outside = tmp.join("outside.png");
        assert!(resolve_authorized_dest_path(pid, &outside.to_string_lossy()).is_err());

        clear_plugin_media_scope(pid);
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn test_verify_trusted_path_origin_blocks_ungranted_paths() {
        let tmp = std::env::temp_dir().join(format!(
            "lukit_trusted_origin_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        let secret_file = tmp.join("secret.txt");
        let attached_file = tmp.join("attached.png");
        std::fs::write(&secret_file, b"top-secret").unwrap();
        std::fs::write(&attached_file, b"png").unwrap();

        let paths = LukitPaths::from_root(tmp.join("lukit-root"));
        let pid = "test-origin-guard";
        clear_plugin_attachment_scope(pid);

        // 未经任何用户授权的路径必须被拒绝
        assert!(verify_trusted_path_origin(&paths, pid, &secret_file.to_string_lossy()).is_err());

        // 仅允许通过会话附件白名单授予的路径通过
        set_plugin_attachment_scope(pid, &[attached_file.to_string_lossy().to_string()]);
        assert!(verify_trusted_path_origin(&paths, pid, &attached_file.to_string_lossy()).is_ok());
        assert!(verify_trusted_path_origin(&paths, pid, &secret_file.to_string_lossy()).is_err());

        clear_plugin_attachment_scope(pid);
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
