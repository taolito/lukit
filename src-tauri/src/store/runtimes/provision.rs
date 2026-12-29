use std::collections::HashSet;
use std::sync::{Mutex, OnceLock};

use tauri::AppHandle;

use crate::paths::LukitPaths;
use crate::plugin::manifest::PluginManifest;

use super::downloader::download_and_install_runtime_package;
use super::installer::{find_installed_runtime_package, list_installed_runtime_packages};
use super::manifest::{fetch_runtimes_manifest, RuntimePackageSpec};
use super::registry::{
    find_capability, notify_runtime_category_changed, REGISTERED_RUNTIME_CAPABILITIES,
    RUNTIME_CATEGORY_OCR_ENGINE, RUNTIME_CATEGORY_OCR_MODEL,
};

static INFLIGHT_CAPABILITY_PROVISION: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();

fn inflight_capability_provision() -> &'static Mutex<HashSet<String>> {
    INFLIGHT_CAPABILITY_PROVISION.get_or_init(|| Mutex::new(HashSet::new()))
}

struct InflightCapabilityGuard(String);
impl Drop for InflightCapabilityGuard {
    fn drop(&mut self) {
        if let Ok(mut guard) = inflight_capability_provision().lock() {
            guard.remove(&self.0);
        }
    }
}

/// 根据插件 manifest 的显式 `runtimes` 声明与 `permissions` 推导其依赖的本地运行时能力列表（如 "ocr" / "tts" / "stt"）
pub fn infer_required_capabilities_for_plugin(manifest: &PluginManifest) -> Vec<String> {
    let mut caps: Vec<String> = Vec::new();
    let mut push_unique = |cap: &str| {
        let norm = cap.trim().to_ascii_lowercase();
        if !norm.is_empty() && !caps.iter().any(|c| c == &norm) {
            caps.push(norm);
        }
    };

    for declared in &manifest.runtimes {
        let trimmed = declared.trim().to_ascii_lowercase();
        let stripped = trimmed
            .strip_suffix("-runtime")
            .or_else(|| trimmed.strip_suffix("-model"))
            .unwrap_or(&trimmed);
        push_unique(stripped);
    }

    for perm in &manifest.permissions {
        let norm = perm.trim().to_ascii_lowercase();
        if let Some(cap_from_runtime_perm) = norm.strip_prefix("runtime.") {
            let cap_clean = cap_from_runtime_perm.trim();
            if !cap_clean.is_empty() && cap_clean != "invoke" {
                push_unique(cap_clean);
            }
        }
        for desc in REGISTERED_RUNTIME_CAPABILITIES {
            if norm == desc.id || norm.starts_with(&format!("{}.", desc.id)) {
                push_unique(desc.id);
            }
        }
    }

    caps
}

fn pick_recommended_package<'a>(
    packages: &'a [RuntimePackageSpec],
    category: &str,
    preferred_id: Option<&str>,
) -> Option<&'a RuntimePackageSpec> {
    let candidates: Vec<&RuntimePackageSpec> = packages
        .iter()
        .filter(|p| p.category.eq_ignore_ascii_case(category) && p.matches_current_platform())
        .collect();
    if candidates.is_empty() {
        return None;
    }
    if let Some(pref) = preferred_id.map(str::trim).filter(|s| !s.is_empty()) {
        if let Some(found) = candidates.iter().find(|p| p.id == pref) {
            return Some(*found);
        }
    }
    candidates
        .iter()
        .find(|p| p.meta.get("recommended").and_then(|v| v.as_bool()) == Some(true))
        .copied()
        .or_else(|| candidates.first().copied())
}

/// 安装依赖本地运行时的插件后，在后台静默下载缺失的对应运行时与默认模型（不阻塞插件安装）
pub fn spawn_background_runtime_provision_for_plugin(
    app: AppHandle,
    paths: LukitPaths,
    manifest: PluginManifest,
    preferred_ocr_model_id: Option<String>,
) {
    let capabilities = infer_required_capabilities_for_plugin(&manifest);
    if capabilities.is_empty() {
        return;
    }

    tauri::async_runtime::spawn(async move {
        for cap in capabilities {
            let desc = find_capability(&cap);
            let runtime_cat = desc
                .map(|d| d.runtime_category.to_string())
                .unwrap_or_else(|| format!("{cap}-runtime"));
            let model_cat = desc
                .map(|d| d.model_category.to_string())
                .unwrap_or_else(|| format!("{cap}-model"));
            let requires_model = desc.map(|d| d.requires_model).unwrap_or(false);

            let has_runtime = list_installed_runtime_packages(&paths, Some(&runtime_cat))
                .iter()
                .any(|p| {
                    p.entry_binary_path
                        .as_deref()
                        .map(std::path::Path::is_file)
                        .unwrap_or(false)
                });
            let has_model = !requires_model
                || !list_installed_runtime_packages(&paths, Some(&model_cat)).is_empty();
            if has_runtime && has_model {
                continue;
            }

            let acquired = inflight_capability_provision()
                .lock()
                .map(|mut g| g.insert(cap.clone()))
                .unwrap_or(false);
            if !acquired {
                continue;
            }
            let _guard = InflightCapabilityGuard(cap.clone());

            let Ok(doc) = fetch_runtimes_manifest(&paths, false).await else {
                continue;
            };

            let mut changed = false;
            if !has_runtime {
                if let Some(rt_pkg) = pick_recommended_package(&doc.packages, &runtime_cat, None) {
                    if download_and_install_runtime_package(Some(&app), &paths, rt_pkg)
                        .await
                        .is_ok()
                    {
                        changed = true;
                    } else {
                        continue;
                    }
                } else {
                    continue;
                }
            }

            if !has_model {
                let explicit_pref = if cap == "ocr" {
                    preferred_ocr_model_id
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string)
                } else {
                    None
                };
                let preferred_model =
                    explicit_pref.or_else(|| desc.and_then(|d| (d.recommended_model)()));
                if let Some(model_pkg) =
                    pick_recommended_package(&doc.packages, &model_cat, preferred_model.as_deref())
                {
                    if download_and_install_runtime_package(Some(&app), &paths, model_pkg)
                        .await
                        .is_ok()
                    {
                        changed = true;
                    }
                }
            }

            if changed {
                notify_runtime_category_changed(&runtime_cat);
            }
        }
    });
}

/// 跨设备同步拉取到新的 OCR 模型 ID 时，若本地已装 OCR 运行时但缺少该模型，则在后台按需拉取
pub fn spawn_background_provision_ocr_model_if_missing(
    app: AppHandle,
    paths: LukitPaths,
    model_id: String,
) {
    let target_id = model_id.trim().to_string();
    if target_id.is_empty() {
        return;
    }
    if list_installed_runtime_packages(&paths, Some(RUNTIME_CATEGORY_OCR_ENGINE)).is_empty() {
        return;
    }
    if find_installed_runtime_package(&paths, RUNTIME_CATEGORY_OCR_MODEL, &target_id).is_some() {
        return;
    }

    let guard_key = format!("ocr-model:{target_id}");
    tauri::async_runtime::spawn(async move {
        let acquired = inflight_capability_provision()
            .lock()
            .map(|mut g| g.insert(guard_key.clone()))
            .unwrap_or(false);
        if !acquired {
            return;
        }
        let _guard = InflightCapabilityGuard(guard_key);

        let Ok(doc) = fetch_runtimes_manifest(&paths, false).await else {
            return;
        };
        let Some(model_pkg) = doc.packages.iter().find(|p| {
            p.category.eq_ignore_ascii_case(RUNTIME_CATEGORY_OCR_MODEL)
                && p.id == target_id
                && p.matches_current_platform()
        }) else {
            return;
        };
        if download_and_install_runtime_package(Some(&app), &paths, model_pkg)
            .await
            .is_ok()
        {
            notify_runtime_category_changed(RUNTIME_CATEGORY_OCR_MODEL);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_infer_required_capabilities_supports_runtime_prefix_and_legacy_perms() {
        let manifest: PluginManifest = serde_json::from_value(serde_json::json!({
            "id": "ai-demo",
            "name": "AI Demo",
            "version": "1.0.0",
            "permissions": ["runtime.tts", "runtime.invoke", "ocr.read"],
            "runtimes": ["stt-runtime"]
        }))
        .expect("valid manifest");
        let caps = infer_required_capabilities_for_plugin(&manifest);
        assert_eq!(caps, vec!["stt", "tts", "ocr"]);
    }
}
