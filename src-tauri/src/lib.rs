mod autostart;
mod cache;
mod clipboard_history;
mod commands;
mod config;
mod crypto;
mod error;
pub mod file_associations;
mod hotkey;
mod memory;
mod paths;
mod plugin;
mod scanner;
mod secrets;
mod search;
mod store;
mod sync;
mod window;

use std::sync::Mutex;

use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{Manager, WindowEvent};

use crate::cache::load_app_index;
use crate::clipboard_history::{spawn_clipboard_watcher, ClipboardHistoryStore};
use crate::commands::{spawn_background_app_scan, AppState};
use crate::config::{ensure_default_files, load_config, load_enabled_plugins};
use crate::paths::LukitPaths;
use crate::plugin::manifest::build_indexed_plugins;
use crate::plugin::protocol::handle_plugin_request;
use crate::search::engine::{builtin_items, IndexedItem, SearchEngine};

#[cfg(target_os = "windows")]
const SINGLE_INSTANCE_MUTEX: &str = r"Local\LukitSingleInstanceMutex";
#[cfg(target_os = "windows")]
const SINGLE_INSTANCE_ACTIVATE_EVENT: &str = r"Local\LukitActivateEvent";

#[cfg(target_os = "windows")]
fn encode_wide_null(text: &str) -> Vec<u16> {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    OsStr::new(text)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

#[cfg(target_os = "windows")]
fn acquire_single_instance_or_focus_existing() -> Option<(isize, isize)> {
    use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS};
    use windows_sys::Win32::System::Threading::{
        CreateEventW, CreateMutexW, OpenEventW, SetEvent, EVENT_MODIFY_STATE,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        AllowSetForegroundWindow, FindWindowW, SetForegroundWindow, ShowWindow, ASFW_ANY, SW_SHOW,
    };

    let mutex_name = encode_wide_null(SINGLE_INSTANCE_MUTEX);
    let mutex_handle = unsafe { CreateMutexW(std::ptr::null(), 0, mutex_name.as_ptr()) };
    if mutex_handle.is_null() {
        return Some((0, 0));
    }
    let err = unsafe { GetLastError() };
    let event_name = encode_wide_null(SINGLE_INSTANCE_ACTIVATE_EVENT);
    if err == ERROR_ALREADY_EXISTS {
        // 若二次启动携带了本地文件路径参数，先写入无锁队列再唤醒主实例直达对应插件窗口
        let cli_files = file_associations::extract_file_paths_from_args(std::env::args());
        if !cli_files.is_empty() {
            if let Ok(paths) = LukitPaths::resolve() {
                let _ = file_associations::enqueue_open_files(&paths, &cli_files);
            }
        }
        // 已有实例运行：授予前台激活权限并通过命名事件通知主实例走统一的 show_launcher 流程（唤醒 WebView2 + 保护期 + 定位）
        unsafe {
            let _ = AllowSetForegroundWindow(ASFW_ANY);
            let ev = OpenEventW(EVENT_MODIFY_STATE, 0, event_name.as_ptr());
            if !ev.is_null() {
                let _ = SetEvent(ev);
                CloseHandle(ev);
            } else {
                // 兼容旧实例尚未创建事件时的兜底唤起
                let title_w = encode_wide_null("Lukit");
                let hwnd = FindWindowW(std::ptr::null(), title_w.as_ptr());
                if !hwnd.is_null() {
                    ShowWindow(hwnd, SW_SHOW);
                    SetForegroundWindow(hwnd);
                }
            }
            CloseHandle(mutex_handle);
        }
        return None;
    }

    let activate_event = unsafe { CreateEventW(std::ptr::null(), 0, 0, event_name.as_ptr()) };
    Some((mutex_handle as isize, activate_event as isize))
}

#[cfg(target_os = "windows")]
fn spawn_single_instance_activate_listener(app: tauri::AppHandle, event_handle: isize) {
    if event_handle == 0 {
        return;
    }
    std::thread::spawn(move || {
        use windows_sys::Win32::Foundation::{HANDLE, WAIT_OBJECT_0};
        use windows_sys::Win32::System::Threading::{WaitForSingleObject, INFINITE};
        let handle = event_handle as HANDLE;
        loop {
            let wait = unsafe { WaitForSingleObject(handle, INFINITE) };
            if wait != WAIT_OBJECT_0 {
                break;
            }
            let app_for_main = app.clone();
            let _ = app.run_on_main_thread(move || {
                let state = app_for_main.state::<AppState>();
                let pending = file_associations::drain_pending_open_files(&state.paths);
                if !pending.is_empty()
                    && file_associations::route_open_files_to_plugin(
                        &app_for_main,
                        &state.paths,
                        &pending,
                    )
                {
                    return;
                }
                let _ = window::show_launcher(&app_for_main);
            });
        }
    });
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    #[cfg(target_os = "windows")]
    let (_single_instance_mutex, single_instance_event) =
        match acquire_single_instance_or_focus_existing() {
            Some(handles) => handles,
            None => return,
        };
    let paths = match LukitPaths::resolve() {
        Ok(p) => p,
        Err(err) => {
            eprintln!("[lukit] failed to resolve home directory: {err}");
            LukitPaths::from_root(std::env::temp_dir().join(".lukit"))
        }
    };

    if let Err(err) = ensure_default_files(&paths) {
        eprintln!("[lukit] failed to initialize ~/.lukit/ defaults: {err}");
    }

    let initial_config = load_config(&paths);
    let startup_hotkey_str = initial_config.shortcut.clone();

    let mut initial_indexed: Vec<IndexedItem> = builtin_items()
        .into_iter()
        .map(IndexedItem::from_item)
        .collect();

    let mut cache_is_fresh = false;
    if let Some(cached) = load_app_index(&paths.app_index_cache_path()) {
        let now_secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        // 30 分钟内已扫描、缓存非空且监听的应用目录无新增/删除变更时，冷启动跳过全量后台扫描
        if !cached.items.is_empty()
            && now_secs.saturating_sub(cached.updated_at_secs) < 1800
            && !scanner::watcher::has_watched_dirs_modified_since(cached.updated_at_secs)
        {
            cache_is_fresh = true;
        }
        initial_indexed.extend(cached.items);
    }

    if let Ok(enabled_plugins) = load_enabled_plugins(&paths) {
        let plugin_items = build_indexed_plugins(&paths, &enabled_plugins);
        if !plugin_items.is_empty() {
            initial_indexed.extend(plugin_items);
        }
    }

    let mut search_engine = SearchEngine::from_indexed(initial_indexed);
    search_engine.merge_custom_apps(&initial_config.custom_apps);
    search_engine.set_custom_regex_rules(&initial_config.custom_regex_rules);
    let clipboard_history = ClipboardHistoryStore::load_or_init(paths.clone());
    let clipboard_watcher_store = clipboard_history.clone();
    let protocol_paths = paths.clone();
    let media_cache_paths = paths.clone();
    let prewarm_paths = paths.clone();

    let mut builder = tauri::Builder::default()
        .register_uri_scheme_protocol("plugin", move |_ctx, request| {
            let uri = request.uri().to_string();
            handle_plugin_request(&protocol_paths, &uri)
        })
        .register_asynchronous_uri_scheme_protocol("storemedia", move |_ctx, request, responder| {
            let uri = request.uri().to_string();
            store::media_cache::handle_store_media_request_async(
                media_cache_paths.clone(),
                uri,
                responder,
            );
        })
        .register_asynchronous_uri_scheme_protocol("lukitmedia", move |_ctx, request, responder| {
            let uri = request.uri().to_string();
            let range_header = request
                .headers()
                .get("range")
                .and_then(|v| v.to_str().ok())
                .map(|s| s.to_string());
            plugin::gateway::media_scope::handle_lukit_media_request_async(
                uri,
                range_header,
                responder,
            );
        })
        .manage(AppState {
            search_engine: Mutex::new(search_engine),
            config: Mutex::new(initial_config),
            clipboard_history,
            paths,
            hotkey_recording_gen: std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0)),
            hotkey_shortcuts_paused: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
        })
        .on_menu_event(|app, event| {
            let _ = plugin::plugin_tray::handle_context_menu_event(app, event.id().as_ref());
        })
        .invoke_handler(tauri::generate_handler![
            commands::search_items,
            commands::consume_new_clipboard_attachment,
            commands::read_clipboard_attachment,
            commands::get_recent_items,
            commands::execute_item,
            commands::plugin_invoke,
            commands::sync_plugin_attachment_scope,
            commands::set_main_window_pinned,
            commands::get_main_window_pinned,
            commands::unpin_main_window,
            commands::hide_window,
            commands::get_app_icon,
            commands::get_bootstrap_state,
            commands::get_app_icons_batch,
            commands::resize_window,
            commands::get_main_window_metrics,
            commands::get_index_stats,
            commands::rescan_apps,
            commands::get_config,
            commands::update_config,
            commands::pick_local_app_file,
            commands::list_searchable_targets,
            commands::validate_regex_pattern,
            commands::get_app_info,
            commands::check_app_update,
            commands::open_external_url,
            commands::open_data_dir,
            commands::get_autostart_status,
            commands::set_autostart,
            commands::start_hotkey_recording,
            commands::stop_hotkey_recording,
            commands::update_hotkey,
            commands::set_plugin_shortcut,
            commands::open_plugin_settings_page,
            commands::get_task_manager_snapshot,
            commands::force_kill_plugin_runtime,
            commands::set_plugin_autostart,
            commands::focus_plugin_window_by_label,
            commands::test_webdav_connection,
            commands::webdav_sync_merge,
            commands::webdav_sync_push,
            commands::webdav_sync_pull,
            commands::get_sync_encryption_status,
            commands::set_sync_encryption_key,
            commands::encrypt_sync_secret,
            commands::decrypt_sync_secret,
            commands::fetch_store_plugins,
            commands::fetch_store_plugin_detail,
            commands::install_store_plugin,
            commands::import_local_plugin_package,
            commands::list_installed_plugins,
            commands::toggle_plugin_enabled,
            commands::uninstall_plugin,
            commands::get_plugin_settings,
            commands::save_plugin_settings,
            commands::set_plugin_secret_from_host,
            commands::list_plugin_secrets_meta,
            commands::delete_plugin_secret_from_host,
            commands::get_ocr_capabilities,
            commands::shutdown_ocr_sidecar,
            commands::get_file_association_status,
            commands::register_file_associations,
            commands::unregister_file_associations,
            commands::open_default_apps_settings,
            commands::list_file_association_arbitration,
            commands::set_file_association_default,
            commands::fetch_runtimes_manifest,
            commands::list_installed_runtimes,
            commands::install_runtime_package,
            commands::pause_runtime_download,
            commands::resume_runtime_download,
            commands::cancel_runtime_download,
            commands::remove_runtime_package,
        ])
        .on_window_event(|win, event| {
            if win.label() != window::MAIN_WINDOW_LABEL {
                return;
            }
            match event {
                WindowEvent::CloseRequested { api, .. } => {
                    // 启动器主窗口常驻后台，拦截关闭请求改为隐藏，避免 Alt+F4 销毁主窗导致后续快捷键与二次启动失效
                    api.prevent_close();
                    if let Some(main_win) = win.app_handle().get_webview_window(window::MAIN_WINDOW_LABEL) {
                        window::hide_window_and_schedule_trim(win.app_handle(), &main_win);
                    } else {
                        window::mark_window_hidden();
                        let _ = win.hide();
                        memory::on_main_window_hidden(win.app_handle());
                    }
                }
                WindowEvent::Focused(true) => {
                    window::mark_main_had_foreground();
                }
                WindowEvent::Focused(false) => {
                    window::capture_external_foreground_window();
                    let hide_on_blur = win
                        .app_handle()
                        .state::<AppState>()
                        .config
                        .lock()
                        .map(|c| c.window.hide_on_blur)
                        .unwrap_or(true);
                    if hide_on_blur {
                        window::schedule_main_blur_hide(win.app_handle());
                    }
                }
                WindowEvent::ScaleFactorChanged { .. } => {
                    if let Some(main_win) =
                        win.app_handle().get_webview_window(window::MAIN_WINDOW_LABEL)
                    {
                        window::init_main_window_fixed_surface(&main_win);
                    }
                }
                _ => {}
            }
        });

    #[cfg(desktop)]
    {
        use tauri_plugin_global_shortcut::ShortcutState;

        builder = builder
            .plugin(
                tauri_plugin_global_shortcut::Builder::new()
                    .with_handler(move |app, shortcut, event| {
                        if event.state() != ShortcutState::Pressed {
                            return;
                        }
                        let state = app.state::<AppState>();
                        let (main_hotkey, plugin_shortcuts) = {
                            let Ok(cfg) = state.config.lock() else {
                                let _ = window::toggle_launcher(app);
                                return;
                            };
                            (cfg.shortcut.clone(), cfg.plugin_shortcuts.clone())
                        };

                        // 优先匹配插件级或功能级（<plugin_id>:<feature_code>）专属快捷键
                        for (target_key, raw_key) in plugin_shortcuts {
                            if let Ok((sc, _)) = hotkey::parse_hotkey(&raw_key) {
                                if sc == *shortcut {
                                    let (plugin_id, feature_code_opt, open_mode_opt) =
                                        crate::plugin::manifest::parse_shortcut_target_full(&target_key);
                                    if let Ok(manifest) =
                                        crate::plugin::cache::get_enabled_manifest_cached(
                                            &state.paths,
                                            plugin_id,
                                        )
                                    {
                                        {
                                            let declared_pages =
                                                crate::plugin::manifest::resolve_declared_pages(
                                                    &manifest,
                                                );
                                            let matched_page = match feature_code_opt {
                                                Some(pid_or_page) => declared_pages
                                                    .iter()
                                                    .find(|p| p.id == pid_or_page)
                                                    .cloned(),
                                                None => declared_pages
                                                    .iter()
                                                    .find(|p| p.default)
                                                    .or_else(|| declared_pages.first())
                                                    .cloned(),
                                            };

                                            let Some(page) = matched_page else {
                                                return;
                                            };
                                            let _ = open_mode_opt;

                                            if page.kind == "window" {
                                                if let Some(base_spec) = page.window_mode.clone() {
                                                    let spec_owned = state
                                                        .config
                                                        .lock()
                                                        .ok()
                                                        .and_then(|cfg| {
                                                            let fc_key =
                                                                crate::config::plugin_window_override_key(
                                                                    plugin_id,
                                                                    Some(&page.id),
                                                                );
                                                            cfg.plugin_window_overrides
                                                                .get(&fc_key)
                                                                .or_else(|| {
                                                                    cfg.plugin_window_overrides
                                                                        .get(plugin_id)
                                                                })
                                                                .map(|ov| {
                                                                    window::merge_plugin_window_spec(
                                                                        &base_spec,
                                                                        ov,
                                                                    )
                                                                })
                                                        })
                                                        .unwrap_or(base_spec);
                                                    if commands::manifest_allows_standalone_window(
                                                        &manifest,
                                                        &spec_owned.mode,
                                                    ) {
                                                        let app_clone = app.clone();
                                                        let manifest_owned = manifest.clone();
                                                        let page_id_owned = page.id.clone();
                                                        tauri::async_runtime::spawn(async move {
                                                            let _ = window::toggle_plugin_window_for_manifest(
                                                                &app_clone,
                                                                &manifest_owned,
                                                                Some(&page_id_owned),
                                                                &spec_owned,
                                                            );
                                                        });
                                                    }
                                                }
                                                return;
                                            }

                                            let effective_feature = manifest
                                                .features
                                                .first()
                                                .map(|f| f.code.clone())
                                                .unwrap_or_else(|| "default".to_string());
                                            let route_owned = page.route.clone();
                                            let mut params_map = match page.params.clone() {
                                                Some(serde_json::Value::Object(map)) => map,
                                                _ => serde_json::Map::new(),
                                            };
                                            params_map.insert(
                                                "pageId".to_string(),
                                                serde_json::Value::String(page.id.clone()),
                                            );
                                            let params_val =
                                                Some(serde_json::Value::Object(params_map));
                                            let pid_owned = plugin_id.to_string();
                                            let app_for_main = app.clone();
                                            let _ = app.run_on_main_thread(move || {
                                                let _ = window::emit_open_plugin_with_route(
                                                    &app_for_main,
                                                    &pid_owned,
                                                    &effective_feature,
                                                    route_owned.as_deref(),
                                                    params_val,
                                                );
                                            });
                                        }
                                    }
                                    return;
                                }
                            }
                        }

                        if let Ok((main_sc, _)) = hotkey::parse_hotkey(&main_hotkey) {
                            if main_sc == *shortcut {
                                let app_for_main = app.clone();
                                let _ = app.run_on_main_thread(move || {
                                    let _ = window::toggle_launcher(&app_for_main);
                                });
                                return;
                            }
                        }
                        let app_for_main = app.clone();
                        let _ = app.run_on_main_thread(move || {
                            let _ = window::toggle_launcher(&app_for_main);
                        });
                    })
                    .build(),
            )
            .setup(move |app| {
                #[cfg(target_os = "windows")]
                spawn_single_instance_activate_listener(app.handle().clone(), single_instance_event);

                let silent_autostart = std::env::args().any(|a| a == autostart::AUTOSTART_ARG);
                let startup_files = file_associations::extract_file_paths_from_args(std::env::args());
                if !startup_files.is_empty() {
                    let app_open = app.handle().clone();
                    tauri::async_runtime::spawn(async move {
                        let state = app_open.state::<AppState>();
                        let _ = file_associations::route_open_files_to_plugin(
                            &app_open,
                            &state.paths,
                            &startup_files,
                        );
                    });
                }
                if let Some(main_win) = app.get_webview_window(window::MAIN_WINDOW_LABEL) {
                    let _ = main_win.set_background_color(Some(tauri::window::Color(0, 0, 0, 0)));
                    window::init_main_window_fixed_surface(&main_win);
                    memory::configure_webview_surface(
                        &main_win,
                        if silent_autostart {
                            memory::WebviewMemoryLevel::Low
                        } else {
                            memory::WebviewMemoryLevel::Normal
                        },
                    );
                    memory::schedule_startup_convergence(app.handle());
                    if silent_autostart {
                        memory::on_main_window_hidden(app.handle());
                    } else {
                        window::mark_window_shown();
                        let startup_gen = window::current_main_show_gen();
                        window::position_on_cursor_monitor(&main_win);
                        window::force_activate_window(&main_win);
                        window::spawn_main_foreground_watchdog(
                            app.handle(),
                            &main_win,
                            startup_gen,
                        );
                    }
                }

                // 注册系统托盘图标与右键菜单，方便后台常驻时快速唤起、打开设置或退出
                let toggle_label = format!("显示 / 隐藏 Lukit ({startup_hotkey_str})");
                if let Ok(toggle_item) =
                    MenuItem::with_id(app, "tray_toggle", &toggle_label, true, None::<&str>)
                {
                    if let (Ok(settings_item), Ok(rescan_item), Ok(quit_item)) = (
                        MenuItem::with_id(app, "tray_settings", "软件设置", true, None::<&str>),
                        MenuItem::with_id(app, "tray_rescan", "重新扫描本地应用", true, None::<&str>),
                        MenuItem::with_id(app, "tray_quit", "退出 Lukit", true, None::<&str>),
                    ) {
                        if let Ok(menu) = Menu::with_items(
                            app,
                            &[&toggle_item, &settings_item, &rescan_item, &quit_item],
                        ) {
                            let mut tray_builder = TrayIconBuilder::with_id("lukit-tray")
                                .tooltip("Lukit · 快速唤起")
                                .menu(&menu)
                                .show_menu_on_left_click(false)
                                .on_menu_event(|app, event| {
                                    let id = event.id.as_ref();
                                    match id {
                                        "tray_toggle" => {
                                            let _ = window::toggle_launcher(app);
                                        }
                                        "tray_task_manager" => {
                                            let _ = window::show_launcher_view(app, "task-manager");
                                        }
                                        "tray_settings" => {
                                            let _ = window::show_launcher_view(app, "settings");
                                        }
                                        "tray_rescan" => {
                                            spawn_background_app_scan(app.clone());
                                        }
                                        "tray_quit" => {
                                            plugin::sidecar_sessions::kill_all_sidecar_sessions("tray-quit");
                                            app.exit(0);
                                        }
                                        _ => {
                                            let _ = plugin::plugin_tray::handle_tray_menu_event(app, id);
                                        }
                                    }
                                })
                                .on_tray_icon_event(|tray, event| {
                                    if let TrayIconEvent::Click {
                                        button: MouseButton::Left,
                                        button_state: MouseButtonState::Up,
                                        ..
                                    } = event
                                    {
                                        // 点击托盘图标时 MouseDown 会先触发主窗失焦隐藏，若刚在 260ms 内隐藏则本次点击意为关闭，不再立刻弹回
                                        if window::elapsed_since_hidden_ms() >= 260 {
                                            let _ = window::toggle_launcher(tray.app_handle());
                                        }
                                    }
                                });

                            if let Ok(tray_icon) = tauri::image::Image::from_bytes(include_bytes!(
                                "../icons/tray-icon@2x.png"
                            )) {
                                tray_builder = tray_builder.icon(tray_icon);
                            } else if let Some(icon) = app.default_window_icon().cloned() {
                                tray_builder = tray_builder.icon(icon);
                            }

                            if let Err(err) = tray_builder.build(app) {
                                eprintln!("[lukit] failed to build system tray icon: {err}");
                            } else {
                                let _ = plugin::plugin_tray::rebuild_lukit_tray_menu(app.handle());
                            }
                        }
                    }
                }

                let startup_cfg = app
                    .state::<AppState>()
                    .config
                    .lock()
                    .map(|c| c.clone())
                    .unwrap_or_default();
                if startup_cfg.launch_at_login && !autostart::is_autostart_enabled() {
                    if let Err(err) = autostart::set_autostart_enabled(true) {
                        eprintln!("[lukit] failed to enable default autostart: {err}");
                    }
                }
                if let Err(err) = commands::reregister_all_shortcuts(app.handle(), &startup_cfg) {
                    eprintln!("[lukit] failed to register global shortcuts: {err}");
                }
                if !cache_is_fresh {
                    spawn_background_app_scan(app.handle().clone());
                }
                plugin::gateway::start_fullscreen_watcher(app.handle().clone());
                plugin::gateway::start_system_event_watchers(app.handle().clone());
                plugin::task_manager::schedule_autostart_plugins(app.handle().clone());
                // 后台预热最近打开的前 10 个应用图标至内存/磁盘缓存，避免首次展开主窗时图标闪烁
                {
                    let warm_handle = app.handle().clone();
                    let recent_ids = startup_cfg.recent_ids.clone();
                    std::thread::spawn(move || {
                        let state = warm_handle.state::<AppState>();
                        let targets: Vec<String> = state
                            .search_engine
                            .lock()
                            .map(|eng| {
                                eng.get_recent_items(&recent_ids, 7)
                                    .into_iter()
                                    .filter_map(|r| {
                                        if r.item.category == search::engine::ItemCategory::App {
                                            if !r.item.icon.is_empty() && r.item.icon != "app" {
                                                Some(r.item.icon)
                                            } else {
                                                r.item.exec
                                            }
                                        } else {
                                            None
                                        }
                                    })
                                    .collect()
                            })
                            .unwrap_or_default();
                        let icon_dir = state.paths.cache_dir.join("icons");
                        let _ = scanner::icon::extract_app_icons_batch(&targets, &icon_dir);
                        scanner::icon::prune_icon_cache_dir(&icon_dir, 500);
                    });
                }
                commands::spawn_background_auto_sync(app.handle().clone());
                let watcher_paths = prewarm_paths.clone();
                store::spawn_store_catalog_prewarm(app.handle().clone(), prewarm_paths);
                plugin::watcher::spawn_local_plugins_watcher(app.handle().clone(), watcher_paths);
                scanner::watcher::spawn_installed_apps_watcher(app.handle().clone());
                spawn_clipboard_watcher(clipboard_watcher_store, app.handle().clone());
                Ok(())
            });
    }

    match builder.build(tauri::generate_context!()) {
        Ok(app) => {
            app.run(|_app_handle, event| {
                if let tauri::RunEvent::Exit = event {
                    plugin::sidecar_sessions::kill_all_sidecar_sessions("host-exit");
                    plugin::gateway::ocr::shutdown_ocr_sidecar();
                }
            });
        }
        Err(err) => {
            eprintln!("error while building Lukit application: {err}");
        }
    }
}
