use std::fs::{self, File};
use std::io::Read;
use std::path::Path;
use std::time::UNIX_EPOCH;

use serde_json::{json, Value};

use crate::error::{LukitError, LukitResult};
use crate::plugin::gateway::attachment::infer_mime_from_ext;

/// 通用媒体内容 Provider 抽象，便于后续按 MIME 扩展 PDF 首页缩略图、视频抽帧等能力
pub trait MediaProvider: Send + Sync {
    fn supports_ext(&self, ext: &str) -> bool;
    fn extract_metadata(&self, path: &Path) -> LukitResult<Value>;
}

pub struct ImageMediaProvider;


static IMAGE_PROVIDER: ImageMediaProvider = ImageMediaProvider;

/// 按文件扩展名查找对应的内容 Provider（后续扩展 PDF / 视频 / 音频 Provider 时仅需在此注册）
pub fn provider_for_ext(ext: &str) -> Option<&'static dyn MediaProvider> {
    let norm = ext.trim().trim_start_matches('.').to_ascii_lowercase();
    if IMAGE_PROVIDER.supports_ext(&norm) {
        return Some(&IMAGE_PROVIDER);
    }
    None
}

impl MediaProvider for ImageMediaProvider {
    fn supports_ext(&self, ext: &str) -> bool {
        matches!(
            ext,
            "png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp" | "ico" | "svg"
                | "avif" | "heic" | "heif" | "tif" | "tiff"
                | "dng" | "cr2" | "nef" | "arw" | "raf" | "orf" | "rw2"
        )
    }

    fn extract_metadata(&self, path: &Path) -> LukitResult<Value> {
        extract_image_metadata(path)
    }
}

pub(super) fn downsample_rgba_fit(w: u32, h: u32, rgba: &[u8], max_w: u32, max_h: u32) -> (u32, u32, Vec<u8>) {
    if w == 0 || h == 0 || (w <= max_w && h <= max_h) {
        return (w, h, rgba.to_vec());
    }
    let scale = (max_w as f64 / w as f64).min(max_h as f64 / h as f64);
    let nw = ((w as f64 * scale).round() as u32).max(1);
    let nh = ((h as f64 * scale).round() as u32).max(1);
    let mut out = vec![0u8; (nw as usize) * (nh as usize) * 4];
    for y in 0..nh {
        let sy = ((y as f64 + 0.5) / scale).floor().clamp(0.0, (h - 1) as f64) as usize;
        for x in 0..nw {
            let sx = ((x as f64 + 0.5) / scale).floor().clamp(0.0, (w - 1) as f64) as usize;
            let si = (sy * (w as usize) + sx) * 4;
            let di = ((y as usize) * (nw as usize) + (x as usize)) * 4;
            if si + 4 <= rgba.len() {
                out[di..di + 4].copy_from_slice(&rgba[si..si + 4]);
            }
        }
    }
    (nw, nh, out)
}

/// 与 Windows 资源管理器一致的自然序比较（如 `img2.png < img10.png`）

pub fn extract_image_metadata(path: &Path) -> LukitResult<Value> {
    let meta = fs::metadata(path)
        .map_err(|e| LukitError::InvalidPluginAction(format!("读取文件信息失败：{e}")))?;
    let file_size = meta.len();
    let modified_at_ms = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    let created_at_ms = meta
        .created()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let mime = infer_mime_from_ext(&ext);

    let mut file = File::open(path)?;
    let mut head = vec![0u8; file_size.min(256 * 1024) as usize];
    let n = file.read(&mut head)?;
    head.truncate(n);

    let mut width: Option<u32> = None;
    let mut height: Option<u32> = None;
    let mut format = ext.to_uppercase();
    let mut bit_depth: Option<u8> = None;
    let mut color_type: Option<String> = None;
    let mut exif = serde_json::Map::new();

    if head.starts_with(b"\x89PNG\r\n\x1a\n") && head.len() >= 26 {
        format = "PNG".to_string();
        width = Some(u32::from_be_bytes([head[16], head[17], head[18], head[19]]));
        height = Some(u32::from_be_bytes([head[20], head[21], head[22], head[23]]));
        bit_depth = Some(head[24]);
        color_type = Some(
            match head[25] {
                0 => "Grayscale",
                2 => "RGB",
                3 => "Indexed",
                4 => "GrayscaleAlpha",
                6 => "RGBA",
                _ => "Unknown",
            }
            .to_string(),
        );
    } else if head.starts_with(b"\xFF\xD8\xFF") {
        format = "JPEG".to_string();
        let (dims, parsed_exif) = parse_jpeg_info(&head);
        if let Some((w, h)) = dims {
            width = Some(w);
            height = Some(h);
        }
        exif = parsed_exif;
    } else if (head.starts_with(b"GIF87a") || head.starts_with(b"GIF89a")) && head.len() >= 10 {
        format = "GIF".to_string();
        width = Some(u16::from_le_bytes([head[6], head[7]]) as u32);
        height = Some(u16::from_le_bytes([head[8], head[9]]) as u32);
    } else if head.starts_with(b"BM") && head.len() >= 26 {
        format = "BMP".to_string();
        width = Some(i32::from_le_bytes([head[18], head[19], head[20], head[21]]).unsigned_abs());
        height = Some(i32::from_le_bytes([head[22], head[23], head[24], head[25]]).unsigned_abs());
    } else if head.len() >= 30 && &head[0..4] == b"RIFF" && &head[8..12] == b"WEBP" {
        format = "WEBP".to_string();
        if let Some((w, h)) = parse_webp_dimensions(&head) {
            width = Some(w);
            height = Some(h);
        }
    } else if head.len() >= 22 && head[0..4] == [0x00, 0x00, 0x01, 0x00] {
        format = "ICO".to_string();
        let count = u16::from_le_bytes([head[4], head[5]]) as usize;
        let mut best_w = 0u32;
        let mut best_h = 0u32;
        let mut best_bpp = 0u16;
        for i in 0..count {
            let off = 6 + i * 16;
            if off + 16 > head.len() {
                break;
            }
            let w = if head[off] == 0 { 256 } else { head[off] as u32 };
            let h = if head[off + 1] == 0 { 256 } else { head[off + 1] as u32 };
            let bpp = u16::from_le_bytes([head[off + 6], head[off + 7]]);
            if w * h >= best_w * best_h {
                best_w = w;
                best_h = h;
                best_bpp = bpp;
            }
        }
        if best_w > 0 && best_h > 0 {
            width = Some(best_w);
            height = Some(best_h);
        }
        if best_bpp > 0 && best_bpp <= 64 {
            bit_depth = Some(best_bpp as u8);
        }
    } else if head.len() >= 8
        && ((&head[0..4] == b"II*\0") || (&head[0..4] == b"MM\0*"))
    {
        format = "TIFF".to_string();
        parse_tiff_exif(&head, &mut exif);
        if let (Some(w), Some(h)) = (
            exif.get("width").and_then(|v| v.as_u64()),
            exif.get("height").and_then(|v| v.as_u64()),
        ) {
            width = Some(w as u32);
            height = Some(h as u32);
        }
    } else if head.len() >= 12 && &head[4..8] == b"ftyp" {
        let brand = &head[8..12];
        if matches!(brand, b"heic" | b"heix" | b"hevc" | b"hevx" | b"mif1" | b"msf1") {
            format = "HEIC".to_string();
        } else if matches!(brand, b"avif" | b"avis") {
            format = "AVIF".to_string();
        }
        if let Some((w, h)) = parse_isobmff_ispe_dimensions(&head) {
            width = Some(w);
            height = Some(h);
        }
    } else if ext == "svg" {
        format = "SVG".to_string();
        if let Some((w, h)) = parse_svg_dimensions(&head) {
            width = Some(w);
            height = Some(h);
        }
    }

    let orientation = exif
        .get("orientation")
        .and_then(|v| v.as_u64())
        .unwrap_or(1);

    Ok(json!({
        "path": crate::plugin::gateway::strip_windows_verbatim_prefix(path),
        "name": path.file_name().and_then(|n| n.to_str()).unwrap_or(""),
        "format": format,
        "ext": ext,
        "mime": mime,
        "fileSize": file_size,
        "width": width,
        "height": height,
        "bitDepth": bit_depth,
        "colorType": color_type,
        "orientation": orientation,
        "modifiedAtMs": modified_at_ms,
        "createdAtMs": created_at_ms,
        "exif": Value::Object(exif),
    }))
}

fn parse_webp_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    if bytes.len() < 30 {
        return None;
    }
    match &bytes[12..16] {
        b"VP8X" => {
            let w = 1 + u32::from_le_bytes([bytes[24], bytes[25], bytes[26], 0]);
            let h = 1 + u32::from_le_bytes([bytes[27], bytes[28], bytes[29], 0]);
            Some((w, h))
        }
        b"VP8 " => {
            let w = (u16::from_le_bytes([bytes[26], bytes[27]]) & 0x3FFF) as u32;
            let h = (u16::from_le_bytes([bytes[28], bytes[29]]) & 0x3FFF) as u32;
            Some((w, h))
        }
        b"VP8L" => {
            let b0 = bytes[21] as u32;
            let b1 = bytes[22] as u32;
            let b2 = bytes[23] as u32;
            let b3 = bytes[24] as u32;
            let w = 1 + (b0 | ((b1 & 0x3F) << 8));
            let h = 1 + (((b1 & 0xC0) >> 6) | (b2 << 2) | ((b3 & 0x0F) << 10));
            Some((w, h))
        }
        _ => None,
    }
}

fn parse_jpeg_info(bytes: &[u8]) -> (Option<(u32, u32)>, serde_json::Map<String, Value>) {
    let mut dims = None;
    let mut exif = serde_json::Map::new();
    let mut i = 2usize;
    while i + 4 <= bytes.len() {
        if bytes[i] != 0xFF {
            i += 1;
            continue;
        }
        while i < bytes.len() && bytes[i] == 0xFF {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        let marker = bytes[i];
        i += 1;
        if marker == 0xD9 || marker == 0xDA {
            break;
        }
        if marker == 0x01 || (0xD0..=0xD8).contains(&marker) {
            continue;
        }
        if i + 2 > bytes.len() {
            break;
        }
        let seg_len = u16::from_be_bytes([bytes[i], bytes[i + 1]]) as usize;
        if seg_len < 2 || i + seg_len > bytes.len() {
            break;
        }
        let seg = &bytes[i + 2..i + seg_len];
        // SOF0 / SOF1 / SOF2
        if matches!(marker, 0xC0 | 0xC1 | 0xC2) && seg.len() >= 5 && dims.is_none() {
            let h = u16::from_be_bytes([seg[1], seg[2]]) as u32;
            let w = u16::from_be_bytes([seg[3], seg[4]]) as u32;
            dims = Some((w, h));
        } else if marker == 0xE1 && seg.len() > 14 && &seg[0..6] == b"Exif\0\0" {
            parse_tiff_exif(&seg[6..], &mut exif);
        }
        i += seg_len;
    }
    (dims, exif)
}

fn read_u16_e(data: &[u8], off: usize, le: bool) -> Option<u16> {
    let b = data.get(off..off + 2)?;
    Some(if le {
        u16::from_le_bytes([b[0], b[1]])
    } else {
        u16::from_be_bytes([b[0], b[1]])
    })
}

fn read_u32_e(data: &[u8], off: usize, le: bool) -> Option<u32> {
    let b = data.get(off..off + 4)?;
    Some(if le {
        u32::from_le_bytes([b[0], b[1], b[2], b[3]])
    } else {
        u32::from_be_bytes([b[0], b[1], b[2], b[3]])
    })
}

fn read_ascii_tag(data: &[u8], off: usize, count: usize) -> Option<String> {
    let end = off.checked_add(count)?;
    let slice = data.get(off..end)?;
    let trimmed = slice.split(|&b| b == 0).next().unwrap_or(&[]);
    let s = String::from_utf8_lossy(trimmed).trim().to_string();
    if s.is_empty() { None } else { Some(s) }
}

fn parse_tiff_exif(tiff: &[u8], out: &mut serde_json::Map<String, Value>) {
    if tiff.len() < 8 {
        return;
    }
    let le = match &tiff[0..2] {
        b"II" => true,
        b"MM" => false,
        _ => return,
    };
    let Some(ifd0_off) = read_u32_e(tiff, 4, le).map(|v| v as usize) else {
        return;
    };
    let mut exif_ifd_off = None;
    parse_ifd(tiff, ifd0_off, le, out, &mut exif_ifd_off);
    if let Some(sub_off) = exif_ifd_off {
        let mut dummy = None;
        parse_ifd(tiff, sub_off, le, out, &mut dummy);
    }
}

fn parse_ifd(
    tiff: &[u8],
    ifd_off: usize,
    le: bool,
    out: &mut serde_json::Map<String, Value>,
    exif_ifd_off: &mut Option<usize>,
) {
    let Some(entry_count) = read_u16_e(tiff, ifd_off, le).map(|v| v as usize) else {
        return;
    };
    for i in 0..entry_count.min(128) {
        let off = ifd_off + 2 + i * 12;
        if off + 12 > tiff.len() {
            break;
        }
        let tag = read_u16_e(tiff, off, le).unwrap_or(0);
        let ty = read_u16_e(tiff, off + 2, le).unwrap_or(0);
        let count = read_u32_e(tiff, off + 4, le).unwrap_or(0) as usize;
        let val_off = read_u32_e(tiff, off + 8, le).unwrap_or(0) as usize;

        match tag {
            0x0112 => {
                // Orientation
                if let Some(o) = read_u16_e(tiff, off + 8, le) {
                    out.insert("orientation".to_string(), json!(o));
                }
            }
            0x010F if ty == 2 => {
                let start = if count <= 4 { off + 8 } else { val_off };
                if let Some(s) = read_ascii_tag(tiff, start, count) {
                    out.insert("make".to_string(), json!(s));
                }
            }
            0x0110 if ty == 2 => {
                let start = if count <= 4 { off + 8 } else { val_off };
                if let Some(s) = read_ascii_tag(tiff, start, count) {
                    out.insert("model".to_string(), json!(s));
                }
            }
            0x0131 if ty == 2 => {
                let start = if count <= 4 { off + 8 } else { val_off };
                if let Some(s) = read_ascii_tag(tiff, start, count) {
                    out.insert("software".to_string(), json!(s));
                }
            }
            0x0132 | 0x9003 if ty == 2 => {
                let start = if count <= 4 { off + 8 } else { val_off };
                if let Some(s) = read_ascii_tag(tiff, start, count) {
                    out.entry("dateTime".to_string()).or_insert_with(|| json!(s));
                }
            }
            0x8769 => {
                *exif_ifd_off = Some(val_off);
            }
            0x829A if ty == 5 => {
                // ExposureTime
                if let (Some(n), Some(d)) = (read_u32_e(tiff, val_off, le), read_u32_e(tiff, val_off + 4, le)) {
                    if d > 0 {
                        out.insert("exposureTime".to_string(), json!(format!("{n}/{d}")));
                    }
                }
            }
            0x829D if ty == 5 => {
                // FNumber
                if let (Some(n), Some(d)) = (read_u32_e(tiff, val_off, le), read_u32_e(tiff, val_off + 4, le)) {
                    if d > 0 {
                        out.insert("fNumber".to_string(), json!((n as f64 / d as f64 * 10.0).round() / 10.0));
                    }
                }
            }
            0x8827 => {
                // ISOSpeedRatings
                if let Some(iso) = read_u16_e(tiff, off + 8, le) {
                    out.insert("iso".to_string(), json!(iso));
                }
            }
            0x920A if ty == 5 => {
                // FocalLength
                if let (Some(n), Some(d)) = (read_u32_e(tiff, val_off, le), read_u32_e(tiff, val_off + 4, le)) {
                    if d > 0 {
                        out.insert("focalLength".to_string(), json!((n as f64 / d as f64 * 10.0).round() / 10.0));
                    }
                }
            }
            _ => {}
        }
    }
}

fn parse_isobmff_ispe_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    // 扫描 ISO BMFF `ispe` (Image Spatial Extents) box: [size:4]["ispe":4][ver+flags:4][width:4][height:4]
    let needle = b"ispe";
    let mut best: Option<(u32, u32)> = None;
    let mut i = 4;
    while i + 16 <= bytes.len() {
        if &bytes[i..i + 4] == needle {
            let w = u32::from_be_bytes([bytes[i + 8], bytes[i + 9], bytes[i + 10], bytes[i + 11]]);
            let h = u32::from_be_bytes([bytes[i + 12], bytes[i + 13], bytes[i + 14], bytes[i + 15]]);
            if w > 0 && h > 0 && w <= 65535 && h <= 65535 {
                let area = (w as u64) * (h as u64);
                let best_area = best.map(|(bw, bh)| (bw as u64) * (bh as u64)).unwrap_or(0);
                if area > best_area {
                    best = Some((w, h));
                }
            }
        }
        i += 1;
    }
    best
}

fn parse_svg_attr_number(tag: &str, attr: &str) -> Option<u32> {
    let key = format!("{attr}=");
    let pos = tag.find(&key)?;
    let rest = tag[pos + key.len()..].trim_start();
    let quote = rest.chars().next()?;
    if quote != '"' && quote != '\'' {
        return None;
    }
    let inner = &rest[1..];
    let end = inner.find(quote)?;
    let val = inner[..end].trim();
    if val.ends_with('%') {
        return None;
    }
    let num_str: String = val
        .chars()
        .take_while(|c| c.is_ascii_digit() || *c == '.')
        .collect();
    let f = num_str.parse::<f64>().ok()?;
    if f > 0.0 && f <= 100_000.0 {
        Some(f.round() as u32)
    } else {
        None
    }
}

fn parse_svg_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    let text = String::from_utf8_lossy(bytes);
    let start = text.find("<svg")?;
    let end = text[start..].find('>')? + start;
    let tag = &text[start..end];
    if let (Some(w), Some(h)) = (
        parse_svg_attr_number(tag, "width"),
        parse_svg_attr_number(tag, "height"),
    ) {
        return Some((w, h));
    }
    let vb_pos = tag.find("viewBox=")?;
    let rest = tag[vb_pos + 8..].trim_start();
    let quote = rest.chars().next()?;
    let inner = &rest[1..];
    let vb_end = inner.find(quote)?;
    let parts: Vec<f64> = inner[..vb_end]
        .split(|c: char| c.is_ascii_whitespace() || c == ',')
        .filter(|s| !s.is_empty())
        .filter_map(|s| s.parse::<f64>().ok())
        .collect();
    if parts.len() == 4 && parts[2] > 0.0 && parts[3] > 0.0 {
        return Some((parts[2].round() as u32, parts[3].round() as u32));
    }
    None
}

