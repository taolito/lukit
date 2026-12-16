use nucleo_matcher::pattern::{CaseMatching, Normalization, Pattern};
use nucleo_matcher::{Config, Matcher, Utf32Str};
use serde::{Deserialize, Serialize};

use super::pinyin_util::{preprocess_text, PreprocessedText};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ItemCategory {
    App,
    Plugin,
    Command,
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
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchResult {
    pub item: SearchItem,
    pub score: u32,
    pub matched_indices: Vec<u32>,
}

struct IndexedItem {
    item: SearchItem,
    title_meta: PreprocessedText,
    aliases_joined: String,
    aliases_meta: PreprocessedText,
}

pub struct SearchEngine {
    items: Vec<IndexedItem>,
    matcher: Matcher,
    utf32_buf: Vec<char>,
}

impl SearchEngine {
    pub fn new(initial_items: Vec<SearchItem>) -> Self {
        let mut engine = Self {
            items: Vec::with_capacity(initial_items.len()),
            matcher: Matcher::new(Config::DEFAULT),
            utf32_buf: Vec::with_capacity(256),
        };
        engine.replace_items(initial_items);
        engine
    }

    pub fn replace_items(&mut self, items: Vec<SearchItem>) {
        self.items = items
            .into_iter()
            .map(|item| {
                let title_meta = preprocess_text(&item.title);
                let aliases_joined = item.aliases.join(" ");
                let aliases_meta = preprocess_text(&aliases_joined);
                IndexedItem {
                    item,
                    title_meta,
                    aliases_joined,
                    aliases_meta,
                }
            })
            .collect();
    }

    pub fn search(&mut self, query: &str, limit: usize) -> Vec<SearchResult> {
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
                b.score
                    .cmp(&a.score)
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

            if let Some(s) = Self::score_field(matcher, utf32_buf, &pattern, &idx.title_meta.initials) {
                let weighted = (s as f32 * 0.94) as u32;
                if weighted > best_score {
                    best_score = weighted;
                    best_indices.clear();
                }
            }

            if !idx.title_meta.acronym.is_empty() {
                if let Some(s) = Self::score_field(matcher, utf32_buf, &pattern, &idx.title_meta.acronym) {
                    let weighted = (s as f32 * 0.92) as u32;
                    if weighted > best_score {
                        best_score = weighted;
                        best_indices.clear();
                    }
                }
            }

            if let Some(s) = Self::score_field(matcher, utf32_buf, &pattern, &idx.title_meta.full_pinyin) {
                let weighted = (s as f32 * 0.88) as u32;
                if weighted > best_score {
                    best_score = weighted;
                    best_indices.clear();
                }
            }

            if !idx.aliases_joined.is_empty() {
                if let Some(s) = Self::score_field(matcher, utf32_buf, &pattern, &idx.aliases_joined) {
                    let weighted = (s as f32 * 0.84) as u32;
                    if weighted > best_score {
                        best_score = weighted;
                        best_indices.clear();
                    }
                }
                if let Some(s) = Self::score_field(matcher, utf32_buf, &pattern, &idx.aliases_meta.initials) {
                    let weighted = (s as f32 * 0.82) as u32;
                    if weighted > best_score {
                        best_score = weighted;
                        best_indices.clear();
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
                let frecency_bonus = idx.item.frecency.min(100) * 2;
                results.push(SearchResult {
                    item: idx.item.clone(),
                    score: best_score.saturating_add(frecency_bonus),
                    matched_indices: best_indices,
                });
            }
        }

        results.sort_by(|a, b| {
            b.score
                .cmp(&a.score)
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

    pub fn record_usage(&mut self, id: &str) -> Option<&SearchItem> {
        let entry = self.items.iter_mut().find(|i| i.item.id == id)?;
        entry.item.frecency = entry.item.frecency.saturating_add(10);
        Some(&entry.item)
    }
}

pub fn seed_items() -> Vec<SearchItem> {
    vec![
        SearchItem {
            id: "app:vscode".into(),
            title: "Visual Studio Code".into(),
            subtitle: "代码编辑器 · 支持 vsc / vscode 检索".into(),
            category: ItemCategory::App,
            icon: "code".into(),
            aliases: vec!["vscode".into(), "代码".into(), "编辑器".into()],
            frecency: 90,
        },
        SearchItem {
            id: "app:wechat".into(),
            title: "微信".into(),
            subtitle: "即时通讯 · 支持 wx / weixin / wechat 检索".into(),
            category: ItemCategory::App,
            icon: "message".into(),
            aliases: vec!["WeChat".into(), "聊天".into()],
            frecency: 85,
        },
        SearchItem {
            id: "app:terminal".into(),
            title: "终端 Terminal".into(),
            subtitle: "命令行工具 · 支持 zd / term / shell 检索".into(),
            category: ItemCategory::App,
            icon: "terminal".into(),
            aliases: vec!["shell".into(), "iterm".into(), "powershell".into()],
            frecency: 80,
        },
        SearchItem {
            id: "app:netease-music".into(),
            title: "网易云音乐".into(),
            subtitle: "桌面音乐播放器 · 支持 wyy / wangyiyun 检索".into(),
            category: ItemCategory::App,
            icon: "music".into(),
            aliases: vec!["music".into(), "cloudmusic".into()],
            frecency: 60,
        },
        SearchItem {
            id: "app:feishu".into(),
            title: "飞书".into(),
            subtitle: "团队协作与文档 · 支持 fs / feishu / lark 检索".into(),
            category: ItemCategory::App,
            icon: "briefcase".into(),
            aliases: vec!["Lark".into(), "办公".into()],
            frecency: 72,
        },
        SearchItem {
            id: "plugin:json-formatter".into(),
            title: "JSON 格式化工具".into(),
            subtitle: "内置示例插件 · 格式化、压缩与校验 JSON".into(),
            category: ItemCategory::Plugin,
            icon: "braces".into(),
            aliases: vec!["json".into(), "format".into(), "格式化".into()],
            frecency: 68,
        },
        SearchItem {
            id: "cmd:plugin-store".into(),
            title: "插件商店与源管理".into(),
            subtitle: "Lukit 系统命令 · 管理 ~/.lukit/stores.json".into(),
            category: ItemCategory::Command,
            icon: "store".into(),
            aliases: vec!["store".into(), "plugins".into(), "商店".into()],
            frecency: 55,
        },
        SearchItem {
            id: "cmd:settings".into(),
            title: "Lukit 偏好设置".into(),
            subtitle: "快捷键、外观主题与本地数据目录配置".into(),
            category: ItemCategory::Command,
            icon: "settings".into(),
            aliases: vec!["config".into(), "preferences".into(), "设置".into()],
            frecency: 50,
        },
    ]
}
