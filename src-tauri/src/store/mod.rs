pub mod media_cache;
pub mod runtimes;

use std::collections::HashSet;
use std::fs;
use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock, RwLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tauri::{AppHandle, Emitter, Manager};
use zip::ZipArchive;

use crate::error::{LukitError, LukitResult};
use crate::paths::LukitPaths;
use crate::plugin::manifest::{scan_installed_manifests, validate_plugin_id, PluginManifest};

pub const EVENT_STORE_CATALOG_UPDATED: &str = "lukit://store-catalog-updated";
pub const EVENT_PLUGIN_INSTALL_PROGRESS: &str = "lukit://plugin-install-progress";
pub const EVENT_PLUGINS_AUTO_UPDATED: &str = "lukit://plugins-auto-updated";

fn deserialize_null_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    T: Default + Deserialize<'de>,
    D: serde::Deserializer<'de>,
{
    Ok(Option::<T>::deserialize(deserializer)?.unwrap_or_default())
}

fn now_epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// 静态 store.min.json / store.json 协议中的单条插件描述
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StorePluginEntry {
    pub id: String,
    pub name: String,
    pub version: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub author: String,
    pub download_url: String,
    pub sha256: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub permissions: Vec<String>,
    #[serde(default)]
    pub category: Option<String>,
    #[serde(default)]
    pub size: Option<String>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub cmds: Vec<String>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub regex_cmds: Vec<String>,
    /// 可选：按功能入口拆分后的独立匹配规则列表（用于未安装时也在详情页展示每个入口及规则）
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub features: Vec<crate::plugin::manifest::PluginFeature>,
    #[serde(default)]
    pub detail_description: Option<String>,
    /// 两级拆分详情相对路径（如 `details/clipboard.json`）
    #[serde(default)]
    pub detail_path: Option<String>,
    /// 两级拆分详情绝对地址
    #[serde(default)]
    pub detail_url: Option<String>,
    /// 插件自定义图标 URL（支持 https://、相对路径或 data:image/）
    #[serde(default)]
    pub icon_url: Option<String>,
    /// 插件累计下载量（可由官方源定期汇总 Release 下载数写入）
    #[serde(default)]
    pub downloads: Option<u64>,
    /// 插件首次上架时间（ISO-8601，可选；未提供时前端回退至 publishedAt）
    #[serde(default)]
    pub listed_at: Option<String>,
    /// 插件最近版本发布时间（ISO-8601，来自 GitHub Release published_at）
    #[serde(default)]
    pub published_at: Option<String>,
    /// 可选：单条目精选标记（作为顶层 featured 列表的补充兼容方式）
    #[serde(default)]
    pub featured: Option<bool>,
    /// 插件功能预览图高清 URL 列表（灯箱使用）
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub screenshots: Vec<String>,
    /// 插件功能预览图缩略图 URL 列表（640px WebP，详情轮播使用）
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub screenshot_thumbs: Vec<String>,
    /// 结构化核心功能亮点列表
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub highlights: Vec<String>,
    /// 可选项目主页或源码仓库地址
    #[serde(default)]
    pub homepage: Option<String>,
    /// 可选仓库签名（Ed25519 签名元数据，预留给官方商店签名校验）
    #[serde(default)]
    pub signature: Option<String>,
    #[serde(default)]
    pub signing_key_id: Option<String>,
}

/// 详情页按需懒加载数据（来自 `details/<id>.json`）
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StorePluginDetail {
    #[serde(default)]
    pub detail_description: Option<String>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub highlights: Vec<String>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub screenshots: Vec<String>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub screenshot_thumbs: Vec<String>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub features: Vec<crate::plugin::manifest::PluginFeature>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct DiskStoreDetailCache {
    version: String,
    active_base: Option<String>,
    detail: StorePluginDetail,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginInstallProgressEvent {
    pub plugin_id: String,
    pub downloaded: u64,
    pub total: Option<u64>,
    pub percent: Option<u8>,
    pub phase: String,
}

const MAX_ZIP_ENTRIES: usize = 500;
const MAX_SINGLE_FILE_BYTES: u64 = 20 * 1024 * 1024;
const MAX_TOTAL_EXTRACTED_BYTES: u64 = 50 * 1024 * 1024;

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RemoteStoreDocument {
    #[serde(default)]
    name: Option<String>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    featured: Vec<String>,
    #[serde(default)]
    plugins: Vec<StorePluginEntry>,
}

pub const DEFAULT_STORE_NAME: &str = "Lukit 官方社区源";

/// 多源 CDN 节点（按优先级错峰竞速：1.2s 无响应即并发回退下一节点，并记住本次会话最快节点）
const OFFICIAL_STORE_BASES: &[&str] = &[
    "https://taolito.github.io/lukit-store/",
    "https://cdn.jsdelivr.net/gh/taolito/lukit-store@main/",
    "https://raw.githubusercontent.com/taolito/lukit-store/main/",
];

const CDN_STAGGER_MS: u64 = 1200;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StorePluginView {
    #[serde(flatten)]
    pub entry: StorePluginEntry,
    pub source_name: String,
    pub installed: bool,
    pub enabled: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StoreFetchError {
    pub source_name: String,
    pub error: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StoreCatalogResponse {
    pub plugins: Vec<StorePluginView>,
    pub featured: Vec<String>,
    pub errors: Vec<StoreFetchError>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct DiskStoreCatalog {
    source_name: String,
    etag: Option<String>,
    active_base: Option<String>,
    saved_at_ms: u64,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    featured: Vec<String>,
    plugins: Vec<StorePluginEntry>,
}

const STORE_CATALOG_CACHE_TTL: Duration = Duration::from_secs(120);

#[derive(Clone)]
struct CachedStoreCatalog {
    fetched_at: Instant,
    source_name: String,
    etag: Option<String>,
    active_base: Option<String>,
    featured: Vec<String>,
    plugins: Vec<StorePluginEntry>,
}

static SHARED_STORE_HTTP_CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
static STORE_CATALOG_CACHE: OnceLock<RwLock<Option<CachedStoreCatalog>>> = OnceLock::new();
static FASTEST_STORE_BASE: OnceLock<RwLock<Option<String>>> = OnceLock::new();
static SWR_REFRESH_INFLIGHT: AtomicBool = AtomicBool::new(false);
static AUTO_UPDATE_INFLIGHT: AtomicBool = AtomicBool::new(false);

fn parse_semver_core(raw: &str) -> (Vec<u64>, bool) {
    let trimmed = raw.trim().trim_start_matches(['v', 'V']);
    let base = trimmed.split('+').next().unwrap_or(trimmed);
    let (core, is_prerelease) = match base.split_once('-') {
        Some((c, pre)) => (c, !pre.trim().is_empty()),
        None => (base, false),
    };
    let nums = core
        .split('.')
        .map(|part| {
            let digits: String = part.chars().take_while(|c| c.is_ascii_digit()).collect();
            digits.parse::<u64>().unwrap_or(0)
        })
        .collect();
    (nums, is_prerelease)
}

/// 判断远端版本 `remote` 是否严格高于本地已安装版本 `local`
pub fn is_newer_version(remote: &str, local: &str) -> bool {
    let r = remote.trim();
    let l = local.trim();
    if r.is_empty() || l.is_empty() {
        return false;
    }
    let (r_nums, r_pre) = parse_semver_core(r);
    let (l_nums, l_pre) = parse_semver_core(l);
    let max_len = r_nums.len().max(l_nums.len());
    for i in 0..max_len {
        let rv = r_nums.get(i).copied().unwrap_or(0);
        let lv = l_nums.get(i).copied().unwrap_or(0);
        if rv != lv {
            return rv > lv;
        }
    }
    // 同主版本号下，正式版高于预发布版
    !r_pre && l_pre
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AutoUpdatedPluginInfo {
    pub id: String,
    pub name: String,
    pub from_version: String,
    pub to_version: String,
}

fn is_auto_update_enabled(app: &AppHandle, paths: &LukitPaths) -> bool {
    if let Some(state) = app.try_state::<crate::commands::AppState>() {
        if let Ok(guard) = state.config.lock() {
            return guard.auto_update_plugins;
        }
    }
    crate::config::load_config(paths).auto_update_plugins
}

/// 当配置开启 `auto_update_plugins` 时，在后台静默检查并自动升级已安装且存在新版本的插件。
pub fn spawn_auto_update_plugins_if_enabled(
    app: AppHandle,
    paths: LukitPaths,
    entries: Vec<StorePluginEntry>,
) {
    if entries.is_empty() || !is_auto_update_enabled(&app, &paths) {
        return;
    }
    if AUTO_UPDATE_INFLIGHT
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        return;
    }
    tauri::async_runtime::spawn(async move {
        let mut updated_plugins: Vec<AutoUpdatedPluginInfo> = Vec::new();
        let installed = scan_installed_manifests(&paths);
        if !installed.is_empty() {
            for local in installed {
                if !is_auto_update_enabled(&app, &paths) {
                    break;
                }
                let Some(remote) = entries.iter().find(|e| e.id == local.id) else {
                    continue;
                };
                if remote.download_url.trim().is_empty() || remote.sha256.trim().is_empty() {
                    continue;
                }
                if !is_newer_version(&remote.version, &local.version) {
                    continue;
                }
                match download_and_install_plugin(Some(&app), &paths, remote).await {
                    Ok(manifest) => {
                        crate::window::invalidate_plugin_runtime(&app, &manifest.id);
                        updated_plugins.push(AutoUpdatedPluginInfo {
                            id: manifest.id,
                            name: manifest.name,
                            from_version: local.version,
                            to_version: manifest.version,
                        });
                    }
                    Err(err) => {
                        eprintln!(
                            "[lukit] auto-update plugin {} ({} -> {}) failed: {}",
                            local.id, local.version, remote.version, err
                        );
                    }
                }
            }
        }
        AUTO_UPDATE_INFLIGHT.store(false, Ordering::Release);

        if !updated_plugins.is_empty() {
            if let Err(err) = crate::commands::hot_reload_plugins_for_app(&app) {
                eprintln!("[lukit] hot reload after plugin auto-update failed: {}", err);
            }
            let _ = app.emit(EVENT_PLUGINS_AUTO_UPDATED, &updated_plugins);
        }
    });
}

/// 当用户在设置中重新打开「插件自动更新」时，立即利用本地缓存或后台刷新触发一次检查
pub fn trigger_auto_update_from_cache(app: AppHandle, paths: LukitPaths) {
    if let Some(cached) = catalog_cache().read().ok().and_then(|g| g.clone()) {
        if !cached.plugins.is_empty() {
            spawn_auto_update_plugins_if_enabled(app, paths, cached.plugins);
            return;
        }
    }
    if let Some(disk) = load_disk_catalog(&paths) {
        if !disk.plugins.is_empty() {
            spawn_auto_update_plugins_if_enabled(app.clone(), paths.clone(), disk.plugins);
            spawn_swr_background_refresh(Some(app), paths, disk.etag);
            return;
        }
    }
    spawn_swr_background_refresh(Some(app), paths, None);
}

pub(crate) fn shared_http_client() -> &'static reqwest::Client {
    SHARED_STORE_HTTP_CLIENT.get_or_init(|| {
        reqwest::Client::builder()
            .timeout(Duration::from_secs(15))
            .pool_max_idle_per_host(6)
            .user_agent("Lukit-Desktop/0.1")
            .build()
            .unwrap_or_else(|_| reqwest::Client::new())
    })
}

fn catalog_cache() -> &'static RwLock<Option<CachedStoreCatalog>> {
    STORE_CATALOG_CACHE.get_or_init(|| RwLock::new(None))
}

fn fastest_base_lock() -> &'static RwLock<Option<String>> {
    FASTEST_STORE_BASE.get_or_init(|| RwLock::new(None))
}

fn get_ordered_store_bases() -> Vec<String> {
    let preferred = fastest_base_lock()
        .read()
        .ok()
        .and_then(|g| g.clone());
    let mut bases: Vec<String> = Vec::with_capacity(OFFICIAL_STORE_BASES.len() + 1);
    if let Some(pref) = preferred {
        bases.push(pref);
    }
    for &b in OFFICIAL_STORE_BASES {
        if !bases.iter().any(|existing| existing == b) {
            bases.push(b.to_string());
        }
    }
    bases
}

fn remember_fastest_base(base: &str) {
    if let Ok(mut guard) = fastest_base_lock().write() {
        *guard = Some(base.to_string());
    }
}

fn resolve_store_asset_url(base_url: Option<&str>, raw: &str, proxy_media: bool) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let lower = trimmed.to_ascii_lowercase();
    let absolute = if lower.starts_with("https://")
        || lower.starts_with("http://")
        || lower.starts_with("data:image/")
        || lower.starts_with("plugin://")
        || lower.starts_with("storemedia://")
    {
        trimmed.to_string()
    } else if let Some(base) = base_url {
        format!(
            "{}/{}",
            base.trim_end_matches('/'),
            trimmed.trim_start_matches('/')
        )
    } else {
        trimmed.to_string()
    };

    if proxy_media {
        media_cache::build_store_media_proxy_url(&absolute)
    } else {
        absolute
    }
}

fn normalize_entry_for_client(mut entry: StorePluginEntry, active_base: Option<&str>) -> StorePluginEntry {
    entry.icon_url = entry
        .icon_url
        .as_deref()
        .map(|u| resolve_store_asset_url(active_base, u, true))
        .filter(|u| !u.is_empty());
    entry.screenshots = entry
        .screenshots
        .iter()
        .map(|u| resolve_store_asset_url(active_base, u, true))
        .filter(|u| !u.is_empty())
        .collect();
    entry.screenshot_thumbs = entry
        .screenshot_thumbs
        .iter()
        .map(|u| resolve_store_asset_url(active_base, u, true))
        .filter(|u| !u.is_empty())
        .collect();
    if entry.detail_url.is_none() {
        if let Some(ref dp) = entry.detail_path {
            let resolved = resolve_store_asset_url(active_base, dp, false);
            if !resolved.is_empty() {
                entry.detail_url = Some(resolved);
            }
        }
    }
    entry
}

fn normalize_detail_for_client(mut detail: StorePluginDetail, active_base: Option<&str>) -> StorePluginDetail {
    detail.screenshots = detail
        .screenshots
        .iter()
        .map(|u| resolve_store_asset_url(active_base, u, true))
        .filter(|u| !u.is_empty())
        .collect();
    detail.screenshot_thumbs = detail
        .screenshot_thumbs
        .iter()
        .map(|u| resolve_store_asset_url(active_base, u, true))
        .filter(|u| !u.is_empty())
        .collect();
    detail
}

fn build_catalog_response(
    source_name: &str,
    active_base: Option<&str>,
    raw_entries: &[StorePluginEntry],
    featured: &[String],
    installed_ids: &HashSet<String>,
    enabled_ids: &HashSet<String>,
    errors: Vec<StoreFetchError>,
) -> StoreCatalogResponse {
    let plugins = raw_entries
        .iter()
        .cloned()
        .map(|entry| {
            let normalized = normalize_entry_for_client(entry, active_base);
            let installed = installed_ids.contains(&normalized.id);
            let enabled = enabled_ids.contains(&normalized.id);
            StorePluginView {
                entry: normalized,
                source_name: source_name.to_string(),
                installed,
                enabled,
            }
        })
        .collect();
    StoreCatalogResponse {
        plugins,
        featured: featured.to_vec(),
        errors,
    }
}

fn disk_catalog_path(paths: &LukitPaths) -> PathBuf {
    paths.cache_dir.join("store-catalog.json")
}

fn load_disk_catalog(paths: &LukitPaths) -> Option<DiskStoreCatalog> {
    let raw = fs::read_to_string(disk_catalog_path(paths)).ok()?;
    serde_json::from_str::<DiskStoreCatalog>(&raw).ok()
}

fn save_disk_catalog(paths: &LukitPaths, catalog: &DiskStoreCatalog) {
    let target = disk_catalog_path(paths);
    if let Some(parent) = target.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let tmp = target.with_extension("json.tmp");
    if let Ok(serialized) = serde_json::to_string(catalog) {
        if fs::write(&tmp, serialized).is_ok() {
            let _ = fs::rename(&tmp, &target);
        } else {
            let _ = fs::remove_file(&tmp);
        }
    }
}

pub(crate) enum CdnFetchOutcome {
    NotModified {
        base: String,
    },
    Ok {
        base: String,
        etag: Option<String>,
        body: String,
    },
}

/// 错峰多源 CDN 竞速拉取：主节点立即可达直接返回，1.2s 无响应则并发唤醒下一节点
pub(crate) async fn fetch_from_cdn_race(
    rel_paths: &[&str],
    etag: Option<&str>,
) -> Result<CdnFetchOutcome, String> {
    let bases = get_ordered_store_bases();
    let rels: Vec<String> = rel_paths.iter().map(|s| s.to_string()).collect();
    let etag_owned = etag.map(str::to_string);
    let done = Arc::new(AtomicBool::new(false));
    let (tx, mut rx) = tauri::async_runtime::channel::<Result<CdnFetchOutcome, String>>(bases.len());

    for (idx, base) in bases.into_iter().enumerate() {
        let tx = tx.clone();
        let done = done.clone();
        let rels = rels.clone();
        let etag_clone = etag_owned.clone();

        tauri::async_runtime::spawn(async move {
            if idx > 0 {
                let delay = Duration::from_millis(CDN_STAGGER_MS * idx as u64);
                let _ = tauri::async_runtime::spawn_blocking(move || std::thread::sleep(delay)).await;
            }
            if done.load(Ordering::Acquire) {
                return;
            }

            let mut last_err = String::new();
            for rel in &rels {
                if done.load(Ordering::Acquire) {
                    return;
                }
                let url = format!("{}{}", base, rel.trim_start_matches('/'));
                let mut req = shared_http_client().get(&url);
                if let Some(ref tag) = etag_clone {
                    req = req.header(reqwest::header::IF_NONE_MATCH, tag);
                }
                match req.send().await {
                    Ok(resp) => {
                        if resp.status() == reqwest::StatusCode::NOT_MODIFIED {
                            let _ = tx.send(Ok(CdnFetchOutcome::NotModified { base: base.clone() })).await;
                            return;
                        }
                        if resp.status() == reqwest::StatusCode::NOT_FOUND && rels.len() > 1 {
                            last_err = format!("404 ({url})");
                            continue;
                        }
                        match resp.error_for_status() {
                            Ok(ok_resp) => {
                                let resp_etag = ok_resp
                                    .headers()
                                    .get(reqwest::header::ETAG)
                                    .and_then(|v| v.to_str().ok())
                                    .map(str::to_string);
                                match ok_resp.text().await {
                                    Ok(body) => {
                                        let _ = tx
                                            .send(Ok(CdnFetchOutcome::Ok {
                                                base: base.clone(),
                                                etag: resp_etag,
                                                body,
                                            }))
                                            .await;
                                        return;
                                    }
                                    Err(err) => {
                                        last_err = format!("读取响应内容失败: {err}");
                                    }
                                }
                            }
                            Err(err) => {
                                last_err = format!("HTTP 状态异常: {err}");
                            }
                        }
                    }
                    Err(err) => {
                        last_err = format!("网络请求失败: {err}");
                    }
                }
            }
            let _ = tx.send(Err(last_err)).await;
        });
    }
    drop(tx);

    let mut errors = Vec::new();
    while let Some(res) = rx.recv().await {
        match res {
            Ok(outcome) => {
                done.store(true, Ordering::Release);
                match &outcome {
                    CdnFetchOutcome::NotModified { base } | CdnFetchOutcome::Ok { base, .. } => {
                        remember_fastest_base(base);
                    }
                }
                return Ok(outcome);
            }
            Err(err) => {
                if !err.is_empty() {
                    errors.push(err);
                }
            }
        }
    }

    Err(errors
        .into_iter()
        .next()
        .unwrap_or_else(|| "所有商店镜像节点均不可达".to_string()))
}

/// 执行一次远端目录拉取（支持 ETag 304 与多源 CDN 竞速），返回 Some(更新后的目录) 或 Ok(None) 表示 304 无变更
async fn fetch_remote_catalog_and_persist(
    paths: &LukitPaths,
    current_etag: Option<&str>,
) -> Result<Option<CachedStoreCatalog>, String> {
    let outcome = fetch_from_cdn_race(&["store.min.json", "store.json"], current_etag).await?;
    match outcome {
        CdnFetchOutcome::NotModified { base } => {
            if let Ok(mut guard) = catalog_cache().write() {
                if let Some(ref mut cached) = *guard {
                    cached.fetched_at = Instant::now();
                    cached.active_base = Some(base);
                }
            }
            Ok(None)
        }
        CdnFetchOutcome::Ok { base, etag, body } => {
            let doc: RemoteStoreDocument =
                serde_json::from_str(&body).map_err(|err| format!("清单 JSON 解析失败: {err}"))?;
            let source_name = doc
                .name
                .unwrap_or_else(|| DEFAULT_STORE_NAME.to_string());
            let mut seen_ids = HashSet::new();
            let mut plugins = Vec::new();
            for entry in doc.plugins {
                if validate_plugin_id(&entry.id).is_err() {
                    continue;
                }
                if !seen_ids.insert(entry.id.clone()) {
                    continue;
                }
                plugins.push(entry);
            }

            let mut seen_featured = HashSet::new();
            let mut featured = Vec::new();
            for raw_id in doc.featured {
                let id = raw_id.trim();
                if id.is_empty() || validate_plugin_id(id).is_err() || !seen_ids.contains(id) {
                    continue;
                }
                if seen_featured.insert(id.to_string()) {
                    featured.push(id.to_string());
                }
            }

            let disk = DiskStoreCatalog {
                source_name: source_name.clone(),
                etag: etag.clone(),
                active_base: Some(base.clone()),
                saved_at_ms: now_epoch_ms(),
                featured: featured.clone(),
                plugins: plugins.clone(),
            };
            save_disk_catalog(paths, &disk);

            let cached = CachedStoreCatalog {
                fetched_at: Instant::now(),
                source_name,
                etag,
                active_base: Some(base),
                featured,
                plugins,
            };
            if let Ok(mut guard) = catalog_cache().write() {
                *guard = Some(cached.clone());
            }
            Ok(Some(cached))
        }
    }
}

fn spawn_swr_background_refresh(app: Option<AppHandle>, paths: LukitPaths, etag: Option<String>) {
    if SWR_REFRESH_INFLIGHT
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        return;
    }
    tauri::async_runtime::spawn(async move {
        let updated = fetch_remote_catalog_and_persist(&paths, etag.as_deref()).await;
        SWR_REFRESH_INFLIGHT.store(false, Ordering::Release);
        if let Some(app_handle) = app {
            match updated {
                Ok(Some(cat)) => {
                    let _ = app_handle.emit(EVENT_STORE_CATALOG_UPDATED, ());
                    spawn_auto_update_plugins_if_enabled(app_handle, paths, cat.plugins);
                }
                Ok(None) => {
                    // 304 Not Modified：远端无变更，但本地已安装版本可能落后于缓存目录，仍检查一次自动更新
                    let plugins = catalog_cache()
                        .read()
                        .ok()
                        .and_then(|g| g.as_ref().map(|c| c.plugins.clone()))
                        .or_else(|| load_disk_catalog(&paths).map(|d| d.plugins))
                        .unwrap_or_default();
                    if !plugins.is_empty() {
                        spawn_auto_update_plugins_if_enabled(app_handle, paths, plugins);
                    }
                }
                Err(_) => {}
            }
        }
    });
}

/// 启动完成后延迟 9 秒做一次低优先级 ETag 预热，确保首次点开商店即可秒开
pub fn spawn_store_catalog_prewarm(app: AppHandle, paths: LukitPaths) {
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(9));
        let disk_etag = load_disk_catalog(&paths).and_then(|d| {
            if let Some(ref b) = d.active_base {
                remember_fastest_base(b);
            }
            d.etag
        });
        spawn_swr_background_refresh(Some(app), paths, disk_etag);
    });
}

/// 从内置官方源拉取插件目录：
/// - 支持本地磁盘持久化缓存 + SWR 秒开（<20ms 返回缓存，同时后台携带 ETag 静默校验并推送刷新）
/// - 多源 CDN 错峰竞速（GitHub Pages -> jsDelivr -> GitHub Raw）+ gzip/brotli 压缩传输
pub async fn fetch_default_store_catalog(
    app: Option<&AppHandle>,
    paths: &LukitPaths,
    installed_ids: &HashSet<String>,
    enabled_ids: &HashSet<String>,
    force_refresh: bool,
) -> LukitResult<StoreCatalogResponse> {
    // 1. 先尝试命中内存缓存或磁盘持久化缓存
    let existing_cache: Option<(CachedStoreCatalog, bool)> = {
        let mem = catalog_cache().read().ok().and_then(|g| g.clone());
        if let Some(c) = mem {
            let is_fresh = c.fetched_at.elapsed() < STORE_CATALOG_CACHE_TTL;
            Some((c, is_fresh))
        } else if let Some(disk) = load_disk_catalog(paths) {
            if let Some(ref base) = disk.active_base {
                remember_fastest_base(base);
            }
            let hydrated = CachedStoreCatalog {
                fetched_at: Instant::now()
                    .checked_sub(STORE_CATALOG_CACHE_TTL)
                    .unwrap_or_else(Instant::now),
                source_name: disk.source_name,
                etag: disk.etag,
                active_base: disk.active_base,
                featured: disk.featured,
                plugins: disk.plugins,
            };
            if let Ok(mut guard) = catalog_cache().write() {
                *guard = Some(hydrated.clone());
            }
            Some((hydrated, false))
        } else {
            None
        }
    };

    if !force_refresh {
        if let Some((cached, is_fresh)) = existing_cache {
            if !is_fresh {
                spawn_swr_background_refresh(app.cloned(), paths.clone(), cached.etag.clone());
            } else if let Some(app_handle) = app {
                spawn_auto_update_plugins_if_enabled(
                    app_handle.clone(),
                    paths.clone(),
                    cached.plugins.clone(),
                );
            }
            return Ok(build_catalog_response(
                &cached.source_name,
                cached.active_base.as_deref(),
                &cached.plugins,
                &cached.featured,
                installed_ids,
                enabled_ids,
                Vec::new(),
            ));
        }
    }

    // 2. 强制刷新或首次冷启动无缓存：直接走多源 CDN 竞速 + ETag 校验
    let prev_etag = existing_cache.as_ref().and_then(|(c, _)| c.etag.clone());
    match fetch_remote_catalog_and_persist(paths, prev_etag.as_deref()).await {
        Ok(Some(updated)) => {
            if let Some(app_handle) = app {
                spawn_auto_update_plugins_if_enabled(
                    app_handle.clone(),
                    paths.clone(),
                    updated.plugins.clone(),
                );
            }
            Ok(build_catalog_response(
                &updated.source_name,
                updated.active_base.as_deref(),
                &updated.plugins,
                &updated.featured,
                installed_ids,
                enabled_ids,
                Vec::new(),
            ))
        }
        Ok(None) => {
            if let Some((cached, _)) = existing_cache {
                if let Some(app_handle) = app {
                    spawn_auto_update_plugins_if_enabled(
                        app_handle.clone(),
                        paths.clone(),
                        cached.plugins.clone(),
                    );
                }
                Ok(build_catalog_response(
                    &cached.source_name,
                    cached.active_base.as_deref(),
                    &cached.plugins,
                    &cached.featured,
                    installed_ids,
                    enabled_ids,
                    Vec::new(),
                ))
            } else {
                Ok(StoreCatalogResponse {
                    plugins: Vec::new(),
                    featured: Vec::new(),
                    errors: Vec::new(),
                })
            }
        }
        Err(error) => {
            let err_item = StoreFetchError {
                source_name: DEFAULT_STORE_NAME.to_string(),
                error,
            };
            if let Some((cached, _)) = existing_cache {
                Ok(build_catalog_response(
                    &cached.source_name,
                    cached.active_base.as_deref(),
                    &cached.plugins,
                    &cached.featured,
                    installed_ids,
                    enabled_ids,
                    vec![err_item],
                ))
            } else {
                Ok(StoreCatalogResponse {
                    plugins: Vec::new(),
                    featured: Vec::new(),
                    errors: vec![err_item],
                })
            }
        }
    }
}

/// 按需懒加载插件详情元数据（`details/<id>.json`），按 `version` 持久化缓存至 `~/.lukit/.cache/store-details/`
pub async fn fetch_store_plugin_detail(
    paths: &LukitPaths,
    plugin_id: &str,
    version: &str,
    detail_path: Option<&str>,
    detail_url: Option<&str>,
) -> LukitResult<StorePluginDetail> {
    validate_plugin_id(plugin_id)?;

    let cache_dir = paths.cache_dir.join("store-details");
    let cache_file = cache_dir.join(format!("{plugin_id}.json"));
    if let Ok(raw) = fs::read_to_string(&cache_file) {
        if let Ok(cached) = serde_json::from_str::<DiskStoreDetailCache>(&raw) {
            if cached.version == version {
                return Ok(normalize_detail_for_client(
                    cached.detail,
                    cached.active_base.as_deref(),
                ));
            }
        }
    }

    let mut fetched_body: Option<(String, Option<String>)> = None;
    let rel = detail_path
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| format!("details/{plugin_id}.json"));

    if let Ok(CdnFetchOutcome::Ok { base, body, .. }) = fetch_from_cdn_race(&[rel.as_str()], None).await {
        fetched_body = Some((body, Some(base)));
    }

    if fetched_body.is_none() {
        if let Some(url) = detail_url.map(str::trim).filter(|u| {
            let l = u.to_ascii_lowercase();
            l.starts_with("https://") || l.starts_with("http://")
        }) {
            if let Ok(resp) = shared_http_client().get(url).send().await {
                if let Ok(ok_resp) = resp.error_for_status() {
                    if let Ok(body) = ok_resp.text().await {
                        let base = fastest_base_lock().read().ok().and_then(|g| g.clone());
                        fetched_body = Some((body, base));
                    }
                }
            }
        }
    }

    let Some((body, active_base)) = fetched_body else {
        return Ok(StorePluginDetail::default());
    };

    let detail: StorePluginDetail = serde_json::from_str(&body)
        .map_err(|err| LukitError::InvalidPluginAction(format!("详情 JSON 解析失败: {err}")))?;

    if fs::create_dir_all(&cache_dir).is_ok() {
        let disk = DiskStoreDetailCache {
            version: version.to_string(),
            active_base: active_base.clone(),
            detail: detail.clone(),
        };
        if let Ok(serialized) = serde_json::to_string(&disk) {
            let tmp = cache_file.with_extension("json.tmp");
            if fs::write(&tmp, serialized).is_ok() {
                let _ = fs::rename(&tmp, &cache_file);
            } else {
                let _ = fs::remove_file(&tmp);
            }
        }
    }

    Ok(normalize_detail_for_client(detail, active_base.as_deref()))
}

/// 强制校验下载包的 SHA-256 哈希值
pub fn verify_sha256(bytes: &[u8], expected_hex: &str) -> LukitResult<()> {
    let expected = expected_hex.trim().to_ascii_lowercase();
    if expected.len() != 64 || !expected.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(LukitError::ChecksumMismatch {
            expected,
            actual: "invalid expected sha256 format".to_string(),
        });
    }

    let mut hasher = Sha256::new();
    hasher.update(bytes);
    let actual = hex::encode(hasher.finalize());

    if actual != expected {
        return Err(LukitError::ChecksumMismatch { expected, actual });
    }
    Ok(())
}

fn emit_install_progress(
    app: Option<&AppHandle>,
    plugin_id: &str,
    downloaded: u64,
    total: Option<u64>,
    phase: &str,
) {
    if let Some(app_handle) = app {
        let percent = total.and_then(|t| {
            if t > 0 {
                Some(((downloaded.saturating_mul(100)) / t).min(100) as u8)
            } else {
                None
            }
        });
        let _ = app_handle.emit(
            EVENT_PLUGIN_INSTALL_PROGRESS,
            PluginInstallProgressEvent {
                plugin_id: plugin_id.to_string(),
                downloaded,
                total,
                percent,
                phase: phase.to_string(),
            },
        );
    }
}

pub(crate) fn build_download_candidates(raw_url: &str) -> Vec<String> {
    let trimmed = raw_url.trim();
    let mut urls = vec![trimmed.to_string()];
    if trimmed.starts_with("https://github.com/") && trimmed.contains("/releases/download/") {
        urls.push(format!("https://ghfast.top/{trimmed}"));
    }
    urls
}

/// 流式下载 `.zip`（推送百分比进度 + GitHub Release 镜像兜底）、强制 SHA-256 校验、原子解压至 `~/.lukit/plugins/<id>/`
pub async fn download_and_install_plugin(
    app: Option<&AppHandle>,
    paths: &LukitPaths,
    entry: &StorePluginEntry,
) -> LukitResult<PluginManifest> {
    validate_plugin_id(&entry.id)?;

    let client = shared_http_client();
    let candidates = build_download_candidates(&entry.download_url);
    let mut last_err: Option<LukitError> = None;
    let mut downloaded_bytes: Option<Vec<u8>> = None;

    for url in candidates {
        emit_install_progress(app, &entry.id, 0, None, "downloading");
        let resp = match client.get(&url).timeout(Duration::from_secs(45)).send().await {
            Ok(r) => match r.error_for_status() {
                Ok(ok) => ok,
                Err(err) => {
                    last_err = Some(err.into());
                    continue;
                }
            },
            Err(err) => {
                last_err = Some(err.into());
                continue;
            }
        };

        let total = resp.content_length();
        let mut resp = resp;
        let mut buf = Vec::with_capacity(total.unwrap_or(65_536).min(16 * 1024 * 1024) as usize);
        let mut last_emit = Instant::now();
        let mut last_pct: Option<u8> = None;
        let mut failed = false;

        loop {
            match resp.chunk().await {
                Ok(Some(chunk)) => {
                    buf.extend_from_slice(&chunk);
                    let cur_len = buf.len() as u64;
                    let cur_pct = total.and_then(|t| {
                        if t > 0 {
                            Some(((cur_len.saturating_mul(100)) / t).min(100) as u8)
                        } else {
                            None
                        }
                    });
                    let should_emit = last_emit.elapsed() >= Duration::from_millis(120)
                        || cur_pct
                            .zip(last_pct)
                            .map(|(a, b)| a.saturating_sub(b) >= 5)
                            .unwrap_or(cur_pct.is_some());
                    if should_emit {
                        emit_install_progress(app, &entry.id, cur_len, total, "downloading");
                        last_emit = Instant::now();
                        last_pct = cur_pct;
                    }
                }
                Ok(None) => break,
                Err(err) => {
                    last_err = Some(err.into());
                    failed = true;
                    break;
                }
            }
        }

        if !failed && !buf.is_empty() {
            emit_install_progress(app, &entry.id, buf.len() as u64, total.or(Some(buf.len() as u64)), "verifying");
            downloaded_bytes = Some(buf);
            break;
        }
    }

    let bytes = match downloaded_bytes {
        Some(b) => b,
        None => {
            return Err(last_err.unwrap_or_else(|| {
                LukitError::InvalidPluginAction("下载插件包失败".to_string())
            }));
        }
    };

    verify_sha256(&bytes, &entry.sha256)?;
    emit_install_progress(
        app,
        &entry.id,
        bytes.len() as u64,
        Some(bytes.len() as u64),
        "installing",
    );
    let paths_owned = paths.clone();
    let expected_id = entry.id.clone();
    let app_owned = app.cloned();
    tauri::async_runtime::spawn_blocking(move || {
        let (manifest, _) = install_plugin_from_zip_bytes_inner(
            &paths_owned,
            app_owned.as_ref(),
            Some(&expected_id),
            &bytes,
        )?;
        Ok(manifest)
    })
    .await
    .map_err(|e| LukitError::InvalidPluginAction(format!("安装插件任务异常中断：{e}")))?
}

/// Windows 文件句柄释放重试：Sidecar/WebView 退出后内核释放可执行文件映射存在短暂延迟
pub(crate) fn rename_dir_with_retry(from: &Path, to: &Path) -> std::io::Result<()> {
    let mut last_err = None;
    for attempt in 0..15 {
        match fs::rename(from, to) {
            Ok(()) => return Ok(()),
            Err(err) => {
                let retryable = matches!(
                    err.kind(),
                    std::io::ErrorKind::PermissionDenied | std::io::ErrorKind::WouldBlock
                ) || matches!(err.raw_os_error(), Some(5 | 32 | 33));
                last_err = Some(err);
                if !retryable || attempt == 14 {
                    break;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
        }
    }
    Err(last_err.unwrap_or_else(|| std::io::Error::other("rename failed")))
}

/// Windows 目录删除重试：避免刚退出的插件进程短暂占用目录句柄导致卸载失败
pub(crate) fn remove_dir_all_with_retry(dir: &Path) -> std::io::Result<()> {
    let mut last_err = None;
    for attempt in 0..15 {
        if !dir.exists() {
            return Ok(());
        }
        match fs::remove_dir_all(dir) {
            Ok(()) => return Ok(()),
            Err(err) => {
                let retryable = matches!(
                    err.kind(),
                    std::io::ErrorKind::PermissionDenied | std::io::ErrorKind::WouldBlock
                ) || matches!(err.raw_os_error(), Some(5 | 32 | 33 | 145));
                last_err = Some(err);
                if !retryable || attempt == 14 {
                    break;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
        }
    }
    Err(last_err.unwrap_or_else(|| std::io::Error::other("remove_dir_all failed")))
}

/// 从已校验的 zip 字节流原子解压并验证 manifest.json（带 Zip Slip 防护）
pub fn install_plugin_from_zip_bytes(
    paths: &LukitPaths,
    expected_plugin_id: &str,
    zip_bytes: &[u8],
) -> LukitResult<PluginManifest> {
    validate_plugin_id(expected_plugin_id)?;
    let (manifest, _) =
        install_plugin_from_zip_bytes_inner(paths, None, Some(expected_plugin_id), zip_bytes)?;
    Ok(manifest)
}

/// 导入本地插件包（.zip）：自动读取包内 manifest.json，支持覆盖升级前停止运行中插件并保留用户数据
pub fn install_local_plugin_from_zip_bytes(
    paths: &LukitPaths,
    app: Option<&AppHandle>,
    zip_bytes: &[u8],
) -> LukitResult<(PluginManifest, bool)> {
    install_plugin_from_zip_bytes_inner(paths, app, None, zip_bytes)
}

fn install_plugin_from_zip_bytes_inner(
    paths: &LukitPaths,
    app: Option<&AppHandle>,
    expected_plugin_id: Option<&str>,
    zip_bytes: &[u8],
) -> LukitResult<(PluginManifest, bool)> {
    if let Some(id) = expected_plugin_id {
        validate_plugin_id(id)?;
    }
    paths.ensure_dirs()?;

    let staging_tag = expected_plugin_id.unwrap_or("local-import");
    let staging_dir = paths.plugins_dir.join(format!(
        ".staging-{}-{}",
        staging_tag,
        std::process::id()
    ));
    if staging_dir.exists() {
        let _ = fs::remove_dir_all(&staging_dir);
    }
    fs::create_dir_all(&staging_dir)?;

    let extract_result = (|| -> LukitResult<(PluginManifest, bool)> {
        let cursor = Cursor::new(zip_bytes);
        let mut archive = ZipArchive::new(cursor)?;

        if archive.len() > MAX_ZIP_ENTRIES {
            return Err(LukitError::InvalidPluginPackage(format!(
                "插件包文件数量超出上限（最多 {} 个条目）",
                MAX_ZIP_ENTRIES
            )));
        }
        let mut total_extracted: u64 = 0;

        for i in 0..archive.len() {
            let mut file = archive.by_index(i)?;
            if file.size() > MAX_SINGLE_FILE_BYTES {
                return Err(LukitError::InvalidPluginPackage(
                    "检测到单文件体积超出安全上限（防解压炸弹保护）".to_string(),
                ));
            }
            total_extracted = total_extracted.saturating_add(file.size());
            if total_extracted > MAX_TOTAL_EXTRACTED_BYTES {
                return Err(LukitError::InvalidPluginPackage(
                    "插件包解压后总体积超出 50 MB 安全上限（防解压炸弹保护）".to_string(),
                ));
            }
            let Some(enclosed) = file.enclosed_name().map(|p| p.to_path_buf()) else {
                return Err(LukitError::InvalidPluginPackage(
                    "检测到非法路径穿越条目（Zip Slip）".to_string(),
                ));
            };

            let out_path = staging_dir.join(&enclosed);
            if file.is_dir() {
                fs::create_dir_all(&out_path)?;
            } else {
                if let Some(parent) = out_path.parent() {
                    fs::create_dir_all(parent)?;
                }
                let mut buf = Vec::new();
                file.read_to_end(&mut buf)?;
                fs::write(&out_path, buf)?;
            }
        }

        // 支持根目录直接放 manifest.json 或单层子目录包裹
        let content_root = resolve_extracted_root(&staging_dir)?;
        let manifest_raw = fs::read_to_string(content_root.join("manifest.json")).map_err(|_| {
            LukitError::InvalidPluginPackage("插件包缺少 manifest.json".to_string())
        })?;
        let manifest: PluginManifest = serde_json::from_str(&manifest_raw)?;
        validate_plugin_id(&manifest.id)?;

        if let Some(expected) = expected_plugin_id {
            if manifest.id != expected {
                return Err(LukitError::InvalidPluginPackage(format!(
                    "manifest.id ({}) 与商店声明 ID ({}) 不一致",
                    manifest.id, expected
                )));
            }
        }

        let plugin_id = manifest.id.as_str();
        let target_dir = paths.plugin_dir(plugin_id);
        let backup_dir = paths.plugins_dir.join(format!(
            ".backup-{}-{}",
            plugin_id,
            std::process::id()
        ));
        if backup_dir.exists() {
            let _ = fs::remove_dir_all(&backup_dir);
        }

        let had_existing = target_dir.exists();
        if had_existing {
            // 替换目录前必须先关闭该插件的独立窗口、托盘与 Sidecar 进程，释放 Windows 可执行文件与目录锁
            if let Some(app_handle) = app {
                crate::window::invalidate_plugin_runtime(app_handle, plugin_id);
                crate::plugin::gateway::clear_plugin_attachment_scope(plugin_id);
            }
            rename_dir_with_retry(&target_dir, &backup_dir).map_err(|err| {
                LukitError::InvalidPluginAction(format!(
                    "无法替换运行中的插件目录（请确认没有外部进程占用该插件文件）：{err}"
                ))
            })?;
        }

        if let Err(err) = rename_dir_with_retry(&content_root, &target_dir) {
            if had_existing {
                let _ = rename_dir_with_retry(&backup_dir, &target_dir);
            }
            return Err(err.into());
        }

        if had_existing {
            // 升级覆盖时保留用户本地数据（data.json、sync-data.json、authorized-dirs.json、blobs/）
            for keep in ["data.json", "sync-data.json", "authorized-dirs.json"] {
                let prev = backup_dir.join(keep);
                if prev.exists() && !target_dir.join(keep).exists() {
                    let _ = fs::copy(&prev, target_dir.join(keep));
                }
            }
            let prev_blobs = backup_dir.join("blobs");
            if prev_blobs.is_dir() && !target_dir.join("blobs").exists() {
                let _ = rename_dir_with_retry(&prev_blobs, &target_dir.join("blobs"));
            }
            let _ = remove_dir_all_with_retry(&backup_dir);
        }

        Ok((manifest, had_existing))
    })();

    let _ = fs::remove_dir_all(&staging_dir);
    extract_result
}

fn resolve_extracted_root(staging_dir: &Path) -> LukitResult<PathBuf> {
    if staging_dir.join("manifest.json").exists() {
        return Ok(staging_dir.to_path_buf());
    }
    let dirs: Vec<PathBuf> = fs::read_dir(staging_dir)?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    if dirs.len() == 1 && dirs[0].join("manifest.json").exists() {
        return Ok(dirs[0].clone());
    }
    Err(LukitError::InvalidPluginPackage(
        "插件包根目录未找到 manifest.json".to_string(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use zip::write::SimpleFileOptions;
    use zip::ZipWriter;

    fn build_test_zip(entries: &[(&str, &str)]) -> Vec<u8> {
        let mut cursor = Cursor::new(Vec::new());
        {
            let mut writer = ZipWriter::new(&mut cursor);
            let options = SimpleFileOptions::default();
            for (name, content) in entries {
                writer.start_file(*name, options).expect("start file");
                writer.write_all(content.as_bytes()).expect("write");
            }
            writer.finish().expect("finish zip");
        }
        cursor.into_inner()
    }

    #[test]
    fn test_sha256_verification_pass_and_fail() {
        let data = b"lukit-plugin-archive";
        let expected = hex::encode(Sha256::digest(data));
        assert!(verify_sha256(data, &expected).is_ok());
        assert!(verify_sha256(data, &expected.to_uppercase()).is_ok());
        assert!(verify_sha256(b"tampered", &expected).is_err());
    }

    #[test]
    fn test_atomic_zip_extract_and_zip_slip_protection() {
        let tmp = std::env::temp_dir().join(format!("lukit_zip_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        let paths = LukitPaths::from_root(tmp.clone());

        let manifest_json = r#"{
            "id": "demo-tool",
            "name": "Demo Tool",
            "version": "1.0.0",
            "description": "Test plugin",
            "author": "taolito",
            "permissions": ["clipboard.read"],
            "features": [{"code": "open", "explain": "打开演示工具", "cmds": ["demo"]}]
        }"#;

        let valid_zip = build_test_zip(&[
            ("manifest.json", manifest_json),
            ("main.js", "console.log('ok');"),
        ]);
        let manifest =
            install_plugin_from_zip_bytes(&paths, "demo-tool", &valid_zip).expect("install ok");
        assert_eq!(manifest.id, "demo-tool");
        assert!(paths.plugin_dir("demo-tool").join("main.js").exists());

        // Zip Slip 攻击包必须被拒绝
        let evil_zip = build_test_zip(&[
            ("../escape.txt", "pwned"),
            ("manifest.json", manifest_json),
        ]);
        assert!(install_plugin_from_zip_bytes(&paths, "demo-tool", &evil_zip).is_err());

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn test_store_plugin_entry_minimal_fields() {
        let legacy_json = r#"{
            "id": "legacy-tool",
            "name": "Legacy Tool",
            "version": "1.0.0",
            "description": "Old format",
            "author": "taolito",
            "downloadUrl": "https://example.com/a.zip",
            "sha256": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
            "permissions": ["clipboard.read"]
        }"#;
        let legacy: StorePluginEntry = serde_json::from_str(legacy_json).expect("parse legacy");
        assert_eq!(legacy.id, "legacy-tool");
        assert!(legacy.category.is_none());
        assert!(legacy.size.is_none());
        assert!(legacy.cmds.is_empty());
        assert!(legacy.regex_cmds.is_empty());
        assert!(legacy.detail_description.is_none());

        let extended_json = r#"{
            "id": "json-formatter",
            "name": "JSON 格式化",
            "version": "1.2.0",
            "description": "快捷校验与格式化 JSON",
            "author": "taolito",
            "downloadUrl": "https://example.com/json.zip",
            "sha256": "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
            "permissions": ["clipboard.read", "clipboard.write"],
            "category": "dev",
            "size": "18 KB",
            "cmds": ["json", "format"],
            "regexCmds": ["^\\s*[\\{\\[].*[\\}\\]]\\s*$"],
            "detailDescription": "支持一键美化、压缩与语法错误定位。",
            "detailPath": "details/json-formatter.json",
            "screenshotThumbs": ["assets/media/json-formatter/shot-1-thumb.webp"]
        }"#;
        let ext: StorePluginEntry = serde_json::from_str(extended_json).expect("parse extended");
        assert_eq!(ext.category.as_deref(), Some("dev"));
        assert_eq!(ext.size.as_deref(), Some("18 KB"));
        assert_eq!(ext.cmds, vec!["json", "format"]);
        assert_eq!(ext.regex_cmds.len(), 1);
        assert!(ext.detail_description.is_some());
        assert_eq!(ext.detail_path.as_deref(), Some("details/json-formatter.json"));
        assert_eq!(ext.screenshot_thumbs.len(), 1);
    }

    #[test]
    fn test_is_newer_version_semver() {
        assert!(is_newer_version("0.2.5", "0.2.4"));
        assert!(is_newer_version("v0.2.5", "0.2.4"));
        assert!(is_newer_version("0.2.10", "0.2.9"));
        assert!(is_newer_version("1.0.0", "0.9.9"));
        assert!(is_newer_version("0.2.5", "0.2.5-beta.1"));
        assert!(!is_newer_version("0.2.4", "0.2.4"));
        assert!(!is_newer_version("0.2.4", "0.2.5"));
        assert!(!is_newer_version("0.2.5-beta.1", "0.2.5"));
        assert!(!is_newer_version("", "0.2.4"));
    }

    #[test]
    fn test_import_local_plugin_zip_and_upgrade_preserves_data() {
        let tmp = std::env::temp_dir().join(format!("lukit_local_import_{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        let paths = LukitPaths::from_root(tmp.clone());

        let v1_zip = build_test_zip(&[
            (
                "my-local-pkg/manifest.json",
                r#"{"id":"local-qr","name":"Local QR","version":"1.0.0","entry":"index.html"}"#,
            ),
            ("my-local-pkg/index.html", "<h1>v1</h1>"),
        ]);

        let (m1, upgraded1) =
            install_local_plugin_from_zip_bytes(&paths, None, &v1_zip).expect("import v1");
        assert_eq!(m1.id, "local-qr");
        assert!(!upgraded1);

        fs::write(paths.plugin_dir("local-qr").join("data.json"), r#"{"size":320}"#)
            .expect("write user data");

        let v2_zip = build_test_zip(&[
            (
                "manifest.json",
                r#"{"id":"local-qr","name":"Local QR","version":"1.1.0","entry":"index.html"}"#,
            ),
            ("index.html", "<h1>v2</h1>"),
        ]);

        let (m2, upgraded2) =
            install_local_plugin_from_zip_bytes(&paths, None, &v2_zip).expect("import v2");
        assert_eq!(m2.version, "1.1.0");
        assert!(upgraded2);
        let preserved = fs::read_to_string(paths.plugin_dir("local-qr").join("data.json"))
            .expect("preserved data.json");
        assert!(preserved.contains("320"));

        let _ = fs::remove_dir_all(&tmp);
    }
}
