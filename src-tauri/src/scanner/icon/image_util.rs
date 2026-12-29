/// 将超大 UWP/Store PNG 图标（如 256px/310px）等比缩放到 64x64 以内，大幅降低 Base64 内存与传输开销
pub(crate) fn downscale_png_if_needed(bytes: Vec<u8>, max_dim: u32) -> Vec<u8> {
    if bytes.is_empty() || max_dim == 0 {
        return bytes;
    }
    let mut decoder = png::Decoder::new(std::io::Cursor::new(&bytes));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let Ok(mut reader) = decoder.read_info() else {
        return bytes;
    };
    let info = reader.info();
    let src_w = info.width;
    let src_h = info.height;
    if src_w == 0 || src_h == 0 || (src_w <= max_dim && src_h <= max_dim) {
        return bytes;
    }
    let Some(buf_size) = reader.output_buffer_size() else {
        return bytes;
    };
    let mut raw = vec![0u8; buf_size];
    let Ok(frame) = reader.next_frame(&mut raw) else {
        return bytes;
    };
    let pixels = &raw[..frame.buffer_size()];
    let rgba: Vec<u8> = match frame.color_type {
        png::ColorType::Rgba => pixels.to_vec(),
        png::ColorType::Rgb => {
            let mut out = Vec::with_capacity((src_w * src_h * 4) as usize);
            for chunk in pixels.chunks_exact(3) {
                out.extend_from_slice(&[chunk[0], chunk[1], chunk[2], 255]);
            }
            out
        }
        png::ColorType::GrayscaleAlpha => {
            let mut out = Vec::with_capacity((src_w * src_h * 4) as usize);
            for chunk in pixels.chunks_exact(2) {
                out.extend_from_slice(&[chunk[0], chunk[0], chunk[0], chunk[1]]);
            }
            out
        }
        png::ColorType::Grayscale => {
            let mut out = Vec::with_capacity((src_w * src_h * 4) as usize);
            for &g in pixels {
                out.extend_from_slice(&[g, g, g, 255]);
            }
            out
        }
        _ => return bytes,
    };

    let scale = (max_dim as f64 / src_w as f64).min(max_dim as f64 / src_h as f64);
    let dst_w = ((src_w as f64 * scale).round() as u32).clamp(1, max_dim);
    let dst_h = ((src_h as f64 * scale).round() as u32).clamp(1, max_dim);
    let mut dst = vec![0u8; (dst_w * dst_h * 4) as usize];

    // 预计算 sRGB -> Linear 查找表，在线性光空间执行精确面积加权抗锯齿下采样（256 -> 72 零锯齿）
    let mut srgb_to_lin = [0.0f64; 256];
    for i in 0..256 {
        let c = i as f64 / 255.0;
        srgb_to_lin[i] = if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        };
    }
    let lin_to_srgb = |v: f64| -> u8 {
        let clamped = v.clamp(0.0, 1.0);
        let s = if clamped <= 0.0031308 {
            clamped * 12.92
        } else {
            1.055 * clamped.powf(1.0 / 2.4) - 0.055
        };
        (s * 255.0).round().clamp(0.0, 255.0) as u8
    };

    let rx = src_w as f64 / dst_w as f64;
    let ry = src_h as f64 / dst_h as f64;

    for dy in 0..dst_h {
        let fy0 = dy as f64 * ry;
        let fy1 = (dy + 1) as f64 * ry;
        let iy0 = (fy0.floor() as u32).min(src_h - 1);
        let iy1 = (fy1.ceil() as u32).clamp(iy0 + 1, src_h);

        for dx in 0..dst_w {
            let fx0 = dx as f64 * rx;
            let fx1 = (dx + 1) as f64 * rx;
            let ix0 = (fx0.floor() as u32).min(src_w - 1);
            let ix1 = (fx1.ceil() as u32).clamp(ix0 + 1, src_w);

            let mut r_sum = 0.0f64;
            let mut g_sum = 0.0f64;
            let mut b_sum = 0.0f64;
            let mut a_sum = 0.0f64;
            let mut w_sum = 0.0f64;

            for sy in iy0..iy1 {
                let wy = (fy1.min((sy + 1) as f64) - fy0.max(sy as f64)).max(0.0);
                if wy <= 0.0 {
                    continue;
                }
                let row = (sy * src_w) as usize;
                for sx in ix0..ix1 {
                    let wx = (fx1.min((sx + 1) as f64) - fx0.max(sx as f64)).max(0.0);
                    let w = wx * wy;
                    if w <= 0.0 {
                        continue;
                    }
                    let idx = (row + sx as usize) * 4;
                    if idx + 3 < rgba.len() {
                        let a = rgba[idx + 3] as f64 / 255.0;
                        let wa = w * a;
                        r_sum += srgb_to_lin[rgba[idx] as usize] * wa;
                        g_sum += srgb_to_lin[rgba[idx + 1] as usize] * wa;
                        b_sum += srgb_to_lin[rgba[idx + 2] as usize] * wa;
                        a_sum += wa;
                        w_sum += w;
                    }
                }
            }

            let out_idx = ((dy * dst_w + dx) * 4) as usize;
            if w_sum > 0.0 && a_sum > 1e-6 {
                dst[out_idx] = lin_to_srgb(r_sum / a_sum);
                dst[out_idx + 1] = lin_to_srgb(g_sum / a_sum);
                dst[out_idx + 2] = lin_to_srgb(b_sum / a_sum);
                dst[out_idx + 3] = ((a_sum / w_sum) * 255.0).round().clamp(0.0, 255.0) as u8;
            }
        }
    }

    let mut out_png = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut out_png, dst_w, dst_h);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let Ok(mut writer) = encoder.write_header() else {
            return bytes;
        };
        if writer.write_image_data(&dst).is_err() {
            return bytes;
        }
    }
    if !out_png.is_empty() {
        out_png
    } else {
        bytes
    }
}

/// 展开 Windows 快捷方式图标路径中常见的 `%VAR%` 环境变量（如 `%ProgramFiles%`、`%LocalAppData%`）
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub(super) fn expand_windows_env_vars(input: &str) -> String {
    if !input.contains('%') {
        return input.to_string();
    }
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(start) = rest.find('%') {
        out.push_str(&rest[..start]);
        let after_start = &rest[start + 1..];
        if let Some(end) = after_start.find('%') {
            let var_name = &after_start[..end];
            if !var_name.is_empty() {
                if let Ok(val) = std::env::var(var_name)
                    .or_else(|_| std::env::var(var_name.to_ascii_uppercase()))
                {
                    out.push_str(&val);
                    rest = &after_start[end + 1..];
                    continue;
                }
            }
            out.push('%');
            out.push_str(var_name);
            out.push('%');
            rest = &after_start[end + 1..];
        } else {
            out.push_str(&rest[start..]);
            return out;
        }
    }
    out.push_str(rest);
    out
}

/// 将原始 RT_ICON / .ico 单帧字节解码为无损 PNG：
/// 1) 若帧本身是 Vista+ 嵌入的 PNG（常见 256x256 高清图标），直接原样返回零重编码；
/// 2) 若帧是 32bpp 未压缩 DIB（BITMAPINFOHEADER），直接解析原始 BGRA 像素为无损直通 RGBA PNG（不经 GDI）。
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub(super) fn decode_icon_resource_payload_to_png(payload: &[u8]) -> Option<Vec<u8>> {
    const PNG_SIG: &[u8; 8] = b"\x89PNG\r\n\x1a\n";
    if payload.len() >= 8 && &payload[..8] == PNG_SIG {
        return Some(payload.to_vec());
    }
    if payload.len() < 40 {
        return None;
    }
    let bi_size = u32::from_le_bytes(payload[0..4].try_into().ok()?) as usize;
    if bi_size < 40 || bi_size > payload.len() {
        return None;
    }
    let bi_width = i32::from_le_bytes(payload[4..8].try_into().ok()?);
    let bi_height = i32::from_le_bytes(payload[8..12].try_into().ok()?);
    let bi_bit_count = u16::from_le_bytes(payload[14..16].try_into().ok()?);
    let bi_compression = u32::from_le_bytes(payload[16..20].try_into().ok()?);

    // 仅直接解析 32bpp BI_RGB（含完整 8-bit Alpha 通道）；传统低色深掩码帧交由 Win32 渲染兜底
    if bi_bit_count != 32 || bi_compression != 0 || bi_width <= 0 || bi_height == 0 {
        return None;
    }
    let width = bi_width as u32;
    // ICO/RT_ICON DIB 的 biHeight 包含 XOR + AND 掩码两倍高度
    let raw_h = bi_height.unsigned_abs();
    let height = if raw_h == width * 2 { raw_h / 2 } else { raw_h };
    if width == 0 || height == 0 || width > 512 || height > 512 {
        return None;
    }
    let pixel_bytes = (width as usize).checked_mul(height as usize)?.checked_mul(4)?;
    if bi_size + pixel_bytes > payload.len() {
        return None;
    }
    let src = &payload[bi_size..bi_size + pixel_bytes];
    let has_alpha = src.chunks_exact(4).any(|px| px[3] != 0);
    if !has_alpha {
        return None;
    }

    let bottom_up = bi_height > 0;
    let row_bytes = (width as usize) * 4;
    let mut rgba = Vec::with_capacity(pixel_bytes);
    for y in 0..(height as usize) {
        let src_y = if bottom_up {
            (height as usize) - 1 - y
        } else {
            y
        };
        let row = &src[src_y * row_bytes..(src_y + 1) * row_bytes];
        for px in row.chunks_exact(4) {
            rgba.extend_from_slice(&[px[2], px[1], px[0], px[3]]);
        }
    }

    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut out, width, height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().ok()?;
        writer.write_image_data(&rgba).ok()?;
    }
    if out.is_empty() {
        None
    } else {
        Some(out)
    }
}

/// 直接解析 .ico 文件头并提取分辨率最高的 PNG/32bpp 图标帧（优先 256x256 原生 PNG）
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub(super) fn extract_best_png_from_ico_bytes(data: &[u8]) -> Option<Vec<u8>> {
    if data.len() < 6 {
        return None;
    }
    let reserved = u16::from_le_bytes(data[0..2].try_into().ok()?);
    let ico_type = u16::from_le_bytes(data[2..4].try_into().ok()?);
    let count = u16::from_le_bytes(data[4..6].try_into().ok()?) as usize;
    if reserved != 0 || ico_type != 1 || count == 0 || 6 + count * 16 > data.len() {
        return None;
    }

    let mut entries: Vec<(u32, u16, u32, usize, usize)> = Vec::with_capacity(count);
    for i in 0..count {
        let off = 6 + i * 16;
        let w = if data[off] == 0 { 256u32 } else { data[off] as u32 };
        let h = if data[off + 1] == 0 { 256u32 } else { data[off + 1] as u32 };
        let bit_count = u16::from_le_bytes(data[off + 6..off + 8].try_into().ok()?);
        let bytes_in_res = u32::from_le_bytes(data[off + 8..off + 12].try_into().ok()?);
        let img_offset = u32::from_le_bytes(data[off + 12..off + 16].try_into().ok()?) as usize;
        let img_len = bytes_in_res as usize;
        if img_offset.checked_add(img_len).map(|end| end <= data.len()).unwrap_or(false) {
            entries.push((w.max(h), bit_count, bytes_in_res, img_offset, img_len));
        }
    }

    entries.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)).then_with(|| b.2.cmp(&a.2)));
    for (_, _, _, offset, len) in entries {
        if let Some(png_bytes) = decode_icon_resource_payload_to_png(&data[offset..offset + len]) {
            return Some(png_bytes);
        }
    }
    None
}

#[cfg(target_os = "windows")]
pub(super) fn encode_rgba_png(width: u32, height: u32, rgba: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut out, width, height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().ok()?;
        writer.write_image_data(rgba).ok()?;
    }
    Some(out)
}
