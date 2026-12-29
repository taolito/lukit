use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::error::{LukitError, LukitResult};
use crate::paths::LukitPaths;
use super::file_dialog::write_bytes_atomic;

const MAX_SAVE_TARGETS: usize = 32;
const SAVE_TARGET_TTL: Duration = Duration::from_secs(600);

#[derive(Debug, Clone)]
struct AuthorizedSaveTarget {
    plugin_id: String,
    path: PathBuf,
    created_at: Instant,
}

static SAVE_TARGET_STORE: OnceLock<Mutex<HashMap<String, AuthorizedSaveTarget>>> = OnceLock::new();
static SAVE_TARGET_SEQ: AtomicU64 = AtomicU64::new(1);

fn save_target_store() -> &'static Mutex<HashMap<String, AuthorizedSaveTarget>> {
    SAVE_TARGET_STORE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// 为通过系统保存弹窗选中的目标文件路径签发一次性插件隔离凭证（10 分钟有效），
/// 支持插件先 0ms 弹出保存框、并行编码完成后再安全原子落盘。
pub(in crate::plugin::gateway) fn register_save_target(plugin_id: &str, path: PathBuf) -> String {
    let seq = SAVE_TARGET_SEQ.fetch_add(1, Ordering::Relaxed);
    let token = format!("st{seq}");
    let now = Instant::now();
    if let Ok(mut guard) = save_target_store().lock() {
        guard.retain(|_, v| now.duration_since(v.created_at) < SAVE_TARGET_TTL);
        if guard.len() >= MAX_SAVE_TARGETS {
            if let Some(oldest_key) = guard
                .iter()
                .min_by_key(|(_, v)| v.created_at)
                .map(|(k, _)| k.clone())
            {
                guard.remove(&oldest_key);
            }
        }
        guard.insert(
            token.clone(),
            AuthorizedSaveTarget {
                plugin_id: plugin_id.to_string(),
                path,
                created_at: now,
            },
        );
    }
    token
}

/// 校验并消费归属于指定插件的保存目标凭证（默认一次性消费；传 keep_token=true 时可复用至 TTL 过期）
pub(in crate::plugin::gateway) fn take_save_target(
    plugin_id: &str,
    token: &str,
    keep_token: bool,
) -> LukitResult<PathBuf> {
    let clean = token.trim();
    if clean.is_empty() {
        return Err(LukitError::InvalidPluginAction("缺少有效的 saveToken".into()));
    }
    let now = Instant::now();
    let mut guard = save_target_store()
        .lock()
        .map_err(|_| LukitError::StateLock)?;
    guard.retain(|_, v| now.duration_since(v.created_at) < SAVE_TARGET_TTL);
    let matches_owner = guard
        .get(clean)
        .map(|entry| entry.plugin_id == plugin_id)
        .unwrap_or(false);
    if !matches_owner {
        return Err(LukitError::PermissionDenied {
            plugin_id: plugin_id.to_string(),
            permission: "dialog.saveFile(invalid or expired saveToken)".to_string(),
        });
    }
    if keep_token {
        Ok(guard.get(clean).unwrap().path.clone())
    } else {
        Ok(guard.remove(clean).unwrap().path)
    }
}

/// 清理指定插件名下全部尚未消费的保存路径令牌（插件停用/卸载/强杀时调用）
pub fn clear_plugin_save_targets(plugin_id: &str) {
    let pid = plugin_id.trim();
    if let Some(store) = SAVE_TARGET_STORE.get() {
        if let Ok(mut guard) = store.lock() {
            guard.retain(|_, v| v.plugin_id != pid);
        }
    }
}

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
    let mut items: Vec<AuthorizedDirEntry> = serde_json::from_str(&raw).unwrap_or_default();
    for item in &mut items {
        item.path = super::file_ops::strip_windows_verbatim_prefix(Path::new(&item.path));
    }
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
    let path_str = super::file_ops::strip_windows_verbatim_prefix(&canonical);
    let name = canonical
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(&path_str)
        .to_string();
    let mut items = list_authorized_dirs(paths, plugin_id)?;
    if let Some(existing) = items.iter().find(|i| i.path == path_str) {
        let _ = crate::plugin::gateway::media_scope::grant_dir(plugin_id, &canonical);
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
    let _ = crate::plugin::gateway::media_scope::grant_dir(plugin_id, &canonical);
    Ok(entry)
}

pub(in crate::plugin::gateway) fn revoke_authorized_dir(
    paths: &LukitPaths,
    plugin_id: &str,
    dir_id: &str,
) -> LukitResult<bool> {
    let mut items = list_authorized_dirs(paths, plugin_id)?;
    let removed_paths: Vec<String> = items
        .iter()
        .filter(|i| i.dir_id == dir_id)
        .map(|i| i.path.clone())
        .collect();
    let before = items.len();
    items.retain(|i| i.dir_id != dir_id);
    let removed = items.len() < before;
    if removed {
        save_authorized_dirs(paths, plugin_id, &items)?;
        for p in removed_paths {
            crate::plugin::gateway::media_scope::revoke_dir(plugin_id, Path::new(&p));
        }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn save_target_token_enforces_plugin_isolation_and_single_use() {
        let token = register_save_target("plugin-a", PathBuf::from("/tmp/example_out.png"));
        assert!(take_save_target("plugin-b", &token, false).is_err());
        let p = take_save_target("plugin-a", &token, false).expect("owner can consume token");
        assert_eq!(p, PathBuf::from("/tmp/example_out.png"));
        // 消费后不可再次使用
        assert!(take_save_target("plugin-a", &token, false).is_err());

        // 插件回收时应立即清空名下未消费令牌，不影响其他插件
        let tok_a = register_save_target("plugin-a", PathBuf::from("/tmp/a.png"));
        let tok_b = register_save_target("plugin-b", PathBuf::from("/tmp/b.png"));
        clear_plugin_save_targets("plugin-a");
        assert!(take_save_target("plugin-a", &tok_a, false).is_err());
        assert!(take_save_target("plugin-b", &tok_b, false).is_ok());
    }
}
