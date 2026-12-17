use std::fs;
use std::path::Path;

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use sha2::{Digest, Sha256};

/// 按需提取应用图标（一级内存缓存 + 二级磁盘 PNG 缓存），返回可直接用于 <img src> 的 data URI
pub fn extract_app_icon_data_uri(exec: &str, cache_dir: &Path) -> Option<String> {
    use std::collections::HashMap;
    use std::sync::{OnceLock, RwLock};

    let trimmed = exec.trim();
    if trimmed.is_empty() {
        return None;
    }

    static ICON_MEM_CACHE: OnceLock<RwLock<HashMap<String, Option<String>>>> = OnceLock::new();
    let mem_cache = ICON_MEM_CACHE.get_or_init(|| RwLock::new(HashMap::new()));
    if let Ok(guard) = mem_cache.read() {
        if let Some(hit) = guard.get(trimmed) {
            return hit.clone();
        }
    }

    let _ = fs::create_dir_all(cache_dir);
    let mut hasher = Sha256::new();
    // v2 前缀：自动刷新旧版可能缓存的空白/低兼容性图标
    hasher.update(b"v2:");
    hasher.update(trimmed.as_bytes());
    let key = hex::encode(hasher.finalize());
    let cache_file = cache_dir.join(format!("{}.png", &key[..16]));

    let result = if let Ok(bytes) = fs::read(&cache_file) {
        if !bytes.is_empty() {
            Some(format!("data:image/png;base64,{}", STANDARD.encode(bytes)))
        } else {
            None
        }
    } else if let Some(png_bytes) = extract_platform_icon_png(trimmed) {
        let _ = fs::write(&cache_file, &png_bytes);
        Some(format!(
            "data:image/png;base64,{}",
            STANDARD.encode(png_bytes)
        ))
    } else {
        None
    };

    if let Ok(mut guard) = mem_cache.write() {
        if guard.len() > 512 {
            guard.clear();
        }
        guard.insert(trimmed.to_string(), result.clone());
    }
    result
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
        CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, SelectObject, BITMAPINFO,
        BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS,
    };
    use windows_sys::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
    use windows_sys::Win32::UI::Shell::{
        ExtractIconExW, SHGetFileInfoW, SHFILEINFOW, SHGFI_ICON, SHGFI_ICONLOCATION,
        SHGFI_LARGEICON,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        DestroyIcon, DrawIconEx, LoadImageW, DI_NORMAL, HICON, IMAGE_ICON, LR_DEFAULTSIZE,
        LR_LOADFROMFILE,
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

    fn parse_icon_spec(spec: &str) -> (&str, i32) {
        if let Some((path, idx_str)) = spec.rsplit_once(',') {
            if let Ok(idx) = idx_str.trim().parse::<i32>() {
                return (path.trim(), idx);
            }
        }
        (spec, 0)
    }

    unsafe fn extract_hicon_from_file(path: &str, index: i32) -> HICON {
        let wide = to_wide(path);
        if path.to_ascii_lowercase().ends_with(".ico") {
            let h = LoadImageW(
                null_mut(),
                wide.as_ptr(),
                IMAGE_ICON,
                48,
                48,
                LR_LOADFROMFILE | LR_DEFAULTSIZE,
            );
            if !h.is_null() {
                return h as HICON;
            }
        }

        let mut large: HICON = null_mut();
        let count = ExtractIconExW(wide.as_ptr(), index, &mut large, null_mut(), 1);
        if count > 0 && !large.is_null() {
            return large;
        }
        null_mut()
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

    /// 使用 DrawIconEx 双通道渲染，兼容 32bpp RGBA、PNG 压缩 ICO、Electron/Qt 应用与传统掩码图标
    unsafe fn hicon_to_png(hicon: HICON) -> Option<Vec<u8>> {
        let size = 48u32;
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
                rgba.extend_from_slice(&[r, g, b, a]);
            }
        } else {
            // 传统非 32bpp 图标：通过黑底与白底差值精确还原抗锯齿 Alpha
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
                rgba.extend_from_slice(&[br, bg, bb, a]);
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

        // 1. 若明确带有 ",index" 或直接指向 .ico/.exe/.dll，优先精准提取
        if target.contains(',') || spec_path.to_ascii_lowercase().ends_with(".ico") {
            hicon = extract_hicon_from_file(spec_path, spec_idx);
        }

        // 2. 若是 .lnk 或普通可执行文件，先查询 Shell IconLocation（覆盖钉钉、Apifox 等自定义快捷方式图标）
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
                let nul_pos = shfi_loc
                    .szDisplayName
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(shfi_loc.szDisplayName.len());
                let icon_file = String::from_utf16_lossy(&shfi_loc.szDisplayName[..nul_pos]);
                if !icon_file.trim().is_empty() {
                    hicon = extract_hicon_from_file(icon_file.trim(), shfi_loc.iIcon);
                }
            }
        }

        // 3. 回退到 SHGetFileInfoW(SHGFI_ICON | SHGFI_LARGEICON)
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

        // 4. 最终回退：直接尝试 ExtractIconExW(spec_path, 0)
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
