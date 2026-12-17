use std::collections::HashSet;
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
) -> Vec<InstalledPluginSummary> {
    let enabled_set: HashSet<&str> = enabled_ids.iter().map(String::as_str).collect();
    scan_installed_manifests(paths)
        .into_iter()
        .map(|m| {
            let cmds: Vec<String> = m
                .features
                .iter()
                .flat_map(|f| f.cmds.iter().cloned())
                .collect();
            let regex_cmds: Vec<String> = m
                .features
                .iter()
                .flat_map(|f| f.regex_cmds.iter().cloned())
                .collect();
            let default_feature_code = m
                .features
                .first()
                .map(|f| f.code.clone())
                .unwrap_or_else(|| "default".to_string());
            InstalledPluginSummary {
                enabled: enabled_set.contains(m.id.as_str()),
                feature_count: m.features.len().max(1),
                id: m.id,
                name: m.name,
                version: m.version,
                description: m.description,
                author: m.author,
                permissions: m.permissions,
                cmds,
                regex_cmds,
                default_feature_code,
            }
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
