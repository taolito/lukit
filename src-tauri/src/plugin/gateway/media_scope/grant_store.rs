use std::collections::{HashMap, HashSet, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

use ring::rand::{SecureRandom, SystemRandom};

use crate::error::{LukitError, LukitResult};

const MAX_GRANTED_DIRS_PER_PLUGIN: usize = 64;
const MAX_GRANTED_FILES_PER_PLUGIN: usize = 512;

#[derive(Default)]
pub(super) struct PluginMediaScope {
    token: String,
    /// FIFO/LRU 队列：达上限时优先淘汰最久未授权/访问的目录，并联动撤销子文件与目录监听
    dirs: VecDeque<PathBuf>,
    files: HashSet<PathBuf>,
}

fn record_dir_lru(scope: &mut PluginMediaScope, dir: PathBuf) -> Option<PathBuf> {
    if let Some(pos) = scope.dirs.iter().position(|d| d == &dir) {
        if let Some(existing) = scope.dirs.remove(pos) {
            scope.dirs.push_back(existing);
        }
        return None;
    }
    let evicted = if scope.dirs.len() >= MAX_GRANTED_DIRS_PER_PLUGIN {
        scope.dirs.pop_front()
    } else {
        None
    };
    if let Some(ref old) = evicted {
        scope.files.retain(|f| !f.starts_with(old));
    }
    scope.dirs.push_back(dir);
    evicted
}

static MEDIA_SCOPES: OnceLock<Mutex<HashMap<String, PluginMediaScope>>> = OnceLock::new();

pub(super) fn media_scopes() -> &'static Mutex<HashMap<String, PluginMediaScope>> {
    MEDIA_SCOPES.get_or_init(|| Mutex::new(HashMap::new()))
}


fn generate_session_token() -> String {
    let mut bytes = [0u8; 16];
    let rng = SystemRandom::new();
    if rng.fill(&mut bytes).is_err() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        return format!("{nanos:x}");
    }
    hex::encode(bytes)
}

pub(super) fn ensure_scope_token(scope: &mut PluginMediaScope) -> String {
    if scope.token.is_empty() {
        scope.token = generate_session_token();
    }
    scope.token.clone()
}

/// 为指定插件授予某个文件及其同级父目录的只读访问作用域（返回会话 token）
pub fn grant_file_with_sibling_dir(plugin_id: &str, file_path: &Path) -> LukitResult<String> {
    let pid = plugin_id.trim();
    if pid.is_empty() {
        return Err(LukitError::InvalidPluginAction("plugin_id 不能为空".into()));
    }
    let canonical = fs::canonicalize(file_path).map_err(|e| {
        LukitError::InvalidPluginAction(format!(
            "无法解析文件路径（{}）：{e}",
            file_path.display()
        ))
    })?;
    let (token, evicted_dir) = {
        let mut map = media_scopes().lock().map_err(|_| LukitError::StateLock)?;
        let scope = map.entry(pid.to_string()).or_default();
        let token = ensure_scope_token(scope);

        if scope.files.len() < MAX_GRANTED_FILES_PER_PLUGIN {
            scope.files.insert(canonical.clone());
        }
        let dir_target = if canonical.is_dir() {
            Some(canonical.clone())
        } else {
            canonical.parent().map(Path::to_path_buf)
        };
        let evicted = dir_target.and_then(|dir| record_dir_lru(scope, dir));
        (token, evicted)
    };
    if let Some(old) = evicted_dir {
        super::dir_watch::stop_dir_watcher(pid, Some(&old.to_string_lossy()));
    }
    Ok(token)
}

/// 为指定插件授予单个目录的只读作用域
pub fn grant_dir(plugin_id: &str, dir_path: &Path) -> LukitResult<(PathBuf, String)> {
    let pid = plugin_id.trim();
    if pid.is_empty() {
        return Err(LukitError::InvalidPluginAction("plugin_id 不能为空".into()));
    }
    let canonical = fs::canonicalize(dir_path).map_err(|e| {
        LukitError::InvalidPluginAction(format!(
            "无法解析目录路径（{}）：{e}",
            dir_path.display()
        ))
    })?;
    if !canonical.is_dir() {
        return Err(LukitError::InvalidPluginAction("目标路径不是目录".into()));
    }
    let (token, evicted_dir) = {
        let mut map = media_scopes().lock().map_err(|_| LukitError::StateLock)?;
        let scope = map.entry(pid.to_string()).or_default();
        let token = ensure_scope_token(scope);
        let evicted = record_dir_lru(scope, canonical.clone());
        (token, evicted)
    };
    if let Some(old) = evicted_dir {
        super::dir_watch::stop_dir_watcher(pid, Some(&old.to_string_lossy()));
    }
    Ok((canonical, token))
}

/// 获取指定插件当前会话 token（不存在时返回 None）
pub fn get_session_token(plugin_id: &str) -> Option<String> {
    media_scopes()
        .lock()
        .ok()
        .and_then(|m| m.get(plugin_id.trim()).map(|s| s.token.clone()))
        .filter(|t| !t.is_empty())
}

/// 校验某个路径是否在插件已授权的媒体目录或文件作用域内（canonicalize 防目录穿越）
pub fn verify_path_authorized(plugin_id: &str, raw_path: &str) -> LukitResult<PathBuf> {
    let pid = plugin_id.trim();
    let trimmed = raw_path.trim();
    if trimmed.is_empty() {
        return Err(LukitError::InvalidPluginAction("路径不能为空".into()));
    }
    let canonical = fs::canonicalize(Path::new(trimmed))
        .map_err(|e| LukitError::InvalidPluginAction(format!("文件或目录不存在：{e}")))?;

    let map = media_scopes().lock().map_err(|_| LukitError::StateLock)?;
    let Some(scope) = map.get(pid) else {
        return Err(LukitError::InvalidPluginAction(
            "未授权访问该本地路径（会话作用域为空）".into(),
        ));
    };
    if scope.files.contains(&canonical) {
        return Ok(canonical);
    }
    if scope.dirs.iter().any(|dir| canonical.starts_with(dir)) {
        return Ok(canonical);
    }
    Err(LukitError::InvalidPluginAction(
        "未授权访问该本地路径（超出已授权目录范围）".into(),
    ))
}

/// 清理插件的媒体作用域与活跃目录监听器（插件卸载/禁用时调用）
pub fn clear_plugin_media_scope(plugin_id: &str) {
    let pid = plugin_id.trim();
    if let Ok(mut map) = media_scopes().lock() {
        map.remove(pid);
    }
    super::dir_watch::stop_dir_watcher(pid, None);
    super::protocol::clear_thumb_cache_for_plugin(pid);
    crate::plugin::gateway::system_io::clear_ui_snapshot(pid);
}


/// 撤销指定目录的会话级授权，同时移除其下文件授权并停止对应目录监听器
pub fn revoke_dir(plugin_id: &str, dir_path: &Path) {
    let pid = plugin_id.trim();
    let canonical = fs::canonicalize(dir_path).unwrap_or_else(|_| dir_path.to_path_buf());
    if let Ok(mut map) = media_scopes().lock() {
        if let Some(scope) = map.get_mut(pid) {
            scope.dirs.retain(|d| d != &canonical);
            scope.files.retain(|f| !f.starts_with(&canonical));
        }
    }
    super::dir_watch::stop_dir_watcher(pid, Some(&canonical.to_string_lossy()));
}
