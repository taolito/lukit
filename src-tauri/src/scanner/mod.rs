pub mod icon;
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
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;

        let mut cmd = if exec.starts_with("shell:") {
            let mut c = Command::new("explorer.exe");
            c.arg(exec).creation_flags(CREATE_NO_WINDOW);
            c
        } else {
            let mut c = Command::new("cmd");
            c.args(["/C", "start", "", exec])
                .args(args)
                .creation_flags(CREATE_NO_WINDOW);
            c
        };
        if let Some(dir) = working_dir {
            if std::path::Path::new(dir).exists() {
                cmd.current_dir(dir);
            }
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
        use windows_sys::Win32::System::Com::{
            CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE,
        };
        use windows_sys::Win32::UI::Shell::ShellExecuteW;
        use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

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

        // 在当前线程初始化 STA COM（ShellExecuteW 依赖 STA COM 才能正确处理 runas 与 Shell 扩展）
        let com_hr = unsafe {
            CoInitializeEx(
                std::ptr::null(),
                (COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) as u32,
            )
        };
        let com_initialized = com_hr >= 0;

        let verb_w = to_wide_null("runas");
        let file_w = to_wide_null(&target_exec);
        let params_w = if params_str.is_empty() {
            None
        } else {
            Some(to_wide_null(&params_str))
        };
        let dir_w = effective_dir
            .as_deref()
            .filter(|d| !d.trim().is_empty() && std::path::Path::new(d).exists())
            .map(to_wide_null);

        let ret = unsafe {
            ShellExecuteW(
                std::ptr::null_mut(),
                verb_w.as_ptr(),
                file_w.as_ptr(),
                params_w
                    .as_ref()
                    .map_or(std::ptr::null(), |v| v.as_ptr()),
                dir_w.as_ref().map_or(std::ptr::null(), |v| v.as_ptr()),
                SW_SHOWNORMAL,
            )
        } as isize;

        if com_initialized {
            unsafe {
                CoUninitialize();
            }
        }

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
}
