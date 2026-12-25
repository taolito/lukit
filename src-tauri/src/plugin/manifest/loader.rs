use std::collections::{HashMap, HashSet};
use std::fs;

use crate::error::{LukitError, LukitResult};
use crate::paths::LukitPaths;
use crate::search::engine::{IndexedItem, ItemCategory, SearchItem};

use super::pages::build_installed_summary;
use super::schema::{InstalledPluginSummary, PluginManifest};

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

/// 将单个插件 manifest 转换为 SearchEngine 索引项：
/// - 主入口（features[0]）默认匹配插件名/ID（matchPluginName 默认 true）
/// - 子入口（features[1..]）默认仅使用自身 explain 与 cmds/regexCmds/over/fileCmds/imageCmd 独立匹配（matchPluginName 默认 false）
pub fn build_indexed_items_for_manifest(
    manifest: &PluginManifest,
    resolved_icon: &str,
) -> Vec<IndexedItem> {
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
            icon: resolved_icon.to_string(),
            aliases: vec![manifest.id.clone()],
            regex_patterns: Vec::new(),
            over_rules: Vec::new(),
            file_rules: Vec::new(),
            accept_image: false,
            frecency: 40,
            exec: None,
            args: Vec::new(),
            working_dir: None,
        };
        return vec![IndexedItem::from_item(item)];
    }

    let mut indexed = Vec::with_capacity(manifest.features.len());
    for (idx, feature) in manifest.features.iter().enumerate() {
        let is_main = idx == 0;
        let match_plugin_name = feature.match_plugin_name.unwrap_or(is_main);

        let mut aliases: Vec<String> = Vec::new();
        for raw_cmd in &feature.cmds {
            let trimmed = raw_cmd.trim();
            if !trimmed.is_empty() && !aliases.iter().any(|a| a == trimmed) {
                aliases.push(trimmed.to_string());
            }
        }
        if match_plugin_name {
            if !manifest.id.trim().is_empty() && !aliases.iter().any(|a| a == &manifest.id) {
                aliases.push(manifest.id.clone());
            }
            if !manifest.name.trim().is_empty() && !aliases.iter().any(|a| a == &manifest.name) {
                aliases.push(manifest.name.clone());
            }
        }

        let title = if feature.explain.trim().is_empty() {
            if is_main {
                manifest.name.clone()
            } else {
                feature.code.clone()
            }
        } else {
            feature.explain.trim().to_string()
        };

        let item = SearchItem {
            id: format!("plugin:{}:{}", manifest.id, feature.code),
            title,
            subtitle: format!("{} · v{}", manifest.name, manifest.version),
            category: ItemCategory::Plugin,
            icon: resolved_icon.to_string(),
            aliases,
            regex_patterns: feature.regex_cmds.clone(),
            over_rules: feature.over.clone(),
            file_rules: feature.file_cmds.clone(),
            accept_image: feature.image_cmd,
            frecency: 40,
            exec: None,
            args: Vec::new(),
            working_dir: None,
        };
        indexed.push(IndexedItem::from_item(item));
    }

    indexed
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

        let resolved_icon = resolve_plugin_icon_url(paths, &manifest)
            .unwrap_or_else(|| "braces".to_string());
        indexed.extend(build_indexed_items_for_manifest(&manifest, &resolved_icon));
    }

    indexed
}

