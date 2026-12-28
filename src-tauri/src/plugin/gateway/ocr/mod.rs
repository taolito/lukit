pub mod hardware;
pub mod sidecar_provider;
pub mod system_provider;

use serde::Serialize;

use crate::config::OcrConfig;
use crate::error::{LukitError, LukitResult};
use crate::paths::LukitPaths;
use crate::window::DisplayRect;

pub use hardware::detect_ocr_hardware;
pub use sidecar_provider::{
    is_sidecar_running, last_known_sidecar_backend, runtime_has_directml_dll,
    shutdown_sidecar as shutdown_ocr_sidecar, SidecarOcrProvider,
};
pub use system_provider::SystemOcrProvider;

#[derive(Debug, Clone, Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OcrWord {
    pub text: String,
    pub bounds: DisplayRect,
}

#[derive(Debug, Clone, Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OcrLine {
    pub text: String,
    pub bounds: DisplayRect,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub confidence: Option<f64>,
    pub words: Vec<OcrWord>,
}

#[derive(Debug, Clone, Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OcrResult {
    pub text: String,
    pub language: String,
    pub text_angle: Option<f64>,
    pub width: u32,
    pub height: u32,
    /// 实际执行本次识别的引擎标识（如 "rapidocr" | "system"）
    pub engine: String,
    /// 整图平均置信度（0~1，系统 WinRT 引擎不提供时为 None）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub confidence: Option<f64>,
    /// 本次识别耗时（毫秒）
    pub elapsed_ms: u64,
    pub lines: Vec<OcrLine>,
}

/// 统一 OCR 识别请求参数
pub struct OcrRequest<'a> {
    pub width: u32,
    pub height: u32,
    pub rgba: &'a [u8],
    pub lang: Option<&'a str>,
    pub skip_cls: bool,
    pub return_word_box: bool,
}

/// 单个 OCR 引擎的能力与安装状态描述
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OcrEngineInfo {
    pub id: String,
    pub label: String,
    /// "sidecar" | "system"
    pub kind: String,
    pub installed: bool,
    pub ready: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model_id: Option<String>,
    /// 该引擎是否建议调用方在识别前做放大/反色预处理（WinRT=true，RapidOCR/PP-OCR=false）
    pub needs_preprocessing: bool,
    pub supports_word_boxes: bool,
    pub supports_multi_language: bool,
}

/// 暴露给插件（lukit.ocr.getCapabilities）与宿主设置页的 OCR 能力探测结果
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OcrCapabilities {
    /// 当前实际生效的主引擎 ID（"rapidocr" | "system" | "none"）
    pub active_engine: String,
    /// 用户配置的引擎偏好策略（"auto" | "rapidocr" | "system"）
    pub configured_provider: String,
    /// 当前激活的模型 ID（仅当高精度 Sidecar 已安装且就绪时有值）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub active_model_id: Option<String>,
    /// 当前主引擎是否需要插件做前置图像放大/反色预处理
    pub needs_preprocessing: bool,
    /// OCR Sidecar 空闲自动退出超时（秒）
    pub idle_timeout_seconds: u64,
    /// OCR Sidecar 当前是否处于常驻运行状态
    pub sidecar_running: bool,
    /// 当前推理加速模式（"directml" | "cpu" | "system" | "none"）
    pub execution_mode: String,
    /// execution_mode 是否已由实际运行过的 Sidecar 进程回报确认（false 表示启动前基于硬件与运行时的静态预判）
    pub execution_mode_verified: bool,
    /// 本机是否检测到支持 DirectML 的硬件 GPU
    pub gpu_available: bool,
    /// 检测到的主硬件 GPU 名称
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gpu_name: Option<String>,
    /// 基于本机硬件能力推荐的 OCR 模型 ID（"pp-ocrv6-small" | "pp-ocrv6-tiny"）
    pub recommended_model_id: String,
    /// 模型推荐理由
    pub recommendation_reason: String,
    /// 当前宿主已注册的全部 OCR 引擎清单
    pub available_engines: Vec<OcrEngineInfo>,
}

/// 宿主 OCR 引擎统一抽象层（支持系统原生、独立 Sidecar 及未来可扩展提供器）
pub trait OcrProvider: Send + Sync {
    fn id(&self) -> &'static str;
    fn label(&self) -> &'static str;
    fn kind(&self) -> &'static str;
    fn is_available(&self) -> bool;
    fn needs_preprocessing(&self) -> bool;
    fn recognize(&self, req: &OcrRequest<'_>) -> LukitResult<OcrResult>;
}

/// 校验 RGBA 输入尺寸与缓冲区长度
pub(crate) fn validate_rgba_input(width: u32, height: u32, rgba: &[u8]) -> LukitResult<usize> {
    if width == 0 || height == 0 {
        return Err(LukitError::InvalidPluginAction("OCR 图片尺寸无效".into()));
    }
    let expected = (width as usize)
        .checked_mul(height as usize)
        .and_then(|v| v.checked_mul(4))
        .ok_or_else(|| LukitError::InvalidPluginAction("OCR 图片尺寸溢出".into()))?;
    if rgba.len() < expected {
        return Err(LukitError::InvalidPluginAction(
            "OCR 输入 RGBA 像素数据长度不足".into(),
        ));
    }
    Ok(expected)
}

/// 查询当前宿主 OCR 能力矩阵（零开销，不拉起 Sidecar 进程）
pub fn get_capabilities(paths: &LukitPaths, ocr_cfg: &OcrConfig) -> OcrCapabilities {
    let sidecar_provider =
        SidecarOcrProvider::from_paths(paths, &ocr_cfg.model_id, ocr_cfg.idle_timeout_seconds);
    let system_provider = SystemOcrProvider;

    let sidecar_assets = sidecar_provider.resolved_assets();
    let sidecar_ready = sidecar_provider.is_available();
    let system_ready = system_provider.is_available();

    let configured = ocr_cfg.provider.trim().to_ascii_lowercase();
    let (active_engine, needs_preprocessing, active_model_id) = match configured.as_str() {
        "system" => {
            if system_ready {
                ("system".to_string(), system_provider.needs_preprocessing(), None)
            } else {
                ("none".to_string(), false, None)
            }
        }
        "rapidocr" => {
            if sidecar_ready {
                (
                    "rapidocr".to_string(),
                    sidecar_provider.needs_preprocessing(),
                    sidecar_assets.map(|a| a.model_id.clone()),
                )
            } else if system_ready {
                ("system".to_string(), system_provider.needs_preprocessing(), None)
            } else {
                ("none".to_string(), false, None)
            }
        }
        _ => {
            // "auto"：优先已安装的高精度 Sidecar，否则无感降级到系统原生引擎
            if sidecar_ready {
                (
                    "rapidocr".to_string(),
                    sidecar_provider.needs_preprocessing(),
                    sidecar_assets.map(|a| a.model_id.clone()),
                )
            } else if system_ready {
                ("system".to_string(), system_provider.needs_preprocessing(), None)
            } else {
                ("none".to_string(), false, None)
            }
        }
    };

    let available_engines = vec![
        OcrEngineInfo {
            id: sidecar_provider.id().to_string(),
            label: sidecar_provider.label().to_string(),
            kind: sidecar_provider.kind().to_string(),
            installed: sidecar_ready,
            ready: sidecar_ready,
            version: sidecar_assets.map(|a| a.runtime_version.clone()),
            model_id: sidecar_assets.map(|a| a.model_id.clone()),
            needs_preprocessing: sidecar_provider.needs_preprocessing(),
            supports_word_boxes: true,
            supports_multi_language: true,
        },
        OcrEngineInfo {
            id: system_provider.id().to_string(),
            label: system_provider.label().to_string(),
            kind: system_provider.kind().to_string(),
            installed: system_ready,
            ready: system_ready,
            version: None,
            model_id: None,
            needs_preprocessing: system_provider.needs_preprocessing(),
            supports_word_boxes: true,
            supports_multi_language: true,
        },
    ];

    let hw = detect_ocr_hardware();
    let (execution_mode, execution_mode_verified) = match active_engine.as_str() {
        "rapidocr" => {
            if let Some(backend) = last_known_sidecar_backend() {
                let mode = if backend.to_ascii_lowercase().contains("directml") {
                    "directml".to_string()
                } else {
                    "cpu".to_string()
                };
                (mode, true)
            } else {
                let has_dml = sidecar_assets
                    .map(|a| runtime_has_directml_dll(&a.binary_path))
                    .unwrap_or(false);
                if hw.gpu_available && has_dml {
                    ("directml".to_string(), false)
                } else {
                    ("cpu".to_string(), false)
                }
            }
        }
        "system" => ("system".to_string(), true),
        _ => ("none".to_string(), false),
    };

    OcrCapabilities {
        active_engine,
        configured_provider: if configured.is_empty() {
            "auto".to_string()
        } else {
            configured
        },
        active_model_id,
        needs_preprocessing,
        idle_timeout_seconds: ocr_cfg.idle_timeout_seconds,
        sidecar_running: is_sidecar_running(),
        execution_mode,
        execution_mode_verified,
        gpu_available: hw.gpu_available,
        gpu_name: hw.gpu_name.clone(),
        recommended_model_id: hw.recommended_model_id.clone(),
        recommendation_reason: hw.recommendation_reason.clone(),
        available_engines,
    }
}

/// 按策略调度 OCR Provider 并执行自动降级：
/// - `provider_override`: 插件单次请求可显式指定 `"rapidocr"` | `"system"` | `"auto"`
/// - `"auto"` 模式：若 Sidecar 运行时与模型均已就绪则优先调用；若 Sidecar 异常则自动降级到系统 WinRT OCR
pub fn recognize_with_fallback(
    paths: &LukitPaths,
    ocr_cfg: &OcrConfig,
    req: &OcrRequest<'_>,
    provider_override: Option<&str>,
) -> LukitResult<OcrResult> {
    let strategy = provider_override
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(ocr_cfg.provider.as_str())
        .to_ascii_lowercase();

    let system_provider = SystemOcrProvider;
    if strategy == "system" {
        return system_provider.recognize(req);
    }

    let sidecar_provider =
        SidecarOcrProvider::from_paths(paths, &ocr_cfg.model_id, ocr_cfg.idle_timeout_seconds);

    if strategy == "rapidocr" {
        return sidecar_provider.recognize(req);
    }

    // "auto" 策略：优先 Sidecar，失败时记录日志并自动降级至系统 OCR
    if sidecar_provider.is_available() {
        match sidecar_provider.recognize(req) {
            Ok(res) => return Ok(res),
            Err(err) => {
                eprintln!("[lukit] rapidocr sidecar failed, falling back to system OCR: {err}");
                if system_provider.is_available() {
                    return system_provider.recognize(req);
                }
                return Err(err);
            }
        }
    }

    system_provider.recognize(req)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_capabilities_default_without_installed_sidecar() {
        let tmp = std::env::temp_dir().join(format!(
            "lukit-ocr-caps-test-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let paths = LukitPaths::from_root(tmp.clone());
        let cfg = OcrConfig::default();

        let caps = get_capabilities(&paths, &cfg);
        assert_eq!(caps.configured_provider, "auto");
        assert_eq!(caps.idle_timeout_seconds, 90);
        assert_eq!(caps.available_engines.len(), 2);
        assert_eq!(caps.available_engines[0].id, "rapidocr");
        assert!(!caps.available_engines[0].installed);
        assert!(!caps.available_engines[0].needs_preprocessing);
        assert_eq!(caps.available_engines[1].id, "system");
        assert!(caps.available_engines[1].needs_preprocessing);

        #[cfg(target_os = "windows")]
        {
            assert_eq!(caps.active_engine, "system");
            assert!(caps.needs_preprocessing);
        }
        #[cfg(not(target_os = "windows"))]
        {
            assert_eq!(caps.active_engine, "none");
        }

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
