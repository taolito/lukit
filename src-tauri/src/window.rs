use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::Serialize;
use serde_json::json;
use tauri::{
    AppHandle, Emitter, Manager, Monitor, PhysicalPosition, PhysicalSize, Position, Size,
    WebviewUrl, WebviewWindow, WebviewWindowBuilder, WindowEvent,
};

use crate::error::{LukitError, LukitResult};
use crate::plugin::manifest::{validate_plugin_id, PluginManifest, PluginWindowSpec};
use crate::plugin::protocol::build_plugin_entry_url;

pub const MAIN_WINDOW_LABEL: &str = "main";
pub const EVENT_WINDOW_SHOWN: &str = "lukit://window-shown";
pub const EVENT_WINDOW_HIDDEN: &str = "lukit://window-hidden";
pub const EVENT_INDEX_UPDATED: &str = "lukit://index-updated";
pub const EVENT_OPEN_VIEW: &str = "lukit://open-view";
pub const EVENT_OPEN_PLUGIN: &str = "lukit://open-plugin";

pub const PLUGIN_WIN_PREFIX: &str = "plugin-win-";
pub const MAX_WINDOWS_PER_PLUGIN: usize = 2;

const WINDOW_LOGICAL_WIDTH: f64 = 760.0;

static LAST_HIDDEN_MS: AtomicU64 = AtomicU64::new(0);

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
    pub transparent: Option<bool>,
    pub always_on_top: Option<bool>,
    pub hide_on_blur: Option<bool>,
    pub hide_main_window: bool,
    pub decorations: Option<bool>,
    pub resizable: Option<bool>,
    pub skip_taskbar: Option<bool>,
    pub reusable: Option<bool>,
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
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

pub fn mark_window_hidden() {
    LAST_HIDDEN_MS.store(now_ms(), Ordering::Relaxed);
}

fn elapsed_since_hidden_ms() -> u64 {
    let last = LAST_HIDDEN_MS.load(Ordering::Relaxed);
    if last == 0 {
        return u64::MAX;
    }
    now_ms().saturating_sub(last)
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

fn find_cursor_monitor_from_app(app: &AppHandle) -> Option<Monitor> {
    if let Some(main_win) = app.get_webview_window(MAIN_WINDOW_LABEL) {
        return find_cursor_monitor(&main_win);
    }
    app.primary_monitor().ok().flatten()
}

fn find_cursor_position_from_app(app: &AppHandle) -> Option<(i32, i32)> {
    let win = app
        .get_webview_window(MAIN_WINDOW_LABEL)
        .or_else(|| app.webview_windows().into_values().next())?;
    let pos = win.cursor_position().ok()?;
    Some((pos.x.round() as i32, pos.y.round() as i32))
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
        (lw.clamp(160.0, 4096.0) * safe_scale).round() as u32
    } else {
        default_w
    };

    let raw_h = if let Some(hp) = layout.height_percent.filter(|v| v.is_finite()) {
        ((safe_work_h as f64) * (hp.clamp(5.0, 100.0) / 100.0)).round() as u32
    } else if let Some(lh) = layout.height.filter(|v| v.is_finite()) {
        (lh.clamp(100.0, 2160.0) * safe_scale).round() as u32
    } else {
        default_h
    };

    let max_w = if mode == "fullscreen-overlay" { mon_w.max(320) } else { safe_work_w };
    let max_h = if mode == "fullscreen-overlay" { mon_h.max(240) } else { safe_work_h };
    let w = raw_w.clamp(160, max_w);
    let h = raw_h.clamp(100, max_h);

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

fn build_standalone_init_script(plugin_id: &str, label: &str, mode: &str, feature_code: Option<&str>) -> String {
    let ctx = json!({
        "pluginId": plugin_id,
        "label": label,
        "mode": mode,
        "featureCode": feature_code,
    });
    let esc_guard = if mode == "fullscreen-overlay" {
        r#"
  window.addEventListener("keydown", function(e) {
    if (e.key === "Escape") {
      try {
        window.__lukitNativeInvoke("window.close", { label: ctx.label });
      } catch (_) {}
    }
  }, true);
"#
    } else {
        ""
    };

    format!(
        r#"(function() {{
  var ctx = {ctx};
  window.__LUKIT_STANDALONE__ = ctx;
  window.__lukitNativeInvoke = function(action, payload) {{
    if (!window.__TAURI_INTERNALS__ || typeof window.__TAURI_INTERNALS__.invoke !== "function") {{
      return Promise.reject(new Error("Lukit standalone IPC bridge unavailable"));
    }}
    return window.__TAURI_INTERNALS__.invoke("plugin_invoke", {{
      pluginId: ctx.pluginId,
      action: action,
      payload: payload || {{}}
    }});
  }};{esc_guard}
}})();"#,
    )
}

fn snapshot_window_info(win: &WebviewWindow, mode_hint: &str) -> PluginWindowInfo {
    let pos = win.outer_position().unwrap_or(PhysicalPosition::new(0, 0));
    let size = win.outer_size().unwrap_or(PhysicalSize::new(0, 0));
    let visible = win.is_visible().unwrap_or(false);
    PluginWindowInfo {
        label: win.label().to_string(),
        mode: mode_hint.to_string(),
        visible,
        width: size.width,
        height: size.height,
        x: pos.x,
        y: pos.y,
    }
}

/// 打开或聚焦插件的独立窗口（支持 fullscreen-overlay / floating / custom）
pub fn open_plugin_window(
    app: &AppHandle,
    plugin_id: &str,
    opts: PluginWindowOptions,
) -> LukitResult<PluginWindowInfo> {
    validate_plugin_id(plugin_id)?;
    let mode = validate_window_mode(&opts.mode)?;
    let label = build_plugin_window_label(plugin_id, opts.label_suffix.as_deref());
    let cursor_pos = find_cursor_position_from_app(app);

    // 若同名独立窗口已存在，当窗口处于隐藏态或使用 cursor 锚点时重新定位到当前光标处并聚焦
    if let Some(existing) = app.get_webview_window(&label) {
        let is_cursor_anchor = opts
            .layout
            .anchor
            .as_deref()
            .map(|a| a.trim().eq_ignore_ascii_case("cursor"))
            .unwrap_or(false);
        if is_cursor_anchor || !existing.is_visible().unwrap_or(false) {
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
                    &opts.layout,
                    cursor_pos,
                );
                let _ = existing.set_size(Size::Physical(PhysicalSize::new(width, height)));
                let _ = existing.set_position(Position::Physical(PhysicalPosition::new(x, y)));
            }
        }
        let _ = existing.show();
        let _ = existing.set_focus();
        return Ok(snapshot_window_info(&existing, mode));
    }

    // 限制单个插件最多同时开启 MAX_WINDOWS_PER_PLUGIN 个独立窗口，防止资源滥用
    let prefix = plugin_window_prefix(plugin_id);
    let existing_count = app
        .webview_windows()
        .keys()
        .filter(|k| k.starts_with(&prefix))
        .count();
    if existing_count >= MAX_WINDOWS_PER_PLUGIN {
        return Err(LukitError::InvalidPluginAction(format!(
            "插件 {plugin_id} 最多同时打开 {MAX_WINDOWS_PER_PLUGIN} 个独立窗口，请先关闭已有窗口"
        )));
    }

    if opts.hide_main_window {
        let _ = hide_launcher(app);
    }

    let entry_file = if opts.entry.trim().is_empty() {
        "index.html"
    } else {
        opts.entry.trim()
    };
    let entry_url_str = build_plugin_entry_url(plugin_id, entry_file);
    let parsed_url = tauri::Url::parse(&entry_url_str).map_err(|e| {
        LukitError::InvalidPluginAction(format!("构造插件独立窗口入口 URL 失败：{e}"))
    })?;

    let (mon_x, mon_y, mon_w, mon_h, work_x, work_y, work_w, work_h, scale) =
        if let Some(mon) = find_cursor_monitor_from_app(app) {
            let pos = mon.position();
            let size = mon.size();
            let work = mon.work_area();
            (
                pos.x,
                pos.y,
                size.width,
                size.height,
                work.position.x,
                work.position.y,
                work.size.width,
                work.size.height,
                mon.scale_factor(),
            )
        } else {
            (0, 0, 1920, 1080, 0, 0, 1920, 1040, 1.0)
        };

    let (x, y, width, height) = compute_plugin_window_rect_with_layout(
        mode,
        mon_x,
        mon_y,
        mon_w,
        mon_h,
        work_x,
        work_y,
        work_w,
        work_h,
        scale,
        &opts.layout,
        cursor_pos,
    );

    let transparent = match mode {
        "fullscreen-overlay" => true,
        _ => opts.transparent.unwrap_or(false),
    };
    let always_on_top = match mode {
        "fullscreen-overlay" | "custom" => opts.always_on_top.unwrap_or(true),
        _ => opts.always_on_top.unwrap_or(false),
    };
    let decorations = match mode {
        "fullscreen-overlay" => false,
        "custom" => opts.decorations.unwrap_or(false),
        _ => opts.decorations.unwrap_or(true),
    };
    let resizable = opts.resizable.unwrap_or(mode == "floating");
    let skip_taskbar = opts.skip_taskbar.unwrap_or(mode != "floating");
    let shadow = mode != "fullscreen-overlay";
    let hide_on_blur = opts.hide_on_blur.unwrap_or(false);

    let title = opts
        .title
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| format!("Lukit · {plugin_id}"));

    let init_script = build_standalone_init_script(plugin_id, &label, mode, opts.feature_code.as_deref());

    #[allow(unused_mut)]
    let mut builder = WebviewWindowBuilder::new(app, &label, WebviewUrl::External(parsed_url))
        .title(&title)
        .decorations(decorations)
        .transparent(transparent)
        .always_on_top(always_on_top)
        .skip_taskbar(skip_taskbar)
        .resizable(resizable)
        .shadow(shadow)
        .visible(false)
        .initialization_script(&init_script);
    #[cfg(target_os = "windows")]
    {
        builder = builder.additional_browser_args(crate::memory::LOW_MEM_BROWSER_ARGS);
    }
    let win = builder.build()?;

    let _ = win.set_size(Size::Physical(PhysicalSize::new(width, height)));
    let _ = win.set_position(Position::Physical(PhysicalPosition::new(x, y)));

    if hide_on_blur {
        let win_clone = win.clone();
        let reuse_on_blur = opts
            .reusable
            .unwrap_or_else(|| matches!(mode, "fullscreen-overlay" | "custom"));
        win.on_window_event(move |event| {
            if let WindowEvent::Focused(false) = event {
                if reuse_on_blur {
                    let _ = win_clone.hide();
                } else {
                    let _ = win_clone.close();
                }
            }
        });
    }

    win.show()?;
    let _ = win.set_focus();

    Ok(PluginWindowInfo {
        label,
        mode: mode.to_string(),
        visible: true,
        width,
        height,
        x,
        y,
    })
}

/// 关闭指定插件的某个独立窗口或全部独立窗口（严格按插件前缀隔离）
pub fn close_plugin_windows(
    app: &AppHandle,
    plugin_id: &str,
    label_opt: Option<&str>,
) -> LukitResult<usize> {
    validate_plugin_id(plugin_id)?;
    let prefix = plugin_window_prefix(plugin_id);
    let mut closed = 0usize;

    if let Some(target_raw) = label_opt.map(str::trim).filter(|s| !s.is_empty()) {
        let target_label = if target_raw.starts_with(&prefix) {
            target_raw.to_string()
        } else {
            build_plugin_window_label(plugin_id, Some(target_raw))
        };
        if !target_label.starts_with(&prefix) {
            return Err(LukitError::PermissionDenied {
                plugin_id: plugin_id.to_string(),
                permission: "window.close(cross-plugin)".to_string(),
            });
        }
        if let Some(win) = app.get_webview_window(&target_label) {
            let _ = win.close();
            closed += 1;
        }
        return Ok(closed);
    }

    let targets: Vec<WebviewWindow> = app
        .webview_windows()
        .into_iter()
        .filter(|(label, _)| label.starts_with(&prefix))
        .map(|(_, win)| win)
        .collect();
    for win in targets {
        let _ = win.close();
        closed += 1;
    }
    Ok(closed)
}

/// 调整指定插件独立窗口的位置与尺寸（逻辑像素）
pub fn set_plugin_window_bounds(
    app: &AppHandle,
    plugin_id: &str,
    label_opt: Option<&str>,
    x: Option<f64>,
    y: Option<f64>,
    width: Option<f64>,
    height: Option<f64>,
) -> LukitResult<PluginWindowInfo> {
    validate_plugin_id(plugin_id)?;
    let prefix = plugin_window_prefix(plugin_id);
    let target_label = match label_opt.map(str::trim).filter(|s| !s.is_empty()) {
        Some(raw) if raw.starts_with(&prefix) => raw.to_string(),
        Some(raw) => build_plugin_window_label(plugin_id, Some(raw)),
        None => build_plugin_window_label(plugin_id, None),
    };

    let win = app
        .get_webview_window(&target_label)
        .ok_or_else(|| LukitError::InvalidPluginAction(format!("未找到插件窗口：{target_label}")))?;

    let scale = win.scale_factor().unwrap_or(1.0);
    if let (Some(w), Some(h)) = (width, height) {
        let pw = (w.clamp(160.0, 3840.0) * scale).round() as u32;
        let ph = (h.clamp(100.0, 2160.0) * scale).round() as u32;
        win.set_size(Size::Physical(PhysicalSize::new(pw, ph)))?;
    }
    if let (Some(lx), Some(ly)) = (x, y) {
        let px = (lx * scale).round() as i32;
        let py = (ly * scale).round() as i32;
        win.set_position(Position::Physical(PhysicalPosition::new(px, py)))?;
    }

    Ok(snapshot_window_info(&win, "custom"))
}

/// 列出当前插件已打开的全部独立窗口
pub fn list_plugin_windows(app: &AppHandle, plugin_id: &str) -> LukitResult<Vec<PluginWindowInfo>> {
    validate_plugin_id(plugin_id)?;
    let prefix = plugin_window_prefix(plugin_id);
    let mut list: Vec<PluginWindowInfo> = app
        .webview_windows()
        .into_iter()
        .filter(|(label, _)| label.starts_with(&prefix))
        .map(|(_, win)| snapshot_window_info(&win, "standalone"))
        .collect();
    list.sort_by(|a, b| a.label.cmp(&b.label));
    Ok(list)
}

/// 由全局快捷键或搜索触发：按插件或指定功能切换独立窗口（该目标窗口已开则关，未开则开）
pub fn toggle_plugin_window_for_manifest(
    app: &AppHandle,
    manifest: &PluginManifest,
    feature_code: Option<&str>,
    spec: &PluginWindowSpec,
) -> LukitResult<bool> {
    let clean_feature = feature_code.map(str::trim).filter(|s| !s.is_empty());
    let target_label = build_plugin_window_label(&manifest.id, clean_feature);
    let mode = validate_window_mode(&spec.mode)?;
    let reusable = spec
        .reusable
        .unwrap_or_else(|| matches!(mode, "fullscreen-overlay" | "custom"));
    let layout = WindowLayoutSpec::from_spec(spec);

    if let Some(existing) = app.get_webview_window(&target_label) {
        let visible = existing.is_visible().unwrap_or(false);
        if visible {
            if reusable {
                let _ = existing.hide();
            } else {
                let _ = existing.close();
            }
            return Ok(false);
        }
        // 已预热/隐藏的高频独立窗口：直接重定位到当前光标所在屏幕并瞬时显示（免冷启 WebView2）
        if spec.hide_main_window.unwrap_or(true) {
            let _ = hide_launcher(app);
        }
        let cursor_pos = find_cursor_position_from_app(app);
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
            let _ = existing.set_size(Size::Physical(PhysicalSize::new(width, height)));
            let _ = existing.set_position(Position::Physical(PhysicalPosition::new(x, y)));
        }
        let _ = existing.show();
        let _ = existing.set_focus();
        let _ = existing.emit(EVENT_WINDOW_SHOWN, 0u64);
        return Ok(true);
    }

    let entry = spec
        .entry
        .clone()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| {
            if manifest.entry.ends_with(".html") {
                manifest.entry.clone()
            } else {
                "index.html".to_string()
            }
        });

    let feature_title = clean_feature
        .and_then(|fc| manifest.features.iter().find(|f| f.code == fc))
        .map(|f| {
            if f.explain.is_empty() {
                manifest.name.clone()
            } else {
                format!("{} · {}", manifest.name, f.explain)
            }
        })
        .unwrap_or_else(|| manifest.name.clone());

    let opts = PluginWindowOptions {
        mode: mode.to_string(),
        entry,
        label_suffix: clean_feature.map(str::to_string),
        feature_code: clean_feature.map(str::to_string),
        title: Some(feature_title),
        layout,
        transparent: spec.transparent,
        always_on_top: spec.always_on_top,
        hide_on_blur: spec.hide_on_blur,
        hide_main_window: spec.hide_main_window.unwrap_or(true),
        decorations: spec.decorations,
        resizable: spec.resizable,
        skip_taskbar: spec.skip_taskbar,
        reusable: spec.reusable,
    };

    open_plugin_window(app, &manifest.id, opts)?;
    Ok(true)
}

/// 将主窗口定位到当前鼠标所在屏幕的水平居中、垂直靠上（顶部 20%）位置
pub fn position_on_cursor_monitor(window: &WebviewWindow) {
    let target_monitor = find_cursor_monitor(window);

    let Some(monitor) = target_monitor else {
        let _ = window.center();
        return;
    };

    let scale = monitor.scale_factor();
    let area = monitor.work_area();
    let mon_x = area.position.x;
    let mon_y = area.position.y;
    let mon_w = area.size.width as i32;
    let mon_h = area.size.height as i32;

    let win_w = (WINDOW_LOGICAL_WIDTH * scale).round() as i32;
    let x = mon_x + ((mon_w - win_w) / 2).max(0);
    // 顶部约 20% 处（中间靠上），为下方展开的结果网格、插件或设置界面留出充足空间
    let y = mon_y + ((mon_h as f64) * 0.20).round() as i32;

    let _ = window.set_position(Position::Physical(PhysicalPosition::new(x, y)));
}

/// 统一隐藏主窗口并通知前端释放瞬时缓存、调度后台 WebView2 低内存休眠
pub fn hide_window_and_schedule_trim(app: &AppHandle, window: &WebviewWindow) {
    mark_window_hidden();
    let _ = window.emit(EVENT_WINDOW_HIDDEN, ());
    let _ = window.hide();
    crate::memory::on_main_window_hidden(app);
}

pub fn show_launcher(app: &AppHandle) -> LukitResult<()> {
    let window = app
        .get_webview_window(MAIN_WINDOW_LABEL)
        .ok_or(LukitError::WindowNotFound)?;

    let elapsed_ms = elapsed_since_hidden_ms();
    crate::memory::on_main_window_shown(&window);
    position_on_cursor_monitor(&window);
    window.show()?;
    window.set_focus()?;
    let _ = window.emit(EVENT_WINDOW_SHOWN, elapsed_ms);
    Ok(())
}

pub fn show_launcher_view(app: &AppHandle, view: &str) -> LukitResult<()> {
    let window = app
        .get_webview_window(MAIN_WINDOW_LABEL)
        .ok_or(LukitError::WindowNotFound)?;

    crate::memory::on_main_window_shown(&window);
    position_on_cursor_monitor(&window);
    window.show()?;
    window.set_focus()?;
    let _ = window.emit(EVENT_OPEN_VIEW, view);
    Ok(())
}

/// 唤起主窗口并直接进入指定插件的停靠视图（供未声明独立窗口的插件快捷键直达使用）
pub fn emit_open_plugin(app: &AppHandle, plugin_id: &str, feature_code: &str) -> LukitResult<()> {
    let window = app
        .get_webview_window(MAIN_WINDOW_LABEL)
        .ok_or(LukitError::WindowNotFound)?;

    crate::memory::on_main_window_shown(&window);
    position_on_cursor_monitor(&window);
    window.show()?;
    window.set_focus()?;
    let _ = window.emit(
        EVENT_OPEN_PLUGIN,
        json!({
            "pluginId": plugin_id,
            "featureCode": feature_code,
        }),
    );
    Ok(())
}

pub fn toggle_launcher(app: &AppHandle) -> LukitResult<()> {
    let window = app
        .get_webview_window(MAIN_WINDOW_LABEL)
        .ok_or(LukitError::WindowNotFound)?;

    if window.is_visible()? {
        hide_window_and_schedule_trim(app, &window);
    } else {
        show_launcher(app)?;
    }
    Ok(())
}

pub fn hide_launcher(app: &AppHandle) -> LukitResult<()> {
    let window = app
        .get_webview_window(MAIN_WINDOW_LABEL)
        .ok_or(LukitError::WindowNotFound)?;

    if window.is_visible()? {
        hide_window_and_schedule_trim(app, &window);
    }
    Ok(())
}

pub fn emit_index_updated(app: &AppHandle, app_count: usize) {
    if let Some(window) = app.get_webview_window(MAIN_WINDOW_LABEL) {
        let _ = window.emit(EVENT_INDEX_UPDATED, app_count);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_plugin_window_label_isolation() {
        assert_eq!(
            build_plugin_window_label("com.lukit.snap", None),
            "plugin-win-com_lukit_snap-main"
        );
        assert_eq!(
            build_plugin_window_label("clipboard-dock", Some("bar 1")),
            "plugin-win-clipboard-dock-bar_1"
        );
        assert!(build_plugin_window_label("snap", Some("overlay"))
            .starts_with(&plugin_window_prefix("snap")));
    }

    #[test]
    fn test_compute_plugin_window_rect_modes() {
        // fullscreen-overlay 覆盖完整显示器区域（含任务栏）
        assert_eq!(
            compute_plugin_window_rect(
                "fullscreen-overlay",
                1920,
                0,
                2560,
                1440,
                1920,
                0,
                2560,
                1392,
                1.5,
                None,
                None,
                None,
                None
            ),
            (1920, 0, 2560, 1440)
        );

        // floating 默认居中
        assert_eq!(
            compute_plugin_window_rect(
                "floating",
                0,
                0,
                1920,
                1080,
                0,
                0,
                1920,
                1040,
                1.0,
                Some(800.0),
                Some(500.0),
                None,
                None
            ),
            (560, 270, 800, 500)
        );
    }

    #[test]
    fn test_validate_window_mode() {
        assert_eq!(validate_window_mode("fullscreen-overlay").unwrap(), "fullscreen-overlay");
        assert_eq!(validate_window_mode("floating").unwrap(), "floating");
        assert_eq!(validate_window_mode("custom").unwrap(), "custom");
        assert_eq!(validate_window_mode("").unwrap(), "custom");
        assert!(validate_window_mode("bottom-dock").is_err());
        assert!(validate_window_mode("modal").is_err());
    }

    #[test]
    fn test_compute_custom_percent_and_anchor_layout() {
        // 自定义底部 60% 宽 x 30% 高 + 12px 边距
        let layout_bottom = WindowLayoutSpec {
            width_percent: Some(60.0),
            height_percent: Some(30.0),
            anchor: Some("bottom".to_string()),
            margin: Some(12.0),
            ..WindowLayoutSpec::default()
        };
        assert_eq!(
            compute_plugin_window_rect_with_layout(
                "custom", 0, 0, 2000, 1100, 0, 0, 2000, 1000, 1.0, &layout_bottom, None
            ),
            (400, 688, 1200, 300)
        );

        // 右上角固定像素 400x300 + 16px 边距
        let layout_tr = WindowLayoutSpec {
            width: Some(400.0),
            height: Some(300.0),
            anchor: Some("top-right".to_string()),
            margin: Some(16.0),
            ..WindowLayoutSpec::default()
        };
        assert_eq!(
            compute_plugin_window_rect_with_layout(
                "custom", 0, 0, 1920, 1080, 0, 0, 1920, 1040, 1.0, &layout_tr, None
            ),
            (1504, 16, 400, 300)
        );

        // 相对百分比位置 xPercent=100, yPercent=50（右侧垂直居中）
        let layout_pct = WindowLayoutSpec {
            width_percent: Some(25.0),
            height_percent: Some(50.0),
            x_percent: Some(100.0),
            y_percent: Some(50.0),
            ..WindowLayoutSpec::default()
        };
        assert_eq!(
            compute_plugin_window_rect_with_layout(
                "custom", 0, 0, 2000, 1000, 0, 0, 2000, 1000, 1.0, &layout_pct, None
            ),
            (1500, 250, 500, 500)
        );

        // 鼠标位置锚点 cursor：常规位置 + 偏移
        let layout_cursor = WindowLayoutSpec {
            width: Some(300.0),
            height: Some(200.0),
            anchor: Some("cursor".to_string()),
            offset_x: Some(12.0),
            offset_y: Some(12.0),
            margin: Some(12.0),
            ..WindowLayoutSpec::default()
        };
        assert_eq!(
            compute_plugin_window_rect_with_layout(
                "custom", 0, 0, 1920, 1080, 0, 0, 1920, 1040, 1.0, &layout_cursor, Some((600, 400))
            ),
            (612, 412, 300, 200)
        );

        // 鼠标靠近右下角时自动夹紧在工作区内（不溢出屏幕）
        assert_eq!(
            compute_plugin_window_rect_with_layout(
                "custom", 0, 0, 1920, 1080, 0, 0, 1920, 1040, 1.0, &layout_cursor, Some((1880, 1000))
            ),
            (1608, 828, 300, 200)
        );
    }
}
