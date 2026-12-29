use std::path::Path;

use crate::scanner::ScannedApp;

use super::shortcuts::strip_lnk_suffix;
#[cfg(target_os = "windows")]
use super::uwp::build_uwp_scanned_app;

/// 通过 Windows 原生 Shell COM API（FOLDERID_AppsFolder + IEnumShellItems + IShellItem2）
/// 直接枚举 Microsoft Store / UWP / MSIX 应用及 Win32 系统管理工具（含本地化名称），
/// 彻底替代 powershell.exe 子进程，消除启动期 60-90 MB 内存峰值。
pub(super) fn scan_apps_folder() -> (Vec<ScannedApp>, Vec<ScannedApp>) {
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
        use windows_core::{Interface, GUID, PWSTR};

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

pub(super) fn build_apps_folder_win32_app(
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
