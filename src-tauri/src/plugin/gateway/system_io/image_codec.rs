use std::io::Cursor;

use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use base64::Engine;
use serde_json::Value;

use crate::error::{LukitError, LukitResult};

/// PNG 编码压缩策略：Fast 适合实时截屏（5-10x 更快），Balanced 适合持久化存储，High 适合最小体积
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PngCompression {
    Fast,
    Balanced,
    High,
}

pub(in crate::plugin::gateway) fn parse_png_compression(payload: &Value, default: PngCompression) -> PngCompression {
    match payload
        .get("compression")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_ascii_lowercase())
        .as_deref()
    {
        Some("fast") => PngCompression::Fast,
        Some("balanced") | Some("default") => PngCompression::Balanced,
        Some("high") | Some("best") => PngCompression::High,
        _ => default,
    }
}

/// 统一图片 IPC 编码策略：允许按需仅返回 dataUrl / base64 / both，或配合 saveToBlob 使用 none 零 IPC 传输
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::plugin::gateway) enum ImageEncoding {
    DataUrl,
    Base64,
    Both,
    Frame,
    None,
}

pub(in crate::plugin::gateway) fn parse_image_encoding(payload: &Value, default: ImageEncoding) -> ImageEncoding {
    match payload
        .get("encoding")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_ascii_lowercase())
        .as_deref()
    {
        Some("dataurl") | Some("data-url") | Some("data_url") => ImageEncoding::DataUrl,
        Some("base64") => ImageEncoding::Base64,
        Some("both") => ImageEncoding::Both,
        Some("frame") => ImageEncoding::Frame,
        Some("none") => ImageEncoding::None,
        _ => default,
    }
}

pub(in crate::plugin::gateway) fn attach_encoded_image(
    obj: &mut serde_json::Map<String, Value>,
    mime: &str,
    bytes: &[u8],
    encoding: ImageEncoding,
) {
    match encoding {
        ImageEncoding::None | ImageEncoding::Frame => {}
        ImageEncoding::Base64 => {
            obj.insert("base64".into(), Value::String(BASE64_STANDARD.encode(bytes)));
        }
        ImageEncoding::DataUrl => {
            let b64 = BASE64_STANDARD.encode(bytes);
            obj.insert(
                "dataUrl".into(),
                Value::String(format!("data:{mime};base64,{b64}")),
            );
        }
        ImageEncoding::Both => {
            let b64 = BASE64_STANDARD.encode(bytes);
            obj.insert(
                "dataUrl".into(),
                Value::String(format!("data:{mime};base64,{b64}")),
            );
            obj.insert("base64".into(), Value::String(b64));
        }
    }
}

/// 将 RGBA 像素数组按指定压缩级别直接编码为 PNG 字节
pub fn rgba_to_png_bytes_with_compression(
    width: u32,
    height: u32,
    rgba: &[u8],
    compression: PngCompression,
) -> LukitResult<Vec<u8>> {
    let mut png_bytes = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut png_bytes, width, height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        match compression {
            PngCompression::Fast => {
                encoder.set_compression(png::Compression::Fast);
                encoder.set_filter(png::Filter::NoFilter);
            }
            PngCompression::Balanced => {
                encoder.set_compression(png::Compression::Balanced);
            }
            PngCompression::High => {
                encoder.set_compression(png::Compression::High);
            }
        }
        let mut writer = encoder
            .write_header()
            .map_err(|e| LukitError::Clipboard(format!("PNG 编码头失败：{e}")))?;
        writer
            .write_image_data(rgba)
            .map_err(|e| LukitError::Clipboard(format!("PNG 编码数据失败：{e}")))?;
    }
    Ok(png_bytes)
}

/// 将 RGBA 像素数组直接编码为 PNG 字节（默认 Balanced，适合剪贴板持久化存储）
pub fn rgba_to_png_bytes(width: u32, height: u32, rgba: &[u8]) -> LukitResult<Vec<u8>> {
    rgba_to_png_bytes_with_compression(width, height, rgba, PngCompression::Balanced)
}

/// 将 RGBA 像素数组编码为 PNG Base64 字符串
pub fn rgba_to_png_base64(width: u32, height: u32, rgba: &[u8]) -> LukitResult<String> {
    let png_bytes = rgba_to_png_bytes(width, height, rgba)?;
    Ok(BASE64_STANDARD.encode(&png_bytes))
}

/// 剥离可选的 data:image/png;base64, 前缀并解码 PNG 为 RGBA 像素
pub fn decode_image_base64_to_rgba(raw: &str) -> LukitResult<(u32, u32, Vec<u8>)> {
    let b64 = raw
        .trim()
        .strip_prefix("data:image/png;base64,")
        .or_else(|| raw.trim().split_once(";base64,").map(|(_, rest)| rest))
        .unwrap_or_else(|| raw.trim());
    let bytes = BASE64_STANDARD
        .decode(b64)
        .map_err(|e| LukitError::InvalidPluginAction(format!("图片 Base64 解码失败：{e}")))?;
    decode_png_bytes_to_rgba(&bytes)
}

pub fn decode_png_bytes_to_rgba(bytes: &[u8]) -> LukitResult<(u32, u32, Vec<u8>)> {
    let decoder = png::Decoder::new(Cursor::new(bytes));
    let mut reader = decoder
        .read_info()
        .map_err(|e| LukitError::InvalidPluginAction(format!("仅支持 PNG 格式图片：{e}")))?;
    let buf_size = reader
        .output_buffer_size()
        .ok_or_else(|| LukitError::InvalidPluginAction("无法计算 PNG 解码缓冲区大小".into()))?;
    let mut buf = vec![0; buf_size];
    let info = reader
        .next_frame(&mut buf)
        .map_err(|e| LukitError::InvalidPluginAction(format!("PNG 帧解码失败：{e}")))?;
    let slice = &buf[..info.buffer_size()];

    let rgba = match info.color_type {
        png::ColorType::Rgba => slice.to_vec(),
        png::ColorType::Rgb => {
            let mut out = Vec::with_capacity((info.width * info.height * 4) as usize);
            for chunk in slice.chunks_exact(3) {
                out.extend_from_slice(&[chunk[0], chunk[1], chunk[2], 255]);
            }
            out
        }
        png::ColorType::GrayscaleAlpha => {
            let mut out = Vec::with_capacity((info.width * info.height * 4) as usize);
            for chunk in slice.chunks_exact(2) {
                out.extend_from_slice(&[chunk[0], chunk[0], chunk[0], chunk[1]]);
            }
            out
        }
        png::ColorType::Grayscale => {
            let mut out = Vec::with_capacity((info.width * info.height * 4) as usize);
            for &g in slice {
                out.extend_from_slice(&[g, g, g, 255]);
            }
            out
        }
        other => {
            return Err(LukitError::InvalidPluginAction(format!(
                "暂不支持的 PNG 色彩模式：{other:?}"
            )));
        }
    };

    Ok((info.width, info.height, rgba))
}

pub(in crate::plugin::gateway) fn strip_base64_prefix(raw: &str) -> &str {
    let trimmed = raw.trim();
    if let Some((_, rest)) = trimmed.split_once(";base64,") {
        rest
    } else {
        trimmed
    }
}
