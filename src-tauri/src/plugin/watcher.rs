use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;
use std::time::{Duration, UNIX_EPOCH};

use serde::Serialize;
use tauri::{AppHandle, Emitter};

use crate::paths::LukitPaths;
use crate::plugin::manifest::validate_plugin_id;

pub const EVENT_LOCAL_PLUGINS_CHANGED: &str = "lukit://local-plugins-changed";

const POLL_INTERVAL_MS: u64 = 1500;
const DEBOUNCE_SETTLE_MS: u64 = 250;
const MAX_SCAN_DEPTH: usize = 4;
const MAX_FILES_PER_PLUGIN: usize = 256;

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

fn should_skip_entry_name(name: &str) -> bool {
    matches!(
        name,
        "data.json"
            | "sync-data.json"
            | "secrets.vault.json"
            | "blobs"
            | ".DS_Store"
            | "Thumbs.db"
    ) || name.starts_with(".staging-")
        || name.starts_with(".backup-")
        || name.starts_with(".tmp-")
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
        if should_skip_entry_name(name_str) {
            continue;
        }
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
            collect_plugin_file_entries(&path, &rel, depth + 1, out);
        } else if meta.is_file() {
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
        plugins,
    }
}

/// 后台监听 `~/.lukit/plugins/` 与 `~/.lukit/community-plugins.json`，
/// 支持 `lukit-plugin dev` 本地开发时自动注册到 Lukit 并热重载插件。
pub fn spawn_local_plugins_watcher(app: AppHandle, paths: LukitPaths) {
    std::thread::spawn(move || {
        let mut last = take_snapshot(&paths);
        loop {
            std::thread::sleep(Duration::from_millis(POLL_INTERVAL_MS));
            let current = take_snapshot(&paths);
            if current == last {
                continue;
            }

            // 短暂防抖，等待开发工具完成多文件同步写入后再触发热重载
            std::thread::sleep(Duration::from_millis(DEBOUNCE_SETTLE_MS));
            let settled = take_snapshot(&paths);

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

            changed_ids.sort();
            removed_ids.sort();
            last = settled;

            if let Err(err) = crate::commands::hot_reload_plugins_for_app(&app) {
                eprintln!("[lukit] local plugins watcher hot-reload failed: {err}");
            }
            for id in &invalidate_set {
                crate::window::invalidate_plugin_runtime(&app, id);
            }

            let _ = app.emit(
                EVENT_LOCAL_PLUGINS_CHANGED,
                LocalPluginsChangedEvent {
                    changed_ids,
                    removed_ids,
                },
            );
        }
    });
}
