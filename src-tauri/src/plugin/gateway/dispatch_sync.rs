use std::borrow::Cow;
use std::fs;
use std::io::{Read, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use base64::Engine;
use serde_json::{json, Value};

use crate::config::{load_config, write_json_atomic};
use crate::crypto::{
    decrypt_secret, decrypt_secrets_in_value, encrypt_marked_secrets_in_value, encrypt_secret,
};
use crate::error::{LukitError, LukitResult};
use crate::paths::LukitPaths;
use crate::secrets;
use crate::sync::{
    delete_plugin_sync_data, max_plugin_sync_bytes, plugin_sync_used_bytes, read_plugin_sync_data,
    write_plugin_sync_data,
};

use super::system_io::{
    attach_encoded_image, decode_image_base64_to_rgba, open_external_url, parse_filters,
    parse_frame_crop_region, parse_image_encoding, parse_png_compression, pick_open_file,
    pick_save_file, resolve_frame_png_bytes, resolve_frame_rgba, reveal_in_explorer,
    strip_base64_prefix, write_bytes_atomic, ImageEncoding, PngCompression,
};
use super::attachment::{
    handle_attachment_list_files, handle_attachment_read_file, handle_attachment_stat,
};
use super::{
    load_enabled_manifest, validate_blob_key, validate_external_url, verify_plugin_permission,
    write_plugin_blob_bytes, MAX_PLUGIN_BLOBS_TOTAL_BYTES,
};

/// 统一的高危 IPC 权限网关分发入口（同步能力）
pub fn dispatch_plugin_action(
    paths: &LukitPaths,
    plugin_id: &str,
    action: &str,
    payload: Value,
) -> LukitResult<Value> {
    match action {
        // 受控会话附件网关：仅允许读取当前会话主动传递给该插件的文件白名单
        "attachment.listFiles" => {
            load_enabled_manifest(paths, plugin_id)?;
            handle_attachment_list_files(plugin_id)
        }
        "attachment.stat" => {
            load_enabled_manifest(paths, plugin_id)?;
            handle_attachment_stat(plugin_id, &payload)
        }
        "attachment.readFile" => {
            load_enabled_manifest(paths, plugin_id)?;
            handle_attachment_read_file(plugin_id, &payload)
        }
        "clipboard.read" => {
            verify_plugin_permission(paths, plugin_id, "clipboard.read")?;
            let mut clipboard =
                arboard::Clipboard::new().map_err(|e| LukitError::Clipboard(e.to_string()))?;
            let text = clipboard
                .get_text()
                .map_err(|e| LukitError::Clipboard(e.to_string()))?;
            Ok(json!({ "text": text }))
        }
        "clipboard.write" => {
            verify_plugin_permission(paths, plugin_id, "clipboard.write")?;
            let text = payload
                .get("text")
                .and_then(|v| v.as_str())
                .ok_or_else(|| {
                    LukitError::InvalidPluginAction("clipboard.write 缺少字符串参数 text".into())
                })?;
            let mut clipboard =
                arboard::Clipboard::new().map_err(|e| LukitError::Clipboard(e.to_string()))?;
            clipboard
                .set_text(text.to_string())
                .map_err(|e| LukitError::Clipboard(e.to_string()))?;
            Ok(json!({ "ok": true }))
        }
        "clipboard.readFiles" => {
            verify_plugin_permission(paths, plugin_id, "clipboard.read")?;
            let files = crate::clipboard_history::read_clipboard_files_native();
            Ok(json!({ "files": files }))
        }
        "clipboard.writeFiles" => {
            verify_plugin_permission(paths, plugin_id, "clipboard.write")?;
            let file_paths: Vec<String> = payload
                .get("paths")
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|v| v.as_str().map(str::trim))
                        .filter(|s| !s.is_empty())
                        .map(|s| s.to_string())
                        .collect()
                })
                .unwrap_or_default();
            if file_paths.is_empty() {
                return Err(LukitError::InvalidPluginAction(
                    "clipboard.writeFiles 缺少非空字符串数组参数 paths".into(),
                ));
            }
            crate::clipboard_history::write_clipboard_files_native(&file_paths)?;
            Ok(json!({ "ok": true, "count": file_paths.len() }))
        }
        "clipboard.writeImageFile" => {
            verify_plugin_permission(paths, plugin_id, "clipboard.write")?;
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
                        && !n.chars().any(|c| c.is_control() || matches!(c, '<' | '>' | ':' | '"' | '|' | '?' | '*')) =>
                {
                    n.to_string()
                }
                _ => format!("lukit_capture_{ts}.png"),
            };

            let crop_region = parse_frame_crop_region(&payload)?;
            let compression = parse_png_compression(&payload, PngCompression::Fast);
            let bytes: Vec<u8> = if let Some(frame_id) = payload
                .get("frameId")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                resolve_frame_png_bytes(plugin_id, frame_id, crop_region, compression)?
            } else if let Some(raw_b64) = payload
                .get("dataUrl")
                .or_else(|| payload.get("base64"))
                .and_then(|v| v.as_str())
                .filter(|s| !s.trim().is_empty())
            {
                BASE64_STANDARD
                    .decode(strip_base64_prefix(raw_b64))
                    .map_err(|e| LukitError::InvalidPluginAction(format!("图片 Base64 解码失败：{e}")))?
            } else {
                return Err(LukitError::InvalidPluginAction(
                    "clipboard.writeImageFile 必须传入 frameId、base64 或 dataUrl".into(),
                ));
            };

            if bytes.len() > 50 * 1024 * 1024 {
                return Err(LukitError::InvalidPluginAction(
                    "剪贴板临时图片文件不能超过 50 MB".into(),
                ));
            }
            let tmp_dir = paths.plugin_dir(plugin_id).join(".clipboard-tmp");
            fs::create_dir_all(&tmp_dir)?;
            // 仅保留最近 20 个临时文件，防止磁盘膨胀
            if let Ok(entries) = fs::read_dir(&tmp_dir) {
                let mut files: Vec<(std::path::PathBuf, std::time::SystemTime)> = entries
                    .flatten()
                    .filter_map(|e| {
                        let p = e.path();
                        let m = e.metadata().ok()?;
                        if m.is_file() {
                            Some((p, m.modified().unwrap_or(std::time::SystemTime::UNIX_EPOCH)))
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
            let path_str = target_path.to_string_lossy().to_string();
            crate::clipboard_history::write_clipboard_files_native(&[path_str.clone()])?;
            Ok(json!({
                "ok": true,
                "path": path_str,
                "fileName": safe_name,
                "bytesWritten": bytes.len(),
            }))
        }
        "clipboard.readImage" => {
            verify_plugin_permission(paths, plugin_id, "clipboard.readImage")?;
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
            let Some((width, height, png_bytes, _)) =
                crate::clipboard_history::read_clipboard_image_native()
                    .map_err(|_| LukitError::Clipboard("剪贴板正被其他程序占用，请稍后重试".into()))?
            else {
                return Err(LukitError::Clipboard("剪贴板中无可用图片".into()));
            };
            let mut obj = serde_json::Map::new();
            obj.insert("width".into(), json!(width));
            obj.insert("height".into(), json!(height));
            obj.insert("mime".into(), json!("image/png"));
            obj.insert("sizeBytes".into(), json!(png_bytes.len()));
            if let Some(key) = save_to_blob {
                let (_, total) = write_plugin_blob_bytes(paths, plugin_id, key, &png_bytes)?;
                obj.insert("blobKey".into(), json!(key));
                obj.insert("blobTotalBytes".into(), json!(total));
            }
            attach_encoded_image(&mut obj, "image/png", &png_bytes, encoding);
            Ok(Value::Object(obj))
        }
        "clipboard.writeImage" => {
            verify_plugin_permission(paths, plugin_id, "clipboard.writeImage")?;
            let crop_region = parse_frame_crop_region(&payload)?;
            let (width, height, rgba) = if let Some(frame_id) = payload
                .get("frameId")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                resolve_frame_rgba(plugin_id, frame_id, crop_region)?
            } else {
                let raw = payload
                    .get("dataUrl")
                    .or_else(|| payload.get("base64"))
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| {
                        LukitError::InvalidPluginAction(
                            "clipboard.writeImage 缺少 frameId、base64 或 dataUrl 参数".into(),
                        )
                    })?;
                decode_image_base64_to_rgba(raw)?
            };
            let mut clipboard =
                arboard::Clipboard::new().map_err(|e| LukitError::Clipboard(e.to_string()))?;
            clipboard
                .set_image(arboard::ImageData {
                    width: width as usize,
                    height: height as usize,
                    bytes: Cow::Owned(rgba),
                })
                .map_err(|e| LukitError::Clipboard(e.to_string()))?;
            Ok(json!({ "ok": true, "width": width, "height": height }))
        }
        "dialog.openFile" => {
            verify_plugin_permission(paths, plugin_id, "dialog.openFile")?;
            let title = payload.get("title").and_then(|v| v.as_str());
            let filters = parse_filters(&payload);
            let read_as = payload.get("readAs").and_then(|v| v.as_str());
            let Some(path) = pick_open_file(title, &filters)? else {
                return Ok(json!({ "canceled": true }));
            };
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default();
            let path_str = path.to_string_lossy().to_string();
            let size = fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
            let mut res = json!({
                "canceled": false,
                "path": path_str,
                "name": name,
                "size": size,
            });
            if let Some(mode) = read_as {
                if size > 20 * 1024 * 1024 {
                    return Err(LukitError::InvalidPluginAction(
                        "通过 dialog.openFile 读取的文件不能超过 20 MB".into(),
                    ));
                }
                let bytes = fs::read(&path)?;
                if mode == "base64" {
                    res["base64"] = Value::String(BASE64_STANDARD.encode(&bytes));
                } else if mode == "text" {
                    res["text"] = Value::String(String::from_utf8_lossy(&bytes).to_string());
                }
            }
            Ok(res)
        }
        "dialog.saveFile" => {
            verify_plugin_permission(paths, plugin_id, "dialog.saveFile")?;
            let title = payload.get("title").and_then(|v| v.as_str());
            let default_name = payload.get("defaultName").and_then(|v| v.as_str());
            let filters = parse_filters(&payload);
            let crop_region = parse_frame_crop_region(&payload)?;
            let compression = parse_png_compression(&payload, PngCompression::Balanced);
            // 若传入 frameId，先在弹窗前校验帧存在性，避免用户选完路径才报错
            let frame_id_opt = if let Some(frame_id) = payload
                .get("frameId")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                if crate::plugin::capture_frames::get_capture_frame(plugin_id, frame_id).is_none() {
                    return Err(LukitError::InvalidPluginAction(format!(
                        "未找到或已过期的截屏帧：{frame_id}"
                    )));
                }
                Some(frame_id.to_string())
            } else {
                None
            };
            let Some(path) = pick_save_file(title, default_name, &filters)? else {
                return Ok(json!({ "canceled": true }));
            };
            let mut written_bytes: usize = 0;
            if let Some(fid) = frame_id_opt {
                let bytes = resolve_frame_png_bytes(plugin_id, &fid, crop_region, compression)?;
                write_bytes_atomic(&path, &bytes)?;
                written_bytes = bytes.len();
            } else if let Some(b64_raw) = payload
                .get("base64")
                .or_else(|| payload.get("dataUrl"))
                .and_then(|v| v.as_str())
            {
                let bytes = BASE64_STANDARD
                    .decode(strip_base64_prefix(b64_raw))
                    .map_err(|e| LukitError::InvalidPluginAction(format!("Base64 解码失败：{e}")))?;
                write_bytes_atomic(&path, &bytes)?;
                written_bytes = bytes.len();
            } else if let Some(text) = payload.get("text").and_then(|v| v.as_str()) {
                let bytes = text.as_bytes();
                write_bytes_atomic(&path, bytes)?;
                written_bytes = bytes.len();
            }
            Ok(json!({
                "canceled": false,
                "path": path.to_string_lossy(),
                "bytesWritten": written_bytes,
            }))
        }
        // 插件私有二进制存储（~/.lukit/plugins/<id>/blobs/<key>）
        "storage.writeBlob" => {
            verify_plugin_permission(paths, plugin_id, "storage.write")?;
            let key = payload
                .get("key")
                .and_then(|v| v.as_str())
                .ok_or_else(|| LukitError::InvalidPluginAction("storage.writeBlob 缺少参数 key".into()))?;
            validate_blob_key(key)?;
            let bytes = if let Some(b64_raw) = payload
                .get("base64")
                .or_else(|| payload.get("dataUrl"))
                .and_then(|v| v.as_str())
            {
                BASE64_STANDARD
                    .decode(strip_base64_prefix(b64_raw))
                    .map_err(|e| LukitError::InvalidPluginAction(format!("Base64 解码失败：{e}")))?
            } else if let Some(text) = payload.get("text").and_then(|v| v.as_str()) {
                text.as_bytes().to_vec()
            } else {
                return Err(LukitError::InvalidPluginAction(
                    "storage.writeBlob 缺少 base64、dataUrl 或 text 参数".into(),
                ));
            };

            let (size_bytes, total) = write_plugin_blob_bytes(paths, plugin_id, key, &bytes)?;
            Ok(json!({
                "ok": true,
                "key": key,
                "sizeBytes": size_bytes,
                "totalBytes": total,
            }))
        }
        "storage.readBlob" => {
            verify_plugin_permission(paths, plugin_id, "storage.read")?;
            let key = payload
                .get("key")
                .and_then(|v| v.as_str())
                .ok_or_else(|| LukitError::InvalidPluginAction("storage.readBlob 缺少参数 key".into()))?;
            validate_blob_key(key)?;
            let target = paths.plugin_blobs_dir(plugin_id).join(key);
            if !target.exists() {
                return Ok(json!({ "exists": false }));
            }
            let bytes = fs::read(&target)?;
            Ok(json!({
                "exists": true,
                "key": key,
                "sizeBytes": bytes.len(),
                "base64": BASE64_STANDARD.encode(&bytes),
            }))
        }
        "storage.deleteBlob" => {
            verify_plugin_permission(paths, plugin_id, "storage.write")?;
            let key = payload
                .get("key")
                .and_then(|v| v.as_str())
                .ok_or_else(|| LukitError::InvalidPluginAction("storage.deleteBlob 缺少参数 key".into()))?;
            validate_blob_key(key)?;
            let target = paths.plugin_blobs_dir(plugin_id).join(key);
            if target.exists() {
                fs::remove_file(&target)?;
                Ok(json!({ "ok": true, "deleted": true }))
            } else {
                Ok(json!({ "ok": true, "deleted": false }))
            }
        }
        "storage.listBlobs" => {
            verify_plugin_permission(paths, plugin_id, "storage.read")?;
            let blobs_dir = paths.plugin_blobs_dir(plugin_id);
            let mut items = Vec::new();
            let mut total_bytes: usize = 0;
            if let Ok(entries) = fs::read_dir(&blobs_dir) {
                for entry in entries.flatten() {
                    if let Ok(meta) = entry.metadata() {
                        if meta.is_file() {
                            let size = meta.len() as usize;
                            total_bytes += size;
                            items.push(json!({
                                "key": entry.file_name().to_string_lossy(),
                                "sizeBytes": size,
                            }));
                        }
                    }
                }
            }
            Ok(json!({
                "items": items,
                "totalBytes": total_bytes,
                "maxTotalBytes": MAX_PLUGIN_BLOBS_TOTAL_BYTES,
            }))
        }
        "shell.openExternal" => {
            verify_plugin_permission(paths, plugin_id, "shell.openExternal")?;
            let url = payload
                .get("url")
                .and_then(|v| v.as_str())
                .ok_or_else(|| {
                    LukitError::InvalidPluginAction("shell.openExternal 缺少字符串参数 url".into())
                })?;
            let safe_url = validate_external_url(url)?;
            open_external_url(&safe_url)?;
            Ok(json!({ "ok": true }))
        }
        "shell.revealInExplorer" => {
            verify_plugin_permission(paths, plugin_id, "shell.revealInExplorer")?;
            let path_str = payload
                .get("path")
                .and_then(|v| v.as_str())
                .filter(|s| !s.trim().is_empty())
                .ok_or_else(|| {
                    LukitError::InvalidPluginAction(
                        "shell.revealInExplorer 缺少字符串参数 path".into(),
                    )
                })?;
            reveal_in_explorer(Path::new(path_str))?;
            Ok(json!({ "ok": true }))
        }
        // 仅本地持久化配置（不参与 WebDAV 同步）
        "fs.read" => {
            verify_plugin_permission(paths, plugin_id, "fs.read")?;
            let data_path = paths.plugin_dir(plugin_id).join("data.json");
            if !data_path.exists() {
                return Ok(json!({}));
            }
            let raw = fs::read_to_string(&data_path)?;
            let parsed: Value = serde_json::from_str(&raw)?;
            Ok(parsed)
        }
        "fs.write" => {
            verify_plugin_permission(paths, plugin_id, "fs.write")?;
            let data = payload.get("data").cloned().ok_or_else(|| {
                LukitError::InvalidPluginAction("fs.write 缺少参数 data".into())
            })?;
            let data_path = paths.plugin_dir(plugin_id).join("data.json");
            write_json_atomic(&data_path, &data)?;
            Ok(json!({ "ok": true }))
        }
        // 可同步配置 API（随 WebDAV 同步，受单插件最大数据量限制；系统自动处理隐私字段加解密）
        "sync.read" => {
            verify_plugin_permission(paths, plugin_id, "sync.read")?;
            let mut data = read_plugin_sync_data(paths, plugin_id)?;
            let cfg = load_config(paths);
            if cfg.webdav.encrypt_enabled {
                decrypt_secrets_in_value(paths, &mut data)?;
            }
            Ok(data)
        }
        "sync.write" => {
            verify_plugin_permission(paths, plugin_id, "sync.write")?;
            let mut data = payload.get("data").cloned().ok_or_else(|| {
                LukitError::InvalidPluginAction("sync.write 缺少参数 data".into())
            })?;
            let secret_fields: Vec<String> = payload
                .get("secretFields")
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|v| v.as_str().map(String::from))
                        .collect()
                })
                .unwrap_or_default();
            let cfg = load_config(paths);
            encrypt_marked_secrets_in_value(
                paths,
                &mut data,
                &secret_fields,
                cfg.webdav.encrypt_enabled,
            )?;
            let max_bytes = max_plugin_sync_bytes(&cfg);
            let size_bytes = write_plugin_sync_data(paths, plugin_id, &data, max_bytes)?;
            Ok(json!({
                "ok": true,
                "sizeBytes": size_bytes,
                "maxBytes": max_bytes,
                "encrypted": cfg.webdav.encrypt_enabled,
            }))
        }
        "sync.delete" => {
            verify_plugin_permission(paths, plugin_id, "sync.write")?;
            delete_plugin_sync_data(paths, plugin_id)?;
            Ok(json!({ "ok": true }))
        }
        "sync.quota" => {
            if verify_plugin_permission(paths, plugin_id, "sync.read").is_err() {
                verify_plugin_permission(paths, plugin_id, "sync.write")?;
            }
            let cfg = load_config(paths);
            let max_bytes = max_plugin_sync_bytes(&cfg);
            let used_bytes = plugin_sync_used_bytes(paths, plugin_id)?;
            Ok(json!({
                "usedBytes": used_bytes,
                "maxBytes": max_bytes,
            }))
        }
        // 统一隐私信息加解密入口（与主程序共用 AES-256-GCM 主密钥）
        "crypto.encrypt" => {
            verify_plugin_permission(paths, plugin_id, "crypto")?;
            let plaintext = payload
                .get("plaintext")
                .and_then(|v| v.as_str())
                .ok_or_else(|| {
                    LukitError::InvalidPluginAction("crypto.encrypt 缺少字符串参数 plaintext".into())
                })?;
            let ciphertext = encrypt_secret(paths, plaintext)?;
            Ok(json!({ "ciphertext": ciphertext }))
        }
        "crypto.decrypt" => {
            verify_plugin_permission(paths, plugin_id, "crypto")?;
            let ciphertext = payload
                .get("ciphertext")
                .and_then(|v| v.as_str())
                .ok_or_else(|| {
                    LukitError::InvalidPluginAction("crypto.decrypt 缺少字符串参数 ciphertext".into())
                })?;
            let plaintext = decrypt_secret(paths, ciphertext)?;
            Ok(json!({ "plaintext": plaintext }))
        }
        // 无状态跨平台哈希/校验和（不访问宿主主密钥，不依赖 WebView Secure Context）
        "crypto.hash" => {
            load_enabled_manifest(paths, plugin_id)?;
            let algorithm = payload
                .get("algorithm")
                .and_then(|v| v.as_str())
                .ok_or_else(|| {
                    LukitError::InvalidPluginAction("crypto.hash 缺少字符串参数 algorithm".into())
                })?;
            let data = payload
                .get("data")
                .and_then(|v| v.as_str())
                .ok_or_else(|| {
                    LukitError::InvalidPluginAction("crypto.hash 缺少字符串参数 data".into())
                })?;
            let input_encoding = payload
                .get("inputEncoding")
                .and_then(|v| v.as_str())
                .unwrap_or("utf8");
            let output_encoding = payload
                .get("outputEncoding")
                .and_then(|v| v.as_str())
                .unwrap_or("hex");
            let input_bytes = super::codec_crypto::decode_input_bytes(data, input_encoding)?;
            let (norm_algo, digest_bytes) =
                super::codec_crypto::compute_hash(algorithm, &input_bytes)?;
            let (norm_out, digest) =
                super::codec_crypto::encode_output_bytes(&digest_bytes, output_encoding)?;
            Ok(json!({
                "digest": digest,
                "algorithm": norm_algo,
                "outputEncoding": norm_out,
                "byteLength": digest_bytes.len(),
            }))
        }
        // 无状态跨平台 HMAC（不访问宿主主密钥，不依赖 WebView Secure Context）
        "crypto.hmac" => {
            load_enabled_manifest(paths, plugin_id)?;
            let algorithm = payload
                .get("algorithm")
                .and_then(|v| v.as_str())
                .ok_or_else(|| {
                    LukitError::InvalidPluginAction("crypto.hmac 缺少字符串参数 algorithm".into())
                })?;
            let data = payload
                .get("data")
                .and_then(|v| v.as_str())
                .ok_or_else(|| {
                    LukitError::InvalidPluginAction("crypto.hmac 缺少字符串参数 data".into())
                })?;
            let key = payload
                .get("key")
                .and_then(|v| v.as_str())
                .ok_or_else(|| {
                    LukitError::InvalidPluginAction("crypto.hmac 缺少字符串参数 key".into())
                })?;
            let input_encoding = payload
                .get("inputEncoding")
                .and_then(|v| v.as_str())
                .unwrap_or("utf8");
            let key_encoding = payload
                .get("keyEncoding")
                .and_then(|v| v.as_str())
                .unwrap_or("utf8");
            let output_encoding = payload
                .get("outputEncoding")
                .and_then(|v| v.as_str())
                .unwrap_or("hex");
            let input_bytes = super::codec_crypto::decode_input_bytes(data, input_encoding)?;
            let key_bytes = super::codec_crypto::decode_input_bytes(key, key_encoding)?;
            let (norm_algo, mac_bytes) =
                super::codec_crypto::compute_hmac(algorithm, &key_bytes, &input_bytes)?;
            let (norm_out, mac) =
                super::codec_crypto::encode_output_bytes(&mac_bytes, output_encoding)?;
            Ok(json!({
                "mac": mac,
                "algorithm": norm_algo,
                "outputEncoding": norm_out,
                "byteLength": mac_bytes.len(),
            }))
        }
        // 跨平台通用压缩原语（不依赖 WebView CompressionStream 支持）
        "codec.compress" => {
            load_enabled_manifest(paths, plugin_id)?;
            let algorithm = payload
                .get("algorithm")
                .and_then(|v| v.as_str())
                .unwrap_or("gzip");
            let data = payload
                .get("data")
                .and_then(|v| v.as_str())
                .ok_or_else(|| {
                    LukitError::InvalidPluginAction("codec.compress 缺少字符串参数 data".into())
                })?;
            let input_encoding = payload
                .get("inputEncoding")
                .and_then(|v| v.as_str())
                .unwrap_or("utf8");
            let output_encoding = payload
                .get("outputEncoding")
                .and_then(|v| v.as_str())
                .unwrap_or("base64");
            let level = payload
                .get("level")
                .and_then(|v| v.as_u64())
                .map(|v| v as u32);
            let input_bytes = super::codec_crypto::decode_input_bytes(data, input_encoding)?;
            let (norm_algo, compressed) =
                super::codec_crypto::compress_bytes(algorithm, &input_bytes, level)?;
            let (norm_out, encoded) =
                super::codec_crypto::encode_output_bytes(&compressed, output_encoding)?;
            Ok(json!({
                "data": encoded,
                "algorithm": norm_algo,
                "outputEncoding": norm_out,
                "inputBytes": input_bytes.len(),
                "outputBytes": compressed.len(),
            }))
        }
        // 跨平台通用解压原语（带 Zip Bomb 体积保护）
        "codec.decompress" => {
            load_enabled_manifest(paths, plugin_id)?;
            let algorithm = payload
                .get("algorithm")
                .and_then(|v| v.as_str())
                .unwrap_or("gzip");
            let data = payload
                .get("data")
                .and_then(|v| v.as_str())
                .ok_or_else(|| {
                    LukitError::InvalidPluginAction("codec.decompress 缺少字符串参数 data".into())
                })?;
            let input_encoding = payload
                .get("inputEncoding")
                .and_then(|v| v.as_str())
                .unwrap_or("base64");
            let output_encoding = payload
                .get("outputEncoding")
                .and_then(|v| v.as_str())
                .unwrap_or("utf8");
            let input_bytes = super::codec_crypto::decode_input_bytes(data, input_encoding)?;
            let (norm_algo, decompressed) =
                super::codec_crypto::decompress_bytes(algorithm, &input_bytes)?;
            let (norm_out, encoded) =
                super::codec_crypto::encode_output_bytes(&decompressed, output_encoding)?;
            Ok(json!({
                "data": encoded,
                "algorithm": norm_algo,
                "outputEncoding": norm_out,
                "inputBytes": input_bytes.len(),
                "outputBytes": decompressed.len(),
            }))
        }
        "shell.exec" => {
            verify_plugin_permission(paths, plugin_id, "shell.exec")?;
            let command = payload
                .get("command")
                .and_then(|v| v.as_str())
                .filter(|s| !s.trim().is_empty())
                .ok_or_else(|| {
                    LukitError::InvalidPluginAction("shell.exec 缺少参数 command".into())
                })?;
            let args: Vec<String> = payload
                .get("args")
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|v| v.as_str().map(String::from))
                        .collect()
                })
                .unwrap_or_default();
            let output = Command::new(command).args(&args).output()?;
            Ok(json!({
                "status": output.status.code(),
                "stdout": String::from_utf8_lossy(&output.stdout),
                "stderr": String::from_utf8_lossy(&output.stderr),
            }))
        }
        // 宿主隔离加密凭证管理（参考 DBX 凭证边界，仅返回脱敏摘要）
        "secrets.list" => {
            if verify_plugin_permission(paths, plugin_id, "secrets.use").is_err() {
                verify_plugin_permission(paths, plugin_id, "secrets.manage")?;
            }
            let items = secrets::list_plugin_secrets(paths, plugin_id)?;
            Ok(json!({ "items": items }))
        }
        "secrets.delete" => {
            verify_plugin_permission(paths, plugin_id, "secrets.manage")?;
            let key = payload
                .get("key")
                .and_then(|v| v.as_str())
                .ok_or_else(|| LukitError::InvalidPluginAction("secrets.delete 缺少参数 key".into()))?;
            let deleted = secrets::delete_plugin_secret(paths, plugin_id, key)?;
            Ok(json!({ "ok": true, "deleted": deleted }))
        }
        "secrets.get" => {
            verify_plugin_permission(paths, plugin_id, "secrets.read")?;
            let key = payload
                .get("key")
                .and_then(|v| v.as_str())
                .ok_or_else(|| LukitError::InvalidPluginAction("secrets.get 缺少参数 key".into()))?;
            let val = secrets::get_plugin_secret_plaintext(paths, plugin_id, key)?;
            Ok(json!({ "exists": val.is_some(), "value": val }))
        }
        // 参考 DBX Sidecar Protocol v1：单次受控 JSON-RPC 2.0 本地二进制调用
        "sidecar.invoke" => {
            let manifest = verify_plugin_permission(paths, plugin_id, "sidecar.exec")?;
            let spec = manifest.sidecar.ok_or_else(|| {
                LukitError::InvalidPluginAction("该插件未在 manifest.json 中声明 sidecar".into())
            })?;
            let method = payload
                .get("method")
                .and_then(|v| v.as_str())
                .filter(|s| !s.trim().is_empty())
                .ok_or_else(|| {
                    LukitError::InvalidPluginAction("sidecar.invoke 缺少字符串参数 method".into())
                })?;
            let params = payload.get("params").cloned().unwrap_or_else(|| json!({}));

            let bin_dir = paths.plugin_bin_dir(plugin_id);
            let canonical_bin_dir = fs::canonicalize(&bin_dir).map_err(|_| {
                LukitError::InvalidPluginAction("插件 bin 目录不存在".into())
            })?;
            let resolved_entry = spec.resolve_entry().ok_or_else(|| {
                LukitError::InvalidPluginAction(format!(
                    "当前平台（{}-{}）未配置可用的 Sidecar 入口文件",
                    std::env::consts::OS,
                    std::env::consts::ARCH
                ))
            })?;
            let entry_path = fs::canonicalize(bin_dir.join(resolved_entry)).map_err(|_| {
                LukitError::InvalidPluginAction(format!("Sidecar 可执行文件不存在：{resolved_entry}"))
            })?;
            if !entry_path.starts_with(&canonical_bin_dir) {
                return Err(LukitError::InvalidPluginAction(
                    "Sidecar 路径越界：必须位于插件 bin/ 目录内".into(),
                ));
            }

            let rpc_req = json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": method,
                "params": params,
            });
            let mut child = Command::new(&entry_path)
                .current_dir(&canonical_bin_dir)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()?;

            if let Some(mut stdin) = child.stdin.take() {
                let req_bytes = serde_json::to_vec(&rpc_req)?;
                stdin.write_all(&req_bytes)?;
                stdin.write_all(b"\n")?;
            }

            let timeout_ms = spec.timeout_ms.unwrap_or(15_000).clamp(1_000, 60_000);
            let start = std::time::Instant::now();
            let status = loop {
                if let Some(s) = child.try_wait()? {
                    break s;
                }
                if start.elapsed() > Duration::from_millis(timeout_ms) {
                    let _ = child.kill();
                    return Err(LukitError::InvalidPluginAction(format!(
                        "Sidecar 调用超时（>{timeout_ms} ms）"
                    )));
                }
                std::thread::sleep(Duration::from_millis(20));
            };

            let mut stdout_buf = Vec::new();
            if let Some(mut out) = child.stdout.take() {
                out.by_ref().take(4 * 1024 * 1024).read_to_end(&mut stdout_buf)?;
            }
            let mut stderr_buf = Vec::new();
            if let Some(mut err) = child.stderr.take() {
                err.by_ref().take(256 * 1024).read_to_end(&mut stderr_buf)?;
            }

            if !status.success() {
                let err_msg = String::from_utf8_lossy(&stderr_buf).trim().to_string();
                return Err(LukitError::InvalidPluginAction(format!(
                    "Sidecar 退出异常（code {:?}）：{}",
                    status.code(),
                    err_msg
                )));
            }

            let parsed: Value = serde_json::from_slice(&stdout_buf).map_err(|e| {
                LukitError::InvalidPluginAction(format!("Sidecar 返回非合法 JSON-RPC 响应：{e}"))
            })?;
            if let Some(rpc_err) = parsed.get("error") {
                return Err(LukitError::InvalidPluginAction(format!(
                    "Sidecar RPC 错误：{rpc_err}"
                )));
            }
            Ok(parsed.get("result").cloned().unwrap_or(parsed))
        }
        other => Err(LukitError::InvalidPluginAction(other.to_string())),
    }
}
