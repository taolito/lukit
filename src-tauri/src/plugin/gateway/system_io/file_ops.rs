use std::fs;
use std::path::{Path, PathBuf};

use crate::error::{LukitError, LukitResult};

/// 剥离 Windows `fs::canonicalize()` 产生的 `\\?\` / `\\?\UNC\` 逐字路径前缀：
/// `SHFileOperationW`、`ShellExecuteExW`、`rundll32 OpenAs_RunDLL`、`SystemParametersInfoW`、
/// `explorer /select,` 及众多命令行工具均不兼容 `\\?\` 路径。
pub(crate) fn strip_windows_verbatim_prefix(path: &Path) -> String {
    let raw = path.to_string_lossy();
    if let Some(unc) = raw.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{unc}")
    } else if let Some(stripped) = raw.strip_prefix(r"\\?\") {
        stripped.to_string()
    } else {
        raw.into_owned()
    }
}

/// 将文件移入系统回收站（而非永久删除）
pub fn trash_file(path: &Path) -> LukitResult<()> {
    if !path.exists() {
        return Err(LukitError::InvalidPluginAction("目标文件不存在".into()));
    }
    #[cfg(target_os = "windows")]
    {
        use std::ffi::OsStr;
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::UI::Shell::{
            SHFileOperationW, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT,
            FO_DELETE, SHFILEOPSTRUCTW,
        };

        let clean_path = strip_windows_verbatim_prefix(path);
        // SHFileOperationW 要求 pFrom 以双 \0 结尾，且不支持 \\?\ 逐字路径前缀
        let mut from_w: Vec<u16> = OsStr::new(&clean_path)
            .encode_wide()
            .collect();
        from_w.push(0);
        from_w.push(0);

        let mut op = SHFILEOPSTRUCTW {
            hwnd: std::ptr::null_mut(),
            wFunc: FO_DELETE,
            pFrom: from_w.as_ptr(),
            pTo: std::ptr::null(),
            fFlags: (FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_NOERRORUI | FOF_SILENT) as u16,
            fAnyOperationsAborted: 0,
            hNameMappings: std::ptr::null_mut(),
            lpszProgressTitle: std::ptr::null(),
        };
        let code = unsafe { SHFileOperationW(&mut op) };
        if code != 0 || op.fAnyOperationsAborted != 0 {
            return Err(LukitError::InvalidPluginAction(format!(
                "移入回收站失败（错误码：{code}）"
            )));
        }
        return Ok(());
    }

    #[cfg(not(target_os = "windows"))]
    {
        // Linux/macOS XDG Trash 兜底
        let trash_dir = dirs::data_local_dir()
            .unwrap_or_else(|| std::env::temp_dir())
            .join("Trash")
            .join("files");
        fs::create_dir_all(&trash_dir)?;
        let fname = path
            .file_name()
            .ok_or_else(|| LukitError::InvalidPluginAction("无法获取文件名".into()))?;
        let mut dest = trash_dir.join(fname);
        if dest.exists() {
            let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("file");
            let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
            let ts = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis())
                .unwrap_or(0);
            dest = if ext.is_empty() {
                trash_dir.join(format!("{stem}_{ts}"))
            } else {
                trash_dir.join(format!("{stem}_{ts}.{ext}"))
            };
        }
        if fs::rename(path, &dest).is_err() {
            fs::copy(path, &dest)?;
            fs::remove_file(path)?;
        }
        Ok(())
    }
}

/// 同目录重命名文件（拒绝路径分隔符与非法字符）
pub fn rename_file(src: &Path, new_name: &str) -> LukitResult<PathBuf> {
    let trimmed = new_name.trim();
    if trimmed.is_empty()
        || trimmed == "."
        || trimmed == ".."
        || trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed.chars().any(|c| c.is_control())
    {
        return Err(LukitError::InvalidPluginAction("新文件名不合法".into()));
    }
    #[cfg(target_os = "windows")]
    if trimmed
        .chars()
        .any(|c| matches!(c, '<' | '>' | ':' | '"' | '|' | '?' | '*'))
    {
        return Err(LukitError::InvalidPluginAction("文件名包含非法字符".into()));
    }
    let parent = src
        .parent()
        .ok_or_else(|| LukitError::InvalidPluginAction("无法确定文件父目录".into()))?;
    let dest = parent.join(trimmed);
    if dest == src {
        return Ok(dest);
    }
    if dest.exists() {
        return Err(LukitError::InvalidPluginAction("目标文件名已存在".into()));
    }
    fs::rename(src, &dest)
        .map_err(|e| LukitError::InvalidPluginAction(format!("重命名失败：{e}")))?;
    Ok(dest)
}

/// 复制文件到目标路径
pub fn copy_file(src: &Path, dest: &Path, overwrite: bool) -> LukitResult<PathBuf> {
    if dest.exists() && !overwrite {
        return Err(LukitError::InvalidPluginAction("目标文件已存在".into()));
    }
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::copy(src, dest)
        .map_err(|e| LukitError::InvalidPluginAction(format!("复制文件失败：{e}")))?;
    Ok(dest.to_path_buf())
}

/// 移动文件到目标路径（跨盘自动回退 copy + remove）
pub fn move_file(src: &Path, dest: &Path, overwrite: bool) -> LukitResult<PathBuf> {
    if dest.exists() && !overwrite {
        return Err(LukitError::InvalidPluginAction("目标文件已存在".into()));
    }
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent)?;
    }
    if dest.exists() && overwrite {
        let _ = fs::remove_file(dest);
    }
    if fs::rename(src, dest).is_err() {
        fs::copy(src, dest)?;
        fs::remove_file(src)?;
    }
    Ok(dest.to_path_buf())
}

/// 唤起系统原生“文件属性”弹窗
pub fn show_file_properties(path: &Path) -> LukitResult<()> {
    #[cfg(target_os = "windows")]
    {
        use std::ffi::OsStr;
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::UI::Shell::{ShellExecuteExW, SEE_MASK_INVOKEIDLIST, SHELLEXECUTEINFOW};
        use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOW;

        let clean_path = strip_windows_verbatim_prefix(path);
        let verb: Vec<u16> = OsStr::new("properties").encode_wide().chain(Some(0)).collect();
        let file: Vec<u16> = OsStr::new(&clean_path).encode_wide().chain(Some(0)).collect();
        let mut info: SHELLEXECUTEINFOW = unsafe { std::mem::zeroed() };
        info.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
        info.fMask = SEE_MASK_INVOKEIDLIST;
        info.lpVerb = verb.as_ptr();
        info.lpFile = file.as_ptr();
        info.nShow = SW_SHOW;

        let ok = unsafe { ShellExecuteExW(&mut info) };
        if ok == 0 {
            return Err(LukitError::InvalidPluginAction("打开文件属性窗口失败".into()));
        }
        return Ok(());
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = path;
        Err(LukitError::InvalidPluginAction("当前平台暂不支持原生文件属性窗口".into()))
    }
}

/// 唤起系统原生“打开方式”对话框
pub fn open_with_dialog(path: &Path) -> LukitResult<()> {
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let clean_path = strip_windows_verbatim_prefix(path);
        std::process::Command::new("rundll32.exe")
            .args(["shell32.dll,OpenAs_RunDLL", &clean_path])
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .map_err(|e| LukitError::InvalidPluginAction(format!("打开系统「打开方式」失败：{e}")))?;
        return Ok(());
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = path;
        Err(LukitError::InvalidPluginAction("当前平台暂不支持系统「打开方式」对话框".into()))
    }
}

/// 设置桌面壁纸（支持 fitMode: "fill" | "fit" | "stretch" | "tile" | "center" | "span"）
pub fn set_wallpaper(path: &Path, fit_mode: &str) -> LukitResult<()> {
    if !path.is_file() {
        return Err(LukitError::InvalidPluginAction("壁纸文件不存在".into()));
    }
    #[cfg(target_os = "windows")]
    {
        use std::ffi::OsStr;
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::System::Registry::{
            RegCloseKey, RegOpenKeyExW, RegSetValueExW, HKEY_CURRENT_USER, KEY_SET_VALUE, REG_SZ,
        };
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            SystemParametersInfoW, SPIF_SENDWININICHANGE, SPIF_UPDATEINIFILE, SPI_SETDESKWALLPAPER,
        };

        let (style, tile) = match fit_mode.trim().to_ascii_lowercase().as_str() {
            "fit" => ("6", "0"),
            "stretch" => ("2", "0"),
            "tile" => ("0", "1"),
            "center" => ("0", "0"),
            "span" => ("22", "0"),
            _ => ("10", "0"), // fill
        };

        // 写入注册表 WallpaperStyle / TileWallpaper
        let subkey: Vec<u16> = OsStr::new("Control Panel\\Desktop")
            .encode_wide()
            .chain(Some(0))
            .collect();
        let mut hkey = std::ptr::null_mut();
        let status = unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, subkey.as_ptr(), 0, KEY_SET_VALUE, &mut hkey) };
        if status == 0 && !hkey.is_null() {
            let set_sz = |name: &str, val: &str| {
                let n: Vec<u16> = OsStr::new(name).encode_wide().chain(Some(0)).collect();
                let v: Vec<u16> = OsStr::new(val).encode_wide().chain(Some(0)).collect();
                unsafe {
                    RegSetValueExW(
                        hkey,
                        n.as_ptr(),
                        0,
                        REG_SZ,
                        v.as_ptr() as *const u8,
                        (v.len() * 2) as u32,
                    );
                }
            };
            set_sz("WallpaperStyle", style);
            set_sz("TileWallpaper", tile);
            unsafe { RegCloseKey(hkey) };
        }

        let clean_path = strip_windows_verbatim_prefix(path);
        let path_w: Vec<u16> = OsStr::new(&clean_path).encode_wide().chain(Some(0)).collect();
        let ok = unsafe {
            SystemParametersInfoW(
                SPI_SETDESKWALLPAPER,
                0,
                path_w.as_ptr() as *mut std::ffi::c_void,
                SPIF_UPDATEINIFILE | SPIF_SENDWININICHANGE,
            )
        };
        if ok == 0 {
            return Err(LukitError::InvalidPluginAction("设置桌面壁纸失败".into()));
        }
        return Ok(());
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = fit_mode;
        Err(LukitError::InvalidPluginAction("当前平台暂不支持设置桌面壁纸".into()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strip_windows_verbatim_prefix_handles_drive_unc_and_normal_paths() {
        assert_eq!(
            strip_windows_verbatim_prefix(Path::new(r"\\?\C:\Users\demo\my photo.png")),
            r"C:\Users\demo\my photo.png"
        );
        assert_eq!(
            strip_windows_verbatim_prefix(Path::new(r"\\?\UNC\server\share\pic.png")),
            r"\\server\share\pic.png"
        );
        assert_eq!(
            strip_windows_verbatim_prefix(Path::new(r"C:\Normal\path.png")),
            r"C:\Normal\path.png"
        );
    }
}
