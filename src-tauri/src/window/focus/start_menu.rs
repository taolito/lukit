/// 判断进程可执行文件名是否属于 Windows 开始菜单 / 系统搜索 / Shell 浮层宿主
pub fn is_windows_start_menu_process_name(exe_path_or_name: &str) -> bool {
    let base = exe_path_or_name
        .rsplit(|c| c == '\\' || c == '/')
        .next()
        .unwrap_or(exe_path_or_name)
        .to_ascii_lowercase();
    matches!(
        base.as_str(),
        "startmenuexperiencehost.exe"
            | "searchhost.exe"
            | "searchapp.exe"
            | "searchui.exe"
            | "shellexperiencehost.exe"
    )
}

/// 使用 Windows 官方 IAppVisibility::IsLauncherVisible() COM 接口检测开始菜单是否处于打开状态
#[cfg(target_os = "windows")]
fn is_windows_start_menu_visible() -> bool {
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CLSCTX_ALL, COINIT_APARTMENTTHREADED,
    };
    use windows::Win32::UI::Shell::{AppVisibility, IAppVisibility};

    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        match CoCreateInstance::<_, IAppVisibility>(&AppVisibility, None, CLSCTX_ALL) {
            Ok(av) => av.IsLauncherVisible().map(|b| b.as_bool()).unwrap_or(false),
            Err(_) => false,
        }
    }
}

#[cfg(target_os = "windows")]
pub(super) unsafe fn is_windows_start_menu_hwnd(
    hwnd: windows_sys::Win32::Foundation::HWND,
) -> bool {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetClassNameW, GetWindowThreadProcessId};

    if hwnd.is_null() {
        return false;
    }
    let mut class_buf = [0u16; 128];
    let class_len = GetClassNameW(hwnd, class_buf.as_mut_ptr(), class_buf.len() as i32);
    let class_name = if class_len > 0 {
        String::from_utf16_lossy(&class_buf[..class_len as usize])
    } else {
        String::new()
    };

    let mut pid: u32 = 0;
    let _ = GetWindowThreadProcessId(hwnd, &mut pid);
    if pid == 0 {
        return false;
    }
    let proc_handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
    if !proc_handle.is_null() {
        let mut buf = [0u16; 512];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(proc_handle, 0, buf.as_mut_ptr(), &mut len) != 0;
        CloseHandle(proc_handle);
        if ok && len > 0 {
            let exe_path = String::from_utf16_lossy(&buf[..len as usize]);
            if is_windows_start_menu_process_name(&exe_path) {
                return true;
            }
            let base = exe_path
                .rsplit(|c| c == '\\' || c == '/')
                .next()
                .unwrap_or(&exe_path)
                .to_ascii_lowercase();
            if base == "explorer.exe" {
                return matches!(
                    class_name.as_str(),
                    "Shell_TrayWnd"
                        | "Shell_SecondaryTrayWnd"
                        | "Xaml_WindowedPopupClass"
                        | "TopLevelWindowForOverflowXamlIsland"
                        | "NotifyIconOverflowWindow"
                );
            }
            return false;
        }
    }

    matches!(
        class_name.as_str(),
        "Windows.UI.Core.CoreWindow"
            | "Xaml_WindowedPopupClass"
            | "TopLevelWindowForOverflowXamlIsland"
    )
}

#[cfg(target_os = "windows")]
unsafe fn is_any_modifier_key_down() -> bool {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        GetAsyncKeyState, VK_CONTROL, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT,
    };
    for vk in [VK_CONTROL, VK_MENU, VK_SHIFT, VK_LWIN, VK_RWIN] {
        if (GetAsyncKeyState(vk as i32) as u16 & 0x8000) != 0 {
            return true;
        }
    }
    false
}

#[cfg(target_os = "windows")]
unsafe fn send_paired_key_tap(vk: u16, extended: bool) {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_EXTENDEDKEY,
        KEYEVENTF_KEYUP,
    };
    let down_flags = if extended { KEYEVENTF_EXTENDEDKEY } else { 0 };
    let up_flags = down_flags | KEYEVENTF_KEYUP;
    let inputs = [
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: vk,
                    wScan: 0,
                    dwFlags: down_flags,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        },
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: vk,
                    wScan: 0,
                    dwFlags: up_flags,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        },
    ];
    let _ = SendInput(
        inputs.len() as u32,
        inputs.as_ptr(),
        std::mem::size_of::<INPUT>() as i32,
    );
}

/// 若当前 Windows 开始菜单（或系统搜索/Shell 浮层）处于打开状态，先可靠关闭开始菜单并等待其彻底收起，
/// 再显示并置前 Lukit，避免开始菜单异步收起抢回前台焦点导致闪退。
#[cfg(target_os = "windows")]
pub fn dismiss_windows_start_menu_if_open() {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_ESCAPE, VK_RMENU};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        FindWindowW, GetForegroundWindow, GetShellWindow, IsWindowVisible, SetForegroundWindow,
    };

    unsafe {
        let fg = GetForegroundWindow();
        let start_visible = is_windows_start_menu_visible();
        let fg_is_shell = !fg.is_null() && IsWindowVisible(fg) != 0 && is_windows_start_menu_hwnd(fg);
        if !start_visible && !fg_is_shell {
            return;
        }

        let mut shell_wnd = GetShellWindow();
        if shell_wnd.is_null() {
            let progman: Vec<u16> = "Progman\0".encode_utf16().collect();
            shell_wnd = FindWindowW(progman.as_ptr(), std::ptr::null());
        }

        // 1. 先通过成对 SendInput(VK_RMENU) 解除 Windows 前台锁，再将前台切换至桌面壳层窗口以触发开始菜单原生关闭
        let focus_desktop = |target_wnd: windows_sys::Win32::Foundation::HWND| {
            if !target_wnd.is_null() {
                let ralt_down = (GetAsyncKeyState(VK_RMENU as i32) as u16 & 0x8000) != 0;
                if !ralt_down {
                    send_paired_key_tap(VK_RMENU, true);
                }
                let _ = SetForegroundWindow(target_wnd);
            }
        };
        focus_desktop(shell_wnd);

        // 2. 轮询等待开始菜单真正关闭（同时校验 IAppVisibility::IsLauncherVisible 与前台窗口）：
        // 若仍在打开且用户已松开快捷键修饰键，则补发一次硬件级 Esc 强制关闭，结束后留出 60ms 稳定缓冲
        let mut sent_escape = false;
        for step in 0..28 {
            std::thread::sleep(std::time::Duration::from_millis(15));
            let still_start = is_windows_start_menu_visible();
            let cur_fg = GetForegroundWindow();
            let still_shell_fg =
                !cur_fg.is_null() && IsWindowVisible(cur_fg) != 0 && is_windows_start_menu_hwnd(cur_fg);
            if !still_start && !still_shell_fg {
                std::thread::sleep(std::time::Duration::from_millis(60));
                break;
            }
            if step >= 3 && !sent_escape && !is_any_modifier_key_down() {
                send_paired_key_tap(VK_ESCAPE, false);
                sent_escape = true;
            }
            if step == 10 {
                focus_desktop(shell_wnd);
            }
        }
    }
}

#[cfg(not(target_os = "windows"))]
pub fn dismiss_windows_start_menu_if_open() {}
