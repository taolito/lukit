use tauri::{AppHandle, Emitter, Manager, PhysicalPosition, Position, WebviewWindow};

use crate::error::{LukitError, LukitResult};

pub const MAIN_WINDOW_LABEL: &str = "main";
pub const EVENT_WINDOW_SHOWN: &str = "lukit://window-shown";
pub const EVENT_INDEX_UPDATED: &str = "lukit://index-updated";
pub const EVENT_OPEN_VIEW: &str = "lukit://open-view";

const WINDOW_LOGICAL_WIDTH: f64 = 660.0;

/// 将主窗口定位到当前鼠标所在屏幕的水平居中、垂直靠上（顶部 20%）位置
pub fn position_on_cursor_monitor(window: &WebviewWindow) {
    let target_monitor = window
        .cursor_position()
        .ok()
        .and_then(|cursor| {
            let monitors = window.available_monitors().ok()?;
            monitors.into_iter().find(|m| {
                let pos = m.position();
                let size = m.size();
                let left = pos.x as f64;
                let top = pos.y as f64;
                let right = left + size.width as f64;
                let bottom = top + size.height as f64;
                cursor.x >= left && cursor.x < right && cursor.y >= top && cursor.y < bottom
            })
        })
        .or_else(|| window.current_monitor().ok().flatten())
        .or_else(|| window.primary_monitor().ok().flatten());

    let Some(monitor) = target_monitor else {
        let _ = window.center();
        return;
    };

    let scale = monitor.scale_factor();
    let area = monitor.work_area();
    let mon_x = area.position.x;
    let mon_y = area.position.y;
    let mon_w = area.size.width as i32;
    let mon_h = area.size.height as i32;

    let win_w = (WINDOW_LOGICAL_WIDTH * scale).round() as i32;
    let x = mon_x + ((mon_w - win_w) / 2).max(0);
    // 顶部约 20% 处（中间靠上），为下方展开的结果网格、插件或设置界面留出充足空间
    let y = mon_y + ((mon_h as f64) * 0.20).round() as i32;

    let _ = window.set_position(Position::Physical(PhysicalPosition::new(x, y)));
}

pub fn show_launcher(app: &AppHandle) -> LukitResult<()> {
    let window = app
        .get_webview_window(MAIN_WINDOW_LABEL)
        .ok_or(LukitError::WindowNotFound)?;

    position_on_cursor_monitor(&window);
    window.show()?;
    window.set_focus()?;
    let _ = window.emit(EVENT_WINDOW_SHOWN, ());
    Ok(())
}

pub fn show_launcher_view(app: &AppHandle, view: &str) -> LukitResult<()> {
    let window = app
        .get_webview_window(MAIN_WINDOW_LABEL)
        .ok_or(LukitError::WindowNotFound)?;

    position_on_cursor_monitor(&window);
    window.show()?;
    window.set_focus()?;
    let _ = window.emit(EVENT_OPEN_VIEW, view);
    Ok(())
}

pub fn toggle_launcher(app: &AppHandle) -> LukitResult<()> {
    let window = app
        .get_webview_window(MAIN_WINDOW_LABEL)
        .ok_or(LukitError::WindowNotFound)?;

    if window.is_visible()? {
        window.hide()?;
    } else {
        show_launcher(app)?;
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
