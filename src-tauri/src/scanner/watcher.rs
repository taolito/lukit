use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, UNIX_EPOCH};

use tauri::AppHandle;

use crate::commands::spawn_background_app_scan;

#[derive(Debug, Clone)]
struct WatchTarget {
    path: PathBuf,
    recursive: bool,
    dir_name_only: bool,
}

fn collect_watch_targets() -> Vec<WatchTarget> {
    let mut targets = Vec::new();

    #[cfg(target_os = "windows")]
    {
        let program_data = std::env::var("ProgramData")
            .or_else(|_| std::env::var("ALLUSERSPROFILE"))
            .unwrap_or_else(|_| r"C:\ProgramData".to_string());
        targets.push(WatchTarget {
            path: PathBuf::from(&program_data)
                .join("Microsoft")
                .join("Windows")
                .join("Start Menu")
                .join("Programs"),
            recursive: true,
            dir_name_only: false,
        });

        if let Ok(app_data) = std::env::var("APPDATA") {
            targets.push(WatchTarget {
                path: PathBuf::from(app_data)
                    .join("Microsoft")
                    .join("Windows")
                    .join("Start Menu")
                    .join("Programs"),
                recursive: true,
                dir_name_only: false,
            });
        } else if let Some(data_dir) = dirs::data_dir() {
            targets.push(WatchTarget {
                path: data_dir
                    .join("Microsoft")
                    .join("Windows")
                    .join("Start Menu")
                    .join("Programs"),
                recursive: true,
                dir_name_only: false,
            });
        }

        if let Some(desktop) = dirs::desktop_dir() {
            targets.push(WatchTarget {
                path: desktop,
                recursive: false,
                dir_name_only: false,
            });
        }
        targets.push(WatchTarget {
            path: PathBuf::from(r"C:\Users\Public\Desktop"),
            recursive: false,
            dir_name_only: false,
        });

        // 仅监听顶层目录增删，捕捉 Microsoft Store / MSIX / UWP 应用安装与卸载，不触发运行时数据写入噪声
        if let Ok(local_app_data) = std::env::var("LOCALAPPDATA") {
            targets.push(WatchTarget {
                path: PathBuf::from(local_app_data).join("Packages"),
                recursive: false,
                dir_name_only: true,
            });
        }
    }

    #[cfg(target_os = "macos")]
    {
        targets.push(WatchTarget {
            path: PathBuf::from("/Applications"),
            recursive: false,
            dir_name_only: true,
        });
        if let Some(home) = dirs::home_dir() {
            targets.push(WatchTarget {
                path: home.join("Applications"),
                recursive: false,
                dir_name_only: true,
            });
        }
    }

    #[cfg(target_os = "linux")]
    {
        targets.push(WatchTarget {
            path: PathBuf::from("/usr/share/applications"),
            recursive: false,
            dir_name_only: false,
        });
        targets.push(WatchTarget {
            path: PathBuf::from("/usr/local/share/applications"),
            recursive: false,
            dir_name_only: false,
        });
        if let Some(data_dir) = dirs::data_dir() {
            targets.push(WatchTarget {
                path: data_dir.join("applications"),
                recursive: false,
                dir_name_only: false,
            });
        }
    }

    targets
        .into_iter()
        .filter(|t| t.path.is_dir())
        .collect()
}

fn dir_modified_since(dir: &Path, since_secs: u64, recursive: bool, depth: usize) -> bool {
    if let Ok(meta) = fs::metadata(dir) {
        if let Ok(modified) = meta.modified() {
            if let Ok(dur) = modified.duration_since(UNIX_EPOCH) {
                if dur.as_secs() > since_secs {
                    return true;
                }
            }
        }
    }
    if !recursive || depth >= 3 {
        return false;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return false;
    };
    for entry in entries.flatten() {
        if let Ok(ft) = entry.file_type() {
            if ft.is_dir() && dir_modified_since(&entry.path(), since_secs, true, depth + 1) {
                return true;
            }
        }
    }
    false
}

/// 检查应用安装目录在上次缓存时间之后是否有改动（用于冷启动判断缓存是否过期）
pub fn has_watched_dirs_modified_since(since_secs: u64) -> bool {
    if since_secs == 0 {
        return true;
    }
    collect_watch_targets()
        .iter()
        .any(|t| dir_modified_since(&t.path, since_secs, t.recursive, 0))
}

/// 启动后台已安装应用目录监听器：
/// - Windows 使用内核级 `FindFirstChangeNotificationW` + `WaitForMultipleObjects`（静默期零 CPU 占用）
/// - 其他平台使用低频目录快照轮询
/// 检测到新安装或卸载应用后防抖触发 `spawn_background_app_scan`，自动更新索引并通知前端刷新
pub fn spawn_installed_apps_watcher(app: AppHandle) {
    #[cfg(target_os = "windows")]
    {
        spawn_windows_apps_watcher(app);
    }

    #[cfg(not(target_os = "windows"))]
    {
        spawn_polling_apps_watcher(app);
    }
}

#[cfg(target_os = "windows")]
fn spawn_windows_apps_watcher(app: AppHandle) {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use std::time::Instant;

    use windows_sys::Win32::Foundation::{HANDLE, INVALID_HANDLE_VALUE, WAIT_OBJECT_0, WAIT_TIMEOUT};
    use windows_sys::Win32::Storage::FileSystem::{
        FindCloseChangeNotification, FindFirstChangeNotificationW, FindNextChangeNotification,
        FILE_NOTIFY_CHANGE_DIR_NAME, FILE_NOTIFY_CHANGE_FILE_NAME, FILE_NOTIFY_CHANGE_LAST_WRITE,
    };
    use windows_sys::Win32::System::Threading::WaitForMultipleObjects;

    const DEBOUNCE_MS: u64 = 2500;
    const MAX_SETTLE_MS: u64 = 8000;
    const FALLBACK_POLL_MS: u32 = 60 * 60 * 1000; // 60 分钟低频兜底巡检（日常完全依赖原生目录通知零轮询）

    std::thread::spawn(move || {
        let targets = collect_watch_targets();
        if targets.is_empty() {
            return;
        }

        let mut handles: Vec<HANDLE> = Vec::with_capacity(targets.len());
        unsafe {
            for target in &targets {
                let wide: Vec<u16> = OsStr::new(&target.path)
                    .encode_wide()
                    .chain(std::iter::once(0))
                    .collect();
                let filter = if target.dir_name_only {
                    FILE_NOTIFY_CHANGE_DIR_NAME
                } else {
                    FILE_NOTIFY_CHANGE_FILE_NAME
                        | FILE_NOTIFY_CHANGE_DIR_NAME
                        | FILE_NOTIFY_CHANGE_LAST_WRITE
                };
                let handle = FindFirstChangeNotificationW(
                    wide.as_ptr(),
                    if target.recursive { 1 } else { 0 },
                    filter,
                );
                if !handle.is_null() && handle != INVALID_HANDLE_VALUE {
                    handles.push(handle);
                }
            }
        }

        if handles.is_empty() {
            return;
        }

        loop {
            let wait_res = unsafe {
                WaitForMultipleObjects(
                    handles.len() as u32,
                    handles.as_ptr(),
                    0,
                    FALLBACK_POLL_MS,
                )
            };

            if wait_res == WAIT_TIMEOUT {
                spawn_background_app_scan(app.clone());
                continue;
            }

            let idx = wait_res.wrapping_sub(WAIT_OBJECT_0) as usize;
            if idx >= handles.len() {
                std::thread::sleep(Duration::from_secs(5));
                continue;
            }

            unsafe {
                let _ = FindNextChangeNotification(handles[idx]);
            }

            // 防抖：安装/卸载程序通常会连续写入多个快捷方式与子目录，等待静默后再统一重扫
            let burst_start = Instant::now();
            loop {
                let elapsed_ms = burst_start.elapsed().as_millis() as u64;
                if elapsed_ms >= MAX_SETTLE_MS {
                    break;
                }
                let remaining_cap = (MAX_SETTLE_MS - elapsed_ms).min(DEBOUNCE_MS) as u32;
                let next_res = unsafe {
                    WaitForMultipleObjects(
                        handles.len() as u32,
                        handles.as_ptr(),
                        0,
                        remaining_cap,
                    )
                };
                if next_res == WAIT_TIMEOUT {
                    break;
                }
                let next_idx = next_res.wrapping_sub(WAIT_OBJECT_0) as usize;
                if next_idx < handles.len() {
                    unsafe {
                        let _ = FindNextChangeNotification(handles[next_idx]);
                    }
                } else {
                    break;
                }
            }

            spawn_background_app_scan(app.clone());
        }

        #[allow(unreachable_code)]
        unsafe {
            for handle in handles {
                let _ = FindCloseChangeNotification(handle);
            }
        }
    });
}

#[cfg(not(target_os = "windows"))]
fn spawn_polling_apps_watcher(app: AppHandle) {
    use std::collections::hash_map::DefaultHasher;
    use std::hash::{Hash, Hasher};

    fn snapshot_hash(targets: &[WatchTarget]) -> u64 {
        let mut hasher = DefaultHasher::new();
        for target in targets {
            target.path.hash(&mut hasher);
            if let Ok(entries) = fs::read_dir(&target.path) {
                let mut names: Vec<(String, u128)> = entries
                    .flatten()
                    .filter_map(|e| {
                        let name = e.file_name().to_string_lossy().to_string();
                        let mtime = e
                            .metadata()
                            .ok()
                            .and_then(|m| m.modified().ok())
                            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                            .map(|d| d.as_nanos())
                            .unwrap_or(0);
                        Some((name, mtime))
                    })
                    .collect();
                names.sort();
                names.hash(&mut hasher);
            }
        }
        hasher.finish()
    }

    std::thread::spawn(move || {
        let targets = collect_watch_targets();
        if targets.is_empty() {
            return;
        }
        let mut last = snapshot_hash(&targets);
        loop {
            std::thread::sleep(Duration::from_secs(5));
            let current = snapshot_hash(&targets);
            if current != last {
                std::thread::sleep(Duration::from_secs(2));
                last = snapshot_hash(&targets);
                spawn_background_app_scan(app.clone());
            }
        }
    });
}
