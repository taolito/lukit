use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, UNIX_EPOCH};

use serde::Serialize;
use tauri::AppHandle;

use crate::paths::LukitPaths;
use crate::plugin::manifest::validate_plugin_id;

pub const EVENT_LOCAL_PLUGINS_CHANGED: &str = "lukit://local-plugins-changed";

const POLL_INTERVAL_MS: u64 = 1500;
const DEBOUNCE_SETTLE_MS: u64 = 250;
const SELF_MUTATION_SUPPRESS_MS: u64 = 2500;
const MAX_SCAN_DEPTH: usize = 4;
const MAX_FILES_PER_PLUGIN: usize = 256;

static SUPPRESSED_SELF_MUTATIONS: OnceLock<Mutex<HashMap<String, Instant>>> = OnceLock::new();

fn suppressed_self_mutations() -> &'static Mutex<HashMap<String, Instant>> {
    SUPPRESSED_SELF_MUTATIONS.get_or_init(|| Mutex::new(HashMap::new()))
}

/// 标记指定插件正由宿主自身安装/升级写入磁盘：
/// 避免本地目录监听器在 250ms 防抖后重复执行 `invalidate_plugin_runtime`，误杀刚刚自动重启的自启动插件。
pub fn mark_plugin_self_mutated(plugin_id: &str) {
    let trimmed = plugin_id.trim();
    if trimmed.is_empty() {
        return;
    }
    if let Ok(mut map) = suppressed_self_mutations().lock() {
        let now = Instant::now();
        map.retain(|_, ts| now.saturating_duration_since(*ts).as_millis() < SELF_MUTATION_SUPPRESS_MS as u128);
        map.insert(trimmed.to_string(), now);
    }
}

fn is_self_mutation_suppressed(plugin_id: &str, now: Instant) -> bool {
    let Ok(mut map) = suppressed_self_mutations().lock() else {
        return false;
    };
    map.retain(|_, ts| now.saturating_duration_since(*ts).as_millis() < SELF_MUTATION_SUPPRESS_MS as u128);
    map.contains_key(plugin_id)
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalPluginsChangedEvent {
    pub changed_ids: Vec<String>,
    pub removed_ids: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct FileMetaStamp {
    exists: bool,
    len: u64,
    mtime_nanos: u128,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct LocalPluginsSnapshot {
    community_stamp: FileMetaStamp,
    enabled_ids: HashSet<String>,
    plugins: HashMap<String, u64>,
}

fn file_meta_stamp(path: &Path) -> FileMetaStamp {
    match fs::metadata(path) {
        Ok(meta) => {
            let mtime_nanos = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_nanos())
                .unwrap_or(0);
            FileMetaStamp {
                exists: true,
                len: meta.len(),
                mtime_nanos,
            }
        }
        Err(_) => FileMetaStamp {
            exists: false,
            len: 0,
            mtime_nanos: 0,
        },
    }
}

/// 忽略运行期数据目录、临时文件与常见系统/缓存产物，避免插件写入状态或日志时误触发热重载销毁运行时
fn should_skip_dir_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    // 任意以 `.` 开头的目录（如 .clipboard-tmp / .staging-* / .backup-* / .tmp-* / .git）均不可经 plugin:// 提供，忽略以免运行期临时文件误触发热重载
    lower.starts_with('.')
        || matches!(
            lower.as_str(),
            "blobs"
                | "data"
                | "logs"
                | "log"
                | "cache"
                | "tmp"
                | "temp"
                | "state"
                | "runtime"
                | "node_modules"
        )
}

fn should_skip_file_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "data.json"
            | "sync-data.json"
            | "secrets.vault.json"
            | "authorized-dirs.json"
            | ".ds_store"
            | "thumbs.db"
    ) || lower.starts_with(".staging-")
        || lower.starts_with(".backup-")
        || lower.starts_with(".tmp-")
        || lower.ends_with(".tmp")
        || lower.ends_with(".bak")
        || lower.ends_with(".swp")
        || lower.ends_with(".log")
        || lower.ends_with(".lock")
        || lower.ends_with(".pid")
        || lower.ends_with(".db")
        || lower.ends_with(".db-wal")
        || lower.ends_with(".db-shm")
        || lower.ends_with(".sqlite")
        || lower.ends_with(".sqlite-wal")
        || lower.ends_with(".sqlite-shm")
}

/// 仅对插件代码、清单、前端静态资源与 Sidecar 二进制目录计算指纹（白名单策略）：
/// 无论插件在运行期向自身目录写入何种自定义状态 JSON / 缓存 / 日志，都不会误触发 `invalidate_plugin_runtime`。
fn is_watchable_plugin_asset(rel_path: &str, file_name: &str) -> bool {
    if should_skip_file_name(file_name) {
        return false;
    }
    let lower_name = file_name.to_ascii_lowercase();
    if matches!(lower_name.as_str(), "manifest.json" | "package.json") {
        return true;
    }
    let lower_rel = rel_path.to_ascii_lowercase();
    if lower_rel.starts_with("bin/") || lower_rel.starts_with("locales/") {
        return true;
    }
    let Some((_, ext)) = lower_name.rsplit_once('.') else {
        return false;
    };
    matches!(
        ext,
        "html"
            | "htm"
            | "js"
            | "mjs"
            | "cjs"
            | "css"
            | "wasm"
            | "svg"
            | "png"
            | "jpg"
            | "jpeg"
            | "webp"
            | "ico"
            | "woff"
            | "woff2"
            | "ttf"
            | "otf"
            | "exe"
            | "dll"
            | "dylib"
            | "so"
            | "node"
    )
}

fn collect_plugin_file_entries(
    dir: &Path,
    prefix: &str,
    depth: usize,
    out: &mut Vec<(String, u64, u128)>,
) {
    if depth > MAX_SCAN_DEPTH || out.len() >= MAX_FILES_PER_PLUGIN {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        if out.len() >= MAX_FILES_PER_PLUGIN {
            break;
        }
        let file_name = entry.file_name();
        let Some(name_str) = file_name.to_str() else {
            continue;
        };
        let path = entry.path();
        let rel = if prefix.is_empty() {
            name_str.to_string()
        } else {
            format!("{prefix}/{name_str}")
        };
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if meta.is_dir() {
            if should_skip_dir_name(name_str) {
                continue;
            }
            collect_plugin_file_entries(&path, &rel, depth + 1, out);
        } else if meta.is_file() {
            if !is_watchable_plugin_asset(&rel, name_str) {
                continue;
            }
            let mtime_nanos = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_nanos())
                .unwrap_or(0);
            out.push((rel, meta.len(), mtime_nanos));
        }
    }
}

fn hash_plugin_dir(plugin_dir: &Path) -> u64 {
    let mut entries = Vec::new();
    collect_plugin_file_entries(plugin_dir, "", 0, &mut entries);
    entries.sort_by(|a, b| a.0.cmp(&b.0));

    // FNV-1a 64-bit fingerprint
    let mut hash: u64 = 0xcbf29ce484222325;
    let prime: u64 = 0x100000001b3;
    for (rel, len, mtime) in entries {
        for b in rel.as_bytes() {
            hash ^= u64::from(*b);
            hash = hash.wrapping_mul(prime);
        }
        for b in len.to_le_bytes() {
            hash ^= u64::from(b);
            hash = hash.wrapping_mul(prime);
        }
        for b in mtime.to_le_bytes() {
            hash ^= u64::from(b);
            hash = hash.wrapping_mul(prime);
        }
    }
    hash
}

fn take_snapshot(paths: &LukitPaths) -> LocalPluginsSnapshot {
    let community_stamp = file_meta_stamp(&paths.community_plugins_path());
    let enabled_ids: HashSet<String> = crate::config::load_enabled_plugins(paths)
        .unwrap_or_default()
        .into_iter()
        .collect();
    let mut plugins = HashMap::new();

    if let Ok(entries) = fs::read_dir(&paths.plugins_dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_dir() {
                continue;
            }
            let Some(id) = entry.file_name().to_str().map(str::to_string) else {
                continue;
            };
            if validate_plugin_id(&id).is_err() {
                continue;
            }
            if !path.join("manifest.json").is_file() {
                continue;
            }
            plugins.insert(id, hash_plugin_dir(&path));
        }
    }

    LocalPluginsSnapshot {
        community_stamp,
        enabled_ids,
        plugins,
    }
}

fn apply_plugins_snapshot_diff(
    app: &AppHandle,
    paths: &LukitPaths,
    last: &mut LocalPluginsSnapshot,
) {
    let current = take_snapshot(paths);
    if current == *last {
        return;
    }

    // 短暂防抖，等待开发工具完成多文件同步写入后再触发热重载
    std::thread::sleep(Duration::from_millis(DEBOUNCE_SETTLE_MS));
    let settled = take_snapshot(paths);

    let mut changed_ids = Vec::new();
    let mut removed_ids = Vec::new();
    let mut invalidate_set: HashSet<String> = HashSet::new();

    for (id, fp) in &settled.plugins {
        match last.plugins.get(id) {
            Some(prev_fp) if prev_fp == fp => {}
            _ => {
                changed_ids.push(id.clone());
                invalidate_set.insert(id.clone());
            }
        }
    }
    for id in last.plugins.keys() {
        if !settled.plugins.contains_key(id) {
            removed_ids.push(id.clone());
            invalidate_set.insert(id.clone());
        }
    }
    let enabled_changed = settled.enabled_ids != last.enabled_ids;
    if enabled_changed {
        for disabled_id in last.enabled_ids.difference(&settled.enabled_ids) {
            invalidate_set.insert(disabled_id.clone());
        }
    }

    changed_ids.sort();
    removed_ids.sort();
    *last = settled;

    // 区分“宿主自身安装/升级写入”与“外部开发工具/手动覆盖写入”：
    // 宿主自身安装已完成 invalidate + hot_reload + 自启动拉起，此处仅吸收最新目录快照，不重复销毁运行态
    let now = Instant::now();
    let mut external_changed_ids = Vec::new();
    for id in &changed_ids {
        if is_self_mutation_suppressed(id, now) {
            invalidate_set.remove(id);
        } else {
            external_changed_ids.push(id.clone());
        }
    }

    for id in &invalidate_set {
        crate::window::invalidate_plugin_runtime(app, id);
    }
    if !invalidate_set.is_empty() || enabled_changed {
        if let Err(err) = crate::commands::hot_reload_plugins_for_app(app) {
            eprintln!("[lukit] local plugins watcher hot-reload failed: {err}");
        }
    }
    if !external_changed_ids.is_empty() {
        crate::plugin::task_manager::relaunch_autostart_plugins_if_enabled(
            app.clone(),
            external_changed_ids,
        );
    }
    #[cfg(desktop)]
    if enabled_changed {
        use tauri::Manager;
        if let Some(state) = app.try_state::<crate::commands::AppState>() {
            let cfg_opt = state.config.lock().ok().map(|c| c.clone());
            if let Some(cfg) = cfg_opt {
                let _ = crate::commands::reregister_all_shortcuts(app, &cfg);
            }
        }
    }

    crate::window::emit_to_main(
        app,
        EVENT_LOCAL_PLUGINS_CHANGED,
        LocalPluginsChangedEvent {
            changed_ids,
            removed_ids,
        },
    );
}

#[cfg(target_os = "windows")]
fn run_windows_native_plugins_watcher(app: &AppHandle, paths: &LukitPaths) -> bool {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Foundation::{HANDLE, INVALID_HANDLE_VALUE, WAIT_OBJECT_0};
    use windows_sys::Win32::Storage::FileSystem::{
        FindCloseChangeNotification, FindFirstChangeNotificationW, FindNextChangeNotification,
        FILE_NOTIFY_CHANGE_DIR_NAME, FILE_NOTIFY_CHANGE_FILE_NAME, FILE_NOTIFY_CHANGE_LAST_WRITE,
        FILE_NOTIFY_CHANGE_SIZE,
    };
    use windows_sys::Win32::System::Threading::{WaitForMultipleObjects, INFINITE};

    let _ = fs::create_dir_all(&paths.plugins_dir);
    let targets: [(&Path, bool); 2] = [(&paths.plugins_dir, true), (&paths.root, false)];
    let filter = FILE_NOTIFY_CHANGE_FILE_NAME
        | FILE_NOTIFY_CHANGE_DIR_NAME
        | FILE_NOTIFY_CHANGE_LAST_WRITE
        | FILE_NOTIFY_CHANGE_SIZE;

    let mut handles: Vec<(HANDLE, bool)> = Vec::with_capacity(2);
    unsafe {
        for (dir, recursive) in targets {
            if !dir.is_dir() {
                continue;
            }
            let wide: Vec<u16> = OsStr::new(dir)
                .encode_wide()
                .chain(std::iter::once(0))
                .collect();
            let h = FindFirstChangeNotificationW(wide.as_ptr(), if recursive { 1 } else { 0 }, filter);
            if !h.is_null() && h != INVALID_HANDLE_VALUE {
                handles.push((h, recursive));
            }
        }
    }
    if handles.is_empty() {
        return false;
    }

    let raw_handles: Vec<HANDLE> = handles.iter().map(|(h, _)| *h).collect();
    let mut last = take_snapshot(paths);
    loop {
        let wait_res = unsafe {
            WaitForMultipleObjects(raw_handles.len() as u32, raw_handles.as_ptr(), 0, INFINITE)
        };
        let idx = wait_res.wrapping_sub(WAIT_OBJECT_0) as usize;
        if idx >= handles.len() {
            break;
        }
        unsafe {
            let _ = FindNextChangeNotification(handles[idx].0);
        }
        // `~/.lukit` 根目录同时包含 config.json / clipboard-history.json / app-index.bin；
        // 根目录事件先 O(1) 比对 community-plugins.json，未变化则立刻跳过，杜绝复制/启动引发全量插件目录遍历
        let is_plugins_dir = handles[idx].1;
        if !is_plugins_dir
            && file_meta_stamp(&paths.community_plugins_path()) == last.community_stamp
        {
            continue;
        }
        apply_plugins_snapshot_diff(app, paths, &mut last);
    }

    unsafe {
        for (h, _) in handles {
            let _ = FindCloseChangeNotification(h);
        }
    }
    true
}

/// 后台监听 `~/.lukit/plugins/` 与 `~/.lukit/community-plugins.json`，
/// Windows 下采用零轮询原生目录变更通知（空闲 0% CPU / 0 磁盘 stat），非 Windows 回退轻量轮询。
pub fn spawn_local_plugins_watcher(app: AppHandle, paths: LukitPaths) {
    let _ = std::thread::Builder::new()
        .name("lukit-plugins-watcher".into())
        .spawn(move || {
            #[cfg(target_os = "windows")]
            {
                if run_windows_native_plugins_watcher(&app, &paths) {
                    return;
                }
            }

            let mut last = take_snapshot(&paths);
            loop {
                std::thread::sleep(Duration::from_millis(POLL_INTERVAL_MS));
                apply_plugins_snapshot_diff(&app, &paths, &mut last);
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runtime_state_and_temp_files_do_not_trigger_plugin_invalidation() {
        let base = std::env::temp_dir().join(format!(
            "lukit-watcher-test-{}",
            std::time::SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(base.join("bin")).unwrap();
        fs::write(base.join("manifest.json"), br#"{"id":"demo"}"#).unwrap();
        fs::write(base.join("index.html"), b"<html></html>").unwrap();
        fs::write(base.join("bin/demo-sidecar"), b"bin-v1").unwrap();

        let h0 = hash_plugin_dir(&base);

        // 模拟插件运行期写入状态文件、崩溃日志、宿主原子临时文件与授权目录配置
        fs::write(base.join("monitor-state.json"), b"{\"traffic\":123}").unwrap();
        fs::write(base.join("sidecar-crash.log"), b"ok").unwrap();
        fs::write(base.join("data.json.tmp"), b"{}").unwrap();
        fs::write(base.join("data.lukit.tmp"), b"{}").unwrap();
        fs::write(base.join("authorized-dirs.json"), b"[]").unwrap();
        fs::create_dir_all(base.join("cache")).unwrap();
        fs::write(base.join("cache/metrics.db"), b"sqlite").unwrap();
        fs::create_dir_all(base.join(".clipboard-tmp")).unwrap();
        fs::write(base.join(".clipboard-tmp/shot.png"), b"png").unwrap();

        let h1 = hash_plugin_dir(&base);
        assert_eq!(h0, h1, "运行期状态/日志/临时文件不应改变插件代码指纹");

        // 修改真实代码或二进制产物必须触发指纹变化
        fs::write(base.join("index.html"), b"<html>v2</html>").unwrap();
        let h2 = hash_plugin_dir(&base);
        assert_ne!(h1, h2, "修改前端入口文件应触发热重载指纹变化");

        fs::write(base.join("bin/demo-sidecar"), b"bin-v2-updated").unwrap();
        let h3 = hash_plugin_dir(&base);
        assert_ne!(h2, h3, "修改 Sidecar 二进制应触发热重载指纹变化");

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn self_mutation_suppression_window_blocks_and_expires() {
        let id = "test-autostart-self-mutation-plugin";
        let before = Instant::now();
        assert!(!is_self_mutation_suppressed(id, before));

        mark_plugin_self_mutated(id);
        let immediately = Instant::now();
        assert!(
            is_self_mutation_suppressed(id, immediately),
            "宿主刚写入磁盘的插件应在抑制窗口内免于重复 invalidate"
        );

        let expired = immediately + Duration::from_millis(SELF_MUTATION_SUPPRESS_MS + 50);
        assert!(
            !is_self_mutation_suppressed(id, expired),
            "超过抑制窗口后外部改动应恢复正常触发热重载"
        );
    }
}
