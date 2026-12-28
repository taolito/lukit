use std::borrow::Cow;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tauri::AppHandle;

use crate::clipboard_history::{
    read_clipboard_files_native, suppress_clipboard_watcher, write_clipboard_files_native,
};
use crate::error::{LukitError, LukitResult};

use super::input_sim::restore_external_foreground_on_main_thread_sync;

const DEFAULT_TIMEOUT_MS: u64 = 320;
const MIN_TIMEOUT_MS: u64 = 80;
const MAX_TIMEOUT_MS: u64 = 2000;
const DEFAULT_MAX_CHARS: usize = 100_000;
const MAX_ALLOWED_CHARS: usize = 1_000_000;

/// 选中文本采集策略
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(in crate::plugin::gateway) enum SelectionReadStrategy {
    /// 优先通过系统无障碍接口无感读取，失败或为空时受控回退到模拟复制并恢复剪贴板（默认）
    Auto,
    /// 仅使用系统无障碍 / Primary Selection 读取，绝不触碰系统剪贴板
    Accessibility,
    /// 直接通过受控模拟复制读取，并在读取后按需恢复原剪贴板
    Clipboard,
}

impl Default for SelectionReadStrategy {
    fn default() -> Self {
        Self::Auto
    }
}

/// 宿主级通用选中文本读取请求参数
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(in crate::plugin::gateway) struct SelectionReadOptions {
    #[serde(default)]
    pub strategy: SelectionReadStrategy,
    /// 走剪贴板回退时是否在读取后恢复原剪贴板内容（默认 true）
    #[serde(default)]
    pub restore_clipboard: Option<bool>,
    /// 剪贴板回退等待目标应用写入的超时毫秒数（默认 320，范围 80..=2000）
    #[serde(default)]
    pub timeout_ms: Option<u64>,
    /// 若当前焦点在 Lukit 自身窗口，是否自动归还焦点给上一个外部前台窗口后再读取（默认 true）
    #[serde(default)]
    pub restore_external_focus: Option<bool>,
    /// 是否同时返回来源前台窗口的标题与进程名（默认 false）
    #[serde(default)]
    pub include_source_window: Option<bool>,
    /// 最大返回字符数保护（默认 100_000，上限 1_000_000）
    #[serde(default)]
    pub max_chars: Option<usize>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(in crate::plugin::gateway) struct SelectionSourceWindow {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub process_name: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(in crate::plugin::gateway) struct SelectionReadResult {
    pub text: String,
    pub has_selection: bool,
    pub source: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub clipboard_restored: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub truncated: Option<bool>,
    pub elapsed_ms: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_window: Option<SelectionSourceWindow>,
}

enum SavedClipboard {
    Files(Vec<String>),
    Text(String),
    Image {
        width: usize,
        height: usize,
        bytes: Vec<u8>,
    },
    Empty,
}

fn truncate_chars(input: String, max_chars: usize) -> (String, bool) {
    let mut iter = input.char_indices();
    if let Some((byte_idx, _)) = iter.nth(max_chars) {
        (input[..byte_idx].to_string(), true)
    } else {
        (input, false)
    }
}

fn snapshot_clipboard() -> SavedClipboard {
    let files = read_clipboard_files_native();
    if !files.is_empty() {
        return SavedClipboard::Files(files.into_iter().map(|f| f.path).collect());
    }
    if let Ok(mut cb) = arboard::Clipboard::new() {
        if let Ok(text) = cb.get_text() {
            return SavedClipboard::Text(text);
        }
        if let Ok(img) = cb.get_image() {
            return SavedClipboard::Image {
                width: img.width,
                height: img.height,
                bytes: img.bytes.into_owned(),
            };
        }
    }
    SavedClipboard::Empty
}

fn restore_clipboard_snapshot(saved: SavedClipboard) -> bool {
    for attempt in 0..4 {
        let ok = match &saved {
            SavedClipboard::Files(paths) => write_clipboard_files_native(paths).is_ok(),
            SavedClipboard::Text(text) => arboard::Clipboard::new()
                .and_then(|mut cb| cb.set_text(text.clone()))
                .is_ok(),
            SavedClipboard::Image {
                width,
                height,
                bytes,
            } => arboard::Clipboard::new()
                .and_then(|mut cb| {
                    cb.set_image(arboard::ImageData {
                        width: *width,
                        height: *height,
                        bytes: Cow::Borrowed(bytes.as_slice()),
                    })
                })
                .is_ok(),
            SavedClipboard::Empty => arboard::Clipboard::new()
                .and_then(|mut cb| cb.clear())
                .is_ok(),
        };
        if ok {
            return true;
        }
        if attempt < 3 {
            std::thread::sleep(Duration::from_millis(20));
        }
    }
    false
}

fn read_clipboard_text_with_retry() -> Option<String> {
    for attempt in 0..4 {
        if let Ok(mut cb) = arboard::Clipboard::new() {
            if let Ok(text) = cb.get_text() {
                return Some(text);
            }
        }
        if attempt < 3 {
            std::thread::sleep(Duration::from_millis(15));
        }
    }
    None
}

/// 跨平台宿主级读取当前前台应用选中文本
pub(in crate::plugin::gateway) fn read_selection(
    app: &AppHandle,
    opts: SelectionReadOptions,
) -> LukitResult<SelectionReadResult> {
    let started = Instant::now();
    let strategy = opts.strategy;
    let restore_clipboard = opts.restore_clipboard.unwrap_or(true);
    let timeout_ms = opts
        .timeout_ms
        .unwrap_or(DEFAULT_TIMEOUT_MS)
        .clamp(MIN_TIMEOUT_MS, MAX_TIMEOUT_MS);
    let restore_external_focus = opts.restore_external_focus.unwrap_or(true);
    let include_source_window = opts.include_source_window.unwrap_or(false);
    let max_chars = opts
        .max_chars
        .unwrap_or(DEFAULT_MAX_CHARS)
        .clamp(1, MAX_ALLOWED_CHARS);

    #[cfg(target_os = "windows")]
    {
        return read_selection_windows(
            app,
            started,
            strategy,
            restore_clipboard,
            timeout_ms,
            restore_external_focus,
            include_source_window,
            max_chars,
        );
    }

    #[cfg(target_os = "macos")]
    {
        let _ = (app, restore_external_focus, include_source_window);
        return read_selection_macos(started, strategy, restore_clipboard, timeout_ms, max_chars);
    }

    #[cfg(target_os = "linux")]
    {
        let _ = (app, restore_external_focus, include_source_window);
        return read_selection_linux(started, strategy, restore_clipboard, timeout_ms, max_chars);
    }

    #[allow(unreachable_code)]
    Err(LukitError::InvalidPluginAction(
        "当前平台暂不支持读取选中文本".into(),
    ))
}

#[cfg(target_os = "windows")]
fn get_foreground_source_window_windows() -> Option<SelectionSourceWindow> {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetForegroundWindow, GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId,
    };

    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.is_null() {
            return None;
        }
        let title_len = GetWindowTextLengthW(hwnd);
        let title = if title_len > 0 {
            let mut buf = vec![0u16; (title_len as usize).saturating_add(1)];
            let copied = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
            if copied > 0 {
                let s = String::from_utf16_lossy(&buf[..copied as usize]);
                if s.trim().is_empty() {
                    None
                } else {
                    Some(s)
                }
            } else {
                None
            }
        } else {
            None
        };

        let mut pid: u32 = 0;
        let _ = GetWindowThreadProcessId(hwnd, &mut pid);
        let process_name = if pid != 0 {
            let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if !handle.is_null() {
                let mut path_buf = vec![0u16; 512];
                let mut size = path_buf.len() as u32;
                let ok = QueryFullProcessImageNameW(handle, 0, path_buf.as_mut_ptr(), &mut size);
                CloseHandle(handle);
                if ok != 0 && size > 0 {
                    let full = String::from_utf16_lossy(&path_buf[..size as usize]);
                    std::path::Path::new(&full)
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                } else {
                    None
                }
            } else {
                None
            }
        } else {
            None
        };

        if title.is_none() && process_name.is_none() {
            None
        } else {
            Some(SelectionSourceWindow {
                title,
                process_name,
            })
        }
    }
}

#[cfg(target_os = "windows")]
fn is_foreground_own_process_windows() -> bool {
    use windows_sys::Win32::System::Threading::GetCurrentProcessId;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetForegroundWindow, GetWindowThreadProcessId,
    };

    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.is_null() {
            return false;
        }
        let mut pid: u32 = 0;
        let _ = GetWindowThreadProcessId(hwnd, &mut pid);
        pid != 0 && pid == GetCurrentProcessId()
    }
}

#[cfg(target_os = "windows")]
fn try_read_selection_via_uia_windows(max_chars: usize) -> Option<String> {
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER,
        COINIT_MULTITHREADED,
    };
    use windows::Win32::UI::Accessibility::{
        CUIAutomation, IUIAutomation, IUIAutomationTextPattern, UIA_TextPatternId,
    };

    struct ComGuard(bool);
    impl Drop for ComGuard {
        fn drop(&mut self) {
            if self.0 {
                unsafe { CoUninitialize() };
            }
        }
    }

    unsafe {
        let hr = CoInitializeEx(None, COINIT_MULTITHREADED);
        let _guard = ComGuard(hr.is_ok());

        let automation: IUIAutomation =
            CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).ok()?;
        let focused = automation.GetFocusedElement().ok()?;
        let text_pattern: IUIAutomationTextPattern =
            focused.GetCurrentPatternAs(UIA_TextPatternId).ok()?;
        let ranges = text_pattern.GetSelection().ok()?;
        let count = ranges.Length().ok()?;
        if count <= 0 {
            return None;
        }

        let per_range_limit = (max_chars.saturating_add(1)).min(i32::MAX as usize) as i32;
        let mut parts: Vec<String> = Vec::with_capacity(count as usize);
        let mut total_chars: usize = 0;
        for idx in 0..count {
            if let Ok(range) = ranges.GetElement(idx) {
                if let Ok(bstr) = range.GetText(per_range_limit) {
                    let s = bstr.to_string();
                    if !s.is_empty() {
                        total_chars = total_chars.saturating_add(s.chars().count());
                        parts.push(s);
                        if total_chars > max_chars {
                            break;
                        }
                    }
                }
            }
        }
        if parts.is_empty() {
            return None;
        }
        let joined = parts.join("\n");
        if joined.is_empty() {
            None
        } else {
            Some(joined)
        }
    }
}

#[cfg(target_os = "windows")]
fn wait_and_release_conflicting_modifiers_windows() {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        GetAsyncKeyState, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP,
        VK_CONTROL, VK_LMENU, VK_LSHIFT, VK_LWIN, VK_MENU, VK_RMENU, VK_RSHIFT, VK_RWIN, VK_SHIFT,
    };

    let any_modifier_down = || unsafe {
        let keys = [VK_SHIFT, VK_CONTROL, VK_MENU, VK_LWIN, VK_RWIN];
        keys.iter()
            .any(|&vk| (GetAsyncKeyState(vk as i32) as u16 & 0x8000) != 0)
    };

    let deadline = Instant::now() + Duration::from_millis(450);
    while any_modifier_down() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(15));
    }

    // 若用户仍按住 Alt/Shift/Win 触发热键，显式补发抬起避免目标应用收到 Alt+Shift+Ctrl+C
    let release_candidates = [
        VK_LSHIFT, VK_RSHIFT, VK_LMENU, VK_RMENU, VK_LWIN, VK_RWIN,
    ];
    let mut up_inputs: Vec<INPUT> = Vec::new();
    unsafe {
        for &vk in &release_candidates {
            if (GetAsyncKeyState(vk as i32) as u16 & 0x8000) != 0 {
                up_inputs.push(INPUT {
                    r#type: INPUT_KEYBOARD,
                    Anonymous: INPUT_0 {
                        ki: KEYBDINPUT {
                            wVk: vk,
                            wScan: 0,
                            dwFlags: KEYEVENTF_KEYUP,
                            time: 0,
                            dwExtraInfo: 0,
                        },
                    },
                });
            }
        }
        if !up_inputs.is_empty() {
            let _ = SendInput(
                up_inputs.len() as u32,
                up_inputs.as_ptr(),
                std::mem::size_of::<INPUT>() as i32,
            );
            std::thread::sleep(Duration::from_millis(15));
        }
    }
}

#[cfg(target_os = "windows")]
fn send_ctrl_c_windows() -> LukitResult<()> {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, VK_C, VK_CONTROL,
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
        make_key(VK_C, 0),
        make_key(VK_C, KEYEVENTF_KEYUP),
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
            "模拟复制按键发送未完整执行".into(),
        ));
    }
    Ok(())
}

#[cfg(target_os = "windows")]
#[allow(clippy::too_many_arguments)]
fn read_selection_windows(
    app: &AppHandle,
    started: Instant,
    strategy: SelectionReadStrategy,
    restore_clipboard: bool,
    timeout_ms: u64,
    restore_external_focus: bool,
    include_source_window: bool,
    max_chars: usize,
) -> LukitResult<SelectionReadResult> {
    if restore_external_focus && is_foreground_own_process_windows() {
        if restore_external_foreground_on_main_thread_sync(app) {
            std::thread::sleep(Duration::from_millis(45));
        }
    }

    let source_window = if include_source_window {
        get_foreground_source_window_windows()
    } else {
        None
    };

    if matches!(
        strategy,
        SelectionReadStrategy::Auto | SelectionReadStrategy::Accessibility
    ) {
        if let Some(raw_text) = try_read_selection_via_uia_windows(max_chars) {
            let (text, truncated) = truncate_chars(raw_text, max_chars);
            return Ok(SelectionReadResult {
                has_selection: !text.is_empty(),
                text,
                source: "uia",
                clipboard_restored: None,
                truncated: if truncated { Some(true) } else { None },
                elapsed_ms: started.elapsed().as_millis() as u64,
                source_window,
            });
        }
        if strategy == SelectionReadStrategy::Accessibility {
            return Ok(SelectionReadResult {
                text: String::new(),
                has_selection: false,
                source: "none",
                clipboard_restored: None,
                truncated: None,
                elapsed_ms: started.elapsed().as_millis() as u64,
                source_window,
            });
        }
    }

    // 剪贴板回退：先暂停宿主剪贴板历史监听，确保临时复制与恢复不会污染历史记录
    let _suppress_guard = suppress_clipboard_watcher();
    let saved = if restore_clipboard {
        Some(snapshot_clipboard())
    } else {
        None
    };

    wait_and_release_conflicting_modifiers_windows();

    let seq_before =
        unsafe { windows_sys::Win32::System::DataExchange::GetClipboardSequenceNumber() };

    send_ctrl_c_windows()?;

    let poll_deadline = Instant::now() + Duration::from_millis(timeout_ms);
    let mut seq_changed = false;
    while Instant::now() < poll_deadline {
        let seq_now =
            unsafe { windows_sys::Win32::System::DataExchange::GetClipboardSequenceNumber() };
        if seq_now != seq_before {
            seq_changed = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(15));
    }

    if !seq_changed {
        return Ok(SelectionReadResult {
            text: String::new(),
            has_selection: false,
            source: "none",
            clipboard_restored: if restore_clipboard { Some(true) } else { None },
            truncated: None,
            elapsed_ms: started.elapsed().as_millis() as u64,
            source_window,
        });
    }

    // 短暂等待目标应用完成剪贴板格式写入
    std::thread::sleep(Duration::from_millis(15));
    let copied = read_clipboard_text_with_retry().unwrap_or_default();

    let clipboard_restored = if let Some(snapshot) = saved {
        let ok = restore_clipboard_snapshot(snapshot);
        std::thread::sleep(Duration::from_millis(20));
        Some(ok)
    } else {
        None
    };

    let (text, truncated) = truncate_chars(copied, max_chars);
    let has_selection = !text.is_empty();

    Ok(SelectionReadResult {
        text,
        has_selection,
        source: if has_selection { "clipboard" } else { "none" },
        clipboard_restored,
        truncated: if truncated { Some(true) } else { None },
        elapsed_ms: started.elapsed().as_millis() as u64,
        source_window,
    })
}

#[cfg(target_os = "macos")]
fn read_selection_macos(
    started: Instant,
    strategy: SelectionReadStrategy,
    restore_clipboard: bool,
    timeout_ms: u64,
    max_chars: usize,
) -> LukitResult<SelectionReadResult> {
    if strategy == SelectionReadStrategy::Accessibility {
        return Ok(SelectionReadResult {
            text: String::new(),
            has_selection: false,
            source: "none",
            clipboard_restored: None,
            truncated: None,
            elapsed_ms: started.elapsed().as_millis() as u64,
            source_window: None,
        });
    }

    let _suppress_guard = suppress_clipboard_watcher();
    let saved = if restore_clipboard {
        Some(snapshot_clipboard())
    } else {
        None
    };
    let before_text = read_clipboard_text_with_retry();

    let status = std::process::Command::new("osascript")
        .args([
            "-e",
            r#"tell application "System Events" to keystroke "c" using command down"#,
        ])
        .status()
        .map_err(|e| LukitError::InvalidPluginAction(format!("macOS 模拟复制失败：{e}")))?;
    if !status.success() {
        return Err(LukitError::InvalidPluginAction(
            "macOS 模拟复制失败，请检查辅助功能权限".into(),
        ));
    }

    let deadline = Instant::now() + Duration::from_millis(timeout_ms);
    let mut copied = String::new();
    while Instant::now() < deadline {
        if let Some(cur) = read_clipboard_text_with_retry() {
            if before_text.as_deref() != Some(cur.as_str()) {
                copied = cur;
                break;
            }
        }
        std::thread::sleep(Duration::from_millis(20));
    }

    let clipboard_restored = if let Some(snapshot) = saved {
        Some(restore_clipboard_snapshot(snapshot))
    } else {
        None
    };

    let (text, truncated) = truncate_chars(copied, max_chars);
    let has_selection = !text.is_empty();
    Ok(SelectionReadResult {
        text,
        has_selection,
        source: if has_selection { "clipboard" } else { "none" },
        clipboard_restored,
        truncated: if truncated { Some(true) } else { None },
        elapsed_ms: started.elapsed().as_millis() as u64,
        source_window: None,
    })
}

#[cfg(target_os = "linux")]
fn read_selection_linux(
    started: Instant,
    strategy: SelectionReadStrategy,
    restore_clipboard: bool,
    timeout_ms: u64,
    max_chars: usize,
) -> LukitResult<SelectionReadResult> {
    if matches!(
        strategy,
        SelectionReadStrategy::Auto | SelectionReadStrategy::Accessibility
    ) {
        let primary = std::process::Command::new("wl-paste")
            .args(["--primary", "--no-newline"])
            .output()
            .ok()
            .filter(|o| o.status.success())
            .or_else(|| {
                std::process::Command::new("xclip")
                    .args(["-o", "-selection", "primary"])
                    .output()
                    .ok()
                    .filter(|o| o.status.success())
            })
            .and_then(|o| String::from_utf8(o.stdout).ok())
            .filter(|s| !s.is_empty());

        if let Some(raw_text) = primary {
            let (text, truncated) = truncate_chars(raw_text, max_chars);
            return Ok(SelectionReadResult {
                has_selection: !text.is_empty(),
                text,
                source: "primary",
                clipboard_restored: None,
                truncated: if truncated { Some(true) } else { None },
                elapsed_ms: started.elapsed().as_millis() as u64,
                source_window: None,
            });
        }
        if strategy == SelectionReadStrategy::Accessibility {
            return Ok(SelectionReadResult {
                text: String::new(),
                has_selection: false,
                source: "none",
                clipboard_restored: None,
                truncated: None,
                elapsed_ms: started.elapsed().as_millis() as u64,
                source_window: None,
            });
        }
    }

    let _suppress_guard = suppress_clipboard_watcher();
    let saved = if restore_clipboard {
        Some(snapshot_clipboard())
    } else {
        None
    };
    let before_text = read_clipboard_text_with_retry();

    let status = std::process::Command::new("xdotool")
        .args(["key", "--clearmodifiers", "ctrl+c"])
        .status()
        .map_err(|_| LukitError::InvalidPluginAction("Linux 模拟复制需要安装 xdotool".into()))?;
    if !status.success() {
        return Err(LukitError::InvalidPluginAction("xdotool 复制执行失败".into()));
    }

    let deadline = Instant::now() + Duration::from_millis(timeout_ms);
    let mut copied = String::new();
    while Instant::now() < deadline {
        if let Some(cur) = read_clipboard_text_with_retry() {
            if before_text.as_deref() != Some(cur.as_str()) {
                copied = cur;
                break;
            }
        }
        std::thread::sleep(Duration::from_millis(20));
    }

    let clipboard_restored = if let Some(snapshot) = saved {
        Some(restore_clipboard_snapshot(snapshot))
    } else {
        None
    };

    let (text, truncated) = truncate_chars(copied, max_chars);
    let has_selection = !text.is_empty();
    Ok(SelectionReadResult {
        text,
        has_selection,
        source: if has_selection { "clipboard" } else { "none" },
        clipboard_restored,
        truncated: if truncated { Some(true) } else { None },
        elapsed_ms: started.elapsed().as_millis() as u64,
        source_window: None,
    })
}
