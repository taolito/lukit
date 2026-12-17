use std::collections::{HashMap, HashSet};

use nucleo_matcher::pattern::{CaseMatching, Normalization, Pattern};
use nucleo_matcher::{Config, Matcher, Utf32Str};
use serde::{Deserialize, Serialize};

use super::pinyin_util::{preprocess_text, PreprocessedText};
use crate::scanner::ScannedApp;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ItemCategory {
    App,
    Plugin,
    Command,
}

#[derive(Debug, Clone, Copy)]
pub struct SearchOptions {
    pub pinyin: bool,
    pub frecency: bool,
    pub apps_first: bool,
}

impl Default for SearchOptions {
    fn default() -> Self {
        Self {
            pinyin: true,
            frecency: true,
            apps_first: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchItem {
    pub id: String,
    pub title: String,
    pub subtitle: String,
    pub category: ItemCategory,
    pub icon: String,
    pub aliases: Vec<String>,
    pub frecency: u32,
    #[serde(default)]
    pub exec: Option<String>,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub working_dir: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchResult {
    pub item: SearchItem,
    pub score: u32,
    pub matched_indices: Vec<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IndexedItem {
    pub item: SearchItem,
    pub title_meta: PreprocessedText,
    pub aliases_joined: String,
    pub aliases_meta: PreprocessedText,
}

impl IndexedItem {
    pub fn from_item(item: SearchItem) -> Self {
        let title_meta = preprocess_text(&item.title);
        let aliases_joined = item.aliases.join(" ");
        let aliases_meta = preprocess_text(&aliases_joined);
        Self {
            item,
            title_meta,
            aliases_joined,
            aliases_meta,
        }
    }
}

pub struct SearchEngine {
    items: Vec<IndexedItem>,
    matcher: Matcher,
    utf32_buf: Vec<char>,
}

impl SearchEngine {
    #[allow(dead_code)]
    pub fn new(initial_items: Vec<SearchItem>) -> Self {
        let indexed = initial_items
            .into_iter()
            .map(IndexedItem::from_item)
            .collect();
        Self::from_indexed(indexed)
    }

    pub fn from_indexed(items: Vec<IndexedItem>) -> Self {
        Self {
            items,
            matcher: Matcher::new(Config::DEFAULT),
            utf32_buf: Vec::with_capacity(256),
        }
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn app_count(&self) -> usize {
        self.items
            .iter()
            .filter(|i| i.item.category == ItemCategory::App)
            .count()
    }

    /// 导出已预处理的本地应用条目，用于写入二进制缓存
    pub fn export_indexed_apps(&self) -> Vec<IndexedItem> {
        self.items
            .iter()
            .filter(|i| i.item.category == ItemCategory::App)
            .cloned()
            .collect()
    }

    /// 将后台线程预处理好的应用条目合并进搜索引擎，保留已有 Frecency 权重与内置命令/插件
    pub fn merge_indexed_apps(&mut self, mut scanned_indexed: Vec<IndexedItem>) {
        let frecency_map: HashMap<String, u32> = self
            .items
            .iter()
            .map(|i| (i.item.id.clone(), i.item.frecency))
            .collect();

        for entry in &mut scanned_indexed {
            if let Some(&prev) = frecency_map.get(&entry.item.id) {
                entry.item.frecency = prev;
            }
        }

        let non_apps: Vec<IndexedItem> = self
            .items
            .iter()
            .filter(|i| i.item.category != ItemCategory::App)
            .cloned()
            .collect();

        self.items = non_apps;
        self.items.extend(scanned_indexed);
    }

    /// 热更新已启用插件的触发词索引（安装/卸载/启用/禁用后无需重启）
    pub fn merge_indexed_plugins(&mut self, mut plugin_items: Vec<IndexedItem>) {
        let frecency_map: HashMap<String, u32> = self
            .items
            .iter()
            .map(|i| (i.item.id.clone(), i.item.frecency))
            .collect();

        for entry in &mut plugin_items {
            if let Some(&prev) = frecency_map.get(&entry.item.id) {
                entry.item.frecency = prev;
            }
        }

        let non_plugins: Vec<IndexedItem> = self
            .items
            .iter()
            .filter(|i| i.item.category != ItemCategory::Plugin)
            .cloned()
            .collect();

        self.items = non_plugins;
        self.items.extend(plugin_items);
    }

    /// 在后台线程中将扫描结果转换为预处理索引项
    pub fn build_indexed_apps(apps: Vec<ScannedApp>) -> Vec<IndexedItem> {
        apps.into_iter()
            .map(|app| {
                let item = SearchItem {
                    id: app.id,
                    title: app.name,
                    subtitle: app.description,
                    category: ItemCategory::App,
                    icon: app.icon_path.unwrap_or_else(|| "app".to_string()),
                    aliases: app.aliases,
                    frecency: 10,
                    exec: Some(app.exec),
                    args: app.args,
                    working_dir: app.working_dir,
                };
                IndexedItem::from_item(item)
            })
            .collect()
    }

    /// 获取“最近打开”列表：优先按 recent_ids 顺序返回，不足时按常用程度补齐
    pub fn get_recent_items(&self, recent_ids: &[String], limit: usize) -> Vec<SearchResult> {
        let cap = limit.max(1);
        let mut results = Vec::with_capacity(cap);
        let mut seen = HashSet::new();

        for id in recent_ids {
            if results.len() >= cap {
                break;
            }
            if let Some(entry) = self.items.iter().find(|i| &i.item.id == id) {
                if seen.insert(entry.item.id.clone()) {
                    results.push(SearchResult {
                        item: entry.item.clone(),
                        score: entry.item.frecency,
                        matched_indices: Vec::new(),
                    });
                }
            }
        }

        if results.len() < cap {
            let mut fallback: Vec<&IndexedItem> = self
                .items
                .iter()
                .filter(|i| !seen.contains(&i.item.id) && i.item.id != "cmd:rescan-apps")
                .collect();
            fallback.sort_by(|a, b| {
                let a_is_app = a.item.category == ItemCategory::App;
                let b_is_app = b.item.category == ItemCategory::App;
                b_is_app
                    .cmp(&a_is_app)
                    .then_with(|| b.item.frecency.cmp(&a.item.frecency))
                    .then_with(|| a.item.title.cmp(&b.item.title))
            });

            for entry in fallback {
                if results.len() >= cap {
                    break;
                }
                results.push(SearchResult {
                    item: entry.item.clone(),
                    score: entry.item.frecency,
                    matched_indices: Vec::new(),
                });
            }
        }

        results
    }

    #[allow(dead_code)]
    pub fn search(&mut self, query: &str, limit: usize) -> Vec<SearchResult> {
        self.search_with_options(query, limit, &SearchOptions::default())
    }

    pub fn search_with_options(
        &mut self,
        query: &str,
        limit: usize,
        opts: &SearchOptions,
    ) -> Vec<SearchResult> {
        let trimmed = query.trim();

        if trimmed.is_empty() {
            let mut results: Vec<SearchResult> = self
                .items
                .iter()
                .map(|idx| SearchResult {
                    item: idx.item.clone(),
                    score: idx.item.frecency,
                    matched_indices: Vec::new(),
                })
                .collect();
            results.sort_by(|a, b| {
                let cat_cmp = if opts.apps_first {
                    let a_app = a.item.category == ItemCategory::App;
                    let b_app = b.item.category == ItemCategory::App;
                    b_app.cmp(&a_app)
                } else {
                    std::cmp::Ordering::Equal
                };
                cat_cmp
                    .then_with(|| b.score.cmp(&a.score))
                    .then_with(|| a.item.title.cmp(&b.item.title))
            });
            results.truncate(limit);
            return results;
        }

        let pattern = Pattern::parse(trimmed, CaseMatching::Ignore, Normalization::Smart);
        let mut results = Vec::new();
        let mut indices_buf = Vec::new();
        let matcher = &mut self.matcher;
        let utf32_buf = &mut self.utf32_buf;

        for idx in &self.items {
            let mut best_score: u32 = 0;
            let mut best_indices: Vec<u32> = Vec::new();

            indices_buf.clear();
            let title_haystack = Utf32Str::new(&idx.item.title, utf32_buf);
            if let Some(s) = pattern.indices(title_haystack, matcher, &mut indices_buf) {
                best_score = s;
                indices_buf.sort_unstable();
                indices_buf.dedup();
                best_indices.clone_from(&indices_buf);
            }

            if opts.pinyin {
                if let Some(s) =
                    Self::score_field(matcher, utf32_buf, &pattern, &idx.title_meta.initials)
                {
                    let weighted = (s as f32 * 0.94) as u32;
                    if weighted > best_score {
                        best_score = weighted;
                        best_indices.clear();
                    }
                }
            }

            if !idx.title_meta.acronym.is_empty() {
                if let Some(s) =
                    Self::score_field(matcher, utf32_buf, &pattern, &idx.title_meta.acronym)
                {
                    let weighted = (s as f32 * 0.92) as u32;
                    if weighted > best_score {
                        best_score = weighted;
                        best_indices.clear();
                    }
                }
            }

            if opts.pinyin {
                if let Some(s) =
                    Self::score_field(matcher, utf32_buf, &pattern, &idx.title_meta.full_pinyin)
                {
                    let weighted = (s as f32 * 0.88) as u32;
                    if weighted > best_score {
                        best_score = weighted;
                        best_indices.clear();
                    }
                }
            }

            if !idx.aliases_joined.is_empty() {
                if let Some(s) =
                    Self::score_field(matcher, utf32_buf, &pattern, &idx.aliases_joined)
                {
                    let weighted = (s as f32 * 0.84) as u32;
                    if weighted > best_score {
                        best_score = weighted;
                        best_indices.clear();
                    }
                }
                if opts.pinyin {
                    if let Some(s) = Self::score_field(
                        matcher,
                        utf32_buf,
                        &pattern,
                        &idx.aliases_meta.initials,
                    ) {
                        let weighted = (s as f32 * 0.82) as u32;
                        if weighted > best_score {
                            best_score = weighted;
                            best_indices.clear();
                        }
                    }
                }
            }

            if let Some(s) = Self::score_field(matcher, utf32_buf, &pattern, &idx.item.subtitle) {
                let weighted = (s as f32 * 0.68) as u32;
                if weighted > best_score {
                    best_score = weighted;
                    best_indices.clear();
                }
            }

            if best_score > 0 {
                let frecency_bonus = if opts.frecency {
                    idx.item.frecency.min(100) * 2
                } else {
                    0
                };
                results.push(SearchResult {
                    item: idx.item.clone(),
                    score: best_score.saturating_add(frecency_bonus),
                    matched_indices: best_indices,
                });
            }
        }

        // 严格排序：本地应用排在插件与系统命令之前，同类按分数与标题排序
        results.sort_by(|a, b| {
            let cat_cmp = if opts.apps_first {
                let a_app = a.item.category == ItemCategory::App;
                let b_app = b.item.category == ItemCategory::App;
                b_app.cmp(&a_app)
            } else {
                std::cmp::Ordering::Equal
            };
            cat_cmp
                .then_with(|| b.score.cmp(&a.score))
                .then_with(|| a.item.title.cmp(&b.item.title))
        });
        results.truncate(limit);
        results
    }

    fn score_field(
        matcher: &mut Matcher,
        utf32_buf: &mut Vec<char>,
        pattern: &Pattern,
        text: &str,
    ) -> Option<u32> {
        if text.is_empty() {
            return None;
        }
        let haystack = Utf32Str::new(text, utf32_buf);
        pattern.score(haystack, matcher)
    }

    pub fn record_usage(&mut self, id: &str) -> Option<SearchItem> {
        let entry = self.items.iter_mut().find(|i| i.item.id == id)?;
        entry.item.frecency = entry.item.frecency.saturating_add(10);
        Some(entry.item.clone())
    }
}

/// 内置系统命令与插件入口（始终常驻）
pub fn builtin_items() -> Vec<SearchItem> {
    vec![
        SearchItem {
            id: "cmd:settings".into(),
            title: "偏好设置".into(),
            subtitle: "外观材质、启动与检索、本地配置与快捷键".into(),
            category: ItemCategory::Command,
            icon: "settings".into(),
            aliases: vec![
                "settings".into(),
                "config".into(),
                "preferences".into(),
                "设置".into(),
                "外观".into(),
                "材质".into(),
            ],
            frecency: 50,
            exec: None,
            args: Vec::new(),
            working_dir: None,
        },
        SearchItem {
            id: "cmd:plugin-store".into(),
            title: "插件商店".into(),
            subtitle: "多源发现、SHA-256 校验安装与商店源管理".into(),
            category: ItemCategory::Command,
            icon: "store".into(),
            aliases: vec!["store".into(), "plugins".into(), "商店".into(), "扩展".into()],
            frecency: 45,
            exec: None,
            args: Vec::new(),
            working_dir: None,
        },
        SearchItem {
            id: "cmd:rescan-apps".into(),
            title: "扫描应用".into(),
            subtitle: "重新扫描本机应用列表并刷新索引缓存".into(),
            category: ItemCategory::Command,
            icon: "refresh".into(),
            aliases: vec!["rescan".into(), "refresh".into(), "扫描".into(), "刷新".into()],
            frecency: 35,
            exec: None,
            args: Vec::new(),
            working_dir: None,
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_pinyin_acronym_and_apps_first_search() {
        let mut engine = SearchEngine::new(builtin_items());
        let apps = vec![
            ScannedApp {
                id: "app:wechat".into(),
                name: "微信".into(),
                exec: "/usr/bin/wechat".into(),
                args: Vec::new(),
                working_dir: None,
                icon_path: None,
                description: "即时通讯".into(),
                aliases: vec!["WeChat".into()],
            },
            ScannedApp {
                id: "app:vscode".into(),
                name: "Visual Studio Code".into(),
                exec: "/usr/bin/code".into(),
                args: Vec::new(),
                working_dir: None,
                icon_path: None,
                description: "代码编辑器".into(),
                aliases: vec!["vscode".into()],
            },
        ];

        let indexed = SearchEngine::build_indexed_apps(apps);
        engine.merge_indexed_apps(indexed);

        // 拼音首字母匹配
        let wx = engine.search("wx", 5);
        assert_eq!(wx.first().map(|r| r.item.id.as_str()), Some("app:wechat"));

        // 中文全拼匹配
        let weixin = engine.search("weixin", 5);
        assert_eq!(
            weixin.first().map(|r| r.item.id.as_str()),
            Some("app:wechat")
        );

        // 英文缩写匹配
        let vsc = engine.search("vsc", 5);
        assert_eq!(vsc.first().map(|r| r.item.id.as_str()), Some("app:vscode"));

        // 最近打开列表按 recent_ids 顺序优先返回
        let recent = engine.get_recent_items(&["cmd:settings".into(), "app:wechat".into()], 3);
        assert_eq!(recent.len(), 3);
        assert_eq!(recent[0].item.id, "cmd:settings");
        assert_eq!(recent[1].item.id, "app:wechat");
    }
}
