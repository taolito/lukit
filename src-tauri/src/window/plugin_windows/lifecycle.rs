use tauri::{
    AppHandle, Emitter, Manager, PhysicalPosition, PhysicalSize, Position, Size, WebviewUrl,
    WebviewWindow, WebviewWindowBuilder, WindowEvent,
};

use crate::error::{LukitError, LukitResult};
use crate::plugin::manifest::{validate_plugin_id, PluginManifest, PluginWindowSpec};
use crate::plugin::protocol::build_plugin_entry_url;
use crate::window::chrome::{
    hide_launcher_and_exit_plugin, strip_windows_nonclient_chrome_with_options,
    BorderlessChromeOptions,
};
use crate::window::focus::{
    capture_external_foreground_window, force_activate_window, is_window_foreground_or_owned,
    BLUR_CONFIRM_DELAY_MS,
};
use crate::window::layout::{
    apply_window_physical_bounds, build_plugin_window_label,
    compute_plugin_window_rect_with_layout, find_cursor_position_from_app, plugin_window_prefix,
    validate_window_mode, PluginWindowInfo, PluginWindowOptions, WindowLayoutSpec,
};
use crate::window::{EVENT_PLUGIN_INVALIDATED, MAX_WINDOWS_PER_PLUGIN};

use super::appearance::{
    apply_window_exclude_from_capture, apply_window_opacity, hide_window_reliable,
    resolve_owned_plugin_window, set_plugin_window_pinned, show_window_no_activate,
};
use super::init_script::build_standalone_init_script;
use super::outside_click::{register_no_activate_blur_watch, unregister_no_activate_blur_watch};
use super::state::{
    clear_plugin_window_tracking, emit_plugin_window_bounds, emit_plugin_window_lifecycle,
    is_plugin_window_in_taskbar, is_plugin_window_within_grace, mark_plugin_window_shown,
    plugin_blur_map, plugin_no_activate_set, plugin_owner_map, plugin_shown_map,
    plugin_taskbar_set, plugin_transparent_set, should_debounce_plugin_toggle,
    PLUGIN_COLD_BLUR_GRACE_MS, PLUGIN_WARM_BLUR_GRACE_MS,
};

pub(in crate::window) fn snapshot_window_info(win: &WebviewWindow, mode_hint: &str) -> PluginWindowInfo {
    let pos = win.outer_position().unwrap_or(PhysicalPosition::new(0, 0));
    let size = win.outer_size().unwrap_or(PhysicalSize::new(0, 0));
    let visible = win.is_visible().unwrap_or(false);
    let scale_factor = win
        .scale_factor()
        .ok()
        .filter(|s| s.is_finite() && *s > 0.0)
        .unwrap_or(1.0);
    PluginWindowInfo {
        label: win.label().to_string(),
        mode: mode_hint.to_string(),
        visible,
        width: size.width,
        height: size.height,
        x: pos.x,
        y: pos.y,
        scale_factor,
    }
}

/// 打开或聚焦插件的独立窗口（支持 fullscreen-overlay / floating / custom）
pub fn open_plugin_window(
    app: &AppHandle,
    plugin_id: &str,
    opts: PluginWindowOptions,
) -> LukitResult<PluginWindowInfo> {
    validate_plugin_id(plugin_id)?;
    capture_external_foreground_window();
    let mode = validate_window_mode(&opts.mode)?;
    let perf_profile = crate::memory::WindowPerformanceProfile::resolve(
        opts.performance_profile.as_deref(),
        mode,
    );
    let label = build_plugin_window_label(plugin_id, opts.label_suffix.as_deref());
    let cursor_pos = find_cursor_position_from_app(app);
    let transparent = match mode {
        "fullscreen-overlay" => true,
        _ => opts.transparent.unwrap_or(false),
    };
    let decorations = match mode {
        "fullscreen-overlay" => false,
        "custom" => opts.decorations.unwrap_or(false),
        _ => opts.decorations.unwrap_or(true),
    };

    // 若同名独立窗口已存在：静默预热直接返回；否则按配置隐藏主窗、重定位、激活并透传最新参数
    if let Some(existing) = app.get_webview_window(&label) {
        if opts.silent_prewarm {
            return Ok(snapshot_window_info(&existing, mode));
        }
        if opts.hide_main_window && crate::window::MAIN_VISIBLE.load(std::sync::atomic::Ordering::Acquire) {
            let _ = hide_launcher_and_exit_plugin(app);
        }
        if !decorations {
            strip_windows_nonclient_chrome_with_options(
                &existing,
                BorderlessChromeOptions::for_window(mode == "fullscreen-overlay" || transparent)
                    .with_taskbar(is_plugin_window_in_taskbar(&label)),
            );
        }
        let is_cursor_anchor = opts
            .layout
            .anchor
            .as_deref()
            .map(|a| a.trim().eq_ignore_ascii_case("cursor"))
            .unwrap_or(false);
        if is_cursor_anchor
            || opts.display_target.is_some()
            || !existing.is_visible().unwrap_or(false)
        {
            let snapshot = crate::window::layout::list_displays_snapshot(app);
            if let Some(target) =
                crate::window::layout::resolve_display_target(&snapshot, opts.display_target.as_deref())
            {
                let (x, y, width, height) = compute_plugin_window_rect_with_layout(
                    mode,
                    target.bounds.x,
                    target.bounds.y,
                    target.bounds.width,
                    target.bounds.height,
                    target.work_area.x,
                    target.work_area.y,
                    target.work_area.width,
                    target.work_area.height,
                    target.scale_factor,
                    &opts.layout,
                    cursor_pos,
                );
                apply_window_physical_bounds(&existing, x, y, width, height);
            }
        }
        if let Some(exclude) = opts.exclude_from_capture {
            let _ = apply_window_exclude_from_capture(&existing, exclude);
        }
        if let Some(ignore) = opts.ignore_cursor_events {
            let _ = existing.set_ignore_cursor_events(ignore);
        }
        if let Some(opacity) = opts.opacity {
            let _ = apply_window_opacity(&existing, opacity);
        }
        crate::memory::on_plugin_window_shown(&existing, &label, Some(perf_profile));
        mark_plugin_window_shown(&label, PLUGIN_WARM_BLUR_GRACE_MS);
        if opts.focus.unwrap_or(true) {
            if let Ok(mut set) = plugin_no_activate_set().lock() {
                set.remove(&label);
            }
            unregister_no_activate_blur_watch(&label);
            force_activate_window(&existing);
        } else {
            if let Ok(mut set) = plugin_no_activate_set().lock() {
                set.insert(label.clone());
            }
            let existing_topmost = if is_plugin_window_in_taskbar(&label) {
                opts.always_on_top.unwrap_or(false)
            } else {
                opts.always_on_top
                    .unwrap_or_else(|| matches!(mode, "fullscreen-overlay" | "custom"))
            };
            show_window_no_activate(&existing, existing_topmost);
            let should_hide_on_blur = if is_plugin_window_in_taskbar(&label) {
                false
            } else {
                plugin_blur_map()
                    .lock()
                    .ok()
                    .and_then(|m| m.get(&label).map(|(h, _)| *h))
                    .unwrap_or(opts.hide_on_blur.unwrap_or(false))
            };
            if should_hide_on_blur {
                register_no_activate_blur_watch(app, &label);
            }
        }
        let fc_opt = opts.feature_code.as_deref().map(str::trim).filter(|s| !s.is_empty());
        if fc_opt.is_some() || opts.params.is_some() {
            let fc_json = fc_opt
                .and_then(|fc| serde_json::to_string(fc).ok())
                .unwrap_or_else(|| "null".to_string());
            let params_json = opts
                .params
                .as_ref()
                .and_then(|p| serde_json::to_string(p).ok())
                .unwrap_or_else(|| "null".to_string());
            let _ = existing.eval(&format!(
                "window.__lukitApplyFeature && window.__lukitApplyFeature({fc_json}, {params_json});"
            ));
        }
        emit_plugin_window_lifecycle(&existing, &label, "shown", "open");
        return Ok(snapshot_window_info(&existing, mode));
    }

    // 限制单个插件同时开启的独立窗口上限，防止资源滥用
    let max_allowed = opts.max_windows.unwrap_or(MAX_WINDOWS_PER_PLUGIN);
    let prefix = plugin_window_prefix(plugin_id);
    let existing_count = app
        .webview_windows()
        .keys()
        .filter(|k| k.starts_with(&prefix))
        .count();
    if existing_count >= max_allowed {
        return Err(LukitError::InvalidPluginAction(format!(
            "插件 {plugin_id} 最多同时打开 {max_allowed} 个独立窗口，请先关闭已有窗口"
        )));
    }

    if !opts.silent_prewarm
        && opts.hide_main_window
        && crate::window::MAIN_VISIBLE.load(std::sync::atomic::Ordering::Acquire)
    {
        let _ = hide_launcher_and_exit_plugin(app);
    }

    let entry_file = if opts.entry.trim().is_empty() {
        "index.html"
    } else {
        opts.entry.trim()
    };
    let entry_url_str = build_plugin_entry_url(plugin_id, entry_file);
    let parsed_url = tauri::Url::parse(&entry_url_str).map_err(|e| {
        LukitError::InvalidPluginAction(format!("构造插件独立窗口入口 URL 失败：{e}"))
    })?;

    let snapshot = crate::window::layout::list_displays_snapshot(app);
    let (mon_x, mon_y, mon_w, mon_h, work_x, work_y, work_w, work_h, scale) =
        if let Some(target) =
            crate::window::layout::resolve_display_target(&snapshot, opts.display_target.as_deref())
        {
            (
                target.bounds.x,
                target.bounds.y,
                target.bounds.width,
                target.bounds.height,
                target.work_area.x,
                target.work_area.y,
                target.work_area.width,
                target.work_area.height,
                target.scale_factor,
            )
        } else {
            (0, 0, 1920, 1080, 0, 0, 1920, 1040, 1.0)
        };

    let (x, y, width, height) = compute_plugin_window_rect_with_layout(
        mode,
        mon_x,
        mon_y,
        mon_w,
        mon_h,
        work_x,
        work_y,
        work_w,
        work_h,
        scale,
        &opts.layout,
        cursor_pos,
    );

    // 默认遵循宿主“用完即走”原则（skip_taskbar = true）；
    // 仅当插件在 manifest.json 中显式声明 skipTaskbar: false 时才允许进入系统任务栏
    let skip_taskbar = opts.skip_taskbar.unwrap_or(true);
    let in_taskbar = !skip_taskbar;
    // 进入系统任务栏的窗口按正常桌面应用处理，默认不置顶（除非显式声明 alwaysOnTop: true 或手动钉住）
    let always_on_top = if in_taskbar {
        opts.always_on_top.unwrap_or(false)
    } else {
        match mode {
            "fullscreen-overlay" | "custom" => opts.always_on_top.unwrap_or(true),
            _ => opts.always_on_top.unwrap_or(false),
        }
    };
    let resizable = opts.resizable.unwrap_or(mode == "floating");
    let shadow = opts
        .shadow
        .unwrap_or(!transparent && mode != "fullscreen-overlay");
    // 进入系统任务栏的窗口不因点击外部/失焦关闭，需按 Esc 或显式关闭
    let hide_on_blur = if in_taskbar {
        false
    } else {
        opts.hide_on_blur.unwrap_or(false)
    };

    let title = opts
        .title
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| format!("Lukit · {plugin_id}"));

    let (cur_theme, cur_material) = app
        .try_state::<crate::commands::AppState>()
        .and_then(|s| s.config.lock().ok().map(|c| (c.theme.clone(), c.material.clone())))
        .unwrap_or_else(|| ("dark".to_string(), "mica".to_string()));
    let reusable_flag = opts
        .reusable
        .unwrap_or_else(|| matches!(mode, "fullscreen-overlay" | "custom"));
    let init_script = build_standalone_init_script(
        plugin_id,
        &label,
        mode,
        opts.feature_code.as_deref(),
        &cur_theme,
        &cur_material,
        reusable_flag,
        in_taskbar,
        opts.params.as_ref(),
        opts.silent_prewarm,
    );

    #[allow(unused_mut)]
    let safe_scale = if scale.is_finite() && scale > 0.0 { scale } else { 1.0 };
    let logical_w = (width as f64 / safe_scale).max(1.0);
    let logical_h = (height as f64 / safe_scale).max(1.0);

    let allow_focus = opts.focus.unwrap_or(true);
    let nav_plugin_id = plugin_id.to_string();
    let mut builder = WebviewWindowBuilder::new(app, &label, WebviewUrl::External(parsed_url))
        .title(&title)
        .inner_size(logical_w, logical_h)
        .decorations(decorations)
        .transparent(transparent)
        .always_on_top(always_on_top)
        .skip_taskbar(skip_taskbar)
        .resizable(resizable)
        .shadow(shadow)
        .focused(allow_focus)
        .visible(false)
        .on_navigation(move |url| {
            let s = url.as_str();
            s == "about:blank" || crate::plugin::protocol::is_plugin_origin_url(s, &nav_plugin_id)
        })
        .initialization_script(&init_script);
    #[cfg(target_os = "windows")]
    {
        builder = builder.additional_browser_args(crate::memory::WEBVIEW_BROWSER_ARGS);
    }
    let win = builder.build()?;
    if !decorations {
        strip_windows_nonclient_chrome_with_options(
            &win,
            BorderlessChromeOptions::for_window(mode == "fullscreen-overlay" || transparent)
                .with_taskbar(in_taskbar),
        );
    }
    if in_taskbar {
        if let Ok(mut set) = plugin_taskbar_set().lock() {
            set.insert(label.clone());
        }
        super::taskbar::configure_plugin_window_taskbar(app, &win, plugin_id, &label, &title, opts.taskbar_group.as_deref(), opts.taskbar_icon.as_deref());
    }
    crate::memory::on_plugin_window_created(&win, &label, perf_profile);

    apply_window_physical_bounds(&win, x, y, width, height);

    let reuse_on_blur = opts
        .reusable
        .unwrap_or_else(|| matches!(mode, "fullscreen-overlay" | "custom"));
    if let Ok(mut map) = plugin_blur_map().lock() {
        map.insert(label.clone(), (hide_on_blur, reuse_on_blur));
    }
    if let Ok(mut owners) = plugin_owner_map().lock() {
        owners.insert(label.clone(), plugin_id.to_string());
    }
    if transparent {
        if let Ok(mut set) = plugin_transparent_set().lock() {
            set.insert(label.clone());
        }
    }
    {
        let win_clone = win.clone();
        let label_for_event = label.clone();
        let plugin_id_for_drop = plugin_id.to_string();
        win.on_window_event(move |event| match event {
            WindowEvent::DragDrop(tauri::DragDropEvent::Drop { paths, position }) => {
                let mut items = Vec::new();
                for p in paths {
                    if let Ok(token) = crate::plugin::gateway::media_scope::grant_file_with_sibling_dir(
                        &plugin_id_for_drop,
                        p,
                    ) {
                        let canonical = std::fs::canonicalize(p).unwrap_or_else(|_| p.clone());
                        let clean_path =
                            crate::plugin::gateway::strip_windows_verbatim_prefix(&canonical);
                        let is_dir = canonical.is_dir();
                        let dir = if is_dir {
                            clean_path.clone()
                        } else {
                            canonical
                                .parent()
                                .map(crate::plugin::gateway::strip_windows_verbatim_prefix)
                                .unwrap_or_default()
                        };
                        let file_url = if is_dir {
                            None
                        } else {
                            Some(crate::plugin::gateway::media_scope::build_media_file_url(
                                &plugin_id_for_drop,
                                &token,
                                &canonical,
                            ))
                        };
                        let thumb_url = if is_dir {
                            None
                        } else {
                            Some(crate::plugin::gateway::media_scope::build_media_thumb_url(
                                &plugin_id_for_drop,
                                &token,
                                &canonical,
                                256,
                            ))
                        };
                        items.push(serde_json::json!({
                            "path": clean_path,
                            "name": canonical.file_name().and_then(|n| n.to_str()).unwrap_or(""),
                            "isDir": is_dir,
                            "dir": dir,
                            "fileUrl": file_url,
                            "thumbUrl": thumb_url,
                        }));
                    }
                }
                if !items.is_empty() {
                    let drop_payload = serde_json::json!({
                        "protocolVersion": 2,
                        "type": "lukit://file-drop",
                        "pluginId": plugin_id_for_drop,
                        "label": label_for_event,
                        "position": { "x": position.x, "y": position.y },
                        "x": position.x,
                        "y": position.y,
                        "files": items,
                    });
                    crate::window::dispatch_plugin_window_message(&win_clone, &drop_payload);
                }
            }
            WindowEvent::Focused(false) => {
                capture_external_foreground_window();
                if is_plugin_window_within_grace(&label_for_event)
                    || crate::window::focus::is_modal_dialog_active()
                {
                    return;
                }
                let shown_stamp = plugin_shown_map()
                    .lock()
                    .ok()
                    .and_then(|m| m.get(&label_for_event).map(|(ts, _)| *ts))
                    .unwrap_or(0);
                let win_check = win_clone.clone();
                let lbl_check = label_for_event.clone();
                std::thread::spawn(move || {
                    std::thread::sleep(std::time::Duration::from_millis(BLUR_CONFIRM_DELAY_MS));
                    if is_plugin_window_within_grace(&lbl_check)
                        || crate::window::focus::is_modal_dialog_active()
                    {
                        return;
                    }
                    let current_stamp = plugin_shown_map()
                        .lock()
                        .ok()
                        .and_then(|m| m.get(&lbl_check).map(|(ts, _)| *ts))
                        .unwrap_or(0);
                    if current_stamp != shown_stamp {
                        return;
                    }
                    if is_plugin_window_in_taskbar(&lbl_check) {
                        return;
                    }
                    let (should_hide, should_reuse) = plugin_blur_map()
                        .lock()
                        .ok()
                        .and_then(|m| m.get(&lbl_check).copied())
                        .unwrap_or((false, true));
                    if !should_hide {
                        return;
                    }
                    let app_h = win_check.app_handle().clone();
                    let _ = app_h.run_on_main_thread(move || {
                        if is_plugin_window_within_grace(&lbl_check)
                            || crate::window::focus::is_modal_dialog_active()
                            || !win_check.is_visible().unwrap_or(false)
                            || is_window_foreground_or_owned(&win_check)
                        {
                            return;
                        }
                        unregister_no_activate_blur_watch(&lbl_check);
                        if should_reuse {
                            emit_plugin_window_lifecycle(&win_check, &lbl_check, "hidden", "blur");
                            hide_window_reliable(&win_check);
                            crate::memory::on_plugin_window_hidden(win_check.app_handle(), &lbl_check);
                        } else {
                            let _ = win_check.close();
                        }
                    });
                });
            }
            WindowEvent::Moved(_) => {
                emit_plugin_window_bounds(&win_clone, &label_for_event, "moved");
            }
            WindowEvent::Resized(size) => {
                if size.width > 0 && size.height > 0 {
                    super::hit_region::reapply_plugin_window_hit_region(
                        &win_clone,
                        &label_for_event,
                        None,
                    );
                }
                emit_plugin_window_bounds(&win_clone, &label_for_event, "resized");
            }
            WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
                super::hit_region::reapply_plugin_window_hit_region(
                    &win_clone,
                    &label_for_event,
                    Some(*scale_factor),
                );
                emit_plugin_window_bounds(&win_clone, &label_for_event, "scale-changed");
            }
            WindowEvent::Destroyed => {
                super::taskbar::clear_plugin_window_taskbar(&win_clone);
                clear_plugin_window_tracking(&label_for_event);
                let _ = crate::plugin::gateway::stream::cancel_plugin_window_streams(
                    &plugin_id_for_drop,
                    &label_for_event,
                );
                let remaining = list_plugin_windows(win_clone.app_handle(), &plugin_id_for_drop)
                    .map(|list| list.len())
                    .unwrap_or(0);
                if remaining == 0 {
                    crate::plugin::gateway::media_scope::clear_plugin_media_scope(
                        &plugin_id_for_drop,
                    );
                    let _ = crate::plugin::capture_frames::release_capture_frame(
                        &plugin_id_for_drop,
                        None,
                    );
                }
                crate::memory::schedule_idle_convergence_after_plugin_destroy(
                    win_clone.app_handle(),
                );
            }
            _ => {}
        });
    }

    if let Some(exclude) = opts.exclude_from_capture {
        let _ = apply_window_exclude_from_capture(&win, exclude);
    }
    if let Some(ignore) = opts.ignore_cursor_events {
        let _ = win.set_ignore_cursor_events(ignore);
    }
    if let Some(opacity) = opts.opacity {
        let _ = apply_window_opacity(&win, opacity);
    }

    if !opts.silent_prewarm {
        mark_plugin_window_shown(&label, PLUGIN_COLD_BLUR_GRACE_MS);
        if allow_focus {
            if let Ok(mut set) = plugin_no_activate_set().lock() {
                set.remove(&label);
            }
            force_activate_window(&win);
        } else {
            if let Ok(mut set) = plugin_no_activate_set().lock() {
                set.insert(label.clone());
            }
            show_window_no_activate(&win, always_on_top);
            if hide_on_blur {
                register_no_activate_blur_watch(app, &label);
            }
        }
    } else if !allow_focus {
        if let Ok(mut set) = plugin_no_activate_set().lock() {
            set.insert(label.clone());
        }
    }

    Ok(PluginWindowInfo {
        label,
        mode: mode.to_string(),
        visible: !opts.silent_prewarm,
        width,
        height,
        x,
        y,
        scale_factor: safe_scale,
    })
}

/// 关闭指定插件的某个独立窗口或全部独立窗口（严格按插件前缀隔离）
pub fn close_plugin_windows(
    app: &AppHandle,
    plugin_id: &str,
    label_opt: Option<&str>,
) -> LukitResult<usize> {
    validate_plugin_id(plugin_id)?;
    let prefix = plugin_window_prefix(plugin_id);
    let mut closed = 0usize;

    if let Some(target_raw) = label_opt.map(str::trim).filter(|s| !s.is_empty()) {
        let target_label = if target_raw.starts_with(&prefix) {
            target_raw.to_string()
        } else {
            build_plugin_window_label(plugin_id, Some(target_raw))
        };
        if !target_label.starts_with(&prefix) {
            return Err(LukitError::PermissionDenied {
                plugin_id: plugin_id.to_string(),
                permission: "window.close(cross-plugin)".to_string(),
            });
        }
        if let Some(win) = app.get_webview_window(&target_label) {
            let _ = win.close();
            closed += 1;
        }
        return Ok(closed);
    }

    let targets: Vec<WebviewWindow> = app
        .webview_windows()
        .into_iter()
        .filter(|(label, _)| label.starts_with(&prefix))
        .map(|(_, win)| win)
        .collect();
    for win in targets {
        let _ = win.close();
        closed += 1;
    }
    Ok(closed)
}

/// 插件安装、覆盖升级、停用、卸载或强制结束时，统一回收该插件全部运行态资源：
/// 销毁独立窗口、释放零拷贝帧、强杀 Sidecar、清空附件/媒体/目录监听/UI 快照、清理托盘菜单并通知主窗移除 LRU 池
pub fn invalidate_plugin_runtime(app: &AppHandle, plugin_id: &str) {
    let _ = close_plugin_windows(app, plugin_id, None);
    let _ = crate::plugin::capture_frames::release_capture_frame(plugin_id, None);
    let _ = crate::plugin::sidecar_sessions::kill_sidecar_sessions(plugin_id, None);
    let _ = crate::plugin::gateway::stream::cancel_plugin_streams(plugin_id);
    crate::search::inline_index::evict_plugin_inline_index(plugin_id);
    crate::search::inline_index::shutdown_inline_sidecar_for_plugin(plugin_id);
    crate::plugin::gateway::clear_plugin_attachment_scope(plugin_id);
    crate::plugin::gateway::clear_plugin_save_targets(plugin_id);
    crate::plugin::gateway::media_scope::clear_plugin_media_scope(plugin_id);
    crate::plugin::plugin_tray::clear_plugin_tray_menu(app, plugin_id);
    if let Some(main) = app.get_webview_window("main") {
        let _ = main.emit_to(main.label(), EVENT_PLUGIN_INVALIDATED, plugin_id);
    }
}

/// 隐藏指定插件的独立窗口（保留 WebView 实例以便下次瞬时热复用，严格按插件前缀隔离）
pub fn hide_plugin_window(
    app: &AppHandle,
    plugin_id: &str,
    label_opt: Option<&str>,
) -> LukitResult<bool> {
    let win = resolve_owned_plugin_window(app, plugin_id, label_opt)?;
    let label = win.label().to_string();
    hide_window_reliable(&win);
    let _ = set_plugin_window_pinned(app, plugin_id, Some(&label), false);
    unregister_no_activate_blur_watch(&label);
    emit_plugin_window_lifecycle(&win, &label, "hidden", "api");
    crate::memory::on_plugin_window_hidden(app, &label);
    Ok(true)
}

/// 调整指定插件独立窗口的位置与尺寸（支持逻辑像素或物理像素 unit:"physical"，尺寸范围 24×24 至 16384×8192）
pub fn set_plugin_window_bounds(
    app: &AppHandle,
    plugin_id: &str,
    label_opt: Option<&str>,
    x: Option<f64>,
    y: Option<f64>,
    width: Option<f64>,
    height: Option<f64>,
    physical: bool,
) -> LukitResult<PluginWindowInfo> {
    let win = resolve_owned_plugin_window(app, plugin_id, label_opt)?;
    let scale = if physical {
        1.0
    } else {
        win.scale_factor()
            .ok()
            .filter(|s| s.is_finite() && *s > 0.0)
            .unwrap_or(1.0)
    };

    let next_size = if width.is_some() || height.is_some() {
        let cur = win.outer_size().unwrap_or(PhysicalSize::new(320, 240));
        let pw = width
            .filter(|v| v.is_finite())
            .map(|w| (w.clamp(24.0, 16384.0) * scale).round() as u32)
            .unwrap_or(cur.width);
        let ph = height
            .filter(|v| v.is_finite())
            .map(|h| (h.clamp(24.0, 8192.0) * scale).round() as u32)
            .unwrap_or(cur.height);
        Some((pw.max(24), ph.max(24)))
    } else {
        None
    };

    let next_pos = if x.is_some() || y.is_some() {
        let cur = win.outer_position().unwrap_or(PhysicalPosition::new(0, 0));
        let px = x
            .filter(|v| v.is_finite())
            .map(|lx| (lx * scale).round() as i32)
            .unwrap_or(cur.x);
        let py = y
            .filter(|v| v.is_finite())
            .map(|ly| (ly * scale).round() as i32)
            .unwrap_or(cur.y);
        Some((px, py))
    } else {
        None
    };

    match (next_pos, next_size) {
        (Some((px, py)), Some((pw, ph))) => {
            apply_window_physical_bounds(&win, px, py, pw, ph);
        }
        (None, Some((pw, ph))) => {
            win.set_size(Size::Physical(PhysicalSize::new(pw, ph)))?;
        }
        (Some((px, py)), None) => {
            win.set_position(Position::Physical(PhysicalPosition::new(px, py)))?;
        }
        (None, None) => {}
    }

    Ok(snapshot_window_info(&win, "custom"))
}

/// 列出当前插件已打开的全部独立窗口
pub fn list_plugin_windows(app: &AppHandle, plugin_id: &str) -> LukitResult<Vec<PluginWindowInfo>> {
    validate_plugin_id(plugin_id)?;
    let prefix = plugin_window_prefix(plugin_id);
    let mut list: Vec<PluginWindowInfo> = app
        .webview_windows()
        .into_iter()
        .filter(|(label, _)| label.starts_with(&prefix))
        .map(|(_, win)| snapshot_window_info(&win, "standalone"))
        .collect();
    list.sort_by(|a, b| a.label.cmp(&b.label));
    Ok(list)
}

/// 由全局快捷键或搜索触发：按插件或指定功能切换独立窗口（该目标窗口已开则关，未开则开）
pub fn toggle_plugin_window_for_manifest(
    app: &AppHandle,
    manifest: &PluginManifest,
    feature_code: Option<&str>,
    spec: &PluginWindowSpec,
) -> LukitResult<bool> {
    toggle_plugin_window_for_manifest_with_params(app, manifest, feature_code, spec, None)
}

/// 由统一直达入口或行内预览触发：支持在切换/复用独立窗口时透传上下文 `params`
pub fn toggle_plugin_window_for_manifest_with_params(
    app: &AppHandle,
    manifest: &PluginManifest,
    feature_code: Option<&str>,
    spec: &PluginWindowSpec,
    params: Option<serde_json::Value>,
) -> LukitResult<bool> {
    let clean_feature = feature_code.map(str::trim).filter(|s| !s.is_empty());
    let target_label = build_plugin_window_label(&manifest.id, clean_feature);
    let mode = validate_window_mode(&spec.mode)?;
    if !crate::commands::manifest_allows_standalone_window(manifest, mode) {
        return Err(LukitError::PermissionDenied {
            plugin_id: manifest.id.clone(),
            permission: if mode == "fullscreen-overlay" {
                "window.overlay".to_string()
            } else {
                "window.create".to_string()
            },
        });
    }
    let has_overlay_perm = manifest.permissions.iter().any(|p| p == "window.overlay");
    let perf_profile = crate::memory::WindowPerformanceProfile::resolve(
        spec.performance_profile.as_deref(),
        mode,
    );
    let reusable = spec
        .reusable
        .unwrap_or_else(|| matches!(mode, "fullscreen-overlay" | "custom"));
    let layout = WindowLayoutSpec::from_spec(spec);

    if should_debounce_plugin_toggle(&target_label) {
        return Ok(false);
    }

    if let Some(existing) = app.get_webview_window(&target_label) {
        let visible = existing.is_visible().unwrap_or(false);
        let focused = is_window_foreground_or_owned(&existing);
        let minimized = existing.is_minimized().unwrap_or(false);
        let allow_focus = spec.focus.unwrap_or(true);
        // 仅当独立窗口确实可见、未最小化且处于前台聚焦态（或本身为 focus=false 不抢焦点悬浮窗）时按热键隐藏；否则拉起置前
        if visible && !minimized && (focused || !allow_focus) {
            if reusable {
                hide_window_reliable(&existing);
                let _ = set_plugin_window_pinned(app, &manifest.id, Some(&target_label), false);
                unregister_no_activate_blur_watch(&target_label);
                emit_plugin_window_lifecycle(&existing, &target_label, "hidden", "toggle");
                crate::memory::on_plugin_window_hidden(app, &target_label);
            } else {
                unregister_no_activate_blur_watch(&target_label);
                let _ = existing.close();
            }
            return Ok(false);
        }
        capture_external_foreground_window();
        // 已预热/隐藏的高频独立窗口：直接重定位到当前光标所在屏幕并瞬时显示（免冷启 WebView2）
        if spec.hide_main_window.unwrap_or(true)
            && crate::window::MAIN_VISIBLE.load(std::sync::atomic::Ordering::Acquire)
        {
            let _ = hide_launcher_and_exit_plugin(app);
        }
        let cursor_pos = find_cursor_position_from_app(app);
        let snapshot = crate::window::layout::list_displays_snapshot(app);
        if let Some(target) =
            crate::window::layout::resolve_display_target(&snapshot, spec.display.as_deref())
        {
            let (x, y, width, height) = compute_plugin_window_rect_with_layout(
                mode,
                target.bounds.x,
                target.bounds.y,
                target.bounds.width,
                target.bounds.height,
                target.work_area.x,
                target.work_area.y,
                target.work_area.width,
                target.work_area.height,
                target.scale_factor,
                &layout,
                cursor_pos,
            );
            apply_window_physical_bounds(&existing, x, y, width, height);
        }
        if has_overlay_perm {
            if let Some(exclude) = spec.exclude_from_capture {
                let _ = apply_window_exclude_from_capture(&existing, exclude);
            }
            if let Some(ignore) = spec.ignore_cursor_events {
                let _ = existing.set_ignore_cursor_events(ignore);
            }
        }
        if let Some(opacity) = spec.opacity {
            let _ = apply_window_opacity(&existing, opacity);
        }
        crate::memory::on_plugin_window_shown(&existing, &target_label, Some(perf_profile));
        mark_plugin_window_shown(&target_label, PLUGIN_WARM_BLUR_GRACE_MS);
        if allow_focus {
            if let Ok(mut set) = plugin_no_activate_set().lock() {
                set.remove(&target_label);
            }
            unregister_no_activate_blur_watch(&target_label);
            force_activate_window(&existing);
        } else {
            if let Ok(mut set) = plugin_no_activate_set().lock() {
                set.insert(target_label.clone());
            }
            let existing_topmost = if is_plugin_window_in_taskbar(&target_label) {
                spec.always_on_top.unwrap_or(false)
            } else {
                spec.always_on_top
                    .unwrap_or_else(|| matches!(mode, "fullscreen-overlay" | "custom"))
            };
            show_window_no_activate(&existing, existing_topmost);
            let should_hide_on_blur = if is_plugin_window_in_taskbar(&target_label) {
                false
            } else {
                plugin_blur_map()
                    .lock()
                    .ok()
                    .and_then(|m| m.get(&target_label).map(|(h, _)| *h))
                    .unwrap_or(spec.hide_on_blur.unwrap_or(false))
            };
            if should_hide_on_blur {
                register_no_activate_blur_watch(app, &target_label);
            }
        }
        if clean_feature.is_some() || params.is_some() {
            let fc_json = clean_feature
                .and_then(|fc| serde_json::to_string(fc).ok())
                .unwrap_or_else(|| "null".to_string());
            let params_json = params
                .as_ref()
                .and_then(|p| serde_json::to_string(p).ok())
                .unwrap_or_else(|| "null".to_string());
            let _ = existing.eval(&format!(
                "window.__lukitApplyFeature && window.__lukitApplyFeature({fc_json}, {params_json});"
            ));
        }
        emit_plugin_window_lifecycle(&existing, &target_label, "shown", "toggle");
        return Ok(true);
    }

    let entry = spec
        .entry
        .clone()
        .filter(|s| crate::plugin::manifest::is_safe_relative_entry(s))
        .unwrap_or_else(|| {
            if manifest.entry.ends_with(".html")
                && crate::plugin::manifest::is_safe_relative_entry(&manifest.entry)
            {
                manifest.entry.clone()
            } else {
                "index.html".to_string()
            }
        });

    let feature_title = clean_feature
        .and_then(|fc| manifest.features.iter().find(|f| f.code == fc))
        .map(|f| {
            if f.explain.is_empty() {
                manifest.name.clone()
            } else {
                format!("{} · {}", manifest.name, f.explain)
            }
        })
        .unwrap_or_else(|| manifest.name.clone());

    let opts = PluginWindowOptions {
        mode: mode.to_string(),
        entry,
        label_suffix: clean_feature.map(str::to_string),
        feature_code: clean_feature.map(str::to_string),
        title: Some(feature_title),
        layout,
        display_target: spec.display.clone(),
        transparent: spec.transparent,
        always_on_top: spec.always_on_top,
        hide_on_blur: spec.hide_on_blur,
        hide_main_window: spec.hide_main_window.unwrap_or(true),
        decorations: spec.decorations,
        resizable: spec.resizable,
        skip_taskbar: spec.skip_taskbar,
        taskbar_group: spec.taskbar_group.clone(),
        taskbar_icon: spec.taskbar_icon.clone(),
        reusable: spec.reusable,
        shadow: spec.shadow,
        focus: spec.focus,
        exclude_from_capture: if has_overlay_perm {
            spec.exclude_from_capture
        } else {
            None
        },
        ignore_cursor_events: if has_overlay_perm {
            spec.ignore_cursor_events
        } else {
            None
        },
        opacity: spec.opacity,
        max_windows: Some(if has_overlay_perm {
            crate::window::MAX_OVERLAY_WINDOWS_PER_PLUGIN
        } else {
            MAX_WINDOWS_PER_PLUGIN
        }),
        performance_profile: spec.performance_profile.clone(),
        params,
        silent_prewarm: false,
    };

    open_plugin_window(app, &manifest.id, opts)?;
    Ok(true)
}
