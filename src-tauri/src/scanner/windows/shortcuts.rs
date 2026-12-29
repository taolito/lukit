use std::collections::HashMap;
use std::path::{Path, PathBuf};

use walkdir::WalkDir;

use crate::scanner::ScannedApp;

pub(super) fn strip_lnk_suffix(name: &str) -> String {
    let trimmed = name.trim();
    if trimmed.len() > 4
        && trimmed
            .as_bytes()
            .get(trimmed.len() - 4..)
            .map(|tail| tail.eq_ignore_ascii_case(b".lnk"))
            .unwrap_or(false)
    {
        trimmed[..trimmed.len() - 4].trim().to_string()
    } else {
        trimmed.to_string()
    }
}

/// 通过 Windows Shell API (SHCreateItemFromParsingName + SIGDN_NORMALDISPLAY)
/// 解析文件或目录的本地化显示名称（支持 desktop.ini [LocalizedFileNames] 与 MUI 资源）
#[cfg(target_os = "windows")]
fn resolve_shell_display_name(path: &Path) -> Option<String> {
    use windows::Win32::System::Com::CoTaskMemFree;
    use windows::Win32::UI::Shell::{
        IShellItem, SHCreateItemFromParsingName, SIGDN_NORMALDISPLAY,
    };
    use windows_core::HSTRING;

    let wide_path = HSTRING::from(path.as_os_str());
    let item: IShellItem = unsafe { SHCreateItemFromParsingName(&wide_path, None) }.ok()?;
    let pwstr = unsafe { item.GetDisplayName(SIGDN_NORMALDISPLAY) }.ok()?;
    if pwstr.is_null() {
        return None;
    }
    let s = unsafe { pwstr.to_string().ok() };
    unsafe { CoTaskMemFree(Some(pwstr.0 as *const std::ffi::c_void)) };
    s.map(|v| strip_lnk_suffix(&v)).filter(|v| !v.is_empty())
}

#[cfg(not(target_os = "windows"))]
fn resolve_shell_display_name(_path: &Path) -> Option<String> {
    None
}

pub(super) fn scan_shortcut_roots(roots: &[PathBuf]) -> Vec<ScannedApp> {
    #[cfg(target_os = "windows")]
    let _com_guard = {
        use windows::Win32::System::Com::{
            CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE,
        };
        struct ComGuard(bool);
        impl Drop for ComGuard {
            fn drop(&mut self) {
                if self.0 {
                    unsafe { CoUninitialize() };
                }
            }
        }
        let hr = unsafe {
            CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE)
        };
        ComGuard(hr.is_ok())
    };

    let mut parent_name_cache: HashMap<PathBuf, String> = HashMap::new();
    let mut local_lnks = Vec::new();

    for root in roots {
        if !root.exists() {
            continue;
        }
        for entry in WalkDir::new(root).max_depth(5).into_iter().flatten() {
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            let is_lnk = path
                .extension()
                .and_then(|e| e.to_str())
                .map(|e| e.eq_ignore_ascii_case("lnk"))
                .unwrap_or(false);
            if !is_lnk {
                continue;
            }
            if let Some(app) = build_app_from_shortcut(path, &mut parent_name_cache) {
                local_lnks.push(app);
            }
        }
    }

    local_lnks
}

fn build_app_from_shortcut(
    path: &Path,
    parent_name_cache: &mut HashMap<PathBuf, String>,
) -> Option<ScannedApp> {
    let raw_stem = path.file_stem()?.to_string_lossy().trim().to_string();
    if raw_stem.is_empty() {
        return None;
    }

    let localized_name = resolve_shell_display_name(path)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| raw_stem.clone());

    let lower_raw = raw_stem.to_lowercase();
    let lower_loc = localized_name.to_lowercase();
    if lower_raw.contains("uninstall")
        || lower_raw.contains("卸载")
        || lower_raw.contains("readme")
        || lower_raw.contains("help")
        || lower_loc.contains("uninstall")
        || lower_loc.contains("卸载")
        || lower_loc.contains("readme")
        || lower_loc.contains("help")
    {
        return None;
    }

    let parent_name = path
        .parent()
        .map(|parent| {
            if let Some(cached) = parent_name_cache.get(parent) {
                return cached.clone();
            }
            let resolved = resolve_shell_display_name(parent)
                .or_else(|| parent.file_name().map(|n| n.to_string_lossy().to_string()))
                .unwrap_or_else(|| "Windows 应用".to_string());
            parent_name_cache.insert(parent.to_path_buf(), resolved.clone());
            resolved
        })
        .unwrap_or_else(|| "Windows 应用".to_string());

    let mut aliases = Vec::new();
    // 若本地化名称与磁盘英文文件名不同（如“磁盘清理” vs “Disk Cleanup”），保留英文原名作为搜索别名
    if !raw_stem.eq_ignore_ascii_case(&localized_name) {
        aliases.push(raw_stem);
    }
    if !parent_name.eq_ignore_ascii_case("Programs")
        && !parent_name.eq_ignore_ascii_case("Desktop")
        && !parent_name.eq_ignore_ascii_case(&localized_name)
    {
        aliases.push(parent_name.clone());
    }

    Some(ScannedApp {
        id: format!("app:{lower_loc}"),
        name: localized_name,
        exec: path.to_string_lossy().to_string(),
        args: Vec::new(),
        working_dir: None,
        icon_path: None,
        description: parent_name,
        aliases,
    })
}
