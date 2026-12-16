use tauri::{AppHandle, Emitter, Manager};

use crate::error::{LukitError, LukitResult};

pub const MAIN_WINDOW_LABEL: &str = "main";
pub const EVENT_WINDOW_SHOWN: &str = "lukit://window-shown";
pub const EVENT_INDEX_UPDATED: &str = "lukit://index-updated";

pub fn toggle_launcher(app: &AppHandle) -> LukitResult<()> {
    let window = app
        .get_webview_window(MAIN_WINDOW_LABEL)
        .ok_or(LukitError::WindowNotFound)?;

    if window.is_visible()? {
        window.hide()?;
    } else {
        window.center()?;
        window.show()?;
        window.set_focus()?;
        let _ = window.emit(EVENT_WINDOW_SHOWN, ());
    }
    Ok(())
}

pub fn hide_launcher(app: &AppHandle) -> LukitResult<()> {
    let window = app
        .get_webview_window(MAIN_WINDOW_LABEL)
        .ok_or(LukitError::WindowNotFound)?;

    if window.is_visible()? {
        window.hide()?;
    }
    Ok(())
}

pub fn emit_index_updated(app: &AppHandle, app_count: usize) {
    if let Some(window) = app.get_webview_window(MAIN_WINDOW_LABEL) {
        let _ = window.emit(EVENT_INDEX_UPDATED, app_count);
    }
}
