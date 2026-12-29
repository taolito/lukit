use std::collections::{HashMap, HashSet};

use crate::error::{LukitError, LukitResult};

use super::loader::{resolve_plugin_asset_url, validate_plugin_id};
use super::schema::{
    normalize_plugin_lifecycle, InstalledPluginFeatureSummary, InstalledPluginPageSummary,
    InstalledPluginSummary, PluginManifest, PluginPageDeclaration, PluginPageShortcutSpec,
};

pub fn normalize_shortcut_open_mode(raw: Option<&str>) -> Option<&'static str> {
    match raw.map(str::trim).map(str::to_ascii_lowercase).as_deref() {
        Some("window") | Some("standalone") => Some("window"),
        Some("main") | Some("inline") | Some("launcher") => Some("main"),
        _ => None,
    }
}

/// 构造插件/功能级快捷键存储键："<plugin_id>[:<feature_code>][@window|@main]"
pub fn format_shortcut_target_with_mode(
    plugin_id: &str,
    feature_code: Option<&str>,
    open_mode: Option<&str>,
) -> String {
    let base = match feature_code.map(str::trim).filter(|s| !s.is_empty()) {
        Some(fc) => format!("{plugin_id}:{fc}"),
        None => plugin_id.to_string(),
    };
    match normalize_shortcut_open_mode(open_mode) {
        Some(mode) => format!("{base}@{mode}"),
        None => base,
    }
}

/// 构造插件/功能级快捷键存储键：插件级为 "<plugin_id>"，功能级为 "<plugin_id>:<feature_code>"
pub fn format_shortcut_target(plugin_id: &str, feature_code: Option<&str>) -> String {
    format_shortcut_target_with_mode(plugin_id, feature_code, None)
}

/// 解析快捷键存储键 -> (plugin_id, Option<feature_code>, Option<open_mode>)
pub fn parse_shortcut_target_full(target: &str) -> (&str, Option<&str>, Option<&str>) {
    let (base, mode_opt) = if let Some((left, right)) = target.rsplit_once('@') {
        if let Some(norm) = normalize_shortcut_open_mode(Some(right)) {
            (left, Some(norm))
        } else {
            (target, None)
        }
    } else {
        (target, None)
    };
    if let Some((pid, fc)) = base.split_once(':') {
        let fc_trim = fc.trim();
        if !fc_trim.is_empty() {
            return (pid, Some(fc_trim), mode_opt);
        }
        return (pid, None, mode_opt);
    }
    (base, None, mode_opt)
}

/// 解析快捷键存储键 -> (plugin_id, Option<feature_code>)
pub fn parse_shortcut_target(target: &str) -> (&str, Option<&str>) {
    let (pid, fc, _) = parse_shortcut_target_full(target);
    (pid, fc)
}

pub fn is_safe_relative_entry(raw: &str) -> bool {
    let trimmed = raw.trim();
    !trimmed.is_empty()
        && !trimmed.contains("..")
        && !trimmed.starts_with('/')
        && !trimmed.starts_with('\\')
        && !trimmed.contains(':')
}

fn page_allowed_by_permissions(manifest: &PluginManifest, page: &PluginPageDeclaration) -> bool {
    if page.kind == "main" {
        return true;
    }
    let Some(spec) = page.window_mode.as_ref() else {
        return false;
    };
    let has_create = manifest.permissions.iter().any(|p| p == "window.create");
    if !has_create {
        return false;
    }
    if spec.mode.trim().eq_ignore_ascii_case("fullscreen-overlay") {
        return manifest.permissions.iter().any(|p| p == "window.overlay");
    }
    true
}

/// 解析并校验插件的声明式页面清单：
/// - 若 manifest.pages 为空：仅提供 1 个隐式主页面 `main`（不允许创建任何独立窗口）
/// - 若 manifest.pages 非空：严格校验 id 唯一性、entry 路径安全及 kind="window" 的 windowMode 与权限声明
pub fn resolve_declared_pages(manifest: &PluginManifest) -> Vec<PluginPageDeclaration> {
    if manifest.pages.is_empty() {
        return vec![PluginPageDeclaration {
            id: "main".to_string(),
            title: "主界面".to_string(),
            kind: "main".to_string(),
            default: true,
            entry: Some(manifest.entry.clone()),
            route: None,
            params: None,
            window_mode: None,
            shortcut: Some(PluginPageShortcutSpec {
                allow: true,
                suggested: manifest.suggested_shortcut.clone(),
            }),
        }];
    }

    let mut seen = HashSet::new();
    let mut valid = Vec::new();
    for raw in &manifest.pages {
        let id = raw.id.trim().to_string();
        if validate_plugin_id(&id).is_err() || !seen.insert(id.clone()) {
            continue;
        }
        let kind = match raw.kind.trim().to_ascii_lowercase().as_str() {
            "" | "main" => "main".to_string(),
            "window" => "window".to_string(),
            _ => continue,
        };
        let entry = match raw.entry.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            Some(e) if is_safe_relative_entry(e) => Some(e.to_string()),
            Some(_) => continue,
            None => Some(manifest.entry.clone()),
        };
        let title = if raw.title.trim().is_empty() {
            if kind == "window" {
                format!("{id}（独立窗口）")
            } else {
                id.clone()
            }
        } else {
            raw.title.trim().to_string()
        };

        let normalized = PluginPageDeclaration {
            id,
            title,
            kind,
            default: raw.default,
            entry,
            route: raw
                .route
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string),
            params: raw.params.clone(),
            window_mode: raw.window_mode.clone(),
            shortcut: raw.shortcut.clone(),
        };
        if !page_allowed_by_permissions(manifest, &normalized) {
            continue;
        }
        valid.push(normalized);
    }

    if valid.is_empty() {
        return vec![PluginPageDeclaration {
            id: "main".to_string(),
            title: "主界面".to_string(),
            kind: "main".to_string(),
            default: true,
            entry: Some(manifest.entry.clone()),
            route: None,
            params: None,
            window_mode: None,
            shortcut: Some(PluginPageShortcutSpec {
                allow: true,
                suggested: manifest.suggested_shortcut.clone(),
            }),
        }];
    }

    if !valid.iter().any(|p| p.default) {
        if let Some(first_main) = valid.iter_mut().find(|p| p.kind == "main") {
            first_main.default = true;
        } else if let Some(first) = valid.first_mut() {
            first.default = true;
        }
    }
    valid
}

/// 严格校验并查找已声明的独立窗口页面（未在 manifest.pages 中声明或缺少 windowMode/权限一律拒绝）
pub fn find_declared_window_page(
    manifest: &PluginManifest,
    page_id: &str,
) -> LukitResult<PluginPageDeclaration> {
    let clean_id = page_id.trim();
    if clean_id.is_empty() {
        return Err(LukitError::InvalidPluginAction(
            "创建独立窗口必须指定已在 manifest.json 的 pages 中声明的 pageId".to_string(),
        ));
    }
    let raw_page = manifest
        .pages
        .iter()
        .find(|p| p.id.trim() == clean_id)
        .ok_or_else(|| {
            LukitError::InvalidPluginAction(format!(
                "独立窗口页面「{clean_id}」未在 manifest.json 的 pages 中声明，拒绝创建"
            ))
        })?;
    if !raw_page.kind.trim().eq_ignore_ascii_case("window") {
        return Err(LukitError::InvalidPluginAction(format!(
            "页面「{clean_id}」声明为 main 类型，不能作为独立窗口创建"
        )));
    }
    let Some(spec) = raw_page.window_mode.as_ref() else {
        return Err(LukitError::InvalidPluginAction(format!(
            "独立窗口页面「{clean_id}」缺少 windowMode 声明，拒绝创建"
        )));
    };
    if !manifest.permissions.iter().any(|p| p == "window.create") {
        return Err(LukitError::PermissionDenied { plugin_id: manifest.id.clone(), permission: "window.create".to_string() });
    }
    if spec.mode.trim().eq_ignore_ascii_case("fullscreen-overlay")
        && !manifest.permissions.iter().any(|p| p == "window.overlay")
    {
        return Err(LukitError::PermissionDenied { plugin_id: manifest.id.clone(), permission: "window.overlay".to_string() });
    }
    if let Some(entry) = raw_page.entry.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        if !is_safe_relative_entry(entry) {
            return Err(LukitError::InvalidPluginAction(format!(
                "独立窗口页面「{clean_id}」的 entry 路径不合法"
            )));
        }
    }
    resolve_declared_pages(manifest)
        .into_iter()
        .find(|p| p.id == clean_id && p.kind == "window")
        .ok_or_else(|| {
            LukitError::InvalidPluginAction(format!(
                "独立窗口页面「{clean_id}」未通过声明与权限校验，拒绝创建"
            ))
        })
}

/// 辅助函数：将 PluginManifest 转换为 InstalledPluginSummary（统一包含声明式页面热键绑定）
pub fn build_installed_summary(
    m: PluginManifest,
    enabled: bool,
    plugin_shortcuts: &HashMap<String, String>,
) -> InstalledPluginSummary {
    let mut cmds = Vec::new();
    let mut regex_cmds = Vec::new();
    for feat in &m.features {
        for c in &feat.cmds {
            if !cmds.contains(c) {
                cmds.push(c.clone());
            }
        }
        for r in &feat.regex_cmds {
            if !regex_cmds.contains(r) {
                regex_cmds.push(r.clone());
            }
        }
    }
    let default_feature_code = m
        .features
        .first()
        .map(|f| f.code.clone())
        .unwrap_or_else(|| "default".to_string());
    let main_key = format_shortcut_target_with_mode(&m.id, None, Some("main"));
    let win_key = format_shortcut_target_with_mode(&m.id, None, Some("window"));
    let bound_shortcut = plugin_shortcuts
        .get(&main_key)
        .or_else(|| plugin_shortcuts.get(&m.id))
        .or_else(|| plugin_shortcuts.get(&win_key))
        .cloned();
    let declared_pages = resolve_declared_pages(&m);
    let pages: Vec<InstalledPluginPageSummary> = declared_pages
        .into_iter()
        .map(|p| {
            let key_plain = format_shortcut_target(&m.id, Some(&p.id));
            let key_mode = format_shortcut_target_with_mode(&m.id, Some(&p.id), Some(&p.kind));
            let mut bound = plugin_shortcuts
                .get(&key_plain)
                .or_else(|| plugin_shortcuts.get(&key_mode))
                .cloned();
            if bound.is_none() && p.default {
                bound = plugin_shortcuts
                    .get(&main_key)
                    .or_else(|| plugin_shortcuts.get(&m.id))
                    .or_else(|| plugin_shortcuts.get(&win_key))
                    .cloned();
            }
            let allow_shortcut = p.shortcut.as_ref().map(|s| s.allow).unwrap_or(true);
            let suggested_shortcut = p.shortcut.as_ref().and_then(|s| s.suggested.clone());
            InstalledPluginPageSummary {
                id: p.id,
                title: p.title,
                kind: p.kind,
                default: p.default,
                entry: p.entry,
                route: p.route,
                params: p.params,
                window_mode: p.window_mode,
                allow_shortcut,
                suggested_shortcut,
                bound_shortcut: bound,
            }
        })
        .collect();

    let features: Vec<InstalledPluginFeatureSummary> = m
        .features
        .iter()
        .enumerate()
        .map(|(idx, f)| {
            let is_main = idx == 0;
            let match_plugin_name = f.match_plugin_name.unwrap_or(is_main);
            let key = format_shortcut_target(&m.id, Some(&f.code));
            let key_win = format_shortcut_target_with_mode(&m.id, Some(&f.code), Some("window"));
            let key_main = format_shortcut_target_with_mode(&m.id, Some(&f.code), Some("main"));
            InstalledPluginFeatureSummary {
                code: f.code.clone(),
                explain: if f.explain.trim().is_empty() {
                    if is_main {
                        m.name.clone()
                    } else {
                        f.code.clone()
                    }
                } else {
                    f.explain.trim().to_string()
                },
                is_main,
                match_plugin_name,
                cmds: f.cmds.clone(),
                regex_cmds: f.regex_cmds.clone(),
                over: f.over.clone(),
                file_cmds: f.file_cmds.clone(),
                image_cmd: f.image_cmd,
                window_mode: f.window_mode.clone(),
                entry_mode: f
                    .entry_mode
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(|s| s.to_ascii_lowercase()),
                window_page_id: f
                    .window_page_id
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string),
                suggested_shortcut: f.suggested_shortcut.clone(),
                bound_shortcut: plugin_shortcuts
                    .get(&key_win)
                    .or_else(|| plugin_shortcuts.get(&key))
                    .or_else(|| plugin_shortcuts.get(&key_main))
                    .cloned(),
            }
        })
        .collect();

    let icon_url = m
        .icon
        .as_deref()
        .and_then(|raw| resolve_plugin_asset_url(&m.id, raw));
    let screenshots = m
        .screenshots
        .iter()
        .filter_map(|s| resolve_plugin_asset_url(&m.id, s))
        .collect();

    InstalledPluginSummary {
        id: m.id,
        name: m.name,
        version: m.version,
        description: m.description,
        detail_description: m.detail_description.filter(|s| !s.trim().is_empty()),
        icon_url,
        screenshots,
        highlights: m
            .highlights
            .into_iter()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect(),
        author: m.author,
        permissions: m.permissions,
        enabled,
        feature_count: m.features.len().max(1),
        cmds,
        regex_cmds,
        default_feature_code,
        settings_schema: m.settings_schema,
        has_sidecar: m.sidecar.is_some(),
        window_mode: m.window_mode,
        suggested_shortcut: m.suggested_shortcut,
        settings_entry: m.settings_entry.filter(|s| !s.trim().is_empty()),
        bound_shortcut,
        features,
        pages,
        lifecycle: Some(normalize_plugin_lifecycle(m.lifecycle.as_deref()).to_string()),
        min_host_version: m
            .min_host_version
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty()),
    }
}

