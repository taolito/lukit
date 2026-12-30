//! 云同步全协议连通性检测（WebDAV / Git Smart HTTP / S3 SigV4）。
//!
//! 直接使用用户当前表单中的未保存 `WebDavConfig` 进行即时探测，返回结构化诊断信息
//! （协议、HTTP 状态码、耗时、可读文案、远端同步文件是否存在），便于设置页提供清晰反馈。

use std::time::{Instant, SystemTime, UNIX_EPOCH};

use reqwest::Method;
use ring::hmac;
use serde::Serialize;
use sha2::{Digest, Sha256};

use crate::config::WebDavConfig;

use super::webdav::{apply_basic_auth, build_http_client, resolve_remote_urls};

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncConnectionTestResult {
    pub ok: bool,
    pub protocol: String,
    pub status_code: Option<u16>,
    pub latency_ms: u64,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub remote_exists: Option<bool>,
}

fn fail(protocol: &str, latency_ms: u64, status_code: Option<u16>, message: impl Into<String>, detail: Option<String>) -> SyncConnectionTestResult {
    SyncConnectionTestResult {
        ok: false,
        protocol: protocol.to_string(),
        status_code,
        latency_ms,
        message: message.into(),
        detail,
        remote_exists: None,
    }
}

fn friendly_network_error(err: &reqwest::Error) -> String {
    if err.is_timeout() {
        return "连接超时，请检查网络、代理设置或服务器地址".to_string();
    }
    if err.is_connect() {
        return "无法连接到目标服务器，请核对域名/端口或代理配置".to_string();
    }
    format!("网络请求失败：{err}")
}

/// 根据配置中的 `protocol`（webdav / git / s3）执行对应的远端连通性与鉴权测试
pub async fn test_sync_connection(cfg: &WebDavConfig) -> SyncConnectionTestResult {
    let proto = cfg.protocol.trim().to_ascii_lowercase();
    match proto.as_str() {
        "git" => test_git_connection(cfg).await,
        "s3" => test_s3_connection(cfg).await,
        _ => test_webdav_connection_structured(cfg).await,
    }
}

async fn test_webdav_connection_structured(cfg: &WebDavConfig) -> SyncConnectionTestResult {
    let started = Instant::now();
    let base = cfg.url.trim();
    if !(base.starts_with("https://") || base.starts_with("http://")) {
        return fail(
            "webdav",
            0,
            None,
            "请先填写有效的 WebDAV 服务器地址（http:// 或 https://）",
            None,
        );
    }

    let client = match build_http_client() {
        Ok(c) => c,
        Err(e) => return fail("webdav", started.elapsed().as_millis() as u64, None, e.to_string(), None),
    };

    let propfind = match Method::from_bytes(b"PROPFIND") {
        Ok(m) => m,
        Err(e) => {
            return fail(
                "webdav",
                started.elapsed().as_millis() as u64,
                None,
                format!("构造 PROPFIND 请求失败：{e}"),
                None,
            );
        }
    };

    let resp = match apply_basic_auth(client.request(propfind, base).header("Depth", "0"), cfg)
        .send()
        .await
    {
        Ok(r) => r,
        Err(e) => {
            return fail(
                "webdav",
                started.elapsed().as_millis() as u64,
                None,
                friendly_network_error(&e),
                None,
            );
        }
    };

    let mut code = resp.status().as_u16();
    // 部分极简 WebDAV 网关在根路径不支持 PROPFIND，退回 OPTIONS 探活鉴权
    if code == 405 || code == 501 {
        if let Ok(opt_resp) = apply_basic_auth(client.request(Method::OPTIONS, base), cfg)
            .send()
            .await
        {
            code = opt_resp.status().as_u16();
        }
    }

    let latency_ms = started.elapsed().as_millis() as u64;
    if code == 401 || code == 403 {
        return fail(
            "webdav",
            latency_ms,
            Some(code),
            format!("认证失败 (HTTP {code})，请检查账号或应用专用密码"),
            None,
        );
    }
    if code == 404 {
        return fail(
            "webdav",
            latency_ms,
            Some(code),
            "服务器地址返回 404，请确认 WebDAV 根路径是否正确（如坚果云为 https://dav.jianguoyun.com/dav/）",
            None,
        );
    }
    if !((200..300).contains(&code) || code == 207) {
        return fail(
            "webdav",
            latency_ms,
            Some(code),
            format!("WebDAV 服务器返回异常状态码 (HTTP {code})"),
            None,
        );
    }

    // 顺带探测远端同步文件是否已存在（非致命）
    let mut remote_exists = None;
    let mut detail = None;
    if let Ok((_, remote_url)) = resolve_remote_urls(&cfg.url, &cfg.sync_folder, &cfg.remote_path) {
        if let Ok(head_resp) = apply_basic_auth(client.head(&remote_url), cfg).send().await {
            let hc = head_resp.status().as_u16();
            if (200..300).contains(&hc) {
                remote_exists = Some(true);
                detail = Some("已检测到云端同步备份，可直接执行双向合并同步".to_string());
            } else if hc == 404 || hc == 409 {
                remote_exists = Some(false);
                detail = Some("尚未创建远端同步文件，首次同步时将自动创建目录与备份".to_string());
            }
        }
    }

    SyncConnectionTestResult {
        ok: true,
        protocol: "webdav".to_string(),
        status_code: Some(code),
        latency_ms,
        message: format!("WebDAV 连接成功 (HTTP {code} · {latency_ms} ms)"),
        detail,
        remote_exists,
    }
}

/// 规范化 Git 仓库 HTTP 发现地址：`https://host/user/repo[.git]` → `https://host/user/repo.git/info/refs?service=git-upload-pack`
pub(crate) fn build_git_discovery_url(raw_repo: &str) -> Option<String> {
    let trimmed = raw_repo.trim().trim_end_matches('/');
    if !(trimmed.starts_with("https://") || trimmed.starts_with("http://")) {
        return None;
    }
    let with_git = if trimmed.ends_with(".git") {
        trimmed.to_string()
    } else {
        format!("{trimmed}.git")
    };
    Some(format!("{with_git}/info/refs?service=git-upload-pack"))
}

/// 解析 Git Smart HTTP `info/refs` 响应体，判断目标分支是否存在
pub(crate) fn git_refs_contains_branch(body: &str, branch: &str) -> bool {
    let clean = branch.trim();
    if clean.is_empty() {
        return false;
    }
    let needle = format!("refs/heads/{clean}");
    body.lines().any(|line| {
        // pkt-line 格式如 `003e<sha> refs/heads/main\0...` 或 `003e<sha> refs/heads/main`
        line.split('\0')
            .next()
            .map(|head| head.ends_with(&needle) || head.contains(&format!(" {needle}")))
            .unwrap_or(false)
    })
}

async fn test_git_connection(cfg: &WebDavConfig) -> SyncConnectionTestResult {
    let started = Instant::now();
    let Some(discovery_url) = build_git_discovery_url(&cfg.git_repo_url) else {
        return fail(
            "git",
            0,
            None,
            "请先填写有效的 Git HTTPS 仓库地址（https://...）",
            None,
        );
    };
    let branch = {
        let b = cfg.git_branch.trim();
        if b.is_empty() { "main" } else { b }
    };

    let client = match build_http_client() {
        Ok(c) => c,
        Err(e) => return fail("git", started.elapsed().as_millis() as u64, None, e.to_string(), None),
    };

    let mut req = client
        .get(&discovery_url)
        .header("Accept", "application/x-git-upload-pack-advertisement");
    let token = cfg.git_token.trim();
    if !token.is_empty() {
        // GitHub / GitLab / Gitee / Gitea Smart HTTP 均原生兼容 Basic Auth (`x-access-token:<PAT>`)
        req = req.basic_auth("x-access-token", Some(token));
    }

    let resp = match req.send().await {
        Ok(r) => r,
        Err(e) => {
            return fail(
                "git",
                started.elapsed().as_millis() as u64,
                None,
                friendly_network_error(&e),
                None,
            );
        }
    };

    let code = resp.status().as_u16();
    let latency_ms = started.elapsed().as_millis() as u64;
    if code == 401 || code == 403 {
        return fail(
            "git",
            latency_ms,
            Some(code),
            format!("Git 仓库认证失败 (HTTP {code})，请检查 Personal Access Token 权限"),
            None,
        );
    }
    if code == 404 {
        return fail(
            "git",
            latency_ms,
            Some(code),
            "未找到目标 Git 仓库 (HTTP 404)，私有仓库请先填写 Access Token",
            None,
        );
    }
    if !(200..300).contains(&code) {
        return fail(
            "git",
            latency_ms,
            Some(code),
            format!("Git 服务器返回异常状态码 (HTTP {code})"),
            None,
        );
    }

    let body = resp.text().await.unwrap_or_default();
    let has_branch = git_refs_contains_branch(&body, branch);
    let detail = if has_branch {
        Some(format!("仓库可达且已确认分支「{branch}」存在"))
    } else {
        Some(format!(
            "仓库鉴权成功，但暂未发现分支「{branch}」（可能是空仓库或分支名不同）"
        ))
    };

    SyncConnectionTestResult {
        ok: true,
        protocol: "git".to_string(),
        status_code: Some(code),
        latency_ms,
        message: format!("Git 仓库连接成功 (HTTP {code} · {latency_ms} ms)"),
        detail,
        remote_exists: Some(has_branch),
    }
}

/// 将 Unix 秒格式化为 AWS SigV4 所需的 `(YYYYMMDD, YYYYMMDDTHHMMSSZ)`（纯整数算法，零外部 chrono 依赖）
pub(crate) fn format_amz_timestamps(unix_secs: u64) -> (String, String) {
    let days = (unix_secs / 86_400) as i64;
    let secs_of_day = unix_secs % 86_400;
    let hour = secs_of_day / 3600;
    let minute = (secs_of_day % 3600) / 60;
    let second = secs_of_day % 60;

    // Howard Hinnant civil-from-days 算法（1970-01-01 为 0）
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + if m <= 2 { 1 } else { 0 };

    let date_stamp = format!("{year:04}{m:02}{d:02}");
    let amz_date = format!("{date_stamp}T{hour:02}{minute:02}{second:02}Z");
    (date_stamp, amz_date)
}

fn sha256_hex(data: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(data);
    hex::encode(hasher.finalize())
}

fn hmac_sha256(key: &[u8], data: &[u8]) -> Vec<u8> {
    let k = hmac::Key::new(hmac::HMAC_SHA256, key);
    hmac::sign(&k, data).as_ref().to_vec()
}

/// 生成 S3 `HEAD` 请求所需的 AWS Signature Version 4 `Authorization` 请求头
pub(crate) fn build_s3_sigv4_authorization(
    method: &str,
    host: &str,
    canonical_uri: &str,
    region: &str,
    access_key: &str,
    secret_key: &str,
    date_stamp: &str,
    amz_date: &str,
) -> (String, String) {
    let payload_hash = sha256_hex(b"");
    let canonical_headers = format!(
        "host:{host}\nx-amz-content-sha256:{payload_hash}\nx-amz-date:{amz_date}\n"
    );
    let signed_headers = "host;x-amz-content-sha256;x-amz-date";
    let canonical_request = format!(
        "{method}\n{canonical_uri}\n\n{canonical_headers}\n{signed_headers}\n{payload_hash}"
    );
    let credential_scope = format!("{date_stamp}/{region}/s3/aws4_request");
    let string_to_sign = format!(
        "AWS4-HMAC-SHA256\n{amz_date}\n{credential_scope}\n{}",
        sha256_hex(canonical_request.as_bytes())
    );

    let k_date = hmac_sha256(format!("AWS4{secret_key}").as_bytes(), date_stamp.as_bytes());
    let k_region = hmac_sha256(&k_date, region.as_bytes());
    let k_service = hmac_sha256(&k_region, b"s3");
    let k_signing = hmac_sha256(&k_service, b"aws4_request");
    let signature = hex::encode(hmac_sha256(&k_signing, string_to_sign.as_bytes()));

    let authorization = format!(
        "AWS4-HMAC-SHA256 Credential={access_key}/{credential_scope}, SignedHeaders={signed_headers}, Signature={signature}"
    );
    (authorization, payload_hash)
}

async fn test_s3_connection(cfg: &WebDavConfig) -> SyncConnectionTestResult {
    let started = Instant::now();
    let endpoint = cfg.s3_endpoint.trim().trim_end_matches('/');
    let bucket = cfg.s3_bucket.trim().trim_matches('/');
    let region = {
        let r = cfg.s3_region.trim();
        if r.is_empty() { "auto" } else { r }
    };
    let access_key = cfg.s3_access_key.trim();
    let secret_key = cfg.s3_secret_key.trim();

    if !(endpoint.starts_with("https://") || endpoint.starts_with("http://")) {
        return fail("s3", 0, None, "请先填写有效的 S3 Endpoint 地址（https://...）", None);
    }
    if bucket.is_empty() {
        return fail("s3", 0, None, "请先填写存储桶（Bucket）名称", None);
    }
    if access_key.is_empty() || secret_key.is_empty() {
        return fail("s3", 0, None, "请先填写 Access Key 与 Secret Key", None);
    }

    let parsed = match reqwest::Url::parse(endpoint) {
        Ok(u) => u,
        Err(e) => return fail("s3", 0, None, format!("S3 Endpoint 格式无效：{e}"), None),
    };
    let Some(host_str) = parsed.host_str() else {
        return fail("s3", 0, None, "S3 Endpoint 缺少有效主机名", None);
    };
    let host_header = match parsed.port() {
        Some(port) => format!("{host_str}:{port}"),
        None => host_str.to_string(),
    };

    let base_path = parsed.path().trim_end_matches('/');
    let canonical_uri = if base_path.is_empty() || base_path == "/" {
        format!("/{bucket}")
    } else {
        format!("{base_path}/{bucket}")
    };
    let request_url = format!("{endpoint}/{bucket}");

    let unix_secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let (date_stamp, amz_date) = format_amz_timestamps(unix_secs);
    let (authorization, payload_hash) = build_s3_sigv4_authorization(
        "HEAD",
        &host_header,
        &canonical_uri,
        region,
        access_key,
        secret_key,
        &date_stamp,
        &amz_date,
    );

    let client = match build_http_client() {
        Ok(c) => c,
        Err(e) => return fail("s3", started.elapsed().as_millis() as u64, None, e.to_string(), None),
    };

    let resp = match client
        .head(&request_url)
        .header("x-amz-date", &amz_date)
        .header("x-amz-content-sha256", &payload_hash)
        .header("Authorization", &authorization)
        .send()
        .await
    {
        Ok(r) => r,
        Err(e) => {
            return fail(
                "s3",
                started.elapsed().as_millis() as u64,
                None,
                friendly_network_error(&e),
                None,
            );
        }
    };

    let code = resp.status().as_u16();
    let latency_ms = started.elapsed().as_millis() as u64;
    if (200..300).contains(&code) {
        return SyncConnectionTestResult {
            ok: true,
            protocol: "s3".to_string(),
            status_code: Some(code),
            latency_ms,
            message: format!("S3 存储桶连接成功 (HTTP {code} · {latency_ms} ms)"),
            detail: Some(format!("存储桶「{bucket}」鉴权通过且可访问（Region: {region}）")),
            remote_exists: Some(true),
        };
    }
    if code == 403 {
        return fail(
            "s3",
            latency_ms,
            Some(code),
            "S3 签名或权限校验失败 (HTTP 403)，请核对 Access Key / Secret Key 与 Region",
            None,
        );
    }
    if code == 404 {
        return fail(
            "s3",
            latency_ms,
            Some(code),
            format!("存储桶「{bucket}」不存在 (HTTP 404)，请核对 Bucket 名称与 Endpoint"),
            None,
        );
    }
    if code == 301 {
        return fail(
            "s3",
            latency_ms,
            Some(code),
            format!("存储桶 Region 不匹配 (HTTP 301)，请核对 Region 配置（当前：{region}）"),
            None,
        );
    }
    fail(
        "s3",
        latency_ms,
        Some(code),
        format!("S3 服务端返回异常状态码 (HTTP {code})"),
        None,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_format_amz_timestamps_known_dates() {
        assert_eq!(
            format_amz_timestamps(0),
            ("19700101".to_string(), "19700101T000000Z".to_string())
        );
        // 2013-05-24T00:00:00Z (AWS SigV4 官方测试向量日期)
        assert_eq!(
            format_amz_timestamps(1_369_353_600),
            ("20130524".to_string(), "20130524T000000Z".to_string())
        );
        // 2024-02-29T15:30:45Z (闰年校验)
        assert_eq!(
            format_amz_timestamps(1_709_220_645),
            ("20240229".to_string(), "20240229T153045Z".to_string())
        );
    }

    #[test]
    fn test_s3_sigv4_authorization_is_deterministic_and_well_formed() {
        let (auth, hash) = build_s3_sigv4_authorization(
            "HEAD",
            "example.r2.cloudflarestorage.com",
            "/lukit-backup",
            "auto",
            "AKIAEXAMPLE",
            "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY",
            "20261230",
            "20261230T080000Z",
        );
        assert_eq!(
            hash,
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert!(auth.starts_with(
            "AWS4-HMAC-SHA256 Credential=AKIAEXAMPLE/20261230/auto/s3/aws4_request, SignedHeaders=host;x-amz-content-sha256;x-amz-date, Signature="
        ));
        let sig = auth.rsplit("Signature=").next().unwrap_or("");
        assert_eq!(sig.len(), 64);
    }

    #[test]
    fn test_git_discovery_url_and_branch_parser() {
        assert_eq!(
            build_git_discovery_url("https://github.com/taolito/lukit-sync/"),
            Some("https://github.com/taolito/lukit-sync.git/info/refs?service=git-upload-pack".to_string())
        );
        assert_eq!(
            build_git_discovery_url("https://github.com/taolito/lukit-sync.git"),
            Some("https://github.com/taolito/lukit-sync.git/info/refs?service=git-upload-pack".to_string())
        );
        assert_eq!(build_git_discovery_url("git@github.com:taolito/sync.git"), None);

        let sample = "001e# service=git-upload-pack\n00000088abc123 refs/heads/main\0multi_ack\n003edef456 refs/heads/dev\n0000";
        assert!(git_refs_contains_branch(sample, "main"));
        assert!(git_refs_contains_branch(sample, "dev"));
        assert!(!git_refs_contains_branch(sample, "master"));
    }
}
