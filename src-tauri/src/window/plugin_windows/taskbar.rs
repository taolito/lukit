use std::path::{Path, PathBuf};

use tauri::{AppHandle, Manager, WebviewWindow};

use crate::paths::LukitPaths;
use crate::plugin::manifest::{is_safe_relative_entry, PluginManifest};

/// 与 tauri.conf.json identifier 及 NSIS BUNDLEID 保持一致的宿主 AppUserModelID
const HOST_AUMID: &str = crate::plugin::gateway::APP_USER_MODEL_ID;
/// Windows AppUserModelID 最大字符数限制（MSDN 规范：不超过 128 字符）
const MAX_AUMID_LEN: usize = 128;

const DEFAULT_ICON_CANDIDATES: &[&str] = &[
    "icon.png",
    "icon.ico",
    "logo.png",
    "logo.ico",
    "assets/icon.png",
    "assets/icon.ico",
    "assets/logo.png",
    "assets/logo.ico",
];

fn sanitize_aumid_segment(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut prev_sep = false;
    for ch in raw.trim().chars() {
        if ch.is_ascii_alphanumeric() || ch == '-' {
            out.push(ch);
            prev_sep = false;
        } else if ch == '_' || ch == '.' {
            if !out.is_empty() && !prev_sep {
                out.push(ch);
                prev_sep = true;
            }
        } else if !out.is_empty() && !prev_sep {
            out.push('_');
            prev_sep = true;
        }
    }
    let trimmed = out.trim_matches(|c| c == '.' || c == '_' || c == '-');
    if trimmed.is_empty() {
        "default".to_string()
    } else {
        trimmed.to_string()
    }
}

fn fnv1a_32(input: &str) -> u32 {
    let mut hash: u32 = 0x811c_9dc5;
    for b in input.as_bytes() {
        hash ^= *b as u32;
        hash = hash.wrapping_mul(0x0100_0193);
    }
    hash
}

fn clamp_aumid(raw: String) -> String {
    if raw.len() <= MAX_AUMID_LEN {
        return raw;
    }
    let hash = format!("{:08x}", fnv1a_32(&raw));
    let keep = MAX_AUMID_LEN.saturating_sub(hash.len() + 1);
    let prefix = raw[..keep].trim_end_matches(|c| c == '.' || c == '_' || c == '-');
    format!("{prefix}.{hash}")
}

/// 根据插件 ID、窗口 label 与显式声明的 `taskbarGroup` 解析 Windows 窗口级 AppUserModelID：
/// - 省略 / `"plugin"` / `"default"`：按插件独立分组（`com.taolito.lukit.plugin.<plugin_id>`），与宿主和其他插件分离；
/// - `"window"` / `"isolated"` / `"independent"`：按窗口实例完全独立（每个窗口独立任务栏图标，不合并分组）；
/// - `"host"` / `"lukit"`：显式并入 Lukit 宿主主分组（`com.taolito.lukit`）；
/// - 其他非空自定义标识：按插件内自定义分组名聚合（`com.taolito.lukit.plugin.<plugin_id>.g.<group>`）。
pub(super) fn resolve_taskbar_aumid(
    plugin_id: &str,
    window_label: &str,
    taskbar_group: Option<&str>,
) -> String {
    let plugin_seg = sanitize_aumid_segment(plugin_id);
    let normalized = taskbar_group.map(str::trim).filter(|s| !s.is_empty());
    let candidate = match normalized.map(str::to_ascii_lowercase).as_deref() {
        Some("host") | Some("lukit") => HOST_AUMID.to_string(),
        Some("window") | Some("isolated") | Some("independent") => {
            let prefix = crate::window::layout::plugin_window_prefix(plugin_id);
            let suffix = window_label.strip_prefix(&prefix).unwrap_or(window_label);
            let win_seg = sanitize_aumid_segment(suffix);
            format!("{HOST_AUMID}.plugin.{plugin_seg}.w.{win_seg}")
        }
        None | Some("plugin") | Some("default") => {
            format!("{HOST_AUMID}.plugin.{plugin_seg}")
        }
        Some(_) => {
            let group_seg = sanitize_aumid_segment(normalized.unwrap_or("default"));
            format!("{HOST_AUMID}.plugin.{plugin_seg}.g.{group_seg}")
        }
    };
    clamp_aumid(candidate)
}

fn is_supported_icon_ext(path: &Path) -> bool {
    matches!(
        path.extension()
            .and_then(|e| e.to_str())
            .map(str::to_ascii_lowercase)
            .as_deref(),
        Some("png") | Some("ico")
    )
}

/// 解析插件任务栏图标的本地磁盘路径（仅允许位于插件包目录内的安全相对路径，支持 `.png` / `.ico`）。
pub(super) fn resolve_plugin_taskbar_icon_path(
    paths: &LukitPaths,
    plugin_id: &str,
    manifest: Option<&PluginManifest>,
    explicit_icon: Option<&str>,
) -> Option<PathBuf> {
    let plugin_dir = paths.plugin_dir(plugin_id);
    let try_rel = |rel: &str| -> Option<PathBuf> {
        let trimmed = rel.trim();
        if trimmed.is_empty()
            || trimmed.starts_with("http://")
            || trimmed.starts_with("https://")
            || trimmed.starts_with("data:")
            || !is_safe_relative_entry(trimmed)
        {
            return None;
        }
        let full = plugin_dir.join(trimmed);
        if full.is_file() && is_supported_icon_ext(&full) {
            return Some(full);
        }
        // 若 manifest.icon 指向同名 .svg，顺带探测同目录同名 .png / .ico
        if full
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.eq_ignore_ascii_case("svg"))
            .unwrap_or(false)
        {
            for ext in ["png", "ico"] {
                let alt = full.with_extension(ext);
                if alt.is_file() {
                    return Some(alt);
                }
            }
        }
        None
    };

    if let Some(raw) = explicit_icon {
        if let Some(path) = try_rel(raw) {
            return Some(path);
        }
    }
    if let Some(m) = manifest {
        if let Some(raw) = m.icon.as_deref() {
            if let Some(path) = try_rel(raw) {
                return Some(path);
            }
        }
    }
    for candidate in DEFAULT_ICON_CANDIDATES {
        let full = plugin_dir.join(candidate);
        if full.is_file() {
            return Some(full);
        }
    }
    None
}

/// 从 `.ico` 二进制中挑选最高分辨率的帧并解码为 RGBA 图像（支持 PNG 压缩帧与 32bpp DIB 帧）。
pub(super) fn decode_ico_bytes_to_tauri_image(bytes: &[u8]) -> Option<tauri::image::Image<'static>> {
    if bytes.len() < 6 {
        return None;
    }
    let reserved = u16::from_le_bytes([bytes[0], bytes[1]]);
    let ico_type = u16::from_le_bytes([bytes[2], bytes[3]]);
    let count = u16::from_le_bytes([bytes[4], bytes[5]]) as usize;
    if reserved != 0 || ico_type != 1 || count == 0 {
        return None;
    }
    let dir_end = 6usize.checked_add(count.checked_mul(16)?)?;
    if bytes.len() < dir_end {
        return None;
    }

    struct IcoEntry {
        w: u32,
        h: u32,
        bpp: u16,
        offset: usize,
        size: usize,
    }

    let mut entries = Vec::with_capacity(count);
    for i in 0..count {
        let base = 6 + i * 16;
        let w = if bytes[base] == 0 { 256 } else { bytes[base] as u32 };
        let h = if bytes[base + 1] == 0 { 256 } else { bytes[base + 1] as u32 };
        let bpp = u16::from_le_bytes([bytes[base + 6], bytes[base + 7]]);
        let size = u32::from_le_bytes([
            bytes[base + 8],
            bytes[base + 9],
            bytes[base + 10],
            bytes[base + 11],
        ]) as usize;
        let offset = u32::from_le_bytes([
            bytes[base + 12],
            bytes[base + 13],
            bytes[base + 14],
            bytes[base + 15],
        ]) as usize;
        if size > 0 && offset.checked_add(size).map(|end| end <= bytes.len()).unwrap_or(false) {
            entries.push(IcoEntry {
                w,
                h,
                bpp,
                offset,
                size,
            });
        }
    }
    // 优先选择 32bpp 且像素面积最大的帧（如 256x256 / 64x64 / 48x48）
    entries.sort_by(|a, b| {
        let a_area = a.w.saturating_mul(a.h);
        let b_area = b.w.saturating_mul(b.h);
        b_area.cmp(&a_area).then_with(|| b.bpp.cmp(&a.bpp))
    });

    for entry in entries {
        let slice = &bytes[entry.offset..entry.offset + entry.size];
        // 1) PNG 压缩帧（Vista+ 标准 256x256 ICO）
        if slice.len() >= 8 && &slice[..8] == b"\x89PNG\r\n\x1a\n" {
            if let Ok(img) = tauri::image::Image::from_bytes(slice) {
                return Some(img.to_owned());
            }
            continue;
        }
        // 2) 32bpp 未压缩 BGRA DIB 帧（BITMAPINFOHEADER = 40 字节）
        if slice.len() < 40 {
            continue;
        }
        let header_size = u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]) as usize;
        if header_size < 40 || slice.len() < header_size {
            continue;
        }
        let bi_width = i32::from_le_bytes([slice[4], slice[5], slice[6], slice[7]]);
        let bi_height = i32::from_le_bytes([slice[8], slice[9], slice[10], slice[11]]);
        let bit_count = u16::from_le_bytes([slice[14], slice[15]]);
        let compression = u32::from_le_bytes([slice[16], slice[17], slice[18], slice[19]]);
        if bit_count != 32 || compression != 0 || bi_width <= 0 || bi_height == 0 {
            continue;
        }
        let w = bi_width as u32;
        let top_down = bi_height < 0;
        let raw_h = bi_height.unsigned_abs();
        // ICO DIB 中 biHeight 通常包含 XOR + AND 两份掩码高度，即 2 * 实际高度
        let h = if raw_h == entry.h * 2 {
            entry.h
        } else {
            (raw_h / 2).max(1)
        };
        let pixel_bytes = (w as usize).checked_mul(h as usize)?.checked_mul(4)?;
        if slice.len() < header_size + pixel_bytes {
            continue;
        }
        let src = &slice[header_size..header_size + pixel_bytes];
        let mut rgba = vec![0u8; pixel_bytes];
        let row_stride = (w as usize) * 4;
        for y in 0..(h as usize) {
            let src_y = if top_down { y } else { (h as usize) - 1 - y };
            let src_row = &src[src_y * row_stride..(src_y + 1) * row_stride];
            let dst_row = &mut rgba[y * row_stride..(y + 1) * row_stride];
            for x in 0..(w as usize) {
                let i = x * 4;
                dst_row[i] = src_row[i + 2];     // R
                dst_row[i + 1] = src_row[i + 1]; // G
                dst_row[i + 2] = src_row[i];     // B
                dst_row[i + 3] = src_row[i + 3]; // A
            }
        }
        return Some(tauri::image::Image::new_owned(rgba, w, h));
    }
    None
}

pub(super) fn decode_icon_file_to_tauri_image(path: &Path) -> Option<tauri::image::Image<'static>> {
    let bytes = std::fs::read(path).ok()?;
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase);
    match ext.as_deref() {
        Some("png") => tauri::image::Image::from_bytes(&bytes)
            .ok()
            .map(|img| img.to_owned()),
        Some("ico") => decode_ico_bytes_to_tauri_image(&bytes),
        _ => None,
    }
}

/// 为显式声明进入系统任务栏的插件窗口配置独立任务栏图标与任务栏分组（Windows AppUserModelID）。
/// 须在窗口首次显示（`visible(false)` -> `show`）之前调用，确保 Windows Shell 在初次接管任务栏按钮时立即生效。
pub(super) fn configure_plugin_window_taskbar(
    app: &AppHandle,
    win: &WebviewWindow,
    plugin_id: &str,
    label: &str,
    window_title: &str,
    taskbar_group: Option<&str>,
    taskbar_icon: Option<&str>,
) {
    let (manifest_opt, icon_path) = if let Some(state) = app.try_state::<crate::commands::AppState>() {
        let manifest = crate::plugin::cache::get_enabled_manifest_cached(&state.paths, plugin_id).ok();
        let icon = resolve_plugin_taskbar_icon_path(
            &state.paths,
            plugin_id,
            manifest.as_ref(),
            taskbar_icon,
        );
        (manifest, icon)
    } else {
        (None, None)
    };

    if let Some(path) = icon_path.as_deref() {
        if let Some(img) = decode_icon_file_to_tauri_image(path) {
            let _ = win.set_icon(img);
        }
    }

    #[cfg(target_os = "windows")]
    {
        let aumid = resolve_taskbar_aumid(plugin_id, label, taskbar_group);
        let display_name = manifest_opt
            .as_ref()
            .map(|m| m.name.trim().to_string())
            .filter(|s| !s.is_empty())
            .or_else(|| {
                let t = window_title.trim();
                if t.is_empty() { None } else { Some(t.to_string()) }
            })
            .unwrap_or_else(|| plugin_id.to_string());
        let ico_resource = icon_path
            .as_deref()
            .filter(|p| {
                p.extension()
                    .and_then(|e| e.to_str())
                    .map(|e| e.eq_ignore_ascii_case("ico"))
                    .unwrap_or(false)
            })
            .map(|p| {
                let canonical = std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
                let clean = crate::plugin::gateway::strip_windows_verbatim_prefix(&canonical);
                format!("{clean},0")
            });
        apply_windows_taskbar_identity(win, aumid, display_name, ico_resource);
    }

    #[cfg(not(target_os = "windows"))]
    {
        let _ = (manifest_opt, label, window_title, taskbar_group);
    }
}

#[cfg(target_os = "windows")]
const PKEY_APP_USER_MODEL_ID: windows::Win32::Foundation::PROPERTYKEY =
    windows::Win32::Foundation::PROPERTYKEY {
        fmtid: windows::core::GUID::from_u128(0x9F4C2855_9F79_4B39_A8D0_E1D42DE1D5F3),
        pid: 5,
    };

#[cfg(target_os = "windows")]
const PKEY_APP_USER_MODEL_RELAUNCH_DISPLAY_NAME: windows::Win32::Foundation::PROPERTYKEY =
    windows::Win32::Foundation::PROPERTYKEY {
        fmtid: windows::core::GUID::from_u128(0x9F4C2855_9F79_4B39_A8D0_E1D42DE1D5F3),
        pid: 4,
    };

#[cfg(target_os = "windows")]
const PKEY_APP_USER_MODEL_RELAUNCH_ICON_RESOURCE: windows::Win32::Foundation::PROPERTYKEY =
    windows::Win32::Foundation::PROPERTYKEY {
        fmtid: windows::core::GUID::from_u128(0x9F4C2855_9F79_4B39_A8D0_E1D42DE1D5F3),
        pid: 3,
    };

#[cfg(target_os = "windows")]
const PKEY_APP_USER_MODEL_PREVENT_PINNING: windows::Win32::Foundation::PROPERTYKEY =
    windows::Win32::Foundation::PROPERTYKEY {
        fmtid: windows::core::GUID::from_u128(0x9F4C2855_9F79_4B39_A8D0_E1D42DE1D5F3),
        pid: 9,
    };

#[cfg(target_os = "windows")]
unsafe fn set_prop_string(
    store: &windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore,
    key: &windows::Win32::Foundation::PROPERTYKEY,
    value: &str,
) {
    use std::mem::ManuallyDrop;
    use windows::Win32::System::Com::StructuredStorage::{
        PROPVARIANT, PROPVARIANT_0, PROPVARIANT_0_0, PROPVARIANT_0_0_0,
    };
    use windows::Win32::System::Variant::VT_LPWSTR;
    use windows_core::PWSTR;

    let mut wide: Vec<u16> = value.encode_utf16().chain(std::iter::once(0)).collect();
    let pv = PROPVARIANT {
        Anonymous: PROPVARIANT_0 {
            Anonymous: ManuallyDrop::new(PROPVARIANT_0_0 {
                vt: VT_LPWSTR,
                wReserved1: 0,
                wReserved2: 0,
                wReserved3: 0,
                Anonymous: PROPVARIANT_0_0_0 {
                    pwszVal: PWSTR(wide.as_mut_ptr()),
                },
            }),
        },
    };
    let _ = store.SetValue(key, &pv);
}

#[cfg(target_os = "windows")]
unsafe fn set_prop_bool(
    store: &windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore,
    key: &windows::Win32::Foundation::PROPERTYKEY,
    value: bool,
) {
    use std::mem::ManuallyDrop;
    use windows::Win32::Foundation::{VARIANT_FALSE, VARIANT_TRUE};
    use windows::Win32::System::Com::StructuredStorage::{
        PROPVARIANT, PROPVARIANT_0, PROPVARIANT_0_0, PROPVARIANT_0_0_0,
    };
    use windows::Win32::System::Variant::VT_BOOL;

    let pv = PROPVARIANT {
        Anonymous: PROPVARIANT_0 {
            Anonymous: ManuallyDrop::new(PROPVARIANT_0_0 {
                vt: VT_BOOL,
                wReserved1: 0,
                wReserved2: 0,
                wReserved3: 0,
                Anonymous: PROPVARIANT_0_0_0 {
                    boolVal: if value { VARIANT_TRUE } else { VARIANT_FALSE },
                },
            }),
        },
    };
    let _ = store.SetValue(key, &pv);
}

#[cfg(target_os = "windows")]
fn apply_windows_taskbar_identity(
    win: &WebviewWindow,
    aumid: String,
    display_name: String,
    ico_resource: Option<String>,
) {
    use windows::Win32::Foundation::HWND as WinHwnd;
    use windows::Win32::UI::Shell::PropertiesSystem::{
        IPropertyStore, SHGetPropertyStoreForWindow,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetWindowLongPtrW, SetWindowLongPtrW, SetWindowPos, GWL_EXSTYLE, SWP_FRAMECHANGED,
        SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOOWNERZORDER, SWP_NOSIZE, SWP_NOZORDER, WS_EX_APPWINDOW,
        WS_EX_TOOLWINDOW,
    };

    let _ = super::appearance::run_on_window_ui_thread_sync(win, move |hwnd| unsafe {
        // 确保即使无边框（WS_POPUP）插件窗口也携带 WS_EX_APPWINDOW 且不含 WS_EX_TOOLWINDOW
        let ex_style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        let next_ex = (ex_style | (WS_EX_APPWINDOW as isize)) & !(WS_EX_TOOLWINDOW as isize);
        if next_ex != ex_style {
            let _ = SetWindowLongPtrW(hwnd, GWL_EXSTYLE, next_ex);
            let _ = SetWindowPos(
                hwnd,
                std::ptr::null_mut(),
                0,
                0,
                0,
                0,
                SWP_NOMOVE
                    | SWP_NOSIZE
                    | SWP_NOZORDER
                    | SWP_NOACTIVATE
                    | SWP_NOOWNERZORDER
                    | SWP_FRAMECHANGED,
            );
        }

        if let Ok(store) = SHGetPropertyStoreForWindow::<IPropertyStore>(WinHwnd(hwnd)) {
            set_prop_string(&store, &PKEY_APP_USER_MODEL_ID, &aumid);

            // 若与宿主 AUMID 分离，禁止任务栏右键固定无重启命令的瞬态插件分组
            if aumid != HOST_AUMID {
                set_prop_bool(&store, &PKEY_APP_USER_MODEL_PREVENT_PINNING, true);
            }

            if !display_name.is_empty() {
                set_prop_string(
                    &store,
                    &PKEY_APP_USER_MODEL_RELAUNCH_DISPLAY_NAME,
                    &display_name,
                );
            }

            if let Some(icon_res) = ico_resource.as_deref() {
                set_prop_string(&store, &PKEY_APP_USER_MODEL_RELAUNCH_ICON_RESOURCE, icon_res);
            }

            let _ = store.Commit();
        }
    });
}

/// 窗口销毁前清理 Windows Shell 属性存储（遵循 MSDN SHGetPropertyStoreForWindow 内存释放规范）。
pub(super) fn clear_plugin_window_taskbar(win: &WebviewWindow) {
    #[cfg(target_os = "windows")]
    {
        use windows::Win32::Foundation::HWND as WinHwnd;
        use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
        use windows::Win32::UI::Shell::PropertiesSystem::{
            IPropertyStore, SHGetPropertyStoreForWindow,
        };

        if let Ok(raw_hwnd) = win.hwnd() {
            unsafe {
                if let Ok(store) = SHGetPropertyStoreForWindow::<IPropertyStore>(WinHwnd(raw_hwnd.0))
                {
                    let empty = PROPVARIANT::default();
                    let _ = store.SetValue(&PKEY_APP_USER_MODEL_ID, &empty);
                    let _ = store.SetValue(&PKEY_APP_USER_MODEL_PREVENT_PINNING, &empty);
                    let _ = store.SetValue(&PKEY_APP_USER_MODEL_RELAUNCH_DISPLAY_NAME, &empty);
                    let _ = store.SetValue(&PKEY_APP_USER_MODEL_RELAUNCH_ICON_RESOURCE, &empty);
                    let _ = store.Commit();
                }
            }
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = win;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolve_taskbar_aumid_modes() {
        assert_eq!(
            resolve_taskbar_aumid("json-editor", "plugin-win-json-editor-main", None),
            "com.taolito.lukit.plugin.json-editor"
        );
        assert_eq!(
            resolve_taskbar_aumid("json-editor", "plugin-win-json-editor-main", Some("plugin")),
            "com.taolito.lukit.plugin.json-editor"
        );
        assert_eq!(
            resolve_taskbar_aumid("json-editor", "plugin-win-json-editor-main", Some("host")),
            "com.taolito.lukit"
        );
        assert_eq!(
            resolve_taskbar_aumid("json-editor", "plugin-win-json-editor-main", Some("window")),
            "com.taolito.lukit.plugin.json-editor.w.main"
        );
        assert_eq!(
            resolve_taskbar_aumid("json-editor", "plugin-win-json-editor-main", Some("diff-view")),
            "com.taolito.lukit.plugin.json-editor.g.diff-view"
        );
    }

    #[test]
    fn resolve_taskbar_aumid_respects_128_char_limit() {
        let long_group = "a".repeat(200);
        let aumid = resolve_taskbar_aumid("my-plugin", "plugin-win-my-plugin-main", Some(&long_group));
        assert!(aumid.len() <= MAX_AUMID_LEN);
        assert!(aumid.starts_with("com.taolito.lukit.plugin.my-plugin.g."));
    }

    #[test]
    fn decode_ico_32bpp_dib_frame() {
        // 构造一个最小的 2x2 32bpp ICO（含 6B 头 + 16B 目录项 + 40B BITMAPINFOHEADER + 16B BGRA 像素）
        let mut ico = Vec::new();
        ico.extend_from_slice(&0u16.to_le_bytes()); // reserved
        ico.extend_from_slice(&1u16.to_le_bytes()); // type = ICO
        ico.extend_from_slice(&1u16.to_le_bytes()); // count = 1
        // directory entry
        ico.push(2); // width
        ico.push(2); // height
        ico.push(0); // color count
        ico.push(0); // reserved
        ico.extend_from_slice(&1u16.to_le_bytes()); // planes
        ico.extend_from_slice(&32u16.to_le_bytes()); // bpp
        let img_size: u32 = 40 + 16;
        let img_offset: u32 = 6 + 16;
        ico.extend_from_slice(&img_size.to_le_bytes());
        ico.extend_from_slice(&img_offset.to_le_bytes());
        // BITMAPINFOHEADER
        ico.extend_from_slice(&40u32.to_le_bytes()); // biSize
        ico.extend_from_slice(&2i32.to_le_bytes()); // biWidth
        ico.extend_from_slice(&4i32.to_le_bytes()); // biHeight (2 * 2)
        ico.extend_from_slice(&1u16.to_le_bytes()); // biPlanes
        ico.extend_from_slice(&32u16.to_le_bytes()); // biBitCount
        ico.extend_from_slice(&0u32.to_le_bytes()); // biCompression = BI_RGB
        ico.extend_from_slice(&[0u8; 20]); // remaining header fields
        // 4 pixels BGRA (bottom-up): bottom row = blue, top row = red
        let bottom_pixel = [255u8, 0, 0, 255]; // B=255 -> RGBA (0,0,255,255)
        let top_pixel = [0u8, 0, 255, 255]; // R=255 -> RGBA (255,0,0,255)
        ico.extend_from_slice(&bottom_pixel);
        ico.extend_from_slice(&bottom_pixel);
        ico.extend_from_slice(&top_pixel);
        ico.extend_from_slice(&top_pixel);

        let img = decode_ico_bytes_to_tauri_image(&ico).expect("should decode 32bpp ICO");
        assert_eq!(img.width(), 2);
        assert_eq!(img.height(), 2);
        // top-left pixel should be red (R=255, G=0, B=0, A=255)
        assert_eq!(&img.rgba()[0..4], &[255, 0, 0, 255]);
        // bottom-left pixel should be blue (R=0, G=0, B=255, A=255)
        assert_eq!(&img.rgba()[8..12], &[0, 0, 255, 255]);
    }
}
