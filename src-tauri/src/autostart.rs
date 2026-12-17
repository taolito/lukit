use std::path::Path;

use crate::error::{LukitError, LukitResult};

pub const AUTOSTART_ARG: &str = "--autostart";
#[cfg(target_os = "windows")]
const WINDOWS_RUN_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
#[cfg(target_os = "windows")]
const WINDOWS_RUN_VALUE: &str = "Lukit";

/// 构造 Windows 注册表 Run 启动命令（带双引号路径与 --autostart 静默驻留参数）
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub fn build_windows_run_value(exe_path: &Path) -> String {
    format!("\"{}\" {}", exe_path.display(), AUTOSTART_ARG)
}

/// 构造 macOS LaunchAgent plist 内容
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub fn build_macos_launch_agent_plist(exe_path: &Path) -> String {
    let escaped = escape_xml(&exe_path.to_string_lossy());
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key>
  <string>com.lukit.launcher</string>
  <key>ProgramArguments</key>
  <array>
    <string>{escaped}</string>
    <string>{AUTOSTART_ARG}</string>
  </array>
  <key>RunAtLoad</key>
  <true/>
</dict>
</plist>
"#
    )
}

/// 构造 Linux XDG Autostart .desktop 内容
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub fn build_linux_desktop_entry(exe_path: &Path) -> String {
    format!(
        "[Desktop Entry]\nType=Application\nVersion=1.0\nName=Lukit\nComment=Local-first desktop launcher & toolbox\nExec=\"{}\" {}\nTerminal=false\nX-GNOME-Autostart-enabled=true\n",
        exe_path.display(),
        AUTOSTART_ARG
    )
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn escape_xml(input: &str) -> String {
    input
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

/// 查询当前系统级开机自启动是否已开启
pub fn is_autostart_enabled() -> bool {
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let Ok(out) = std::process::Command::new("reg")
            .args(["query", WINDOWS_RUN_KEY, "/v", WINDOWS_RUN_VALUE])
            .creation_flags(CREATE_NO_WINDOW)
            .output()
        else {
            return false;
        };
        return out.status.success();
    }

    #[cfg(target_os = "macos")]
    {
        return macos_plist_path().map(|p| p.exists()).unwrap_or(false);
    }

    #[cfg(target_os = "linux")]
    {
        return linux_desktop_path().map(|p| p.exists()).unwrap_or(false);
    }

    #[allow(unreachable_code)]
    false
}

/// 开启或关闭当前用户的系统开机自启动（无需管理员权限）
pub fn set_autostart_enabled(enabled: bool) -> LukitResult<bool> {
    let exe_path = std::env::current_exe().map_err(|e| {
        LukitError::Io(std::io::Error::other(format!(
            "无法解析 Lukit 可执行文件路径：{e}"
        )))
    })?;

    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;

        if enabled {
            let value = build_windows_run_value(&exe_path);
            let out = std::process::Command::new("reg")
                .args([
                    "add",
                    WINDOWS_RUN_KEY,
                    "/v",
                    WINDOWS_RUN_VALUE,
                    "/t",
                    "REG_SZ",
                    "/d",
                    &value,
                    "/f",
                ])
                .creation_flags(CREATE_NO_WINDOW)
                .output()?;
            if !out.status.success() {
                let stderr = String::from_utf8_lossy(&out.stderr);
                return Err(LukitError::Io(std::io::Error::other(format!(
                    "写入 Windows 开机自启动项失败：{}",
                    stderr.trim()
                ))));
            }
            return Ok(true);
        } else {
            let _ = std::process::Command::new("reg")
                .args(["delete", WINDOWS_RUN_KEY, "/v", WINDOWS_RUN_VALUE, "/f"])
                .creation_flags(CREATE_NO_WINDOW)
                .output()?;
            return Ok(false);
        }
    }

    #[cfg(target_os = "macos")]
    {
        let plist_path = macos_plist_path().ok_or_else(|| {
            LukitError::Io(std::io::Error::other("无法定位 macOS LaunchAgents 目录"))
        })?;
        if enabled {
            if let Some(parent) = plist_path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::write(&plist_path, build_macos_launch_agent_plist(&exe_path))?;
            return Ok(true);
        } else {
            if plist_path.exists() {
                std::fs::remove_file(&plist_path)?;
            }
            return Ok(false);
        }
    }

    #[cfg(target_os = "linux")]
    {
        let desktop_path = linux_desktop_path().ok_or_else(|| {
            LukitError::Io(std::io::Error::other("无法定位 XDG autostart 目录"))
        })?;
        if enabled {
            if let Some(parent) = desktop_path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::write(&desktop_path, build_linux_desktop_entry(&exe_path))?;
            return Ok(true);
        } else {
            if desktop_path.exists() {
                std::fs::remove_file(&desktop_path)?;
            }
            return Ok(false);
        }
    }

    #[allow(unreachable_code)]
    {
        let _ = (enabled, exe_path);
        Ok(false)
    }
}

#[cfg(target_os = "macos")]
fn macos_plist_path() -> Option<std::path::PathBuf> {
    dirs::home_dir().map(|h| h.join("Library/LaunchAgents/com.lukit.launcher.plist"))
}

#[cfg(target_os = "linux")]
fn linux_desktop_path() -> Option<std::path::PathBuf> {
    if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME") {
        let trimmed = xdg.trim();
        if !trimmed.is_empty() {
            return Some(std::path::PathBuf::from(trimmed).join("autostart/lukit.desktop"));
        }
    }
    dirs::home_dir().map(|h| h.join(".config/autostart/lukit.desktop"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn test_autostart_payload_builders() {
        let win_exe = PathBuf::from(r"C:\Program Files\Lukit\lukit.exe");
        assert_eq!(
            build_windows_run_value(&win_exe),
            "\"C:\\Program Files\\Lukit\\lukit.exe\" --autostart"
        );

        let mac_exe = PathBuf::from("/Applications/Lukit.app/Contents/MacOS/lukit");
        let plist = build_macos_launch_agent_plist(&mac_exe);
        assert!(plist.contains("com.lukit.launcher"));
        assert!(plist.contains("--autostart"));
        assert!(plist.contains("<true/>"));

        let linux_exe = PathBuf::from("/usr/bin/lukit");
        let desktop = build_linux_desktop_entry(&linux_exe);
        assert!(desktop.contains("Exec=\"/usr/bin/lukit\" --autostart"));
        assert!(desktop.contains("X-GNOME-Autostart-enabled=true"));
    }
}
