use std::sync::OnceLock;

use serde::Serialize;

/// 本机 OCR 硬件加速探测结果（进程生命周期内缓存一次，零重复开销）
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OcrHardwareProfile {
    /// 是否检测到可用的硬件 GPU（Windows 下通过 DXGI 排除软件渲染器）
    pub gpu_available: bool,
    /// 检测到的主硬件 GPU 名称（例如 "Intel(R) Arc(TM) Graphics"）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gpu_name: Option<String>,
    /// 基于硬件能力推荐的 OCR 模型 ID（有可用 GPU -> "pp-ocrv6-small"，纯 CPU -> "pp-ocrv6-tiny"）
    pub recommended_model_id: String,
    /// 面向 UI 展示的简短推荐理由
    pub recommendation_reason: String,
}

static HARDWARE_PROFILE: OnceLock<OcrHardwareProfile> = OnceLock::new();

pub fn detect_ocr_hardware() -> &'static OcrHardwareProfile {
    HARDWARE_PROFILE.get_or_init(probe_hardware_once)
}

#[cfg(target_os = "windows")]
fn probe_hardware_once() -> OcrHardwareProfile {
    match detect_windows_dxgi_gpu() {
        Some(gpu_name) => OcrHardwareProfile {
            gpu_available: true,
            gpu_name: Some(gpu_name.clone()),
            recommended_model_id: "pp-ocrv6-small".to_string(),
            recommendation_reason: format!(
                "检测到硬件 GPU（{gpu_name}），支持 DirectML 加速，推荐均衡高精度模型"
            ),
        },
        None => OcrHardwareProfile {
            gpu_available: false,
            gpu_name: None,
            recommended_model_id: "pp-ocrv6-tiny".to_string(),
            recommendation_reason:
                "未检测到可用硬件 GPU，CPU 推理推荐轻量模型以将耗时控制在 1 秒内".to_string(),
        },
    }
}

#[cfg(not(target_os = "windows"))]
fn probe_hardware_once() -> OcrHardwareProfile {
    OcrHardwareProfile {
        gpu_available: false,
        gpu_name: None,
        recommended_model_id: "pp-ocrv6-tiny".to_string(),
        recommendation_reason: "当前平台使用 CPU 推理，推荐轻量模型以获得更快识别速度".to_string(),
    }
}

#[cfg(target_os = "windows")]
fn detect_windows_dxgi_gpu() -> Option<String> {
    use windows::Win32::Graphics::Dxgi::{
        CreateDXGIFactory1, IDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE,
    };

    let factory: IDXGIFactory1 = unsafe { CreateDXGIFactory1().ok()? };
    let mut best_name: Option<String> = None;
    let mut best_score: u128 = 0;

    let mut index = 0u32;
    while let Ok(adapter) = unsafe { factory.EnumAdapters1(index) } {
        index += 1;
        let Ok(desc) = (unsafe { adapter.GetDesc1() }) else {
            continue;
        };
        // 排除 Microsoft Basic Render Driver / WARP 软件渲染器
        if (desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32) != 0 {
            continue;
        }

        let name = utf16_z_to_string(&desc.Description);
        if name.is_empty() {
            continue;
        }

        // 优先展示独立显卡（DedicatedVideoMemory 更大），无独显时核显（含 SharedSystemMemory）同样有效
        let score = (desc.DedicatedVideoMemory as u128)
            .saturating_mul(16)
            .saturating_add(desc.SharedSystemMemory as u128)
            .max(1);
        if score > best_score {
            best_score = score;
            best_name = Some(name);
        }
    }

    best_name
}

#[cfg(target_os = "windows")]
fn utf16_z_to_string(buf: &[u16]) -> String {
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..len]).trim().to_string()
}
