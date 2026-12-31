mod clipboard;
mod fs;
mod media_fs;
mod runtime;
mod screen_ocr;
mod selection;
mod shortcuts_tray;
mod sidecar;
mod window;

pub(crate) use sidecar::invoke_oneshot_sidecar_rpc;

use serde_json::Value;
use tauri::AppHandle;

use crate::clipboard_history::ClipboardHistoryStore;
use crate::error::LukitResult;
use crate::paths::LukitPaths;

use super::dispatch_sync::dispatch_plugin_action;
use super::http::{handle_http_fetch, handle_http_fetch_stream};
use super::notification::handle_notification_send;
use super::stream;
use super::load_enabled_manifest;

/// 异步统一入口：按能力域路由至各子处理器，未命中则回退同步网关
pub async fn dispatch_plugin_action_async(
    app: &AppHandle,
    paths: &LukitPaths,
    history: &ClipboardHistoryStore,
    plugin_id: &str,
    source_window_label: &str,
    action: &str,
    payload: Value,
) -> LukitResult<Value> {
    match action {
        "http.fetch" => handle_http_fetch(paths, plugin_id, payload).await,
        "http.fetchStream" => {
            handle_http_fetch_stream(app, paths, plugin_id, source_window_label, payload).await
        }
        "stream.cancel" => {
            load_enabled_manifest(paths, plugin_id)?;
            let stream_id = payload
                .get("streamId")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| {
                    crate::error::LukitError::InvalidPluginAction(
                        "stream.cancel 缺少非空字符串参数 streamId".into(),
                    )
                })?;
            let cancelled = stream::cancel_stream(plugin_id, stream_id);
            Ok(serde_json::json!({ "ok": true, "cancelled": cancelled }))
        }
        "notification.send" => handle_notification_send(paths, plugin_id, payload, true).await,
        "ui.notify" => handle_notification_send(paths, plugin_id, payload, false).await,
        "window.open"
        | "window.prewarm"
        | "window.close"
        | "window.setBounds"
        | "window.getBounds"
        | "window.setIgnoreCursorEvents"
        | "window.setHitTestRects"
        | "window.startDragging"
        | "window.setAlwaysOnTop"
        | "window.showContextMenu"
        | "window.setExcludeFromCapture"
        | "window.setOpacity"
        | "window.postMessage"
        | "window.list"
        | "window.hide"
        | "window.setPinned"
        | "window.getPinned"
        | "window.setLayout"
        | "window.getLayout"
        | "window.openMain"
        | "window.hideAndPaste"
        | "window.setFullscreen"
        | "window.isFullscreen"
        | "window.maximize"
        | "window.unmaximize"
        | "window.isMaximized"
        | "window.minimize"
        | "window.setTitle"
        | "host.handoff"
        | "theme.get" => window::handle(app, paths, plugin_id, action, payload).await,
        "host.getCapabilities"
        | "secrets.requestInput"
        | "shortcuts.list"
        | "shortcuts.bind"
        | "shortcuts.unbind"
        | "screen.listDisplays"
        | "screen.getTaskbarRect"
        | "system.getFullscreenState"
        | "system.getTaskbarAppearance"
        | "system.getPrivilegeStatus"
        | "tray.setMenu"
        | "tray.updateMenuItem"
        | "tray.clearMenu"
        | "autostart.getStatus"
        | "autostart.openSettings" => {
            shortcuts_tray::handle(app, paths, plugin_id, action, payload).await
        }
        "selection.read" => selection::handle(app, paths, plugin_id, action, payload).await,
        "clipboard.writeImage"
        | "clipboard.writeImageFile"
        | "clipboardHistory.list"
        | "clipboardHistory.search"
        | "clipboardHistory.getImage"
        | "clipboardHistory.pin"
        | "clipboardHistory.delete"
        | "clipboardHistory.clear"
        | "clipboardHistory.copy"
        | "clipboardHistory.paste" => {
            clipboard::handle(app, paths, history, plugin_id, action, payload).await
        }
        "screen.capture"
        | "screen.getCursor"
        | "screen.cropFrame"
        | "screen.releaseFrame"
        | "screen.listWindows"
        | "screen.inspectElementAt"
        | "screen.getUiTreeSnapshot"
        | "ui.inspectAt"
        | "ui.probeSnapshot"
        | "ui.hitTest"
        | "ui.clearSnapshot"
        | "ocr.getCapabilities"
        | "ocr.recognize"
        | "input.sendWheel" => screen_ocr::handle(app, paths, plugin_id, action, payload).await,
        "runtime.listCapabilities"
        | "runtime.getStatus"
        | "runtime.invoke"
        | "runtime.invokeStream" => {
            runtime::handle(app, paths, plugin_id, source_window_label, action, payload).await
        }
        "dialog.pickSavePath"
        | "dialog.writeSaveTarget"
        | "dialog.saveFile"
        | "fs.pickDirectory"
        | "fs.listAuthorizedDirs"
        | "fs.revokeDirectory"
        | "fs.writeAuthorizedFile" => fs::handle(paths, plugin_id, action, payload).await,
        "dialog.openFile"
        | "media.getUrls"
        | "fs.grantSiblingScope"
        | "fs.listDir"
        | "fs.watchDir"
        | "fs.unwatchDir"
        | "fs.trashFile"
        | "fs.renameFile"
        | "fs.copyFile"
        | "fs.moveFile"
        | "image.getMetadata"
        | "image.save"
        | "shell.showFileProperties"
        | "shell.openWith"
        | "system.setWallpaper"
        | "fileAssociations.getStatus"
        | "fileAssociations.register"
        | "fileAssociations.unregister"
        | "fileAssociations.openDefaultApps" => {
            media_fs::handle(app, paths, plugin_id, action, payload).await
        }
        "sidecar.spawn"
        | "sidecar.ensure"
        | "sidecar.send"
        | "sidecar.kill"
        | "sidecar.list"
        | "sidecar.invoke"
        | "shell.exec" => sidecar::handle(app, paths, plugin_id, action, payload).await,
        _ => dispatch_plugin_action(paths, plugin_id, action, payload),
    }
}
