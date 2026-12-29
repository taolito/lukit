mod apps_folder;
mod builtins;
mod shortcuts;
mod uwp;

#[cfg(test)]
mod tests;

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use super::ScannedApp;

use apps_folder::scan_apps_folder;
use builtins::builtin_windows_system_apps;
use shortcuts::scan_shortcut_roots;

/// 扫描 Windows 开始菜单、桌面快捷方式 (.lnk)、Microsoft Store (UWP/MSIX) 应用以及常用系统内置应用
/// 直接以 .lnk、shell:AppsFolder\<AUMID> 或系统命令路径作为启动目标交由 Windows Shell 执行
pub fn scan_apps() -> Vec<ScannedApp> {
    let mut roots: Vec<PathBuf> = Vec::new();

    // 1. 系统级开始菜单（支持 ProgramData / ALLUSERSPROFILE 与默认 C:\ProgramData 兜底）
    let program_data = std::env::var("ProgramData")
        .or_else(|_| std::env::var("ALLUSERSPROFILE"))
        .unwrap_or_else(|_| r"C:\ProgramData".to_string());
    roots.push(
        PathBuf::from(&program_data)
            .join("Microsoft")
            .join("Windows")
            .join("Start Menu")
            .join("Programs"),
    );

    // 2. 当前用户开始菜单
    if let Ok(app_data) = std::env::var("APPDATA") {
        roots.push(
            PathBuf::from(app_data)
                .join("Microsoft")
                .join("Windows")
                .join("Start Menu")
                .join("Programs"),
        );
    } else if let Some(data_dir) = dirs::data_dir() {
        roots.push(
            data_dir
                .join("Microsoft")
                .join("Windows")
                .join("Start Menu")
                .join("Programs"),
        );
    }

    // 3. 当前用户桌面与公共桌面
    if let Some(desktop) = dirs::desktop_dir() {
        roots.push(desktop);
    }
    roots.push(PathBuf::from(r"C:\Users\Public\Desktop"));

    let mut seen_ids = HashSet::new();
    let mut name_to_idx: HashMap<String, usize> = HashMap::new();
    let mut apps: Vec<ScannedApp> = Vec::new();

    let mut push_unique = |app: ScannedApp| {
        let norm_name = app.name.trim().to_lowercase();
        if norm_name.is_empty() {
            return;
        }
        if let Some(&idx) = name_to_idx.get(&norm_name) {
            // 同名应用已存在：合入补充搜索别名（如 cleanmgr / Disk Cleanup 等），并在缺失时补全图标路径
            let existing = &mut apps[idx];
            for alias in app.aliases {
                let trimmed = alias.trim();
                if !trimmed.is_empty()
                    && !trimmed.eq_ignore_ascii_case(&existing.name)
                    && !existing
                        .aliases
                        .iter()
                        .any(|a| a.eq_ignore_ascii_case(trimmed))
                {
                    existing.aliases.push(trimmed.to_string());
                }
            }
            if existing.icon_path.is_none() && app.icon_path.is_some() {
                existing.icon_path = app.icon_path;
            }
            return;
        }
        if seen_ids.contains(&app.id) {
            return;
        }
        seen_ids.insert(app.id.clone());
        name_to_idx.insert(norm_name, apps.len());
        apps.push(app);
    };

    // 并行执行 shell:AppsFolder 枚举与本地 .lnk 快捷方式扫描（含 Windows 本地化名称解析）
    let ((uwp_apps, apps_folder_win32), lnk_apps) = std::thread::scope(|s| {
        let apps_folder_handle = s.spawn(scan_apps_folder);
        let local_lnks = scan_shortcut_roots(&roots);
        let folder_res = apps_folder_handle.join().unwrap_or_default();
        (folder_res, local_lnks)
    });

    // 1. 优先合入 Microsoft Store / UWP / MSIX 应用，保留原生 Win11 图标与本地化名称
    for store_app in uwp_apps {
        push_unique(store_app);
    }

    // 2. 合入开始菜单与桌面 .lnk 快捷方式（已解析 desktop.ini / MUI 本地化中文名，保留英文原名作别名）
    for lnk_app in lnk_apps {
        push_unique(lnk_app);
    }

    // 3. 合入 shell:AppsFolder 中无 .lnk 覆盖的 Win32 / 系统管理工具（如磁盘清理、Windows 工具等）
    for win32_app in apps_folder_win32 {
        push_unique(win32_app);
    }

    // 4. 补充 Windows 常用系统应用与控制面板工具（同名自动去重并合入命令别名）
    for sys_app in builtin_windows_system_apps() {
        push_unique(sys_app);
    }

    apps
}
