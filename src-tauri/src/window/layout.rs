use serde::Serialize;
use tauri::{AppHandle, Manager, Monitor, PhysicalPosition, PhysicalSize, Position, Size, WebviewWindow};

use crate::error::{LukitError, LukitResult};
use crate::plugin::manifest::{validate_plugin_id, PluginWindowSpec};
use super::MAIN_WINDOW_LABEL;
use super::plugin_windows::{
    plugin_blur_map, register_no_activate_blur_watch, snapshot_window_info,
    unregister_no_activate_blur_watch,
};
use super::PLUGIN_WIN_PREFIX;

pub fn merge_plugin_window_spec(
    base: &PluginWindowSpec,
    ov: &PluginWindowSpec,
) -> PluginWindowSpec {
    let mut merged = base.clone();
    if !ov.mode.trim().is_empty() {
        merged.mode = ov.mode.clone();
    }
    if ov.entry.is_some() {
        merged.entry = ov.entry.clone();
    }
    if ov.width_percent.is_some() {
        merged.width_percent = ov.width_percent;
        merged.width = None;
    } else if ov.width.is_some() {
        merged.width = ov.width;
        merged.width_percent = None;
    }
    if ov.height_percent.is_some() {
        merged.height_percent = ov.height_percent;
        merged.height = None;
    } else if ov.height.is_some() {
        merged.height = ov.height;
        merged.height_percent = None;
    }
    if ov.anchor.is_some() {
        merged.anchor = ov.anchor.clone();
    }
    if ov.x.is_some() {
        merged.x = ov.x;
        merged.x_percent = None;
    } else if ov.x_percent.is_some() {
        merged.x_percent = ov.x_percent;
        merged.x = None;
    }
    if ov.y.is_some() {
        merged.y = ov.y;
        merged.y_percent = None;
    } else if ov.y_percent.is_some() {
        merged.y_percent = ov.y_percent;
        merged.y = None;
    }
    if ov.offset_x.is_some() {
        merged.offset_x = ov.offset_x;
    }
    if ov.offset_y.is_some() {
        merged.offset_y = ov.offset_y;
    }
    if ov.margin.is_some() {
        merged.margin = ov.margin;
    }
    if ov.transparent.is_some() {
        merged.transparent = ov.transparent;
    }
    if ov.always_on_top.is_some() {
        merged.always_on_top = ov.always_on_top;
    }
    if ov.hide_on_blur.is_some() {
        merged.hide_on_blur = ov.hide_on_blur;
    }
    if ov.hide_main_window.is_some() {
        merged.hide_main_window = ov.hide_main_window;
    }
    if ov.decorations.is_some() {
        merged.decorations = ov.decorations;
    }
    if ov.resizable.is_some() {
        merged.resizable = ov.resizable;
    }
    if ov.skip_taskbar.is_some() {
        merged.skip_taskbar = ov.skip_taskbar;
    }
    if ov.taskbar_group.is_some() {
        merged.taskbar_group = ov.taskbar_group.clone();
    }
    if ov.taskbar_icon.is_some() {
        merged.taskbar_icon = ov.taskbar_icon.clone();
    }
    if ov.reusable.is_some() {
        merged.reusable = ov.reusable;
    }
    if ov.shadow.is_some() {
        merged.shadow = ov.shadow;
    }
    if ov.focus.is_some() {
        merged.focus = ov.focus;
    }
    if ov.exclude_from_capture.is_some() {
        merged.exclude_from_capture = ov.exclude_from_capture;
    }
    if ov.ignore_cursor_events.is_some() {
        merged.ignore_cursor_events = ov.ignore_cursor_events;
    }
    if ov.opacity.is_some() {
        merged.opacity = ov.opacity;
    }
    if ov.display.is_some() {
        merged.display = ov.display.clone();
    }
    if ov.performance_profile.is_some() {
        merged.performance_profile = ov.performance_profile.clone();
    }
    merged
}

/// 以物理像素原子化应用窗口位置与尺寸：
/// - Windows：通过 SetWindowPos 一次性提交位置与尺寸，并在跨不同 DPI 屏幕触发 WM_DPICHANGED 后做二次校正，
///   彻底避免先 set_size 再 set_position 引发的高 DPI 首帧缩放偏差或贴边错位；
/// - 其他平台：先 set_position 再 set_size。
pub(super) fn apply_window_physical_bounds(
    win: &WebviewWindow,
    x: i32,
    y: i32,
    width: u32,
    height: u32,
) {
    #[cfg(target_os = "windows")]
    {
        use windows_sys::Win32::Foundation::HWND;
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            SetWindowPos, SWP_NOACTIVATE, SWP_NOOWNERZORDER, SWP_NOZORDER,
        };

        if let Ok(raw_hwnd) = win.hwnd() {
            let hwnd = raw_hwnd.0 as HWND;
            let flags = SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER;
            let w = width.max(1) as i32;
            let h = height.max(1) as i32;
            unsafe {
                let _ = SetWindowPos(hwnd, std::ptr::null_mut(), x, y, w, h, flags);
            }
            // 若窗口跨越不同缩放比显示器触发 WM_DPICHANGED，再次原子写入目标物理坐标与尺寸确保 1px 精确贴边
            let pos_mismatch = win
                .outer_position()
                .map(|p| p.x != x || p.y != y)
                .unwrap_or(false);
            let size_mismatch = win
                .outer_size()
                .map(|s| s.width != width || s.height != height)
                .unwrap_or(false);
            if pos_mismatch || size_mismatch {
                unsafe {
                    let _ = SetWindowPos(hwnd, std::ptr::null_mut(), x, y, w, h, flags);
                }
            }
            return;
        }
    }

    let _ = win.set_position(Position::Physical(PhysicalPosition::new(x, y)));
    let _ = win.set_size(Size::Physical(PhysicalSize::new(width, height)));
}

/// 若匹配的插件独立窗口已存在，立即将新布局应用到该窗口
pub fn apply_plugin_window_layout(
    app: &AppHandle,
    plugin_id: &str,
    label_opt: Option<&str>,
    spec: &PluginWindowSpec,
) -> LukitResult<Option<PluginWindowInfo>> {
    validate_plugin_id(plugin_id)?;
    let mode = validate_window_mode(&spec.mode)?;
    let prefix = plugin_window_prefix(plugin_id);
    let target_label = match label_opt.map(str::trim).filter(|s| !s.is_empty()) {
        Some(raw) if raw.starts_with(&prefix) => raw.to_string(),
        Some(raw) => build_plugin_window_label(plugin_id, Some(raw)),
        None => build_plugin_window_label(plugin_id, None),
    };
    let Some(win) = app.get_webview_window(&target_label) else {
        return Ok(None);
    };
    let cursor_pos = find_cursor_position_from_app(app);
    let layout = WindowLayoutSpec::from_spec(spec);
    if let Some(mon) = find_cursor_monitor_from_app(app) {
        let pos = mon.position();
        let size = mon.size();
        let work = mon.work_area();
        let (x, y, width, height) = compute_plugin_window_rect_with_layout(
            mode,
            pos.x,
            pos.y,
            size.width,
            size.height,
            work.position.x,
            work.position.y,
            work.size.width,
            work.size.height,
            mon.scale_factor(),
            &layout,
            cursor_pos,
        );
        apply_window_physical_bounds(&win, x, y, width, height);
    }
    let in_taskbar =
        super::plugin_windows::is_plugin_window_in_taskbar(&target_label)
            || spec.skip_taskbar == Some(false);
    if let Some(requested_hide_on_blur) = spec.hide_on_blur {
        let hide_on_blur = if in_taskbar {
            false
        } else {
            requested_hide_on_blur
        };
        if let Ok(mut map) = plugin_blur_map().lock() {
            let reusable = spec
                .reusable
                .or_else(|| map.get(&target_label).map(|(_, r)| *r))
                .unwrap_or(true);
            map.insert(target_label.clone(), (hide_on_blur, reusable));
        }
        if !hide_on_blur {
            unregister_no_activate_blur_watch(&target_label);
        } else if spec.focus == Some(false) && win.is_visible().unwrap_or(false) {
            register_no_activate_blur_watch(app, &target_label);
        }
    } else if in_taskbar {
        if let Ok(mut map) = plugin_blur_map().lock() {
            let reusable = spec
                .reusable
                .or_else(|| map.get(&target_label).map(|(_, r)| *r))
                .unwrap_or(true);
            map.insert(target_label.clone(), (false, reusable));
        }
        unregister_no_activate_blur_watch(&target_label);
    }
    Ok(Some(snapshot_window_info(&win, mode)))
}


#[derive(Debug, Clone, Default)]
pub struct WindowLayoutSpec {
    pub width: Option<f64>,
    pub height: Option<f64>,
    pub width_percent: Option<f64>,
    pub height_percent: Option<f64>,
    pub anchor: Option<String>,
    pub x: Option<f64>,
    pub y: Option<f64>,
    pub x_percent: Option<f64>,
    pub y_percent: Option<f64>,
    pub offset_x: Option<f64>,
    pub offset_y: Option<f64>,
    pub margin: Option<f64>,
}

impl WindowLayoutSpec {
    pub fn from_spec(spec: &PluginWindowSpec) -> Self {
        Self {
            width: spec.width,
            height: spec.height,
            width_percent: spec.width_percent,
            height_percent: spec.height_percent,
            anchor: spec.anchor.clone(),
            x: spec.x,
            y: spec.y,
            x_percent: spec.x_percent,
            y_percent: spec.y_percent,
            offset_x: spec.offset_x,
            offset_y: spec.offset_y,
            margin: spec.margin,
        }
    }
}

#[derive(Debug, Clone)]
pub struct PluginWindowOptions {
    pub mode: String,
    pub entry: String,
    pub label_suffix: Option<String>,
    pub feature_code: Option<String>,
    pub title: Option<String>,
    pub layout: WindowLayoutSpec,
    pub display_target: Option<String>,
    pub transparent: Option<bool>,
    pub always_on_top: Option<bool>,
    pub hide_on_blur: Option<bool>,
    pub hide_main_window: bool,
    pub decorations: Option<bool>,
    pub resizable: Option<bool>,
    pub skip_taskbar: Option<bool>,
    /// 任务栏分组策略（仅在 skip_taskbar == Some(false) 时生效）
    pub taskbar_group: Option<String>,
    /// 任务栏与窗口自定义图标相对路径（仅在 skip_taskbar == Some(false) 时生效）
    pub taskbar_icon: Option<String>,
    pub reusable: Option<bool>,
    pub shadow: Option<bool>,
    /// 打开或唤起窗口时是否抢占系统焦点（默认 true；false 时无焦点弹出，适合贴图）
    pub focus: Option<bool>,
    /// 是否将该窗口从系统截屏/录屏画面中排除（Windows SetWindowDisplayAffinity）
    pub exclude_from_capture: Option<bool>,
    /// 是否启用鼠标事件穿透（点击/滚轮直达底层窗口）
    pub ignore_cursor_events: Option<bool>,
    /// 窗口整体不透明度（0.05..=1.0）
    pub opacity: Option<f64>,
    /// 该插件允许同时开启的独立窗口上限（默认 MAX_WINDOWS_PER_PLUGIN）
    pub max_windows: Option<usize>,
    /// 窗口性能档位（"balanced" | "high" | "low-memory"）
    pub performance_profile: Option<String>,
    /// 透传给独立窗口的参数对象（随 lukit:enter 内存直传，冷/热启动均免落盘）
    pub params: Option<serde_json::Value>,
    /// 仅后台静默创建隐藏窗口完成 WebView 预热，不隐藏主窗、不显示、不抢焦点
    pub silent_prewarm: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginWindowInfo {
    pub label: String,
    pub mode: String,
    pub visible: bool,
    pub width: u32,
    pub height: u32,
    pub x: i32,
    pub y: i32,
    pub scale_factor: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DisplayRect {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DisplayInfo {
    pub id: String,
    pub name: Option<String>,
    pub is_primary: bool,
    pub is_cursor: bool,
    pub bounds: DisplayRect,
    pub work_area: DisplayRect,
    pub scale_factor: f64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DisplaysSnapshot {
    pub cursor: Option<(i32, i32)>,
    pub cursor_display_id: Option<String>,
    pub virtual_bounds: DisplayRect,
    pub displays: Vec<DisplayInfo>,
}

#[derive(Debug, Clone)]
pub struct ResolvedDisplayTarget {
    pub id: Option<String>,
    #[allow(dead_code)]
    pub is_virtual: bool,
    pub bounds: DisplayRect,
    pub work_area: DisplayRect,
    pub scale_factor: f64,
}


fn sanitize_label_part(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .take(40)
        .collect();
    if cleaned.is_empty() {
        "main".to_string()
    } else {
        cleaned
    }
}

/// 生成插件独立窗口的隔离前缀，保证插件 A 无法操作插件 B 或主窗口
pub fn plugin_window_prefix(plugin_id: &str) -> String {
    format!("{PLUGIN_WIN_PREFIX}{}-", sanitize_label_part(plugin_id))
}

/// 生成合法的 Tauri 独立插件窗口标签：plugin-win-<plugin_id>-<suffix>
pub fn build_plugin_window_label(plugin_id: &str, suffix: Option<&str>) -> String {
    let part = suffix
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(sanitize_label_part)
        .unwrap_or_else(|| "main".to_string());
    format!("{}{}", plugin_window_prefix(plugin_id), part)
}

/// 校验独立窗口模式是否合法（支持预设模式与 custom 自定义尺寸/锚点定位）
pub fn validate_window_mode(mode: &str) -> LukitResult<&'static str> {
    match mode.trim() {
        "fullscreen-overlay" => Ok("fullscreen-overlay"),
        "floating" => Ok("floating"),
        "custom" | "" => Ok("custom"),
        other => Err(LukitError::InvalidPluginAction(format!(
            "不支持的独立窗口模式：{other}（支持 fullscreen-overlay / floating / custom）"
        ))),
    }
}

/// 查找当前鼠标所在的显示器（回退到当前窗口所在屏或主屏）
pub fn find_cursor_monitor(window: &WebviewWindow) -> Option<Monitor> {
    window
        .cursor_position()
        .ok()
        .and_then(|cursor| {
            let monitors = window.available_monitors().ok()?;
            monitors.into_iter().find(|m| {
                let pos = m.position();
                let size = m.size();
                let left = pos.x as f64;
                let top = pos.y as f64;
                let right = left + size.width as f64;
                let bottom = top + size.height as f64;
                cursor.x >= left && cursor.x < right && cursor.y >= top && cursor.y < bottom
            })
        })
        .or_else(|| window.current_monitor().ok().flatten())
        .or_else(|| window.primary_monitor().ok().flatten())
}

pub(crate) fn find_cursor_monitor_from_app(app: &AppHandle) -> Option<Monitor> {
    if let Some(main_win) = app.get_webview_window(MAIN_WINDOW_LABEL) {
        return find_cursor_monitor(&main_win);
    }
    app.primary_monitor().ok().flatten()
}

pub(crate) fn find_cursor_position_from_app(app: &AppHandle) -> Option<(i32, i32)> {
    let win = app
        .get_webview_window(MAIN_WINDOW_LABEL)
        .or_else(|| app.webview_windows().into_values().next())?;
    let pos = win.cursor_position().ok()?;
    Some((pos.x.round() as i32, pos.y.round() as i32))
}

/// 枚举全部显示器、虚拟桌面边界、DPI 缩放比及当前光标所在显示器
pub fn list_displays_snapshot(app: &AppHandle) -> DisplaysSnapshot {
    let cursor = find_cursor_position_from_app(app);
    let primary_sig = app.primary_monitor().ok().flatten().map(|m| {
        let p = m.position();
        let sz = m.size();
        (p.x, p.y, sz.width, sz.height)
    });

    let monitors = app.available_monitors().unwrap_or_default();
    let mut displays = Vec::with_capacity(monitors.len());
    let mut cursor_display_id: Option<String> = None;

    let mut min_x = i32::MAX;
    let mut min_y = i32::MAX;
    let mut max_x = i32::MIN;
    let mut max_y = i32::MIN;

    for (idx, m) in monitors.into_iter().enumerate() {
        let pos = m.position();
        let size = m.size();
        let work = m.work_area();
        let id = format!("display-{idx}");
        let is_primary = primary_sig
            .map(|sig| sig == (pos.x, pos.y, size.width, size.height))
            .unwrap_or(idx == 0);
        let is_cursor = cursor
            .map(|(cx, cy)| {
                cx >= pos.x
                    && cx < pos.x.saturating_add(size.width as i32)
                    && cy >= pos.y
                    && cy < pos.y.saturating_add(size.height as i32)
            })
            .unwrap_or(false);
        if is_cursor && cursor_display_id.is_none() {
            cursor_display_id = Some(id.clone());
        }

        min_x = min_x.min(pos.x);
        min_y = min_y.min(pos.y);
        max_x = max_x.max(pos.x.saturating_add(size.width as i32));
        max_y = max_y.max(pos.y.saturating_add(size.height as i32));

        let scale = m.scale_factor();
        displays.push(DisplayInfo {
            id,
            name: m.name().cloned(),
            is_primary,
            is_cursor,
            bounds: DisplayRect {
                x: pos.x,
                y: pos.y,
                width: size.width,
                height: size.height,
            },
            work_area: DisplayRect {
                x: work.position.x,
                y: work.position.y,
                width: work.size.width,
                height: work.size.height,
            },
            scale_factor: if scale.is_finite() && scale > 0.0 { scale } else { 1.0 },
        });
    }

    if cursor_display_id.is_none() {
        cursor_display_id = displays
            .iter()
            .find(|d| d.is_primary)
            .or_else(|| displays.first())
            .map(|d| d.id.clone());
    }

    let virtual_bounds = if !displays.is_empty() && max_x > min_x && max_y > min_y {
        DisplayRect {
            x: min_x,
            y: min_y,
            width: (max_x - min_x) as u32,
            height: (max_y - min_y) as u32,
        }
    } else {
        #[cfg(target_os = "windows")]
        {
            use windows_sys::Win32::UI::WindowsAndMessaging::{
                GetSystemMetrics, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN,
                SM_YVIRTUALSCREEN,
            };
            let vx = unsafe { GetSystemMetrics(SM_XVIRTUALSCREEN) };
            let vy = unsafe { GetSystemMetrics(SM_YVIRTUALSCREEN) };
            let vw = unsafe { GetSystemMetrics(SM_CXVIRTUALSCREEN) }.max(1) as u32;
            let vh = unsafe { GetSystemMetrics(SM_CYVIRTUALSCREEN) }.max(1) as u32;
            DisplayRect {
                x: vx,
                y: vy,
                width: vw,
                height: vh,
            }
        }
        #[cfg(not(target_os = "windows"))]
        {
            DisplayRect {
                x: 0,
                y: 0,
                width: 1920,
                height: 1080,
            }
        }
    };

    DisplaysSnapshot {
        cursor,
        cursor_display_id,
        virtual_bounds,
        displays,
    }
}

/// 根据目标策略（cursor / primary / virtual / displayId / 显示器名称）解析物理矩形与 DPI 缩放比
pub fn resolve_display_target(
    snapshot: &DisplaysSnapshot,
    target: Option<&str>,
) -> Option<ResolvedDisplayTarget> {
    let raw = target.map(str::trim).filter(|s| !s.is_empty());

    if raw.map(|s| s.eq_ignore_ascii_case("virtual")).unwrap_or(false) {
        let scale = snapshot
            .displays
            .iter()
            .find(|d| d.is_cursor)
            .or_else(|| snapshot.displays.iter().find(|d| d.is_primary))
            .or_else(|| snapshot.displays.first())
            .map(|d| d.scale_factor)
            .unwrap_or(1.0);
        return Some(ResolvedDisplayTarget {
            id: None,
            is_virtual: true,
            bounds: snapshot.virtual_bounds,
            work_area: snapshot.virtual_bounds,
            scale_factor: scale,
        });
    }

    let picked = match raw {
        Some(t) if t.eq_ignore_ascii_case("primary") => snapshot
            .displays
            .iter()
            .find(|d| d.is_primary)
            .or_else(|| snapshot.displays.first()),
        Some(t) if t.eq_ignore_ascii_case("cursor") => snapshot
            .displays
            .iter()
            .find(|d| d.is_cursor)
            .or_else(|| snapshot.displays.iter().find(|d| d.is_primary))
            .or_else(|| snapshot.displays.first()),
        Some(t) => snapshot
            .displays
            .iter()
            .find(|d| d.id.eq_ignore_ascii_case(t))
            .or_else(|| {
                snapshot
                    .displays
                    .iter()
                    .find(|d| d.name.as_deref().map(|n| n.eq_ignore_ascii_case(t)).unwrap_or(false))
            })
            .or_else(|| snapshot.displays.iter().find(|d| d.is_cursor))
            .or_else(|| snapshot.displays.iter().find(|d| d.is_primary))
            .or_else(|| snapshot.displays.first()),
        None => snapshot
            .displays
            .iter()
            .find(|d| d.is_cursor)
            .or_else(|| snapshot.displays.iter().find(|d| d.is_primary))
            .or_else(|| snapshot.displays.first()),
    }?;

    Some(ResolvedDisplayTarget {
        id: Some(picked.id.clone()),
        is_virtual: false,
        bounds: picked.bounds,
        work_area: picked.work_area,
        scale_factor: picked.scale_factor,
    })
}

/// 根据独立窗口模式与自定义布局声明（百分比尺寸 / 逻辑像素 / 相对锚点 / 百分比坐标 / 边距偏移）计算物理位置与尺寸
#[allow(clippy::too_many_arguments)]
pub fn compute_plugin_window_rect_with_layout(
    mode: &str,
    mon_x: i32,
    mon_y: i32,
    mon_w: u32,
    mon_h: u32,
    work_x: i32,
    work_y: i32,
    work_w: u32,
    work_h: u32,
    scale: f64,
    layout: &WindowLayoutSpec,
    cursor_pos: Option<(i32, i32)>,
) -> (i32, i32, u32, u32) {
    let safe_scale = if scale.is_finite() && scale > 0.25 {
        scale
    } else {
        1.0
    };

    let has_custom_geom = layout.width_percent.is_some()
        || layout.height_percent.is_some()
        || layout.anchor.is_some()
        || layout.x_percent.is_some()
        || layout.y_percent.is_some()
        || layout.x.is_some()
        || layout.y.is_some();

    if mode == "fullscreen-overlay" && !has_custom_geom && layout.width.is_none() && layout.height.is_none() {
        return (mon_x, mon_y, mon_w.max(320), mon_h.max(240));
    }

    let safe_work_w = work_w.max(320);
    let safe_work_h = work_h.max(240);

    let default_w = match mode {
        "fullscreen-overlay" => mon_w.max(320),
        _ => (720.0 * safe_scale).round() as u32,
    };
    let default_h = match mode {
        "fullscreen-overlay" => mon_h.max(240),
        _ => (480.0 * safe_scale).round() as u32,
    };

    let raw_w = if let Some(wp) = layout.width_percent.filter(|v| v.is_finite()) {
        ((safe_work_w as f64) * (wp.clamp(5.0, 100.0) / 100.0)).round() as u32
    } else if let Some(lw) = layout.width.filter(|v| v.is_finite()) {
        (lw.clamp(24.0, 16384.0) * safe_scale).round() as u32
    } else {
        default_w
    };

    let raw_h = if let Some(hp) = layout.height_percent.filter(|v| v.is_finite()) {
        ((safe_work_h as f64) * (hp.clamp(5.0, 100.0) / 100.0)).round() as u32
    } else if let Some(lh) = layout.height.filter(|v| v.is_finite()) {
        (lh.clamp(24.0, 8192.0) * safe_scale).round() as u32
    } else {
        default_h
    };

    let min_w = (24.0 * safe_scale).round().max(24.0) as u32;
    let min_h = (24.0 * safe_scale).round().max(24.0) as u32;
    let max_w = if layout.width.is_some() {
        (16384.0 * safe_scale).round() as u32
    } else if mode == "fullscreen-overlay" {
        mon_w.max(320)
    } else {
        safe_work_w
    };
    let max_h = if layout.height.is_some() {
        (8192.0 * safe_scale).round() as u32
    } else if mode == "fullscreen-overlay" {
        mon_h.max(240)
    } else {
        safe_work_h
    };
    let w = raw_w.clamp(min_w, max_w.max(min_w));
    let h = raw_h.clamp(min_h, max_h.max(min_h));

    let margin_px = (layout.margin.unwrap_or(0.0).clamp(0.0, 200.0) * safe_scale).round() as i32;
    let avail_w = (safe_work_w as i32 - w as i32).max(0);
    let avail_h = (safe_work_h as i32 - h as i32).max(0);
    let dx = (layout.offset_x.unwrap_or(0.0) * safe_scale).round() as i32;
    let dy = (layout.offset_y.unwrap_or(0.0) * safe_scale).round() as i32;
    let anchor = layout
        .anchor
        .as_deref()
        .map(str::trim)
        .map(str::to_ascii_lowercase);

    let min_x = work_x + margin_px.min(avail_w);
    let max_x = work_x + (avail_w - margin_px).max(0);
    let min_y = work_y + margin_px.min(avail_h);
    let max_y = work_y + (avail_h - margin_px).max(0);

    let final_x = if let Some(lx) = layout.x.filter(|v| v.is_finite()) {
        work_x + (lx * safe_scale).round() as i32 + dx
    } else if let Some(xp) = layout.x_percent.filter(|v| v.is_finite()) {
        work_x + ((avail_w as f64) * (xp.clamp(0.0, 100.0) / 100.0)).round() as i32 + dx
    } else if anchor.as_deref() == Some("cursor") {
        if let Some((cx, _)) = cursor_pos {
            (cx + dx).clamp(min_x, max_x.max(min_x))
        } else {
            work_x + avail_w / 2 + dx
        }
    } else {
        let base_x = match anchor.as_deref() {
            Some("left" | "top-left" | "bottom-left") => min_x,
            Some("right" | "top-right" | "bottom-right") => max_x,
            _ => work_x + avail_w / 2,
        };
        base_x + dx
    };

    let final_y = if let Some(ly) = layout.y.filter(|v| v.is_finite()) {
        work_y + (ly * safe_scale).round() as i32 + dy
    } else if let Some(yp) = layout.y_percent.filter(|v| v.is_finite()) {
        work_y + ((avail_h as f64) * (yp.clamp(0.0, 100.0) / 100.0)).round() as i32 + dy
    } else if anchor.as_deref() == Some("cursor") {
        if let Some((_, cy)) = cursor_pos {
            (cy + dy).clamp(min_y, max_y.max(min_y))
        } else {
            work_y + avail_h / 2 + dy
        }
    } else {
        let base_y = match anchor.as_deref() {
            Some("top" | "top-left" | "top-right") => min_y,
            Some("bottom" | "bottom-left" | "bottom-right") => max_y,
            _ => work_y + avail_h / 2,
        };
        base_y + dy
    };

    (final_x, final_y, w, h)
}

/// 兼容便捷入口：根据基础位置与宽高计算独立窗口物理坐标
#[cfg(test)]
#[allow(clippy::too_many_arguments)]
pub fn compute_plugin_window_rect(
    mode: &str,
    mon_x: i32,
    mon_y: i32,
    mon_w: u32,
    mon_h: u32,
    work_x: i32,
    work_y: i32,
    work_w: u32,
    work_h: u32,
    scale: f64,
    width_opt: Option<f64>,
    height_opt: Option<f64>,
    x_opt: Option<f64>,
    y_opt: Option<f64>,
) -> (i32, i32, u32, u32) {
    let layout = WindowLayoutSpec {
        width: width_opt,
        height: height_opt,
        x: x_opt,
        y: y_opt,
        ..WindowLayoutSpec::default()
    };
    compute_plugin_window_rect_with_layout(
        mode, mon_x, mon_y, mon_w, mon_h, work_x, work_y, work_w, work_h, scale, &layout, None,
    )
}
