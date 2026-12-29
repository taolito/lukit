mod downloader;
mod installer;
mod manifest;
mod provision;
mod registry;

#[allow(unused_imports)]
pub use downloader::{
    cancel_runtime_download, download_and_install_runtime_package, pause_runtime_download,
    resume_runtime_download,
};
#[allow(unused_imports)]
pub use installer::{
    find_installed_runtime_package, install_runtime_from_verified_files,
    list_installed_runtime_packages, remove_runtime_package,
};
#[allow(unused_imports)]
pub use manifest::{
    current_platform_arch, current_platform_os, fetch_runtimes_manifest, validate_safe_segment,
    InstalledRuntimePackage, RuntimeArtifactFile, RuntimeInstallProgressEvent, RuntimePackageSpec,
    RuntimesManifestDocument, EVENT_RUNTIME_INSTALL_PROGRESS,
};
#[allow(unused_imports)]
pub use provision::{
    infer_required_capabilities_for_plugin, spawn_background_provision_ocr_model_if_missing,
    spawn_background_runtime_provision_for_plugin,
};
#[allow(unused_imports)]
pub use registry::{
    find_capability, find_capability_by_category, get_runtime_capability_status,
    list_runtime_capability_statuses, notify_runtime_category_changed, registered_capability_names,
    RuntimeCapabilityDescriptor, RuntimeCapabilityStatus, REGISTERED_RUNTIME_CAPABILITIES,
    RUNTIME_CATEGORY_OCR_ENGINE, RUNTIME_CATEGORY_OCR_MODEL,
};

#[cfg(test)]
mod tests {
    use std::fs;

    use sha2::{Digest, Sha256};

    use super::*;
    use crate::paths::LukitPaths;

    #[test]
    fn test_install_verify_and_remove_runtime_package() {
        let tmp = std::env::temp_dir().join(format!("lukit_rt_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        let paths = LukitPaths::from_root(tmp.clone());

        let det_bytes = b"fake-det-onnx-model".to_vec();
        let rec_bytes = b"fake-rec-onnx-model".to_vec();
        let det_sha = hex::encode(Sha256::digest(&det_bytes));
        let rec_sha = hex::encode(Sha256::digest(&rec_bytes));

        let spec = RuntimePackageSpec {
            id: "pp-ocrv5-zh-en-mobile".to_string(),
            category: RUNTIME_CATEGORY_OCR_MODEL.to_string(),
            name: "PP-OCRv5 Mobile".to_string(),
            version: "1.0.0".to_string(),
            description: "test model".to_string(),
            platforms: vec![],
            arches: vec![],
            entry_binary: None,
            meta: serde_json::json!({ "engine": "rapidocr" }),
            files: vec![
                RuntimeArtifactFile {
                    name: "det.onnx".to_string(),
                    urls: vec!["https://example.com/det.onnx".to_string()],
                    sha256: det_sha.clone(),
                    size_bytes: Some(det_bytes.len() as u64),
                    extract_zip: false,
                },
                RuntimeArtifactFile {
                    name: "rec.onnx".to_string(),
                    urls: vec!["https://example.com/rec.onnx".to_string()],
                    sha256: rec_sha.clone(),
                    size_bytes: Some(rec_bytes.len() as u64),
                    extract_zip: false,
                },
            ],
        };

        let tampered = vec![
            (spec.files[0].clone(), b"tampered".to_vec()),
            (spec.files[1].clone(), rec_bytes.clone()),
        ];
        assert!(install_runtime_from_verified_files(&paths, &spec, &tampered).is_err());

        let valid = vec![
            (spec.files[0].clone(), det_bytes),
            (spec.files[1].clone(), rec_bytes),
        ];
        let installed =
            install_runtime_from_verified_files(&paths, &spec, &valid).expect("install ok");
        assert_eq!(installed.id, "pp-ocrv5-zh-en-mobile");
        assert!(installed.dir.join("det.onnx").is_file());
        assert!(installed.dir.join("rec.onnx").is_file());

        let found = find_installed_runtime_package(
            &paths,
            RUNTIME_CATEGORY_OCR_MODEL,
            "pp-ocrv5-zh-en-mobile",
        )
        .expect("found installed");
        assert_eq!(found.version, "1.0.0");

        let all = list_installed_runtime_packages(&paths, Some(RUNTIME_CATEGORY_OCR_MODEL));
        assert_eq!(all.len(), 1);

        let ocr_status = get_runtime_capability_status(&paths, "ocr");
        assert_eq!(ocr_status.installed_models.len(), 1);
        assert!(!ocr_status.ready);

        assert!(
            remove_runtime_package(&paths, RUNTIME_CATEGORY_OCR_MODEL, "pp-ocrv5-zh-en-mobile")
                .expect("remove ok")
        );
        assert!(find_installed_runtime_package(
            &paths,
            RUNTIME_CATEGORY_OCR_MODEL,
            "pp-ocrv5-zh-en-mobile"
        )
        .is_none());

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn test_runtime_capability_registry_lookup() {
        assert!(find_capability("ocr").is_some());
        assert!(find_capability("tts").is_some());
        assert!(find_capability_by_category("ocr-runtime").is_some());
        assert!(find_capability_by_category("ocr-model").is_some());
        assert!(registered_capability_names().contains(&"ocr"));
        assert!(registered_capability_names().contains(&"llm"));
    }
}
