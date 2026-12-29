#[cfg(any(target_os = "linux", target_os = "macos"))]
use std::fs;
#[cfg(any(target_os = "linux", target_os = "macos"))]
use std::path::PathBuf;

use serde::Serialize;

use crate::error::{LukitError, LukitResult};

use super::DEFAULT_IMAGE_EXTENSIONS;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileAssociationStatus {
    pub supported: bool,
    pub registered: bool,
    pub prog_id: String,
    pub extensions: Vec<String>,
}

fn sanitize_prog_id(plugin_id: &str) -> String {
    let cleaned: String = plugin_id
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect();
    if cleaned.is_empty() {
        "Lukit.ImageViewer".to_string()
    } else {
        format!("Lukit.FileAssoc.{cleaned}")
    }
}

pub fn get_file_association_status(plugin_id: &str) -> FileAssociationStatus {
    let prog_id = sanitize_prog_id(plugin_id);
    #[cfg(target_os = "windows")]
    {
        use std::ffi::OsStr;
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::System::Registry::{
            RegCloseKey, RegEnumValueW, RegOpenKeyExW, HKEY_CURRENT_USER, KEY_READ,
        };
        let key_path = format!("Software\\Classes\\{prog_id}");
        let key_w: Vec<u16> = OsStr::new(&key_path).encode_wide().chain(Some(0)).collect();
        let mut hkey = std::ptr::null_mut();
        let ok = unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, key_w.as_ptr(), 0, KEY_READ, &mut hkey) };
        if ok == 0 && !hkey.is_null() {
            unsafe { RegCloseKey(hkey) };
            // 从 Capabilities\<prog_id>\FileAssociations 读回真实已注册扩展名
            let mut exts = Vec::new();
            let fa_path = format!("Software\\Lukit\\Capabilities\\{prog_id}\\FileAssociations");
            let fa_w: Vec<u16> = OsStr::new(&fa_path).encode_wide().chain(Some(0)).collect();
            let mut fa_key = std::ptr::null_mut();
            if unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, fa_w.as_ptr(), 0, KEY_READ, &mut fa_key) }
                == 0
                && !fa_key.is_null()
            {
                let mut idx = 0u32;
                let mut name_buf = vec![0u16; 256];
                loop {
                    let mut name_len = name_buf.len() as u32;
                    let st = unsafe {
                        RegEnumValueW(
                            fa_key,
                            idx,
                            name_buf.as_mut_ptr(),
                            &mut name_len,
                            std::ptr::null_mut(),
                            std::ptr::null_mut(),
                            std::ptr::null_mut(),
                            std::ptr::null_mut(),
                        )
                    };
                    if st != 0 {
                        break;
                    }
                    let val = String::from_utf16_lossy(&name_buf[..name_len as usize]);
                    let clean = val.trim().trim_start_matches('.').to_ascii_lowercase();
                    if !clean.is_empty() {
                        exts.push(clean);
                    }
                    idx += 1;
                }
                unsafe { RegCloseKey(fa_key) };
            }
            exts.sort();
            exts.dedup();
            return FileAssociationStatus {
                supported: true,
                registered: true,
                prog_id,
                extensions: exts,
            };
        }
        return FileAssociationStatus {
            supported: true,
            registered: false,
            prog_id,
            extensions: Vec::new(),
        };
    }
    #[cfg(target_os = "linux")]
    {
        if let Ok(home) = std::env::var("HOME").map(PathBuf::from) {
            let desktop_path = home
                .join(".local/share/applications")
                .join(format!("lukit-plugin-{}.desktop", prog_id.to_ascii_lowercase()));
            if desktop_path.exists() {
                let mut exts = Vec::new();
                if let Ok(content) = fs::read_to_string(&desktop_path) {
                    for line in content.lines() {
                        if let Some(rest) = line.strip_prefix("MimeType=") {
                            for mime in rest.split(';').map(str::trim).filter(|s| !s.is_empty()) {
                                if let Some(sub) = mime.split('/').nth(1) {
                                    let ext = sub.split('+').next().unwrap_or(sub).to_ascii_lowercase();
                                    if !ext.is_empty() && ext != "octet-stream" {
                                        exts.push(ext);
                                    }
                                }
                            }
                        }
                    }
                }
                exts.sort();
                exts.dedup();
                return FileAssociationStatus {
                    supported: true,
                    registered: true,
                    prog_id,
                    extensions: exts,
                };
            }
        }
        return FileAssociationStatus {
            supported: true,
            registered: false,
            prog_id,
            extensions: Vec::new(),
        };
    }
    #[cfg(target_os = "macos")]
    {
        if let Ok(home) = std::env::var("HOME").map(PathBuf::from) {
            let plist_path = home
                .join("Library/Application Support/lukit/file-associations")
                .join(format!("{prog_id}.plist"));
            if plist_path.exists() {
                let mut exts = Vec::new();
                if let Ok(content) = fs::read_to_string(&plist_path) {
                    let mut in_array = false;
                    for line in content.lines() {
                        let t = line.trim();
                        if t == "<array>" {
                            in_array = true;
                        } else if t == "</array>" {
                            in_array = false;
                        } else if in_array {
                            if let Some(inner) = t
                                .strip_prefix("<string>")
                                .and_then(|s| s.strip_suffix("</string>"))
                            {
                                let clean = inner.trim().trim_start_matches('.').to_ascii_lowercase();
                                if !clean.is_empty() {
                                    exts.push(clean);
                                }
                            }
                        }
                    }
                }
                exts.sort();
                exts.dedup();
                return FileAssociationStatus {
                    supported: true,
                    registered: true,
                    prog_id,
                    extensions: exts,
                };
            }
        }
        return FileAssociationStatus {
            supported: true,
            registered: false,
            prog_id,
            extensions: Vec::new(),
        };
    }
    #[cfg(not(any(target_os = "windows", target_os = "linux", target_os = "macos")))]
    {
        FileAssociationStatus {
            supported: false,
            registered: false,
            prog_id,
            extensions: Vec::new(),
        }
    }
}

/// 在 Windows `HKCU\Software\Classes` 注册免 UAC 的文件关联 ProgID（支持在系统“打开方式”与“默认应用”中显示）
pub fn register_file_associations(
    plugin_id: &str,
    display_name: &str,
    extensions: &[String],
) -> LukitResult<FileAssociationStatus> {
    let prog_id = sanitize_prog_id(plugin_id);
    let norm_exts: Vec<String> = if extensions.is_empty() {
        DEFAULT_IMAGE_EXTENSIONS
            .iter()
            .map(|s| s.to_string())
            .collect()
    } else {
        extensions
            .iter()
            .map(|e| e.trim().trim_start_matches('.').to_ascii_lowercase())
            .filter(|e| !e.is_empty() && e.chars().all(|c| c.is_ascii_alphanumeric()))
            .collect()
    };
    if norm_exts.is_empty() {
        return Err(LukitError::InvalidPluginAction("扩展名列表为空".into()));
    }

    #[cfg(target_os = "windows")]
    {
        use std::ffi::OsStr;
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::System::Registry::{
            RegCloseKey, RegCreateKeyExW, RegSetValueExW, HKEY_CURRENT_USER, KEY_WRITE,
            REG_OPTION_NON_VOLATILE, REG_SZ,
        };

        let exe_path = std::env::current_exe()
            .map_err(|e| LukitError::InvalidPluginAction(format!("获取宿主路径失败：{e}")))?;
        let exe_str = exe_path.to_string_lossy().to_string();
        let open_cmd = format!("\"{exe_str}\" \"%1\"");

        let write_reg_sz = |subkey: &str, name: Option<&str>, value: &str| -> LukitResult<()> {
            let sub_w: Vec<u16> = OsStr::new(subkey).encode_wide().chain(Some(0)).collect();
            let mut hkey = std::ptr::null_mut();
            let st = unsafe {
                RegCreateKeyExW(
                    HKEY_CURRENT_USER,
                    sub_w.as_ptr(),
                    0,
                    std::ptr::null_mut(),
                    REG_OPTION_NON_VOLATILE,
                    KEY_WRITE,
                    std::ptr::null(),
                    &mut hkey,
                    std::ptr::null_mut(),
                )
            };
            if st != 0 || hkey.is_null() {
                return Err(LukitError::InvalidPluginAction(format!(
                    "写入注册表键失败（{subkey}，错误码：{st}）"
                )));
            }
            let name_w: Option<Vec<u16>> = name
                .map(|n| OsStr::new(n).encode_wide().chain(Some(0)).collect());
            let val_w: Vec<u16> = OsStr::new(value).encode_wide().chain(Some(0)).collect();
            let st2 = unsafe {
                RegSetValueExW(
                    hkey,
                    name_w.as_ref().map_or(std::ptr::null(), |v| v.as_ptr()),
                    0,
                    REG_SZ,
                    val_w.as_ptr() as *const u8,
                    (val_w.len() * 2) as u32,
                )
            };
            unsafe { RegCloseKey(hkey) };
            if st2 != 0 {
                return Err(LukitError::InvalidPluginAction(format!(
                    "写入注册表值失败（{subkey}，错误码：{st2}）"
                )));
            }
            Ok(())
        };

        // 1. 注册 ProgID
        let prog_key = format!("Software\\Classes\\{prog_id}");
        let label = if display_name.trim().is_empty() {
            "Lukit 文件查看器"
        } else {
            display_name.trim()
        };
        write_reg_sz(&prog_key, None, label)?;
        write_reg_sz(&format!("{prog_key}\\DefaultIcon"), None, &format!("\"{exe_str}\",0"))?;
        write_reg_sz(&format!("{prog_key}\\shell\\open\\command"), None, &open_cmd)?;

        // 2. 注册 Capabilities & FileAssociations & RegisteredApplications
        let cap_key = format!("Software\\Lukit\\Capabilities\\{prog_id}");
        write_reg_sz(&cap_key, Some("ApplicationName"), label)?;
        write_reg_sz(
            &cap_key,
            Some("ApplicationDescription"),
            &format!("{label}（由 Lukit 提供）"),
        )?;
        for ext in &norm_exts {
            let dot_ext = format!(".{ext}");
            write_reg_sz(&format!("{cap_key}\\FileAssociations"), Some(&dot_ext), &prog_id)?;
            write_reg_sz(
                &format!("Software\\Classes\\{dot_ext}\\OpenWithProgids"),
                Some(&prog_id),
                "",
            )?;
        }
        write_reg_sz(
            "Software\\RegisteredApplications",
            Some(&prog_id),
            &cap_key,
        )?;

        return Ok(FileAssociationStatus {
            supported: true,
            registered: true,
            prog_id,
            extensions: norm_exts,
        });
    }

    #[cfg(target_os = "linux")]
    {
        let home = std::env::var("HOME").map(PathBuf::from).map_err(|_| {
            LukitError::InvalidPluginAction("无法获取 HOME 目录以写入 .desktop 文件".into())
        })?;
        let apps_dir = home.join(".local/share/applications");
        fs::create_dir_all(&apps_dir)?;
        let exe = std::env::current_exe()?;
        let desktop_name = format!("lukit-plugin-{}.desktop", prog_id.to_ascii_lowercase());
        let desktop_path = apps_dir.join(&desktop_name);
        let label = if display_name.trim().is_empty() {
            "Lukit 文件查看器"
        } else {
            display_name.trim()
        };
        let mime_types: Vec<String> = norm_exts
            .iter()
            .map(|e| crate::plugin::gateway::attachment::infer_mime_from_ext(e).to_string())
            .collect();
        let mime_line = mime_types.join(";");
        let content = format!(
            "[Desktop Entry]\nType=Application\nName={label}\nExec=\"{}\" %F\nTerminal=false\nMimeType={mime_line};\nCategories=Utility;Viewer;\nNoDisplay=false\n",
            exe.to_string_lossy()
        );
        fs::write(&desktop_path, content)?;
        let _ = std::process::Command::new("update-desktop-database")
            .arg(&apps_dir)
            .output();
        for mime in &mime_types {
            let _ = std::process::Command::new("xdg-mime")
                .args(["default", &desktop_name, mime])
                .output();
        }
        return Ok(FileAssociationStatus {
            supported: true,
            registered: true,
            prog_id,
            extensions: norm_exts,
        });
    }

    #[cfg(target_os = "macos")]
    {
        let home = std::env::var("HOME").map(PathBuf::from).map_err(|_| {
            LukitError::InvalidPluginAction("无法获取 HOME 目录以保存文件关联元数据".into())
        })?;
        let assoc_dir = home.join("Library/Application Support/lukit/file-associations");
        fs::create_dir_all(&assoc_dir)?;
        let plist_path = assoc_dir.join(format!("{prog_id}.plist"));
        let exe = std::env::current_exe()?;
        let label = if display_name.trim().is_empty() {
            "Lukit 文件查看器"
        } else {
            display_name.trim()
        };
        let ext_items: String = norm_exts
            .iter()
            .map(|e| format!("    <string>{e}</string>"))
            .collect::<Vec<_>>()
            .join("\n");
        let plist = format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>ProgId</key><string>{prog_id}</string>
  <key>DisplayName</key><string>{label}</string>
  <key>Executable</key><string>{}</string>
  <key>Extensions</key>
  <array>
{ext_items}
  </array>
</dict>
</plist>
"#,
            exe.to_string_lossy()
        );
        fs::write(&plist_path, plist)?;
        return Ok(FileAssociationStatus {
            supported: true,
            registered: true,
            prog_id,
            extensions: norm_exts,
        });
    }
}

/// 注销指定插件的文件关联注册表项（含逐个清理各扩展名下的 `OpenWithProgids` 残留值）
pub fn unregister_file_associations(plugin_id: &str) -> LukitResult<()> {
    let prog_id = sanitize_prog_id(plugin_id);
    #[cfg(target_os = "windows")]
    {
        use std::ffi::OsStr;
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::System::Registry::{
            RegCloseKey, RegDeleteTreeW, RegDeleteValueW, RegOpenKeyExW, HKEY_CURRENT_USER,
            KEY_WRITE,
        };

        let delete_reg_value = |subkey: &str, value_name: &str| {
            let sub_w: Vec<u16> = OsStr::new(subkey).encode_wide().chain(Some(0)).collect();
            let mut hkey = std::ptr::null_mut();
            if unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, sub_w.as_ptr(), 0, KEY_WRITE, &mut hkey) }
                == 0
                && !hkey.is_null()
            {
                let name_w: Vec<u16> =
                    OsStr::new(value_name).encode_wide().chain(Some(0)).collect();
                unsafe {
                    RegDeleteValueW(hkey, name_w.as_ptr());
                    RegCloseKey(hkey);
                }
            }
        };

        // 先读取该插件已注册的全部扩展名，清理资源管理器「打开方式」中的 OpenWithProgids 残留值
        let prev_status = get_file_association_status(plugin_id);
        for ext in &prev_status.extensions {
            let clean = ext.trim().trim_start_matches('.').to_ascii_lowercase();
            if !clean.is_empty() {
                delete_reg_value(
                    &format!("Software\\Classes\\.{clean}\\OpenWithProgids"),
                    &prog_id,
                );
            }
        }

        let delete_tree = |subkey: &str| {
            let sub_w: Vec<u16> = OsStr::new(subkey).encode_wide().chain(Some(0)).collect();
            unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, sub_w.as_ptr()) };
        };
        delete_tree(&format!("Software\\Classes\\{prog_id}"));
        delete_tree(&format!("Software\\Lukit\\Capabilities\\{prog_id}"));
        delete_reg_value("Software\\RegisteredApplications", &prog_id);
        return Ok(());
    }
    #[cfg(target_os = "linux")]
    {
        if let Ok(home) = std::env::var("HOME").map(PathBuf::from) {
            let apps_dir = home.join(".local/share/applications");
            let desktop_path =
                apps_dir.join(format!("lukit-plugin-{}.desktop", prog_id.to_ascii_lowercase()));
            if desktop_path.exists() {
                let _ = fs::remove_file(&desktop_path);
                let _ = std::process::Command::new("update-desktop-database")
                    .arg(&apps_dir)
                    .output();
            }
        }
        return Ok(());
    }
    #[cfg(target_os = "macos")]
    {
        if let Ok(home) = std::env::var("HOME").map(PathBuf::from) {
            let plist_path = home
                .join("Library/Application Support/lukit/file-associations")
                .join(format!("{prog_id}.plist"));
            if plist_path.exists() {
                let _ = fs::remove_file(&plist_path);
            }
        }
        return Ok(());
    }
    #[cfg(not(any(target_os = "windows", target_os = "linux", target_os = "macos")))]
    {
        let _ = prog_id;
        Ok(())
    }
}

/// 打开系统“默认应用”设置页（引导用户将 Lukit 设为常见图片格式默认打开方式）
pub fn open_default_apps_settings() -> LukitResult<()> {
    #[cfg(target_os = "windows")]
    {
        std::process::Command::new("explorer.exe")
            .arg("ms-settings:defaultapps")
            .spawn()
            .map_err(|e| LukitError::InvalidPluginAction(format!("打开默认应用设置失败：{e}")))?;
        return Ok(());
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .arg("x-apple.systempreferences:com.apple.ExtensionsPreferences")
            .spawn()
            .map_err(|e| LukitError::InvalidPluginAction(format!("打开系统设置失败：{e}")))?;
        return Ok(());
    }
    #[cfg(target_os = "linux")]
    {
        let candidates = [
            ("gnome-control-center", vec!["default-apps"]),
            ("systemsettings5", vec!["kcm_componentchooser"]),
            ("systemsettings", vec!["kcm_componentchooser"]),
        ];
        for (cmd, args) in candidates {
            if std::process::Command::new(cmd).args(args).spawn().is_ok() {
                return Ok(());
            }
        }
        if let Ok(home) = std::env::var("HOME") {
            let _ = std::process::Command::new("xdg-open")
                .arg(format!("{home}/.local/share/applications"))
                .spawn();
            return Ok(());
        }
        Err(LukitError::InvalidPluginAction("未找到可用的系统默认应用设置程序".into()))
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
    {
        Err(LukitError::InvalidPluginAction(
            "当前平台暂不支持打开默认应用设置页".into(),
        ))
    }
}
