use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::error::{LukitError, LukitResult};
use crate::paths::LukitPaths;
use super::file_dialog::write_bytes_atomic;

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(in crate::plugin::gateway) struct AuthorizedDirEntry {
    pub dir_id: String,
    pub path: String,
    pub name: String,
    pub created_at: u64,
}

fn authorized_dirs_file(paths: &LukitPaths, plugin_id: &str) -> PathBuf {
    paths.plugin_dir(plugin_id).join("authorized-dirs.json")
}

pub(in crate::plugin::gateway) fn list_authorized_dirs(
    paths: &LukitPaths,
    plugin_id: &str,
) -> LukitResult<Vec<AuthorizedDirEntry>> {
    let f = authorized_dirs_file(paths, plugin_id);
    if !f.exists() {
        return Ok(Vec::new());
    }
    let raw = fs::read_to_string(&f)?;
    let items: Vec<AuthorizedDirEntry> = serde_json::from_str(&raw).unwrap_or_default();
    Ok(items)
}

fn save_authorized_dirs(
    paths: &LukitPaths,
    plugin_id: &str,
    items: &[AuthorizedDirEntry],
) -> LukitResult<()> {
    let f = authorized_dirs_file(paths, plugin_id);
    let bytes = serde_json::to_vec_pretty(items)?;
    write_bytes_atomic(&f, &bytes)
}

pub(in crate::plugin::gateway) fn register_authorized_dir(
    paths: &LukitPaths,
    plugin_id: &str,
    dir: &Path,
) -> LukitResult<AuthorizedDirEntry> {
    let canonical = fs::canonicalize(dir).map_err(|e| {
        LukitError::InvalidPluginAction(format!("授权目录无效或不存在：{e}"))
    })?;
    if !canonical.is_dir() {
        return Err(LukitError::InvalidPluginAction("所选路径不是有效文件夹".into()));
    }
    let path_str = canonical.to_string_lossy().to_string();
    let name = canonical
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(&path_str)
        .to_string();
    let mut items = list_authorized_dirs(paths, plugin_id)?;
    if let Some(existing) = items.iter().find(|i| i.path == path_str) {
        return Ok(existing.clone());
    }
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    let entry = AuthorizedDirEntry {
        dir_id: format!("d{ts}"),
        path: path_str,
        name,
        created_at: ts,
    };
    items.push(entry.clone());
    if items.len() > 16 {
        let excess = items.len() - 16;
        items.drain(0..excess);
    }
    save_authorized_dirs(paths, plugin_id, &items)?;
    Ok(entry)
}

pub(in crate::plugin::gateway) fn revoke_authorized_dir(
    paths: &LukitPaths,
    plugin_id: &str,
    dir_id: &str,
) -> LukitResult<bool> {
    let mut items = list_authorized_dirs(paths, plugin_id)?;
    let before = items.len();
    items.retain(|i| i.dir_id != dir_id);
    let removed = items.len() < before;
    if removed {
        save_authorized_dirs(paths, plugin_id, &items)?;
    }
    Ok(removed)
}

fn sanitize_single_file_name(raw: &str) -> LukitResult<String> {
    let name = raw.trim();
    if name.is_empty()
        || name.len() > 200
        || name == "."
        || name == ".."
        || name.contains('/')
        || name.contains('\\')
        || name.contains("..")
        || name.chars().any(|c| c.is_control() || matches!(c, '<' | '>' | ':' | '"' | '|' | '?' | '*'))
    {
        return Err(LukitError::InvalidPluginAction(
            "文件名不合法：必须是单个安全文件名且不含路径分隔符".into(),
        ));
    }
    Ok(name.to_string())
}

pub(in crate::plugin::gateway) fn write_file_in_authorized_dir(
    paths: &LukitPaths,
    plugin_id: &str,
    dir_id: &str,
    raw_file_name: &str,
    bytes: &[u8],
    overwrite: bool,
) -> LukitResult<(PathBuf, String, usize)> {
    const MAX_WRITE_BYTES: usize = 50 * 1024 * 1024;
    if bytes.len() > MAX_WRITE_BYTES {
        return Err(LukitError::InvalidPluginAction(
            "单次写入文件超过 50 MB 上限".into(),
        ));
    }
    let items = list_authorized_dirs(paths, plugin_id)?;
    let entry = items
        .into_iter()
        .find(|i| i.dir_id == dir_id)
        .ok_or_else(|| {
            LukitError::PermissionDenied {
                plugin_id: plugin_id.to_string(),
                permission: format!("fs.writeAuthorizedFile(unregistered dirId: {dir_id})"),
            }
        })?;
    let dir_path = fs::canonicalize(&entry.path).map_err(|_| {
        LukitError::InvalidPluginAction("已授权的保存目录已失效，请重新选择".into())
    })?;
    if !dir_path.is_dir() {
        return Err(LukitError::InvalidPluginAction("已授权路径不是文件夹".into()));
    }

    let safe_name = sanitize_single_file_name(raw_file_name)?;
    let mut final_name = safe_name.clone();
    let mut target = dir_path.join(&final_name);
    if !overwrite && target.exists() {
        let stem = Path::new(&safe_name)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("file");
        let ext = Path::new(&safe_name)
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| format!(".{e}"))
            .unwrap_or_default();
        for idx in 1..=999 {
            let candidate_name = format!("{stem}_{idx}{ext}");
            let candidate = dir_path.join(&candidate_name);
            if !candidate.exists() {
                final_name = candidate_name;
                target = candidate;
                break;
            }
        }
    }
    write_bytes_atomic(&target, bytes)?;
    Ok((target, final_name, bytes.len()))
}

