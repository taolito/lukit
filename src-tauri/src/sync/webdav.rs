use std::time::Duration;

use reqwest::Method;

use crate::config::{save_config, save_enabled_plugins, LukitConfig, WebDavConfig};
use crate::error::{LukitError, LukitResult};
use crate::paths::LukitPaths;

use super::merge::merge_sync_bundles;
use super::plugin_data::{
    auto_install_missing_plugins, build_local_bundle, delete_plugin_sync_data,
    restore_all_plugin_sync_data,
};
use super::types::{
    apply_syncable_config, compute_bundle_content_hash, load_sync_base, max_plugin_sync_bytes,
    now_unix_secs, save_pre_pull_backup, save_sync_base, SyncBundle, SyncReport,
};

const MAX_WEBDAV_BUNDLE_BYTES: usize = 32 * 1024 * 1024;

async fn read_bounded_response_bytes(
    mut resp: reqwest::Response,
    max_bytes: usize,
) -> LukitResult<Vec<u8>> {
    if let Some(cl) = resp.content_length() {
        if cl > max_bytes as u64 {
            return Err(LukitError::SyncError(format!(
                "云端同步包体积过大（超过 {} MB 安全上限）",
                max_bytes / (1024 * 1024)
            )));
        }
    }
    let mut out = Vec::new();
    while let Some(chunk) = resp.chunk().await? {
        if out.len().saturating_add(chunk.len()) > max_bytes {
            return Err(LukitError::SyncError(format!(
                "云端同步包体积过大（超过 {} MB 安全上限）",
                max_bytes / (1024 * 1024)
            )));
        }
        out.extend_from_slice(&chunk);
    }
    Ok(out)
}

pub fn sanitize_sync_folder(raw: &str) -> String {
    let normalized = raw.replace('\\', "/");
    let segments: Vec<&str> = normalized
        .split('/')
        .map(str::trim)
        .filter(|s| !s.is_empty() && *s != "." && *s != "..")
        .collect();
    if segments.is_empty() {
        "lukit".to_string()
    } else {
        segments.join("/")
    }
}

/// 解析云端专用同步目录路径列表（用于自动 MKCOL 建目录）及最终同步文件 URL
pub fn resolve_remote_urls(
    base_url: &str,
    sync_folder: &str,
    remote_path: &str,
) -> LukitResult<(Vec<String>, String)> {
    let base = base_url.trim().trim_end_matches('/');
    if !(base.starts_with("https://") || base.starts_with("http://")) {
        return Err(LukitError::SyncError(
            "WebDAV 服务器地址必须以 http:// 或 https:// 开头".to_string(),
        ));
    }

    let folder = sanitize_sync_folder(sync_folder);
    let file_name = remote_path
        .trim()
        .trim_start_matches('/')
        .rsplit('/')
        .next()
        .filter(|s| !s.is_empty())
        .unwrap_or("lukit-sync.json");

    // 若用户已在基础 URL 末尾填了同名文件夹（如 .../dav/lukit），避免重复拼出 /lukit/lukit
    let suffix = format!("/{folder}");
    let (folder_urls, folder_root) =
        if base.to_ascii_lowercase().ends_with(&suffix.to_ascii_lowercase()) {
            (vec![format!("{base}/")], base.to_string())
        } else {
            let mut urls = Vec::new();
            let mut cur = base.to_string();
            for seg in folder.split('/') {
                cur = format!("{cur}/{seg}");
                urls.push(format!("{cur}/"));
            }
            (urls, cur)
        };

    Ok((folder_urls, format!("{folder_root}/{file_name}")))
}

fn apply_basic_auth(
    req: reqwest::RequestBuilder,
    cfg: &WebDavConfig,
) -> reqwest::RequestBuilder {
    let user = cfg.username.trim();
    if user.is_empty() {
        req
    } else {
        req.basic_auth(user, Some(cfg.password.as_str()))
    }
}

async fn ensure_remote_folders(
    client: &reqwest::Client,
    cfg: &WebDavConfig,
    folder_urls: &[String],
) -> LukitResult<()> {
    let mkcol = Method::from_bytes(b"MKCOL")
        .map_err(|e| LukitError::SyncError(format!("构造 MKCOL 方法失败: {e}")))?;

    for dir_url in folder_urls {
        let req = apply_basic_auth(client.request(mkcol.clone(), dir_url), cfg);
        let resp = req.send().await?;
        let code = resp.status().as_u16();
        // 201 Created / 200 / 204 / 405 Method Not Allowed（目录已存在）均视为正常
        if !(resp.status().is_success() || code == 405 || code == 301 || code == 302) {
            return Err(LukitError::SyncError(format!(
                "创建云端同步目录失败 (HTTP {code}): {dir_url}"
            )));
        }
    }
    Ok(())
}

fn build_http_client() -> LukitResult<reqwest::Client> {
    static SHARED_SYNC_CLIENT: std::sync::OnceLock<reqwest::Client> = std::sync::OnceLock::new();
    if let Some(client) = SHARED_SYNC_CLIENT.get() {
        return Ok(client.clone());
    }
    let built = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .pool_idle_timeout(Duration::from_secs(90))
        .user_agent("Lukit-WebDAV-Sync/0.1")
        .build()
        .map_err(LukitError::Network)?;
    Ok(SHARED_SYNC_CLIENT.get_or_init(|| built).clone())
}

/// 测试 WebDAV 连接与鉴权是否可用
pub async fn test_webdav_connection(cfg: &WebDavConfig) -> LukitResult<String> {
    let base = cfg.url.trim();
    if !(base.starts_with("https://") || base.starts_with("http://")) {
        return Err(LukitError::SyncError(
            "请先填写有效的 WebDAV 服务器地址（http:// 或 https://）".to_string(),
        ));
    }
    let client = build_http_client()?;
    let propfind = Method::from_bytes(b"PROPFIND")
        .map_err(|e| LukitError::SyncError(format!("构造 PROPFIND 方法失败: {e}")))?;

    let req = apply_basic_auth(client.request(propfind, base).header("Depth", "0"), cfg);

    let resp = req.send().await?;
    let status = resp.status();
    if status.is_success() || status.as_u16() == 207 {
        return Ok(format!("连接成功 (HTTP {})", status.as_u16()));
    }
    if status.as_u16() == 401 || status.as_u16() == 403 {
        return Err(LukitError::SyncError(format!(
            "认证失败 (HTTP {})，请检查用户名或应用专用密码",
            status.as_u16()
        )));
    }
    Err(LukitError::SyncError(format!(
        "WebDAV 服务器返回异常状态码: HTTP {}",
        status.as_u16()
    )))
}

fn extract_etag(headers: &reqwest::header::HeaderMap) -> Option<String> {
    headers
        .get(reqwest::header::ETAG)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

async fn send_put_request(
    client: &reqwest::Client,
    cfg: &WebDavConfig,
    remote_url: &str,
    body: Vec<u8>,
) -> LukitResult<reqwest::Response> {
    let req = apply_basic_auth(
        client
            .put(remote_url)
            .header("Content-Type", "application/json; charset=utf-8")
            .body(body),
        cfg,
    );
    Ok(req.send().await?)
}

async fn put_bundle_with_mkcol(
    client: &reqwest::Client,
    cfg: &WebDavConfig,
    folder_urls: &[String],
    remote_url: &str,
    bundle: &SyncBundle,
) -> LukitResult<(usize, Option<String>)> {
    let body = serde_json::to_vec(bundle)?;
    let total_bytes = body.len();

    let mut resp = send_put_request(client, cfg, remote_url, body.clone()).await?;
    let code = resp.status().as_u16();
    if code == 404 || code == 409 {
        ensure_remote_folders(client, cfg, folder_urls).await?;
        resp = send_put_request(client, cfg, remote_url, body).await?;
    }

    let status = resp.status();
    if !status.is_success() {
        return Err(LukitError::SyncError(format!(
            "上传同步失败 (HTTP {})，请确认目录存在且具有写入权限",
            status.as_u16()
        )));
    }
    let etag = extract_etag(resp.headers()).or_else(|| cfg.last_sync_etag.clone());
    Ok((total_bytes, etag))
}

/// 智能双向同步：对比本地与云端配置，执行字段级三方合并、自动补装缺失插件，并在有变更时推送到云端
pub async fn smart_sync_bundle(
    paths: &LukitPaths,
    current_cfg: &LukitConfig,
) -> LukitResult<(LukitConfig, SyncReport)> {
    let (folder_urls, remote_url) = resolve_remote_urls(
        &current_cfg.webdav.url,
        &current_cfg.webdav.sync_folder,
        &current_cfg.webdav.remote_path,
    )?;
    let max_bytes = max_plugin_sync_bytes(current_cfg);
    let synced_at = now_unix_secs();

    let local_bundle = build_local_bundle(paths, current_cfg, synced_at)?;
    let local_hash = compute_bundle_content_hash(&local_bundle)?;
    let client = build_http_client()?;

    let mut get_req = apply_basic_auth(client.get(&remote_url), &current_cfg.webdav);
    if let Some(etag) = current_cfg.webdav.last_sync_etag.as_deref() {
        get_req = get_req.header(reqwest::header::IF_NONE_MATCH, etag);
    }

    let resp = get_req.send().await?;
    let status = resp.status();
    let code = status.as_u16();

    // 情况 1：云端未变（304 Not Modified）
    if code == 304 {
        let (auto_installed, still_missing) =
            auto_install_missing_plugins(paths, &local_bundle.enabled_plugins).await;
        let local_changed = current_cfg.webdav.last_sync_hash.as_deref() != Some(local_hash.as_str());

        if !local_changed {
            if !paths.sync_base_path().exists() {
                save_sync_base(paths, &local_bundle);
            }
            let mut next_cfg = current_cfg.clone();
            next_cfg.webdav.last_sync_at = Some(synced_at);
            next_cfg.webdav.last_sync_hash = Some(local_hash.clone());
            save_config(paths, &next_cfg)?;

            return Ok((
                next_cfg,
                SyncReport {
                    synced_at,
                    plugin_count: local_bundle.plugin_sync_data.len(),
                    total_bytes: 0,
                    remote_url,
                    skipped: auto_installed.is_empty(),
                    local_updated: false,
                    remote_pushed: false,
                    merged_fields: 0,
                    content_hash: local_hash,
                    etag: current_cfg.webdav.last_sync_etag.clone(),
                    auto_installed_plugins: auto_installed,
                    missing_plugins: still_missing,
                },
            ));
        }

        // 云端未变但本地有改动 -> 直接推送本地
        let mut push_bundle = local_bundle;
        push_bundle.updated_at = synced_at;
        let (total_bytes, new_etag) =
            put_bundle_with_mkcol(&client, &current_cfg.webdav, &folder_urls, &remote_url, &push_bundle)
                .await?;
        save_sync_base(paths, &push_bundle);

        let mut next_cfg = current_cfg.clone();
        next_cfg.webdav.last_sync_at = Some(synced_at);
        next_cfg.webdav.last_sync_hash = Some(local_hash.clone());
        if new_etag.is_some() {
            next_cfg.webdav.last_sync_etag = new_etag.clone();
        }
        save_config(paths, &next_cfg)?;

        return Ok((
            next_cfg,
            SyncReport {
                synced_at,
                plugin_count: push_bundle.plugin_sync_data.len(),
                total_bytes,
                remote_url,
                skipped: false,
                local_updated: false,
                remote_pushed: true,
                merged_fields: 0,
                content_hash: local_hash,
                etag: new_etag,
                auto_installed_plugins: auto_installed,
                missing_plugins: still_missing,
            },
        ));
    }

    // 情况 2：云端尚无同步文件（404）-> 首次推送本地配置
    if code == 404 {
        let mut push_bundle = local_bundle;
        push_bundle.updated_at = synced_at;
        let (total_bytes, new_etag) =
            put_bundle_with_mkcol(&client, &current_cfg.webdav, &folder_urls, &remote_url, &push_bundle)
                .await?;
        save_sync_base(paths, &push_bundle);

        let (auto_installed, still_missing) =
            auto_install_missing_plugins(paths, &push_bundle.enabled_plugins).await;

        let mut next_cfg = current_cfg.clone();
        next_cfg.webdav.last_sync_at = Some(synced_at);
        next_cfg.webdav.last_sync_hash = Some(local_hash.clone());
        if new_etag.is_some() {
            next_cfg.webdav.last_sync_etag = new_etag.clone();
        }
        save_config(paths, &next_cfg)?;

        return Ok((
            next_cfg,
            SyncReport {
                synced_at,
                plugin_count: push_bundle.plugin_sync_data.len(),
                total_bytes,
                remote_url,
                skipped: false,
                local_updated: false,
                remote_pushed: true,
                merged_fields: 0,
                content_hash: local_hash,
                etag: new_etag,
                auto_installed_plugins: auto_installed,
                missing_plugins: still_missing,
            },
        ));
    }

    if !status.is_success() {
        return Err(LukitError::SyncError(format!(
            "检查云端同步配置失败 (HTTP {})",
            code
        )));
    }

    // 情况 3：成功拉取云端同步包 -> 对比哈希并在有差异时执行字段级三方合并
    let remote_etag = extract_etag(resp.headers());
    let raw_bytes = read_bounded_response_bytes(resp, MAX_WEBDAV_BUNDLE_BYTES).await?;
    let remote_bundle: SyncBundle = serde_json::from_slice(&raw_bytes)
        .map_err(|e| LukitError::SyncError(format!("解析云端同步包失败: {e}")))?;
    let remote_hash = compute_bundle_content_hash(&remote_bundle)?;

    if remote_hash == local_hash {
        save_sync_base(paths, &local_bundle);
        let (auto_installed, still_missing) =
            auto_install_missing_plugins(paths, &local_bundle.enabled_plugins).await;

        let mut next_cfg = current_cfg.clone();
        next_cfg.webdav.last_sync_at = Some(synced_at);
        next_cfg.webdav.last_sync_hash = Some(local_hash.clone());
        if remote_etag.is_some() {
            next_cfg.webdav.last_sync_etag = remote_etag.clone();
        }
        save_config(paths, &next_cfg)?;

        return Ok((
            next_cfg,
            SyncReport {
                synced_at,
                plugin_count: local_bundle.plugin_sync_data.len(),
                total_bytes: raw_bytes.len(),
                remote_url,
                skipped: auto_installed.is_empty(),
                local_updated: false,
                remote_pushed: false,
                merged_fields: 0,
                content_hash: local_hash,
                etag: remote_etag,
                auto_installed_plugins: auto_installed,
                missing_plugins: still_missing,
            },
        ));
    }

    let base_bundle = load_sync_base(paths);
    let (merged_bundle, merged_fields) =
        merge_sync_bundles(base_bundle.as_ref(), &local_bundle, &remote_bundle, synced_at);
    let merged_hash = compute_bundle_content_hash(&merged_bundle)?;

    let local_updated = merged_hash != local_hash;
    let remote_pushed = merged_hash != remote_hash;

    let mut next_cfg = if local_updated {
        save_pre_pull_backup(paths, current_cfg, synced_at);
        let applied = apply_syncable_config(current_cfg, &merged_bundle.config);
        save_enabled_plugins(paths, &merged_bundle.enabled_plugins)?;
        restore_all_plugin_sync_data(paths, &merged_bundle.plugin_sync_data, max_bytes)?;
        // 清理合并结果中已移除的插件同步数据
        for old_pid in local_bundle.plugin_sync_data.keys() {
            if !merged_bundle.plugin_sync_data.contains_key(old_pid) {
                let _ = delete_plugin_sync_data(paths, old_pid);
            }
        }
        applied
    } else {
        current_cfg.clone()
    };

    let (auto_installed, still_missing) =
        auto_install_missing_plugins(paths, &merged_bundle.enabled_plugins).await;

    let (total_bytes, final_etag) = if remote_pushed {
        put_bundle_with_mkcol(
            &client,
            &current_cfg.webdav,
            &folder_urls,
            &remote_url,
            &merged_bundle,
        )
        .await?
    } else {
        (raw_bytes.len(), remote_etag)
    };

    save_sync_base(paths, &merged_bundle);

    next_cfg.webdav.last_sync_at = Some(synced_at);
    next_cfg.webdav.last_sync_hash = Some(merged_hash.clone());
    if final_etag.is_some() {
        next_cfg.webdav.last_sync_etag = final_etag.clone();
    }
    save_config(paths, &next_cfg)?;

    Ok((
        next_cfg,
        SyncReport {
            synced_at,
            plugin_count: merged_bundle.plugin_sync_data.len(),
            total_bytes,
            remote_url,
            skipped: false,
            local_updated,
            remote_pushed,
            merged_fields,
            content_hash: merged_hash,
            etag: final_etag,
            auto_installed_plugins: auto_installed,
            missing_plugins: still_missing,
        },
    ))
}

/// 强制将本地软件配置、启用插件及插件可同步配置上传覆盖至 WebDAV
pub async fn push_sync_bundle(
    paths: &LukitPaths,
    cfg: &LukitConfig,
    force: bool,
) -> LukitResult<SyncReport> {
    let (folder_urls, remote_url) = resolve_remote_urls(
        &cfg.webdav.url,
        &cfg.webdav.sync_folder,
        &cfg.webdav.remote_path,
    )?;
    let synced_at = now_unix_secs();
    let mut bundle = build_local_bundle(paths, cfg, synced_at)?;
    bundle.updated_at = synced_at;
    let plugin_count = bundle.plugin_sync_data.len();

    let content_hash = compute_bundle_content_hash(&bundle)?;
    if !force && cfg.webdav.last_sync_hash.as_deref() == Some(content_hash.as_str()) {
        return Ok(SyncReport {
            synced_at,
            plugin_count,
            total_bytes: 0,
            remote_url,
            skipped: true,
            local_updated: false,
            remote_pushed: false,
            merged_fields: 0,
            content_hash,
            etag: cfg.webdav.last_sync_etag.clone(),
            auto_installed_plugins: Vec::new(),
            missing_plugins: Vec::new(),
        });
    }

    let client = build_http_client()?;
    let (total_bytes, etag) =
        put_bundle_with_mkcol(&client, &cfg.webdav, &folder_urls, &remote_url, &bundle).await?;
    save_sync_base(paths, &bundle);

    Ok(SyncReport {
        synced_at,
        plugin_count,
        total_bytes,
        remote_url,
        skipped: false,
        local_updated: false,
        remote_pushed: true,
        merged_fields: 0,
        content_hash,
        etag,
        auto_installed_plugins: Vec::new(),
        missing_plugins: Vec::new(),
    })
}

/// 强制从 WebDAV 拉取同步包并覆盖本地配置与插件可同步数据（保留本地 WebDAV 凭据、自动快照、自动补装缺失插件）
pub async fn pull_sync_bundle(
    paths: &LukitPaths,
    current_cfg: &LukitConfig,
) -> LukitResult<(LukitConfig, SyncReport)> {
    let (_, remote_url) = resolve_remote_urls(
        &current_cfg.webdav.url,
        &current_cfg.webdav.sync_folder,
        &current_cfg.webdav.remote_path,
    )?;
    let max_bytes = max_plugin_sync_bytes(current_cfg);

    let client = build_http_client()?;
    let req = apply_basic_auth(client.get(&remote_url), &current_cfg.webdav);

    let resp = req.send().await?;
    let status = resp.status();
    if status.as_u16() == 404 {
        return Err(LukitError::SyncError(
            "云端尚未找到同步文件，请先在一台设备上点击「立即同步」或「强制推送」".to_string(),
        ));
    }
    if !status.is_success() {
        return Err(LukitError::SyncError(format!(
            "拉取同步失败 (HTTP {})",
            status.as_u16()
        )));
    }

    let etag = extract_etag(resp.headers());
    let raw_bytes = read_bounded_response_bytes(resp, MAX_WEBDAV_BUNDLE_BYTES).await?;
    let total_bytes = raw_bytes.len();
    let bundle: SyncBundle = serde_json::from_slice(&raw_bytes)
        .map_err(|e| LukitError::SyncError(format!("解析云端同步包失败: {e}")))?;

    let content_hash = compute_bundle_content_hash(&bundle)?;
    let synced_at = now_unix_secs();

    // 覆盖本地配置前自动保留最近 3 份快照
    save_pre_pull_backup(paths, current_cfg, synced_at);

    let mut merged = apply_syncable_config(current_cfg, &bundle.config);
    merged.webdav.last_sync_at = Some(synced_at);
    merged.webdav.last_sync_hash = Some(content_hash.clone());
    merged.webdav.last_sync_etag = etag.clone();

    save_config(paths, &merged)?;
    save_enabled_plugins(paths, &bundle.enabled_plugins)?;
    let plugin_count = restore_all_plugin_sync_data(paths, &bundle.plugin_sync_data, max_bytes)?;
    save_sync_base(paths, &bundle);

    let (auto_installed, still_missing) =
        auto_install_missing_plugins(paths, &bundle.enabled_plugins).await;

    Ok((
        merged,
        SyncReport {
            synced_at,
            plugin_count,
            total_bytes,
            remote_url,
            skipped: false,
            local_updated: true,
            remote_pushed: false,
            merged_fields: 0,
            content_hash,
            etag,
            auto_installed_plugins: auto_installed,
            missing_plugins: still_missing,
        },
    ))
}
