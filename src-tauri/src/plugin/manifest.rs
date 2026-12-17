use std::collections::{HashMap, HashSet};
use std::fs;

use serde::{Deserialize, Serialize};

use crate::error::{LukitError, LukitResult};
use crate::paths::LukitPaths;
use crate::search::engine::{IndexedItem, ItemCategory, SearchItem};

fn default_entry() -> String {
    "main.js".to_string()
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

/// 插件独立窗口声明（如全屏透明遮罩截图取色、底部横条剪贴板、独立悬浮工具窗）
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginWindowSpec {
    /// "fullscreen-overlay" | "bottom-dock" | "floating"
    pub mode: String,
    /// 独立窗口入口 HTML（默认回退到 manifest.entry 或 "index.html"）
    #[serde(default)]
    pub entry: Option<String>,
    /// 逻辑宽度（floating 默认 720；bottom-dock 默认屏幕工作区宽）
    #[serde(default)]
    pub width: Option<f64>,
    /// 逻辑高度（floating 默认 480；bottom-dock 默认 240）
    #[serde(default)]
    pub height: Option<f64>,
    /// 是否透明背景（fullscreen-overlay 默认 true）
    #[serde(default)]
    pub transparent: Option<bool>,
    /// 是否置顶（fullscreen-overlay / bottom-dock 默认 true）
    #[serde(default)]
    pub always_on_top: Option<bool>,
    /// 失焦自动关闭（bottom-dock 默认 true；floating 默认 false）
    #[serde(default)]
    pub hide_on_blur: Option<bool>,
    /// 打开独立窗口前是否隐藏 Lukit 主窗口（默认 true）
    #[serde(default)]
    pub hide_main_window: Option<bool>,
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

/// 构造插件/功能级快捷键存储键：插件级为 "<plugin_id>"，功能级为 "<plugin_id>:<feature_code>"
pub fn format_shortcut_target(plugin_id: &str, feature_code: Option<&str>) -> String {
    match feature_code.map(str::trim).filter(|s| !s.is_empty()) {
        Some(fc) => format!("{plugin_id}:{fc}"),
        None => plugin_id.to_string(),
    }
}

/// 解析快捷键存储键 -> (plugin_id, Option<feature_code>)
pub fn parse_shortcut_target(target: &str) -> (&str, Option<&str>) {
    if let Some((pid, fc)) = target.split_once(':') {
        let fc_trim = fc.trim();
        if !fc_trim.is_empty() {
            return (pid, Some(fc_trim));
        }
        return (pid, None);
    }
    (target, None)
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
    let bound_shortcut = plugin_shortcuts.get(&m.id).cloned();
    let features: Vec<InstalledPluginFeatureSummary> = m
        .features
        .iter()
        .map(|f| {
            let key = format_shortcut_target(&m.id, Some(&f.code));
            InstalledPluginFeatureSummary {
                code: f.code.clone(),
                explain: if f.explain.is_empty() {
                    f.code.clone()
                } else {
                    f.explain.clone()
                },
                cmds: f.cmds.clone(),
                regex_cmds: f.regex_cmds.clone(),
                window_mode: f.window_mode.clone().or_else(|| m.window_mode.clone()),
                suggested_shortcut: f.suggested_shortcut.clone(),
                bound_shortcut: plugin_shortcuts.get(&key).cloned(),
            }
        })
        .collect();

    InstalledPluginSummary {
        id: m.id,
        name: m.name,
        version: m.version,
        description: m.description,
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
                icon: "braces".to_string(),
                aliases: vec![manifest.id.clone()],
                regex_patterns: Vec::new(),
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
                icon: if manifest.id == "calculator" {
                    "calculator".to_string()
                } else {
                    "braces".to_string()
                },
                aliases,
                regex_patterns: feature.regex_cmds.clone(),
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
