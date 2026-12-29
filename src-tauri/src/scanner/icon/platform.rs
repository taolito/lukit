use std::fs;
#[cfg(not(target_os = "windows"))]
use std::path::Path;

#[cfg(target_os = "windows")]
use super::image_util::{
    decode_icon_resource_payload_to_png, encode_rgba_png, expand_windows_env_vars,
    extract_best_png_from_ico_bytes,
};

#[cfg(target_os = "windows")]
pub(super) fn extract_platform_icon_png(target: &str) -> Option<Vec<u8>> {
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
                if let Some((parsed_target, _, _)) = crate::scanner::parse_lnk_bytes(&bytes) {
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
pub(super) fn extract_platform_icon_png(exec: &str) -> Option<Vec<u8>> {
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
