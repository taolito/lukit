//! 0-WebView 插件自定义搜索行内预览引擎：
//! - Kind A（本地索引推送，`search.setInlineItems`）：持久化至 `~/.lukit/plugins/<id>/inline-index.json`，
//!   加载入内存索引后在 `search_items` 中 <1ms 同步完成拼音/模糊匹配（0 进程、0 WebView）；
//! - Kind B（无头 Sidecar 实时求值，`features[].inlineProvider.kind == "sidecar"`）：
//!   默认严格受 `regexCmds` / `cmds` 前缀门控（仅显式声明 `trigger: "over"` 才兜底），
//!   复用统一 `NdjsonProcessPool`（默认 15s 短保活防击键进程风暴，350ms 硬超时），异步增量回填。

use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock, RwLock};
use std::time::Duration;

use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::config::write_json_atomic;
use crate::error::{LukitError, LukitResult};
use crate::paths::LukitPaths;
use crate::plugin::cache::get_enabled_manifest_cached;
use crate::plugin::gateway::runtime_pool::{
    NdjsonProcessPool, NdjsonWorker, RpcFailure, WorkerSpawnSpec,
};
use crate::plugin::manifest::{PluginFeature, PluginInlineProviderSpec, PluginManifest};
use crate::search::engine::{InlinePreview, ItemCategory, SearchItem, SearchResult};
use crate::search::pinyin_util::{preprocess_text, PreprocessedText};

const MAX_INLINE_ITEMS_PER_PLUGIN: usize = 500;
const MAX_INLINE_INDEX_BYTES: usize = 512 * 1024;
const MAX_TITLE_CHARS: usize = 120;
const MAX_SUBTITLE_CHARS: usize = 160;
const MAX_COPY_VALUE_BYTES: usize = 16 * 1024;
const MAX_BADGE_CHARS: usize = 16;
const MAX_RESULTS_PER_PLUGIN: usize = 3;
const MAX_TOTAL_RESULTS: usize = 6;
const DEFAULT_SIDECAR_TIMEOUT_MS: u64 = 350;
const DEFAULT_SIDECAR_IDLE_SECS: u64 = 15;
const INLINE_INDEX_FILENAME: &str = "inline-index.json";
const JSONRPC_SHUTDOWN_LINE: &str =
    r#"{"jsonrpc":"2.0","method":"shutdown","params":{}}"#;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginInlineIndexItem {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub subtitle: String,
    #[serde(default)]
    pub keywords: Vec<String>,
    pub copy_value: String,
    #[serde(default)]
    pub badge: Option<String>,
    /// "copy"（默认）| "open-plugin" | "headless"
    #[serde(default)]
    pub action: Option<String>,
    #[serde(default)]
    pub feature_code: Option<String>,
    #[serde(default)]
    pub params: Option<Value>,
}

struct CachedInlineEntry {
    item: PluginInlineIndexItem,
    title_lower: String,
    title_prep: PreprocessedText,
    subtitle_lower: String,
    subtitle_prep: PreprocessedText,
    keywords_prep: Vec<(String, PreprocessedText)>,
}

#[derive(Debug, Clone)]
pub struct StoredInlineAction {
    pub plugin_id: String,
    pub feature_code: String,
    pub copy_value: String,
    pub params: Option<Value>,
    inserted_seq: u64,
}

static INLINE_INDEX_STORE: OnceLock<RwLock<HashMap<String, Vec<CachedInlineEntry>>>> =
    OnceLock::new();
static INLINE_ACTION_STORE: OnceLock<std::sync::Mutex<HashMap<String, StoredInlineAction>>> =
    OnceLock::new();
static INLINE_ACTION_SEQ: AtomicU64 = AtomicU64::new(1);
static INLINE_REGEX_CACHE: OnceLock<std::sync::Mutex<HashMap<String, Option<Regex>>>> =
    OnceLock::new();
const MAX_CACHED_INLINE_ACTIONS: usize = 512;
const MAX_CACHED_INLINE_REGEXES: usize = 256;
const MAX_DIRECT_COPY_ID_BYTES: usize = 128;

fn index_store() -> &'static RwLock<HashMap<String, Vec<CachedInlineEntry>>> {
    INLINE_INDEX_STORE.get_or_init(|| RwLock::new(HashMap::new()))
}

fn action_store() -> &'static std::sync::Mutex<HashMap<String, StoredInlineAction>> {
    INLINE_ACTION_STORE.get_or_init(|| std::sync::Mutex::new(HashMap::new()))
}

fn record_inline_action(
    cmd_id: &str,
    plugin_id: &str,
    feature_code: &str,
    copy_value: &str,
    params: Option<&Value>,
) {
    let seq = INLINE_ACTION_SEQ.fetch_add(1, Ordering::Relaxed);
    if let Ok(mut map) = action_store().lock() {
        if map.len() >= MAX_CACHED_INLINE_ACTIONS && !map.contains_key(cmd_id) {
            // 仅淘汰较旧的一半条目，避免清空当前正在展示的结果
            let mut seqs: Vec<u64> = map.values().map(|v| v.inserted_seq).collect();
            seqs.sort_unstable();
            if let Some(&cutoff) = seqs.get(seqs.len() / 2) {
                map.retain(|_, v| v.inserted_seq >= cutoff);
            }
        }
        map.insert(
            cmd_id.to_string(),
            StoredInlineAction {
                plugin_id: plugin_id.to_string(),
                feature_code: feature_code.to_string(),
                copy_value: copy_value.to_string(),
                params: params.filter(|v| !v.is_null()).cloned(),
                inserted_seq: seq,
            },
        );
    }
}

/// 根据行内预览命令 ID 查回完整动作上下文（含真实 featureCode、copyValue 与 params）
pub fn lookup_inline_action(cmd_id: &str) -> Option<StoredInlineAction> {
    action_store()
        .lock()
        .ok()
        .and_then(|m| m.get(cmd_id).cloned())
}

/// 根据行内预览命令 ID 查回对应的 `params`（供 `execute_item` 透传给插件页面或无头 RPC）
#[allow(dead_code)]
pub fn lookup_inline_action_params(cmd_id: &str) -> Option<Value> {
    lookup_inline_action(cmd_id).and_then(|a| a.params)
}

fn matches_cached_regex(pattern: &str, query: &str) -> bool {
    let cache = INLINE_REGEX_CACHE.get_or_init(|| std::sync::Mutex::new(HashMap::new()));
    let compiled = if let Ok(mut guard) = cache.lock() {
        if let Some(entry) = guard.get(pattern) {
            entry.clone()
        } else {
            if guard.len() >= MAX_CACHED_INLINE_REGEXES {
                guard.clear();
            }
            let re = Regex::new(pattern).ok();
            guard.insert(pattern.to_string(), re.clone());
            re
        }
    } else {
        Regex::new(pattern).ok()
    };
    compiled.map(|re| re.is_match(query)).unwrap_or(false)
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    let trimmed = s.trim();
    if trimmed.chars().count() <= max_chars {
        trimmed.to_string()
    } else {
        trimmed.chars().take(max_chars).collect()
    }
}

fn normalize_inline_action(raw: Option<&str>) -> Option<String> {
    match raw.map(str::trim).map(str::to_ascii_lowercase).as_deref() {
        Some("open-plugin") | Some("open") => Some("open-plugin".into()),
        Some("headless") => Some("headless".into()),
        Some("copy") | None | Some("") => None,
        _ => None,
    }
}

fn sanitize_inline_item(raw: PluginInlineIndexItem) -> Option<PluginInlineIndexItem> {
    let id = truncate_chars(&raw.id, 64);
    let title = truncate_chars(&raw.title, MAX_TITLE_CHARS);
    if id.is_empty() || title.is_empty() {
        return None;
    }
    if raw.copy_value.len() > MAX_COPY_VALUE_BYTES {
        return None;
    }
    let subtitle = truncate_chars(&raw.subtitle, MAX_SUBTITLE_CHARS);
    let badge = raw
        .badge
        .as_deref()
        .map(|b| truncate_chars(b, MAX_BADGE_CHARS))
        .filter(|b| !b.is_empty());
    let keywords: Vec<String> = raw
        .keywords
        .into_iter()
        .map(|k| truncate_chars(&k, 64))
        .filter(|k| !k.is_empty())
        .take(16)
        .collect();
    let action = normalize_inline_action(raw.action.as_deref());
    let feature_code = raw
        .feature_code
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    Some(PluginInlineIndexItem {
        id,
        title,
        subtitle,
        keywords,
        copy_value: raw.copy_value,
        badge,
        action,
        feature_code,
        params: raw.params,
    })
}

fn build_cached_entries(items: Vec<PluginInlineIndexItem>) -> Vec<CachedInlineEntry> {
    items
        .into_iter()
        .map(|item| {
            let title_lower = item.title.to_ascii_lowercase();
            let title_prep = preprocess_text(&item.title);
            let subtitle_lower = item.subtitle.to_ascii_lowercase();
            let subtitle_prep = preprocess_text(&item.subtitle);
            let keywords_prep = item
                .keywords
                .iter()
                .map(|k| (k.to_ascii_lowercase(), preprocess_text(k)))
                .collect();
            CachedInlineEntry {
                item,
                title_lower,
                title_prep,
                subtitle_lower,
                subtitle_prep,
                keywords_prep,
            }
        })
        .collect()
}

fn build_inline_search_result(plugin_id: &str, item: &PluginInlineIndexItem, score: u32) -> SearchResult {
    let action = item.action.as_deref().unwrap_or("copy");
    let fc = item.feature_code.as_deref().unwrap_or("default");
    let safe_fc: String = fc.chars().map(|c| if c == ':' { '_' } else { c }).collect();
    let safe_item_id: String = item
        .id
        .chars()
        .map(|c| if c == ':' { '_' } else { c })
        .collect();
    let cmd_id = match action {
        "open-plugin" => format!("cmd:inline-open:{plugin_id}:{safe_fc}:{safe_item_id}"),
        "headless" => format!("cmd:inline-headless:{plugin_id}:{safe_fc}:{safe_item_id}"),
        _ if item.copy_value.len() <= MAX_DIRECT_COPY_ID_BYTES => {
            format!("cmd:inline-copy:{}", item.copy_value)
        }
        _ => format!("cmd:inline-copy-ref:{plugin_id}:{safe_item_id}"),
    };
    if action == "open-plugin"
        || action == "headless"
        || cmd_id.starts_with("cmd:inline-copy-ref:")
    {
        record_inline_action(&cmd_id, plugin_id, fc, &item.copy_value, item.params.as_ref());
    }
    SearchResult {
        item: SearchItem {
            id: cmd_id,
            title: item.title.clone(),
            subtitle: item.subtitle.clone(),
            category: ItemCategory::Command,
            icon: "command".to_string(),
            aliases: Vec::new(),
            regex_patterns: Vec::new(),
            over_rules: Vec::new(),
            file_rules: Vec::new(),
            accept_image: false,
            frecency: 0,
            exec: None,
            args: Vec::new(),
            working_dir: None,
        },
        score,
        matched_indices: Vec::new(),
        matched_by_regex: false,
        matched_by_over: false,
        matched_by_attachment: false,
        inline_preview: Some(InlinePreview {
            text: item.title.clone(),
            copy_value: item.copy_value.clone(),
            badge: item.badge.clone(),
            action: item.action.clone(),
            plugin_id: Some(plugin_id.to_string()),
            feature_code: item.feature_code.clone(),
            params: item.params.clone(),
        }),
    }
}

/// 启动或热重载插件时加载全部已启用插件的 Kind A 本地行内索引
pub fn load_enabled_inline_indexes(paths: &LukitPaths, enabled_plugins: &[String]) {
    let mut next_map: HashMap<String, Vec<CachedInlineEntry>> = HashMap::new();
    for pid in enabled_plugins {
        let path = paths.plugin_dir(pid).join(INLINE_INDEX_FILENAME);
        if !path.is_file() {
            continue;
        }
        let Ok(raw) = fs::read_to_string(&path) else {
            continue;
        };
        if raw.len() > MAX_INLINE_INDEX_BYTES {
            continue;
        }
        let Ok(items) = serde_json::from_str::<Vec<PluginInlineIndexItem>>(&raw) else {
            continue;
        };
        let cleaned: Vec<PluginInlineIndexItem> = items
            .into_iter()
            .take(MAX_INLINE_ITEMS_PER_PLUGIN)
            .filter_map(sanitize_inline_item)
            .collect();
        if !cleaned.is_empty() {
            next_map.insert(pid.clone(), build_cached_entries(cleaned));
        }
    }
    if let Ok(mut guard) = index_store().write() {
        *guard = next_map;
    }
}

/// 插件推送/覆盖 Kind A 本地行内索引（受 500 条 / 512 KB 配额约束并原子落盘）
pub fn set_plugin_inline_items(
    paths: &LukitPaths,
    plugin_id: &str,
    raw_items: Vec<PluginInlineIndexItem>,
) -> LukitResult<usize> {
    if raw_items.len() > MAX_INLINE_ITEMS_PER_PLUGIN {
        return Err(LukitError::InvalidPluginAction(format!(
            "search.setInlineItems 条目数超过上限（最多 {MAX_INLINE_ITEMS_PER_PLUGIN} 条）"
        )));
    }
    let cleaned: Vec<PluginInlineIndexItem> = raw_items
        .into_iter()
        .filter_map(sanitize_inline_item)
        .collect();
    let bytes = serde_json::to_vec(&cleaned)?;
    if bytes.len() > MAX_INLINE_INDEX_BYTES {
        return Err(LukitError::InvalidPluginAction(format!(
            "search.setInlineItems 索引体积超过上限（最多 {} KB）",
            MAX_INLINE_INDEX_BYTES / 1024
        )));
    }
    let count = cleaned.len();
    let target = paths.plugin_dir(plugin_id).join(INLINE_INDEX_FILENAME);
    write_json_atomic(&target, &cleaned)?;
    if let Ok(mut guard) = index_store().write() {
        if cleaned.is_empty() {
            guard.remove(plugin_id);
        } else {
            guard.insert(plugin_id.to_string(), build_cached_entries(cleaned));
        }
    }
    Ok(count)
}

/// 插件清空自身 Kind A 本地行内索引
pub fn clear_plugin_inline_items(paths: &LukitPaths, plugin_id: &str) -> LukitResult<()> {
    let target = paths.plugin_dir(plugin_id).join(INLINE_INDEX_FILENAME);
    if target.exists() {
        let _ = fs::remove_file(&target);
    }
    evict_plugin_inline_index(plugin_id);
    Ok(())
}

/// 插件禁用/卸载/失效时从内存移除其 Kind A 索引
pub fn evict_plugin_inline_index(plugin_id: &str) {
    if let Ok(mut guard) = index_store().write() {
        guard.remove(plugin_id);
    }
    if let Ok(mut store) = action_store().lock() {
        store.retain(|_, v| v.plugin_id != plugin_id);
    }
}

fn score_preprocessed(lower: &str, prep: &PreprocessedText, q_lower: &str) -> u32 {
    if lower == q_lower || prep.acronym == q_lower || prep.initials == q_lower {
        return 1000;
    }
    if lower.starts_with(q_lower)
        || prep.acronym.starts_with(q_lower)
        || prep.initials.starts_with(q_lower)
    {
        return 820;
    }
    if lower.contains(q_lower)
        || prep.full_pinyin.contains(q_lower)
        || prep.acronym.contains(q_lower)
    {
        return 620;
    }
    0
}

/// 同步 <1ms 检索全部已启用插件的 Kind A 本地行内索引
pub fn search_plugin_inline_index(query: &str, max_results: usize) -> Vec<SearchResult> {
    let q = query.trim();
    if q.is_empty() {
        return Vec::new();
    }
    let q_lower = q.to_ascii_lowercase();
    let cap = max_results.min(MAX_TOTAL_RESULTS);
    let Ok(guard) = index_store().read() else {
        return Vec::new();
    };
    if guard.is_empty() {
        return Vec::new();
    }

    let mut scored: Vec<(u32, String, SearchResult)> = Vec::new();
    for (pid, entries) in guard.iter() {
        let mut plugin_hits: Vec<(u32, SearchResult)> = Vec::new();
        for entry in entries {
            let mut best = score_preprocessed(&entry.title_lower, &entry.title_prep, &q_lower);
            for (kw_lower, kw_prep) in &entry.keywords_prep {
                best = best.max(score_preprocessed(kw_lower, kw_prep, &q_lower));
            }
            if best == 0 {
                let sub = score_preprocessed(&entry.subtitle_lower, &entry.subtitle_prep, &q_lower);
                if sub > 0 {
                    best = sub.saturating_sub(150);
                }
            }
            if best > 0 {
                let res = build_inline_search_result(pid, &entry.item, 50_000 + best);
                plugin_hits.push((best, res));
            }
        }
        plugin_hits.sort_by(|a, b| b.0.cmp(&a.0));
        for (sc, res) in plugin_hits.into_iter().take(MAX_RESULTS_PER_PLUGIN) {
            scored.push((sc, pid.clone(), res));
        }
    }
    scored.sort_by(|a, b| b.0.cmp(&a.0));
    scored.into_iter().take(cap).map(|(_, _, r)| r).collect()
}

// ============================================================================
// Kind B · 无头 Sidecar 实时求值（默认 regex/prefix 门控 + 15s 短保活进程池）
// ============================================================================

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct InlineWorkerKey {
    plugin_id: String,
    binary_path: PathBuf,
}

static INLINE_SIDECAR_POOL: OnceLock<Arc<NdjsonProcessPool<InlineWorkerKey>>> = OnceLock::new();
static INLINE_RPC_SEQ: AtomicU64 = AtomicU64::new(1);

fn inline_pool() -> &'static Arc<NdjsonProcessPool<InlineWorkerKey>> {
    INLINE_SIDECAR_POOL
        .get_or_init(|| Arc::new(NdjsonProcessPool::new("lukit-inline-sidecar-watchdog")))
}

pub fn shutdown_inline_sidecar_pool() {
    if let Some(p) = INLINE_SIDECAR_POOL.get() {
        p.shutdown_all();
    }
}

pub fn shutdown_inline_sidecar_for_plugin(plugin_id: &str) {
    if let Some(p) = INLINE_SIDECAR_POOL.get() {
        p.shutdown_where(|k| k.plugin_id == plugin_id);
    }
}

/// 判断单条 Kind B Sidecar 行内提供器是否应被当前查询触发（默认严格 regex / prefix 门控，
/// 仅当显式声明 `trigger: "over"` 时才允许兜底任意文本，避免搜应用时误唤起 Sidecar）
pub(crate) fn matches_sidecar_inline_trigger(
    feature: &PluginFeature,
    provider: &PluginInlineProviderSpec,
    query: &str,
) -> bool {
    let q = query.trim();
    let min_len = provider.min_query_len.unwrap_or(2).max(1);
    if q.chars().count() < min_len {
        return false;
    }

    let eff_trigger = provider
        .trigger
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_ascii_lowercase)
        .unwrap_or_else(|| {
            if !feature.regex_cmds.is_empty() {
                "regex".to_string()
            } else {
                "prefix".to_string()
            }
        });

    match eff_trigger.as_str() {
        "regex" => feature
            .regex_cmds
            .iter()
            .any(|pat| matches_cached_regex(pat, q)),
        "prefix" => {
            let q_lower = q.to_ascii_lowercase();
            feature.cmds.iter().any(|cmd| {
                let c = cmd.trim().to_ascii_lowercase();
                if c.is_empty() {
                    return false;
                }
                q_lower == c
                    || q_lower.starts_with(&format!("{c} "))
                    || q_lower.starts_with(&format!("{c}:"))
            })
        }
        "over" => true,
        _ => false,
    }
}

fn manifest_has_sidecar_inline_provider(manifest: &PluginManifest) -> bool {
    if !manifest.permissions.iter().any(|p| p == "search.inline")
        || !manifest.permissions.iter().any(|p| p == "sidecar.exec")
        || manifest.sidecar.is_none()
    {
        return false;
    }
    manifest.features.iter().any(|f| {
        f.inline_provider
            .as_ref()
            .map(|p| p.kind.eq_ignore_ascii_case("sidecar"))
            .unwrap_or(false)
    })
}

/// 检查当前是否存在已启用且声明了 Kind B Sidecar 行内预览的插件（无此类插件时前端 0 额外 IPC）
pub fn has_enabled_sidecar_inline_providers(paths: &LukitPaths) -> bool {
    let Ok(enabled) = crate::config::load_enabled_plugins(paths) else {
        return false;
    };
    enabled.iter().any(|pid| {
        get_enabled_manifest_cached(paths, pid)
            .map(|m| manifest_has_sidecar_inline_provider(&m))
            .unwrap_or(false)
    })
}

/// 并行查询命中的 Kind B 无头 Sidecar 行内预览（每插件严格超时 + 15s 短保活池）
pub async fn query_sidecar_inline_previews(
    paths: LukitPaths,
    query: String,
    limit: usize,
) -> Vec<SearchResult> {
    let q = query.trim().to_string();
    if q.is_empty() {
        return Vec::new();
    }
    let Ok(enabled) = crate::config::load_enabled_plugins(&paths) else {
        return Vec::new();
    };

    struct Job {
        plugin_id: String,
        feature_code: String,
        method: String,
        bin_dir: PathBuf,
        entry_path: PathBuf,
        timeout_ms: u64,
        idle_secs: u64,
        max_items: usize,
    }

    let mut jobs = Vec::new();
    for pid in enabled {
        let Ok(manifest) = get_enabled_manifest_cached(&paths, &pid) else {
            continue;
        };
        if !manifest_has_sidecar_inline_provider(&manifest) {
            continue;
        }
        let Some(sc_spec) = manifest.sidecar.as_ref() else {
            continue;
        };
        let Some(resolved_entry) = sc_spec.resolve_entry() else {
            continue;
        };
        let bin_dir = paths.plugin_bin_dir(&pid);
        let Ok(canon_bin) = fs::canonicalize(&bin_dir) else {
            continue;
        };
        let Ok(entry_path) = fs::canonicalize(bin_dir.join(resolved_entry)) else {
            continue;
        };
        if !entry_path.starts_with(&canon_bin) {
            continue;
        }

        for feat in &manifest.features {
            let Some(provider) = feat.inline_provider.as_ref() else {
                continue;
            };
            if !provider.kind.eq_ignore_ascii_case("sidecar") {
                continue;
            }
            let Some(method) = provider
                .sidecar_method
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            else {
                continue;
            };
            if !matches_sidecar_inline_trigger(feat, provider, &q) {
                continue;
            }
            jobs.push(Job {
                plugin_id: pid.clone(),
                feature_code: feat.code.clone(),
                method: method.to_string(),
                bin_dir: canon_bin.clone(),
                entry_path: entry_path.clone(),
                timeout_ms: provider
                    .timeout_ms
                    .unwrap_or(DEFAULT_SIDECAR_TIMEOUT_MS)
                    .clamp(50, 1_500),
                idle_secs: provider
                    .idle_timeout_secs
                    .unwrap_or(DEFAULT_SIDECAR_IDLE_SECS)
                    .clamp(5, 60),
                max_items: provider
                    .max_items
                    .unwrap_or(MAX_RESULTS_PER_PLUGIN)
                    .clamp(1, MAX_RESULTS_PER_PLUGIN),
            });
            break; // 每插件单次查询仅触发首个命中的行内提供器
        }
    }

    if jobs.is_empty() {
        return Vec::new();
    }

    let mut handles = Vec::with_capacity(jobs.len());
    for job in jobs {
        let q_cloned = q.clone();
        let paths_cloned = paths.clone();
        handles.push(tauri::async_runtime::spawn_blocking(move || -> Vec<SearchResult> {
            let key = InlineWorkerKey {
                plugin_id: job.plugin_id.clone(),
                binary_path: job.entry_path.clone(),
            };
            let mut spec = WorkerSpawnSpec::new(
                job.entry_path,
                job.bin_dir,
                JSONRPC_SHUTDOWN_LINE,
                format!("行内预览 {}", job.plugin_id),
            );
            spec.env = crate::plugin::sidecar_sessions::build_plugin_sidecar_base_env(
                &paths_cloned,
                &job.plugin_id,
            );
            let params = json!({
                "query": q_cloned,
                "featureCode": job.feature_code,
                "maxItems": job.max_items,
            });
            let res = inline_pool().call_with_retry(
                key,
                &spec,
                Duration::from_secs(job.idle_secs),
                Duration::from_millis(job.timeout_ms),
                None::<fn(&mut NdjsonWorker)>,
                |_is_retry| {
                    let req_id = INLINE_RPC_SEQ.fetch_add(1, Ordering::Relaxed);
                    serde_json::to_string(&json!({
                        "jsonrpc": "2.0",
                        "id": req_id,
                        "method": job.method,
                        "params": params,
                    }))
                    .unwrap_or_default()
                },
                |val| {
                    if let Some(err) = val.get("error") {
                        if !err.is_null() {
                            return Err(RpcFailure::remote(LukitError::InvalidPluginAction(
                                format!("行内预览 RPC 错误：{err}"),
                            )));
                        }
                    }
                    Ok(val.get("result").cloned().unwrap_or(val))
                },
            );
            let Ok(val) = res else {
                return Vec::new();
            };
            let arr = val
                .get("items")
                .and_then(|v| v.as_array())
                .or_else(|| val.as_array());
            let Some(arr) = arr else {
                return Vec::new();
            };
            let mut out = Vec::new();
            for (idx, raw) in arr.iter().take(job.max_items).enumerate() {
                let text = raw
                    .get("text")
                    .or_else(|| raw.get("title"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                let copy_value = raw
                    .get("copyValue")
                    .and_then(|v| v.as_str())
                    .unwrap_or(text);
                let item_raw = PluginInlineIndexItem {
                    id: raw
                        .get("id")
                        .and_then(|v| v.as_str())
                        .map(str::to_string)
                        .unwrap_or_else(|| format!("live-{idx}")),
                    title: text.to_string(),
                    subtitle: raw
                        .get("subtitle")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string(),
                    keywords: Vec::new(),
                    copy_value: copy_value.to_string(),
                    badge: raw.get("badge").and_then(|v| v.as_str()).map(str::to_string),
                    action: raw
                        .get("action")
                        .and_then(|v| v.as_str())
                        .map(str::to_string),
                    feature_code: raw
                        .get("featureCode")
                        .and_then(|v| v.as_str())
                        .map(str::to_string)
                        .or_else(|| Some(job.feature_code.clone())),
                    params: raw.get("params").cloned(),
                };
                if let Some(clean) = sanitize_inline_item(item_raw) {
                    out.push(build_inline_search_result(
                        &job.plugin_id,
                        &clean,
                        u32::MAX - 10 - (idx as u32),
                    ));
                }
            }
            out
        }));
    }

    let cap = limit.clamp(1, MAX_TOTAL_RESULTS);
    let mut results = Vec::new();
    for handle in handles {
        if let Ok(items) = handle.await {
            for item in items {
                if results.len() >= cap {
                    break;
                }
                results.push(item);
            }
        }
    }
    results
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_kind_a_inline_index_persistence_search_quota_and_clear() {
        let tmp = std::env::temp_dir().join(format!("lukit_inline_idx_{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        let paths = LukitPaths::from_root(tmp.clone());
        let pid = format!("inline-demo-{}", std::process::id());
        fs::create_dir_all(paths.plugin_dir(&pid)).unwrap();

        let items = vec![
            PluginInlineIndexItem {
                id: "smile".into(),
                title: "😀 微笑表情".into(),
                subtitle: "常用 Emoji".into(),
                keywords: vec!["smile".into(), "weixiao".into()],
                copy_value: "😀".into(),
                badge: Some("Emoji".into()),
                action: None,
                feature_code: None,
                params: None,
            },
            PluginInlineIndexItem {
                id: "ssh-prod".into(),
                title: "ssh root@prod".into(),
                subtitle: "生产服务器".into(),
                keywords: vec!["ssh".into(), "prod".into()],
                copy_value: "ssh root@prod".into(),
                badge: Some("SSH".into()),
                action: Some("copy".into()),
                feature_code: None,
                params: None,
            },
        ];
        let count = set_plugin_inline_items(&paths, &pid, items).expect("set items");
        assert_eq!(count, 2);

        // 重新从磁盘加载并测试拼音/关键词搜索
        evict_plugin_inline_index(&pid);
        load_enabled_inline_indexes(&paths, std::slice::from_ref(&pid));
        let hits = search_plugin_inline_index("wx", 6);
        assert!(hits.iter().any(|r| r.item.id == "cmd:inline-copy:😀"));

        // 验证 open-plugin 行内项生成唯一 ID 且保留 params
        let open_item = PluginInlineIndexItem {
            id: "snip-42".into(),
            title: "Snippet 42".into(),
            subtitle: String::new(),
            keywords: vec!["snip".into()],
            copy_value: "code".into(),
            badge: Some("片段".into()),
            action: Some("open-plugin".into()),
            feature_code: Some("editor".into()),
            params: Some(json!({ "snippetId": 42 })),
        };
        let res = build_inline_search_result(&pid, &open_item, 1000);
        assert_eq!(res.item.id, format!("cmd:inline-open:{pid}:editor:snip-42"));
        assert_eq!(
            lookup_inline_action_params(&res.item.id),
            Some(json!({ "snippetId": 42 }))
        );

        // 超出条数配额必须拒绝
        let too_many: Vec<PluginInlineIndexItem> = (0..=MAX_INLINE_ITEMS_PER_PLUGIN)
            .map(|i| PluginInlineIndexItem {
                id: format!("k{i}"),
                title: format!("t{i}"),
                subtitle: String::new(),
                keywords: Vec::new(),
                copy_value: "x".into(),
                badge: None,
                action: None,
                feature_code: None,
                params: None,
            })
            .collect();
        assert!(set_plugin_inline_items(&paths, &pid, too_many).is_err());

        clear_plugin_inline_items(&paths, &pid).expect("clear");
        assert!(search_plugin_inline_index("ssh-prod", 6).is_empty());
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn test_kind_b_trigger_gating_prevents_app_search_wakeups() {
        let regex_feat = PluginFeature {
            code: "tr".into(),
            explain: "翻译".into(),
            cmds: vec!["tr".into()],
            regex_cmds: vec![r"^tr\s+.+".into()],
            over: Vec::new(),
            file_cmds: Vec::new(),
            image_cmd: false,
            match_plugin_name: None,
            window_mode: None,
            entry_mode: None,
            window_page_id: None,
            headless_action: None,
            inline_provider: None,
            suggested_shortcut: None,
        };
        let default_prov = PluginInlineProviderSpec {
            kind: "sidecar".into(),
            sidecar_method: Some("inlinePreview".into()),
            trigger: None,
            min_query_len: Some(2),
            debounce_ms: None,
            timeout_ms: None,
            max_items: None,
            idle_timeout_secs: None,
        };
        assert!(!matches_sidecar_inline_trigger(&regex_feat, &default_prov, "chrome"));
        assert!(matches_sidecar_inline_trigger(&regex_feat, &default_prov, "tr hello"));

        let prefix_feat = PluginFeature {
            regex_cmds: Vec::new(),
            ..regex_feat.clone()
        };
        assert!(!matches_sidecar_inline_trigger(&prefix_feat, &default_prov, "chrome"));
        assert!(matches_sidecar_inline_trigger(&prefix_feat, &default_prov, "tr hello"));

        let over_prov = PluginInlineProviderSpec {
            trigger: Some("over".into()),
            ..default_prov
        };
        assert!(matches_sidecar_inline_trigger(&prefix_feat, &over_prov, "chrome"));
    }
}
