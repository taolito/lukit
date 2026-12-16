use std::sync::Mutex;

use serde::Serialize;
use tauri::{AppHandle, Manager, State};

use crate::cache::{save_app_index, AppIndexCache};
use crate::error::{LukitError, LukitResult};
use crate::paths::LukitPaths;
use crate::scanner;
use crate::search::engine::{SearchEngine, SearchResult};
use crate::window;

pub struct AppState {
    pub search_engine: Mutex<SearchEngine>,
    pub paths: LukitPaths,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExecuteResponse {
    pub item_id: String,
    pub message: String,
    pub should_hide: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IndexStats {
    pub total_count: usize,
    pub app_count: usize,
    pub cache_path: String,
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
pub fn get_index_stats(state: State<'_, AppState>) -> LukitResult<IndexStats> {
    let engine = state
        .search_engine
        .lock()
        .map_err(|_| LukitError::StateLock)?;
    Ok(IndexStats {
        total_count: engine.len(),
        app_count: engine.app_count(),
        cache_path: state.paths.app_index_cache_path().to_string_lossy().to_string(),
    })
}

#[tauri::command]
pub fn rescan_apps(app: AppHandle) -> LukitResult<String> {
    spawn_background_app_scan(app);
    Ok("已启动后台应用扫描".to_string())
}

#[tauri::command]
pub fn execute_item(
    id: String,
    app: AppHandle,
    state: State<'_, AppState>,
) -> LukitResult<ExecuteResponse> {
    let (item, snapshot_apps) = {
        let mut engine = state
            .search_engine
            .lock()
            .map_err(|_| LukitError::StateLock)?;
        let item = engine
            .record_usage(&id)
            .ok_or_else(|| LukitError::ItemNotFound(id.clone()))?;
        let snapshot = engine.export_indexed_apps();
        (item, snapshot)
    };

    // 异步持久化 Frecency 更新，不阻塞启动响应
    let cache_path = state.paths.app_index_cache_path();
    std::thread::spawn(move || {
        let cache = AppIndexCache::new(snapshot_apps);
        if let Err(err) = save_app_index(&cache_path, &cache) {
            eprintln!("[lukit] failed to persist frecency cache: {err}");
        }
    });

    // 内置命令处理
    if item.id == "cmd:rescan-apps" {
        spawn_background_app_scan(app);
        return Ok(ExecuteResponse {
            item_id: item.id,
            message: "正在后台重新扫描本地应用...".to_string(),
            should_hide: false,
        });
    }

    // 真实本地应用启动
    if let Some(exec) = item.exec.as_deref() {
        scanner::launch_app(exec, &item.args, item.working_dir.as_deref())?;
    }

    window::hide_launcher(&app)?;

    Ok(ExecuteResponse {
        item_id: item.id,
        message: format!("已启动 {}", item.title),
        should_hide: true,
    })
}

#[tauri::command]
pub fn hide_window(app: AppHandle) -> LukitResult<()> {
    window::hide_launcher(&app)
}

/// 后台线程扫描本地应用、预处理拼音并原子写入二进制缓存，完成后热更新内存索引
pub fn spawn_background_app_scan(app: AppHandle) {
    std::thread::spawn(move || {
        let scanned = scanner::scan_installed_apps();
        let indexed = SearchEngine::build_indexed_apps(scanned);

        let state = app.state::<AppState>();
        let (app_count, snapshot, cache_path) = {
            let Ok(mut engine) = state.search_engine.lock() else {
                eprintln!("[lukit] background scan failed to acquire search engine lock");
                return;
            };
            engine.merge_indexed_apps(indexed);
            (
                engine.app_count(),
                engine.export_indexed_apps(),
                state.paths.app_index_cache_path(),
            )
        };

        let cache = AppIndexCache::new(snapshot);
        if let Err(err) = save_app_index(&cache_path, &cache) {
            eprintln!("[lukit] failed to save app index cache: {err}");
        }

        window::emit_index_updated(&app, app_count);
    });
}
