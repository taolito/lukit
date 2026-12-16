use std::sync::Mutex;

use serde::Serialize;
use tauri::{AppHandle, State};

use crate::error::{LukitError, LukitResult};
use crate::search::engine::{SearchEngine, SearchResult};
use crate::window;

pub struct AppState {
    pub search_engine: Mutex<SearchEngine>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExecuteResponse {
    pub item_id: String,
    pub message: String,
    pub should_hide: bool,
}

#[tauri::command]
pub fn search_items(
    query: String,
    limit: Option<usize>,
    state: State<'_, AppState>,
) -> LukitResult<Vec<SearchResult>> {
    let mut engine = state
        .search_engine
        .lock()
        .map_err(|_| LukitError::StateLock)?;
    Ok(engine.search(&query, limit.unwrap_or(12)))
}

#[tauri::command]
pub fn execute_item(
    id: String,
    app: AppHandle,
    state: State<'_, AppState>,
) -> LukitResult<ExecuteResponse> {
    let item_title = {
        let mut engine = state
            .search_engine
            .lock()
            .map_err(|_| LukitError::StateLock)?;
        let item = engine
            .record_usage(&id)
            .ok_or_else(|| LukitError::ItemNotFound(id.clone()))?;
        item.title.clone()
    };

    window::hide_launcher(&app)?;

    Ok(ExecuteResponse {
        item_id: id,
        message: format!("Executed: {item_title}"),
        should_hide: true,
    })
}

#[tauri::command]
pub fn hide_window(app: AppHandle) -> LukitResult<()> {
    window::hide_launcher(&app)
}
