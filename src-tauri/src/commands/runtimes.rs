use tauri::{AppHandle, State};

use super::{require_main_window, AppState};
use crate::plugin::gateway::ocr::{self, OcrCapabilities};
use crate::store::runtimes::{self, InstalledRuntimePackage, RuntimesManifestDocument};

#[tauri::command]
pub fn get_ocr_capabilities(
    window: tauri::WebviewWindow,
    state: State<'_, AppState>,
) -> Result<OcrCapabilities, String> {
    require_main_window(&window, "get_ocr_capabilities").map_err(|e| e.to_string())?;
    let ocr_cfg = state
        .config
        .lock()
        .map_err(|_| "配置状态锁获取失败".to_string())?
        .ocr
        .clone();
    Ok(ocr::get_capabilities(&state.paths, &ocr_cfg))
}

#[tauri::command]
pub fn shutdown_ocr_sidecar(window: tauri::WebviewWindow) -> Result<bool, String> {
    require_main_window(&window, "shutdown_ocr_sidecar").map_err(|e| e.to_string())?;
    ocr::shutdown_ocr_sidecar();
    Ok(true)
}

#[tauri::command]
pub async fn fetch_runtimes_manifest(
    window: tauri::WebviewWindow,
    state: State<'_, AppState>,
    force_refresh: Option<bool>,
) -> Result<RuntimesManifestDocument, String> {
    require_main_window(&window, "fetch_runtimes_manifest").map_err(|e| e.to_string())?;
    let paths = state.paths.clone();
    runtimes::fetch_runtimes_manifest(&paths, force_refresh.unwrap_or(false))
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn list_installed_runtimes(
    window: tauri::WebviewWindow,
    state: State<'_, AppState>,
    category: Option<String>,
) -> Result<Vec<InstalledRuntimePackage>, String> {
    require_main_window(&window, "list_installed_runtimes").map_err(|e| e.to_string())?;
    Ok(runtimes::list_installed_runtime_packages(
        &state.paths,
        category.as_deref(),
    ))
}

#[tauri::command]
pub async fn install_runtime_package(
    window: tauri::WebviewWindow,
    app: AppHandle,
    state: State<'_, AppState>,
    package_id: String,
    category: Option<String>,
) -> Result<InstalledRuntimePackage, String> {
    require_main_window(&window, "install_runtime_package").map_err(|e| e.to_string())?;
    let paths = state.paths.clone();
    let manifest = runtimes::fetch_runtimes_manifest(&paths, false)
        .await
        .map_err(|e| e.to_string())?;
    let pkg = manifest
        .packages
        .iter()
        .find(|p| {
            p.id == package_id
                && category
                    .as_deref()
                    .map(|c| c.eq_ignore_ascii_case(&p.category))
                    .unwrap_or(true)
                && p.matches_current_platform()
        })
        .ok_or_else(|| format!("未在运行时清单中找到适配当前平台的包：{package_id}"))?
        .clone();

    let installed = runtimes::download_and_install_runtime_package(Some(&app), &paths, &pkg)
        .await
        .map_err(|e| e.to_string())?;

    // 安装或更新运行时/模型后通过能力注册表通知对应引擎失效（例如关闭旧 OCR Sidecar）
    runtimes::notify_runtime_category_changed(&pkg.category);

    Ok(installed)
}

#[tauri::command]
pub fn remove_runtime_package(
    window: tauri::WebviewWindow,
    state: State<'_, AppState>,
    category: String,
    package_id: String,
) -> Result<bool, String> {
    require_main_window(&window, "remove_runtime_package").map_err(|e| e.to_string())?;
    runtimes::notify_runtime_category_changed(&category);
    runtimes::remove_runtime_package(&state.paths, &category, &package_id)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn pause_runtime_download(
    window: tauri::WebviewWindow,
    category: String,
    package_id: String,
) -> Result<bool, String> {
    require_main_window(&window, "pause_runtime_download").map_err(|e| e.to_string())?;
    Ok(runtimes::pause_runtime_download(&category, &package_id))
}

#[tauri::command]
pub fn resume_runtime_download(
    window: tauri::WebviewWindow,
    category: String,
    package_id: String,
) -> Result<bool, String> {
    require_main_window(&window, "resume_runtime_download").map_err(|e| e.to_string())?;
    Ok(runtimes::resume_runtime_download(&category, &package_id))
}

#[tauri::command]
pub fn cancel_runtime_download(
    window: tauri::WebviewWindow,
    category: String,
    package_id: String,
) -> Result<bool, String> {
    require_main_window(&window, "cancel_runtime_download").map_err(|e| e.to_string())?;
    Ok(runtimes::cancel_runtime_download(&category, &package_id))
}
