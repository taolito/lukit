use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{OnceLock, RwLock};
use std::time::SystemTime;

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use sha2::{Digest, Sha256};

const MAX_ICON_MEM_ENTRIES: usize = 64;
const MAX_ICON_PIXEL_DIM: u32 = 72;
const ICON_CACHE_VERSION: &str = "v5_72aa:";

static ICON_MEM_CACHE: OnceLock<RwLock<HashMap<String, Option<String>>>> = OnceLock::new();
static ICON_INIT_DIRS: OnceLock<RwLock<HashSet<PathBuf>>> = OnceLock::new();

fn icon_mem_cache() -> &'static RwLock<HashMap<String, Option<String>>> {
    ICON_MEM_CACHE.get_or_init(|| RwLock::new(HashMap::new()))
}

/// 后台闲置休眠时清空 Rust 侧图标内存缓存（保留磁盘 PNG 缓存，唤起时按需秒级回读）
pub fn clear_icon_mem_cache() {
    if let Ok(mut guard) = icon_mem_cache().write() {
        guard.clear();
        guard.shrink_to_fit();
    }
}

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

fn ensure_cache_dir_once(cache_dir: &Path) {
    let dirs = ICON_INIT_DIRS.get_or_init(|| RwLock::new(HashSet::new()));
    if let Ok(guard) = dirs.read() {
        if guard.contains(cache_dir) {
            return;
        }
    }
    let _ = fs::create_dir_all(cache_dir);
    if let Ok(mut guard) = dirs.write() {
        guard.insert(cache_dir.to_path_buf());
    }
}

fn icon_cache_file(trimmed: &str, cache_dir: &Path) -> PathBuf {
    let mut hasher = Sha256::new();
    hasher.update(ICON_CACHE_VERSION.as_bytes());
    hasher.update(trimmed.as_bytes());
    let key = hex::encode(hasher.finalize());
    cache_dir.join(format!("{}.png", &key[..16]))
}

fn read_cached_icon_only(trimmed: &str, cache_dir: &Path) -> Option<Option<String>> {
    if let Ok(guard) = icon_mem_cache().read() {
        if let Some(hit) = guard.get(trimmed) {
            return Some(hit.clone());
        }
    }
    let cache_file = icon_cache_file(trimmed, cache_dir);
    if let Ok(bytes) = fs::read(&cache_file) {
        let uri = if !bytes.is_empty() {
            Some(format!("data:image/png;base64,{}", STANDARD.encode(bytes)))
        } else {
            None
        };
        if let Ok(mut guard) = icon_mem_cache().write() {
            if guard.len() >= MAX_ICON_MEM_ENTRIES {
                guard.clear();
            }
            guard.insert(trimmed.to_string(), uri.clone());
        }
        return Some(uri);
    }
    None
}

/// 按需提取应用图标（一级内存缓存 + 二级磁盘 PNG 缓存），返回可直接用于 <img src> 的 data URI
pub fn extract_app_icon_data_uri(exec: &str, cache_dir: &Path) -> Option<String> {
    let trimmed = exec.trim();
    if trimmed.is_empty() {
        return None;
    }

    if let Some(cached) = read_cached_icon_only(trimmed, cache_dir) {
        return cached;
    }

    ensure_cache_dir_once(cache_dir);
    let cache_file = icon_cache_file(trimmed, cache_dir);
    let result = if let Some(raw_png_bytes) = extract_platform_icon_png(trimmed) {
        let png_bytes = downscale_png_if_needed(raw_png_bytes, MAX_ICON_PIXEL_DIM);
        let _ = fs::write(&cache_file, &png_bytes);
        Some(format!(
            "data:image/png;base64,{}",
            STANDARD.encode(png_bytes)
        ))
    } else {
        None
    };

    if let Ok(mut guard) = icon_mem_cache().write() {
        if guard.len() >= MAX_ICON_MEM_ENTRIES {
            guard.clear();
        }
        guard.insert(trimmed.to_string(), result.clone());
    }
    result
}

/// 批量提取图标：先无锁完成内存与磁盘缓存命中，仅对真正缺失项触发平台提取
pub fn extract_app_icons_batch(
    execs: &[String],
    cache_dir: &Path,
) -> HashMap<String, Option<String>> {
    let mut out = HashMap::with_capacity(execs.len());
    let mut missing = Vec::new();
    for exec in execs {
        if out.contains_key(exec) {
            continue;
        }
        let trimmed = exec.trim();
        if trimmed.is_empty() {
            out.insert(exec.clone(), None);
            continue;
        }
        if let Some(cached) = read_cached_icon_only(trimmed, cache_dir) {
            out.insert(exec.clone(), cached);
        } else {
            missing.push(exec.clone());
        }
    }
    for exec in missing {
        let uri = extract_app_icon_data_uri(&exec, cache_dir);
        out.insert(exec, uri);
    }
    out
}

/// 异步清理磁盘图标缓存目录，保留最近修改的 max_files 个文件，避免长期使用无限增长
pub fn prune_icon_cache_dir(cache_dir: &Path, max_files: usize) {
    let Ok(read_dir) = fs::read_dir(cache_dir) else {
        return;
    };
    let mut entries: Vec<(PathBuf, SystemTime)> = read_dir
        .flatten()
        .filter_map(|entry| {
            let path = entry.path();
            if !path.is_file() {
                return None;
            }
            let mtime = entry
                .metadata()
                .and_then(|m| m.modified())
                .unwrap_or(SystemTime::UNIX_EPOCH);
            Some((path, mtime))
        })
        .collect();
    if entries.len() <= max_files {
        return;
    }
    entries.sort_by(|a, b| b.1.cmp(&a.1));
    for (path, _) in entries.into_iter().skip(max_files) {
        let _ = fs::remove_file(path);
    }
}

/// 展开 Windows 快捷方式图标路径中常见的 `%VAR%` 环境变量（如 `%ProgramFiles%`、`%LocalAppData%`）
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn expand_windows_env_vars(input: &str) -> String {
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
fn decode_icon_resource_payload_to_png(payload: &[u8]) -> Option<Vec<u8>> {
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
fn extract_best_png_from_ico_bytes(data: &[u8]) -> Option<Vec<u8>> {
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
fn extract_platform_icon_png(target: &str) -> Option<Vec<u8>> {
    // Microsoft Store / UWP 应用解析出的 AppxManifest PNG 图标直接读取，清晰且免 GDI 转换
    if target.to_ascii_lowercase().ends_with(".png") {
        if let Ok(bytes) = fs::read(target) {
            if !bytes.is_empty() {
                return Some(bytes);
            }
        }
    }

    use std::ffi::OsStr;
    use std::mem::{size_of, zeroed};
    use std::os::windows::ffi::OsStrExt;
    use std::ptr::{null, null_mut};
    use std::sync::{Mutex, OnceLock};

    use windows_sys::Win32::Graphics::Gdi::{
        CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetDIBits, GetObjectW,
        SelectObject, BITMAP, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HBITMAP,
    };
    use windows_sys::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
    use windows_sys::Win32::UI::Shell::{
        ExtractIconExW, SHGetFileInfoW, SHFILEINFOW, SHGFI_ICON, SHGFI_ICONLOCATION,
        SHGFI_LARGEICON,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        DestroyIcon, DrawIconEx, GetIconInfo, LoadImageW, PrivateExtractIconsW, DI_NORMAL, HICON,
        ICONINFO, IMAGE_ICON, LR_LOADFROMFILE,
    };

    // Windows Shell32 图标提取并非完全线程安全，串行化可避免并发请求时部分应用（如钉钉/Apifox）图标提取失败
    static SHELL_ICON_LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    let _guard = SHELL_ICON_LOCK.get_or_init(|| Mutex::new(())).lock().ok();

    fn to_wide(s: &str) -> Vec<u16> {
        OsStr::new(s)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect()
    }

    fn utf16_z_to_string(buf: &[u16]) -> String {
        let nul = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        String::from_utf16_lossy(&buf[..nul])
    }

    fn parse_icon_spec(spec: &str) -> (&str, i32) {
        if let Some((path, idx_str)) = spec.rsplit_once(',') {
            if let Ok(idx) = idx_str.trim().parse::<i32>() {
                return (path.trim(), idx);
            }
        }
        (spec, 0)
    }

    /// 通过 Windows COM IShellLinkW 解析 .lnk 快捷方式的自定义 IconLocation 与目标可执行文件路径，
    /// 避免直接对 .lnk 调用 SHGetFileInfoW(SHGFI_ICONLOCATION) 返回空字符串后跌落到 32x32 SHGFI_LARGEICON
    unsafe fn resolve_lnk_icon_sources(lnk_path: &str) -> (Option<(String, i32)>, Option<String>) {
        use windows::Win32::System::Com::{
            CoCreateInstance, IPersistFile, CLSCTX_INPROC_SERVER, STGM_READ,
        };
        use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
        use windows_core::{Interface, HSTRING};

        let mut icon_loc: Option<(String, i32)> = None;
        let mut target_exe: Option<String> = None;

        if let Ok(shell_link) = CoCreateInstance::<_, IShellLinkW>(&ShellLink, None, CLSCTX_INPROC_SERVER) {
            if let Ok(persist) = shell_link.cast::<IPersistFile>() {
                let wide_lnk = HSTRING::from(lnk_path);
                if persist.Load(&wide_lnk, STGM_READ).is_ok() {
                    let mut icon_buf = [0u16; 1024];
                    let mut icon_idx: i32 = 0;
                    if shell_link.GetIconLocation(&mut icon_buf, &mut icon_idx).is_ok() {
                        let raw = utf16_z_to_string(&icon_buf);
                        let trimmed = raw.trim();
                        if !trimmed.is_empty() {
                            let expanded = expand_windows_env_vars(trimmed);
                            icon_loc = Some((expanded, icon_idx));
                        }
                    }

                    let mut path_buf = [0u16; 1024];
                    if shell_link.GetPath(&mut path_buf, null_mut(), 0).is_ok() {
                        let raw = utf16_z_to_string(&path_buf);
                        let trimmed = raw.trim();
                        if !trimmed.is_empty() {
                            let expanded = expand_windows_env_vars(trimmed);
                            target_exe = Some(expanded);
                        }
                    }
                }
            }
        }

        // 兜底：若 COM 未解析出目标路径，使用纯 Rust MS-SHLLINK 解析器提取 TargetPath
        if target_exe.is_none() {
            if let Ok(bytes) = fs::read(lnk_path) {
                if let Some((parsed_target, _, _)) = super::parse_lnk_bytes(&bytes) {
                    let trimmed = parsed_target.trim();
                    if !trimmed.is_empty() {
                        target_exe = Some(expand_windows_env_vars(trimmed));
                    }
                }
            }
        }

        (icon_loc, target_exe)
    }

    unsafe fn extract_hicon_from_file(path: &str, index: i32) -> HICON {
        let expanded = expand_windows_env_vars(path);
        let wide = to_wide(&expanded);
        if expanded.to_ascii_lowercase().ends_with(".ico") {
            for dim in [256, 128] {
                let h = LoadImageW(
                    null_mut(),
                    wide.as_ptr(),
                    IMAGE_ICON,
                    dim,
                    dim,
                    LR_LOADFROMFILE,
                );
                if !h.is_null() {
                    return h as HICON;
                }
            }
        }

        // 优先使用 PrivateExtractIconsW 提取 256x256 / 128x128 原生高清图标，避免 ExtractIconExW 仅返回 32x32 导致拉伸模糊
        for dim in [256, 128] {
            let mut hicon: HICON = null_mut();
            let mut icon_id: u32 = 0;
            let count = PrivateExtractIconsW(
                wide.as_ptr(),
                index,
                dim,
                dim,
                &mut hicon,
                &mut icon_id,
                1,
                0,
            );
            if count != 0 && count != u32::MAX && !hicon.is_null() {
                return hicon;
            }
        }

        let mut large: HICON = null_mut();
        let count = ExtractIconExW(wide.as_ptr(), index, &mut large, null_mut(), 1);
        if count > 0 && !large.is_null() {
            return large;
        }
        null_mut()
    }

    /// 直接通过 GetDIBits 读取 32bpp HBITMAP 的原始像素，避免 DrawIconEx 预乘黑边
    unsafe fn read_32bpp_hbitmap_rgba(hbm: HBITMAP, unpremultiply: bool) -> Option<(u32, u32, Vec<u8>)> {
        if hbm.is_null() {
            return None;
        }
        let mut bm: BITMAP = zeroed();
        if GetObjectW(
            hbm as _,
            size_of::<BITMAP>() as i32,
            &mut bm as *mut _ as *mut core::ffi::c_void,
        ) <= 0
        {
            return None;
        }
        let width = bm.bmWidth.unsigned_abs();
        let height = bm.bmHeight.unsigned_abs();
        if width == 0 || height == 0 || width > 1024 || height > 1024 {
            return None;
        }
        if bm.bmBitsPixel != 32 {
            return None;
        }

        let hdc = CreateCompatibleDC(null_mut());
        if hdc.is_null() {
            return None;
        }

        let mut bmi: BITMAPINFO = zeroed();
        bmi.bmiHeader = BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width as i32,
            biHeight: -(height as i32), // top-down
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            biSizeImage: 0,
            biXPelsPerMeter: 0,
            biYPelsPerMeter: 0,
            biClrUsed: 0,
            biClrImportant: 0,
        };

        let mut bgra = vec![0u8; (width as usize) * (height as usize) * 4];
        let lines = GetDIBits(
            hdc,
            hbm,
            0,
            height,
            bgra.as_mut_ptr() as *mut core::ffi::c_void,
            &mut bmi,
            DIB_RGB_COLORS,
        );
        DeleteDC(hdc);
        if lines == 0 {
            return None;
        }

        let has_alpha = bgra.chunks_exact(4).any(|px| px[3] != 0);
        if !has_alpha {
            return None;
        }

        // 检测是否为预乘 Alpha（若存在任意通道 > alpha 则已经是 straight alpha，无需反预乘）
        let should_unpremultiply = unpremultiply
            && !bgra
                .chunks_exact(4)
                .any(|px| px[3] > 0 && (px[0] > px[3] || px[1] > px[3] || px[2] > px[3]));

        let mut rgba = Vec::with_capacity(bgra.len());
        let mut has_visible = false;
        for px in bgra.chunks_exact(4) {
            let (b, g, r, a) = (px[0], px[1], px[2], px[3]);
            if a > 0 {
                has_visible = true;
            }
            if should_unpremultiply && a > 0 && a < 255 {
                let a_u32 = a as u32;
                let ur = (((r as u32) * 255 + (a_u32 / 2)) / a_u32).min(255) as u8;
                let ug = (((g as u32) * 255 + (a_u32 / 2)) / a_u32).min(255) as u8;
                let ub = (((b as u32) * 255 + (a_u32 / 2)) / a_u32).min(255) as u8;
                rgba.extend_from_slice(&[ur, ug, ub, a]);
            } else {
                rgba.extend_from_slice(&[r, g, b, a]);
            }
        }
        if !has_visible {
            return None;
        }
        Some((width, height, rgba))
    }

    /// 直接从 .ico 或 PE (.exe/.dll/.cpl) 的 RT_GROUP_ICON / RT_ICON 资源无损提取最高分辨率原始 PNG/32bpp 帧，
    /// 彻底绕开 PrivateExtractIconsW / GDI 拉伸导致的锯齿和模糊
    unsafe fn extract_pe_or_ico_highres_png(path: &str, index: i32) -> Option<Vec<u8>> {
        use windows_sys::Win32::Foundation::{FreeLibrary, BOOL, HMODULE};
        use windows_sys::Win32::System::LibraryLoader::{
            EnumResourceNamesW, FindResourceW, LoadLibraryExW, LoadResource,
            LockResource, SizeofResource, LOAD_LIBRARY_AS_DATAFILE,
            LOAD_LIBRARY_AS_IMAGE_RESOURCE,
        };

        let expanded = expand_windows_env_vars(path);
        let lower = expanded.to_ascii_lowercase();
        if lower.ends_with(".ico") {
            let bytes = fs::read(&expanded).ok()?;
            return extract_best_png_from_ico_bytes(&bytes);
        }
        if !(lower.ends_with(".exe")
            || lower.ends_with(".dll")
            || lower.ends_with(".cpl")
            || lower.ends_with(".ocx")
            || lower.ends_with(".scr"))
        {
            return None;
        }

        const RT_ICON: *const u16 = 3usize as *const u16;
        const RT_GROUP_ICON: *const u16 = 14usize as *const u16;

        let wide = to_wide(&expanded);
        let hmod: HMODULE = LoadLibraryExW(
            wide.as_ptr(),
            null_mut(),
            LOAD_LIBRARY_AS_DATAFILE | LOAD_LIBRARY_AS_IMAGE_RESOURCE,
        );
        if hmod.is_null() {
            return None;
        }

        enum ResName {
            Id(u16),
            Str(Vec<u16>),
        }

        struct EnumCtx {
            names: Vec<ResName>,
        }

        unsafe extern "system" fn enum_group_cb(
            _hmod: HMODULE,
            _res_type: *const u16,
            res_name: *const u16,
            lparam: isize,
        ) -> BOOL {
            let ctx = &mut *(lparam as *mut EnumCtx);
            let raw = res_name as usize;
            if (raw >> 16) == 0 {
                ctx.names.push(ResName::Id(raw as u16));
            } else {
                let mut len = 0usize;
                while *res_name.add(len) != 0 && len < 512 {
                    len += 1;
                }
                let mut buf = Vec::with_capacity(len + 1);
                buf.extend_from_slice(std::slice::from_raw_parts(res_name, len));
                buf.push(0);
                ctx.names.push(ResName::Str(buf));
            }
            1
        }

        let target_group: Option<ResName> = if index < 0 {
            Some(ResName::Id(index.unsigned_abs() as u16))
        } else {
            let mut ctx = EnumCtx { names: Vec::new() };
            let _ = EnumResourceNamesW(
                hmod,
                RT_GROUP_ICON,
                Some(enum_group_cb),
                &mut ctx as *mut EnumCtx as isize,
            );
            ctx.names.into_iter().nth(index as usize)
        };

        let result = target_group.and_then(|grp_name| {
            let grp_ptr: *const u16 = match &grp_name {
                ResName::Id(id) => (*id as usize) as *const u16,
                ResName::Str(buf) => buf.as_ptr(),
            };
            let hrsrc = FindResourceW(hmod, grp_ptr, RT_GROUP_ICON);
            if hrsrc.is_null() {
                return None;
            }
            let hglobal = LoadResource(hmod, hrsrc);
            if hglobal.is_null() {
                return None;
            }
            let size = SizeofResource(hmod, hrsrc) as usize;
            let ptr = LockResource(hglobal) as *const u8;
            if ptr.is_null() || size < 6 {
                return None;
            }
            let data = std::slice::from_raw_parts(ptr, size);
            let reserved = u16::from_le_bytes(data[0..2].try_into().ok()?);
            let res_type = u16::from_le_bytes(data[2..4].try_into().ok()?);
            let count = u16::from_le_bytes(data[4..6].try_into().ok()?) as usize;
            if reserved != 0 || res_type != 1 || count == 0 || 6 + count * 14 > data.len() {
                return None;
            }

            let mut candidates: Vec<(u32, u16, u32, u16)> = Vec::with_capacity(count);
            for i in 0..count {
                let off = 6 + i * 14;
                let w = if data[off] == 0 { 256u32 } else { data[off] as u32 };
                let h = if data[off + 1] == 0 { 256u32 } else { data[off + 1] as u32 };
                let bit_count = u16::from_le_bytes(data[off + 6..off + 8].try_into().ok()?);
                let bytes_in_res = u32::from_le_bytes(data[off + 8..off + 12].try_into().ok()?);
                let icon_id = u16::from_le_bytes(data[off + 12..off + 14].try_into().ok()?);
                candidates.push((w.max(h), bit_count, bytes_in_res, icon_id));
            }
            candidates.sort_by(|a, b| {
                b.0.cmp(&a.0)
                    .then_with(|| b.1.cmp(&a.1))
                    .then_with(|| b.2.cmp(&a.2))
            });

            for (_, _, _, icon_id) in candidates {
                let icon_rsrc = FindResourceW(hmod, (icon_id as usize) as *const u16, RT_ICON);
                if icon_rsrc.is_null() {
                    continue;
                }
                let icon_global = LoadResource(hmod, icon_rsrc);
                if icon_global.is_null() {
                    continue;
                }
                let icon_size = SizeofResource(hmod, icon_rsrc) as usize;
                let icon_ptr = LockResource(icon_global) as *const u8;
                if icon_ptr.is_null() || icon_size == 0 {
                    continue;
                }
                let payload = std::slice::from_raw_parts(icon_ptr, icon_size);
                if let Some(png_bytes) = decode_icon_resource_payload_to_png(payload) {
                    return Some(png_bytes);
                }
            }
            None
        });

        FreeLibrary(hmod);
        result
    }

    /// 通过 IShellItemImageFactory 获取 256x256 高清 Shell 图标（带 SIIGBF_BIGGERSIZEOK 避免 GDI 低质量拉伸）
    unsafe fn extract_shell_item_image_png(path: &str) -> Option<Vec<u8>> {
        use windows::Win32::Foundation::SIZE;
        use windows::Win32::UI::Shell::{
            IShellItemImageFactory, SHCreateItemFromParsingName, SIIGBF_BIGGERSIZEOK,
            SIIGBF_ICONONLY,
        };
        use windows_core::HSTRING;

        let wide = HSTRING::from(path);
        let factory: IShellItemImageFactory = SHCreateItemFromParsingName(&wide, None).ok()?;
        let hbm = factory
            .GetImage(
                SIZE { cx: 256, cy: 256 },
                SIIGBF_ICONONLY | SIIGBF_BIGGERSIZEOK,
            )
            .ok()?;
        let raw_hbm = hbm.0 as HBITMAP;
        let result = read_32bpp_hbitmap_rgba(raw_hbm, true)
            .and_then(|(w, h, rgba)| encode_rgba_png(w, h, &rgba));
        DeleteObject(raw_hbm as _);
        result
    }

    /// 读取 HICON 内部实际位图尺寸，以 1:1 原生分辨率渲染，避免 GDI 强制拉伸造成边缘发虚
    unsafe fn get_hicon_size(hicon: HICON) -> u32 {
        let mut info: ICONINFO = zeroed();
        if GetIconInfo(hicon, &mut info) == 0 {
            return 128;
        }
        let mut detected = 0u32;
        if !info.hbmColor.is_null() {
            let mut bm: BITMAP = zeroed();
            if GetObjectW(
                info.hbmColor as _,
                size_of::<BITMAP>() as i32,
                &mut bm as *mut _ as *mut core::ffi::c_void,
            ) > 0
            {
                detected = bm.bmWidth.unsigned_abs().max(bm.bmHeight.unsigned_abs());
            }
        } else if !info.hbmMask.is_null() {
            let mut bm: BITMAP = zeroed();
            if GetObjectW(
                info.hbmMask as _,
                size_of::<BITMAP>() as i32,
                &mut bm as *mut _ as *mut core::ffi::c_void,
            ) > 0
            {
                let h = bm.bmHeight.unsigned_abs() / 2;
                detected = bm.bmWidth.unsigned_abs().max(h);
            }
        }
        if !info.hbmColor.is_null() {
            DeleteObject(info.hbmColor as _);
        }
        if !info.hbmMask.is_null() {
            DeleteObject(info.hbmMask as _);
        }
        if detected == 0 {
            128
        } else {
            detected.clamp(32, 256)
        }
    }

    unsafe fn render_hicon_to_dib(hicon: HICON, size: u32, fill_white: bool) -> Option<Vec<u8>> {
        let hdc = CreateCompatibleDC(null_mut());
        if hdc.is_null() {
            return None;
        }

        let mut bmi: BITMAPINFO = zeroed();
        bmi.bmiHeader = BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: size as i32,
            biHeight: -(size as i32), // top-down
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            biSizeImage: 0,
            biXPelsPerMeter: 0,
            biYPelsPerMeter: 0,
            biClrUsed: 0,
            biClrImportant: 0,
        };

        let mut bits_ptr: *mut core::ffi::c_void = null_mut();
        let hbm = CreateDIBSection(hdc, &bmi, DIB_RGB_COLORS, &mut bits_ptr, null_mut(), 0);
        if hbm.is_null() || bits_ptr.is_null() {
            DeleteDC(hdc);
            return None;
        }

        let old = SelectObject(hdc, hbm as _);
        let byte_len = (size as usize) * (size as usize) * 4;
        let slice = std::slice::from_raw_parts_mut(bits_ptr as *mut u8, byte_len);
        if fill_white {
            for px in slice.chunks_exact_mut(4) {
                px[0] = 255;
                px[1] = 255;
                px[2] = 255;
                px[3] = 0;
            }
        } else {
            slice.fill(0);
        }

        let ok = DrawIconEx(
            hdc,
            0,
            0,
            hicon,
            size as i32,
            size as i32,
            0,
            null_mut(),
            DI_NORMAL,
        );

        let result = if ok != 0 {
            Some(slice.to_vec())
        } else {
            None
        };

        SelectObject(hdc, old);
        DeleteObject(hbm as _);
        DeleteDC(hdc);
        result
    }

    /// 优先通过 GetDIBits 无损直读 32bpp HICON 原始 RGBA 像素（零 GDI 预乘黑边），
    /// 传统非 32bpp 掩码图标则回退至 DrawIconEx 黑白双通道抗锯齿还原
    unsafe fn hicon_to_png(hicon: HICON) -> Option<Vec<u8>> {
        let mut info: ICONINFO = zeroed();
        if GetIconInfo(hicon, &mut info) != 0 {
            let direct = if !info.hbmColor.is_null() {
                read_32bpp_hbitmap_rgba(info.hbmColor, false)
            } else {
                None
            };
            if !info.hbmColor.is_null() {
                DeleteObject(info.hbmColor as _);
            }
            if !info.hbmMask.is_null() {
                DeleteObject(info.hbmMask as _);
            }
            if let Some((w, h, rgba)) = direct {
                return encode_rgba_png(w, h, &rgba);
            }
        }

        let size = get_hicon_size(hicon);
        let black_bgra = render_hicon_to_dib(hicon, size, false)?;
        let pixel_count = (size as usize) * (size as usize);

        let has_alpha = black_bgra.chunks_exact(4).any(|px| px[3] != 0);
        let mut rgba = Vec::with_capacity(pixel_count * 4);
        let mut has_visible_pixel = false;

        if has_alpha {
            for px in black_bgra.chunks_exact(4) {
                let (b, g, r, a) = (px[0], px[1], px[2], px[3]);
                if a > 0 {
                    has_visible_pixel = true;
                }
                if a > 0 && a < 255 {
                    let a_u32 = a as u32;
                    let ur = (((r as u32) * 255 + (a_u32 / 2)) / a_u32).min(255) as u8;
                    let ug = (((g as u32) * 255 + (a_u32 / 2)) / a_u32).min(255) as u8;
                    let ub = (((b as u32) * 255 + (a_u32 / 2)) / a_u32).min(255) as u8;
                    rgba.extend_from_slice(&[ur, ug, ub, a]);
                } else {
                    rgba.extend_from_slice(&[r, g, b, a]);
                }
            }
        } else {
            // 传统非 32bpp 图标：通过黑底与白底差值精确还原抗锯齿 Alpha 并反预乘
            let white_bgra = render_hicon_to_dib(hicon, size, true)?;
            for i in 0..pixel_count {
                let base = i * 4;
                let (bb, bg, br) = (black_bgra[base], black_bgra[base + 1], black_bgra[base + 2]);
                let (wb, wg, wr) = (white_bgra[base], white_bgra[base + 1], white_bgra[base + 2]);
                let diff = wr
                    .saturating_sub(br)
                    .max(wg.saturating_sub(bg))
                    .max(wb.saturating_sub(bb));
                let a = 255u8.saturating_sub(diff);
                if a > 0 {
                    has_visible_pixel = true;
                }
                if a > 0 && a < 255 {
                    let a_u32 = a as u32;
                    let ur = (((br as u32) * 255 + (a_u32 / 2)) / a_u32).min(255) as u8;
                    let ug = (((bg as u32) * 255 + (a_u32 / 2)) / a_u32).min(255) as u8;
                    let ub = (((bb as u32) * 255 + (a_u32 / 2)) / a_u32).min(255) as u8;
                    rgba.extend_from_slice(&[ur, ug, ub, a]);
                } else {
                    rgba.extend_from_slice(&[br, bg, bb, a]);
                }
            }
        }

        if !has_visible_pixel {
            return None;
        }
        encode_rgba_png(size, size, &rgba)
    }

    unsafe {
        let _ = CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32);

        let (spec_path, spec_idx) = parse_icon_spec(target);
        let mut hicon: HICON = null_mut();
        let lower_spec = spec_path.to_ascii_lowercase();

        // 1. 若是 .lnk 快捷方式，优先通过 IShellLinkW 解析自定义 IconLocation 与目标 .exe，
        //    直接从 PE/ICO 资源无损提取最高清原始 PNG/32bpp 帧（避免 PrivateExtractIconsW/GDI 锯齿）
        if lower_spec.ends_with(".lnk") {
            let (icon_loc, target_exe) = resolve_lnk_icon_sources(spec_path);
            if let Some((ref icon_file, icon_idx)) = icon_loc {
                if icon_file.to_ascii_lowercase().ends_with(".png") {
                    if let Ok(bytes) = fs::read(icon_file) {
                        if !bytes.is_empty() {
                            return Some(bytes);
                        }
                    }
                }
                if let Some(png_bytes) = extract_pe_or_ico_highres_png(icon_file, icon_idx) {
                    return Some(png_bytes);
                }
            }
            if let Some(ref exe_path) = target_exe {
                if let Some(png_bytes) = extract_pe_or_ico_highres_png(exe_path, 0) {
                    return Some(png_bytes);
                }
            }
            // 若 PE/ICO 中只有传统低色深帧，再回退 HICON 提取
            if let Some((icon_file, icon_idx)) = icon_loc {
                hicon = extract_hicon_from_file(&icon_file, icon_idx);
            }
            if hicon.is_null() {
                if let Some(exe_path) = target_exe {
                    hicon = extract_hicon_from_file(&exe_path, 0);
                }
            }
        }

        // 2. 若明确带有 ",index" 或直接指向 .ico/.exe/.dll/.cpl，先直接无损读取 PE/ICO 最高清帧
        if hicon.is_null()
            && (target.contains(',')
                || lower_spec.ends_with(".ico")
                || lower_spec.ends_with(".exe")
                || lower_spec.ends_with(".dll")
                || lower_spec.ends_with(".cpl"))
        {
            if let Some(png_bytes) = extract_pe_or_ico_highres_png(spec_path, spec_idx) {
                return Some(png_bytes);
            }
            hicon = extract_hicon_from_file(spec_path, spec_idx);
        }

        // 3. 回退到 Shell IconLocation（先走 PE/ICO 无损提取，再走 HICON）
        if hicon.is_null() {
            let wide = to_wide(spec_path);
            let mut shfi_loc: SHFILEINFOW = zeroed();
            let loc_res = SHGetFileInfoW(
                wide.as_ptr(),
                0,
                &mut shfi_loc,
                size_of::<SHFILEINFOW>() as u32,
                SHGFI_ICONLOCATION,
            );
            if loc_res != 0 {
                let icon_file = utf16_z_to_string(&shfi_loc.szDisplayName);
                let trimmed_loc = icon_file.trim();
                if !trimmed_loc.is_empty() {
                    if let Some(png_bytes) = extract_pe_or_ico_highres_png(trimmed_loc, shfi_loc.iIcon) {
                        return Some(png_bytes);
                    }
                    hicon = extract_hicon_from_file(trimmed_loc, shfi_loc.iIcon);
                }
            }
        }

        // 4. 若仍未拿到图标，优先使用 IShellItemImageFactory 获取 256x256 高清 Shell 图标
        if hicon.is_null() {
            if let Some(png_bytes) = extract_shell_item_image_png(spec_path) {
                return Some(png_bytes);
            }
        }

        // 5. 最终兜底：SHGetFileInfoW(SHGFI_ICON | SHGFI_LARGEICON) / ExtractIconExW
        if hicon.is_null() {
            let wide = to_wide(spec_path);
            let mut shfi: SHFILEINFOW = zeroed();
            let res = SHGetFileInfoW(
                wide.as_ptr(),
                0,
                &mut shfi,
                size_of::<SHFILEINFOW>() as u32,
                SHGFI_ICON | SHGFI_LARGEICON,
            );
            if res != 0 && !shfi.hIcon.is_null() {
                hicon = shfi.hIcon;
            }
        }

        if hicon.is_null() {
            hicon = extract_hicon_from_file(spec_path, 0);
        }

        if hicon.is_null() {
            return None;
        }

        let png_result = hicon_to_png(hicon);
        DestroyIcon(hicon);
        png_result
    }
}

#[cfg(not(target_os = "windows"))]
fn extract_platform_icon_png(exec: &str) -> Option<Vec<u8>> {
    let p = Path::new(exec);
    if p.extension()
        .and_then(|e| e.to_str())
        .map(|e| e.eq_ignore_ascii_case("png"))
        .unwrap_or(false)
    {
        return fs::read(p).ok();
    }
    None
}

#[cfg(target_os = "windows")]
fn encode_rgba_png(width: u32, height: u32, rgba: &[u8]) -> Option<Vec<u8>> {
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

#[cfg(test)]
mod icon_mem_tests {
    use super::*;

    #[test]
    fn test_expand_windows_env_vars() {
        std::env::set_var("LUKIT_TEST_DIR", r"C:\Program Files");
        assert_eq!(
            expand_windows_env_vars(r"%LUKIT_TEST_DIR%\Google\Chrome\chrome.exe"),
            r"C:\Program Files\Google\Chrome\chrome.exe"
        );
        assert_eq!(
            expand_windows_env_vars(r"C:\NoVars\app.exe"),
            r"C:\NoVars\app.exe"
        );
    }

    #[test]
    fn test_downscale_large_png_reduces_dimensions() {
        let mut big = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut big, 128, 128);
            enc.set_color(png::ColorType::Rgba);
            enc.set_depth(png::BitDepth::Eight);
            let mut w = enc.write_header().unwrap();
            let mut data = vec![0u8; 128 * 128 * 4];
            for (i, b) in data.iter_mut().enumerate() {
                *b = ((i * 37) % 251) as u8;
            }
            w.write_image_data(&data).unwrap();
        }
        let small = downscale_png_if_needed(big.clone(), 64);
        assert!(small.len() < big.len());
        let dec = png::Decoder::new(std::io::Cursor::new(&small));
        let reader = dec.read_info().unwrap();
        assert_eq!(reader.info().width, 64);
        assert_eq!(reader.info().height, 64);
    }
}
