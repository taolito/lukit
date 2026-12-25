use serde::Serialize;

use crate::error::{LukitError, LukitResult};
use crate::window::DisplayRect;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OcrWord {
    pub text: String,
    pub bounds: DisplayRect,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OcrLine {
    pub text: String,
    pub bounds: DisplayRect,
    pub words: Vec<OcrWord>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OcrResult {
    pub text: String,
    pub language: String,
    pub text_angle: Option<f64>,
    pub width: u32,
    pub height: u32,
    pub lines: Vec<OcrLine>,
}

/// 跨平台本地离线 OCR（Windows 原生调用 Windows.Media.Ocr.OcrEngine，返回带逐词像素坐标框的结构化结果）
pub fn recognize_rgba(
    width: u32,
    height: u32,
    rgba: &[u8],
    lang: Option<&str>,
) -> LukitResult<OcrResult> {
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

    #[cfg(target_os = "windows")]
    {
        use windows::core::HSTRING;
        use windows::Globalization::Language;
        use windows::Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap};
        use windows::Media::Ocr::OcrEngine;
        use windows::Storage::Streams::DataWriter;

        let engine = if let Some(tag) = lang.map(str::trim).filter(|s| !s.is_empty()) {
            let requested = Language::CreateLanguage(&HSTRING::from(tag)).ok();
            let by_lang = requested
                .as_ref()
                .and_then(|l| OcrEngine::TryCreateFromLanguage(l).ok());
            match by_lang {
                Some(eng) => eng,
                None => OcrEngine::TryCreateFromUserProfileLanguages().map_err(|e| {
                    LukitError::InvalidPluginAction(format!(
                        "初始化 Windows OCR 引擎失败（请确认系统已安装对应语言包）：{e}"
                    ))
                })?,
            }
        } else {
            OcrEngine::TryCreateFromUserProfileLanguages().map_err(|e| {
                LukitError::InvalidPluginAction(format!(
                    "初始化 Windows OCR 引擎失败：{e}"
                ))
            })?
        };

        let active_lang = engine
            .RecognizerLanguage()
            .and_then(|l| l.LanguageTag())
            .map(|s| s.to_string())
            .unwrap_or_else(|_| lang.unwrap_or("auto").to_string());

        let writer = DataWriter::new().map_err(|e| {
            LukitError::InvalidPluginAction(format!("创建 OCR 像素缓冲区失败：{e}"))
        })?;
        writer.WriteBytes(&rgba[..expected]).map_err(|e| {
            LukitError::InvalidPluginAction(format!("写入 OCR 像素缓冲区失败：{e}"))
        })?;
        let ibuffer = writer.DetachBuffer().map_err(|e| {
            LukitError::InvalidPluginAction(format!("分离 OCR 像素缓冲区失败：{e}"))
        })?;

        let bitmap = SoftwareBitmap::CreateCopyFromBuffer(
            &ibuffer,
            BitmapPixelFormat::Rgba8,
            width as i32,
            height as i32,
        )
        .map_err(|e| {
            LukitError::InvalidPluginAction(format!("构造 OCR SoftwareBitmap 失败：{e}"))
        })?;

        let ocr_res = engine
            .RecognizeAsync(&bitmap)
            .map_err(|e| LukitError::InvalidPluginAction(format!("启动 OCR 识别失败：{e}")))?
            .join()
            .map_err(|e| LukitError::InvalidPluginAction(format!("OCR 识别执行失败：{e}")))?;

        let full_text = ocr_res
            .Text()
            .map(|s| s.to_string())
            .unwrap_or_default();
        let text_angle = ocr_res
            .TextAngle()
            .ok()
            .and_then(|v| v.Value().ok());

        let mut lines_out = Vec::new();
        if let Ok(lines) = ocr_res.Lines() {
            let line_count = lines.Size().unwrap_or(0);
            for i in 0..line_count {
                let Ok(line) = lines.GetAt(i) else { continue };
                let line_text = line.Text().map(|s| s.to_string()).unwrap_or_default();
                let mut words_out = Vec::new();
                let mut min_x = i32::MAX;
                let mut min_y = i32::MAX;
                let mut max_x = i32::MIN;
                let mut max_y = i32::MIN;

                if let Ok(words) = line.Words() {
                    let word_count = words.Size().unwrap_or(0);
                    for j in 0..word_count {
                        let Ok(word) = words.GetAt(j) else { continue };
                        let w_text = word.Text().map(|s| s.to_string()).unwrap_or_default();
                        let rect = word.BoundingRect().unwrap_or_default();
                        let wx = rect.X.round() as i32;
                        let wy = rect.Y.round() as i32;
                        let ww = rect.Width.max(0.0).round() as u32;
                        let wh = rect.Height.max(0.0).round() as u32;
                        min_x = min_x.min(wx);
                        min_y = min_y.min(wy);
                        max_x = max_x.max(wx.saturating_add(ww as i32));
                        max_y = max_y.max(wy.saturating_add(wh as i32));
                        words_out.push(OcrWord {
                            text: w_text,
                            bounds: DisplayRect {
                                x: wx,
                                y: wy,
                                width: ww,
                                height: wh,
                            },
                        });
                    }
                }

                let line_bounds = if min_x <= max_x && min_y <= max_y {
                    DisplayRect {
                        x: min_x,
                        y: min_y,
                        width: max_x.saturating_sub(min_x) as u32,
                        height: max_y.saturating_sub(min_y) as u32,
                    }
                } else {
                    DisplayRect {
                        x: 0,
                        y: 0,
                        width: 0,
                        height: 0,
                    }
                };

                lines_out.push(OcrLine {
                    text: line_text,
                    bounds: line_bounds,
                    words: words_out,
                });
            }
        }

        return Ok(OcrResult {
            text: full_text,
            language: active_lang,
            text_angle,
            width,
            height,
            lines: lines_out,
        });
    }

    #[cfg(not(target_os = "windows"))]
    {
        let _ = (width, height, rgba, lang);
        Err(LukitError::InvalidPluginAction(
            "当前平台暂未内置原生离线 OCR 引擎（Windows 10/11 已原生支持）".into(),
        ))
    }
}
