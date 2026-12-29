use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::UNIX_EPOCH;

use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use base64::Engine;
use serde_json::{json, Value};

use crate::error::{LukitError, LukitResult};

pub const DEFAULT_MAX_ATTACHMENT_READ_BYTES: u64 = 20 * 1024 * 1024;
pub const HARD_MAX_ATTACHMENT_READ_BYTES: u64 = 50 * 1024 * 1024;
const MAX_GRANTED_FILES_PER_PLUGIN: usize = 256;

#[derive(Debug, Clone)]
struct GrantedAttachmentFile {
    raw_path: String,
    canonical_path: PathBuf,
}

static PLUGIN_ATTACHMENT_GRANTS: OnceLock<Mutex<HashMap<String, Vec<GrantedAttachmentFile>>>> =
    OnceLock::new();

fn grants_map() -> &'static Mutex<HashMap<String, Vec<GrantedAttachmentFile>>> {
    PLUGIN_ATTACHMENT_GRANTS.get_or_init(|| Mutex::new(HashMap::new()))
}

/// 由主宿主窗口同步当前会话授权给指定插件的附件文件路径白名单
pub fn set_plugin_attachment_scope(plugin_id: &str, raw_paths: &[String]) {
    let pid = plugin_id.trim();
    if pid.is_empty() {
        return;
    }

    let mut granted = Vec::new();
    let mut seen = HashSet::new();

    for raw in raw_paths {
        if granted.len() >= MAX_GRANTED_FILES_PER_PLUGIN {
            break;
        }
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Ok(canonical) = fs::canonicalize(Path::new(trimmed)) else {
            continue;
        };
        if !seen.insert(canonical.clone()) {
            continue;
        }
        granted.push(GrantedAttachmentFile {
            raw_path: trimmed.to_string(),
            canonical_path: canonical,
        });
    }

    if let Ok(mut map) = grants_map().lock() {
        if granted.is_empty() {
            map.remove(pid);
        } else {
            map.insert(pid.to_string(), granted);
        }
    }
}

/// 清除指定插件的会话附件文件授权白名单
pub fn clear_plugin_attachment_scope(plugin_id: &str) {
    let pid = plugin_id.trim();
    if pid.is_empty() {
        return;
    }
    if let Ok(mut map) = grants_map().lock() {
        map.remove(pid);
    }
}

/// 校验某个文件路径是否在指定插件当前的会话附件白名单内
pub fn verify_path_in_attachment_scope(plugin_id: &str, raw_path: &str) -> Option<PathBuf> {
    let canonical = fs::canonicalize(Path::new(raw_path.trim())).ok()?;
    let map = grants_map().lock().ok()?;
    let list = map.get(plugin_id.trim())?;
    list.iter()
        .find(|entry| entry.canonical_path == canonical)
        .map(|entry| entry.canonical_path.clone())
}

/// 根据文件扩展名推断通用 MIME 类型
pub fn infer_mime_from_ext(ext: &str) -> &'static str {
    match ext.trim().trim_start_matches('.').to_ascii_lowercase().as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "gif" => "image/gif",
        "bmp" => "image/bmp",
        "svg" => "image/svg+xml",
        "ico" => "image/x-icon",
        "avif" => "image/avif",
        "tif" | "tiff" => "image/tiff",
        "pdf" => "application/pdf",
        "txt" | "log" | "ini" | "env" | "conf" => "text/plain",
        "md" | "markdown" => "text/markdown",
        "json" => "application/json",
        "csv" => "text/csv",
        "tsv" => "text/tab-separated-values",
        "xml" => "application/xml",
        "yaml" | "yml" => "application/yaml",
        "toml" => "application/toml",
        "html" | "htm" => "text/html",
        "css" => "text/css",
        "js" | "mjs" | "cjs" => "text/javascript",
        "ts" | "tsx" => "text/typescript",
        "jsx" => "text/jsx",
        "mp3" => "audio/mpeg",
        "wav" => "audio/wav",
        "ogg" => "audio/ogg",
        "flac" => "audio/flac",
        "m4a" => "audio/mp4",
        "mp4" => "video/mp4",
        "webm" => "video/webm",
        "mov" => "video/quicktime",
        "zip" => "application/zip",
        "gz" => "application/gzip",
        "tar" => "application/x-tar",
        "7z" => "application/x-7z-compressed",
        "rar" => "application/vnd.rar",
        _ => "application/octet-stream",
    }
}

fn snapshot_file_meta(index: usize, entry: &GrantedAttachmentFile) -> Value {
    let path = &entry.canonical_path;
    let name = Path::new(&entry.raw_path)
        .file_name()
        .or_else(|| path.file_name())
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    let ext = Path::new(&entry.raw_path)
        .extension()
        .or_else(|| path.extension())
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    let mime = infer_mime_from_ext(&ext);
    let meta = fs::metadata(path).ok();
    let is_dir = meta.as_ref().map(|m| m.is_dir()).unwrap_or(false);
    let size = meta.as_ref().map(|m| if m.is_dir() { 0 } else { m.len() }).unwrap_or(0);
    let modified_at_ms = meta
        .as_ref()
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as u64);

    json!({
        "index": index,
        "path": entry.raw_path,
        "name": name,
        "ext": ext,
        "mime": if is_dir { "inode/directory" } else { mime },
        "size": size,
        "isDir": is_dir,
        "modifiedAtMs": modified_at_ms,
    })
}

fn resolve_granted_entry(plugin_id: &str, payload: &Value) -> LukitResult<(usize, GrantedAttachmentFile)> {
    let list = grants_map()
        .lock()
        .map_err(|_| LukitError::StateLock)?
        .get(plugin_id)
        .cloned()
        .unwrap_or_default();

    if list.is_empty() {
        return Err(LukitError::PermissionDenied {
            plugin_id: plugin_id.to_string(),
            permission: "attachment.scope(empty)".to_string(),
        });
    }

    if let Some(raw_req) = payload
        .get("path")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        if let Some((idx, found)) = list
            .iter()
            .enumerate()
            .find(|(_, item)| item.raw_path == raw_req)
        {
            return Ok((idx, found.clone()));
        }
        if let Ok(req_canonical) = fs::canonicalize(Path::new(raw_req)) {
            if let Some((idx, found)) = list
                .iter()
                .enumerate()
                .find(|(_, item)| item.canonical_path == req_canonical)
            {
                return Ok((idx, found.clone()));
            }
        }
        return Err(LukitError::PermissionDenied {
            plugin_id: plugin_id.to_string(),
            permission: format!("attachment.readFile(unauthorized path: {raw_req})"),
        });
    }

    let index = payload
        .get("index")
        .and_then(|v| v.as_u64())
        .unwrap_or(0) as usize;
    list.get(index).cloned().map(|item| (index, item)).ok_or_else(|| {
        LukitError::InvalidPluginAction(format!(
            "附件索引越界：index={index}，当前会话共 {} 个已授权附件",
            list.len()
        ))
    })
}

/// 列出当前会话授权给该插件的全部附件文件元信息
pub fn handle_attachment_list_files(plugin_id: &str) -> LukitResult<Value> {
    let list = grants_map()
        .lock()
        .map_err(|_| LukitError::StateLock)?
        .get(plugin_id)
        .cloned()
        .unwrap_or_default();

    let files: Vec<Value> = list
        .iter()
        .enumerate()
        .map(|(idx, entry)| snapshot_file_meta(idx, entry))
        .collect();
    let count = files.len();

    Ok(json!({
        "files": files,
        "count": count,
    }))
}

/// 查询当前会话内某个已授权附件的详细元信息
pub fn handle_attachment_stat(plugin_id: &str, payload: &Value) -> LukitResult<Value> {
    let (idx, entry) = resolve_granted_entry(plugin_id, payload)?;
    Ok(snapshot_file_meta(idx, &entry))
}

/// 在会话白名单范围内受控读取附件文件内容（支持 base64 / dataUrl / text 与可选分片读取）
pub fn handle_attachment_read_file(plugin_id: &str, payload: &Value) -> LukitResult<Value> {
    let (idx, entry) = resolve_granted_entry(plugin_id, payload)?;
    let meta = fs::metadata(&entry.canonical_path)?;
    if !meta.is_file() {
        return Err(LukitError::InvalidPluginAction(format!(
            "附件不是可读取的普通文件：{}",
            entry.raw_path
        )));
    }

    let total_size = meta.len();
    let max_bytes = payload
        .get("maxBytes")
        .and_then(|v| v.as_u64())
        .unwrap_or(DEFAULT_MAX_ATTACHMENT_READ_BYTES)
        .clamp(1, HARD_MAX_ATTACHMENT_READ_BYTES);
    let offset = payload.get("offset").and_then(|v| v.as_u64()).unwrap_or(0);
    let requested_len = payload.get("length").and_then(|v| v.as_u64());

    let read_as = payload
        .get("readAs")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("base64");
    if !matches!(read_as, "base64" | "dataUrl" | "text") {
        return Err(LukitError::InvalidPluginAction(format!(
            "不支持的 attachment.readFile 读取模式：{read_as}（支持 base64 / dataUrl / text）"
        )));
    }

    let remaining = total_size.saturating_sub(offset);
    let to_read = match requested_len {
        Some(len) => remaining.min(len),
        None => remaining,
    };

    if to_read > max_bytes {
        return Err(LukitError::InvalidPluginAction(format!(
            "附件读取大小（{to_read} 字节）超出限制（最大 {max_bytes} 字节），可使用 offset/length 分片读取"
        )));
    }

    let mut buf = vec![0u8; to_read as usize];
    let bytes_read = if to_read > 0 {
        let mut file = File::open(&entry.canonical_path)?;
        if offset > 0 {
            file.seek(SeekFrom::Start(offset))?;
        }
        let mut total_read = 0usize;
        while total_read < buf.len() {
            let n = file.read(&mut buf[total_read..])?;
            if n == 0 {
                break;
            }
            total_read += n;
        }
        buf.truncate(total_read);
        total_read as u64
    } else {
        0
    };

    let eof = offset.saturating_add(bytes_read) >= total_size;
    let mut info = snapshot_file_meta(idx, &entry);
    let mime = info
        .get("mime")
        .and_then(|v| v.as_str())
        .unwrap_or("application/octet-stream")
        .to_string();

    if let Some(obj) = info.as_object_mut() {
        obj.insert("offset".to_string(), json!(offset));
        obj.insert("bytesRead".to_string(), json!(bytes_read));
        obj.insert("eof".to_string(), json!(eof));
        match read_as {
            "text" => {
                obj.insert(
                    "text".to_string(),
                    Value::String(String::from_utf8_lossy(&buf).to_string()),
                );
            }
            "dataUrl" => {
                let b64 = BASE64_STANDARD.encode(&buf);
                obj.insert(
                    "dataUrl".to_string(),
                    Value::String(format!("data:{mime};base64,{b64}")),
                );
                obj.insert("base64".to_string(), Value::String(b64));
            }
            _ => {
                let b64 = BASE64_STANDARD.encode(&buf);
                obj.insert("base64".to_string(), Value::String(b64));
            }
        }
    }

    Ok(info)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn make_temp_file(name: &str, bytes: &[u8]) -> PathBuf {
        let ts = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("lukit_att_test_{ts}"));
        fs::create_dir_all(&dir).unwrap();
        let file_path = dir.join(name);
        fs::write(&file_path, bytes).unwrap();
        file_path
    }

    #[test]
    fn test_attachment_scope_whitelist_and_range_read() {
        let allowed = make_temp_file("qr.png", b"hello-lukit-attachment");
        let forbidden = make_temp_file("secret.txt", b"do-not-read");
        let pid = "test-att-plugin";

        set_plugin_attachment_scope(pid, &[allowed.to_string_lossy().to_string()]);

        // 允许按默认 index=0 读取 text / base64 / dataUrl
        let text_res = handle_attachment_read_file(pid, &json!({ "readAs": "text" })).unwrap();
        assert_eq!(text_res["text"], "hello-lukit-attachment");
        assert_eq!(text_res["mime"], "image/png");
        assert_eq!(text_res["eof"], true);

        // 支持分片读取
        let chunk = handle_attachment_read_file(
            pid,
            &json!({ "readAs": "text", "offset": 6, "length": 5 }),
        )
        .unwrap();
        assert_eq!(chunk["text"], "lukit");
        assert_eq!(chunk["bytesRead"], 5);
        assert_eq!(chunk["eof"], false);

        // 拒绝白名单之外的路径
        let denied = handle_attachment_read_file(
            pid,
            &json!({ "path": forbidden.to_string_lossy().to_string(), "readAs": "text" }),
        );
        assert!(denied.is_err());

        // 清空作用域后拒绝读取
        clear_plugin_attachment_scope(pid);
        assert!(handle_attachment_read_file(pid, &json!({ "readAs": "text" })).is_err());

        let _ = fs::remove_dir_all(allowed.parent().unwrap());
        let _ = fs::remove_dir_all(forbidden.parent().unwrap());
    }
}
