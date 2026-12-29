use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value;

use crate::error::{LukitError, LukitResult};

pub(in crate::plugin::gateway) fn write_bytes_atomic(path: &Path, bytes: &[u8]) -> LukitResult<()> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static TMP_SEQ: AtomicU64 = AtomicU64::new(1);

    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("file");
    let tmp = path.with_file_name(format!(".{file_name}.{pid}.{seq}.lukit.tmp"));
    if let Err(err) = fs::write(&tmp, bytes) {
        let _ = fs::remove_file(&tmp);
        return Err(err.into());
    }
    if let Err(err) = fs::rename(&tmp, path) {
        let _ = fs::remove_file(&tmp);
        return Err(err.into());
    }
    Ok(())
}

pub(crate) fn open_external_url(url: &str) -> LukitResult<()> {
    #[cfg(target_os = "windows")]
    {
        Command::new("rundll32")
            .args(["url.dll,FileProtocolHandler", url])
            .spawn()?;
        return Ok(());
    }
    #[cfg(target_os = "macos")]
    {
        Command::new("open").arg(url).spawn()?;
        return Ok(());
    }
    #[cfg(target_os = "linux")]
    {
        Command::new("xdg-open").arg(url).spawn()?;
        return Ok(());
    }
    #[allow(unreachable_code)]
    Err(LukitError::InvalidPluginAction("当前平台不支持打开外链".into()))
}

pub(in crate::plugin::gateway) fn reveal_in_explorer(path: &Path) -> LukitResult<()> {
    if !path.exists() {
        return Err(LukitError::InvalidPluginAction(format!(
            "路径不存在：{}",
            path.display()
        )));
    }
    #[cfg(target_os = "windows")]
    {
        let p_str = super::file_ops::strip_windows_verbatim_prefix(path);
        Command::new("explorer")
            .arg(format!("/select,{p_str}"))
            .spawn()?;
        return Ok(());
    }
    #[cfg(target_os = "macos")]
    {
        Command::new("open").args(["-R"]).arg(path).spawn()?;
        return Ok(());
    }
    #[cfg(target_os = "linux")]
    {
        let dir = path.parent().unwrap_or(path);
        Command::new("xdg-open").arg(dir).spawn()?;
        return Ok(());
    }
    #[allow(unreachable_code)]
    Err(LukitError::InvalidPluginAction(
        "当前平台不支持在文件管理器中定位".into(),
    ))
}

#[derive(Debug, Default)]
pub(crate) struct FileDialogFilter {
    pub(crate) name: String,
    pub(crate) extensions: Vec<String>,
}

pub(in crate::plugin::gateway) fn parse_filters(payload: &Value) -> Vec<FileDialogFilter> {
    let Some(arr) = payload.get("filters").and_then(|v| v.as_array()) else {
        return Vec::new();
    };
    arr.iter()
        .filter_map(|item| {
            let name = item.get("name")?.as_str()?.trim().to_string();
            let extensions: Vec<String> = item
                .get("extensions")?
                .as_array()?
                .iter()
                .filter_map(|v| v.as_str().map(|s| s.trim().trim_start_matches('.').to_string()))
                .filter(|s| !s.is_empty())
                .collect();
            if name.is_empty() || extensions.is_empty() {
                None
            } else {
                Some(FileDialogFilter { name, extensions })
            }
        })
        .collect()
}

#[cfg(target_os = "windows")]
fn to_wide_null(s: &str) -> Vec<u16> {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    OsStr::new(s).encode_wide().chain(std::iter::once(0)).collect()
}

#[cfg(target_os = "windows")]
fn build_win_filter(filters: &[FileDialogFilter]) -> Vec<u16> {
    let mut out = String::new();
    for f in filters {
        let exts = f
            .extensions
            .iter()
            .map(|e| format!("*.{e}"))
            .collect::<Vec<_>>()
            .join(";");
        out.push_str(&format!("{} ({})\0{}\0", f.name, exts, exts));
    }
    if out.is_empty() {
        out.push_str("All Files (*.*)\0*.*\0");
    }
    out.push('\0');
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    OsStr::new(&out).encode_wide().collect()
}

#[cfg(target_os = "windows")]
pub(crate) fn pick_open_file(title: Option<&str>, filters: &[FileDialogFilter]) -> LukitResult<Option<PathBuf>> {
    use windows_sys::Win32::UI::Controls::Dialogs::{
        GetOpenFileNameW, OFN_FILEMUSTEXIST, OFN_NOCHANGEDIR, OFN_PATHMUSTEXIST, OPENFILENAMEW,
    };

    let _modal_guard = crate::window::enter_modal_dialog();
    let mut buffer = vec![0u16; 32768];
    let filter_w = build_win_filter(filters);
    let title_w = title.map(to_wide_null);

    let mut ofn: OPENFILENAMEW = unsafe { std::mem::zeroed() };
    ofn.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
    ofn.hwndOwner = crate::window::active_dialog_owner_hwnd();
    ofn.lpstrFilter = filter_w.as_ptr();
    ofn.lpstrFile = buffer.as_mut_ptr();
    ofn.nMaxFile = buffer.len() as u32;
    ofn.lpstrTitle = title_w.as_ref().map_or(std::ptr::null(), |v| v.as_ptr());
    ofn.Flags = OFN_PATHMUSTEXIST | OFN_FILEMUSTEXIST | OFN_NOCHANGEDIR;

    let ok = unsafe { GetOpenFileNameW(&mut ofn) };
    if ok == 0 {
        return Ok(None);
    }
    let len = buffer.iter().position(|&c| c == 0).unwrap_or(buffer.len());
    let path_str = String::from_utf16_lossy(&buffer[..len]);
    if path_str.is_empty() {
        Ok(None)
    } else {
        Ok(Some(PathBuf::from(path_str)))
    }
}

#[cfg(target_os = "windows")]
pub(in crate::plugin::gateway) fn pick_save_file(
    title: Option<&str>,
    default_name: Option<&str>,
    filters: &[FileDialogFilter],
) -> LukitResult<Option<PathBuf>> {
    use windows_sys::Win32::UI::Controls::Dialogs::{
        GetSaveFileNameW, OFN_NOCHANGEDIR, OFN_OVERWRITEPROMPT, OFN_PATHMUSTEXIST, OPENFILENAMEW,
    };

    let _modal_guard = crate::window::enter_modal_dialog();
    let mut buffer = vec![0u16; 32768];
    if let Some(name) = default_name {
        let name_w = to_wide_null(name);
        let copy_len = name_w.len().min(buffer.len() - 1);
        buffer[..copy_len].copy_from_slice(&name_w[..copy_len]);
    }
    let filter_w = build_win_filter(filters);
    let title_w = title.map(to_wide_null);
    let def_ext_w = filters
        .first()
        .and_then(|f| f.extensions.first())
        .map(|e| to_wide_null(e));

    let mut ofn: OPENFILENAMEW = unsafe { std::mem::zeroed() };
    ofn.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
    ofn.hwndOwner = crate::window::active_dialog_owner_hwnd();
    ofn.lpstrFilter = filter_w.as_ptr();
    ofn.lpstrFile = buffer.as_mut_ptr();
    ofn.nMaxFile = buffer.len() as u32;
    ofn.lpstrTitle = title_w.as_ref().map_or(std::ptr::null(), |v| v.as_ptr());
    ofn.lpstrDefExt = def_ext_w.as_ref().map_or(std::ptr::null(), |v| v.as_ptr());
    ofn.Flags = OFN_PATHMUSTEXIST | OFN_OVERWRITEPROMPT | OFN_NOCHANGEDIR;

    let ok = unsafe { GetSaveFileNameW(&mut ofn) };
    if ok == 0 {
        return Ok(None);
    }
    let len = buffer.iter().position(|&c| c == 0).unwrap_or(buffer.len());
    let path_str = String::from_utf16_lossy(&buffer[..len]);
    if path_str.is_empty() {
        Ok(None)
    } else {
        Ok(Some(PathBuf::from(path_str)))
    }
}

#[cfg(target_os = "macos")]
pub(crate) fn pick_open_file(title: Option<&str>, _filters: &[FileDialogFilter]) -> LukitResult<Option<PathBuf>> {
    let _modal_guard = crate::window::enter_modal_dialog();
    let prompt = title.unwrap_or("选择文件").replace('"', "\\\"");
    let script = format!(r#"POSIX path of (choose file with prompt "{prompt}")"#);
    let out = Command::new("osascript").args(["-e", &script]).output()?;
    if !out.status.success() {
        return Ok(None);
    }
    let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
    Ok(if s.is_empty() { None } else { Some(PathBuf::from(s)) })
}

#[cfg(target_os = "macos")]
pub(in crate::plugin::gateway) fn pick_save_file(
    title: Option<&str>,
    default_name: Option<&str>,
    _filters: &[FileDialogFilter],
) -> LukitResult<Option<PathBuf>> {
    let _modal_guard = crate::window::enter_modal_dialog();
    let prompt = title.unwrap_or("保存文件").replace('"', "\\\"");
    let def = default_name.unwrap_or("output").replace('"', "\\\"");
    let script = format!(
        r#"POSIX path of (choose file name with prompt "{prompt}" default name "{def}")"#
    );
    let out = Command::new("osascript").args(["-e", &script]).output()?;
    if !out.status.success() {
        return Ok(None);
    }
    let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
    Ok(if s.is_empty() { None } else { Some(PathBuf::from(s)) })
}

#[cfg(target_os = "linux")]
pub(crate) fn pick_open_file(title: Option<&str>, filters: &[FileDialogFilter]) -> LukitResult<Option<PathBuf>> {
    let _modal_guard = crate::window::enter_modal_dialog();
    let mut cmd = Command::new("zenity");
    cmd.arg("--file-selection");
    if let Some(t) = title {
        cmd.arg(format!("--title={t}"));
    }
    for f in filters {
        let pats = f
            .extensions
            .iter()
            .map(|e| format!("*.{e}"))
            .collect::<Vec<_>>()
            .join(" ");
        cmd.arg(format!("--file-filter={} | {}", f.name, pats));
    }
    let out = cmd.output().map_err(|_| {
        LukitError::InvalidPluginAction("Linux 文件选择框需要安装 zenity".into())
    })?;
    if !out.status.success() {
        return Ok(None);
    }
    let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
    Ok(if s.is_empty() { None } else { Some(PathBuf::from(s)) })
}

#[cfg(target_os = "linux")]
pub(in crate::plugin::gateway) fn pick_save_file(
    title: Option<&str>,
    default_name: Option<&str>,
    filters: &[FileDialogFilter],
) -> LukitResult<Option<PathBuf>> {
    let _modal_guard = crate::window::enter_modal_dialog();
    let mut cmd = Command::new("zenity");
    cmd.args(["--file-selection", "--save", "--confirm-overwrite"]);
    if let Some(t) = title {
        cmd.arg(format!("--title={t}"));
    }
    if let Some(name) = default_name {
        cmd.arg(format!("--filename={name}"));
    }
    for f in filters {
        let pats = f
            .extensions
            .iter()
            .map(|e| format!("*.{e}"))
            .collect::<Vec<_>>()
            .join(" ");
        cmd.arg(format!("--file-filter={} | {}", f.name, pats));
    }
    let out = cmd.output().map_err(|_| {
        LukitError::InvalidPluginAction("Linux 文件保存框需要安装 zenity".into())
    })?;
    if !out.status.success() {
        return Ok(None);
    }
    let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
    Ok(if s.is_empty() { None } else { Some(PathBuf::from(s)) })
}

pub(in crate::plugin::gateway) fn dir_total_bytes(dir: &Path) -> usize {
    let Ok(entries) = fs::read_dir(dir) else {
        return 0;
    };
    entries
        .flatten()
        .filter_map(|e| e.metadata().ok())
        .filter(|m| m.is_file())
        .map(|m| m.len() as usize)
        .sum()
}


/// 弹出原生系统文件夹选择框（用于授权目录静默保存）
pub(in crate::plugin::gateway) fn pick_directory(title: Option<&str>) -> LukitResult<Option<PathBuf>> {
    #[cfg(target_os = "windows")]
    {
        use windows::core::HSTRING;
        use windows::Win32::Foundation::HWND;
        use windows::Win32::System::Com::{
            CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER,
            COINIT_APARTMENTTHREADED,
        };
        use windows::Win32::UI::Shell::{
            FileOpenDialog, IFileOpenDialog, FOS_FORCEFILESYSTEM, FOS_PATHMUSTEXIST,
            FOS_PICKFOLDERS, SIGDN_FILESYSPATH,
        };

        let _modal_guard = crate::window::enter_modal_dialog();
        unsafe {
            let co_hr = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let need_uninit = co_hr.is_ok();
            let result = (|| -> LukitResult<Option<PathBuf>> {
                let dialog: IFileOpenDialog =
                    CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).map_err(|e| {
                        LukitError::InvalidPluginAction(format!("创建系统目录选择框失败：{e}"))
                    })?;
                let opts = dialog.GetOptions().map_err(|e| {
                    LukitError::InvalidPluginAction(format!("读取目录选择框选项失败：{e}"))
                })?;
                dialog
                    .SetOptions(opts | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM | FOS_PATHMUSTEXIST)
                    .map_err(|e| {
                        LukitError::InvalidPluginAction(format!("设置目录选择框选项失败：{e}"))
                    })?;
                if let Some(t) = title.map(str::trim).filter(|s| !s.is_empty()) {
                    let _ = dialog.SetTitle(&HSTRING::from(t));
                }
                let owner = HWND(crate::window::active_dialog_owner_hwnd() as _);
                if dialog.Show(Some(owner)).is_err() {
                    return Ok(None);
                }
                let item = dialog.GetResult().map_err(|e| {
                    LukitError::InvalidPluginAction(format!("读取所选目录失败：{e}"))
                })?;
                let raw = item.GetDisplayName(SIGDN_FILESYSPATH).map_err(|e| {
                    LukitError::InvalidPluginAction(format!("读取所选目录路径失败：{e}"))
                })?;
                let path_str = raw.to_string().unwrap_or_default();
                windows::Win32::System::Com::CoTaskMemFree(Some(raw.0 as *const _));
                if path_str.is_empty() {
                    Ok(None)
                } else {
                    Ok(Some(PathBuf::from(path_str)))
                }
            })();
            if need_uninit {
                CoUninitialize();
            }
            return result;
        }
    }

    #[cfg(target_os = "macos")]
    {
        let _modal_guard = crate::window::enter_modal_dialog();
        let prompt = title.unwrap_or("选择保存目录").replace('"', "\\\"");
        let script = format!("POSIX path of (choose folder with prompt \"{prompt}\")");
        let out = Command::new("osascript").args(["-e", &script]).output()?;
        if !out.status.success() {
            return Ok(None);
        }
        let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
        return Ok(if s.is_empty() { None } else { Some(PathBuf::from(s)) });
    }

    #[cfg(target_os = "linux")]
    {
        let _modal_guard = crate::window::enter_modal_dialog();
        let mut cmd = Command::new("zenity");
        cmd.args(["--file-selection", "--directory"]);
        if let Some(t) = title {
            cmd.arg(format!("--title={t}"));
        }
        let out = cmd.output().map_err(|_| {
            LukitError::InvalidPluginAction("Linux 目录选择框需要安装 zenity".into())
        })?;
        if !out.status.success() {
            return Ok(None);
        }
        let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
        return Ok(if s.is_empty() { None } else { Some(PathBuf::from(s)) });
    }

    #[allow(unreachable_code)]
    Ok(None)
}


/// 多选打开文件对话框（`multiple = false` 时退化为单文件选择）
pub(crate) fn pick_open_files(
    title: Option<&str>,
    filters: &[FileDialogFilter],
    multiple: bool,
) -> LukitResult<Vec<PathBuf>> {
    if !multiple {
        return Ok(pick_open_file(title, filters)?.into_iter().collect());
    }
    #[cfg(target_os = "windows")]
    {
        use windows_sys::Win32::UI::Controls::Dialogs::{
            GetOpenFileNameW, OFN_ALLOWMULTISELECT, OFN_EXPLORER, OFN_FILEMUSTEXIST,
            OFN_NOCHANGEDIR, OFN_PATHMUSTEXIST, OPENFILENAMEW,
        };
        let _modal_guard = crate::window::enter_modal_dialog();
        let mut buffer = vec![0u16; 65536];
        let filter_w = build_win_filter(filters);
        let title_w = title.map(to_wide_null);
        let mut ofn: OPENFILENAMEW = unsafe { std::mem::zeroed() };
        ofn.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
        ofn.hwndOwner = crate::window::active_dialog_owner_hwnd();
        ofn.lpstrFilter = filter_w.as_ptr();
        ofn.lpstrFile = buffer.as_mut_ptr();
        ofn.nMaxFile = buffer.len() as u32;
        ofn.lpstrTitle = title_w.as_ref().map_or(std::ptr::null(), |v| v.as_ptr());
        ofn.Flags = OFN_FILEMUSTEXIST
            | OFN_PATHMUSTEXIST
            | OFN_NOCHANGEDIR
            | OFN_ALLOWMULTISELECT
            | OFN_EXPLORER;
        if unsafe { GetOpenFileNameW(&mut ofn) } == 0 {
            return Ok(Vec::new());
        }
        // Windows 多选返回双 null 结尾的列表：若仅 1 个文件则直接是完整路径；否则第 1 项为目录，后续为文件名
        let mut parts = Vec::new();
        let mut start = 0usize;
        while start < buffer.len() {
            if buffer[start] == 0 {
                break;
            }
            let rel_end = buffer[start..].iter().position(|&c| c == 0).unwrap_or(0);
            parts.push(String::from_utf16_lossy(&buffer[start..start + rel_end]));
            start += rel_end + 1;
        }
        if parts.is_empty() {
            return Ok(Vec::new());
        }
        if parts.len() == 1 {
            return Ok(vec![PathBuf::from(&parts[0])]);
        }
        let dir = PathBuf::from(&parts[0]);
        return Ok(parts[1..].iter().map(|name| dir.join(name)).collect());
    }
    #[cfg(target_os = "macos")]
    {
        let _modal_guard = crate::window::enter_modal_dialog();
        let prompt = title.unwrap_or("选择文件").replace('"', "\\\"");
        let script = format!(
            r#"set picked to choose file with prompt "{prompt}" with multiple selections allowed
set out to ""
repeat with f in picked
  set out to out & POSIX path of f & linefeed
end repeat
return out"#
        );
        let out = Command::new("osascript").args(["-e", &script]).output()?;
        if !out.status.success() {
            return Ok(Vec::new());
        }
        return Ok(String::from_utf8_lossy(&out.stdout)
            .lines()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
            .collect());
    }
    #[cfg(target_os = "linux")]
    {
        let _modal_guard = crate::window::enter_modal_dialog();
        let mut cmd = Command::new("zenity");
        cmd.args(["--file-selection", "--multiple", "--separator=\n"]);
        if let Some(t) = title {
            cmd.arg(format!("--title={t}"));
        }
        for f in filters {
            let pats = f
                .extensions
                .iter()
                .map(|e| format!("*.{e}"))
                .collect::<Vec<_>>()
                .join(" ");
            cmd.arg(format!("--file-filter={} | {}", f.name, pats));
        }
        let out = cmd.output().map_err(|_| {
            LukitError::InvalidPluginAction("Linux 文件选择框需要安装 zenity".into())
        })?;
        if !out.status.success() {
            return Ok(Vec::new());
        }
        return Ok(String::from_utf8_lossy(&out.stdout)
            .lines()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
            .collect());
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
    {
        let _ = (title, filters);
        Ok(Vec::new())
    }
}
