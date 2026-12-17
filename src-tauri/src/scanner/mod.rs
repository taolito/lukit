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
