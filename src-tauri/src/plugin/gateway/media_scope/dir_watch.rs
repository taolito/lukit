use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, UNIX_EPOCH};

use serde::Serialize;
use serde_json::json;
use tauri::{AppHandle, Manager};

use crate::error::{LukitError, LukitResult};

use crate::plugin::gateway::attachment::infer_mime_from_ext;
use super::grant_store::{get_session_token, verify_path_authorized};
use super::protocol::{build_media_file_url, build_media_thumb_url};

pub const EVENT_FS_DIR_CHANGED: &str = "lukit://fs-dir-changed";
const MAX_LIST_DIR_ENTRIES: usize = 10_000;
const MAX_WATCHERS_PER_PLUGIN: usize = 8;

#[cfg(target_os = "windows")]
struct WinEventHandle(isize);

#[cfg(target_os = "windows")]
impl WinEventHandle {
    fn new_manual_reset() -> Option<Self> {
        use windows_sys::Win32::System::Threading::CreateEventW;
        let h = unsafe { CreateEventW(std::ptr::null(), 1, 0, std::ptr::null()) };
        if h.is_null() {
            None
        } else {
            Some(Self(h as isize))
        }
    }

    fn raw(&self) -> windows_sys::Win32::Foundation::HANDLE {
        self.0 as windows_sys::Win32::Foundation::HANDLE
    }

    fn signal(&self) {
        use windows_sys::Win32::System::Threading::SetEvent;
        unsafe {
            let _ = SetEvent(self.raw());
        }
    }
}

#[cfg(target_os = "windows")]
impl Drop for WinEventHandle {
    fn drop(&mut self) {
        use windows_sys::Win32::Foundation::CloseHandle;
        if self.0 != 0 {
            unsafe {
                let _ = CloseHandle(self.raw());
            }
        }
    }
}

struct DirWatcherHandle {
    stop_flag: Arc<AtomicBool>,
    #[cfg(target_os = "windows")]
    stop_event: Option<Arc<WinEventHandle>>,
}

impl DirWatcherHandle {
    fn stop(&self) {
        self.stop_flag.store(true, Ordering::Release);
        #[cfg(target_os = "windows")]
        if let Some(ref ev) = self.stop_event {
            ev.signal();
        }
    }
}

static ACTIVE_DIR_WATCHERS: OnceLock<Mutex<HashMap<String, DirWatcherHandle>>> = OnceLock::new();

fn dir_watchers() -> &'static Mutex<HashMap<String, DirWatcherHandle>> {
    ACTIVE_DIR_WATCHERS.get_or_init(|| Mutex::new(HashMap::new()))
}


pub fn natural_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    let mut ia = a.chars().peekable();
    let mut ib = b.chars().peekable();
    loop {
        match (ia.peek().copied(), ib.peek().copied()) {
            (None, None) => return std::cmp::Ordering::Equal,
            (None, Some(_)) => return std::cmp::Ordering::Less,
            (Some(_), None) => return std::cmp::Ordering::Greater,
            (Some(ca), Some(cb)) if ca.is_ascii_digit() && cb.is_ascii_digit() => {
                let mut sa = String::new();
                while let Some(&c) = ia.peek() {
                    if c.is_ascii_digit() {
                        sa.push(c);
                        ia.next();
                    } else {
                        break;
                    }
                }
                let mut sb = String::new();
                while let Some(&c) = ib.peek() {
                    if c.is_ascii_digit() {
                        sb.push(c);
                        ib.next();
                    } else {
                        break;
                    }
                }
                let ta = sa.trim_start_matches('0');
                let tb = sb.trim_start_matches('0');
                let ord = ta.len().cmp(&tb.len()).then_with(|| ta.cmp(tb));
                if ord != std::cmp::Ordering::Equal {
                    return ord;
                }
                let len_ord = sa.len().cmp(&sb.len());
                if len_ord != std::cmp::Ordering::Equal {
                    return len_ord;
                }
            }
            (Some(ca), Some(cb)) => {
                let la = ca.to_lowercase().next().unwrap_or(ca);
                let lb = cb.to_lowercase().next().unwrap_or(cb);
                let ord = la.cmp(&lb);
                if ord != std::cmp::Ordering::Equal {
                    return ord;
                }
                ia.next();
                ib.next();
            }
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DirEntryItem {
    pub name: String,
    pub path: String,
    pub ext: String,
    pub mime: String,
    pub is_dir: bool,
    pub size: u64,
    pub modified_at_ms: u64,
    pub created_at_ms: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thumb_url: Option<String>,
}

pub fn list_dir_entries(
    plugin_id: &str,
    dir_path: &str,
    extensions: &[String],
    sort_by: &str,
    descending: bool,
    include_urls: bool,
    thumb_width: u32,
) -> LukitResult<(PathBuf, Vec<DirEntryItem>)> {
    let canonical_dir = verify_path_authorized(plugin_id, dir_path)?;
    if !canonical_dir.is_dir() {
        return Err(LukitError::InvalidPluginAction("目标路径不是目录".into()));
    }
    let ext_set: HashSet<String> = extensions
        .iter()
        .map(|e| e.trim().trim_start_matches('.').to_ascii_lowercase())
        .filter(|e| !e.is_empty())
        .collect();
    let token = if include_urls {
        get_session_token(plugin_id)
    } else {
        None
    };

    let mut items = Vec::new();
    let read_dir = fs::read_dir(&canonical_dir)
        .map_err(|e| LukitError::InvalidPluginAction(format!("读取目录失败：{e}")))?;
    for entry in read_dir.flatten() {
        if items.len() >= MAX_LIST_DIR_ENTRIES {
            break;
        }
        let path = entry.path();
        let meta = match entry.metadata() {
            Ok(m) => m,
            Err(_) => continue,
        };
        let is_dir = meta.is_dir();
        if is_dir && !ext_set.is_empty() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_string();
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if !ext_set.is_empty() && !ext_set.contains(&ext) {
            continue;
        }
        let modified_at_ms = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);
        let created_at_ms = meta
            .created()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);

        let (file_url, thumb_url) = if !is_dir {
            if let Some(ref tok) = token {
                (
                    Some(build_media_file_url(plugin_id, tok, &path)),
                    Some(build_media_thumb_url(plugin_id, tok, &path, thumb_width)),
                )
            } else {
                (None, None)
            }
        } else {
            (None, None)
        };

        items.push(DirEntryItem {
            name,
            path: crate::plugin::gateway::strip_windows_verbatim_prefix(&path),
            mime: if is_dir {
                "inode/directory".to_string()
            } else {
                infer_mime_from_ext(&ext).to_string()
            },
            ext,
            is_dir,
            size: if is_dir { 0 } else { meta.len() },
            modified_at_ms,
            created_at_ms,
            file_url,
            thumb_url,
        });
    }

    items.sort_by(|a, b| {
        let ord = match sort_by.trim().to_ascii_lowercase().as_str() {
            "modified" | "mtime" => a.modified_at_ms.cmp(&b.modified_at_ms),
            "created" | "ctime" => a.created_at_ms.cmp(&b.created_at_ms),
            "size" => a.size.cmp(&b.size),
            "ext" | "type" => a.ext.cmp(&b.ext).then_with(|| natural_cmp(&a.name, &b.name)),
            _ => natural_cmp(&a.name, &b.name),
        };
        if descending { ord.reverse() } else { ord }
    });

    Ok((canonical_dir, items))
}

fn dir_snapshot(dir: &Path, ext_set: &HashSet<String>) -> HashMap<String, (u64, u64)> {
    let mut map = HashMap::new();
    let Ok(rd) = fs::read_dir(dir) else {
        return map;
    };
    for entry in rd.flatten() {
        let p = entry.path();
        if !ext_set.is_empty() {
            let ext = p
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            if !ext_set.contains(&ext) {
                continue;
            }
        }
        if let Ok(m) = entry.metadata() {
            let mtime = m
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_millis() as u64)
                .unwrap_or(0);
            map.insert(entry.file_name().to_string_lossy().to_string(), (m.len(), mtime));
        }
    }
    map
}

/// 启动轻量级目录变化监听，向插件窗口推送 `lukit://fs-dir-changed` 事件
pub fn start_dir_watcher(
    app: AppHandle,
    plugin_id: &str,
    dir_path: &str,
    extensions: Vec<String>,
) -> LukitResult<PathBuf> {
    let canonical = verify_path_authorized(plugin_id, dir_path)?;
    if !canonical.is_dir() {
        return Err(LukitError::InvalidPluginAction("目标路径不是目录".into()));
    }
    let key = format!("{plugin_id}:{}", canonical.to_string_lossy());
    let stop_flag = Arc::new(AtomicBool::new(false));
    #[cfg(target_os = "windows")]
    let stop_event = WinEventHandle::new_manual_reset().map(Arc::new);
    {
        let mut map = dir_watchers().lock().map_err(|_| LukitError::StateLock)?;
        if !map.contains_key(&key) {
            let plugin_prefix = format!("{plugin_id}:");
            let current_count = map.keys().filter(|k| k.starts_with(&plugin_prefix)).count();
            if current_count >= MAX_WATCHERS_PER_PLUGIN {
                return Err(LukitError::InvalidPluginAction(format!(
                    "插件 {plugin_id} 同时监听的目录数已达上限（最多 {MAX_WATCHERS_PER_PLUGIN} 个）"
                )));
            }
        }
        let handle = DirWatcherHandle {
            stop_flag: Arc::clone(&stop_flag),
            #[cfg(target_os = "windows")]
            stop_event: stop_event.clone(),
        };
        if let Some(prev) = map.insert(key.clone(), handle) {
            prev.stop();
        }
    }

    let ext_set: HashSet<String> = extensions
        .into_iter()
        .map(|e| e.trim().trim_start_matches('.').to_ascii_lowercase())
        .filter(|e| !e.is_empty())
        .collect();
    let dir_owned = canonical.clone();
    let pid_owned = plugin_id.to_string();

    std::thread::spawn(move || {
        let emit_diff = |prev: &mut HashMap<String, (u64, u64)>| {
            let next = dir_snapshot(&dir_owned, &ext_set);
            if next != *prev {
                let mut added = Vec::new();
                let mut removed = Vec::new();
                let mut modified = Vec::new();
                for (name, sig) in &next {
                    match prev.get(name) {
                        None => added.push(name.clone()),
                        Some(old) if old != sig => modified.push(name.clone()),
                        _ => {}
                    }
                }
                for name in prev.keys() {
                    if !next.contains_key(name) {
                        removed.push(name.clone());
                    }
                }
                let payload = json!({
                    "protocolVersion": 2,
                    "type": EVENT_FS_DIR_CHANGED,
                    "pluginId": pid_owned,
                    "dir": crate::plugin::gateway::strip_windows_verbatim_prefix(&dir_owned),
                    "added": added,
                    "removed": removed,
                    "modified": modified,
                });
                let prefix = crate::window::plugin_window_prefix(&pid_owned);
                for (label, win) in app.webview_windows() {
                    if label.starts_with(&prefix) {
                        crate::window::dispatch_plugin_window_message(&win, &payload);
                    }
                }
                crate::window::emit_to_main(&app, EVENT_FS_DIR_CHANGED, payload);
                *prev = next;
            }
        };

        let mut prev = dir_snapshot(&dir_owned, &ext_set);

        #[cfg(target_os = "windows")]
        {
            use std::ffi::OsStr;
            use std::os::windows::ffi::OsStrExt;
            use windows_sys::Win32::Foundation::{INVALID_HANDLE_VALUE, WAIT_OBJECT_0};
            use windows_sys::Win32::Storage::FileSystem::{
                FindCloseChangeNotification, FindFirstChangeNotificationW,
                FindNextChangeNotification, FILE_NOTIFY_CHANGE_FILE_NAME,
                FILE_NOTIFY_CHANGE_LAST_WRITE, FILE_NOTIFY_CHANGE_SIZE,
            };
            use windows_sys::Win32::System::Threading::{
                WaitForMultipleObjects, WaitForSingleObject, INFINITE,
            };

            let dir_w: Vec<u16> = OsStr::new(dir_owned.as_os_str())
                .encode_wide()
                .chain(Some(0))
                .collect();
            let filter = FILE_NOTIFY_CHANGE_FILE_NAME
                | FILE_NOTIFY_CHANGE_SIZE
                | FILE_NOTIFY_CHANGE_LAST_WRITE;
            let handle = unsafe { FindFirstChangeNotificationW(dir_w.as_ptr(), 0, filter) };
            if handle != INVALID_HANDLE_VALUE && !handle.is_null() {
                while !stop_flag.load(Ordering::Acquire) {
                    let triggered = if let Some(ref ev) = stop_event {
                        let wait_handles = [handle, ev.raw()];
                        let wait = unsafe {
                            WaitForMultipleObjects(2, wait_handles.as_ptr(), 0, INFINITE)
                        };
                        if wait == WAIT_OBJECT_0 + 1 {
                            break;
                        }
                        wait == WAIT_OBJECT_0
                    } else {
                        unsafe { WaitForSingleObject(handle, 300) == WAIT_OBJECT_0 }
                    };
                    if stop_flag.load(Ordering::Acquire) {
                        break;
                    }
                    if triggered {
                        // 200ms 防抖合并连续文件写入/重命名事件，停止事件可 0ms 立即唤醒退出
                        if let Some(ref ev) = stop_event {
                            if unsafe { WaitForSingleObject(ev.raw(), 200) } == WAIT_OBJECT_0 {
                                break;
                            }
                        } else {
                            std::thread::sleep(Duration::from_millis(200));
                        }
                        if stop_flag.load(Ordering::Acquire) {
                            break;
                        }
                        emit_diff(&mut prev);
                        if unsafe { FindNextChangeNotification(handle) } == 0 {
                            break;
                        }
                    }
                }
                unsafe {
                    FindCloseChangeNotification(handle);
                }
                return;
            }
        }

        // 兜底轮询（非 Windows 或网络盘/受限目录无法创建原生监听句柄时使用）
        while !stop_flag.load(Ordering::Acquire) {
            std::thread::sleep(Duration::from_millis(1500));
            if stop_flag.load(Ordering::Acquire) {
                break;
            }
            emit_diff(&mut prev);
        }
    });

    Ok(canonical)
}

pub fn stop_dir_watcher(plugin_id: &str, dir_path: Option<&str>) -> usize {
    let mut stopped = 0usize;
    let Ok(mut map) = dir_watchers().lock() else {
        return 0;
    };
    let target_prefix = match dir_path.map(str::trim).filter(|s| !s.is_empty()) {
        Some(p) => {
            let norm = fs::canonicalize(Path::new(p))
                .map(|c| c.to_string_lossy().to_string())
                .unwrap_or_else(|_| p.to_string());
            format!("{plugin_id}:{norm}")
        }
        None => format!("{plugin_id}:"),
    };
    let keys: Vec<String> = map
        .keys()
        .filter(|k| {
            if dir_path.is_some() {
                k.as_str() == target_prefix
            } else {
                k.starts_with(&target_prefix)
            }
        })
        .cloned()
        .collect();
    for k in keys {
        if let Some(handle) = map.remove(&k) {
            handle.stop();
            stopped += 1;
        }
    }
    stopped
}

/// 宿主退出时停止全部目录监听线程
pub fn stop_all_dir_watchers() {
    if let Ok(mut map) = dir_watchers().lock() {
        for (_, handle) in map.drain() {
            handle.stop();
        }
    }
}



