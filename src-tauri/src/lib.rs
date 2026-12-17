mod cache;
mod commands;
mod config;
mod error;
mod paths;
mod plugin;
mod scanner;
mod search;
mod store;
mod window;

use std::sync::Mutex;

use tauri::{Manager, WindowEvent};

use crate::cache::load_app_index;
use crate::commands::{spawn_background_app_scan, AppState};
use crate::config::{ensure_default_files, load_config, load_enabled_plugins};
use crate::paths::LukitPaths;
use crate::plugin::builtin::ensure_builtin_plugins;
use crate::plugin::manifest::build_indexed_plugins;
use crate::plugin::protocol::handle_plugin_request;
use crate::search::engine::{builtin_items, IndexedItem, SearchEngine};

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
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
    if let Err(err) = ensure_builtin_plugins(&paths) {
        eprintln!("[lukit] failed to install built-in example plugin: {err}");
    }

    let initial_config = load_config(&paths);

    let mut initial_indexed: Vec<IndexedItem> = builtin_items()
        .into_iter()
        .map(IndexedItem::from_item)
        .collect();

    if let Some(cached) = load_app_index(&paths.app_index_cache_path()) {
        initial_indexed.extend(cached.items);
    }

    if let Ok(enabled_plugins) = load_enabled_plugins(&paths) {
        let plugin_items = build_indexed_plugins(&paths, &enabled_plugins);
        if !plugin_items.is_empty() {
            initial_indexed.extend(plugin_items);
        }
    }

    let search_engine = SearchEngine::from_indexed(initial_indexed);
    let protocol_paths = paths.clone();

    let mut builder = tauri::Builder::default()
        .register_uri_scheme_protocol("plugin", move |_ctx, request| {
            let uri = request.uri().to_string();
            handle_plugin_request(&protocol_paths, &uri)
        })
        .manage(AppState {
            search_engine: Mutex::new(search_engine),
            config: Mutex::new(initial_config),
            paths,
        })
        .invoke_handler(tauri::generate_handler![
            commands::search_items,
            commands::execute_item,
            commands::plugin_invoke,
            commands::hide_window,
            commands::resize_window,
            commands::get_index_stats,
            commands::rescan_apps,
            commands::get_config,
            commands::update_config,
            commands::get_stores,
            commands::add_store,
            commands::remove_store,
            commands::toggle_store,
            commands::fetch_store_plugins,
            commands::install_store_plugin,
            commands::list_installed_plugins,
            commands::toggle_plugin_enabled,
            commands::uninstall_plugin,
        ])
        .on_window_event(|win, event| {
            if let WindowEvent::Focused(false) = event {
                let hide_on_blur = win
                    .app_handle()
                    .state::<AppState>()
                    .config
                    .lock()
                    .map(|c| c.window.hide_on_blur)
                    .unwrap_or(true);
                if hide_on_blur {
                    let _ = win.hide();
                }
            }
        });

    #[cfg(desktop)]
    {
        use tauri_plugin_global_shortcut::{
            Code, GlobalShortcutExt, Modifiers, Shortcut, ShortcutState,
        };

        let toggle_shortcut = Shortcut::new(Some(Modifiers::ALT), Code::Space);

        builder = builder
            .plugin(
                tauri_plugin_global_shortcut::Builder::new()
                    .with_handler(move |app, shortcut, event| {
                        if shortcut == &toggle_shortcut
                            && event.state() == ShortcutState::Pressed
                        {
                            if let Err(err) = window::toggle_launcher(app) {
                                eprintln!("[lukit] failed to toggle launcher: {err}");
                            }
                        }
                    })
                    .build(),
            )
            .setup(move |app| {
                app.global_shortcut().register(toggle_shortcut)?;
                spawn_background_app_scan(app.handle().clone());
                Ok(())
            });
    }

    if let Err(err) = builder.run(tauri::generate_context!()) {
        eprintln!("[lukit] fatal error running application: {err}");
    }
}
