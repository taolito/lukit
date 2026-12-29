use tauri::State;

use super::{require_main_window, AppState};
use crate::error::LukitResult;
use crate::file_associations::{self, FileAssociationStatus};

#[tauri::command]
pub fn get_file_association_status(
    window: tauri::WebviewWindow,
    plugin_id: String,
) -> LukitResult<FileAssociationStatus> {
    require_main_window(&window, "get_file_association_status")?;
    Ok(file_associations::get_file_association_status(&plugin_id))
}

#[tauri::command]
pub fn register_file_associations(
    window: tauri::WebviewWindow,
    state: State<'_, AppState>,
    plugin_id: String,
    display_name: Option<String>,
    extensions: Option<Vec<String>>,
) -> LukitResult<FileAssociationStatus> {
    require_main_window(&window, "register_file_associations")?;
    let mut name = display_name.unwrap_or_default();
    let mut exts = extensions.unwrap_or_default();
    if name.is_empty() || exts.is_empty() {
        if let Ok(manifest) = crate::plugin::cache::get_enabled_manifest_cached(&state.paths, &plugin_id) {
            if name.is_empty() {
                name = manifest.name;
            }
            if exts.is_empty() {
                for assoc in &manifest.file_associations {
                    exts.extend(assoc.extensions.clone());
                }
            }
        }
    }
    file_associations::register_file_associations(&plugin_id, &name, &exts)
}

#[tauri::command]
pub fn unregister_file_associations(
    window: tauri::WebviewWindow,
    plugin_id: String,
) -> LukitResult<()> {
    require_main_window(&window, "unregister_file_associations")?;
    file_associations::unregister_file_associations(&plugin_id)
}

#[tauri::command]
pub fn open_default_apps_settings(window: tauri::WebviewWindow) -> LukitResult<()> {
    require_main_window(&window, "open_default_apps_settings")?;
    file_associations::open_default_apps_settings()
}

#[tauri::command]
pub fn list_file_association_arbitration(
    window: tauri::WebviewWindow,
    state: State<'_, AppState>,
) -> LukitResult<Vec<file_associations::FileAssociationArbitrationItem>> {
    require_main_window(&window, "list_file_association_arbitration")?;
    let defaults = state
        .config
        .lock()
        .map(|c| c.file_association_defaults.clone())
        .unwrap_or_default();
    Ok(file_associations::list_file_association_arbitration(
        &state.paths,
        &defaults,
    ))
}

#[tauri::command]
pub fn set_file_association_default(
    window: tauri::WebviewWindow,
    state: State<'_, AppState>,
    ext: String,
    plugin_id: Option<String>,
) -> LukitResult<Vec<file_associations::FileAssociationArbitrationItem>> {
    require_main_window(&window, "set_file_association_default")?;
    let norm = ext.trim().trim_start_matches('.').to_ascii_lowercase();
    if norm.is_empty() {
        return Err(crate::error::LukitError::InvalidPluginAction(
            "扩展名不能为空".into(),
        ));
    }
    let defaults = {
        let mut cfg = state
            .config
            .lock()
            .map_err(|_| crate::error::LukitError::StateLock)?;
        match plugin_id.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()) {
            Some(pid) => {
                crate::plugin::manifest::validate_plugin_id(&pid)?;
                cfg.file_association_defaults.insert(norm, pid);
            }
            None => {
                cfg.file_association_defaults.remove(&norm);
            }
        }
        crate::config::save_config(&state.paths, &cfg)?;
        cfg.file_association_defaults.clone()
    };
    Ok(file_associations::list_file_association_arbitration(
        &state.paths,
        &defaults,
    ))
}
