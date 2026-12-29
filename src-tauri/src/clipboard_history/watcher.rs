use std::time::Duration;

use super::native::capture_system_clipboard;
use super::store::ClipboardHistoryStore;
use super::types::ClipboardReadOutcome;

static CLIPBOARD_WATCHER_SUPPRESS_DEPTH: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);
static CLIPBOARD_WATCHER_RESYNC_NEEDED: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// RAII 守卫：在宿主执行受控模拟复制并恢复剪贴板期间，临时暂停剪贴板历史监听，防止污染历史记录
pub struct ClipboardWatcherSuppressGuard;

impl Drop for ClipboardWatcherSuppressGuard {
    fn drop(&mut self) {
        let prev = CLIPBOARD_WATCHER_SUPPRESS_DEPTH.fetch_sub(1, std::sync::atomic::Ordering::AcqRel);
        if prev <= 1 {
            CLIPBOARD_WATCHER_RESYNC_NEEDED.store(true, std::sync::atomic::Ordering::Release);
        }
    }
}

pub fn suppress_clipboard_watcher() -> ClipboardWatcherSuppressGuard {
    CLIPBOARD_WATCHER_SUPPRESS_DEPTH.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
    ClipboardWatcherSuppressGuard
}

/// 启动 Rust 宿主级剪贴板后台监听线程：
/// - Windows 优先使用隐藏消息窗 + `AddClipboardFormatListener` (`WM_CLIPBOARDUPDATE`) 实现零轮询事件驱动（空闲 0 CPU 唤醒，复制 <5ms 实时感知）；
/// - 仅在剪贴板短暂占锁（Busy）时挂载一次性重试定时器，捕获后立即撤除；非 Windows 或 API 不可用时自动回退 650ms 轮询。
pub fn spawn_clipboard_watcher(store: ClipboardHistoryStore, app: tauri::AppHandle) {
    std::thread::Builder::new()
        .name("lukit-clipboard-watcher".into())
        .spawn(move || {
            let mut last_captured_hash = String::new();
            match capture_system_clipboard() {
                ClipboardReadOutcome::Captured(cap) => {
                    let h = cap.content_hash().to_string();
                    last_captured_hash = h.clone();
                    store.note_clipboard_observed(h, true);
                }
                ClipboardReadOutcome::Empty | ClipboardReadOutcome::Busy => {
                    store.note_clipboard_observed(String::new(), true);
                }
            }

            #[cfg(target_os = "windows")]
            {
                if run_windows_event_clipboard_watcher(
                    store.clone(),
                    app.clone(),
                    last_captured_hash.clone(),
                ) {
                    return;
                }
            }

            run_polling_clipboard_watcher(store, app, last_captured_hash);
        })
        .ok();
}

#[cfg(target_os = "windows")]
fn run_windows_event_clipboard_watcher(
    store: ClipboardHistoryStore,
    app: tauri::AppHandle,
    initial_hash: String,
) -> bool {
    use std::cell::RefCell;
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
    use windows_sys::Win32::System::DataExchange::{
        AddClipboardFormatListener, RemoveClipboardFormatListener,
    };
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW, KillTimer,
        RegisterClassW, SetTimer, TranslateMessage, HWND_MESSAGE, MSG, WM_CLIPBOARDUPDATE,
        WM_TIMER, WNDCLASSW,
    };

    const RETRY_TIMER_ID: usize = 1;

    struct WinClipState {
        store: ClipboardHistoryStore,
        app: tauri::AppHandle,
        last_captured_hash: String,
        busy_retries: u8,
    }

    thread_local! {
        static WIN_CLIP_STATE: RefCell<Option<WinClipState>> = const { RefCell::new(None) };
    }

    fn process_clipboard_event(hwnd: HWND) {
        WIN_CLIP_STATE.with(|cell| {
            let mut opt = cell.borrow_mut();
            let Some(st) = opt.as_mut() else { return };

            if CLIPBOARD_WATCHER_SUPPRESS_DEPTH.load(std::sync::atomic::Ordering::Acquire) > 0 {
                unsafe {
                    SetTimer(hwnd, RETRY_TIMER_ID, 150, None);
                }
                return;
            }
            if CLIPBOARD_WATCHER_RESYNC_NEEDED.swap(false, std::sync::atomic::Ordering::AcqRel) {
                if let ClipboardReadOutcome::Captured(cap) = capture_system_clipboard() {
                    st.last_captured_hash = cap.content_hash().to_string();
                }
                st.busy_retries = 0;
                unsafe {
                    KillTimer(hwnd, RETRY_TIMER_ID);
                }
                return;
            }

            match capture_system_clipboard() {
                ClipboardReadOutcome::Busy => {
                    st.busy_retries = st.busy_retries.saturating_add(1);
                    if st.busy_retries <= 8 {
                        let delay = if st.busy_retries <= 5 { 150 } else { 500 };
                        unsafe {
                            SetTimer(hwnd, RETRY_TIMER_ID, delay, None);
                        }
                    } else {
                        st.busy_retries = 0;
                        unsafe {
                            KillTimer(hwnd, RETRY_TIMER_ID);
                        }
                    }
                }
                ClipboardReadOutcome::Empty => {
                    st.busy_retries = 0;
                    unsafe {
                        KillTimer(hwnd, RETRY_TIMER_ID);
                    }
                }
                ClipboardReadOutcome::Captured(capture) => {
                    st.busy_retries = 0;
                    unsafe {
                        KillTimer(hwnd, RETRY_TIMER_ID);
                    }
                    let h = capture.content_hash().to_string();
                    if h != st.last_captured_hash {
                        st.last_captured_hash = h.clone();
                        st.store.note_clipboard_observed(h, false);
                        if let Ok(Some(item)) = st.store.record_capture(capture) {
                            crate::window::broadcast_clipboard_changed(
                                &st.app,
                                &item.id,
                                &item.kind,
                                item.updated_at,
                            );
                        }
                    }
                }
            }
        });
    }

    unsafe extern "system" fn wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        if msg == WM_CLIPBOARDUPDATE || (msg == WM_TIMER && wparam == RETRY_TIMER_ID) {
            process_clipboard_event(hwnd);
            return 0;
        }
        DefWindowProcW(hwnd, msg, wparam, lparam)
    }

    unsafe {
        let hinstance = GetModuleHandleW(std::ptr::null());
        let class_name: Vec<u16> = OsStr::new("LukitClipboardListenerWnd")
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let wc = WNDCLASSW {
            style: 0,
            lpfnWndProc: Some(wnd_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinstance,
            hIcon: std::ptr::null_mut(),
            hCursor: std::ptr::null_mut(),
            hbrBackground: std::ptr::null_mut(),
            lpszMenuName: std::ptr::null(),
            lpszClassName: class_name.as_ptr(),
        };
        RegisterClassW(&wc);

        let hwnd = CreateWindowExW(
            0,
            class_name.as_ptr(),
            std::ptr::null(),
            0,
            0,
            0,
            0,
            0,
            HWND_MESSAGE,
            std::ptr::null_mut(),
            hinstance,
            std::ptr::null(),
        );
        if hwnd.is_null() {
            return false;
        }
        if AddClipboardFormatListener(hwnd) == 0 {
            DestroyWindow(hwnd);
            return false;
        }

        WIN_CLIP_STATE.with(|cell| {
            *cell.borrow_mut() = Some(WinClipState {
                store,
                app,
                last_captured_hash: initial_hash,
                busy_retries: 0,
            });
        });

        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        RemoveClipboardFormatListener(hwnd);
        DestroyWindow(hwnd);
        WIN_CLIP_STATE.with(|cell| {
            *cell.borrow_mut() = None;
        });
        true
    }
}

fn run_polling_clipboard_watcher(
    store: ClipboardHistoryStore,
    app: tauri::AppHandle,
    mut last_captured_hash: String,
) {
    #[cfg(target_os = "windows")]
    let mut last_seq: u32 = unsafe {
        windows_sys::Win32::System::DataExchange::GetClipboardSequenceNumber()
    };
    let mut busy_retries: u8 = 0;

    loop {
        if CLIPBOARD_WATCHER_SUPPRESS_DEPTH.load(std::sync::atomic::Ordering::Acquire) > 0 {
            std::thread::sleep(Duration::from_millis(120));
            continue;
        }
        if CLIPBOARD_WATCHER_RESYNC_NEEDED.swap(false, std::sync::atomic::Ordering::AcqRel) {
            #[cfg(target_os = "windows")]
            {
                last_seq = unsafe {
                    windows_sys::Win32::System::DataExchange::GetClipboardSequenceNumber()
                };
            }
            if let ClipboardReadOutcome::Captured(cap) = capture_system_clipboard() {
                last_captured_hash = cap.content_hash().to_string();
            }
            busy_retries = 0;
            std::thread::sleep(Duration::from_millis(200));
            continue;
        }

        #[cfg(target_os = "windows")]
        let current_seq: u32 = unsafe {
            windows_sys::Win32::System::DataExchange::GetClipboardSequenceNumber()
        };
        #[cfg(target_os = "windows")]
        {
            if current_seq != 0 && current_seq == last_seq {
                busy_retries = 0;
                std::thread::sleep(Duration::from_millis(650));
                continue;
            }
        }

        match capture_system_clipboard() {
            ClipboardReadOutcome::Busy => {
                busy_retries = busy_retries.saturating_add(1);
                let sleep_ms = if busy_retries <= 5 { 150 } else { 650 };
                std::thread::sleep(Duration::from_millis(sleep_ms));
                continue;
            }
            ClipboardReadOutcome::Empty => {
                busy_retries = 0;
                #[cfg(target_os = "windows")]
                {
                    last_seq = current_seq;
                }
            }
            ClipboardReadOutcome::Captured(capture) => {
                busy_retries = 0;
                #[cfg(target_os = "windows")]
                {
                    last_seq = current_seq;
                }
                let h = capture.content_hash().to_string();
                if h != last_captured_hash {
                    last_captured_hash = h.clone();
                    store.note_clipboard_observed(h, false);
                    if let Ok(Some(item)) = store.record_capture(capture) {
                        crate::window::broadcast_clipboard_changed(
                            &app,
                            &item.id,
                            &item.kind,
                            item.updated_at,
                        );
                    }
                }
            }
        }
        std::thread::sleep(Duration::from_millis(650));
    }
}
