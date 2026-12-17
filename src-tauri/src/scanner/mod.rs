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

#[cfg(target_os = "windows")]
fn to_wide_null(s: &str) -> Vec<u16> {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    OsStr::new(s)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

/// 跨平台以管理员/提权身份启动目标应用（Windows 原生 UAC ShellExecuteW("runas")）
pub fn launch_app_as_admin(
    exec: &str,
    args: &[String],
    working_dir: Option<&str>,
) -> LukitResult<()> {
    #[cfg(target_os = "windows")]
    {
        use windows_sys::Win32::UI::Shell::ShellExecuteW;
        use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

        let verb_w = to_wide_null("runas");
        let file_w = to_wide_null(exec);
        let params_str = join_windows_args(args);
        let params_w = if params_str.is_empty() {
            None
        } else {
            Some(to_wide_null(&params_str))
        };
        let dir_w = working_dir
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

        if ret <= 32 {
            return Err(LukitError::LaunchFailed {
                exec: exec.to_string(),
                reason: format!("管理员提权启动失败或已取消授权（错误码 {ret}）"),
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
}
