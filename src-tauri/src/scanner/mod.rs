pub mod icon;
pub mod watcher;
use std::process::{Command, Stdio};

use serde::{Deserialize, Serialize};

use crate::error::{LukitError, LukitResult};

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "windows")]
mod windows;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScannedApp {
    pub id: String,
    pub name: String,
    pub exec: String,
    pub args: Vec<String>,
    pub working_dir: Option<String>,
    pub icon_path: Option<String>,
    pub description: String,
    pub aliases: Vec<String>,
}

/// 跨平台应用扫描入口（通过 cfg 条件编译隔离平台实现）
pub fn scan_installed_apps() -> Vec<ScannedApp> {
    #[cfg(target_os = "linux")]
    {
        linux::scan_apps()
    }
    #[cfg(target_os = "macos")]
    {
        macos::scan_apps()
    }
    #[cfg(target_os = "windows")]
    {
        windows::scan_apps()
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
    {
        Vec::new()
    }
}

/// 跨平台独立进程启动应用（不阻塞 Lukit 宿主）
pub fn launch_app(exec: &str, args: &[String], working_dir: Option<&str>) -> LukitResult<()> {
    #[cfg(target_os = "macos")]
    {
        let mut cmd = if exec.ends_with(".app") {
            let mut c = Command::new("open");
            c.arg("-a").arg(exec);
            if !args.is_empty() {
                c.arg("--args").args(args);
            }
            c
        } else {
            let mut c = Command::new(exec);
            c.args(args);
            c
        };
        if let Some(dir) = working_dir {
            cmd.current_dir(dir);
        }
        cmd.stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| LukitError::LaunchFailed {
                exec: exec.to_string(),
                reason: e.to_string(),
            })?;
        Ok(())
    }

    #[cfg(target_os = "windows")]
    {
        // 直接通过原生 Win32 ShellExecuteW("open") 启动，免去 cmd.exe /C start 中转开销
        let params_str = join_windows_args(args);
        let ret = shell_execute_windows("open", exec, &params_str, working_dir);
        if ret > 32 {
            return Ok(());
        }
        // 兜底：部分 shell:AppsFolder URI 在极少数环境下回退 explorer.exe
        if exec.starts_with("shell:") {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            Command::new("explorer.exe")
                .arg(exec)
                .creation_flags(CREATE_NO_WINDOW)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .map_err(|e| LukitError::LaunchFailed {
                    exec: exec.to_string(),
                    reason: e.to_string(),
                })?;
            return Ok(());
        }
        return Err(LukitError::LaunchFailed {
            exec: exec.to_string(),
            reason: format!("启动应用失败（ShellExecuteW 错误码 {ret}）"),
        });
    }

    #[cfg(target_os = "linux")]
    {
        let mut cmd = Command::new(exec);
        cmd.args(args);
        if let Some(dir) = working_dir {
            cmd.current_dir(dir);
        }
        cmd.stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| LukitError::LaunchFailed {
                exec: exec.to_string(),
                reason: e.to_string(),
            })?;
        Ok(())
    }

    #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
    {
        let _ = (args, working_dir);
        Err(LukitError::LaunchFailed {
            exec: exec.to_string(),
            reason: "Unsupported target OS".to_string(),
        })
    }
}

/// 拼接 Windows ShellExecuteW 参数字符串（自动为含空格/引号的参数加引号）
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub fn join_windows_args(args: &[String]) -> String {
    args.iter()
        .map(|arg| {
            if arg.is_empty() || arg.contains([' ', '\t', '"']) {
                format!("\"{}\"", arg.replace('"', "\\\""))
            } else {
                arg.clone()
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// 从 AppxManifest.xml 提取指定 Application Id 的 Executable 属性（供 UWP/MSIX 提权定位真实 .exe）
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub fn extract_appx_executable(xml: &str, entry_id: &str) -> Option<String> {
    let scope = if !entry_id.is_empty() {
        let marker = format!("Id=\"{entry_id}\"");
        xml.find(&marker).map(|pos| &xml[pos..]).unwrap_or(xml)
    } else {
        xml
    };
    let tag_end = scope.find('>').unwrap_or(scope.len());
    let tag = &scope[..tag_end];
    let key = "Executable=\"";
    let start = tag.find(key)? + key.len();
    let rest = &tag[start..];
    let end = rest.find('"')?;
    let val = rest[..end].trim();
    if val.is_empty() {
        None
    } else {
        Some(val.to_string())
    }
}

/// 纯 Rust 极速解析 Windows .lnk (MS-SHLLINK) 二进制快捷方式，耗时 < 0.1ms，免去启动 PowerShell
/// 返回 `(TargetPath, Arguments, WorkingDirectory)`
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub fn parse_lnk_bytes(data: &[u8]) -> Option<(String, String, String)> {
    if data.len() < 76 {
        return None;
    }
    let header_size = u32::from_le_bytes(data[0..4].try_into().ok()?);
    if header_size != 0x4C {
        return None;
    }
    let flags = u32::from_le_bytes(data[20..24].try_into().ok()?);
    let has_id_list = (flags & 0x01) != 0;
    let has_link_info = (flags & 0x02) != 0;
    let has_name = (flags & 0x04) != 0;
    let has_rel_path = (flags & 0x08) != 0;
    let has_work_dir = (flags & 0x10) != 0;
    let has_args = (flags & 0x20) != 0;
    let is_unicode = (flags & 0x80) != 0;

    let mut pos = 76usize;

    // 1. 跳过 LinkTargetIDList
    if has_id_list {
        if pos + 2 > data.len() {
            return None;
        }
        let id_list_size = u16::from_le_bytes(data[pos..pos + 2].try_into().ok()?) as usize;
        pos = pos.checked_add(2 + id_list_size)?;
        if pos > data.len() {
            return None;
        }
    }

    // 2. 解析 LinkInfo 提取 LocalBasePath + CommonPathSuffix
    let mut target_path = String::new();
    if has_link_info {
        if pos + 4 > data.len() {
            return None;
        }
        let link_info_size = u32::from_le_bytes(data[pos..pos + 4].try_into().ok()?) as usize;
        let link_info_end = pos.checked_add(link_info_size)?;
        if link_info_size >= 28 && link_info_end <= data.len() {
            let li = &data[pos..link_info_end];
            let li_header_size = u32::from_le_bytes(li[4..8].try_into().ok()?) as usize;
            let li_flags = u32::from_le_bytes(li[8..12].try_into().ok()?);
            let has_volume_and_local = (li_flags & 0x01) != 0;

            if has_volume_and_local {
                let mut base = String::new();
                let mut suffix = String::new();
                if li_header_size >= 0x24 && li.len() >= 36 {
                    let base_off_u = u32::from_le_bytes(li[28..32].try_into().ok()?) as usize;
                    let suf_off_u = u32::from_le_bytes(li[32..36].try_into().ok()?) as usize;
                    if base_off_u > 0 && base_off_u < li.len() {
                        base = read_utf16le_z(&li[base_off_u..]);
                    }
                    if suf_off_u > 0 && suf_off_u < li.len() {
                        suffix = read_utf16le_z(&li[suf_off_u..]);
                    }
                }
                if base.is_empty() {
                    let base_off = u32::from_le_bytes(li[16..20].try_into().ok()?) as usize;
                    let suf_off = u32::from_le_bytes(li[24..28].try_into().ok()?) as usize;
                    if base_off > 0 && base_off < li.len() {
                        base = read_ansi_z(&li[base_off..]);
                    }
                    if suf_off > 0 && suf_off < li.len() {
                        suffix = read_ansi_z(&li[suf_off..]);
                    }
                }
                if !base.is_empty() {
                    target_path = if suffix.is_empty() {
                        base
                    } else {
                        format!("{base}{suffix}")
                    };
                }
            }
        }
        pos = link_info_end;
    }

    // 3. 顺序读取 StringData（NAME, RELATIVE_PATH, WORKING_DIR, COMMAND_LINE_ARGUMENTS）
    let mut read_string_data = |present: bool| -> Option<String> {
        if !present {
            return Some(String::new());
        }
        if pos + 2 > data.len() {
            return None;
        }
        let count = u16::from_le_bytes(data[pos..pos + 2].try_into().ok()?) as usize;
        pos += 2;
        if is_unicode {
            let byte_len = count.checked_mul(2)?;
            if pos + byte_len > data.len() {
                return None;
            }
            let units: Vec<u16> = data[pos..pos + byte_len]
                .chunks_exact(2)
                .map(|c| u16::from_le_bytes([c[0], c[1]]))
                .collect();
            pos += byte_len;
            Some(String::from_utf16_lossy(&units))
        } else {
            if pos + count > data.len() {
                return None;
            }
            let s = String::from_utf8_lossy(&data[pos..pos + count]).to_string();
            pos += count;
            Some(s)
        }
    };

    let _name = read_string_data(has_name)?;
    let _rel_path = read_string_data(has_rel_path)?;
    let work_dir = read_string_data(has_work_dir)?.trim().to_string();
    let args = read_string_data(has_args)?.trim().to_string();

    let target = target_path.trim().to_string();
    if target.is_empty() {
        return None;
    }
    Some((target, args, work_dir))
}

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn read_ansi_z(slice: &[u8]) -> String {
    let end = slice.iter().position(|&b| b == 0).unwrap_or(slice.len());
    String::from_utf8_lossy(&slice[..end]).to_string()
}

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn read_utf16le_z(slice: &[u8]) -> String {
    let mut units = Vec::new();
    for chunk in slice.chunks_exact(2) {
        let u = u16::from_le_bytes([chunk[0], chunk[1]]);
        if u == 0 {
            break;
        }
        units.push(u);
    }
    String::from_utf16_lossy(&units)
}

#[cfg(target_os = "windows")]
fn shell_execute_windows(verb: &str, file: &str, params: &str, working_dir: Option<&str>) -> isize {
    use windows_sys::Win32::System::Com::{
        CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE,
    };
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

    let com_hr = unsafe {
        CoInitializeEx(
            std::ptr::null(),
            (COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) as u32,
        )
    };
    let com_initialized = com_hr >= 0;

    let verb_w = to_wide_null(verb);
    let file_w = to_wide_null(file);
    let params_w = if params.is_empty() {
        None
    } else {
        Some(to_wide_null(params))
    };
    let dir_w = working_dir
        .filter(|d| !d.trim().is_empty() && std::path::Path::new(d).exists())
        .map(to_wide_null);

    let ret = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            verb_w.as_ptr(),
            file_w.as_ptr(),
            params_w.as_ref().map_or(std::ptr::null(), |v| v.as_ptr()),
            dir_w.as_ref().map_or(std::ptr::null(), |v| v.as_ptr()),
            SW_SHOWNORMAL,
        )
    } as isize;

    if com_initialized {
        unsafe {
            CoUninitialize();
        }
    }
    ret
}

#[cfg(target_os = "windows")]
fn to_wide_null(s: &str) -> Vec<u16> {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    OsStr::new(s)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

#[cfg(target_os = "windows")]
fn resolve_lnk_shortcut(lnk_path: &str) -> Option<(String, String, String)> {
    use std::collections::HashMap;
    use std::sync::{OnceLock, RwLock};
    static LNK_CACHE: OnceLock<RwLock<HashMap<String, Option<(String, String, String)>>>> =
        OnceLock::new();
    let cache = LNK_CACHE.get_or_init(|| RwLock::new(HashMap::new()));
    if let Ok(guard) = cache.read() {
        if let Some(hit) = guard.get(lnk_path) {
            return hit.clone();
        }
    }

    // 优先纯 Rust 解析 .lnk，耗时 < 0.1ms，免去拉起 PowerShell
    if let Ok(bytes) = std::fs::read(lnk_path) {
        if let Some(parsed) = parse_lnk_bytes(&bytes) {
            if std::path::Path::new(&parsed.0).exists() {
                if let Ok(mut guard) = cache.write() {
                    guard.insert(lnk_path.to_string(), Some(parsed.clone()));
                }
                return Some(parsed);
            }
        }
    }

    // 罕见兜底（如 MSI Advertised Shortcut）：回退 PowerShell WScript.Shell
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    let script = r#"[Console]::OutputEncoding = [System.Text.Encoding]::UTF8; $s = (New-Object -ComObject WScript.Shell).CreateShortcut($env:LUKIT_LNK_PATH); [PSCustomObject]@{ Target = $s.TargetPath; Args = $s.Arguments; WorkDir = $s.WorkingDirectory } | ConvertTo-Json -Compress"#;
    let out = Command::new("powershell.exe")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-WindowStyle",
            "Hidden",
            "-Command",
            script,
        ])
        .env("LUKIT_LNK_PATH", lnk_path)
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let raw = String::from_utf8_lossy(&out.stdout);
    let trimmed = raw.trim().trim_start_matches('\u{feff}');
    let val: serde_json::Value = serde_json::from_str(trimmed).ok()?;
    let target = val.get("Target")?.as_str()?.trim().to_string();
    if target.is_empty() {
        return None;
    }
    let args = val
        .get("Args")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    let workdir = val
        .get("WorkDir")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    Some((target, args, workdir))
}

#[cfg(target_os = "windows")]
fn resolve_uwp_executable_path(aumid: &str) -> Option<String> {
    use std::collections::HashMap;
    use std::sync::{OnceLock, RwLock};
    static UWP_EXE_CACHE: OnceLock<RwLock<HashMap<String, Option<String>>>> = OnceLock::new();
    let cache = UWP_EXE_CACHE.get_or_init(|| RwLock::new(HashMap::new()));
    if let Ok(guard) = cache.read() {
        if let Some(hit) = guard.get(aumid) {
            return hit.clone();
        }
    }

    let resolved = resolve_uwp_executable_path_uncached(aumid);
    if let Ok(mut guard) = cache.write() {
        guard.insert(aumid.to_string(), resolved.clone());
    }
    resolved
}

#[cfg(target_os = "windows")]
fn resolve_uwp_executable_path_uncached(aumid: &str) -> Option<String> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    let (pfn, entry_id) = aumid.split_once('!').unwrap_or((aumid, ""));
    let pfn_lower = pfn.to_ascii_lowercase();
    if pfn_lower.starts_with("microsoft.windowsterminal") {
        return Some("wt.exe".to_string());
    }
    if pfn_lower.starts_with("microsoft.windowsnotepad") {
        return Some("notepad.exe".to_string());
    }

    let script = r#"[Console]::OutputEncoding = [System.Text.Encoding]::UTF8; $pkg = Get-AppxPackage | Where-Object { $_.PackageFamilyName -eq $env:LUKIT_PFN } | Select-Object -First 1; if ($pkg -and $pkg.InstallLocation) { Write-Output $pkg.InstallLocation }"#;
    let out = Command::new("powershell.exe")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-WindowStyle",
            "Hidden",
            "-Command",
            script,
        ])
        .env("LUKIT_PFN", pfn)
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let install_dir = String::from_utf8_lossy(&out.stdout)
        .trim()
        .trim_start_matches('\u{feff}')
        .to_string();
    if install_dir.is_empty() {
        return None;
    }
    let manifest_path = std::path::Path::new(&install_dir).join("AppxManifest.xml");
    let xml = std::fs::read_to_string(&manifest_path).ok()?;
    let rel_exe = extract_appx_executable(&xml, entry_id)?;
    let full = std::path::Path::new(&install_dir).join(rel_exe);
    if full.exists() {
        Some(full.to_string_lossy().to_string())
    } else {
        None
    }
}

/// 跨平台以管理员/提权身份启动目标应用（Windows 原生 STA COM + ShellExecuteW("runas")，支持 .lnk 解析与 MSIX/Store 应用）
pub fn launch_app_as_admin(
    exec: &str,
    args: &[String],
    working_dir: Option<&str>,
) -> LukitResult<()> {
    #[cfg(target_os = "windows")]
    {

        let mut target_exec = exec.to_string();
        let mut params_str = join_windows_args(args);
        let mut effective_dir = working_dir.map(str::to_string);

        // 1. 解析 .lnk 快捷方式，避免 ShellExecuteW("runas", "*.lnk") 在部分系统上返回 SE_ERR_NOASSOC(31)
        if exec.to_ascii_lowercase().ends_with(".lnk") {
            if let Some((lnk_target, lnk_args, lnk_dir)) = resolve_lnk_shortcut(exec) {
                target_exec = lnk_target;
                if !lnk_args.is_empty() {
                    if params_str.is_empty() {
                        params_str = lnk_args;
                    } else {
                        params_str = format!("{lnk_args} {params_str}");
                    }
                }
                if effective_dir.as_deref().unwrap_or("").trim().is_empty() && !lnk_dir.is_empty() {
                    effective_dir = Some(lnk_dir);
                }
            }
        }
        // 2. 解析 Microsoft Store / MSIX (shell:AppsFolder\<AUMID>) 为真实可执行文件
        else if let Some(aumid) = exec
            .strip_prefix("shell:AppsFolder\\")
            .or_else(|| exec.strip_prefix("SHELL:AppsFolder\\"))
        {
            if let Some(resolved_exe) = resolve_uwp_executable_path(aumid) {
                target_exec = resolved_exe;
            } else {
                return Err(LukitError::LaunchFailed {
                    exec: exec.to_string(),
                    reason: "该 Microsoft Store (UWP) 应用受系统沙箱限制，不支持管理员提权启动"
                        .to_string(),
                });
            }
        }

        let ret = shell_execute_windows("runas", &target_exec, &params_str, effective_dir.as_deref());

        if ret <= 32 {
            let reason = match ret {
                2 | 3 => "找不到目标可执行文件或路径无效".to_string(),
                5 => "已取消管理员 UAC 授权或权限不足".to_string(),
                31 => "目标文件类型不支持管理员提权打开".to_string(),
                _ => format!("管理员提权启动失败（错误码 {ret}）"),
            };
            return Err(LukitError::LaunchFailed {
                exec: target_exec,
                reason,
            });
        }
        return Ok(());
    }

    #[cfg(target_os = "macos")]
    {
        let mut parts = vec![exec.to_string()];
        parts.extend(args.iter().cloned());
        let shell_cmd = parts
            .iter()
            .map(|p| format!("'{}'", p.replace('\'', "'\\''")))
            .collect::<Vec<_>>()
            .join(" ");
        let script = format!(
            "do shell script \"{}\" with administrator privileges",
            shell_cmd.replace('\\', "\\\\").replace('"', "\\\"")
        );
        Command::new("osascript")
            .args(["-e", &script])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| LukitError::LaunchFailed {
                exec: exec.to_string(),
                reason: e.to_string(),
            })?;
        return Ok(());
    }

    #[cfg(target_os = "linux")]
    {
        let mut cmd = Command::new("pkexec");
        cmd.arg(exec).args(args);
        if let Some(dir) = working_dir {
            cmd.current_dir(dir);
        }
        cmd.stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| LukitError::LaunchFailed {
                exec: exec.to_string(),
                reason: format!("Linux 管理员启动需要 pkexec：{e}"),
            })?;
        return Ok(());
    }

    #[allow(unreachable_code)]
    Err(LukitError::LaunchFailed {
        exec: exec.to_string(),
        reason: "Unsupported target OS".to_string(),
    })
}

#[cfg(test)]
mod launch_tests {
    use super::*;

    #[test]
    fn test_join_windows_args_quoting() {
        let args = vec![
            "--flag".to_string(),
            r"C:\Program Files\Test App".to_string(),
            r#"say "hi""#.to_string(),
        ];
        assert_eq!(
            join_windows_args(&args),
            r#"--flag "C:\Program Files\Test App" "say \"hi\"""#
        );
    }

    #[test]
    fn test_extract_appx_executable() {
        let xml = r#"<Applications><Application Id="App" Executable="WindowsTerminal.exe" EntryPoint="Windows.FullTrustApplication"/></Applications>"#;
        assert_eq!(
            extract_appx_executable(xml, "App").as_deref(),
            Some("WindowsTerminal.exe")
        );
    }

    #[test]
    fn test_parse_lnk_bytes_fast() {
        let mut buf = vec![0u8; 76];
        buf[0..4].copy_from_slice(&0x4Cu32.to_le_bytes());
        let flags: u32 = 0x02 | 0x10 | 0x20 | 0x80;
        buf[20..24].copy_from_slice(&flags.to_le_bytes());

        let mut target = br"C:\Program Files\JetBrains\idea64.exe".to_vec();
        target.push(0);
        let li_size = (28 + target.len()) as u32;
        let mut li = vec![0u8; li_size as usize];
        li[0..4].copy_from_slice(&li_size.to_le_bytes());
        li[4..8].copy_from_slice(&28u32.to_le_bytes());
        li[8..12].copy_from_slice(&1u32.to_le_bytes());
        li[16..20].copy_from_slice(&28u32.to_le_bytes());
        li[28..].copy_from_slice(&target);
        buf.extend_from_slice(&li);

        let push_u16_str = |out: &mut Vec<u8>, s: &str| {
            let units: Vec<u16> = s.encode_utf16().collect();
            out.extend_from_slice(&(units.len() as u16).to_le_bytes());
            for u in units {
                out.extend_from_slice(&u.to_le_bytes());
            }
        };
        push_u16_str(&mut buf, r"C:\Program Files\JetBrains");
        push_u16_str(&mut buf, "--project demo");

        let parsed = parse_lnk_bytes(&buf).expect("should parse .lnk");
        assert_eq!(parsed.0, r"C:\Program Files\JetBrains\idea64.exe");
        assert_eq!(parsed.1, "--project demo");
        assert_eq!(parsed.2, r"C:\Program Files\JetBrains");
    }
}
