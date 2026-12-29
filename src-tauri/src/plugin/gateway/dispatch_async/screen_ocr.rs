use std::fs;
use std::time::Duration;

use base64::{engine::general_purpose::STANDARD as BASE64_STANDARD, Engine};
use serde_json::{json, Value};
use tauri::{AppHandle, Manager};

use crate::error::{LukitError, LukitResult};
use crate::paths::LukitPaths;
use crate::window;

use super::super::ocr;
use super::super::system_io::{
    attach_encoded_image, capture_screen_png_bytes, capture_screen_raw_rgba_bytes,
    capture_ui_tree_snapshot, decode_png_bytes_to_rgba, hide_windows_on_main_thread_sync,
    clear_ui_snapshot, hit_test_snapshot, is_coarse_container_role, inspect_element_at, list_desktop_windows, probe_element_at_latest, store_ui_snapshot, parse_capture_format, parse_capture_region,
    InspectElementOptions,
    parse_frame_crop_region, parse_image_encoding, parse_png_compression, resolve_frame_rgba,
    simulate_mouse_wheel, strip_base64_prefix, CaptureFormat, CaptureRegion, ImageEncoding,
    PngCompression, UiTreeSnapshotOptions,
};
use super::super::{load_enabled_manifest, validate_blob_key, verify_plugin_permission, write_plugin_blob_bytes};

pub(super) async fn handle(
    app: &AppHandle,
    paths: &LukitPaths,
    plugin_id: &str,
    action: &str,
    payload: Value,
) -> LukitResult<Value> {
    match action {
        "screen.capture" => {
            verify_plugin_permission(paths, plugin_id, "screen.capture")?;
            let hide_window = payload
                .get("hideWindow")
                .and_then(|v| v.as_bool())
                .unwrap_or(true);
            let restore_window = payload
                .get("restoreWindow")
                .and_then(|v| v.as_bool())
                .unwrap_or(true);
            let interactive = payload
                .get("interactive")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let explicit_region = parse_capture_region(&payload);
            let display_id_param = payload
                .get("displayId")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let target_param = payload
                .get("target")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty());

            // 在隐藏窗口前采集光标与多屏布局快照，确保多屏与高分屏对齐准确
            let snapshot = window::list_displays_snapshot(app);

            let (resolved_target, resolved_display_id, resolved_bounds, resolved_scale, cap_region) =
                if let Some(r) = explicit_region {
                    let cx = r.x.saturating_add((r.width / 2) as i32);
                    let cy = r.y.saturating_add((r.height / 2) as i32);
                    let matched = snapshot.displays.iter().find(|d| {
                        cx >= d.bounds.x
                            && cx < d.bounds.x.saturating_add(d.bounds.width as i32)
                            && cy >= d.bounds.y
                            && cy < d.bounds.y.saturating_add(d.bounds.height as i32)
                    });
                    let scale = matched
                        .or_else(|| snapshot.displays.iter().find(|d| d.is_primary))
                        .map(|d| d.scale_factor)
                        .unwrap_or(1.0);
                    let bounds = window::DisplayRect {
                        x: r.x,
                        y: r.y,
                        width: r.width,
                        height: r.height,
                    };
                    (
                        "region".to_string(),
                        matched.map(|d| d.id.clone()),
                        bounds,
                        scale,
                        Some(r),
                    )
                } else {
                    let selector = match (target_param, display_id_param) {
                        (Some(t), Some(did)) if t.eq_ignore_ascii_case("display") => Some(did),
                        (Some(t), _) => Some(t),
                        (None, Some(did)) => Some(did),
                        (None, None) => Some("cursor"),
                    };
                    let target_label = if target_param
                        .map(|t| t.eq_ignore_ascii_case("virtual"))
                        .unwrap_or(false)
                    {
                        "virtual"
                    } else if target_param
                        .map(|t| t.eq_ignore_ascii_case("primary"))
                        .unwrap_or(false)
                    {
                        "primary"
                    } else if display_id_param.is_some() {
                        "display"
                    } else {
                        "cursor"
                    };

                    if let Some(resolved) = window::resolve_display_target(&snapshot, selector) {
                        let b = resolved.bounds;
                        let cr = if interactive {
                            None
                        } else {
                            Some(CaptureRegion {
                                x: b.x,
                                y: b.y,
                                width: b.width,
                                height: b.height,
                            })
                        };
                        (
                            target_label.to_string(),
                            resolved.id,
                            b,
                            resolved.scale_factor,
                            cr,
                        )
                    } else {
                        let vb = snapshot.virtual_bounds;
                        (
                            "virtual".to_string(),
                            None,
                            vb,
                            1.0,
                            None,
                        )
                    }
                };

            let compression = parse_png_compression(&payload, PngCompression::Fast);
            let capture_format = parse_capture_format(&payload);
            let save_to_blob = payload
                .get("saveToBlob")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            if let Some(ref key) = save_to_blob {
                verify_plugin_permission(paths, plugin_id, "storage.write")?;
                validate_blob_key(key)?;
            }
            let default_encoding = if save_to_blob.is_some() {
                ImageEncoding::None
            } else if capture_format == CaptureFormat::RawRgba {
                ImageEncoding::Frame
            } else {
                ImageEncoding::DataUrl
            };
            let encoding = parse_image_encoding(&payload, default_encoding);
            let hide_delay_ms = payload
                .get("hideDelayMs")
                .and_then(|v| v.as_u64())
                .unwrap_or(40)
                .clamp(0, 1000);

            let was_visible = if hide_window {
                hide_windows_on_main_thread_sync(app, None)
            } else {
                false
            };

            let app_for_cap = app.clone();
            let include_initial_element = payload
                .get("includeInitialElement")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let preload_ui_snapshot = payload
                .get("preloadUiSnapshot")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let initial_cursor = snapshot.cursor;
            let initial_viewport = snapshot.virtual_bounds;

            // P0-1: 在抓屏的同一时刻并行探测初始光标最深层元素（此时无全屏遮罩遮挡，一步命中）
            let initial_elem_handle = if include_initial_element {
                initial_cursor.map(|(cx, cy)| {
                    let elem_opts: InspectElementOptions =
                        serde_json::from_value(payload.clone()).unwrap_or_default();
                    tauri::async_runtime::spawn_blocking(move || {
                        probe_element_at_latest(cx, cy, elem_opts)
                    })
                })
            } else {
                None
            };

            // P1: 可选后台预热内存空间索引，供遮罩显示后鼠标移动微秒级 hit-test
            if preload_ui_snapshot {
                let pid_snap = plugin_id.to_string();
                let snap_opts = UiTreeSnapshotOptions::default();
                tauri::async_runtime::spawn_blocking(move || {
                    let snap = capture_ui_tree_snapshot(&snap_opts, initial_viewport);
                    let _ = store_ui_snapshot(&pid_snap, snap);
                });
            }

            let result = tauri::async_runtime::spawn_blocking(move || {
                if was_visible {
                    // 仅当隐藏前确实可见时才轮询等待窗口隐藏完成，并留出极短合成器刷新余量（默认 40ms，替代硬编码 160ms）
                    let poll_deadline =
                        std::time::Instant::now() + Duration::from_millis(60);
                    while std::time::Instant::now() < poll_deadline {
                        let still_visible = app_for_cap
                            .get_webview_window(window::MAIN_WINDOW_LABEL)
                            .and_then(|w| w.is_visible().ok())
                            .unwrap_or(false);
                        if !still_visible {
                            break;
                        }
                        std::thread::sleep(Duration::from_millis(8));
                    }
                    if hide_delay_ms > 0 {
                        std::thread::sleep(Duration::from_millis(hide_delay_ms));
                    }
                }
                match capture_format {
                    CaptureFormat::Png => capture_screen_png_bytes(cap_region, interactive, compression, was_visible),
                    CaptureFormat::RawRgba => capture_screen_raw_rgba_bytes(cap_region, interactive, was_visible),
                }
            })
            .await
            .map_err(|e| LukitError::InvalidPluginAction(format!("截屏后台任务异常：{e}")))?;

            if hide_window && restore_window && was_visible {
                let app_for_main = app.clone();
                let _ = app.run_on_main_thread(move || {
                    let _ = window::show_launcher(&app_for_main);
                });
            }

            let (width, height, cap_bytes) = result?;
            let (mime, format_str) = match capture_format {
                CaptureFormat::Png => ("image/png", "png"),
                CaptureFormat::RawRgba => ("application/octet-stream", "raw_rgba"),
            };
            let final_bounds = if interactive {
                window::DisplayRect {
                    x: resolved_bounds.x,
                    y: resolved_bounds.y,
                    width,
                    height,
                }
            } else {
                resolved_bounds
            };

            let mut obj = serde_json::Map::new();
            obj.insert("width".into(), json!(width));
            obj.insert("height".into(), json!(height));
            obj.insert("mime".into(), json!(mime));
            obj.insert("format".into(), json!(format_str));
            obj.insert("sizeBytes".into(), json!(cap_bytes.len()));
            obj.insert("target".into(), json!(resolved_target));
            obj.insert("displayId".into(), json!(resolved_display_id));
            obj.insert("scaleFactor".into(), json!(resolved_scale));
            obj.insert("bounds".into(), json!(final_bounds));
            obj.insert("displays".into(), json!(snapshot.displays));

            if let Some(ref key) = save_to_blob {
                let (_, total) = write_plugin_blob_bytes(paths, plugin_id, key, &cap_bytes)?;
                obj.insert("blobKey".into(), json!(key));
                obj.insert("blobTotalBytes".into(), json!(total));
            }
            if encoding == ImageEncoding::Frame {
                let (frame_id, total_bytes) = crate::plugin::capture_frames::put_capture_frame(
                    plugin_id,
                    width,
                    height,
                    mime,
                    format_str,
                    cap_bytes,
                );
                let frame_url = crate::plugin::protocol::build_plugin_entry_url(
                    plugin_id,
                    &format!("_capture/{frame_id}"),
                );
                obj.insert("frameId".into(), json!(frame_id));
                obj.insert("frameUrl".into(), json!(frame_url));
                obj.insert("frameTotalBytes".into(), json!(total_bytes));
            } else {
                attach_encoded_image(&mut obj, mime, &cap_bytes, encoding);
            }
            if let Some(handle) = initial_elem_handle {
                if let Ok(elem_opt) = handle.await {
                    obj.insert("initialElement".into(), json!(elem_opt));
                }
            }
            if include_initial_element {
                obj.insert(
                    "cursor".into(),
                    initial_cursor
                        .map(|(cx, cy)| json!({ "x": cx, "y": cy }))
                        .unwrap_or(Value::Null),
                );
            }
            if preload_ui_snapshot {
                obj.insert("uiSnapshotPreloading".into(), json!(true));
            }
            Ok(Value::Object(obj))
        }
        "screen.getCursor" => {
            load_enabled_manifest(paths, plugin_id)?;
            let snapshot = window::list_displays_snapshot(app);
            let cursor_val = snapshot
                .cursor
                .map(|(x, y)| json!({ "x": x, "y": y }))
                .unwrap_or(Value::Null);
            Ok(json!({
                "cursor": cursor_val,
                "cursorDisplayId": snapshot.cursor_display_id,
            }))
        }
        "screen.cropFrame" => {
            verify_plugin_permission(paths, plugin_id, "screen.capture")?;
            let frame_id = payload
                .get("frameId")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| LukitError::InvalidPluginAction("screen.cropFrame 缺少 frameId".into()))?;
            let x = payload.get("x").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
            let y = payload.get("y").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
            let width = payload
                .get("width")
                .and_then(|v| v.as_u64())
                .ok_or_else(|| LukitError::InvalidPluginAction("screen.cropFrame 缺少 width".into()))?
                as u32;
            let height = payload
                .get("height")
                .and_then(|v| v.as_u64())
                .ok_or_else(|| LukitError::InvalidPluginAction("screen.cropFrame 缺少 height".into()))?
                as u32;
            let frame = crate::plugin::capture_frames::get_capture_frame(plugin_id, frame_id)
                .ok_or_else(|| {
                    LukitError::InvalidPluginAction(format!("未找到或已过期的截屏帧：{frame_id}"))
                })?;
            let (out_w, out_h, cropped_rgba) =
                tauri::async_runtime::spawn_blocking(move || -> LukitResult<(u32, u32, Vec<u8>)> {
                    if frame.format == "raw_rgba" {
                        crate::plugin::capture_frames::crop_rgba_bytes(
                            frame.width,
                            frame.height,
                            &frame.bytes,
                            x,
                            y,
                            width,
                            height,
                        )
                        .map_err(LukitError::InvalidPluginAction)
                    } else {
                        let (src_w, src_h, src_rgba) = decode_png_bytes_to_rgba(&frame.bytes)?;
                        crate::plugin::capture_frames::crop_rgba_bytes(
                            src_w, src_h, &src_rgba, x, y, width, height,
                        )
                        .map_err(LukitError::InvalidPluginAction)
                    }
                })
                .await
                .map_err(|e| LukitError::InvalidPluginAction(format!("裁剪截屏帧异常：{e}")))??;
            let size_bytes = cropped_rgba.len();
            let (new_frame_id, total_bytes) = crate::plugin::capture_frames::put_capture_frame(
                plugin_id,
                out_w,
                out_h,
                "application/octet-stream",
                "raw_rgba",
                cropped_rgba,
            );
            let frame_url = crate::plugin::protocol::build_plugin_entry_url(
                plugin_id,
                &format!("_capture/{new_frame_id}"),
            );
            Ok(json!({
                "frameId": new_frame_id,
                "frameUrl": frame_url,
                "width": out_w,
                "height": out_h,
                "format": "raw_rgba",
                "mime": "application/octet-stream",
                "sizeBytes": size_bytes,
                "frameTotalBytes": total_bytes,
            }))
        }
        "screen.releaseFrame" => {
            verify_plugin_permission(paths, plugin_id, "screen.capture")?;
            let all = payload.get("all").and_then(|v| v.as_bool()).unwrap_or(false);
            let frame_id = if all {
                None
            } else {
                payload.get("frameId").and_then(|v| v.as_str())
            };
            let released = crate::plugin::capture_frames::release_capture_frame(plugin_id, frame_id);
            Ok(json!({ "ok": true, "released": released }))
        }
        "screen.listWindows" => {
            verify_plugin_permission(paths, plugin_id, "screen.capture")?;
            let include_minimized = payload
                .get("includeMinimized")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let windows = tauri::async_runtime::spawn_blocking(move || {
                list_desktop_windows(include_minimized)
            })
            .await
            .map_err(|e| LukitError::InvalidPluginAction(format!("窗口枚举任务异常：{e}")))?;
            Ok(json!({ "windows": windows }))
        }
        "screen.inspectElementAt" => {
            verify_plugin_permission(paths, plugin_id, "screen.capture")?;
            let x = payload
                .get("x")
                .and_then(|v| v.as_i64())
                .ok_or_else(|| LukitError::InvalidPluginAction("screen.inspectElementAt 缺少坐标 x".into()))?
                as i32;
            let y = payload
                .get("y")
                .and_then(|v| v.as_i64())
                .ok_or_else(|| LukitError::InvalidPluginAction("screen.inspectElementAt 缺少坐标 y".into()))?
                as i32;
            let opts: InspectElementOptions =
                serde_json::from_value(payload.clone()).unwrap_or_default();
            let latest_wins = payload
                .get("latestWins")
                .and_then(|v| v.as_bool())
                .unwrap_or(true);
            let element = tauri::async_runtime::spawn_blocking(move || {
                if latest_wins {
                    probe_element_at_latest(x, y, opts)
                } else {
                    inspect_element_at(x, y, &opts)
                }
            })
            .await
            .map_err(|e| LukitError::InvalidPluginAction(format!("元素探测任务异常：{e}")))?;
            Ok(json!({ "element": element }))
        }
        "screen.getUiTreeSnapshot" => {
            verify_plugin_permission(paths, plugin_id, "screen.capture")?;
            let opts: UiTreeSnapshotOptions =
                serde_json::from_value(payload.clone()).unwrap_or_default();
            let default_viewport = window::list_displays_snapshot(app).virtual_bounds;
            let snapshot = tauri::async_runtime::spawn_blocking(move || {
                capture_ui_tree_snapshot(&opts, default_viewport)
            })
            .await
            .map_err(|e| LukitError::InvalidPluginAction(format!("UI 树快照采集任务异常：{e}")))?;
            Ok(serde_json::to_value(snapshot)?)
        }
        "ui.inspectAt" => {
            verify_plugin_permission(paths, plugin_id, "screen.capture")?;
            let x = payload
                .get("x")
                .and_then(|v| v.as_i64())
                .ok_or_else(|| LukitError::InvalidPluginAction("ui.inspectAt 缺少坐标 x".into()))?
                as i32;
            let y = payload
                .get("y")
                .and_then(|v| v.as_i64())
                .ok_or_else(|| LukitError::InvalidPluginAction("ui.inspectAt 缺少坐标 y".into()))?
                as i32;
            let opts: InspectElementOptions =
                serde_json::from_value(payload.clone()).unwrap_or_default();
            let element = tauri::async_runtime::spawn_blocking(move || {
                probe_element_at_latest(x, y, opts)
            })
            .await
            .map_err(|e| LukitError::InvalidPluginAction(format!("UI 探测任务异常：{e}")))?;
            Ok(json!({ "element": element, "source": "uia" }))
        }
        "ui.probeSnapshot" => {
            verify_plugin_permission(paths, plugin_id, "screen.capture")?;
            let opts: UiTreeSnapshotOptions =
                serde_json::from_value(payload.clone()).unwrap_or_default();
            let include_nodes = payload
                .get("includeNodes")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let default_viewport = window::list_displays_snapshot(app).virtual_bounds;
            let pid_owned = plugin_id.to_string();
            let (meta, raw_opt) = tauri::async_runtime::spawn_blocking(move || {
                let snap = capture_ui_tree_snapshot(&opts, default_viewport);
                let raw = if include_nodes {
                    Some(snap.clone())
                } else {
                    None
                };
                let meta = store_ui_snapshot(&pid_owned, snap);
                (meta, raw)
            })
            .await
            .map_err(|e| LukitError::InvalidPluginAction(format!("UI 快照索引异常：{e}")))?;
            let mut out = json!({
                "snapshotId": meta.snapshot_id,
                "nodeCount": meta.node_count,
                "windowCount": meta.window_count,
                "elapsedMs": meta.elapsed_ms,
                "source": meta.source,
                "truncated": meta.truncated,
            });
            if let Some(raw) = raw_opt {
                if let Some(obj) = out.as_object_mut() {
                    obj.insert("snapshot".into(), serde_json::to_value(raw)?);
                }
            }
            Ok(out)
        }
        "ui.hitTest" => {
            verify_plugin_permission(paths, plugin_id, "screen.capture")?;
            let x = payload
                .get("x")
                .and_then(|v| v.as_i64())
                .ok_or_else(|| LukitError::InvalidPluginAction("ui.hitTest 缺少坐标 x".into()))?
                as i32;
            let y = payload
                .get("y")
                .and_then(|v| v.as_i64())
                .ok_or_else(|| LukitError::InvalidPluginAction("ui.hitTest 缺少坐标 y".into()))?
                as i32;
            let include_ancestors = payload
                .get("includeAncestors")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let max_ancestors = payload
                .get("maxAncestors")
                .and_then(|v| v.as_u64())
                .unwrap_or(12)
                .clamp(0, 32) as usize;
            let include_siblings = payload
                .get("includeSiblings")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let max_siblings = payload
                .get("maxSiblings")
                .and_then(|v| v.as_u64())
                .unwrap_or(48)
                .clamp(0, 128) as usize;
            let fallback_to_uia = payload
                .get("fallbackToUia")
                .or_else(|| payload.get("fallbackToLive"))
                .and_then(|v| v.as_bool())
                .unwrap_or(true);

            if let Some(snap_hit) = hit_test_snapshot(
                plugin_id,
                x,
                y,
                include_ancestors,
                max_ancestors,
                include_siblings,
                max_siblings,
            ) {
                let needs_refine = fallback_to_uia
                    && (snap_hit.truncated || is_coarse_container_role(&snap_hit.role));
                if needs_refine {
                    let opts: InspectElementOptions =
                        serde_json::from_value(payload.clone()).unwrap_or_default();
                    let refined = tauri::async_runtime::spawn_blocking(move || {
                        probe_element_at_latest(x, y, opts)
                    })
                    .await
                    .ok()
                    .flatten();
                    if let Some(uia_elem) = refined {
                        let snap_area = (snap_hit.element.bounds.width as u64)
                            .saturating_mul(snap_hit.element.bounds.height as u64);
                        let uia_area = (uia_elem.bounds.width as u64)
                            .saturating_mul(uia_elem.bounds.height as u64);
                        let role_upgraded = uia_area == snap_area
                            && is_coarse_container_role(&snap_hit.role)
                            && uia_elem
                                .role
                                .as_deref()
                                .map(|r| !is_coarse_container_role(r))
                                .unwrap_or(false);
                        if uia_area > 0 && (uia_area < snap_area || role_upgraded) {
                            return Ok(json!({
                                "element": uia_elem,
                                "source": "uia",
                                "snapshotId": snap_hit.snapshot_id,
                            }));
                        }
                    }
                }
                return Ok(json!({
                    "element": snap_hit.element,
                    "source": "snapshot",
                    "snapshotId": snap_hit.snapshot_id,
                }));
            }
            if fallback_to_uia {
                let opts: InspectElementOptions =
                    serde_json::from_value(payload.clone()).unwrap_or_default();
                let elem = tauri::async_runtime::spawn_blocking(move || {
                    probe_element_at_latest(x, y, opts)
                })
                .await
                .map_err(|e| LukitError::InvalidPluginAction(format!("UI 回退探测异常：{e}")))?;
                return Ok(json!({
                    "element": elem,
                    "source": "uia",
                }));
            }
            Ok(json!({ "element": Value::Null, "source": "miss" }))
        }
        "ui.clearSnapshot" => {
            verify_plugin_permission(paths, plugin_id, "screen.capture")?;
            clear_ui_snapshot(plugin_id);
            Ok(json!({ "ok": true }))
        }
        "ocr.getCapabilities" => {
            verify_plugin_permission(paths, plugin_id, "ocr.read")?;
            let ocr_cfg = app
                .state::<crate::commands::AppState>()
                .config
                .lock()
                .map(|c| c.ocr.clone())
                .unwrap_or_default();
            let caps = ocr::get_capabilities(paths, &ocr_cfg);
            Ok(serde_json::to_value(caps)?)
        }
        "ocr.recognize" => {
            verify_plugin_permission(paths, plugin_id, "ocr.read")?;
            let lang = payload
                .get("lang")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            let engine_override = payload
                .get("engine")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            let return_word_box = payload
                .get("returnWordBox")
                .and_then(|v| v.as_bool())
                .unwrap_or(true);
            let ocr_cfg = app
                .state::<crate::commands::AppState>()
                .config
                .lock()
                .map(|c| c.ocr.clone())
                .unwrap_or_default();
            let skip_cls = payload
                .get("skipCls")
                .and_then(|v| v.as_bool())
                .unwrap_or(ocr_cfg.skip_cls);

            // 支持五种输入来源：零拷贝 frameId（支持可选 region 原生裁剪）| 已授权 filePath | 私有 Blob blobKey | base64 | dataUrl
            enum OcrInputSource {
                Frame(String),
                FilePath(String),
                Blob(std::path::PathBuf, String),
                Base64(String),
            }

            let crop_region = parse_frame_crop_region(&payload)?;
            let input_source = if let Some(frame_id) = payload
                .get("frameId")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                OcrInputSource::Frame(frame_id.to_string())
            } else if let Some(file_path_raw) = payload
                .get("filePath")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                OcrInputSource::FilePath(file_path_raw.to_string())
            } else if let Some(blob_key) = payload
                .get("blobKey")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                verify_plugin_permission(paths, plugin_id, "storage.read")?;
                validate_blob_key(blob_key)?;
                OcrInputSource::Blob(
                    paths.plugin_blobs_dir(plugin_id).join(blob_key),
                    blob_key.to_string(),
                )
            } else if let Some(raw_b64) = payload
                .get("dataUrl")
                .or_else(|| payload.get("base64"))
                .and_then(|v| v.as_str())
                .filter(|s| !s.trim().is_empty())
            {
                OcrInputSource::Base64(raw_b64.to_string())
            } else {
                return Err(LukitError::InvalidPluginAction(
                    "ocr.recognize 必须传入 frameId、filePath、blobKey、base64 或 dataUrl 之一".into(),
                ));
            };

            let paths_cloned = paths.clone();
            let pid_owned = plugin_id.to_string();
            let res = tauri::async_runtime::spawn_blocking(move || {
                let (width, height, rgba) = match input_source {
                    OcrInputSource::Frame(frame_id) => {
                        resolve_frame_rgba(&pid_owned, &frame_id, crop_region)?
                    }
                    OcrInputSource::FilePath(file_path_raw) => {
                        let canonical = super::super::media_scope::verify_path_authorized(
                            &pid_owned,
                            &file_path_raw,
                        )?;
                        let (dw, dh, drgba) =
                            super::super::system_io::decode_image_file_to_rgba(&canonical)?;
                        if let Some(r) = crop_region {
                            super::super::system_io::transform_rgba(
                                dw,
                                dh,
                                &drgba,
                                0,
                                false,
                                false,
                                Some((r.x.max(0) as u32, r.y.max(0) as u32, r.width, r.height)),
                            )
                        } else {
                            (dw, dh, drgba)
                        }
                    }
                    OcrInputSource::Blob(blob_path, blob_key) => {
                        let bytes = fs::read(&blob_path).map_err(|_| {
                            LukitError::InvalidPluginAction(format!("未找到指定 Blob：{blob_key}"))
                        })?;
                        decode_png_bytes_to_rgba(&bytes)?
                    }
                    OcrInputSource::Base64(raw_b64) => {
                        let clean = strip_base64_prefix(&raw_b64);
                        let bytes = BASE64_STANDARD.decode(clean).map_err(|e| {
                            LukitError::InvalidPluginAction(format!("OCR 图片 Base64 解码失败：{e}"))
                        })?;
                        decode_png_bytes_to_rgba(&bytes)?
                    }
                };
                let req = ocr::OcrRequest {
                    width,
                    height,
                    rgba: &rgba,
                    lang: lang.as_deref(),
                    skip_cls,
                    return_word_box,
                };
                ocr::recognize_with_fallback(
                    &paths_cloned,
                    &ocr_cfg,
                    &req,
                    engine_override.as_deref(),
                )
            })
            .await
            .map_err(|e| LukitError::InvalidPluginAction(format!("OCR 后台任务异常：{e}")))??;
            Ok(serde_json::to_value(res)?)
        }
        "input.sendWheel" => {
            verify_plugin_permission(paths, plugin_id, "input.simulate")?;
            let x = payload.get("x").and_then(|v| v.as_i64()).map(|v| v as i32);
            let y = payload.get("y").and_then(|v| v.as_i64()).map(|v| v as i32);
            let delta_y = payload
                .get("deltaY")
                .and_then(|v| v.as_i64())
                .unwrap_or(0) as i32;
            let delta_x = payload
                .get("deltaX")
                .and_then(|v| v.as_i64())
                .unwrap_or(0) as i32;
            tauri::async_runtime::spawn_blocking(move || simulate_mouse_wheel(x, y, delta_y, delta_x))
                .await
                .map_err(|e| LukitError::InvalidPluginAction(format!("滚轮注入任务异常：{e}")))??;
            Ok(json!({ "ok": true, "deltaY": delta_y, "deltaX": delta_x }))
        }
        _ => Err(LukitError::InvalidPluginAction(format!("未知的插件动作：{action}"))),
    }
}
