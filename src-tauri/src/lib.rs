mod commands;
mod error;
mod search;
mod window;

use std::sync::Mutex;

use tauri::WindowEvent;

use crate::commands::AppState;
use crate::search::engine::{seed_items, SearchEngine};

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let search_engine = SearchEngine::new(seed_items());

    let mut builder = tauri::Builder::default()
        .manage(AppState {
            search_engine: Mutex::new(search_engine),
        })
        .invoke_handler(tauri::generate_handler![
            commands::search_items,
            commands::execute_item,
            commands::hide_window,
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
                Ok(())
            });
    }

    if let Err(err) = builder.run(tauri::generate_context!()) {
        eprintln!("[lukit] fatal error running application: {err}");
    }
}
