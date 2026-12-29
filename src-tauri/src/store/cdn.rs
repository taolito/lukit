use std::collections::HashSet;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock, RwLock};
use std::time::Duration;

use crate::paths::LukitPaths;

use super::media_cache;
use super::types::{
    DiskStoreCatalog, StoreCatalogResponse, StoreFetchError, StorePluginDetail, StorePluginEntry,
    StorePluginView, CDN_STAGGER_MS, OFFICIAL_STORE_BASES,
};

const MAX_CDN_JSON_BYTES: usize = 8 * 1024 * 1024;

async fn read_bounded_response_text(
    mut resp: reqwest::Response,
    max_bytes: usize,
) -> Result<String, String> {
    if let Some(cl) = resp.content_length() {
        if cl > max_bytes as u64 {
            return Err(format!("响应体超过 {} MB 上限", max_bytes / (1024 * 1024)));
        }
    }
    let mut buf = Vec::new();
    while let Some(chunk) = resp
        .chunk()
        .await
        .map_err(|e| format!("读取响应内容失败: {e}"))?
    {
        if buf.len().saturating_add(chunk.len()) > max_bytes {
            return Err(format!("响应体超过 {} MB 上限", max_bytes / (1024 * 1024)));
        }
        buf.extend_from_slice(&chunk);
    }
    String::from_utf8(buf).map_err(|e| format!("响应内容非合法 UTF-8: {e}"))
}

static SHARED_STORE_HTTP_CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
static FASTEST_STORE_BASE: OnceLock<RwLock<Option<String>>> = OnceLock::new();

pub(crate) fn shared_http_client() -> &'static reqwest::Client {
    SHARED_STORE_HTTP_CLIENT.get_or_init(|| {
        let redirect_policy = reqwest::redirect::Policy::custom(|attempt| {
            if attempt.previous().len() >= 5 {
                return attempt.error("重定向次数超出上限（最多 5 次）");
            }
            if !super::installer::is_safe_https_download_url(attempt.url().as_str()) {
                return attempt.error("已拦截跳转到非公网 HTTPS 地址的重定向");
            }
            attempt.follow()
        });
        reqwest::Client::builder()
            .redirect(redirect_policy)
            .timeout(Duration::from_secs(15))
            .pool_max_idle_per_host(6)
            .user_agent("Lukit-Desktop/0.1")
            .build()
            .unwrap_or_else(|_| {
                reqwest::Client::builder()
                    .redirect(reqwest::redirect::Policy::none())
                    .timeout(Duration::from_secs(15))
                    .build()
                    .expect("failed to build fallback reqwest client")
            })
    })
}

pub(super) fn fastest_base_lock() -> &'static RwLock<Option<String>> {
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

pub(super) fn remember_fastest_base(base: &str) {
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

fn normalize_entry_for_client(
    mut entry: StorePluginEntry,
    active_base: Option<&str>,
) -> StorePluginEntry {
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

pub(super) fn normalize_detail_for_client(
    mut detail: StorePluginDetail,
    active_base: Option<&str>,
) -> StorePluginDetail {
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

pub(super) fn build_catalog_response(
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

pub(super) fn load_disk_catalog(paths: &LukitPaths) -> Option<DiskStoreCatalog> {
    let raw = fs::read_to_string(disk_catalog_path(paths)).ok()?;
    serde_json::from_str::<DiskStoreCatalog>(&raw).ok()
}

pub(super) fn save_disk_catalog(paths: &LukitPaths, catalog: &DiskStoreCatalog) {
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
                                match read_bounded_response_text(ok_resp, MAX_CDN_JSON_BYTES).await {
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
                                        last_err = err;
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
