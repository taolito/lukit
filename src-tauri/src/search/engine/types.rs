use regex::Regex;
use serde::{Deserialize, Serialize};

use crate::clipboard_history::ClipboardFileEntry;
use crate::plugin::manifest::{PluginFileMatchRule, PluginOverMatchRule};
use crate::search::pinyin_util::{preprocess_text, PreprocessedText};

pub const CUSTOM_APP_ID_PREFIX: &str = "custom:app:";

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchableTarget {
    pub id: String,
    pub title: String,
    pub subtitle: String,
    pub category: ItemCategory,
    pub icon: String,
}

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
    pub plugins_first: bool,
    pub regex_match: bool,
}

impl Default for SearchOptions {
    fn default() -> Self {
        Self {
            pinyin: true,
            frecency: true,
            apps_first: true,
            plugins_first: false,
            regex_match: true,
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
    #[serde(default)]
    pub regex_patterns: Vec<String>,
    #[serde(default)]
    pub over_rules: Vec<PluginOverMatchRule>,
    #[serde(default)]
    pub file_rules: Vec<PluginFileMatchRule>,
    #[serde(default)]
    pub accept_image: bool,
    pub frecency: u32,
    #[serde(default)]
    pub exec: Option<String>,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub working_dir: Option<String>,
}

/// 搜索框当前附带的非文本附件上下文（供插件文件/图片规则匹配）
#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum SearchAttachmentContext {
    Image,
    Files {
        files: Vec<ClipboardFileEntry>,
    },
}

/// 搜索候选行内即时预览（免打开插件 UI，回车即复制并隐藏，契合“用完即走”零点击体验）
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InlinePreview {
    pub text: String,
    pub copy_value: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub badge: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub action: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub plugin_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub feature_code: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub params: Option<serde_json::Value>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchResult {
    pub item: SearchItem,
    pub score: u32,
    pub matched_indices: Vec<u32>,
    pub matched_by_regex: bool,
    pub matched_by_over: bool,
    pub matched_by_attachment: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub inline_preview: Option<InlinePreview>,
}

/// 校验文件列表是否满足单条插件文件匹配规则
pub fn matches_single_file_rule(
    rule: &PluginFileMatchRule,
    files: &[ClipboardFileEntry],
) -> bool {
    let min_len = rule.min_length.unwrap_or(1).max(1);
    if files.len() < min_len {
        return false;
    }
    if let Some(max_len) = rule.max_length {
        if files.len() > max_len {
            return false;
        }
    }

    let eff_type = rule
        .file_type
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_ascii_lowercase)
        .unwrap_or_else(|| {
            if rule.extensions.is_empty() {
                "any".to_string()
            } else {
                "file".to_string()
            }
        });

    let norm_exts: Vec<String> = rule
        .extensions
        .iter()
        .map(|e| e.trim().trim_start_matches('.').to_ascii_lowercase())
        .filter(|e| !e.is_empty())
        .collect();

    let compiled_re = match rule.regex.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(pat) => match Regex::new(pat) {
            Ok(re) => Some(re),
            Err(_) => return false,
        },
        None => None,
    };

    files.iter().all(|f| {
        let type_ok = match eff_type.as_str() {
            "file" => !f.is_dir,
            "directory" | "dir" | "folder" => f.is_dir,
            _ => true,
        };
        if !type_ok {
            return false;
        }
        if !norm_exts.is_empty() {
            let f_ext = f.ext.trim().trim_start_matches('.').to_ascii_lowercase();
            if f_ext.is_empty() || !norm_exts.iter().any(|e| e == &f_ext) {
                return false;
            }
        }
        if let Some(ref re) = compiled_re {
            if !re.is_match(&f.name) && !re.is_match(&f.path) {
                return false;
            }
        }
        true
    })
}

pub fn item_matches_attachment(item: &SearchItem, ctx: &SearchAttachmentContext) -> bool {
    if item.category != ItemCategory::Plugin {
        return false;
    }
    match ctx {
        SearchAttachmentContext::Image => item.accept_image,
        SearchAttachmentContext::Files { files } => {
            !files.is_empty() && item.file_rules.iter().any(|r| matches_single_file_rule(r, files))
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct SearchRuntimeCache {
    pub initialized: bool,
    pub title_lower: String,
    pub title_orig_chars: Vec<char>,
    pub title_lower_chars: Vec<char>,
    pub aliases_lower: Vec<String>,
    pub subtitle_lower: String,
}

impl SearchRuntimeCache {
    fn build(item: &SearchItem) -> Self {
        let title_orig_chars: Vec<char> = item.title.chars().collect();
        let title_lower_chars: Vec<char> = title_orig_chars
            .iter()
            .map(|c| c.to_ascii_lowercase())
            .collect();
        Self {
            initialized: true,
            title_lower: item.title.to_lowercase(),
            title_orig_chars,
            title_lower_chars,
            aliases_lower: item.aliases.iter().map(|a| a.to_lowercase()).collect(),
            subtitle_lower: item.subtitle.to_lowercase(),
        }
    }
}

/// 预编译后的插件 over 兜底匹配规则（避免每次按键重复编译正则）
#[derive(Debug, Clone)]
pub struct CompiledOverRule {
    pub min_length: usize,
    pub max_length: Option<usize>,
    pub exclude_regexes: Vec<Regex>,
    pub include_regexes: Vec<Regex>,
}

impl CompiledOverRule {
    pub fn matches(&self, text: &str, char_len: usize) -> bool {
        if char_len < self.min_length {
            return false;
        }
        if let Some(max_len) = self.max_length {
            if char_len > max_len {
                return false;
            }
        }
        if self.exclude_regexes.iter().any(|re| re.is_match(text)) {
            return false;
        }
        if !self.include_regexes.is_empty()
            && !self.include_regexes.iter().any(|re| re.is_match(text))
        {
            return false;
        }
        true
    }
}

fn compile_over_rules(rules: &[PluginOverMatchRule]) -> Vec<CompiledOverRule> {
    rules
        .iter()
        .map(|r| CompiledOverRule {
            min_length: r.min_length.unwrap_or(1).max(1),
            max_length: r.max_length,
            exclude_regexes: compile_regexes(&r.exclude),
            include_regexes: compile_regexes(&r.include),
        })
        .collect()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IndexedItem {
    pub item: SearchItem,
    pub title_meta: PreprocessedText,
    pub aliases_joined: String,
    pub aliases_meta: PreprocessedText,
    #[serde(skip)]
    pub compiled_regexes: Vec<Regex>,
    #[serde(skip)]
    pub compiled_over_rules: Vec<CompiledOverRule>,
    #[serde(skip)]
    pub runtime: SearchRuntimeCache,
}

fn compile_regexes(patterns: &[String]) -> Vec<Regex> {
    patterns
        .iter()
        .filter_map(|pat| Regex::new(pat).ok())
        .collect()
}

impl IndexedItem {
    pub fn from_item(item: SearchItem) -> Self {
        let title_meta = preprocess_text(&item.title);
        let aliases_joined = item.aliases.join(" ");
        let aliases_meta = preprocess_text(&aliases_joined);
        let compiled_regexes = compile_regexes(&item.regex_patterns);
        let compiled_over_rules = compile_over_rules(&item.over_rules);
        let runtime = SearchRuntimeCache::build(&item);
        Self {
            item,
            title_meta,
            aliases_joined,
            aliases_meta,
            compiled_regexes,
            compiled_over_rules,
            runtime,
        }
    }

    pub fn matches_any_over_rule(&self, text: &str, char_len: usize) -> bool {
        self.compiled_over_rules
            .iter()
            .any(|rule| rule.matches(text, char_len))
    }

    pub fn ensure_compiled(&mut self) {
        if self.compiled_regexes.is_empty() && !self.item.regex_patterns.is_empty() {
            self.compiled_regexes = compile_regexes(&self.item.regex_patterns);
        }
        if self.compiled_over_rules.is_empty() && !self.item.over_rules.is_empty() {
            self.compiled_over_rules = compile_over_rules(&self.item.over_rules);
        }
        if !self.runtime.initialized {
            self.runtime = SearchRuntimeCache::build(&self.item);
        }
    }
}
