use serde::Serialize;

use crate::paths::LukitPaths;

use super::installer::list_installed_runtime_packages;
use super::manifest::InstalledRuntimePackage;

pub const RUNTIME_CATEGORY_OCR_ENGINE: &str = "ocr-runtime";
pub const RUNTIME_CATEGORY_OCR_MODEL: &str = "ocr-model";

/// 通用本地运行时能力描述符（数据驱动，扩展 TTS / STT / LLM / Embedding 等能力仅需追加表项）
pub struct RuntimeCapabilityDescriptor {
    pub id: &'static str,
    pub runtime_category: &'static str,
    pub model_category: &'static str,
    /// 该能力是否依赖独立模型包（AI 引擎如 ocr/tts/llm 为 true；纯工具运行时如 ffmpeg 为 false）
    pub requires_model: bool,
    pub recommended_model: fn() -> Option<String>,
    pub on_changed: fn(),
}

fn no_recommended_model() -> Option<String> {
    None
}

fn noop_on_changed() {}

fn ocr_recommended_model() -> Option<String> {
    Some(
        crate::plugin::gateway::ocr::detect_ocr_hardware()
            .recommended_model_id
            .clone(),
    )
}

fn ocr_on_changed() {
    crate::plugin::gateway::ocr::shutdown_ocr_sidecar();
}

pub const REGISTERED_RUNTIME_CAPABILITIES: &[RuntimeCapabilityDescriptor] = &[
    RuntimeCapabilityDescriptor {
        id: "ocr",
        runtime_category: RUNTIME_CATEGORY_OCR_ENGINE,
        model_category: RUNTIME_CATEGORY_OCR_MODEL,
        requires_model: true,
        recommended_model: ocr_recommended_model,
        on_changed: ocr_on_changed,
    },
    RuntimeCapabilityDescriptor {
        id: "tts",
        runtime_category: "tts-runtime",
        model_category: "tts-model",
        requires_model: true,
        recommended_model: no_recommended_model,
        on_changed: noop_on_changed,
    },
    RuntimeCapabilityDescriptor {
        id: "stt",
        runtime_category: "stt-runtime",
        model_category: "stt-model",
        requires_model: true,
        recommended_model: no_recommended_model,
        on_changed: noop_on_changed,
    },
    RuntimeCapabilityDescriptor {
        id: "llm",
        runtime_category: "llm-runtime",
        model_category: "llm-model",
        requires_model: true,
        recommended_model: no_recommended_model,
        on_changed: noop_on_changed,
    },
    RuntimeCapabilityDescriptor {
        id: "embedding",
        runtime_category: "embedding-runtime",
        model_category: "embedding-model",
        requires_model: true,
        recommended_model: no_recommended_model,
        on_changed: noop_on_changed,
    },
    RuntimeCapabilityDescriptor {
        id: "asr",
        runtime_category: "asr-runtime",
        model_category: "asr-model",
        requires_model: true,
        recommended_model: no_recommended_model,
        on_changed: noop_on_changed,
    },
    RuntimeCapabilityDescriptor {
        id: "ffmpeg",
        runtime_category: "ffmpeg-runtime",
        model_category: "ffmpeg-model",
        requires_model: false,
        recommended_model: no_recommended_model,
        on_changed: noop_on_changed,
    },
];

pub fn find_capability(id: &str) -> Option<&'static RuntimeCapabilityDescriptor> {
    let norm = id.trim();
    REGISTERED_RUNTIME_CAPABILITIES
        .iter()
        .find(|d| d.id.eq_ignore_ascii_case(norm))
}

pub fn find_capability_by_category(category: &str) -> Option<&'static RuntimeCapabilityDescriptor> {
    let norm = category.trim();
    REGISTERED_RUNTIME_CAPABILITIES.iter().find(|d| {
        d.runtime_category.eq_ignore_ascii_case(norm) || d.model_category.eq_ignore_ascii_case(norm)
    })
}

pub fn registered_capability_names() -> Vec<&'static str> {
    REGISTERED_RUNTIME_CAPABILITIES.iter().map(|d| d.id).collect()
}

/// 当某个运行时分类发生安装/升级/卸载时，按注册表回调通知对应引擎失效并关闭通用共享运行时池内对应进程
pub fn notify_runtime_category_changed(category: &str) {
    if let Some(desc) = find_capability_by_category(category) {
        (desc.on_changed)();
        crate::plugin::gateway::runtime_pool::shutdown_runtime_capability(desc.id);
    } else {
        let norm = category.trim().to_ascii_lowercase();
        let cap = norm
            .strip_suffix("-runtime")
            .or_else(|| norm.strip_suffix("-model"))
            .unwrap_or(&norm);
        if !cap.is_empty() {
            crate::plugin::gateway::runtime_pool::shutdown_runtime_capability(cap);
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeCapabilityStatus {
    pub capability: String,
    pub runtime_category: String,
    pub model_category: String,
    pub requires_model: bool,
    pub ready: bool,
    pub installed_runtimes: Vec<InstalledRuntimePackage>,
    pub installed_models: Vec<InstalledRuntimePackage>,
}

/// 查询单个本地运行时能力的已安装状态（兼容已注册能力与任意自定义 `<cap>-runtime` / `<cap>-model` 命名）
pub fn get_runtime_capability_status(
    paths: &LukitPaths,
    capability: &str,
) -> RuntimeCapabilityStatus {
    let norm = capability.trim().to_ascii_lowercase();
    let (runtime_cat, model_cat, requires_model) = if let Some(desc) = find_capability(&norm) {
        (
            desc.runtime_category.to_string(),
            desc.model_category.to_string(),
            desc.requires_model,
        )
    } else {
        (format!("{norm}-runtime"), format!("{norm}-model"), false)
    };

    let installed_runtimes = list_installed_runtime_packages(paths, Some(&runtime_cat));
    let installed_models = list_installed_runtime_packages(paths, Some(&model_cat));
    let has_valid_runtime = installed_runtimes.iter().any(|p| {
        p.entry_binary_path
            .as_deref()
            .map(std::path::Path::is_file)
            .unwrap_or(false)
    });
    let ready = has_valid_runtime && (!requires_model || !installed_models.is_empty());

    RuntimeCapabilityStatus {
        capability: norm,
        runtime_category: runtime_cat,
        model_category: model_cat,
        requires_model,
        ready,
        installed_runtimes,
        installed_models,
    }
}

/// 列出注册表中全部本地运行时能力及当前安装就绪状态
pub fn list_runtime_capability_statuses(paths: &LukitPaths) -> Vec<RuntimeCapabilityStatus> {
    REGISTERED_RUNTIME_CAPABILITIES
        .iter()
        .map(|desc| get_runtime_capability_status(paths, desc.id))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_runtime_capability_ready_handles_model_and_modelless_capabilities() {
        let tmp = std::env::temp_dir().join(format!(
            "lukit_rt_registry_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&tmp);
        let paths = LukitPaths::from_root(tmp.clone());

        // 安装无模型工具运行时（ffmpeg）：仅有可执行 runtime 即可 ready
        let ff_dir = paths.runtime_package_dir("ffmpeg-runtime", "ffmpeg-win-x64", "7.0.0");
        std::fs::create_dir_all(&ff_dir).unwrap();
        std::fs::write(ff_dir.join("ffmpeg.exe"), b"bin").unwrap();
        std::fs::write(
            ff_dir.join(".installed.json"),
            serde_json::json!({
                "id": "ffmpeg-win-x64",
                "category": "ffmpeg-runtime",
                "version": "7.0.0",
                "installedAtMs": 1,
                "entryBinary": "ffmpeg.exe",
                "meta": {},
                "files": ["ffmpeg.exe"]
            })
            .to_string(),
        )
        .unwrap();

        let ff_status = get_runtime_capability_status(&paths, "ffmpeg");
        assert!(!ff_status.requires_model);
        assert!(ff_status.ready);

        // 安装 OCR 运行时但未装模型：requires_model=true，必须为 not ready
        let ocr_dir = paths.runtime_package_dir(RUNTIME_CATEGORY_OCR_ENGINE, "ocr-rt", "1.0.0");
        std::fs::create_dir_all(&ocr_dir).unwrap();
        std::fs::write(ocr_dir.join("ocr.exe"), b"bin").unwrap();
        std::fs::write(
            ocr_dir.join(".installed.json"),
            serde_json::json!({
                "id": "ocr-rt",
                "category": RUNTIME_CATEGORY_OCR_ENGINE,
                "version": "1.0.0",
                "installedAtMs": 1,
                "entryBinary": "ocr.exe",
                "meta": {},
                "files": ["ocr.exe"]
            })
            .to_string(),
        )
        .unwrap();

        let ocr_without_model = get_runtime_capability_status(&paths, "ocr");
        assert!(ocr_without_model.requires_model);
        assert!(!ocr_without_model.ready);

        // 补装 OCR 模型后立即 ready
        let model_dir = paths.runtime_package_dir(RUNTIME_CATEGORY_OCR_MODEL, "ppocr-v5", "1.0.0");
        std::fs::create_dir_all(&model_dir).unwrap();
        std::fs::write(
            model_dir.join(".installed.json"),
            serde_json::json!({
                "id": "ppocr-v5",
                "category": RUNTIME_CATEGORY_OCR_MODEL,
                "version": "1.0.0",
                "installedAtMs": 1,
                "entryBinary": null,
                "meta": {},
                "files": []
            })
            .to_string(),
        )
        .unwrap();

        let ocr_ready = get_runtime_capability_status(&paths, "ocr");
        assert!(ocr_ready.ready);

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
