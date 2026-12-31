use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager, WebviewWindow};

use crate::error::{LukitError, LukitResult};

use super::appearance::resolve_owned_plugin_window;

/// 单个插件窗口允许设置的最大交互矩形数量，防止异常脚本耗尽 GDI 句柄
pub const MAX_HIT_TEST_RECTS: usize = 32;

/// 独立插件窗口动态可交互区域矩形（区域内正常响应渲染与鼠标事件，区域外自动穿透给底层窗口）
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HitTestRect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    /// 可选圆角半径（与 coordinateSpace 单位一致）
    #[serde(default)]
    pub radius: Option<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HitCoordSpace {
    #[default]
    Logical,
    Physical,
}

impl HitCoordSpace {
    pub fn parse(raw: Option<&str>) -> Self {
        match raw.map(str::trim).map(str::to_ascii_lowercase).as_deref() {
            Some("physical") => Self::Physical,
            _ => Self::Logical,
        }
    }
}

#[derive(Debug, Clone)]
struct StoredHitRegion {
    rects: Vec<HitTestRect>,
    space: HitCoordSpace,
    last_hash: u64,
}

static PLUGIN_HIT_REGION_MAP: OnceLock<Mutex<HashMap<String, StoredHitRegion>>> = OnceLock::new();

fn hit_region_map() -> &'static Mutex<HashMap<String, StoredHitRegion>> {
    PLUGIN_HIT_REGION_MAP.get_or_init(|| Mutex::new(HashMap::new()))
}

/// 独立窗口销毁时清理对应的动态交互区域缓存
pub(in crate::window) fn clear_plugin_window_hit_region(label: &str) {
    if let Ok(mut map) = hit_region_map().lock() {
        map.remove(label);
    }
}

fn validate_hit_rects(rects: &[HitTestRect]) -> LukitResult<()> {
    if rects.len() > MAX_HIT_TEST_RECTS {
        return Err(LukitError::InvalidPluginAction(format!(
            "window.setHitTestRects 最多支持 {MAX_HIT_TEST_RECTS} 个矩形，当前传入 {}",
            rects.len()
        )));
    }
    for (idx, rc) in rects.iter().enumerate() {
        if !rc.x.is_finite()
            || !rc.y.is_finite()
            || !rc.width.is_finite()
            || !rc.height.is_finite()
            || rc.width < 0.0
            || rc.height < 0.0
        {
            return Err(LukitError::InvalidPluginAction(format!(
                "window.setHitTestRects 第 {idx} 个矩形坐标或尺寸无效"
            )));
        }
        if let Some(rad) = rc.radius {
            if !rad.is_finite() || rad < 0.0 {
                return Err(LukitError::InvalidPluginAction(format!(
                    "window.setHitTestRects 第 {idx} 个矩形圆角半径无效"
                )));
            }
        }
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct PhysicalHitRect {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
    diameter: i32,
}

fn resolve_physical_rects(rects: &[HitTestRect], scale: f64) -> Vec<PhysicalHitRect> {
    let safe_scale = if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    };
    let mut out = Vec::with_capacity(rects.len());
    for rc in rects {
        let l = (rc.x * safe_scale).floor().clamp(-32768.0, 32768.0) as i32;
        let t = (rc.y * safe_scale).floor().clamp(-32768.0, 32768.0) as i32;
        let w = (rc.width * safe_scale).ceil().clamp(0.0, 32768.0) as i32;
        let h = (rc.height * safe_scale).ceil().clamp(0.0, 32768.0) as i32;
        if w <= 0 || h <= 0 {
            continue;
        }
        let r = l.saturating_add(w);
        let b = t.saturating_add(h);
        let max_rad = (w.min(h) as f64) * 0.5;
        let rad = (rc.radius.unwrap_or(0.0).max(0.0) * safe_scale).min(max_rad);
        let diameter = if rad >= 1.0 {
            (rad * 2.0).round() as i32
        } else {
            0
        };
        out.push(PhysicalHitRect {
            left: l,
            top: t,
            right: r,
            bottom: b,
            diameter,
        });
    }
    out
}

fn hash_physical_rects(rects: &[PhysicalHitRect]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for rc in rects {
        for v in [
            rc.left as u64,
            rc.top as u64,
            rc.right as u64,
            rc.bottom as u64,
            rc.diameter as u64,
        ] {
            h ^= v;
            h = h.wrapping_mul(0x0100_0000_01b3);
        }
    }
    if h == 0 {
        1
    } else {
        h
    }
}

#[cfg(target_os = "windows")]
fn apply_physical_region_windows(win: &WebviewWindow, rects_opt: Option<&[PhysicalHitRect]>) {
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::Graphics::Gdi::{
        CombineRgn, CreateRectRgn, CreateRoundRectRgn, DeleteObject, SetWindowRgn, HRGN, RGN_OR,
    };

    let Ok(raw_hwnd) = win.hwnd() else {
        return;
    };
    let hwnd = raw_hwnd.0 as HWND;

    let Some(rects) = rects_opt else {
        unsafe {
            let _ = SetWindowRgn(hwnd, std::ptr::null_mut(), 1);
        }
        return;
    };

    unsafe {
        if rects.is_empty() {
            let empty = CreateRectRgn(0, 0, 0, 0);
            if !empty.is_null() && SetWindowRgn(hwnd, empty, 0) == 0 {
                let _ = DeleteObject(empty);
            }
            return;
        }

        let mut combined: HRGN = std::ptr::null_mut();
        for rc in rects {
            let part = if rc.diameter >= 2 {
                // Win32 CreateRoundRectRgn 右/下边界为排他坐标，+1 防止裁切 1px 描边
                CreateRoundRectRgn(
                    rc.left,
                    rc.top,
                    rc.right.saturating_add(1),
                    rc.bottom.saturating_add(1),
                    rc.diameter,
                    rc.diameter,
                )
            } else {
                CreateRectRgn(rc.left, rc.top, rc.right, rc.bottom)
            };
            if part.is_null() {
                continue;
            }
            if combined.is_null() {
                combined = part;
            } else {
                let _ = CombineRgn(combined, combined, part, RGN_OR);
                let _ = DeleteObject(part);
            }
        }

        if combined.is_null() {
            combined = CreateRectRgn(0, 0, 0, 0);
        }
        // SetWindowRgn 成功时由系统接管 hrgn 所有权，仅失败时手动释放
        if !combined.is_null() && SetWindowRgn(hwnd, combined, 0) == 0 {
            let _ = DeleteObject(combined);
        }
    }
}

#[cfg(not(target_os = "windows"))]
fn apply_physical_region_windows(_win: &WebviewWindow, _rects_opt: Option<&[PhysicalHitRect]>) {}

fn apply_stored_region_on_ui_thread(
    win: &WebviewWindow,
    label: &str,
    scale_override: Option<f64>,
    force: bool,
) {
    let snapshot = {
        let Ok(map) = hit_region_map().lock() else {
            return;
        };
        map.get(label)
            .map(|entry| (entry.rects.clone(), entry.space, entry.last_hash))
    };

    let Some((rects, space, prev_hash)) = snapshot else {
        apply_physical_region_windows(win, None);
        return;
    };

    let scale = match space {
        HitCoordSpace::Physical => 1.0,
        HitCoordSpace::Logical => scale_override
            .filter(|s| s.is_finite() && *s > 0.0)
            .or_else(|| win.scale_factor().ok().filter(|s| s.is_finite() && *s > 0.0))
            .unwrap_or(1.0),
    };

    let phys_rects = resolve_physical_rects(&rects, scale);
    let next_hash = hash_physical_rects(&phys_rects);
    if !force && prev_hash == next_hash {
        return;
    }

    apply_physical_region_windows(win, Some(&phys_rects));

    if let Ok(mut map) = hit_region_map().lock() {
        if let Some(entry) = map.get_mut(label) {
            entry.last_hash = next_hash;
        }
    }
}

/// 窗口尺寸变化（含最小化恢复）或 DPI 缩放变更时，自动按最新缩放比重新贴合动态交互区域
pub(in crate::window) fn reapply_plugin_window_hit_region(
    win: &WebviewWindow,
    label: &str,
    scale_override: Option<f64>,
) {
    let has_region = hit_region_map()
        .lock()
        .ok()
        .map(|m| m.contains_key(label))
        .unwrap_or(false);
    if !has_region {
        return;
    }
    let app = win.app_handle().clone();
    let app_clone = app.clone();
    let label_owned = label.to_string();
    let _ = app.run_on_main_thread(move || {
        if let Some(w) = app_clone.get_webview_window(&label_owned) {
            apply_stored_region_on_ui_thread(&w, &label_owned, scale_override, true);
        }
    });
}

/// 为指定插件独立窗口设置动态可交互区域（rects = None 时恢复完整矩形窗口）
pub fn set_plugin_window_hit_test_rects(
    app: &AppHandle,
    plugin_id: &str,
    label_opt: Option<&str>,
    rects_opt: Option<Vec<HitTestRect>>,
    space: HitCoordSpace,
) -> LukitResult<usize> {
    let win = resolve_owned_plugin_window(app, plugin_id, label_opt)?;
    let label = win.label().to_string();

    let count = match rects_opt {
        Some(rects) => {
            validate_hit_rects(&rects)?;
            let len = rects.len();
            if let Ok(mut map) = hit_region_map().lock() {
                let prev_hash = map.get(&label).map(|e| e.last_hash).unwrap_or(0);
                map.insert(
                    label.clone(),
                    StoredHitRegion {
                        rects,
                        space,
                        last_hash: prev_hash,
                    },
                );
            }
            len
        }
        None => {
            if let Ok(mut map) = hit_region_map().lock() {
                map.remove(&label);
            }
            0
        }
    };

    let app_clone = app.clone();
    let label_owned = label.clone();
    let _ = app.run_on_main_thread(move || {
        if let Some(w) = app_clone.get_webview_window(&label_owned) {
            apply_stored_region_on_ui_thread(&w, &label_owned, None, false);
        }
    });

    Ok(count)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolve_physical_rects_scales_and_clamps_radius() {
        let input = vec![HitTestRect {
            x: 10.0,
            y: 20.0,
            width: 100.0,
            height: 60.0,
            radius: Some(12.0),
        }];
        let out = resolve_physical_rects(&input, 1.5);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].left, 15);
        assert_eq!(out[0].top, 30);
        assert_eq!(out[0].right, 165);
        assert_eq!(out[0].bottom, 120);
        assert_eq!(out[0].diameter, 36);
    }

    #[test]
    fn validate_hit_rects_rejects_excessive_count_and_negative_size() {
        let too_many = vec![
            HitTestRect {
                x: 0.0,
                y: 0.0,
                width: 10.0,
                height: 10.0,
                radius: None,
            };
            MAX_HIT_TEST_RECTS + 1
        ];
        assert!(validate_hit_rects(&too_many).is_err());

        let invalid_size = vec![HitTestRect {
            x: 0.0,
            y: 0.0,
            width: -5.0,
            height: 10.0,
            radius: None,
        }];
        assert!(validate_hit_rects(&invalid_size).is_err());
    }
}
