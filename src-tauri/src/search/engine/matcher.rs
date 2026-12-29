use std::collections::{HashMap, HashSet};

use nucleo_matcher::pattern::{CaseMatching, Normalization, Pattern};
use nucleo_matcher::{Config, Matcher, Utf32Str};
use regex::Regex;

use crate::config::{CustomAppEntry, CustomRegexRule};
use crate::scanner::ScannedApp;

use super::types::{
    item_matches_attachment, IndexedItem, ItemCategory, SearchAttachmentContext, SearchItem,
    SearchOptions, SearchResult, SearchableTarget, CUSTOM_APP_ID_PREFIX,
};

pub struct SearchEngine {
    pub(super) items: Vec<IndexedItem>,
    custom_regexes: Vec<(String, Regex)>,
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

    pub fn from_indexed(mut items: Vec<IndexedItem>) -> Self {
        for item in &mut items {
            item.ensure_compiled();
        }
        Self {
            items,
            custom_regexes: Vec::new(),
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

    /// 导出已预处理的系统扫描应用条目（不含用户手动导入的应用），用于写入二进制缓存
    pub fn export_indexed_apps(&self) -> Vec<IndexedItem> {
        self.items
            .iter()
            .filter(|i| {
                i.item.category == ItemCategory::App
                    && !i.item.id.starts_with(CUSTOM_APP_ID_PREFIX)
            })
            .cloned()
            .collect()
    }

    /// 将后台线程预处理好的系统应用条目合并进搜索引擎，保留已有 Frecency 权重、手动导入应用与命令/插件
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
            entry.ensure_compiled();
        }

        let preserved: Vec<IndexedItem> = self
            .items
            .iter()
            .filter(|i| {
                i.item.category != ItemCategory::App
                    || i.item.id.starts_with(CUSTOM_APP_ID_PREFIX)
            })
            .cloned()
            .collect();

        self.items = preserved;
        self.items.extend(scanned_indexed);
    }

    /// 构建用户手动导入的本地应用/快捷方式索引项
    pub fn build_indexed_custom_apps(entries: &[CustomAppEntry]) -> Vec<IndexedItem> {
        entries
            .iter()
            .filter(|e| !e.name.trim().is_empty() && !e.exec.trim().is_empty())
            .map(|e| {
                let id = if e.id.starts_with(CUSTOM_APP_ID_PREFIX) {
                    e.id.clone()
                } else {
                    format!("{CUSTOM_APP_ID_PREFIX}{}", e.id.trim())
                };
                let mut aliases: Vec<String> = e
                    .aliases
                    .iter()
                    .map(|a| a.trim().to_string())
                    .filter(|a| !a.is_empty())
                    .collect();
                if let Some(stem) = std::path::Path::new(e.exec.trim())
                    .file_stem()
                    .and_then(|s| s.to_str())
                {
                    if !stem.is_empty()
                        && !stem.eq_ignore_ascii_case(e.name.trim())
                        && !aliases.iter().any(|a| a.eq_ignore_ascii_case(stem))
                    {
                        aliases.push(stem.to_string());
                    }
                }
                let subtitle = if !e.description.trim().is_empty() {
                    e.description.trim().to_string()
                } else {
                    format!("本地导入 · {}", e.exec.trim())
                };
                let item = SearchItem {
                    id,
                    title: e.name.trim().to_string(),
                    subtitle,
                    category: ItemCategory::App,
                    icon: e.exec.trim().to_string(),
                    aliases,
                    regex_patterns: Vec::new(),
                    over_rules: Vec::new(),
                    file_rules: Vec::new(),
                    accept_image: false,
                    frecency: 12,
                    exec: Some(e.exec.trim().to_string()),
                    args: e.args.clone(),
                    working_dir: e
                        .working_dir
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string),
                };
                IndexedItem::from_item(item)
            })
            .collect()
    }

    /// 热更新用户手动导入的本地应用/快捷方式（保留 Frecency 权重）
    pub fn merge_custom_apps(&mut self, entries: &[CustomAppEntry]) {
        let frecency_map: HashMap<String, u32> = self
            .items
            .iter()
            .filter(|i| i.item.id.starts_with(CUSTOM_APP_ID_PREFIX))
            .map(|i| (i.item.id.clone(), i.item.frecency))
            .collect();

        let mut custom_indexed = Self::build_indexed_custom_apps(entries);
        for entry in &mut custom_indexed {
            if let Some(&prev) = frecency_map.get(&entry.item.id) {
                entry.item.frecency = prev;
            }
            entry.ensure_compiled();
        }

        self.items
            .retain(|i| !i.item.id.starts_with(CUSTOM_APP_ID_PREFIX));
        self.items.extend(custom_indexed);
    }

    /// 热更新用户为应用/插件添加的自定义匹配正则规则
    pub fn set_custom_regex_rules(&mut self, rules: &[CustomRegexRule]) {
        self.custom_regexes = rules
            .iter()
            .filter(|r| r.enabled && !r.target_id.trim().is_empty() && !r.pattern.trim().is_empty())
            .filter_map(|r| {
                Regex::new(r.pattern.trim())
                    .ok()
                    .map(|re| (r.target_id.trim().to_string(), re))
            })
            .collect();
    }

    /// 列出所有可绑定自定义正则的应用与插件条目
    pub fn list_searchable_targets(&self) -> Vec<SearchableTarget> {
        let mut out: Vec<SearchableTarget> = self
            .items
            .iter()
            .filter(|i| matches!(i.item.category, ItemCategory::App | ItemCategory::Plugin))
            .map(|i| SearchableTarget {
                id: i.item.id.clone(),
                title: i.item.title.clone(),
                subtitle: i.item.subtitle.clone(),
                category: i.item.category.clone(),
                icon: i.item.icon.clone(),
            })
            .collect();
        out.sort_by(|a, b| {
            let a_is_plugin = a.category == ItemCategory::Plugin;
            let b_is_plugin = b.category == ItemCategory::Plugin;
            b_is_plugin
                .cmp(&a_is_plugin)
                .then_with(|| a.title.to_lowercase().cmp(&b.title.to_lowercase()))
        });
        out
    }

    /// 热更新已启用插件的触发词与正则索引（安装/卸载/启用/禁用后无需重启）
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
            entry.ensure_compiled();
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
                    regex_patterns: Vec::new(),
                    over_rules: Vec::new(),
                    file_rules: Vec::new(),
                    accept_image: false,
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
                        matched_by_regex: false,
                        matched_by_over: false,
                        matched_by_attachment: false,
                        inline_preview: None,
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
                    matched_by_regex: false,
                    matched_by_over: false,
                    matched_by_attachment: false,
                    inline_preview: None,
                });
            }
        }

        results
    }

    #[allow(dead_code)]
    pub fn search(&mut self, query: &str, limit: usize) -> Vec<SearchResult> {
        self.search_with_options(query, limit, &SearchOptions::default())
    }

    /// 支持文件/图片附件上下文的搜索：自动命中声明了对应 fileCmds/imageCmd 的插件，同时允许用户继续输入关键词筛选
    pub fn search_with_attachment(
        &mut self,
        query: &str,
        limit: usize,
        opts: &SearchOptions,
        attachment: Option<&SearchAttachmentContext>,
    ) -> Vec<SearchResult> {
        let Some(att_ctx) = attachment else {
            return self.search_with_options(query, limit, opts);
        };

        let trimmed = query.trim();
        if trimmed.is_empty() {
            let mut matched: Vec<SearchResult> = self
                .items
                .iter()
                .filter(|idx| item_matches_attachment(&idx.item, att_ctx))
                .map(|idx| SearchResult {
                    item: idx.item.clone(),
                    score: 10_000 + idx.item.frecency,
                    matched_indices: Vec::new(),
                    matched_by_regex: false,
                    matched_by_over: false,
                    matched_by_attachment: true,
                    inline_preview: None,
                })
                .collect();
            matched.sort_by(|a, b| {
                b.score
                    .cmp(&a.score)
                    .then_with(|| a.item.title.cmp(&b.item.title))
            });
            matched.truncate(limit);
            return matched;
        }

        let mut results = self.search_with_options(trimmed, limit.saturating_mul(2).max(24), opts);
        for res in &mut results {
            if item_matches_attachment(&res.item, att_ctx) {
                res.matched_by_attachment = true;
                res.score = res.score.saturating_add(5_000);
            }
        }
        results.sort_by(|a, b| {
            b.matched_by_attachment
                .cmp(&a.matched_by_attachment)
                .then_with(|| b.score.cmp(&a.score))
                .then_with(|| a.item.title.cmp(&b.item.title))
        });
        results.truncate(limit);
        results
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
                    matched_by_regex: false,
                    matched_by_over: false,
                    matched_by_attachment: false,
                    inline_preview: None,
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
        let q_lower = trimmed.to_lowercase();
        let q_char_vec: Vec<char> = q_lower.chars().collect();
        let q_chars = q_char_vec.len();

        struct RankedResult {
            tier: u8,
            res: SearchResult,
        }

        let mut ranked: Vec<RankedResult> = Vec::new();
        let mut indices_buf = Vec::new();
        let matcher = &mut self.matcher;
        let utf32_buf = &mut self.utf32_buf;
        let custom_regexes = &self.custom_regexes;

        for idx in &self.items {
            let mut best_tier: u8 = 0;
            let mut best_score: u32 = 0;
            let mut best_indices: Vec<u32> = Vec::new();
            let mut matched_by_regex = false;
            let mut matched_by_over = false;

            let consider = |best_tier: &mut u8,
                            best_score: &mut u32,
                            best_indices: &mut Vec<u32>,
                            tier: u8,
                            score: u32,
                            indices: Option<&[u32]>| {
                if tier > *best_tier || (tier == *best_tier && score > *best_score) {
                    *best_tier = tier;
                    *best_score = score;
                    if let Some(idcs) = indices {
                        best_indices.clear();
                        best_indices.extend_from_slice(idcs);
                    } else {
                        best_indices.clear();
                    }
                }
            };

            // 1. 插件内置正则 & 用户自定义应用/插件正则匹配
            let matched_custom = custom_regexes.iter().any(|(target_id, re)| {
                let id_match = idx.item.id == *target_id
                    || (target_id.starts_with("plugin:")
                        && idx.item.id.starts_with(target_id.as_str())
                        && idx.item.id.as_bytes().get(target_id.len()) == Some(&b':'));
                id_match && re.is_match(trimmed)
            });
            if opts.regex_match
                && (idx.compiled_regexes.iter().any(|re| re.is_match(trimmed)) || matched_custom)
            {
                matched_by_regex = true;
                consider(&mut best_tier, &mut best_score, &mut best_indices, 7, 1200, None);
            }

            // 超长粘贴文本（如大段 JSON/文章）跳过无意义的标题模糊扫描，仅执行正则与 over 兜底匹配
            if q_chars > 120 {
                if best_tier == 0 && idx.matches_any_over_rule(trimmed, q_chars) {
                    matched_by_over = true;
                    consider(&mut best_tier, &mut best_score, &mut best_indices, 1, 10, None);
                }
                if best_tier > 0 && best_score > 0 {
                    let frecency_bonus = if opts.frecency {
                        damped_frecency_bonus(idx.item.frecency, best_tier)
                    } else {
                        0
                    };
                    ranked.push(RankedResult {
                        tier: best_tier,
                        res: SearchResult {
                            item: idx.item.clone(),
                            score: best_score.saturating_add(frecency_bonus),
                            matched_indices: best_indices,
                            matched_by_regex,
                            matched_by_over,
                            matched_by_attachment: false,
                            inline_preview: None,
                        },
                    });
                }
                continue;
            }

            // 2. 标题分层匹配（直接复用预计算小写与字符切片，零重复堆分配）
            let title_lower = &idx.runtime.title_lower;
            indices_buf.clear();
            let title_haystack = Utf32Str::new(&idx.item.title, utf32_buf);
            let title_fuzzy = pattern.indices(title_haystack, matcher, &mut indices_buf);
            if title_fuzzy.is_some() {
                indices_buf.sort_unstable();
                indices_buf.dedup();
            }

            if title_lower == &q_lower {
                let base = title_fuzzy.unwrap_or(200).saturating_add(300);
                consider(
                    &mut best_tier,
                    &mut best_score,
                    &mut best_indices,
                    6,
                    base,
                    Some(&indices_buf),
                );
            } else if title_lower.starts_with(&q_lower) {
                let base = title_fuzzy.unwrap_or(160).saturating_add(160);
                consider(
                    &mut best_tier,
                    &mut best_score,
                    &mut best_indices,
                    6,
                    base,
                    Some(&indices_buf),
                );
            } else if let Some(whole_word) = find_word_boundary_match_chars(
                &idx.runtime.title_orig_chars,
                &idx.runtime.title_lower_chars,
                &q_char_vec,
            ) {
                let bonus = if whole_word { 140 } else { 80 };
                let base = title_fuzzy.unwrap_or(120).saturating_add(bonus);
                consider(
                    &mut best_tier,
                    &mut best_score,
                    &mut best_indices,
                    5,
                    base,
                    Some(&indices_buf),
                );
            } else if title_lower.contains(&q_lower) {
                let base = title_fuzzy.unwrap_or(100).saturating_add(40);
                consider(
                    &mut best_tier,
                    &mut best_score,
                    &mut best_indices,
                    4,
                    base,
                    Some(&indices_buf),
                );
            } else if let Some(s) = title_fuzzy {
                consider(
                    &mut best_tier,
                    &mut best_score,
                    &mut best_indices,
                    2,
                    s,
                    Some(&indices_buf),
                );
            }

            // 3. 英文首字母缩写（如 vsc -> Visual Studio Code）
            if !idx.title_meta.acronym.is_empty() {
                if idx.title_meta.acronym == q_lower {
                    consider(&mut best_tier, &mut best_score, &mut best_indices, 5, 220, None);
                } else if idx.title_meta.acronym.starts_with(&q_lower) {
                    consider(&mut best_tier, &mut best_score, &mut best_indices, 4, 170, None);
                } else if let Some(s) =
                    Self::score_field(matcher, utf32_buf, &pattern, &idx.title_meta.acronym)
                {
                    consider(
                        &mut best_tier,
                        &mut best_score,
                        &mut best_indices,
                        2,
                        (s as f32 * 0.90) as u32,
                        None,
                    );
                }
            }

            // 4. 中文拼音首字母与全拼（如 wx / weixin -> 微信）
            // 输入长度 >= 3 时仅做精确/前缀/连续子串匹配，避免长标题全拼产生跨词离散字母误命中（如 json 误命中“高级安全 Windows Defender 防火墙”）
            if opts.pinyin {
                if !idx.title_meta.initials.is_empty() {
                    if idx.title_meta.initials == q_lower {
                        consider(&mut best_tier, &mut best_score, &mut best_indices, 5, 230, None);
                    } else if idx.title_meta.initials.starts_with(&q_lower) {
                        consider(&mut best_tier, &mut best_score, &mut best_indices, 4, 180, None);
                    } else if idx.title_meta.initials.contains(&q_lower) {
                        consider(&mut best_tier, &mut best_score, &mut best_indices, 3, 130, None);
                    } else if q_chars <= 2 {
                        if let Some(s) =
                            Self::score_field(matcher, utf32_buf, &pattern, &idx.title_meta.initials)
                        {
                            consider(
                                &mut best_tier,
                                &mut best_score,
                                &mut best_indices,
                                2,
                                (s as f32 * 0.88) as u32,
                                None,
                            );
                        }
                    }
                }

                if !idx.title_meta.full_pinyin.is_empty() {
                    if idx.title_meta.full_pinyin == q_lower {
                        consider(&mut best_tier, &mut best_score, &mut best_indices, 5, 210, None);
                    } else if idx.title_meta.full_pinyin.starts_with(&q_lower) {
                        consider(&mut best_tier, &mut best_score, &mut best_indices, 4, 165, None);
                    } else if idx.title_meta.full_pinyin.contains(&q_lower) {
                        consider(&mut best_tier, &mut best_score, &mut best_indices, 3, 120, None);
                    } else if q_chars <= 2 {
                        if let Some(s) = Self::score_field(
                            matcher,
                            utf32_buf,
                            &pattern,
                            &idx.title_meta.full_pinyin,
                        ) {
                            consider(
                                &mut best_tier,
                                &mut best_score,
                                &mut best_indices,
                                2,
                                (s as f32 * 0.82) as u32,
                                None,
                            );
                        }
                    }
                }
            }

            // 5. 别名匹配：逐条检查精确/前缀/词边界/连续子串；输入长度 >= 3 时过滤跨词离散子序列误命中（如 WindowsTerminal 误命中 idea）
            if !idx.item.aliases.is_empty() {
                for (ai, alias) in idx.item.aliases.iter().enumerate() {
                    let alias_lower = idx
                        .runtime
                        .aliases_lower
                        .get(ai)
                        .map(String::as_str)
                        .unwrap_or("");
                    if alias_lower.is_empty() {
                        continue;
                    }
                    if alias_lower == q_lower {
                        consider(&mut best_tier, &mut best_score, &mut best_indices, 4, 240, None);
                    } else if alias_lower.starts_with(&q_lower) {
                        consider(&mut best_tier, &mut best_score, &mut best_indices, 4, 185, None);
                    } else if let Some(whole_word) = find_word_boundary_match(alias, &q_lower) {
                        let score = if whole_word { 170 } else { 145 };
                        consider(&mut best_tier, &mut best_score, &mut best_indices, 4, score, None);
                    } else if alias_lower.contains(&q_lower) {
                        consider(&mut best_tier, &mut best_score, &mut best_indices, 3, 115, None);
                    } else if q_chars <= 2 {
                        if let Some(s) = Self::score_field(matcher, utf32_buf, &pattern, alias) {
                            consider(
                                &mut best_tier,
                                &mut best_score,
                                &mut best_indices,
                                1,
                                (s as f32 * 0.75) as u32,
                                None,
                            );
                        }
                    }
                }

                if opts.pinyin && !idx.aliases_meta.initials.is_empty() {
                    if idx.aliases_meta.initials.starts_with(&q_lower) {
                        consider(&mut best_tier, &mut best_score, &mut best_indices, 3, 125, None);
                    } else if q_chars <= 2 {
                        if let Some(s) = Self::score_field(
                            matcher,
                            utf32_buf,
                            &pattern,
                            &idx.aliases_meta.initials,
                        ) {
                            consider(
                                &mut best_tier,
                                &mut best_score,
                                &mut best_indices,
                                1,
                                (s as f32 * 0.70) as u32,
                                None,
                            );
                        }
                    }
                }
            }

            // 6. 副标题仅接受连续子串匹配（避免长描述产生大量离散字母误命中），固定落在最低 Tier 1；
            // 插件条目的副标题仅用于展示归属插件名与版本号（如 "计算器 · v1.0.0"），不参与匹配，
            // 确保子入口（如 "求和"）严格遵循自身匹配规则而不因副标题包含主插件名被误命中。
            if idx.item.category != ItemCategory::Plugin && !idx.runtime.subtitle_lower.is_empty() {
                if idx.runtime.subtitle_lower.contains(&q_lower) {
                    let s = Self::score_field(matcher, utf32_buf, &pattern, &idx.item.subtitle)
                        .unwrap_or(60);
                    consider(
                        &mut best_tier,
                        &mut best_score,
                        &mut best_indices,
                        1,
                        (s as f32 * 0.65) as u32,
                        None,
                    );
                }
            }

            // 7. 低优先级兜底任意文本匹配（over）：仅当该条目未通过正则/标题/拼音/别名/副标题命中时触发
            if best_tier == 0 && idx.matches_any_over_rule(trimmed, q_chars) {
                matched_by_over = true;
                consider(&mut best_tier, &mut best_score, &mut best_indices, 1, 10, None);
            }

            if best_tier > 0 && best_score > 0 {
                let frecency_bonus = if opts.frecency {
                    damped_frecency_bonus(idx.item.frecency, best_tier)
                } else {
                    0
                };
                ranked.push(RankedResult {
                    tier: best_tier,
                    res: SearchResult {
                        item: idx.item.clone(),
                        score: best_score.saturating_add(frecency_bonus),
                        matched_indices: best_indices,
                        matched_by_regex,
                        matched_by_over,
                        matched_by_attachment: false,
                        inline_preview: None,
                    },
                });
            }
        }

        // 排序规则：正则精确命中 > 普通命中（非 over 兜底）> 插件优先（剪贴板附件场景）> 匹配质量分层 (tier) > 本地应用优先（同档内优先）> 综合分（含对数阻尼常用度）> 标题更短者优先
        ranked.sort_by(|a, b| {
            b.res
                .matched_by_regex
                .cmp(&a.res.matched_by_regex)
                .then_with(|| a.res.matched_by_over.cmp(&b.res.matched_by_over))
                .then_with(|| {
                    if opts.plugins_first {
                        let a_plugin = a.res.item.category == ItemCategory::Plugin;
                        let b_plugin = b.res.item.category == ItemCategory::Plugin;
                        b_plugin.cmp(&a_plugin)
                    } else {
                        std::cmp::Ordering::Equal
                    }
                })
                .then_with(|| b.tier.cmp(&a.tier))
                .then_with(|| {
                    if !opts.plugins_first && opts.apps_first {
                        let a_app = a.res.item.category == ItemCategory::App;
                        let b_app = b.res.item.category == ItemCategory::App;
                        b_app.cmp(&a_app)
                    } else {
                        std::cmp::Ordering::Equal
                    }
                })
                .then_with(|| b.res.score.cmp(&a.res.score))
                .then_with(|| a.res.item.title.chars().count().cmp(&b.res.item.title.chars().count()))
                .then_with(|| a.res.item.title.cmp(&b.res.item.title))
        });
        ranked.truncate(limit);
        ranked.into_iter().map(|r| r.res).collect()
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

/// 检查 `q_lower` 是否在 `text` 中以词边界（空格/标点后、驼峰大写处或 CJK/ASCII 边界）作为连续子串出现；
/// 返回 `Some(true)` 表示同时是完整词边界，`Some(false)` 表示词首前缀匹配，`None` 表示未在词边界连续命中。
fn find_word_boundary_match(text: &str, q_lower: &str) -> Option<bool> {
    if q_lower.is_empty() || text.is_empty() {
        return None;
    }
    let orig_chars: Vec<char> = text.chars().collect();
    let lower_chars: Vec<char> = orig_chars
        .iter()
        .map(|c| c.to_ascii_lowercase())
        .collect();
    let q_chars: Vec<char> = q_lower.chars().collect();
    find_word_boundary_match_chars(&orig_chars, &lower_chars, &q_chars)
}

fn find_word_boundary_match_chars(
    orig_chars: &[char],
    lower_chars: &[char],
    q_chars: &[char],
) -> Option<bool> {
    if q_chars.is_empty() || q_chars.len() > lower_chars.len() {
        return None;
    }

    let mut best: Option<bool> = None;
    for i in 0..=(lower_chars.len() - q_chars.len()) {
        if lower_chars[i..i + q_chars.len()] != q_chars[..] {
            continue;
        }
        let is_start_boundary = if i == 0 {
            true
        } else {
            let prev = orig_chars[i - 1];
            let curr = orig_chars[i];
            !prev.is_alphanumeric()
                || (prev.is_ascii_lowercase() && curr.is_ascii_uppercase())
                || (!prev.is_ascii() && curr.is_ascii_alphanumeric())
        };
        if !is_start_boundary {
            continue;
        }
        let end_idx = i + q_chars.len();
        let is_end_boundary = if end_idx == orig_chars.len() {
            true
        } else {
            let last = orig_chars[end_idx - 1];
            let next = orig_chars[end_idx];
            !next.is_alphanumeric()
                || (last.is_ascii_lowercase() && next.is_ascii_uppercase())
                || (last.is_ascii_alphanumeric() && !next.is_ascii())
        };
        if is_end_boundary {
            return Some(true);
        }
        best = Some(false);
    }
    best
}

/// 对数阻尼 Frecency 加分：同 Tier 内优先常用项，但绝不跨 Tier 压制标题精确/词边界命中
fn damped_frecency_bonus(frecency: u32, tier: u8) -> u32 {
    if frecency == 0 || tier <= 1 {
        return 0;
    }
    let raw = ((frecency as f64 + 1.0).ln() * 10.0).round() as u32;
    let capped = raw.min(65);
    if tier >= 4 {
        capped
    } else {
        capped / 2
    }
}
