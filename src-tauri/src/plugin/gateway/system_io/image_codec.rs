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

/// 帧内相对像素坐标裁剪区域（供 clipboard.writeImage / dialog.saveFile / fs.writeAuthorizedFile / ocr.recognize 等统一零拷贝复用）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::plugin::gateway) struct FrameCropRegion {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

pub(in crate::plugin::gateway) fn parse_frame_crop_region(
    payload: &Value,
) -> LukitResult<Option<FrameCropRegion>> {
    let Some(reg) = payload.get("region") else {
        return Ok(None);
    };
    if reg.is_null() {
        return Ok(None);
    }
    let Some(obj) = reg.as_object() else {
        return Err(LukitError::InvalidPluginAction(
            "region 必须为包含 x/y/width/height 的对象".into(),
        ));
    };
    let raw_x = obj
        .get("x")
        .and_then(|v| v.as_f64())
        .ok_or_else(|| LukitError::InvalidPluginAction("region 缺少数值参数 x".into()))?;
    let raw_y = obj
        .get("y")
        .and_then(|v| v.as_f64())
        .ok_or_else(|| LukitError::InvalidPluginAction("region 缺少数值参数 y".into()))?;
    let raw_w = obj
        .get("width")
        .and_then(|v| v.as_f64())
        .ok_or_else(|| LukitError::InvalidPluginAction("region 缺少数值参数 width".into()))?;
    let raw_h = obj
        .get("height")
        .and_then(|v| v.as_f64())
        .ok_or_else(|| LukitError::InvalidPluginAction("region 缺少数值参数 height".into()))?;

    if !raw_x.is_finite() || !raw_y.is_finite() || !raw_w.is_finite() || !raw_h.is_finite() {
        return Err(LukitError::InvalidPluginAction("region 坐标参数必须为有限数值".into()));
    }
    let width = raw_w.round().max(0.0) as u32;
    let height = raw_h.round().max(0.0) as u32;
    if width == 0 || height == 0 {
        return Err(LukitError::InvalidPluginAction("region 的 width 和 height 必须大于 0".into()));
    }
    let x = raw_x.round().max(0.0) as u32;
    let y = raw_y.round().max(0.0) as u32;
    Ok(Some(FrameCropRegion { x, y, width, height }))
}

/// 统一读取插件内存截屏帧并按需在 Rust 侧直接裁剪为 RGBA 像素（借用 Arc 零全帧克隆）
pub(in crate::plugin::gateway) fn resolve_frame_rgba(
    plugin_id: &str,
    frame_id: &str,
    region: Option<FrameCropRegion>,
) -> LukitResult<(u32, u32, Vec<u8>)> {
    let frame = crate::plugin::capture_frames::get_capture_frame(plugin_id, frame_id)
        .ok_or_else(|| {
            LukitError::InvalidPluginAction(format!("未找到或已过期的截屏帧：{frame_id}"))
        })?;
    if frame.format == "raw_rgba" {
        if let Some(r) = region {
            crate::plugin::capture_frames::crop_rgba_bytes(
                frame.width,
                frame.height,
                &frame.bytes,
                r.x,
                r.y,
                r.width,
                r.height,
            )
            .map_err(LukitError::InvalidPluginAction)
        } else {
            Ok((frame.width, frame.height, (*frame.bytes).clone()))
        }
    } else {
        let (src_w, src_h, src_rgba) = decode_png_bytes_to_rgba(&frame.bytes)?;
        if let Some(r) = region {
            crate::plugin::capture_frames::crop_rgba_bytes(
                src_w, src_h, &src_rgba, r.x, r.y, r.width, r.height,
            )
            .map_err(LukitError::InvalidPluginAction)
        } else {
            Ok((src_w, src_h, src_rgba))
        }
    }
}

/// 统一读取插件内存截屏帧并按需裁剪 + 编码为 PNG 字节（无裁剪且原帧已是 PNG 时直接复用）
pub(in crate::plugin::gateway) fn resolve_frame_png_bytes(
    plugin_id: &str,
    frame_id: &str,
    region: Option<FrameCropRegion>,
    compression: PngCompression,
) -> LukitResult<Vec<u8>> {
    let frame = crate::plugin::capture_frames::get_capture_frame(plugin_id, frame_id)
        .ok_or_else(|| {
            LukitError::InvalidPluginAction(format!("未找到或已过期的截屏帧：{frame_id}"))
        })?;
    if frame.format != "raw_rgba" && region.is_none() {
        return Ok((*frame.bytes).clone());
    }
    if frame.format == "raw_rgba" {
        if let Some(r) = region {
            let (cw, ch, cropped) = crate::plugin::capture_frames::crop_rgba_bytes(
                frame.width,
                frame.height,
                &frame.bytes,
                r.x,
                r.y,
                r.width,
                r.height,
            )
            .map_err(LukitError::InvalidPluginAction)?;
            rgba_to_png_bytes_with_compression(cw, ch, &cropped, compression)
        } else {
            rgba_to_png_bytes_with_compression(
                frame.width,
                frame.height,
                &frame.bytes,
                compression,
            )
        }
    } else {
        let (src_w, src_h, src_rgba) = decode_png_bytes_to_rgba(&frame.bytes)?;
        let r = region.expect("checked above");
        let (cw, ch, cropped) = crate::plugin::capture_frames::crop_rgba_bytes(
            src_w, src_h, &src_rgba, r.x, r.y, r.width, r.height,
        )
        .map_err(LukitError::InvalidPluginAction)?;
        rgba_to_png_bytes_with_compression(cw, ch, &cropped, compression)
    }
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
    let est_cap = ((width as usize)
        .saturating_mul(height as usize)
        / 3)
        .clamp(4096, 16 * 1024 * 1024);
    let mut png_bytes = Vec::with_capacity(est_cap);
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

const MAX_DECODE_IMAGE_DIM: u32 = 16_384;
const MAX_DECODE_RGBA_BYTES: usize = 256 * 1024 * 1024;

fn validate_decoded_image_dimensions(width: u32, height: u32) -> LukitResult<()> {
    if width == 0 || height == 0 {
        return Err(LukitError::InvalidPluginAction("图片尺寸必须大于 0".into()));
    }
    if width > MAX_DECODE_IMAGE_DIM || height > MAX_DECODE_IMAGE_DIM {
        return Err(LukitError::InvalidPluginAction(format!(
            "图片尺寸超出安全上限（最大 {MAX_DECODE_IMAGE_DIM}x{MAX_DECODE_IMAGE_DIM}，当前 {width}x{height}）"
        )));
    }
    let rgba_bytes = (width as usize)
        .checked_mul(height as usize)
        .and_then(|p| p.checked_mul(4))
        .ok_or_else(|| LukitError::InvalidPluginAction("图片像素字节数溢出".into()))?;
    if rgba_bytes > MAX_DECODE_RGBA_BYTES {
        return Err(LukitError::InvalidPluginAction(format!(
            "图片解码后内存超出安全上限（{} MiB）",
            MAX_DECODE_RGBA_BYTES / (1024 * 1024)
        )));
    }
    Ok(())
}

pub fn decode_png_bytes_to_rgba(bytes: &[u8]) -> LukitResult<(u32, u32, Vec<u8>)> {
    let decoder = png::Decoder::new(Cursor::new(bytes));
    let mut reader = decoder
        .read_info()
        .map_err(|e| LukitError::InvalidPluginAction(format!("仅支持 PNG 格式图片：{e}")))?;
    let header_info = reader.info();
    validate_decoded_image_dimensions(header_info.width, header_info.height)?;
    let buf_size = reader
        .output_buffer_size()
        .ok_or_else(|| LukitError::InvalidPluginAction("无法计算 PNG 解码缓冲区大小".into()))?;
    if buf_size > MAX_DECODE_RGBA_BYTES {
        return Err(LukitError::InvalidPluginAction(format!(
            "PNG 解码缓冲区超出安全上限（{} MiB）",
            MAX_DECODE_RGBA_BYTES / (1024 * 1024)
        )));
    }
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


const MAX_IMAGE_FILE_BYTES: u64 = 64 * 1024 * 1024;

/// 跨平台读取图片文件并解码为 RGBA8（带文件体积上限保护；Windows 优先使用 WIC，其他平台回退 PNG）
pub fn decode_image_file_to_rgba(path: &std::path::Path) -> LukitResult<(u32, u32, Vec<u8>)> {
    use std::io::Read;
    let meta = std::fs::metadata(path)
        .map_err(|e| LukitError::InvalidPluginAction(format!("读取图片文件信息失败：{e}")))?;
    if meta.len() > MAX_IMAGE_FILE_BYTES {
        return Err(LukitError::InvalidPluginAction(format!(
            "图片文件超出安全上限（最大 {} MiB）",
            MAX_IMAGE_FILE_BYTES / (1024 * 1024)
        )));
    }
    let file = std::fs::File::open(path)
        .map_err(|e| LukitError::InvalidPluginAction(format!("打开图片文件失败：{e}")))?;
    let mut bytes = Vec::with_capacity(meta.len().min(8 * 1024 * 1024) as usize);
    file.take(MAX_IMAGE_FILE_BYTES.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|e| LukitError::InvalidPluginAction(format!("读取图片文件失败：{e}")))?;
    if bytes.len() as u64 > MAX_IMAGE_FILE_BYTES {
        return Err(LukitError::InvalidPluginAction(format!(
            "图片文件超出安全上限（最大 {} MiB）",
            MAX_IMAGE_FILE_BYTES / (1024 * 1024)
        )));
    }
    decode_image_bytes_to_rgba(&bytes)
}

pub fn decode_image_bytes_to_rgba(bytes: &[u8]) -> LukitResult<(u32, u32, Vec<u8>)> {
    #[cfg(target_os = "windows")]
    {
        if let Ok(res) = decode_image_bytes_wic_to_rgba(bytes) {
            return Ok(res);
        }
    }
    decode_png_bytes_to_rgba(bytes)
}

#[cfg(target_os = "windows")]
fn decode_image_bytes_wic_to_rgba(bytes: &[u8]) -> LukitResult<(u32, u32, Vec<u8>)> {
    use windows::Graphics::Imaging::{
        BitmapAlphaMode, BitmapDecoder, BitmapPixelFormat, ColorManagementMode,
        ExifOrientationMode,
    };
    use windows::Storage::Streams::{DataWriter, InMemoryRandomAccessStream};

    let stream = InMemoryRandomAccessStream::new()
        .map_err(|e| LukitError::InvalidPluginAction(format!("创建内存流失败：{e}")))?;
    let writer = DataWriter::CreateDataWriter(&stream)
        .map_err(|e| LukitError::InvalidPluginAction(format!("创建 DataWriter 失败：{e}")))?;
    writer
        .WriteBytes(bytes)
        .map_err(|e| LukitError::InvalidPluginAction(format!("写入图片字节失败：{e}")))?;
    writer
        .StoreAsync()
        .and_then(|op| op.join())
        .map_err(|e| LukitError::InvalidPluginAction(format!("提交图片字节失败：{e}")))?;
    writer
        .FlushAsync()
        .and_then(|op| op.join())
        .map_err(|e| LukitError::InvalidPluginAction(format!("刷新图片流失败：{e}")))?;
    let _ = writer.DetachStream();
    stream
        .Seek(0)
        .map_err(|e| LukitError::InvalidPluginAction(format!("重置流游标失败：{e}")))?;

    let decoder = BitmapDecoder::CreateAsync(&stream)
        .and_then(|op| op.join())
        .map_err(|e| LukitError::InvalidPluginAction(format!("WIC 解码器初始化失败：{e}")))?;
    let width = decoder
        .OrientedPixelWidth()
        .map_err(|e| LukitError::InvalidPluginAction(format!("获取图片宽度失败：{e}")))?;
    let height = decoder
        .OrientedPixelHeight()
        .map_err(|e| LukitError::InvalidPluginAction(format!("获取图片高度失败：{e}")))?;
    validate_decoded_image_dimensions(width, height)?;
    let pixel_data = decoder
        .GetPixelDataTransformedAsync(
            BitmapPixelFormat::Rgba8,
            BitmapAlphaMode::Straight,
            &windows::Graphics::Imaging::BitmapTransform::new()
                .map_err(|e| LukitError::InvalidPluginAction(format!("创建 Transform 失败：{e}")))?,
            ExifOrientationMode::RespectExifOrientation,
            ColorManagementMode::ColorManageToSRgb,
        )
        .and_then(|op| op.join())
        .map_err(|e| LukitError::InvalidPluginAction(format!("WIC 提取像素失败：{e}")))?;
    let rgba = pixel_data
        .DetachPixelData()
        .map_err(|e| LukitError::InvalidPluginAction(format!("读取像素数组失败：{e}")))?;
    Ok((width, height, rgba.to_vec()))
}

/// 纯 Rust 像素级裁剪、旋转（90° 步进）与水平/垂直翻转
pub fn transform_rgba(
    width: u32,
    height: u32,
    rgba: &[u8],
    rotate_deg: i32,
    flip_h: bool,
    flip_v: bool,
    crop: Option<(u32, u32, u32, u32)>,
) -> (u32, u32, Vec<u8>) {
    let (mut cw, mut ch, mut buf) = if let Some((cx, cy, rw, rh)) = crop {
        let sx = cx.min(width.saturating_sub(1));
        let sy = cy.min(height.saturating_sub(1));
        let ew = rw.min(width.saturating_sub(sx)).max(1);
        let eh = rh.min(height.saturating_sub(sy)).max(1);
        let mut out = vec![0u8; (ew as usize) * (eh as usize) * 4];
        for y in 0..eh {
            let src_start = (((sy + y) as usize) * (width as usize) + (sx as usize)) * 4;
            let dst_start = (y as usize) * (ew as usize) * 4;
            let row_len = (ew as usize) * 4;
            if src_start + row_len <= rgba.len() {
                out[dst_start..dst_start + row_len]
                    .copy_from_slice(&rgba[src_start..src_start + row_len]);
            }
        }
        (ew, eh, out)
    } else {
        (width, height, rgba.to_vec())
    };

    if flip_h {
        let mut next = vec![0u8; buf.len()];
        for y in 0..ch as usize {
            for x in 0..cw as usize {
                let si = (y * cw as usize + x) * 4;
                let di = (y * cw as usize + (cw as usize - 1 - x)) * 4;
                next[di..di + 4].copy_from_slice(&buf[si..si + 4]);
            }
        }
        buf = next;
    }

    if flip_v {
        let row_len = cw as usize * 4;
        let mut next = vec![0u8; buf.len()];
        for y in 0..ch as usize {
            let si = y * row_len;
            let di = (ch as usize - 1 - y) * row_len;
            next[di..di + row_len].copy_from_slice(&buf[si..si + row_len]);
        }
        buf = next;
    }

    let steps = ((rotate_deg.rem_euclid(360)) + 45) / 90 % 4;
    for _ in 0..steps {
        let nw = ch;
        let nh = cw;
        let mut next = vec![0u8; buf.len()];
        for y in 0..ch as usize {
            for x in 0..cw as usize {
                let si = (y * cw as usize + x) * 4;
                let nx = ch as usize - 1 - y;
                let ny = x;
                let di = (ny * nw as usize + nx) * 4;
                next[di..di + 4].copy_from_slice(&buf[si..si + 4]);
            }
        }
        cw = nw;
        ch = nh;
        buf = next;
    }

    (cw, ch, buf)
}

/// 编码 RGBA8 为目标图片格式（跨平台支持 PNG；Windows 额外通过 WIC 支持 JPEG/BMP/GIF/TIFF）
pub fn encode_rgba_to_format(
    width: u32,
    height: u32,
    rgba: &[u8],
    format: &str,
    quality: f32,
) -> LukitResult<Vec<u8>> {
    let norm = format.trim().trim_start_matches('.').to_ascii_lowercase();
    if norm == "png" {
        return rgba_to_png_bytes(width, height, rgba);
    }
    #[cfg(target_os = "windows")]
    {
        return encode_rgba_wic(width, height, rgba, &norm, quality);
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = quality;
        Err(LukitError::InvalidPluginAction(format!(
            "当前平台暂不支持编码导出为 {norm} 格式（仅支持 png）"
        )))
    }
}

#[cfg(target_os = "windows")]
fn encode_rgba_wic(
    width: u32,
    height: u32,
    rgba: &[u8],
    format: &str,
    quality: f32,
) -> LukitResult<Vec<u8>> {
    use windows::Graphics::Imaging::{BitmapAlphaMode, BitmapEncoder, BitmapPixelFormat};
    use windows::Storage::Streams::{DataReader, InMemoryRandomAccessStream};

    let encoder_id = match format {
        "jpg" | "jpeg" => BitmapEncoder::JpegEncoderId(),
        "bmp" => BitmapEncoder::BmpEncoderId(),
        "gif" => BitmapEncoder::GifEncoderId(),
        "tif" | "tiff" => BitmapEncoder::TiffEncoderId(),
        _ => BitmapEncoder::PngEncoderId(),
    }
    .map_err(|e| LukitError::InvalidPluginAction(format!("获取 WIC 编码器失败：{e}")))?;

    let stream = InMemoryRandomAccessStream::new()
        .map_err(|e| LukitError::InvalidPluginAction(format!("创建输出流失败：{e}")))?;
    let encoder = if matches!(format, "jpg" | "jpeg") {
        let props = windows::Graphics::Imaging::BitmapPropertySet::new()
            .map_err(|e| LukitError::InvalidPluginAction(format!("创建属性集失败：{e}")))?;
        let boxed = windows::Foundation::PropertyValue::CreateSingle(quality.clamp(0.1, 1.0))
            .map_err(|e| LukitError::InvalidPluginAction(format!("创建质量参数失败：{e}")))?;
        let val = windows::Graphics::Imaging::BitmapTypedValue::Create(
            &boxed,
            windows::Foundation::PropertyType::Single,
        )
        .map_err(|e| LukitError::InvalidPluginAction(format!("设置质量参数失败：{e}")))?;
        let _ = props.Insert(&windows_core::HSTRING::from("ImageQuality"), &val);
        BitmapEncoder::CreateWithEncodingOptionsAsync(encoder_id, &stream, &props)
    } else {
        BitmapEncoder::CreateAsync(encoder_id, &stream)
    }
    .and_then(|op| op.join())
    .map_err(|e| LukitError::InvalidPluginAction(format!("初始化 WIC 编码器失败：{e}")))?;

    encoder.SetPixelData(
        BitmapPixelFormat::Rgba8,
        BitmapAlphaMode::Straight,
        width,
        height,
        96.0,
        96.0,
        rgba,
    )
    .map_err(|e| LukitError::InvalidPluginAction(format!("写入编码像素失败：{e}")))?;
    encoder
        .FlushAsync()
        .and_then(|op| op.join())
        .map_err(|e| LukitError::InvalidPluginAction(format!("完成图片编码失败：{e}")))?;

    let size = stream
        .Size()
        .map_err(|e| LukitError::InvalidPluginAction(format!("获取输出大小失败：{e}")))?
        as usize;
    stream
        .Seek(0)
        .map_err(|e| LukitError::InvalidPluginAction(format!("重置输出流失败：{e}")))?;
    let reader = DataReader::CreateDataReader(&stream)
        .map_err(|e| LukitError::InvalidPluginAction(format!("创建 DataReader 失败：{e}")))?;
    reader
        .LoadAsync(size as u32)
        .and_then(|op| op.join())
        .map_err(|e| LukitError::InvalidPluginAction(format!("读取输出字节失败：{e}")))?;
    let mut out = vec![0u8; size];
    reader
        .ReadBytes(&mut out)
        .map_err(|e| LukitError::InvalidPluginAction(format!("拷贝输出字节失败：{e}")))?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn resolve_frame_rgba_and_png_with_region_crop() {
        let mut src = vec![0u8; 4 * 4 * 4];
        for y in 0..4u32 {
            for x in 0..4u32 {
                let idx = ((y * 4 + x) * 4) as usize;
                src[idx] = (x * 40) as u8;
                src[idx + 1] = (y * 50) as u8;
                src[idx + 2] = 123;
                src[idx + 3] = 255;
            }
        }
        let (fid, _) = crate::plugin::capture_frames::put_capture_frame(
            "test-crop-plugin",
            4,
            4,
            "application/octet-stream",
            "raw_rgba",
            src,
        );
        let reg = parse_frame_crop_region(&json!({
            "region": { "x": 1, "y": 2, "width": 2, "height": 2 }
        }))
        .unwrap();
        assert_eq!(reg, Some(FrameCropRegion { x: 1, y: 2, width: 2, height: 2 }));

        let (rw, rh, rgba) = resolve_frame_rgba("test-crop-plugin", &fid, reg).unwrap();
        assert_eq!((rw, rh), (2, 2));
        assert_eq!(&rgba[0..4], &[40, 100, 123, 255]);

        let png_bytes =
            resolve_frame_png_bytes("test-crop-plugin", &fid, reg, PngCompression::Fast).unwrap();
        let (pw, ph, decoded) = decode_png_bytes_to_rgba(&png_bytes).unwrap();
        assert_eq!((pw, ph), (2, 2));
        assert_eq!(decoded, rgba);

        let _ = crate::plugin::capture_frames::release_capture_frame("test-crop-plugin", Some(&fid));
    }

    #[test]
    fn decode_png_rejects_oversized_dimensions_before_alloc() {
        assert!(validate_decoded_image_dimensions(0, 10).is_err());
        assert!(validate_decoded_image_dimensions(20_000, 10).is_err());
        assert!(validate_decoded_image_dimensions(10_000, 10_000).is_err());
        assert!(validate_decoded_image_dimensions(3840, 2160).is_ok());

        // 构造仅含 PNG 签名 + 65535x65535 IHDR 的畸形头（无像素数据），验证在分配巨量缓冲区前即拒绝
        let mut ihdr = Vec::new();
        ihdr.extend_from_slice(&65535u32.to_be_bytes());
        ihdr.extend_from_slice(&65535u32.to_be_bytes());
        ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
        let mut crafted = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
        crafted.extend_from_slice(&(ihdr.len() as u32).to_be_bytes());
        crafted.extend_from_slice(b"IHDR");
        crafted.extend_from_slice(&ihdr);
        // CRC32 for b"IHDR" + ihdr
        let mut crc: u32 = 0xFFFF_FFFF;
        for &b in b"IHDR".iter().chain(ihdr.iter()) {
            crc ^= b as u32;
            for _ in 0..8 {
                let mask = (crc & 1).wrapping_neg();
                crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
            }
        }
        crafted.extend_from_slice(&(!crc).to_be_bytes());
        assert!(decode_png_bytes_to_rgba(&crafted).is_err());
    }
}
