mod cache;
mod commands;
mod error;
mod paths;
mod scanner;
mod search;
mod window;

use std::sync::Mutex;

use tauri::WindowEvent;

use crate::cache::load_app_index;
use crate::commands::{spawn_background_app_scan, AppState};
use crate::paths::LukitPaths;
use crate::search::engine::{builtin_items, IndexedItem, SearchEngine};

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let paths = match LukitPaths::resolve() {
        Ok(p) => {
            if let Err(err) = p.ensure_dirs() {
                eprintln!("[lukit] failed to ensure ~/.lukit dirs: {err}");
            }
            p
        }
        Err(err) => {
            eprintln!("[lukit] failed to resolve home directory: {err}");
            LukitPaths::from_root(std::env::temp_dir().join(".lukit"))
        }
    };

    // 冷启动秒开：优先从本地二进制缓存加载已预处理的应用索引
    let mut initial_indexed: Vec<IndexedItem> = builtin_items()
        .into_iter()
        .map(IndexedItem::from_item)
        .collect();

    if let Some(cached) = load_app_index(&paths.app_index_cache_path()) {
        initial_indexed.extend(cached.items);
    }

    let search_engine = SearchEngine::from_indexed(initial_indexed);

    let mut builder = tauri::Builder::default()
        .manage(AppState {
            search_engine: Mutex::new(search_engine),
            paths,
        })
        .invoke_handler(tauri::generate_handler![
            commands::search_items,
            commands::execute_item,
            commands::hide_window,
            commands::get_index_stats,
            commands::rescan_apps,
        ])
        .on_window_event(|win, event| {
            if let WindowEvent::Focused(false) = event {
                let _ = win.hide();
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
                // 后台异步增量更新本地应用索引
                spawn_background_app_scan(app.handle().clone());
                Ok(())
            });
    }

    if let Err(err) = builder.run(tauri::generate_context!()) {
        eprintln!("[lukit] fatal error running application: {err}");
    }
}
