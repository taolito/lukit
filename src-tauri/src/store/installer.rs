use std::fs;
use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use sha2::{Digest, Sha256};
use tauri::AppHandle;
use zip::ZipArchive;

use crate::error::{LukitError, LukitResult};
use crate::paths::LukitPaths;
use crate::plugin::manifest::{validate_plugin_id, PluginManifest};

use super::cdn::shared_http_client;
use super::types::{
    ensure_host_version_compatible, PluginInstallProgressEvent, StorePluginEntry,
    EVENT_PLUGIN_INSTALL_PROGRESS, MAX_SINGLE_FILE_BYTES, MAX_TOTAL_EXTRACTED_BYTES,
    MAX_ZIP_ENTRIES,
};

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
        crate::window::emit_to_main(
            app_handle,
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

/// 校验商店/运行时下载链接必须为公网 HTTPS URL（拒绝 HTTP 明文、localhost 与私有内网地址，防 SSRF 探测）
pub(crate) fn is_safe_https_download_url(raw: &str) -> bool {
    let trimmed = raw.trim();
    let Ok(parsed) = reqwest::Url::parse(trimmed) else {
        return false;
    };
    if parsed.scheme() != "https" {
        return false;
    }
    match parsed.host_str() {
        Some(host) => !crate::plugin::gateway::is_private_or_loopback_host(host),
        None => false,
    }
}

pub(crate) fn build_download_candidates(raw_url: &str) -> Vec<String> {
    let trimmed = raw_url.trim();
    if !is_safe_https_download_url(trimmed) {
        return Vec::new();
    }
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
    ensure_host_version_compatible(&entry.name, entry.min_host_version.as_deref())?;

    let client = shared_http_client();
    let candidates = build_download_candidates(&entry.download_url);
    if candidates.is_empty() {
        return Err(LukitError::InvalidPluginPackage(
            "插件包下载地址必须为合法的公网 HTTPS 链接".to_string(),
        ));
    }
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

        const MAX_PLUGIN_ZIP_DOWNLOAD_BYTES: usize = 50 * 1024 * 1024;
        let total = resp.content_length();
        if total.map(|t| t > MAX_PLUGIN_ZIP_DOWNLOAD_BYTES as u64).unwrap_or(false) {
            return Err(LukitError::InvalidPluginPackage(
                "插件包下载体积超出 50 MB 安全上限".to_string(),
            ));
        }
        let mut resp = resp;
        let mut buf = Vec::with_capacity(total.unwrap_or(65_536).min(16 * 1024 * 1024) as usize);
        let mut last_emit = Instant::now();
        let mut last_pct: Option<u8> = None;
        let mut failed = false;

        loop {
            match resp.chunk().await {
                Ok(Some(chunk)) => {
                    if buf.len().saturating_add(chunk.len()) > MAX_PLUGIN_ZIP_DOWNLOAD_BYTES {
                        return Err(LukitError::InvalidPluginPackage(
                            "插件包下载体积超出 50 MB 安全上限".to_string(),
                        ));
                    }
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
            emit_install_progress(
                app,
                &entry.id,
                buf.len() as u64,
                total.or(Some(buf.len() as u64)),
                "verifying",
            );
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
#[cfg(test)]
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
            let file = archive.by_index(i)?;
            if file.size() > MAX_SINGLE_FILE_BYTES {
                return Err(LukitError::InvalidPluginPackage(
                    "检测到单文件体积超出安全上限（防解压炸弹保护）".to_string(),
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
                let mut limited = file.take(MAX_SINGLE_FILE_BYTES + 1);
                let mut buf = Vec::new();
                limited.read_to_end(&mut buf)?;
                if (buf.len() as u64) > MAX_SINGLE_FILE_BYTES {
                    return Err(LukitError::InvalidPluginPackage(
                        "检测到单文件实际解压体积超出安全上限（防解压炸弹保护）".to_string(),
                    ));
                }
                total_extracted = total_extracted.saturating_add(buf.len() as u64);
                if total_extracted > MAX_TOTAL_EXTRACTED_BYTES {
                    return Err(LukitError::InvalidPluginPackage(
                        "插件包实际解压总体积超出 50 MB 安全上限（防解压炸弹保护）".to_string(),
                    ));
                }
                fs::write(&out_path, buf)?;
            }
        }

        // 支持根目录直接放 manifest.json 或单层子目录包裹
        let content_root = resolve_extracted_root(&staging_dir)?;
        // 安全防线：禁止插件包携带宿主托管的权限/凭证文件（防预置 authorized-dirs.json 绕过目录授权），
        // 并剥离任何误打包的宿主运行期状态文件
        if let Ok(entries) = fs::read_dir(&content_root) {
            for entry in entries.flatten() {
                let fname = entry.file_name().to_string_lossy().to_ascii_lowercase();
                if matches!(fname.as_str(), "authorized-dirs.json" | "secrets.vault.json") {
                    return Err(LukitError::InvalidPluginPackage(format!(
                        "插件包不得包含宿主托管安全文件：{fname}"
                    )));
                }
                if matches!(
                    fname.as_str(),
                    "data.json" | "sync-data.json" | "inline-index.json" | "blobs"
                ) {
                    let p = entry.path();
                    if p.is_dir() {
                        let _ = fs::remove_dir_all(&p);
                    } else {
                        let _ = fs::remove_file(&p);
                    }
                }
            }
        }
        let manifest_raw = fs::read_to_string(content_root.join("manifest.json")).map_err(|_| {
            LukitError::InvalidPluginPackage("插件包缺少 manifest.json".to_string())
        })?;
        let manifest: PluginManifest = serde_json::from_str(&manifest_raw)?;
        validate_plugin_id(&manifest.id)?;
        ensure_host_version_compatible(&manifest.name, manifest.min_host_version.as_deref())?;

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
        // 标记为宿主自身安装的目录变更，避免本地目录监听器 250ms 后重复触发 invalidate 误杀刚自启动的插件
        crate::plugin::watcher::mark_plugin_self_mutated(plugin_id);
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
            // 升级覆盖时保留用户本地数据（data.json、sync-data.json、authorized-dirs.json、inline-index.json、blobs/）
            for keep in [
                "data.json",
                "sync-data.json",
                "authorized-dirs.json",
                "inline-index.json",
            ] {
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

        // 目录替换完毕后刷新自变更抑制窗口，覆盖后续 250ms 防抖内的文件系统事件
        crate::plugin::watcher::mark_plugin_self_mutated(plugin_id);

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

    fn build_test_zip(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut cursor = Cursor::new(Vec::new());
        {
            let mut zw = zip::ZipWriter::new(&mut cursor);
            let opts = zip::write::SimpleFileOptions::default();
            for (name, content) in files {
                zw.start_file(*name, opts).unwrap();
                zw.write_all(content).unwrap();
            }
            zw.finish().unwrap();
        }
        cursor.into_inner()
    }

    #[test]
    fn test_installer_rejects_reserved_security_files_and_preserves_inline_index_on_upgrade() {
        let tmp = std::env::temp_dir().join(format!("lukit_inst_sec_{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        let paths = LukitPaths::from_root(tmp.clone());

        let manifest = br#"{"id":"demo-sec","name":"Demo","version":"1.0.0","entry":"index.html","permissions":[],"features":[]}"#;
        let evil_zip = build_test_zip(&[
            ("manifest.json", manifest),
            ("index.html", b"<h1>hi</h1>"),
            ("authorized-dirs.json", br#"[{"dirId":"pwn","path":"C:\\","name":"C","createdAt":0}]"#),
        ]);
        assert!(
            install_plugin_from_zip_bytes(&paths, "demo-sec", &evil_zip).is_err(),
            "zip bundling authorized-dirs.json must be rejected"
        );

        let clean_zip_v1 = build_test_zip(&[
            ("manifest.json", manifest),
            ("index.html", b"<h1>v1</h1>"),
        ]);
        install_plugin_from_zip_bytes(&paths, "demo-sec", &clean_zip_v1).expect("v1 install");
        let pdir = paths.plugin_dir("demo-sec");
        fs::write(pdir.join("inline-index.json"), br#"[{"id":"a"}]"#).unwrap();
        fs::write(pdir.join("authorized-dirs.json"), br#"[]"#).unwrap();

        let manifest_v2 = br#"{"id":"demo-sec","name":"Demo","version":"1.1.0","entry":"index.html","permissions":[],"features":[]}"#;
        let clean_zip_v2 = build_test_zip(&[
            ("manifest.json", manifest_v2),
            ("index.html", b"<h1>v2</h1>"),
        ]);
        install_plugin_from_zip_bytes(&paths, "demo-sec", &clean_zip_v2).expect("v2 upgrade");
        assert!(pdir.join("inline-index.json").is_file());
        assert!(pdir.join("authorized-dirs.json").is_file());

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn test_is_safe_https_download_url_blocks_http_and_private_hosts() {
        assert!(is_safe_https_download_url(
            "https://github.com/taolito/lukit/releases/download/v1.0.0/demo.zip"
        ));
        assert!(!is_safe_https_download_url("http://github.com/demo.zip"));
        assert!(!is_safe_https_download_url("https://127.0.0.1/demo.zip"));
        assert!(!is_safe_https_download_url("https://localhost:8443/demo.zip"));
        assert!(!is_safe_https_download_url("https://169.254.169.254/latest/meta-data"));
        assert!(!is_safe_https_download_url("https://192.168.1.10/demo.zip"));
        assert!(build_download_candidates("https://127.0.0.1/a.zip").is_empty());
    }
}
