use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use walkdir::WalkDir;

use super::ScannedApp;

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

/// 通过 Windows 原生 Shell COM API（FOLDERID_AppsFolder + IEnumShellItems + IShellItem2）
/// 直接枚举 Microsoft Store / UWP / MSIX 应用及 Win32 系统管理工具（含本地化名称），
/// 彻底替代 powershell.exe 子进程，消除启动期 60-90 MB 内存峰值。
fn scan_apps_folder() -> (Vec<ScannedApp>, Vec<ScannedApp>) {
    #[cfg(target_os = "windows")]
    {
        use windows::Win32::Foundation::PROPERTYKEY;
        use windows::Win32::System::Com::{
            CoInitializeEx, CoTaskMemFree, CoUninitialize, COINIT_APARTMENTTHREADED,
            COINIT_DISABLE_OLE1DDE,
        };
        use windows::Win32::UI::Shell::{
            BHID_EnumItems, FOLDERID_AppsFolder, IEnumShellItems, IShellItem, IShellItem2,
            SHGetKnownFolderItem, KF_FLAG_DEFAULT, SIGDN_NORMALDISPLAY,
        };
        use windows_core::{GUID, Interface, PWSTR};

        // System.AppUserModel.ID = {9F4C2855-9F79-4B39-A8D0-E1D42DE1D5F3}, 5
        const PKEY_APP_USER_MODEL_ID: PROPERTYKEY = PROPERTYKEY {
            fmtid: GUID::from_u128(0x9f4c2855_9f79_4b39_a8d0_e1d42de1d5f3),
            pid: 5,
        };
        // System.AppUserModel.PackageInstallPath = {9F4C2855-9F79-4B39-A8D0-E1D42DE1D5F3}, 15
        const PKEY_APP_USER_MODEL_PACKAGE_INSTALL_PATH: PROPERTYKEY = PROPERTYKEY {
            fmtid: GUID::from_u128(0x9f4c2855_9f79_4b39_a8d0_e1d42de1d5f3),
            pid: 15,
        };
        // System.Link.TargetParsingPath = {B9B4B3FC-2B51-4A42-B5D8-324146AFCF25}, 2
        const PKEY_LINK_TARGET_PARSING_PATH: PROPERTYKEY = PROPERTYKEY {
            fmtid: GUID::from_u128(0xb9b4b3fc_2b51_4a42_b5d8_324146afcf25),
            pid: 2,
        };

        unsafe fn take_pwstr(pwstr: PWSTR) -> Option<String> {
            if pwstr.is_null() {
                return None;
            }
            let s = pwstr.to_string().ok();
            CoTaskMemFree(Some(pwstr.0 as *const std::ffi::c_void));
            s
        }

        struct ComGuard(bool);
        impl Drop for ComGuard {
            fn drop(&mut self) {
                if self.0 {
                    unsafe { CoUninitialize() };
                }
            }
        }

        let com_hr = unsafe {
            CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE)
        };
        let _com_guard = ComGuard(com_hr.is_ok());

        let apps_folder: IShellItem = match unsafe {
            SHGetKnownFolderItem(&FOLDERID_AppsFolder, KF_FLAG_DEFAULT, None)
        } {
            Ok(folder) => folder,
            Err(_) => return (Vec::new(), Vec::new()),
        };

        let enum_items: IEnumShellItems = match unsafe {
            apps_folder.BindToHandler(None, &BHID_EnumItems)
        } {
            Ok(e) => e,
            Err(_) => return (Vec::new(), Vec::new()),
        };

        let mut uwp_result = Vec::new();
        let mut win32_result = Vec::new();
        loop {
            let mut batch: [Option<IShellItem>; 1] = [None];
            let mut fetched = 0u32;
            let hr = unsafe { enum_items.Next(&mut batch, Some(&mut fetched)) };
            if hr.is_err() || fetched == 0 {
                break;
            }
            let Some(item) = batch[0].take() else {
                break;
            };
            let Ok(item2) = item.cast::<IShellItem2>() else {
                continue;
            };

            let app_id = unsafe {
                item2
                    .GetString(&PKEY_APP_USER_MODEL_ID)
                    .ok()
                    .and_then(|p| take_pwstr(p))
            };
            let Some(app_id) = app_id else {
                continue;
            };

            let name = unsafe {
                item.GetDisplayName(SIGDN_NORMALDISPLAY)
                    .ok()
                    .and_then(|p| take_pwstr(p))
            }
            .unwrap_or_default();

            if app_id.contains('!') {
                let install_location = unsafe {
                    item2
                        .GetString(&PKEY_APP_USER_MODEL_PACKAGE_INSTALL_PATH)
                        .ok()
                        .and_then(|p| take_pwstr(p))
                };

                if let Some(app) =
                    build_uwp_scanned_app(&name, &app_id, install_location.as_deref())
                {
                    uwp_result.push(app);
                }
            } else {
                let target_path = unsafe {
                    item2
                        .GetString(&PKEY_LINK_TARGET_PARSING_PATH)
                        .ok()
                        .and_then(|p| take_pwstr(p))
                };
                if let Some(app) =
                    build_apps_folder_win32_app(&name, &app_id, target_path.as_deref())
                {
                    win32_result.push(app);
                }
            }
        }

        (uwp_result, win32_result)
    }

    #[cfg(not(target_os = "windows"))]
    {
        (Vec::new(), Vec::new())
    }
}

fn resolve_known_folder_aumid_path(app_id: &str) -> Option<String> {
    let trimmed = app_id.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.len() >= 3 && trimmed.as_bytes()[1] == b':' {
        return Some(trimmed.to_string());
    }
    let Some(rest) = trimmed.strip_prefix('{') else {
        return None;
    };
    let (guid_part, rel_part) = rest.split_once("}\\")?;
    let guid_upper = guid_part.to_ascii_uppercase();
    let win_dir = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".to_string());
    let base = match guid_upper.as_str() {
        // FOLDERID_System (System32)
        "1AC14E77-02E7-4E5D-B744-2EB1AE5198B7" => format!(r"{win_dir}\System32"),
        // FOLDERID_SystemX86 (SysWOW64)
        "D65231B0-B2F1-4857-A4CE-A8E7C6EA7D27" => format!(r"{win_dir}\SysWOW64"),
        // FOLDERID_Windows
        "F38BF404-1D43-42F2-9305-67DE0B28FC23" => win_dir,
        // FOLDERID_ProgramFilesX64 / FOLDERID_ProgramFiles
        "6D809377-6AF0-444B-8957-A3773F02200E" | "905E63B6-C1BF-494E-B29C-65B732D3D21A" => {
            std::env::var("ProgramFiles").unwrap_or_else(|_| r"C:\Program Files".to_string())
        }
        // FOLDERID_ProgramFilesX86
        "7C5A40EF-A0FB-4BFC-874A-C0F2E0B9FA8E" => std::env::var("ProgramFiles(x86)")
            .unwrap_or_else(|_| r"C:\Program Files (x86)".to_string()),
        _ => return None,
    };
    Some(format!(r"{base}\{rel_part}"))
}

fn build_apps_folder_win32_app(
    raw_name: &str,
    raw_app_id: &str,
    target_path: Option<&str>,
) -> Option<ScannedApp> {
    let name = strip_lnk_suffix(raw_name.trim());
    let app_id = raw_app_id.trim();
    if name.is_empty() || app_id.is_empty() || app_id.contains('!') {
        return None;
    }

    let lower_name = name.to_lowercase();
    if lower_name.contains("uninstall")
        || lower_name.contains("卸载")
        || lower_name.contains("readme")
        || lower_name.contains("help")
    {
        return None;
    }

    let lower_id = app_id.to_ascii_lowercase();
    if lower_id.starts_with("http://")
        || lower_id.starts_with("https://")
        || lower_id.ends_with(".chm")
        || lower_id.ends_with(".hlp")
        || lower_id.ends_with(".txt")
        || lower_id.ends_with(".pdf")
        || lower_id.ends_with(".html")
        || lower_id.ends_with(".htm")
        || lower_id.ends_with(".url")
    {
        return None;
    }

    let resolved_path = target_path
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
        .or_else(|| resolve_known_folder_aumid_path(app_id));

    let mut aliases = Vec::new();
    if let Some(ref p) = resolved_path {
        if let Some(stem) = Path::new(p).file_stem().and_then(|s| s.to_str()) {
            let trimmed = stem.trim();
            if !trimmed.is_empty() && !trimmed.eq_ignore_ascii_case(&name) {
                aliases.push(trimmed.to_string());
            }
        }
    }

    Some(ScannedApp {
        id: format!("app:shell:{}", lower_id),
        name,
        exec: format!("shell:AppsFolder\\{app_id}"),
        args: Vec::new(),
        working_dir: None,
        icon_path: resolved_path,
        description: "Windows 系统应用".to_string(),
        aliases,
    })
}

fn build_uwp_scanned_app(
    raw_name: &str,
    raw_app_id: &str,
    install_location: Option<&str>,
) -> Option<ScannedApp> {
    let name = raw_name.trim().to_string();
    let app_id = raw_app_id.trim().to_string();
    if name.is_empty() || app_id.is_empty() || !app_id.contains('!') {
        return None;
    }

    let lower_name = name.to_lowercase();
    if lower_name.contains("uninstall") || lower_name.contains("卸载") {
        return None;
    }

    let (pfn, entry_id) = app_id.split_once('!').unwrap_or((&app_id, "App"));
    let icon_path = install_location
        .filter(|loc| !loc.trim().is_empty())
        .and_then(|loc| resolve_uwp_icon_from_install_dir(Path::new(loc), entry_id));

    let aliases = derive_uwp_aliases(pfn, &name);

    Some(ScannedApp {
        id: format!("app:uwp:{}", app_id.to_lowercase()),
        name,
        exec: format!("shell:AppsFolder\\{app_id}"),
        args: Vec::new(),
        working_dir: None,
        icon_path,
        description: "Microsoft Store 应用".to_string(),
        aliases,
    })
}

fn resolve_uwp_icon_from_install_dir(install_dir: &Path, entry_id: &str) -> Option<String> {
    let manifest_path = install_dir.join("AppxManifest.xml");
    let xml = fs::read_to_string(&manifest_path).ok()?;
    let rel_logo = extract_manifest_logo_relpath(&xml, entry_id)?;
    let resolved = resolve_uwp_logo_path(install_dir, &rel_logo)?;
    Some(resolved.to_string_lossy().to_string())
}

/// 从 AppxManifest.xml 提取最适合开始菜单/启动器显示的相对 Logo 路径
fn extract_manifest_logo_relpath(xml: &str, entry_id: &str) -> Option<String> {
    // 若存在多个 <Application Id="...">，优先定位匹配 entry_id 的区段
    let scope = if !entry_id.is_empty() {
        let id_marker = format!("Id=\"{entry_id}\"");
        xml.find(&id_marker).map(|pos| &xml[pos..]).unwrap_or(xml)
    } else {
        xml
    };

    for attr in ["Square44x44Logo=\"", "Square150x150Logo=\"", "Logo=\""] {
        if let Some(val) = extract_xml_attr(scope, attr) {
            return Some(val);
        }
    }

    // 回退到整个 manifest 的 <Logo>...</Logo> 标签
    if let Some(start) = xml.find("<Logo>") {
        let rest = &xml[start + 6..];
        if let Some(end) = rest.find("</Logo>") {
            let val = rest[..end].trim();
            if !val.is_empty() {
                return Some(val.to_string());
            }
        }
    }

    None
}

fn extract_xml_attr(xml: &str, attr_prefix: &str) -> Option<String> {
    let start = xml.find(attr_prefix)? + attr_prefix.len();
    let rest = &xml[start..];
    let end = rest.find('"')?;
    let val = rest[..end].trim();
    if val.is_empty() {
        None
    } else {
        Some(val.to_string())
    }
}

/// 将 manifest 中的逻辑路径（如 Images\Square44x44Logo.png）解析为磁盘上的最佳高分/无底板 PNG
fn resolve_uwp_logo_path(install_dir: &Path, rel_logo: &str) -> Option<PathBuf> {
    let normalized = rel_logo.replace('\\', "/");
    let rel_path = PathBuf::from(&normalized);
    let full_candidate = install_dir.join(&rel_path);

    let parent = full_candidate.parent().unwrap_or(install_dir);
    let stem = full_candidate.file_stem()?.to_string_lossy().to_lowercase();

    let mut best: Option<(i32, PathBuf)> = None;

    if let Ok(entries) = fs::read_dir(parent) {
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            let Some(fname) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            let lower = fname.to_lowercase();
            if !lower.ends_with(".png") {
                continue;
            }
            let exact = lower == format!("{stem}.png");
            let qualified = lower.starts_with(&format!("{stem}."));
            if !exact && !qualified {
                continue;
            }

            let mut score = 0i32;
            if lower.contains("contrast-high")
                || lower.contains("contrast-black")
                || lower.contains("contrast-white")
            {
                score -= 100;
            }
            if lower.contains("altform-unplated") {
                score += 40;
            }
            if lower.contains("targetsize-96") {
                score += 38;
            } else if lower.contains("targetsize-256") {
                score += 36;
            } else if lower.contains("targetsize-64") {
                score += 32;
            } else if lower.contains("targetsize-48") {
                score += 24;
            } else if lower.contains("targetsize-32") {
                score += 14;
            } else if lower.contains("scale-400") {
                score += 26;
            } else if lower.contains("scale-200") {
                score += 18;
            } else if lower.contains("scale-150") {
                score += 15;
            } else if lower.contains("scale-125") {
                score += 12;
            } else if lower.contains("scale-100") {
                score += 10;
            } else if exact {
                score += 8;
            }

            if best.as_ref().map(|(s, _)| score > *s).unwrap_or(true) {
                best = Some((score, path));
            }
        }
    }

    if let Some((_, best_path)) = best {
        return Some(best_path);
    }

    if full_candidate.is_file() {
        return Some(full_candidate);
    }

    None
}

fn derive_uwp_aliases(pfn: &str, display_name: &str) -> Vec<String> {
    let mut aliases = Vec::new();
    let raw_name = pfn.split('_').next().unwrap_or(pfn);
    let short_token = raw_name.rsplit('.').next().unwrap_or(raw_name);
    if !short_token.is_empty() && !short_token.eq_ignore_ascii_case(display_name) {
        aliases.push(short_token.to_string());
    }

    let lower = raw_name.to_lowercase();
    if lower.contains("windowsterminal") {
        for a in ["Windows Terminal", "terminal", "wt", "终端"] {
            if !a.eq_ignore_ascii_case(display_name) {
                aliases.push(a.to_string());
            }
        }
    } else if lower.contains("windowsstore") {
        for a in ["Microsoft Store", "store", "应用商店"] {
            aliases.push(a.to_string());
        }
    } else if lower.contains("windowscalculator") {
        for a in ["Calculator", "calc", "计算器"] {
            aliases.push(a.to_string());
        }
    } else if lower.contains("windowsnotepad") {
        for a in ["Notepad", "记事本"] {
            aliases.push(a.to_string());
        }
    } else if lower.contains("paint") {
        for a in ["Paint", "mspaint", "画图"] {
            aliases.push(a.to_string());
        }
    } else if lower.contains("screensketch") {
        for a in ["Snipping Tool", "截图工具", "截图"] {
            aliases.push(a.to_string());
        }
    } else if lower.contains("photos") {
        for a in ["Photos", "照片"] {
            aliases.push(a.to_string());
        }
    }

    aliases
}

fn builtin_windows_system_apps() -> Vec<ScannedApp> {
    let win_dir = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".to_string());
    let sys32 = format!(r"{win_dir}\System32");

    let mk = |id: &str,
              name: &str,
              exec: &str,
              args: &[&str],
              icon: &str,
              desc: &str,
              aliases: &[&str]|
     -> ScannedApp {
        ScannedApp {
            id: format!("app:sys:{id}"),
            name: name.to_string(),
            exec: exec.to_string(),
            args: args.iter().map(|s| (*s).to_string()).collect(),
            working_dir: None,
            icon_path: Some(icon.to_string()),
            description: desc.to_string(),
            aliases: aliases.iter().map(|s| (*s).to_string()).collect(),
        }
    };

    let mut list = vec![
        mk(
            "settings",
            "设置",
            "ms-settings:",
            &[],
            &format!(r"{sys32}\shell32.dll,21"),
            "Windows 系统设置",
            &["Settings", "Windows 设置", "系统设置", "ms-settings"],
        ),
        mk(
            "control-panel",
            "控制面板",
            "control.exe",
            &[],
            &format!(r"{sys32}\control.exe"),
            "Windows 控制面板",
            &["Control Panel", "control"],
        ),
        mk(
            "task-manager",
            "任务管理器",
            "taskmgr.exe",
            &[],
            &format!(r"{sys32}\Taskmgr.exe"),
            "查看与管理系统进程和性能",
            &["Task Manager", "taskmgr"],
        ),
        mk(
            "calculator",
            "计算器",
            "calc.exe",
            &[],
            &format!(r"{sys32}\calc.exe"),
            "Windows 系统计算器",
            &["Calculator", "calc"],
        ),
        mk(
            "notepad",
            "记事本",
            "notepad.exe",
            &[],
            &format!(r"{sys32}\notepad.exe"),
            "Windows 记事本",
            &["Notepad", "notepad"],
        ),
        mk(
            "explorer",
            "文件资源管理器",
            "explorer.exe",
            &[],
            &format!(r"{win_dir}\explorer.exe"),
            "浏览本机文件与文件夹",
            &["File Explorer", "资源管理器", "explorer"],
        ),
        mk(
            "cmd",
            "命令提示符",
            "cmd.exe",
            &[],
            &format!(r"{sys32}\cmd.exe"),
            "Windows 命令行终端",
            &["Command Prompt", "CMD"],
        ),
        mk(
            "powershell",
            "Windows PowerShell",
            "powershell.exe",
            &[],
            &format!(r"{sys32}\WindowsPowerShell\v1.0\powershell.exe"),
            "Windows PowerShell 终端",
            &["PowerShell", "ps"],
        ),
        mk(
            "mspaint",
            "画图",
            "mspaint.exe",
            &[],
            &format!(r"{sys32}\mspaint.exe"),
            "Windows 画图工具",
            &["Paint", "mspaint"],
        ),
        mk(
            "snipping-tool",
            "截图工具",
            "ms-screenclip:",
            &[],
            &format!(r"{sys32}\SnippingTool.exe"),
            "屏幕截图与批注",
            &["Snipping Tool", "截图", "screenshot"],
        ),
        mk(
            "regedit",
            "注册表编辑器",
            "regedit.exe",
            &[],
            &format!(r"{win_dir}\regedit.exe"),
            "Windows 注册表编辑器",
            &["Registry Editor", "regedit"],
        ),
        mk(
            "devmgmt",
            "设备管理器",
            "devmgmt.msc",
            &[],
            &format!(r"{sys32}\devmgr.dll,4"),
            "管理硬件设备与驱动程序",
            &["Device Manager", "devmgmt"],
        ),
        mk(
            "services",
            "服务",
            "services.msc",
            &[],
            &format!(r"{sys32}\filemgmt.dll,0"),
            "管理 Windows 系统后台服务",
            &["Services", "系统服务", "services"],
        ),
        mk(
            "diskmgmt",
            "磁盘管理",
            "diskmgmt.msc",
            &[],
            &format!(r"{sys32}\dmdskres.dll,0"),
            "管理磁盘分区与卷",
            &["Disk Management", "diskmgmt"],
        ),
        mk(
            "cleanmgr",
            "磁盘清理",
            "cleanmgr.exe",
            &[],
            &format!(r"{sys32}\cleanmgr.exe"),
            "清理系统临时文件与释放磁盘空间",
            &["Disk Cleanup", "cleanmgr", "清理磁盘"],
        ),
        mk(
            "eventvwr",
            "事件查看器",
            "eventvwr.msc",
            &[],
            &format!(r"{sys32}\miguiresource.dll,0"),
            "查看 Windows 系统与应用日志",
            &["Event Viewer", "eventvwr"],
        ),
        mk(
            "taskschd",
            "任务计划程序",
            "taskschd.msc",
            &[],
            &format!(r"{sys32}\miguiresource.dll,1"),
            "管理 Windows 定时任务与触发器",
            &["Task Scheduler", "taskschd"],
        ),
        mk(
            "dfrgui",
            "碎片整理和优化驱动器",
            "dfrgui.exe",
            &[],
            &format!(r"{sys32}\dfrgui.exe"),
            "优化磁盘驱动器与整理碎片",
            &["Defragment and Optimize Drives", "dfrgui", "磁盘碎片整理"],
        ),
        mk(
            "resmon",
            "资源监视器",
            "resmon.exe",
            &[],
            &format!(r"{sys32}\wdc.dll,0"),
            "实时监控 CPU、内存、磁盘与网络资源",
            &["Resource Monitor", "resmon"],
        ),
        mk(
            "mstsc",
            "远程桌面连接",
            "mstsc.exe",
            &[],
            &format!(r"{sys32}\mstsc.exe"),
            "远程桌面协议 (RDP) 客户端",
            &["Remote Desktop", "远程桌面", "mstsc", "rdp"],
        ),
        mk(
            "msinfo32",
            "系统信息",
            "msinfo32.exe",
            &[],
            &format!(r"{sys32}\msinfo32.exe"),
            "查看硬件与操作系统详细信息",
            &["System Information", "msinfo32"],
        ),
        mk(
            "env-vars",
            "环境变量",
            "rundll32.exe",
            &["sysdm.cpl,EditEnvironmentVariables"],
            &format!(r"{sys32}\sysdm.cpl,0"),
            "编辑系统与用户环境变量",
            &["Environment Variables", "env", "path"],
        ),
        mk(
            "appwiz",
            "程序和功能",
            "appwiz.cpl",
            &[],
            &format!(r"{sys32}\appwiz.cpl,0"),
            "卸载或更改已安装的程序",
            &["Programs and Features", "卸载程序", "appwiz"],
        ),
        mk(
            "ncpa",
            "网络连接",
            "ncpa.cpl",
            &[],
            &format!(r"{sys32}\ncpa.cpl,0"),
            "查看与配置网络适配器",
            &["Network Connections", "网络适配器", "ncpa"],
        ),
    ];

    // 兜底检测 Windows Terminal App Execution Alias（即使 PowerShell 受限也能搜到“终端”）
    if let Ok(local_app_data) = std::env::var("LOCALAPPDATA") {
        let wt_path = PathBuf::from(local_app_data)
            .join("Microsoft")
            .join("WindowsApps")
            .join("wt.exe");
        if wt_path.exists() {
            list.push(mk(
                "windows-terminal",
                "终端",
                &wt_path.to_string_lossy(),
                &[],
                &wt_path.to_string_lossy(),
                "Windows 终端",
                &["Windows Terminal", "terminal", "wt"],
            ));
        }
    }

    list
}

fn strip_lnk_suffix(name: &str) -> String {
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

fn scan_shortcut_roots(roots: &[PathBuf]) -> Vec<ScannedApp> {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_uwp_scanned_app_from_com_fields() {
        let app = build_uwp_scanned_app(
            "终端",
            "Microsoft.WindowsTerminal_8wekyb3d8bbwe!App",
            None,
        )
        .expect("should build valid UWP app");
        assert_eq!(app.name, "终端");
        assert_eq!(
            app.exec,
            r"shell:AppsFolder\Microsoft.WindowsTerminal_8wekyb3d8bbwe!App"
        );
        assert!(app.aliases.iter().any(|a| a == "wt"));
        assert!(app.aliases.iter().any(|a| a == "Windows Terminal"));
        assert!(build_uwp_scanned_app("卸载终端", "Microsoft.WindowsTerminal_8wekyb3d8bbwe!App", None).is_none());
        assert!(build_uwp_scanned_app("普通应用", "NoBangAppId", None).is_none());
    }

    #[test]
    fn builds_win32_apps_folder_system_tool() {
        let app = build_apps_folder_win32_app(
            "磁盘清理",
            r"{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}\cleanmgr.exe",
            None,
        )
        .expect("should build Disk Cleanup from AppsFolder");
        assert_eq!(app.name, "磁盘清理");
        assert_eq!(strip_lnk_suffix("终端"), "终端");
        assert_eq!(strip_lnk_suffix("记事本"), "记事本");
        assert_eq!(strip_lnk_suffix("磁盘清理"), "磁盘清理");
        assert_eq!(strip_lnk_suffix("磁盘清理.LNK"), "磁盘清理");
        assert_eq!(strip_lnk_suffix("Disk Cleanup.lnk"), "Disk Cleanup");
        assert!(app.aliases.iter().any(|a| a.eq_ignore_ascii_case("cleanmgr")));
        assert!(app
            .icon_path
            .as_deref()
            .unwrap_or("")
            .to_ascii_lowercase()
            .ends_with(r"\system32\cleanmgr.exe"));
        assert!(build_apps_folder_win32_app("官网", "https://example.com", None).is_none());
        assert!(build_apps_folder_win32_app("卸载应用", r"C:\foo\unins000.exe", None).is_none());
    }

    #[test]
    fn extracts_logo_from_appx_manifest() {
        let xml = r#"
            <Package>
              <Applications>
                <Application Id="App" Executable="WindowsTerminal.exe">
                  <uap:VisualElements DisplayName="终端" Square150x150Logo="Images\Square150x150Logo.png" Square44x44Logo="Images\Square44x44Logo.png" />
                </Application>
              </Applications>
            </Package>
        "#;
        let logo = extract_manifest_logo_relpath(xml, "App");
        assert_eq!(logo.as_deref(), Some(r"Images\Square44x44Logo.png"));
    }
}
