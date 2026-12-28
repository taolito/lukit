use tauri::{AppHandle, State};

use crate::commands::AppState;
use crate::plugin::gateway::ocr::{self, OcrCapabilities};
use crate::store::runtimes::{
    self, InstalledRuntimePackage, RuntimesManifestDocument, RUNTIME_CATEGORY_OCR_ENGINE,
    RUNTIME_CATEGORY_OCR_MODEL,
};

#[tauri::command]
pub fn get_ocr_capabilities(state: State<'_, AppState>) -> Result<OcrCapabilities, String> {
    let ocr_cfg = state
        .config
        .lock()
        .map_err(|_| "配置状态锁获取失败".to_string())?
        .ocr
        .clone();
    Ok(ocr::get_capabilities(&state.paths, &ocr_cfg))
}

#[tauri::command]
pub fn shutdown_ocr_sidecar() -> Result<bool, String> {
    ocr::shutdown_ocr_sidecar();
    Ok(true)
}

#[tauri::command]
pub async fn fetch_runtimes_manifest(
    state: State<'_, AppState>,
    force_refresh: Option<bool>,
) -> Result<RuntimesManifestDocument, String> {
    let paths = state.paths.clone();
    runtimes::fetch_runtimes_manifest(&paths, force_refresh.unwrap_or(false))
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn list_installed_runtimes(
    state: State<'_, AppState>,
    category: Option<String>,
) -> Result<Vec<InstalledRuntimePackage>, String> {
    Ok(runtimes::list_installed_runtime_packages(
        &state.paths,
        category.as_deref(),
    ))
}

#[tauri::command]
pub async fn install_runtime_package(
    app: AppHandle,
    state: State<'_, AppState>,
    package_id: String,
    category: Option<String>,
) -> Result<InstalledRuntimePackage, String> {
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

    // 安装或更新 OCR 运行时/模型后主动关闭旧 Sidecar，确保下次调用加载新版本
    if pkg.category == RUNTIME_CATEGORY_OCR_ENGINE || pkg.category == RUNTIME_CATEGORY_OCR_MODEL {
        ocr::shutdown_ocr_sidecar();
    }

    Ok(installed)
}

#[tauri::command]
pub fn remove_runtime_package(
    state: State<'_, AppState>,
    category: String,
    package_id: String,
) -> Result<bool, String> {
    if category == RUNTIME_CATEGORY_OCR_ENGINE || category == RUNTIME_CATEGORY_OCR_MODEL {
        ocr::shutdown_ocr_sidecar();
    }
    runtimes::remove_runtime_package(&state.paths, &category, &package_id)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn pause_runtime_download(category: String, package_id: String) -> Result<bool, String> {
    Ok(runtimes::pause_runtime_download(&category, &package_id))
}

#[tauri::command]
pub fn resume_runtime_download(category: String, package_id: String) -> Result<bool, String> {
    Ok(runtimes::resume_runtime_download(&category, &package_id))
}

#[tauri::command]
pub fn cancel_runtime_download(category: String, package_id: String) -> Result<bool, String> {
    Ok(runtimes::cancel_runtime_download(&category, &package_id))
}
