#[cfg(any(target_os = "macos", target_os = "linux"))]
use std::fs;
#[cfg(any(target_os = "macos", target_os = "linux"))]
use std::process::Command;
#[cfg(any(target_os = "macos", target_os = "linux"))]
use std::time::{SystemTime, UNIX_EPOCH};

use std::io::Cursor;

use serde_json::Value;

use crate::error::{LukitError, LukitResult};
use super::image_codec::{
    rgba_to_png_bytes_with_compression, PngCompression,
};

#[derive(Debug, Clone, Copy)]
pub(in crate::plugin::gateway) struct CaptureRegion {
    pub(in crate::plugin::gateway) x: i32,
    pub(in crate::plugin::gateway) y: i32,
    pub(in crate::plugin::gateway) width: u32,
    pub(in crate::plugin::gateway) height: u32,
}

pub(in crate::plugin::gateway) fn parse_capture_region(payload: &Value) -> Option<CaptureRegion> {
    let reg = payload.get("region")?.as_object()?;
    let x = reg.get("x")?.as_i64()? as i32;
    let y = reg.get("y")?.as_i64()? as i32;
    let width = reg.get("width")?.as_u64()? as u32;
    let height = reg.get("height")?.as_u64()? as u32;
    if width == 0 || height == 0 {
        return None;
    }
    Some(CaptureRegion {
        x,
        y,
        width,
        height,
    })
}

/// 仅读取 PNG 头部尺寸，避免为获取宽高完整解码整张位图
fn read_png_dimensions(bytes: &[u8]) -> LukitResult<(u32, u32)> {
    let decoder = png::Decoder::new(Cursor::new(bytes));
    let reader = decoder
        .read_info()
        .map_err(|e| LukitError::InvalidPluginAction(format!("读取 PNG 尺寸头失败：{e}")))?;
    let info = reader.info();
    Ok((info.width, info.height))
}

/// 跨平台屏幕截图（返回 width, height, 原始 PNG 字节；默认使用 Fast 编码以显著降低 4K/多屏延迟）
pub(in crate::plugin::gateway) fn capture_screen_png_bytes(
    region: Option<CaptureRegion>,
    _interactive: bool,
    compression: PngCompression,
) -> LukitResult<(u32, u32, Vec<u8>)> {
    #[cfg(target_os = "windows")]
    {
        use windows_sys::Win32::Graphics::Gdi::{
            BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject, GetDC,
            GetDIBits, ReleaseDC, SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
            DIB_RGB_COLORS, SRCCOPY,
        };
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            GetSystemMetrics, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN,
            SM_YVIRTUALSCREEN,
        };

        let (x, y, width, height) = if let Some(r) = region {
            (r.x, r.y, r.width.clamp(1, 16384), r.height.clamp(1, 16384))
        } else {
            let vx = unsafe { GetSystemMetrics(SM_XVIRTUALSCREEN) };
            let vy = unsafe { GetSystemMetrics(SM_YVIRTUALSCREEN) };
            let vw = unsafe { GetSystemMetrics(SM_CXVIRTUALSCREEN) }.max(1) as u32;
            let vh = unsafe { GetSystemMetrics(SM_CYVIRTUALSCREEN) }.max(1) as u32;
            (vx, vy, vw.min(16384), vh.min(16384))
        };

        unsafe {
            let screen_dc = GetDC(std::ptr::null_mut());
            if screen_dc.is_null() {
                return Err(LukitError::InvalidPluginAction("无法获取屏幕 DC".into()));
            }
            let mem_dc = CreateCompatibleDC(screen_dc);
            let bmp = CreateCompatibleBitmap(screen_dc, width as i32, height as i32);
            if mem_dc.is_null() || bmp.is_null() {
                if !bmp.is_null() {
                    DeleteObject(bmp);
                }
                if !mem_dc.is_null() {
                    DeleteDC(mem_dc);
                }
                ReleaseDC(std::ptr::null_mut(), screen_dc);
                return Err(LukitError::InvalidPluginAction("创建截图位图失败".into()));
            }

            let old_obj = SelectObject(mem_dc, bmp);
            let blt_ok = BitBlt(
                mem_dc,
                0,
                0,
                width as i32,
                height as i32,
                screen_dc,
                x,
                y,
                SRCCOPY,
            );

            let mut bmi: BITMAPINFO = std::mem::zeroed();
            bmi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
            bmi.bmiHeader.biWidth = width as i32;
            // 负高度表示自顶向下排列，直接匹配 PNG 扫描行顺序
            bmi.bmiHeader.biHeight = -(height as i32);
            bmi.bmiHeader.biPlanes = 1;
            bmi.bmiHeader.biBitCount = 32;
            bmi.bmiHeader.biCompression = BI_RGB;

            let mut bgra = vec![0u8; (width as usize) * (height as usize) * 4];
            let lines = if blt_ok != 0 {
                GetDIBits(
                    mem_dc,
                    bmp,
                    0,
                    height,
                    bgra.as_mut_ptr() as *mut _,
                    &mut bmi,
                    DIB_RGB_COLORS,
                )
            } else {
                0
            };

            SelectObject(mem_dc, old_obj);
            DeleteObject(bmp);
            DeleteDC(mem_dc);
            ReleaseDC(std::ptr::null_mut(), screen_dc);

            if blt_ok == 0 || lines == 0 {
                return Err(LukitError::InvalidPluginAction("读取屏幕像素数据失败".into()));
            }

            // BGRA -> RGBA
            for px in bgra.chunks_exact_mut(4) {
                px.swap(0, 2);
                px[3] = 255;
            }
            let png_bytes = rgba_to_png_bytes_with_compression(width, height, &bgra, compression)?;
            return Ok((width, height, png_bytes));
        }
    }

    #[cfg(target_os = "macos")]
    {
        let ts = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0);
        let tmp = std::env::temp_dir().join(format!("lukit_cap_{ts}.png"));
        let mut cmd = Command::new("screencapture");
        cmd.arg("-x");
        if _interactive {
            cmd.arg("-i");
        } else if let Some(r) = region {
            cmd.arg("-R")
                .arg(format!("{},{},{},{}", r.x, r.y, r.width, r.height));
        }
        cmd.arg(&tmp);
        let status = cmd.status()?;
        if !status.success() || !tmp.exists() {
            let _ = fs::remove_file(&tmp);
            return Err(LukitError::InvalidPluginAction("截图已取消或失败".into()));
        }
        let bytes = fs::read(&tmp)?;
        let _ = fs::remove_file(&tmp);
        let _ = compression;
        let (w, h) = read_png_dimensions(&bytes)?;
        return Ok((w, h, bytes));
    }

    #[cfg(target_os = "linux")]
    {
        let ts = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0);
        let tmp = std::env::temp_dir().join(format!("lukit_cap_{ts}.png"));
        let tried = if let Some(r) = region {
            let geom = format!("{},{} {}x{}", r.x, r.y, r.width, r.height);
            Command::new("grim")
                .args(["-g", &geom])
                .arg(&tmp)
                .status()
                .or_else(|_| Command::new("gnome-screenshot").args(["-f"]).arg(&tmp).status())
                .or_else(|_| Command::new("scrot").arg(&tmp).status())
        } else {
            Command::new("grim")
                .arg(&tmp)
                .status()
                .or_else(|_| Command::new("gnome-screenshot").args(["-f"]).arg(&tmp).status())
                .or_else(|_| Command::new("scrot").arg(&tmp).status())
        };
        let ok = tried.map(|s| s.success()).unwrap_or(false);
        if !ok || !tmp.exists() {
            let _ = fs::remove_file(&tmp);
            return Err(LukitError::InvalidPluginAction(
                "Linux 截图需要安装 grim、gnome-screenshot 或 scrot".into(),
            ));
        }
        let bytes = fs::read(&tmp)?;
        let _ = fs::remove_file(&tmp);
        let _ = compression;
        let (w, h) = read_png_dimensions(&bytes)?;
        return Ok((w, h, bytes));
    }

    #[allow(unreachable_code)]
    Err(LukitError::InvalidPluginAction("当前平台不支持截图".into()))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::plugin::gateway) enum CaptureFormat {
    Png,
    RawRgba,
}

pub(in crate::plugin::gateway) fn parse_capture_format(payload: &Value) -> CaptureFormat {
    match payload
        .get("format")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_ascii_lowercase())
        .as_deref()
    {
        Some("raw_rgba") | Some("rgba") | Some("raw") => CaptureFormat::RawRgba,
        _ => CaptureFormat::Png,
    }
}

/// 跨平台屏幕截图（直接返回 width, height, 原始 RGBA 像素字节，跳过 PNG 压缩以实现 4K/多屏零延迟）
pub(in crate::plugin::gateway) fn capture_screen_raw_rgba_bytes(
    region: Option<CaptureRegion>,
    interactive: bool,
) -> LukitResult<(u32, u32, Vec<u8>)> {
    #[cfg(target_os = "windows")]
    {
        use windows_sys::Win32::Graphics::Gdi::{
            BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject, GetDC,
            GetDIBits, ReleaseDC, SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
            DIB_RGB_COLORS, SRCCOPY,
        };
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            GetSystemMetrics, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN,
            SM_YVIRTUALSCREEN,
        };
        let _ = interactive;

        let (x, y, width, height) = if let Some(r) = region {
            (r.x, r.y, r.width.clamp(1, 16384), r.height.clamp(1, 16384))
        } else {
            let vx = unsafe { GetSystemMetrics(SM_XVIRTUALSCREEN) };
            let vy = unsafe { GetSystemMetrics(SM_YVIRTUALSCREEN) };
            let vw = unsafe { GetSystemMetrics(SM_CXVIRTUALSCREEN) }.max(1) as u32;
            let vh = unsafe { GetSystemMetrics(SM_CYVIRTUALSCREEN) }.max(1) as u32;
            (vx, vy, vw.min(16384), vh.min(16384))
        };

        unsafe {
            let screen_dc = GetDC(std::ptr::null_mut());
            if screen_dc.is_null() {
                return Err(LukitError::InvalidPluginAction("无法获取屏幕 DC".into()));
            }
            let mem_dc = CreateCompatibleDC(screen_dc);
            let bmp = CreateCompatibleBitmap(screen_dc, width as i32, height as i32);
            if mem_dc.is_null() || bmp.is_null() {
                if !bmp.is_null() {
                    DeleteObject(bmp);
                }
                if !mem_dc.is_null() {
                    DeleteDC(mem_dc);
                }
                ReleaseDC(std::ptr::null_mut(), screen_dc);
                return Err(LukitError::InvalidPluginAction("创建截图位图失败".into()));
            }

            let old_obj = SelectObject(mem_dc, bmp);
            let blt_ok = BitBlt(
                mem_dc,
                0,
                0,
                width as i32,
                height as i32,
                screen_dc,
                x,
                y,
                SRCCOPY,
            );

            let mut bmi: BITMAPINFO = std::mem::zeroed();
            bmi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
            bmi.bmiHeader.biWidth = width as i32;
            bmi.bmiHeader.biHeight = -(height as i32);
            bmi.bmiHeader.biPlanes = 1;
            bmi.bmiHeader.biBitCount = 32;
            bmi.bmiHeader.biCompression = BI_RGB;

            let mut rgba = vec![0u8; (width as usize) * (height as usize) * 4];
            let lines = if blt_ok != 0 {
                GetDIBits(
                    mem_dc,
                    bmp,
                    0,
                    height,
                    rgba.as_mut_ptr() as *mut _,
                    &mut bmi,
                    DIB_RGB_COLORS,
                )
            } else {
                0
            };

            SelectObject(mem_dc, old_obj);
            DeleteObject(bmp);
            DeleteDC(mem_dc);
            ReleaseDC(std::ptr::null_mut(), screen_dc);

            if blt_ok == 0 || lines == 0 {
                return Err(LukitError::InvalidPluginAction("读取屏幕像素数据失败".into()));
            }

            for px in rgba.chunks_exact_mut(4) {
                px.swap(0, 2);
                px[3] = 255;
            }
            return Ok((width, height, rgba));
        }
    }

    #[cfg(not(target_os = "windows"))]
    {
        let (_, _, png_bytes) = capture_screen_png_bytes(region, interactive, PngCompression::Fast)?;
        decode_png_bytes_to_rgba(&png_bytes)
    }
}
