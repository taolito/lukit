use std::collections::HashSet;
use std::fs;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{OnceLock, RwLock};
use std::time::{Duration, Instant};

use tauri::{AppHandle, Manager};

use crate::error::{LukitError, LukitResult};
use crate::paths::LukitPaths;
use crate::plugin::manifest::{scan_installed_manifests, validate_plugin_id};

use super::cdn::{
    build_catalog_response, fastest_base_lock, fetch_from_cdn_race, load_disk_catalog,
    normalize_detail_for_client, remember_fastest_base, save_disk_catalog, shared_http_client,
    CdnFetchOutcome,
};
use super::installer::download_and_install_plugin;
use super::types::{
    is_host_version_compatible, is_newer_version, now_epoch_ms, AutoUpdatedPluginInfo,
    DiskStoreCatalog, DiskStoreDetailCache, RemoteStoreDocument, StoreCatalogResponse,
    StoreFetchError, StorePluginDetail, StorePluginEntry, DEFAULT_STORE_NAME,
    EVENT_PLUGINS_AUTO_UPDATED, EVENT_STORE_CATALOG_UPDATED, STORE_CATALOG_CACHE_TTL,
};

#[derive(Clone)]
struct CachedStoreCatalog {
    fetched_at: Instant,
    source_name: String,
    etag: Option<String>,
    active_base: Option<String>,
    featured: Vec<String>,
    plugins: Vec<StorePluginEntry>,
}

static STORE_CATALOG_CACHE: OnceLock<RwLock<Option<CachedStoreCatalog>>> = OnceLock::new();
static SWR_REFRESH_INFLIGHT: AtomicBool = AtomicBool::new(false);
static AUTO_UPDATE_INFLIGHT: AtomicBool = AtomicBool::new(false);

fn catalog_cache() -> &'static RwLock<Option<CachedStoreCatalog>> {
    STORE_CATALOG_CACHE.get_or_init(|| RwLock::new(None))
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
                if !is_host_version_compatible(
                    env!("CARGO_PKG_VERSION"),
                    remote.min_host_version.as_deref(),
                ) {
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
            let relaunch_ids: Vec<String> = updated_plugins.iter().map(|p| p.id.clone()).collect();
            crate::plugin::task_manager::relaunch_autostart_plugins_if_enabled(
                app.clone(),
                relaunch_ids,
            );
            crate::window::emit_to_main(&app, EVENT_PLUGINS_AUTO_UPDATED, &updated_plugins);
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
                    crate::window::emit_to_main(&app_handle, EVENT_STORE_CATALOG_UPDATED, ());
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
        const MAX_STORE_DETAIL_BYTES: usize = 2 * 1024 * 1024;
        if let Some(parsed_url) = detail_url
            .map(str::trim)
            .and_then(|u| reqwest::Url::parse(u).ok())
            .filter(|u| {
                matches!(u.scheme(), "https" | "http")
                    && u.host_str()
                        .map(|h| !crate::plugin::gateway::is_private_or_loopback_host(h))
                        .unwrap_or(false)
            })
        {
            if let Ok(resp) = shared_http_client().get(parsed_url).send().await {
                if let Ok(mut ok_resp) = resp.error_for_status() {
                    if ok_resp
                        .content_length()
                        .map(|cl| cl <= MAX_STORE_DETAIL_BYTES as u64)
                        .unwrap_or(true)
                    {
                        let mut bytes = Vec::new();
                        let mut ok_size = true;
                        while let Ok(Some(chunk)) = ok_resp.chunk().await {
                            if bytes.len().saturating_add(chunk.len()) > MAX_STORE_DETAIL_BYTES {
                                ok_size = false;
                                break;
                            }
                            bytes.extend_from_slice(&chunk);
                        }
                        if ok_size {
                            if let Ok(body) = String::from_utf8(bytes) {
                                let base = fastest_base_lock().read().ok().and_then(|g| g.clone());
                                fetched_body = Some((body, base));
                            }
                        }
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
