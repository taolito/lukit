use serde::Serialize;
use serde_json::Value;
use tauri::{AppHandle, Manager, State};

use crate::clipboard_history::ClipboardAttachment;
use crate::config::{record_recent_id, save_config, LukitConfig};
use crate::error::{LukitError, LukitResult};
use crate::scanner;
use crate::search::engine::{
    InlinePreview, ItemCategory, SearchAttachmentContext, SearchItem, SearchOptions, SearchResult,
    SearchableTarget,
};
use crate::window;

use super::{
    require_main_window, resolve_plugin_session, run_app_scan_now, schedule_frecency_cache_flush,
    AppState, ExecuteResponse, IndexStats,
};

#[tauri::command]
pub fn search_items(
    query: String,
    limit: Option<usize>,
    plugins_first: Option<bool>,
    attachment: Option<SearchAttachmentContext>,
    window: tauri::WebviewWindow,
    state: State<'_, AppState>,
) -> LukitResult<Vec<SearchResult>> {
    require_main_window(&window, "search_items")?;
    let force_plugins_first = plugins_first.unwrap_or(false) || attachment.is_some();
    let opts = {
        let cfg = state.config.lock().map_err(|_| LukitError::StateLock)?;
        SearchOptions {
            pinyin: cfg.search.pinyin,
            frecency: cfg.search.frecency,
            apps_first: if force_plugins_first {
                false
            } else {
                cfg.search.apps_first
            },
            plugins_first: force_plugins_first,
            regex_match: cfg.search.regex_match,
        }
    };
    let mut engine = state
        .search_engine
        .lock()
        .map_err(|_| LukitError::StateLock)?;
    let mut results = engine.search_with_attachment(
        &query,
        limit.unwrap_or(24),
        &opts,
        attachment.as_ref(),
    );
    if attachment.is_none() {
        let mut plugin_previews =
            crate::search::inline_index::search_plugin_inline_index(&query, 6);
        if let Some(instant) = try_evaluate_inline_preview(&query) {
            let dup = instant.inline_preview.as_ref().map(|ip| {
                plugin_previews.iter().any(|p| {
                    p.inline_preview
                        .as_ref()
                        .map(|pp| pp.copy_value == ip.copy_value)
                        .unwrap_or(false)
                })
            });
            if dup != Some(true) {
                plugin_previews.insert(0, instant);
            }
        }
        for (idx, item) in plugin_previews.into_iter().enumerate() {
            results.insert(idx, item);
        }
    }
    Ok(results)
}

/// 异步查询已启用插件的 Kind B 无头 Sidecar 实时行内预览（仅存在 Kind B 插件时前端防抖调用）
#[tauri::command]
pub async fn query_plugin_inline_previews(
    query: String,
    limit: Option<usize>,
    window: tauri::WebviewWindow,
    state: State<'_, AppState>,
) -> LukitResult<Vec<SearchResult>> {
    require_main_window(&window, "query_plugin_inline_previews")?;
    let paths = state.paths.clone();
    Ok(
        crate::search::inline_index::query_sidecar_inline_previews(
            paths,
            query,
            limit.unwrap_or(6),
        )
        .await,
    )
}

/// 轻量零依赖行内即时求值器（支持纯四则运算表达式与 10/13 位 Unix 时间戳，回车直接复制并隐藏）
fn try_evaluate_inline_preview(raw: &str) -> Option<SearchResult> {
    let q = raw.trim();
    if q.is_empty() || q.len() > 96 {
        return None;
    }

    // 1. 10 位秒级 / 13 位毫秒级纯数字 Unix 时间戳即时转可读时间
    if (q.len() == 10 || q.len() == 13) && q.bytes().all(|b| b.is_ascii_digit()) {
        if let Ok(num) = q.parse::<i64>() {
            let secs = if q.len() == 13 { num / 1000 } else { num };
            if (946_684_800..=4_102_444_800).contains(&secs) {
                let formatted = format_unix_timestamp_local(secs);
                return Some(build_inline_copy_result(
                    formatted.clone(),
                    format!("时间戳 {q}"),
                    formatted,
                    "时间",
                ));
            }
        }
    }

    // 2. 纯四则表达式求值（至少包含一个二元运算符且仅含数字/空白/运算符/括号）
    let has_op = q.bytes().skip(1).any(|b| matches!(b, b'+' | b'-' | b'*' | b'/'));
    let valid_chars = q
        .bytes()
        .all(|b| b.is_ascii_digit() || matches!(b, b'+' | b'-' | b'*' | b'/' | b'(' | b')' | b'.' | b' '));
    if has_op && valid_chars {
        if let Some(val) = eval_arithmetic_expr(q) {
            if val.is_finite() {
                let text = format_number_clean(val);
                return Some(build_inline_copy_result(
                    format!("= {text}"),
                    format!("{q} = {text}"),
                    text,
                    "计算",
                ));
            }
        }
    }

    None
}

fn build_inline_copy_result(
    display_text: String,
    subtitle: String,
    copy_value: String,
    badge: &str,
) -> SearchResult {
    SearchResult {
        item: SearchItem {
            id: format!("cmd:inline-copy:{copy_value}"),
            title: display_text.clone(),
            subtitle,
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
        score: u32::MAX,
        matched_indices: Vec::new(),
        matched_by_regex: true,
        matched_by_over: false,
        matched_by_attachment: false,
        inline_preview: Some(InlinePreview {
            text: display_text,
            copy_value,
            badge: Some(badge.to_string()),
            action: None,
            plugin_id: None,
            feature_code: None,
            params: None,
        }),
    }
}

fn format_number_clean(v: f64) -> String {
    if v.fract().abs() < 1e-10 && v.abs() < 1e15 {
        format!("{}", v.round() as i64)
    } else {
        let s = format!("{v:.8}");
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    }
}

fn local_tz_offset_secs() -> i64 {
    #[cfg(target_os = "windows")]
    {
        use windows_sys::Win32::System::Time::{GetTimeZoneInformation, TIME_ZONE_INFORMATION};
        let mut info: TIME_ZONE_INFORMATION = unsafe { std::mem::zeroed() };
        let state = unsafe { GetTimeZoneInformation(&mut info) };
        let bias_min = match state {
            1 => info.Bias + info.StandardBias,
            2 => info.Bias + info.DaylightBias,
            _ => info.Bias,
        };
        -(i64::from(bias_min)) * 60
    }
    #[cfg(not(target_os = "windows"))]
    {
        0
    }
}

fn format_unix_timestamp_local(unix_secs: i64) -> String {
    let offset = local_tz_offset_secs();
    let adjusted = unix_secs.saturating_add(offset);
    let days = adjusted.div_euclid(86_400);
    let sod = adjusted.rem_euclid(86_400);
    let hour = sod / 3600;
    let min = (sod % 3600) / 60;
    let sec = sod % 60;
    // Howard Hinnant 民用日历换算算法（零依赖，覆盖公元前/后全部有效年份）
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if m <= 2 { y + 1 } else { y };
    format!("{year:04}-{m:02}-{d:02} {hour:02}:{min:02}:{sec:02}")
}

fn eval_arithmetic_expr(input: &str) -> Option<f64> {
    struct Parser<'a> {
        bytes: &'a [u8],
        pos: usize,
    }
    impl<'a> Parser<'a> {
        fn skip_ws(&mut self) {
            while self.pos < self.bytes.len() && self.bytes[self.pos] == b' ' {
                self.pos += 1;
            }
        }
        fn parse_expr(&mut self) -> Option<f64> {
            let mut left = self.parse_term()?;
            loop {
                self.skip_ws();
                match self.bytes.get(self.pos).copied() {
                    Some(b'+') => {
                        self.pos += 1;
                        left += self.parse_term()?;
                    }
                    Some(b'-') => {
                        self.pos += 1;
                        left -= self.parse_term()?;
                    }
                    _ => break,
                }
            }
            Some(left)
        }
        fn parse_term(&mut self) -> Option<f64> {
            let mut left = self.parse_factor()?;
            loop {
                self.skip_ws();
                match self.bytes.get(self.pos).copied() {
                    Some(b'*') => {
                        self.pos += 1;
                        left *= self.parse_factor()?;
                    }
                    Some(b'/') => {
                        self.pos += 1;
                        let right = self.parse_factor()?;
                        if right == 0.0 {
                            return None;
                        }
                        left /= right;
                    }
                    _ => break,
                }
            }
            Some(left)
        }
        fn parse_factor(&mut self) -> Option<f64> {
            self.skip_ws();
            match self.bytes.get(self.pos).copied()? {
                b'+' => {
                    self.pos += 1;
                    self.parse_factor()
                }
                b'-' => {
                    self.pos += 1;
                    Some(-self.parse_factor()?)
                }
                b'(' => {
                    self.pos += 1;
                    let val = self.parse_expr()?;
                    self.skip_ws();
                    if self.bytes.get(self.pos).copied() != Some(b')') {
                        return None;
                    }
                    self.pos += 1;
                    Some(val)
                }
                _ => {
                    let start = self.pos;
                    let mut dot_seen = false;
                    while self.pos < self.bytes.len() {
                        let b = self.bytes[self.pos];
                        if b.is_ascii_digit() {
                            self.pos += 1;
                        } else if b == b'.' && !dot_seen {
                            dot_seen = true;
                            self.pos += 1;
                        } else {
                            break;
                        }
                    }
                    if self.pos == start {
                        return None;
                    }
                    std::str::from_utf8(&self.bytes[start..self.pos])
                        .ok()?
                        .parse::<f64>()
                        .ok()
                }
            }
        }
    }
    let mut p = Parser {
        bytes: input.as_bytes(),
        pos: 0,
    };
    let val = p.parse_expr()?;
    p.skip_ws();
    if p.pos == p.bytes.len() {
        Some(val)
    } else {
        None
    }
}

#[tauri::command]
pub async fn consume_new_clipboard_attachment(
    window: tauri::WebviewWindow,
    state: State<'_, AppState>,
) -> LukitResult<Option<ClipboardAttachment>> {
    require_main_window(&window, "consume_new_clipboard_attachment")?;
    let max_age_secs = state
        .config
        .lock()
        .map(|cfg| cfg.search.clipboard_auto_fill_seconds)
        .unwrap_or(10);
    let history = state.clipboard_history.clone();
    let res = tauri::async_runtime::spawn_blocking(move || {
        history.consume_new_clipboard_attachment(max_age_secs)
    })
    .await
    .map_err(|e| LukitError::Clipboard(format!("读取剪贴板线程异常: {e}")))?;
    Ok(res)
}

#[tauri::command]
pub async fn read_clipboard_attachment(
    window: tauri::WebviewWindow,
    state: State<'_, AppState>,
) -> LukitResult<Option<ClipboardAttachment>> {
    require_main_window(&window, "read_clipboard_attachment")?;
    let history = state.clipboard_history.clone();
    let res = tauri::async_runtime::spawn_blocking(move || history.read_current_attachment())
        .await
        .map_err(|e| LukitError::Clipboard(format!("读取剪贴板线程异常: {e}")))?;
    Ok(res)
}

#[tauri::command]
pub fn get_recent_items(
    window: tauri::WebviewWindow,
    state: State<'_, AppState>,
) -> LukitResult<Vec<SearchResult>> {
    require_main_window(&window, "get_recent_items")?;
    let recent_ids = {
        let cfg = state.config.lock().map_err(|_| LukitError::StateLock)?;
        cfg.recent_ids.clone()
    };
    let limit = 14usize;
    let engine = state
        .search_engine
        .lock()
        .map_err(|_| LukitError::StateLock)?;
    Ok(engine.get_recent_items(&recent_ids, limit))
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BootstrapState {
    pub config: LukitConfig,
    pub recent_items: Vec<SearchResult>,
    pub index_stats: IndexStats,
    pub recent_icons: std::collections::HashMap<String, Option<String>>,
}

#[tauri::command]
pub async fn get_bootstrap_state(
    window: tauri::WebviewWindow,
    app: AppHandle,
    state: State<'_, AppState>,
) -> LukitResult<BootstrapState> {
    require_main_window(&window, "get_bootstrap_state")?;
    let config = {
        let cfg = state.config.lock().map_err(|_| LukitError::StateLock)?;
        cfg.clone()
    };
    let limit = 14usize;
    let (recent_items, index_stats) = {
        let engine = state
            .search_engine
            .lock()
            .map_err(|_| LukitError::StateLock)?;
        let recent = engine.get_recent_items(&config.recent_ids, limit);
        let stats = IndexStats {
            total_count: engine.len(),
            app_count: engine.app_count(),
            cache_path: state
                .paths
                .app_index_cache_path()
                .to_string_lossy()
                .to_string(),
            data_root: state.paths.root.to_string_lossy().to_string(),
            has_async_inline_providers:
                crate::search::inline_index::has_enabled_sidecar_inline_providers(&state.paths),
        };
        (recent, stats)
    };

    let icon_targets: Vec<String> = recent_items
        .iter()
        .filter_map(|r| {
            if r.item.category == crate::search::engine::ItemCategory::App {
                if !r.item.icon.is_empty() && r.item.icon != "app" {
                    Some(r.item.icon.clone())
                } else {
                    r.item.exec.clone()
                }
            } else {
                None
            }
        })
        .collect();

    let icon_cache_dir = state.paths.cache_dir.join("icons");
    let recent_icons = if icon_targets.is_empty() {
        std::collections::HashMap::new()
    } else {
        tauri::async_runtime::spawn_blocking(move || {
            scanner::icon::extract_app_icons_batch(&icon_targets, &icon_cache_dir)
        })
        .await
        .unwrap_or_default()
    };

    // 消费冷启动携带的 lukit:// 深链或系统文件关联，确保前端监听挂载就绪且不误弹主搜索框抢焦点
    let pending_links = crate::deep_link::drain_pending_deep_links(&state.paths);
    let pending_files = crate::file_associations::drain_pending_open_files(&state.paths);
    if !pending_links.is_empty() || !pending_files.is_empty() {
        let app_c = app.clone();
        let paths_c = state.paths.clone();
        tauri::async_runtime::spawn(async move {
            let _ = tauri::async_runtime::spawn_blocking(|| {
                std::thread::sleep(std::time::Duration::from_millis(60));
            })
            .await;
            let routed_link = !pending_links.is_empty()
                && crate::deep_link::route_deep_links(&app_c, &paths_c, &pending_links);
            if !routed_link && !pending_files.is_empty() {
                let _ = crate::file_associations::route_open_files_to_plugin(
                    &app_c,
                    &paths_c,
                    &pending_files,
                );
            }
        });
    }

    Ok(BootstrapState {
        config,
        recent_items,
        index_stats,
        recent_icons,
    })
}

#[tauri::command]
pub fn get_index_stats(
    window: tauri::WebviewWindow,
    state: State<'_, AppState>,
) -> LukitResult<IndexStats> {
    require_main_window(&window, "get_index_stats")?;
    let engine = state
        .search_engine
        .lock()
        .map_err(|_| LukitError::StateLock)?;
    Ok(IndexStats {
        total_count: engine.len(),
        app_count: engine.app_count(),
        cache_path: state.paths.app_index_cache_path().to_string_lossy().to_string(),
        data_root: state.paths.root.to_string_lossy().to_string(),
        has_async_inline_providers:
            crate::search::inline_index::has_enabled_sidecar_inline_providers(&state.paths),
    })
}

#[tauri::command]
pub async fn rescan_apps(window: tauri::WebviewWindow, app: AppHandle) -> LukitResult<usize> {
    require_main_window(&window, "rescan_apps")?;
    run_app_scan_now(app).await
}

/// 列出当前可绑定自定义匹配正则的所有应用与插件
#[tauri::command]
pub fn list_searchable_targets(
    window: tauri::WebviewWindow,
    state: State<'_, AppState>,
) -> LukitResult<Vec<SearchableTarget>> {
    require_main_window(&window, "list_searchable_targets")?;
    let engine = state
        .search_engine
        .lock()
        .map_err(|_| LukitError::StateLock)?;
    Ok(engine.list_searchable_targets())
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RegexValidationResult {
    pub valid: bool,
    pub error: Option<String>,
    pub matched: Option<bool>,
}

/// 校验 Rust 正则语法并可选测试示例文本是否命中
#[tauri::command]
pub fn validate_regex_pattern(
    pattern: String,
    sample: Option<String>,
    window: tauri::WebviewWindow,
) -> LukitResult<RegexValidationResult> {
    require_main_window(&window, "validate_regex_pattern")?;
    let trimmed = pattern.trim();
    if trimmed.is_empty() {
        return Ok(RegexValidationResult {
            valid: false,
            error: Some("正则表达式不能为空".to_string()),
            matched: None,
        });
    }
    match regex::Regex::new(trimmed) {
        Ok(re) => {
            let matched = sample
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|s| re.is_match(s));
            Ok(RegexValidationResult {
                valid: true,
                error: None,
                matched,
            })
        }
        Err(err) => Ok(RegexValidationResult {
            valid: false,
            error: Some(format!("正则语法错误：{err}")),
            matched: None,
        }),
    }
}

#[tauri::command]
pub async fn execute_item(
    id: String,
    as_admin: Option<bool>,
    input: Option<String>,
    attachment: Option<Value>,
    window: tauri::WebviewWindow,
    app: AppHandle,
    state: State<'_, AppState>,
) -> LukitResult<ExecuteResponse> {
    require_main_window(&window, "execute_item")?;

    if let Some(copy_text) = id.strip_prefix("cmd:inline-copy:").map(str::to_string).or_else(|| {
        id.starts_with("cmd:inline-copy-ref:")
            .then(|| crate::search::inline_index::lookup_inline_action(&id).map(|a| a.copy_value))
            .flatten()
    }) {
        if let Ok(mut clipboard) = arboard::Clipboard::new() {
            let _ = clipboard.set_text(copy_text);
        }
        let _ = window::hide_launcher(&app);
        return Ok(ExecuteResponse {
            item_id: id,
            message: "已复制到剪贴板".to_string(),
            should_hide: true,
            open_view: None,
            plugin_session: None,
        });
    }

    if let Some(rest) = id.strip_prefix("cmd:inline-open:") {
        let stored = crate::search::inline_index::lookup_inline_action(&id);
        let (pid, fc, extra_params) = if let Some(s) = stored {
            (s.plugin_id, s.feature_code, s.params)
        } else {
            let mut parts = rest.splitn(3, ':');
            (
                parts.next().unwrap_or("").to_string(),
                parts.next().unwrap_or("default").to_string(),
                None,
            )
        };
        match crate::plugin::entry::try_launch_direct_entry(
            &app,
            &state.paths,
            &pid,
            &fc,
            input,
            attachment,
            extra_params.clone(),
        )
        .await?
        {
            Some(crate::plugin::entry::DirectLaunch::Headless { message }) => {
                return Ok(ExecuteResponse {
                    item_id: id,
                    message,
                    should_hide: true,
                    open_view: None,
                    plugin_session: None,
                });
            }
            Some(crate::plugin::entry::DirectLaunch::Window { message, should_hide }) => {
                return Ok(ExecuteResponse {
                    item_id: id,
                    message,
                    should_hide,
                    open_view: None,
                    plugin_session: None,
                });
            }
            None => {}
        }
        let mut session = resolve_plugin_session(&state.paths, &pid, &fc)?;
        session.route_params = extra_params;
        return Ok(ExecuteResponse {
            item_id: id,
            message: format!("已加载插件 {}", session.name),
            should_hide: false,
            open_view: Some("plugin".to_string()),
            plugin_session: Some(session),
        });
    }

    if let Some(rest) = id.strip_prefix("cmd:inline-headless:") {
        let stored = crate::search::inline_index::lookup_inline_action(&id);
        let (pid, fc, extra_params) = if let Some(s) = stored {
            (s.plugin_id, s.feature_code, s.params)
        } else {
            let mut parts = rest.splitn(3, ':');
            (
                parts.next().unwrap_or("").to_string(),
                parts.next().unwrap_or("default").to_string(),
                None,
            )
        };
        if let Some(crate::plugin::entry::DirectLaunch::Headless { message }) =
            crate::plugin::entry::try_launch_direct_entry(
                &app,
                &state.paths,
                &pid,
                &fc,
                input,
                attachment,
                extra_params,
            )
            .await?
        {
            return Ok(ExecuteResponse {
                item_id: id,
                message,
                should_hide: true,
                open_view: None,
                plugin_session: None,
            });
        }
        return Err(LukitError::InvalidPluginAction(
            "目标行内无头动作不可用或缺少 sidecar.exec 权限".into(),
        ));
    }

    let item = {
        let mut engine = state
            .search_engine
            .lock()
            .map_err(|_| LukitError::StateLock)?;
        engine
            .record_usage(&id)
            .ok_or_else(|| LukitError::ItemNotFound(id.clone()))?
    };

    // 记录至最近打开列表（排除扫描动作本身），落盘放到后台线程避免阻塞 UI
    if item.id != "cmd:rescan-apps" {
        let cfg_snapshot = state.config.lock().ok().map(|mut cfg| {
            record_recent_id(&mut cfg, &item.id);
            cfg.clone()
        });
        if let Some(cfg_to_save) = cfg_snapshot {
            let paths_clone = state.paths.clone();
            tauri::async_runtime::spawn_blocking(move || {
                let _ = save_config(&paths_clone, &cfg_to_save);
            });
        }
    }

    // 防抖合并落盘：避免每次启动应用都克隆并重写整个 app_index_cache.bin
    schedule_frecency_cache_flush(app.clone());

    if item.id == "cmd:rescan-apps" {
        let count = run_app_scan_now(app).await?;
        return Ok(ExecuteResponse {
            item_id: item.id,
            message: format!("扫描完成 · 已索引 {count} 个本地应用"),
            should_hide: false,
            open_view: None,
            plugin_session: None,
        });
    }

    if item.id == "cmd:plugin-store" {
        return Ok(ExecuteResponse {
            item_id: item.id,
            message: "已打开插件商店".to_string(),
            should_hide: false,
            open_view: Some("store".to_string()),
            plugin_session: None,
        });
    }

    if item.id == "cmd:task-manager" {
        return Ok(ExecuteResponse {
            item_id: item.id,
            message: "已打开任务管理".to_string(),
            should_hide: false,
            open_view: Some("task-manager".to_string()),
            plugin_session: None,
        });
    }

    if item.id == "cmd:settings" {
        return Ok(ExecuteResponse {
            item_id: item.id,
            message: "已打开软件设置".to_string(),
            should_hide: false,
            open_view: Some("settings".to_string()),
            plugin_session: None,
        });
    }

    if let Some(rest) = item.id.strip_prefix("plugin:") {
        let mut parts = rest.splitn(2, ':');
        let plugin_id = parts.next().unwrap_or("");
        let feature_code = parts.next().unwrap_or("default");

        // 统一直达入口（headless / window / windowPageId / windowMode），与快捷键、深度链接共用同一套解析
        match crate::plugin::entry::try_launch_direct_entry(
            &app,
            &state.paths,
            plugin_id,
            feature_code,
            input,
            attachment,
            None,
        )
        .await?
        {
            Some(crate::plugin::entry::DirectLaunch::Headless { message }) => {
                return Ok(ExecuteResponse {
                    item_id: item.id,
                    message,
                    should_hide: true,
                    open_view: None,
                    plugin_session: None,
                });
            }
            Some(crate::plugin::entry::DirectLaunch::Window { message, should_hide }) => {
                return Ok(ExecuteResponse {
                    item_id: item.id,
                    message,
                    should_hide,
                    open_view: None,
                    plugin_session: None,
                });
            }
            None => {}
        }

        let session = resolve_plugin_session(&state.paths, plugin_id, feature_code)?;
        return Ok(ExecuteResponse {
            item_id: item.id,
            message: format!("已加载插件 {}", session.name),
            should_hide: false,
            open_view: Some("plugin".to_string()),
            plugin_session: Some(session),
        });
    }

    // 先立即隐藏主窗口再异步拉起目标程序，彻底避免大型应用初始化阻塞 Lukit 退出与 UI 线程
    let _ = window::hide_launcher(&app);

    let elevate = as_admin.unwrap_or(false);
    if let Some(exec) = item.exec.as_deref() {
        let exec_owned = exec.to_string();
        let args_owned = item.args.clone();
        let dir_owned = item.working_dir.clone();
        let title_owned = item.title.clone();
        let app_for_err = app.clone();
        std::thread::Builder::new()
            .name("lukit-app-launch".into())
            .spawn(move || {
                let res = if elevate {
                    scanner::launch_app_as_admin(&exec_owned, &args_owned, dir_owned.as_deref())
                } else {
                    scanner::launch_app(&exec_owned, &args_owned, dir_owned.as_deref())
                };
                if let Err(err) = res {
                    eprintln!("[lukit] background launch failed for {title_owned}: {err}");
                    if let Some(win) = app_for_err.get_webview_window(window::MAIN_WINDOW_LABEL) {
                        use tauri::Emitter;
                        let _ = win.emit_to(
                            win.label(),
                            "lukit://launch-error",
                            format!("启动 {title_owned} 失败：{err}"),
                        );
                    }
                }
            })
            .map_err(|e| LukitError::LaunchFailed {
                exec: exec.to_string(),
                reason: format!("创建启动线程失败：{e}"),
            })?;
    }

    Ok(ExecuteResponse {
        item_id: item.id,
        message: if elevate {
            format!("已以管理员权限启动 {}", item.title)
        } else {
            format!("已启动 {}", item.title)
        },
        should_hide: true,
        open_view: None,
        plugin_session: None,
    })
}

#[cfg(test)]
mod tests {
    use super::try_evaluate_inline_preview;

    #[test]
    fn test_inline_preview_math_and_timestamp() {
        let m = try_evaluate_inline_preview("12*(3+4)").expect("math preview");
        assert_eq!(m.inline_preview.as_ref().unwrap().copy_value, "84");
        assert_eq!(m.item.id, "cmd:inline-copy:84");
        assert!(try_evaluate_inline_preview("42").is_none());
        assert!(try_evaluate_inline_preview("hello").is_none());
        let ts = try_evaluate_inline_preview("1700000000").expect("ts preview");
        assert!(ts.inline_preview.as_ref().unwrap().copy_value.starts_with("2023-11-1"));
        assert!(ts.item.id.starts_with("cmd:inline-copy:2023-11-1"));
    }
}
