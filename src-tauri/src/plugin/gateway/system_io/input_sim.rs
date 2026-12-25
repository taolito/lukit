use std::time::Duration;

use tauri::{AppHandle, Manager};

use crate::error::{LukitError, LukitResult};
use crate::window;

/// 同步切回主 UI 线程关闭插件窗并隐藏主启动器，杜绝 Tokio 工作线程直接调用 Win32 ShowWindow/hide 与消息循环竞态。
/// 返回隐藏前是否有主窗口或插件窗口处于可见状态，便于调用方按需决定是否等待合成器刷新。
pub(in crate::plugin::gateway) fn hide_windows_on_main_thread_sync(app: &AppHandle, plugin_id: Option<&str>) -> bool {
    let (tx, rx) = std::sync::mpsc::sync_channel::<bool>(1);
    let app_for_main = app.clone();
    let pid_owned = plugin_id.map(str::to_string);
    if app
        .run_on_main_thread(move || {
            let mut any_visible = app_for_main
                .get_webview_window(window::MAIN_WINDOW_LABEL)
                .and_then(|w| w.is_visible().ok())
                .unwrap_or(false);
            if let Some(pid) = pid_owned.as_deref() {
                if let Ok(closed) = window::close_plugin_windows(&app_for_main, pid, None) {
                    if closed > 0 {
                        any_visible = true;
                    }
                }
            }
            if any_visible {
                let _ = window::hide_launcher(&app_for_main);
            }
            let _ = tx.send(any_visible);
        })
        .is_ok()
    {
        rx.recv_timeout(Duration::from_millis(300)).unwrap_or(false)
    } else {
        let mut any_visible = app
            .get_webview_window(window::MAIN_WINDOW_LABEL)
            .and_then(|w| w.is_visible().ok())
            .unwrap_or(false);
        if let Some(pid) = plugin_id {
            if let Ok(closed) = window::close_plugin_windows(app, pid, None) {
                if closed > 0 {
                    any_visible = true;
                }
            }
        }
        if any_visible {
            let _ = window::hide_launcher(app);
        }
        any_visible
    }
}

/// 同步切回主 UI 线程归还系统前景焦点给上一个外部输入框（用于钉住窗口下的保窗粘贴）
pub(in crate::plugin::gateway) fn restore_external_foreground_on_main_thread_sync(app: &AppHandle) -> bool {
    let (tx, rx) = std::sync::mpsc::sync_channel::<bool>(1);
    if app
        .run_on_main_thread(move || {
            let ok = window::restore_external_foreground_window();
            let _ = tx.send(ok);
        })
        .is_ok()
    {
        rx.recv_timeout(Duration::from_millis(300)).unwrap_or(false)
    } else {
        window::restore_external_foreground_window()
    }
}

/// 跨平台模拟系统粘贴按键（Ctrl+V / Cmd+V）
pub(in crate::plugin::gateway) fn simulate_paste() -> LukitResult<()> {
    #[cfg(target_os = "windows")]
    {
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
            SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, VK_CONTROL,
            VK_V,
        };

        let make_key = |vk: u16, flags: u32| INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: vk,
                    wScan: 0,
                    dwFlags: flags,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        };

        let inputs = [
            make_key(VK_CONTROL, 0),
            make_key(VK_V, 0),
            make_key(VK_V, KEYEVENTF_KEYUP),
            make_key(VK_CONTROL, KEYEVENTF_KEYUP),
        ];
        let sent = unsafe {
            SendInput(
                inputs.len() as u32,
                inputs.as_ptr(),
                std::mem::size_of::<INPUT>() as i32,
            )
        };
        if sent != inputs.len() as u32 {
            return Err(LukitError::InvalidPluginAction(
                "模拟粘贴按键发送未完整执行".into(),
            ));
        }
        return Ok(());
    }

    #[cfg(target_os = "macos")]
    {
        let status = Command::new("osascript")
            .args([
                "-e",
                r#"tell application "System Events" to keystroke "v" using command down"#,
            ])
            .status()?;
        if !status.success() {
            return Err(LukitError::InvalidPluginAction(
                "macOS 模拟粘贴失败，请检查辅助功能权限".into(),
            ));
        }
        return Ok(());
    }

    #[cfg(target_os = "linux")]
    {
        let status = Command::new("xdotool")
            .args(["key", "--clearmodifiers", "ctrl+v"])
            .status()
            .map_err(|_| {
                LukitError::InvalidPluginAction("Linux 自动粘贴需要安装 xdotool".into())
            })?;
        if !status.success() {
            return Err(LukitError::InvalidPluginAction("xdotool 粘贴执行失败".into()));
        }
        return Ok(());
    }

    #[allow(unreachable_code)]
    Err(LukitError::InvalidPluginAction(
        "当前平台不支持模拟粘贴".into(),
    ))
}

/// 跨平台模拟受控鼠标滚轮事件（供长截图自动滚动使用，需 input.simulate 权限）
pub(in crate::plugin::gateway) fn simulate_mouse_wheel(
    x: Option<i32>,
    y: Option<i32>,
    delta_y: i32,
    delta_x: i32,
) -> LukitResult<()> {
    let dy = delta_y.clamp(-2400, 2400);
    let dx = delta_x.clamp(-2400, 2400);
    if dy == 0 && dx == 0 {
        return Ok(());
    }

    #[cfg(target_os = "windows")]
    {
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
            SendInput, INPUT, INPUT_0, INPUT_MOUSE, MOUSEEVENTF_HWHEEL, MOUSEEVENTF_WHEEL,
            MOUSEINPUT,
        };
        use windows_sys::Win32::UI::WindowsAndMessaging::SetCursorPos;

        unsafe {
            if let (Some(px), Some(py)) = (x, y) {
                let _ = SetCursorPos(px, py);
            }
            let mut inputs: Vec<INPUT> = Vec::with_capacity(2);
            if dy != 0 {
                inputs.push(INPUT {
                    r#type: INPUT_MOUSE,
                    Anonymous: INPUT_0 {
                        mi: MOUSEINPUT {
                            dx: 0,
                            dy: 0,
                            mouseData: dy as u32,
                            dwFlags: MOUSEEVENTF_WHEEL,
                            time: 0,
                            dwExtraInfo: 0,
                        },
                    },
                });
            }
            if dx != 0 {
                inputs.push(INPUT {
                    r#type: INPUT_MOUSE,
                    Anonymous: INPUT_0 {
                        mi: MOUSEINPUT {
                            dx: 0,
                            dy: 0,
                            mouseData: dx as u32,
                            dwFlags: MOUSEEVENTF_HWHEEL,
                            time: 0,
                            dwExtraInfo: 0,
                        },
                    },
                });
            }
            let sent = SendInput(
                inputs.len() as u32,
                inputs.as_ptr(),
                std::mem::size_of::<INPUT>() as i32,
            );
            if sent != inputs.len() as u32 {
                return Err(LukitError::InvalidPluginAction(
                    "模拟鼠标滚轮事件未能完整发送".into(),
                ));
            }
        }
        return Ok(());
    }

    #[cfg(not(target_os = "windows"))]
    {
        let _ = (x, y, dy, dx);
        Err(LukitError::InvalidPluginAction(
            "当前平台暂不支持模拟鼠标滚轮注入".into(),
        ))
    }
}
