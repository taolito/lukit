use std::collections::{HashMap, HashSet};
use std::fs;

use serde::{Deserialize, Serialize};

use crate::error::{LukitError, LukitResult};
use crate::paths::LukitPaths;
use crate::search::engine::{IndexedItem, ItemCategory, SearchItem};

fn default_entry() -> String {
    "main.js".to_string()
}

/// 插件功能对文件/目录附件的声明式匹配规则（支持扩展名、正则、类型与数量约束）
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PluginFileMatchRule {
    /// 匹配目标类型："file" | "directory" | "any"（未指定时：若声明了 extensions 则默认 "file"，否则默认 "any"）
    #[serde(default)]
    pub file_type: Option<String>,
    /// 允许的扩展名列表（不区分大小写，带不带前导点均可，如 ["png", "jpg", "pdf"]）
    #[serde(default)]
    pub extensions: Vec<String>,
    /// 对文件名或完整路径匹配的正则表达式（如 "(?i)\.(png|webp)$"）
    #[serde(default, alias = "match")]
    pub regex: Option<String>,
    /// 最少匹配文件数（默认 1）
    #[serde(default)]
    pub min_length: Option<usize>,
    /// 最多匹配文件数（None 表示不限）
    #[serde(default)]
    pub max_length: Option<usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginFeature {
    pub code: String,
    pub explain: String,
    #[serde(default)]
    pub cmds: Vec<String>,
    /// 正则匹配规则：当用户输入匹配任一正则时，自动命中该插件并透传输入内容
    #[serde(default, alias = "matchRegex")]
    pub regex_cmds: Vec<String>,
    /// 文件/目录匹配规则：当搜索框附带文件且满足任一规则时自动命中该插件并透传文件列表
    #[serde(default, alias = "matchFiles")]
    pub file_cmds: Vec<PluginFileMatchRule>,
    /// 是否支持匹配剪贴板图片附件（如 OCR、图床、图片压缩等插件）
    #[serde(default, alias = "matchImage")]
    pub image_cmd: bool,
    /// 功能级独立窗口配置（若设置，则优先于插件级 windowMode）
    #[serde(default)]
    pub window_mode: Option<PluginWindowSpec>,
    /// 功能级推荐全局快捷键（如 "Ctrl+Shift+V"）
    #[serde(default)]
    pub suggested_shortcut: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginSettingOption {
    pub label: String,
    pub value: String,
}

/// 参考 Obsidian PluginSettingTab 与 DBX 声明式清单的插件配置字段定义
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginSettingField {
    pub key: String,
    pub label: String,
    /// "text" | "password" | "boolean" | "number" | "select"
    #[serde(rename = "type")]
    pub field_type: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub placeholder: String,
    #[serde(default)]
    pub default_value: Option<serde_json::Value>,
    #[serde(default)]
    pub options: Vec<PluginSettingOption>,
    /// 为 true 时由宿主写入隔离加密凭证库（secrets.vault.json），前端仅见脱敏摘要
    #[serde(default)]
    pub secret: bool,
    /// 为 true 时写入 sync-data.json 参与 WebDAV 同步（secret 字段默认不随明文同步）
    #[serde(default)]
    pub sync: bool,
}

/// 参考 DBX Sidecar 协议的原生扩展声明（二进制必须位于 plugins/<id>/bin/ 内）
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginSidecarSpec {
    pub entry: String,
    #[serde(default)]
    pub timeout_ms: Option<u64>,
}

fn default_window_mode() -> String {
    "custom".to_string()
}

/// 插件独立窗口声明（支持预设模式以及自定义屏幕占比、像素尺寸与相对锚点定位）
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginWindowSpec {
    /// "fullscreen-overlay" | "floating" | "custom"（省略时默认 "custom"）
    #[serde(default = "default_window_mode")]
    pub mode: String,
    /// 独立窗口入口 HTML（默认回退到 manifest.entry 或 "index.html"）
    #[serde(default)]
    pub entry: Option<String>,
    /// 逻辑像素宽度（floating/custom 默认 720）
    #[serde(default)]
    pub width: Option<f64>,
    /// 逻辑像素高度（floating/custom 默认 480）
    #[serde(default)]
    pub height: Option<f64>,
    /// 占据屏幕工作区宽度的百分比（5..=100，优先于 width）
    #[serde(default)]
    pub width_percent: Option<f64>,
    /// 占据屏幕工作区高度的百分比（5..=100，优先于 height）
    #[serde(default)]
    pub height_percent: Option<f64>,
    /// 相对屏幕工作区或鼠标位置的锚点："center" | "cursor" | "top" | "bottom" | "left" | "right" | "top-left" | "top-right" | "bottom-left" | "bottom-right"
    #[serde(default)]
    pub anchor: Option<String>,
    /// 相对工作区左上角的逻辑像素 X 坐标
    #[serde(default)]
    pub x: Option<f64>,
    /// 相对工作区左上角的逻辑像素 Y 坐标
    #[serde(default)]
    pub y: Option<f64>,
    /// 相对可用水平空间的百分比位置（0 = 贴左，50 = 居中，100 = 贴右）
    #[serde(default)]
    pub x_percent: Option<f64>,
    /// 相对可用垂直空间的百分比位置（0 = 贴顶，50 = 居中，100 = 贴底）
    #[serde(default)]
    pub y_percent: Option<f64>,
    /// 在锚点/百分比计算基础上的水平微调偏移（逻辑像素）
    #[serde(default)]
    pub offset_x: Option<f64>,
    /// 在锚点/百分比计算基础上的垂直微调偏移（逻辑像素）
    #[serde(default)]
    pub offset_y: Option<f64>,
    /// 贴边锚点距离屏幕边缘的内边距（逻辑像素，0..=200）
    #[serde(default)]
    pub margin: Option<f64>,
    /// 是否透明背景（fullscreen-overlay 默认 true）
    #[serde(default)]
    pub transparent: Option<bool>,
    /// 是否置顶（fullscreen-overlay / custom 默认 true）
    #[serde(default)]
    pub always_on_top: Option<bool>,
    /// 失焦自动隐藏或关闭（默认 false）
    #[serde(default)]
    pub hide_on_blur: Option<bool>,
    /// 打开独立窗口前是否隐藏 Lukit 主窗口（默认 true）
    #[serde(default)]
    pub hide_main_window: Option<bool>,
    /// 是否显示系统标题栏边框（fullscreen-overlay/custom 默认 false，floating 默认 true）
    #[serde(default)]
    pub decorations: Option<bool>,
    /// 是否允许用户拖拽调整窗口大小
    #[serde(default)]
    pub resizable: Option<bool>,
    /// 是否隐藏任务栏图标
    #[serde(default)]
    pub skip_taskbar: Option<bool>,
    /// 失焦或切换时是否隐藏复用而非销毁 WebView 实例（高频工具窗建议 true）
    #[serde(default)]
    pub reusable: Option<bool>,
}

impl PluginWindowSpec {
    /// 构造默认居中自定义独立窗口规格（720×480，打开前隐藏主搜索框）
    pub fn default_custom() -> Self {
        Self {
            mode: default_window_mode(),
            entry: None,
            width: Some(720.0),
            height: Some(480.0),
            width_percent: None,
            height_percent: None,
            anchor: Some("center".to_string()),
            x: None,
            y: None,
            x_percent: None,
            y_percent: None,
            offset_x: None,
            offset_y: None,
            margin: None,
            transparent: None,
            always_on_top: None,
            hide_on_blur: None,
            hide_main_window: Some(true),
            decorations: None,
            resizable: None,
            skip_taskbar: None,
            reusable: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginManifest {
    pub id: String,
    pub name: String,
    pub version: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub author: String,
    #[serde(default = "default_entry")]
    pub entry: String,
    #[serde(default)]
    pub styles: Option<String>,
    #[serde(default)]
    pub permissions: Vec<String>,
    #[serde(default)]
    pub features: Vec<PluginFeature>,
    #[serde(default)]
    pub settings_schema: Vec<PluginSettingField>,
    #[serde(default)]
    pub sidecar: Option<PluginSidecarSpec>,
    #[serde(default)]
    pub window_mode: Option<PluginWindowSpec>,
    #[serde(default)]
    pub suggested_shortcut: Option<String>,
    /// 插件自定义设置页面入口 HTML（如 "settings.html"，可在插件详情中点击打开）
    #[serde(default, alias = "settingsPage", alias = "settingsMain")]
    pub settings_entry: Option<String>,
    /// 插件自定义图标（包内相对路径如 "icon.png" 或远程 https:// URL）
    #[serde(default, alias = "iconUrl")]
    pub icon: Option<String>,
    /// 插件完整功能介绍（支持多段文本与轻量 Markdown 列表）
    #[serde(default)]
    pub detail_description: Option<String>,
    /// 插件预览图列表（包内相对路径或远程 https:// URL）
    #[serde(default, alias = "previews")]
    pub screenshots: Vec<String>,
    /// 插件核心功能亮点列表
    #[serde(default, alias = "featuresSummary")]
    pub highlights: Vec<String>,
}

/// 插件功能级摘要（供前端展示并单独绑定全局快捷键）
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InstalledPluginFeatureSummary {
    pub code: String,
    pub explain: String,
    pub cmds: Vec<String>,
    pub regex_cmds: Vec<String>,
    pub window_mode: Option<PluginWindowSpec>,
    pub suggested_shortcut: Option<String>,
    pub bound_shortcut: Option<String>,
}

/// 规范化快捷键打开目标模式："window"（独立窗口）| "main"（主页面）| None（按插件默认策略）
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

/// 辅助函数：将 PluginManifest 转换为 InstalledPluginSummary（统一包含功能级热键绑定）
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
    let has_window_create = m.permissions.iter().any(|p| p == "window.create");
    let any_feat_has_window = m.features.iter().any(|f| f.window_mode.is_some());
    let plugin_is_fullscreen_overlay = m
        .window_mode
        .as_ref()
        .map(|w| w.mode.eq_ignore_ascii_case("fullscreen-overlay"))
        .unwrap_or(false);
    let features: Vec<InstalledPluginFeatureSummary> = m
        .features
        .iter()
        .enumerate()
        .map(|(idx, f)| {
            let key = format_shortcut_target(&m.id, Some(&f.code));
            let key_win = format_shortcut_target_with_mode(&m.id, Some(&f.code), Some("window"));
            let key_main = format_shortcut_target_with_mode(&m.id, Some(&f.code), Some("main"));
            let effective_window_mode = if any_feat_has_window {
                f.window_mode.clone()
            } else if idx == 0 && !plugin_is_fullscreen_overlay {
                m.window_mode.clone().or_else(|| {
                    if has_window_create {
                        Some(PluginWindowSpec::default_custom())
                    } else {
                        None
                    }
                })
            } else {
                None
            };
            InstalledPluginFeatureSummary {
                code: f.code.clone(),
                explain: if f.explain.is_empty() {
                    f.code.clone()
                } else {
                    f.explain.clone()
                },
                cmds: f.cmds.clone(),
                regex_cmds: f.regex_cmds.clone(),
                window_mode: effective_window_mode,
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
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InstalledPluginSummary {
    pub id: String,
    pub name: String,
    pub version: String,
    pub description: String,
    pub detail_description: Option<String>,
    pub icon_url: Option<String>,
    pub screenshots: Vec<String>,
    pub highlights: Vec<String>,
    pub author: String,
    pub permissions: Vec<String>,
    pub enabled: bool,
    pub feature_count: usize,
    pub cmds: Vec<String>,
    pub regex_cmds: Vec<String>,
    pub default_feature_code: String,
    pub settings_schema: Vec<PluginSettingField>,
    pub has_sidecar: bool,
    pub window_mode: Option<PluginWindowSpec>,
    pub suggested_shortcut: Option<String>,
    pub settings_entry: Option<String>,
    pub bound_shortcut: Option<String>,
    pub features: Vec<InstalledPluginFeatureSummary>,
}

/// 严格校验插件 ID，防止目录穿越攻击
pub fn validate_plugin_id(id: &str) -> LukitResult<()> {
    let valid = !id.is_empty()
        && id.len() <= 64
        && !id.starts_with('.')
        && !id.contains("..")
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.');
    if !valid {
        return Err(LukitError::InvalidPluginId(id.to_string()));
    }
    Ok(())
}

/// 声明式懒加载扫描：仅解析 ~/.lukit/plugins/<id>/manifest.json，不加载插件代码
pub fn scan_installed_manifests(paths: &LukitPaths) -> Vec<PluginManifest> {
    let Ok(entries) = fs::read_dir(&paths.plugins_dir) else {
        return Vec::new();
    };

    let mut manifests = Vec::new();
    for entry in entries.flatten() {
        let dir = entry.path();
        if !dir.is_dir() {
            continue;
        }
        let manifest_path = dir.join("manifest.json");
        let Ok(raw) = fs::read_to_string(&manifest_path) else {
            continue;
        };
        let Ok(manifest) = serde_json::from_str::<PluginManifest>(&raw) else {
            continue;
        };
        if validate_plugin_id(&manifest.id).is_ok() {
            manifests.push(manifest);
        }
    }

    manifests.sort_by(|a, b| a.name.cmp(&b.name));
    manifests
}

pub fn list_installed_summaries(
    paths: &LukitPaths,
    enabled_ids: &[String],
    plugin_shortcuts: &HashMap<String, String>,
) -> Vec<InstalledPluginSummary> {
    let enabled_set: HashSet<&str> = enabled_ids.iter().map(String::as_str).collect();
    scan_installed_manifests(paths)
        .into_iter()
        .map(|m| {
            let enabled = enabled_set.contains(m.id.as_str());
            build_installed_summary(m, enabled, plugin_shortcuts)
        })
        .collect()
}

/// 将插件清单中的资源地址（https/http/data:image/plugin:// 或相对路径）规范化为可加载 URL
pub fn resolve_plugin_asset_url(plugin_id: &str, raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("https://")
        || lower.starts_with("http://")
        || lower.starts_with("data:image/")
        || lower.starts_with("plugin://")
    {
        Some(trimmed.to_string())
    } else {
        Some(crate::plugin::protocol::build_plugin_entry_url(plugin_id, trimmed))
    }
}

/// 解析已安装插件的图标 URL：优先使用 manifest.icon / iconUrl，若未声明则探测插件目录常见图标文件
pub fn resolve_plugin_icon_url(paths: &LukitPaths, manifest: &PluginManifest) -> Option<String> {
    if let Some(url) = manifest
        .icon
        .as_deref()
        .and_then(|raw| resolve_plugin_asset_url(&manifest.id, raw))
    {
        return Some(url);
    }
    let dir = paths.plugin_dir(&manifest.id);
    for candidate in [
        "icon.svg",
        "icon.png",
        "logo.svg",
        "logo.png",
        "assets/icon.svg",
        "assets/icon.png",
        "assets/logo.svg",
        "assets/logo.png",
    ] {
        if dir.join(candidate).is_file() {
            return Some(crate::plugin::protocol::build_plugin_entry_url(
                &manifest.id,
                candidate,
            ));
        }
    }
    None
}

/// 将已启用插件的 manifest 声明转换为 SearchEngine 索引项
pub fn build_indexed_plugins(
    paths: &LukitPaths,
    enabled_ids: &[String],
) -> Vec<IndexedItem> {
    let enabled_set: HashSet<&str> = enabled_ids.iter().map(String::as_str).collect();
    let mut indexed = Vec::new();

    for manifest in scan_installed_manifests(paths) {
        if !enabled_set.contains(manifest.id.as_str()) {
            continue;
        }

        let resolved_icon = resolve_plugin_icon_url(paths, &manifest).unwrap_or_else(|| {
            if manifest.id == "calculator" {
                "calculator".to_string()
            } else {
                "braces".to_string()
            }
        });

        if manifest.features.is_empty() {
            let item = SearchItem {
                id: format!("plugin:{}:default", manifest.id),
                title: manifest.name.clone(),
                subtitle: if manifest.description.is_empty() {
                    format!("插件 · v{}", manifest.version)
                } else {
                    manifest.description.clone()
                },
                category: ItemCategory::Plugin,
                icon: resolved_icon,
                aliases: vec![manifest.id.clone()],
                regex_patterns: Vec::new(),
                file_rules: Vec::new(),
                accept_image: false,
                frecency: 40,
                exec: None,
                args: Vec::new(),
                working_dir: None,
            };
            indexed.push(IndexedItem::from_item(item));
            continue;
        }

        for feature in &manifest.features {
            let mut aliases = feature.cmds.clone();
            aliases.push(manifest.id.clone());
            aliases.push(manifest.name.clone());

            let item = SearchItem {
                id: format!("plugin:{}:{}", manifest.id, feature.code),
                title: if feature.explain.is_empty() {
                    manifest.name.clone()
                } else {
                    feature.explain.clone()
                },
                subtitle: format!("{} · v{}", manifest.name, manifest.version),
                category: ItemCategory::Plugin,
                icon: resolved_icon.clone(),
                aliases,
                regex_patterns: feature.regex_cmds.clone(),
                file_rules: feature.file_cmds.clone(),
                accept_image: feature.image_cmd,
                frecency: 40,
                exec: None,
                args: Vec::new(),
                working_dir: None,
            };
            indexed.push(IndexedItem::from_item(item));
        }
    }

    indexed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_validate_plugin_id_blocks_traversal() {
        assert!(validate_plugin_id("json-formatter").is_ok());
        assert!(validate_plugin_id("com.lukit.calc_v2").is_ok());
        assert!(validate_plugin_id("../evil").is_err());
        assert!(validate_plugin_id("a/b").is_err());
        assert!(validate_plugin_id(".hidden").is_err());
        assert!(validate_plugin_id("").is_err());
    }
}
