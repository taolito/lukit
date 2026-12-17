use std::fs;
use std::path::Path;

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use sha2::{Digest, Sha256};

/// 按需提取应用图标并缓存为 PNG，返回可直接用于 <img src> 的 data URI
pub fn extract_app_icon_data_uri(exec: &str, cache_dir: &Path) -> Option<String> {
    if exec.trim().is_empty() {
        return None;
    }

    let _ = fs::create_dir_all(cache_dir);
    let mut hasher = Sha256::new();
    hasher.update(exec.as_bytes());
    let key = hex::encode(hasher.finalize());
    let cache_file = cache_dir.join(format!("{}.png", &key[..16]));

    if let Ok(bytes) = fs::read(&cache_file) {
        if !bytes.is_empty() {
            return Some(format!("data:image/png;base64,{}", STANDARD.encode(bytes)));
        }
    }

    let png_bytes = extract_platform_icon_png(exec)?;
    let _ = fs::write(&cache_file, &png_bytes);
    Some(format!(
        "data:image/png;base64,{}",
        STANDARD.encode(png_bytes)
    ))
}

#[cfg(target_os = "windows")]
fn extract_platform_icon_png(exec: &str) -> Option<Vec<u8>> {
    use std::ffi::OsStr;
    use std::mem::{size_of, zeroed};
    use std::os::windows::ffi::OsStrExt;
    use std::ptr::{null, null_mut};

    use windows_sys::Win32::Graphics::Gdi::{
        DeleteObject, GetDC, GetDIBits, GetObjectW, ReleaseDC, BITMAP, BITMAPINFO,
        BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS,
    };
    use windows_sys::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
    use windows_sys::Win32::UI::Shell::{
        SHGetFileInfoW, SHFILEINFOW, SHGFI_ICON, SHGFI_LARGEICON,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{DestroyIcon, GetIconInfo, ICONINFO};

    let wide: Vec<u16> = OsStr::new(exec)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();

    unsafe {
        let _ = CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32);

        let mut shfi: SHFILEINFOW = zeroed();
        let res = SHGetFileInfoW(
            wide.as_ptr(),
            0,
            &mut shfi,
            size_of::<SHFILEINFOW>() as u32,
            SHGFI_ICON | SHGFI_LARGEICON,
        );
        if res == 0 || shfi.hIcon.is_null() {
            return None;
        }

        let hicon = shfi.hIcon;
        let mut icon_info: ICONINFO = zeroed();
        if GetIconInfo(hicon, &mut icon_info) == 0 {
            DestroyIcon(hicon);
            return None;
        }

        let png_result = (|| -> Option<Vec<u8>> {
            let hbm_color = icon_info.hbmColor;
            if hbm_color.is_null() {
                return None;
            }

            let mut bmp: BITMAP = zeroed();
            if GetObjectW(
                hbm_color as _,
                size_of::<BITMAP>() as i32,
                &mut bmp as *mut _ as *mut _,
            ) == 0
            {
                return None;
            }

            let width = bmp.bmWidth.unsigned_abs();
            let height = bmp.bmHeight.unsigned_abs();
            if width == 0 || height == 0 || width > 256 || height > 256 {
                return None;
            }

            let hdc = GetDC(null_mut());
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

            let pixel_count = (width as usize) * (height as usize);
            let mut bgra = vec![0u8; pixel_count * 4];
            let lines = GetDIBits(
                hdc,
                hbm_color,
                0,
                height,
                bgra.as_mut_ptr() as *mut _,
                &mut bmi,
                DIB_RGB_COLORS,
            );

            // 若颜色位图不含 Alpha（旧式图标），则结合 hbmMask 还原透明度
            let has_alpha = bgra.chunks_exact(4).any(|px| px[3] != 0);
            let mut mask_bgra: Option<Vec<u8>> = None;
            if !has_alpha && !icon_info.hbmMask.is_null() {
                let mut mask_buf = vec![0u8; pixel_count * 4];
                let mask_lines = GetDIBits(
                    hdc,
                    icon_info.hbmMask,
                    0,
                    height,
                    mask_buf.as_mut_ptr() as *mut _,
                    &mut bmi,
                    DIB_RGB_COLORS,
                );
                if mask_lines > 0 {
                    mask_bgra = Some(mask_buf);
                }
            }

            ReleaseDC(null_mut(), hdc);

            if lines == 0 {
                return None;
            }

            let mut rgba = Vec::with_capacity(pixel_count * 4);
            for i in 0..pixel_count {
                let base = i * 4;
                let b = bgra[base];
                let g = bgra[base + 1];
                let r = bgra[base + 2];
                let a = if has_alpha {
                    bgra[base + 3]
                } else if let Some(ref mask) = mask_bgra {
                    if mask[base] == 0 {
                        255
                    } else {
                        0
                    }
                } else {
                    255
                };
                rgba.extend_from_slice(&[r, g, b, a]);
            }

            encode_rgba_png(width, height, &rgba)
        })();

        if !icon_info.hbmColor.is_null() {
            DeleteObject(icon_info.hbmColor as _);
        }
        if !icon_info.hbmMask.is_null() {
            DeleteObject(icon_info.hbmMask as _);
        }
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
