use std::fs;
use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock, RwLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter};
use zip::ZipArchive;

use crate::error::{LukitError, LukitResult};
use crate::paths::LukitPaths;
use crate::plugin::manifest::{validate_plugin_id, PluginManifest};
use crate::store::{
    build_download_candidates, fetch_from_cdn_race, remove_dir_all_with_retry,
    rename_dir_with_retry, shared_http_client, verify_sha256, CdnFetchOutcome,
};

pub const EVENT_RUNTIME_INSTALL_PROGRESS: &str = "lukit://runtime-install-progress";

pub const RUNTIME_CATEGORY_OCR_ENGINE: &str = "ocr-runtime";
pub const RUNTIME_CATEGORY_OCR_MODEL: &str = "ocr-model";

const RUNTIME_MANIFEST_TTL: Duration = Duration::from_secs(300);
const MAX_RUNTIME_ZIP_ENTRIES: usize = 2000;
const MAX_RUNTIME_SINGLE_FILE_BYTES: u64 = 256 * 1024 * 1024;
const MAX_RUNTIME_TOTAL_BYTES: u64 = 512 * 1024 * 1024;
const RECEIPT_FILENAME: &str = ".installed.json";

fn default_schema_version() -> u32 {
    1
}

fn now_epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeArtifactFile {
    pub name: String,
    pub urls: Vec<String>,
    pub sha256: String,
    #[serde(default)]
    pub size_bytes: Option<u64>,
    #[serde(default)]
    pub extract_zip: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimePackageSpec {
    pub id: String,
    pub category: String,
    pub name: String,
    pub version: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub platforms: Vec<String>,
    #[serde(default)]
    pub arches: Vec<String>,
    #[serde(default)]
    pub entry_binary: Option<String>,
    #[serde(default)]
    pub meta: serde_json::Value,
    pub files: Vec<RuntimeArtifactFile>,
}

impl RuntimePackageSpec {
    pub fn matches_current_platform(&self) -> bool {
        let cur_os = current_platform_os();
        let cur_arch = current_platform_arch();
        let os_ok = self.platforms.is_empty()
            || self
                .platforms
                .iter()
                .any(|p| p.trim().eq_ignore_ascii_case(cur_os));
        let arch_ok = self.arches.is_empty()
            || self
                .arches
                .iter()
                .any(|a| a.trim().eq_ignore_ascii_case(cur_arch));
        os_ok && arch_ok
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimesManifestDocument {
    #[serde(default = "default_schema_version")]
    pub schema_version: u32,
    #[serde(default)]
    pub updated_at: Option<String>,
    #[serde(default)]
    pub packages: Vec<RuntimePackageSpec>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct DiskRuntimesManifest {
    etag: Option<String>,
    saved_at_ms: u64,
    doc: RuntimesManifestDocument,
}

#[derive(Clone)]
struct CachedRuntimesManifest {
    fetched_at: Instant,
    etag: Option<String>,
    doc: RuntimesManifestDocument,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RuntimeInstallReceipt {
    id: String,
    category: String,
    version: String,
    installed_at_ms: u64,
    entry_binary: Option<String>,
    meta: serde_json::Value,
    files: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InstalledRuntimePackage {
    pub id: String,
    pub category: String,
    pub version: String,
    pub dir: PathBuf,
    pub entry_binary_path: Option<PathBuf>,
    pub installed_at_ms: u64,
    pub meta: serde_json::Value,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeInstallProgressEvent {
    pub package_id: String,
    pub category: String,
    pub file_name: String,
    pub file_index: usize,
    pub total_files: usize,
    pub downloaded: u64,
    pub total: Option<u64>,
    pub percent: Option<u8>,
    pub phase: String,
}

static RUNTIMES_MANIFEST_CACHE: OnceLock<RwLock<Option<CachedRuntimesManifest>>> = OnceLock::new();

fn manifest_cache() -> &'static RwLock<Option<CachedRuntimesManifest>> {
    RUNTIMES_MANIFEST_CACHE.get_or_init(|| RwLock::new(None))
}

pub fn current_platform_os() -> &'static str {
    if cfg!(target_os = "windows") {
        "windows"
    } else if cfg!(target_os = "macos") {
        "macos"
    } else {
        "linux"
    }
}

pub fn current_platform_arch() -> &'static str {
    if cfg!(target_arch = "x86_64") {
        "x86_64"
    } else if cfg!(target_arch = "aarch64") {
        "aarch64"
    } else {
        std::env::consts::ARCH
    }
}

pub fn validate_safe_segment(raw: &str, label: &str) -> LukitResult<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.len() > 80
        || trimmed.starts_with('.')
        || trimmed.contains("..")
        || trimmed.contains('/')
        || trimmed.contains('\\')
        || !trimmed
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
    {
        return Err(LukitError::InvalidPluginAction(format!(
            "非法的 {label}: {raw}"
        )));
    }
    Ok(trimmed.to_string())
}

fn validate_safe_rel_path(raw: &str) -> LukitResult<PathBuf> {
    let trimmed = raw.trim().replace('\\', "/");
    if trimmed.is_empty() || trimmed.starts_with('/') {
        return Err(LukitError::InvalidPluginAction(format!(
            "非法的运行时文件路径：{raw}"
        )));
    }
    let mut out = PathBuf::new();
    for seg in trimmed.split('/') {
        if seg.is_empty() || seg == "." || seg == ".." || seg.contains(':') {
            return Err(LukitError::InvalidPluginAction(format!(
                "检测到非法路径穿越条目：{raw}"
            )));
        }
        out.push(seg);
    }
    Ok(out)
}

fn load_disk_manifest(paths: &LukitPaths) -> Option<DiskRuntimesManifest> {
    let raw = fs::read_to_string(paths.runtime_manifest_cache_path()).ok()?;
    serde_json::from_str::<DiskRuntimesManifest>(&raw).ok()
}

fn save_disk_manifest(paths: &LukitPaths, disk: &DiskRuntimesManifest) {
    let target = paths.runtime_manifest_cache_path();
    if let Some(parent) = target.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if let Ok(serialized) = serde_json::to_string(disk) {
        let tmp = target.with_extension("json.tmp");
        if fs::write(&tmp, serialized).is_ok() {
            let _ = fs::rename(&tmp, &target);
        } else {
            let _ = fs::remove_file(&tmp);
        }
    }
}

/// 复用 `lukit-store` 多源 CDN 竞速与 ETag 缓存，拉取 `runtimes.json` 清单
pub async fn fetch_runtimes_manifest(
    paths: &LukitPaths,
    force_refresh: bool,
) -> LukitResult<RuntimesManifestDocument> {
    let existing = {
        let mem = manifest_cache().read().ok().and_then(|g| g.clone());
        if let Some(c) = mem {
            if !force_refresh && c.fetched_at.elapsed() < RUNTIME_MANIFEST_TTL {
                return Ok(c.doc);
            }
            Some(c)
        } else if let Some(disk) = load_disk_manifest(paths) {
            let hydrated = CachedRuntimesManifest {
                fetched_at: Instant::now()
                    .checked_sub(RUNTIME_MANIFEST_TTL)
                    .unwrap_or_else(Instant::now),
                etag: disk.etag,
                doc: disk.doc,
            };
            if let Ok(mut guard) = manifest_cache().write() {
                *guard = Some(hydrated.clone());
            }
            Some(hydrated)
        } else {
            None
        }
    };

    let prev_etag = existing.as_ref().and_then(|c| c.etag.clone());
    match fetch_from_cdn_race(&["runtimes.json"], prev_etag.as_deref()).await {
        Ok(CdnFetchOutcome::NotModified { .. }) => {
            if let Ok(mut guard) = manifest_cache().write() {
                if let Some(ref mut cached) = *guard {
                    cached.fetched_at = Instant::now();
                    return Ok(cached.doc.clone());
                }
            }
            existing
                .map(|c| c.doc)
                .ok_or_else(|| LukitError::InvalidPluginAction("运行时清单缓存为空".into()))
        }
        Ok(CdnFetchOutcome::Ok { etag, body, .. }) => {
            let doc: RuntimesManifestDocument = serde_json::from_str(&body)
                .map_err(|e| LukitError::InvalidPluginAction(format!("runtimes.json 解析失败：{e}")))?;
            save_disk_manifest(
                paths,
                &DiskRuntimesManifest {
                    etag: etag.clone(),
                    saved_at_ms: now_epoch_ms(),
                    doc: doc.clone(),
                },
            );
            if let Ok(mut guard) = manifest_cache().write() {
                *guard = Some(CachedRuntimesManifest {
                    fetched_at: Instant::now(),
                    etag,
                    doc: doc.clone(),
                });
            }
            Ok(doc)
        }
        Err(err) => {
            if let Some(cached) = existing {
                Ok(cached.doc)
            } else {
                Err(LukitError::InvalidPluginAction(format!(
                    "拉取 runtimes.json 失败：{err}"
                )))
            }
        }
    }
}

fn emit_runtime_progress(
    app: Option<&AppHandle>,
    spec: &RuntimePackageSpec,
    file_name: &str,
    file_index: usize,
    total_files: usize,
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
            EVENT_RUNTIME_INSTALL_PROGRESS,
            RuntimeInstallProgressEvent {
                package_id: spec.id.clone(),
                category: spec.category.clone(),
                file_name: file_name.to_string(),
                file_index,
                total_files,
                downloaded,
                total,
                percent,
                phase: phase.to_string(),
            },
        );
    }
}


#[derive(Default)]
struct DownloadControl {
    paused: AtomicBool,
    canceled: AtomicBool,
}

impl DownloadControl {
    fn is_paused(&self) -> bool {
        self.paused.load(Ordering::Acquire)
    }

    fn is_canceled(&self) -> bool {
        self.canceled.load(Ordering::Acquire)
    }
}

static ACTIVE_DOWNLOAD_CONTROLS: OnceLock<Mutex<HashMap<String, Arc<DownloadControl>>>> =
    OnceLock::new();

fn active_download_controls() -> &'static Mutex<HashMap<String, Arc<DownloadControl>>> {
    ACTIVE_DOWNLOAD_CONTROLS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn download_control_key(category: &str, package_id: &str) -> String {
    format!("{}:{}", category.trim().to_ascii_lowercase(), package_id.trim())
}

struct DownloadControlGuard {
    key: String,
    ctrl: Arc<DownloadControl>,
}

impl Drop for DownloadControlGuard {
    fn drop(&mut self) {
        if let Ok(mut map) = active_download_controls().lock() {
            if let Some(cur) = map.get(&self.key) {
                if Arc::ptr_eq(cur, &self.ctrl) {
                    map.remove(&self.key);
                }
            }
        }
    }
}

fn register_download_control(category: &str, package_id: &str) -> DownloadControlGuard {
    let key = download_control_key(category, package_id);
    let ctrl = Arc::new(DownloadControl::default());
    if let Ok(mut map) = active_download_controls().lock() {
        map.insert(key.clone(), Arc::clone(&ctrl));
    }
    DownloadControlGuard { key, ctrl }
}

pub fn pause_runtime_download(category: &str, package_id: &str) -> bool {
    let key = download_control_key(category, package_id);
    if let Ok(map) = active_download_controls().lock() {
        if let Some(ctrl) = map.get(&key) {
            ctrl.paused.store(true, Ordering::Release);
            return true;
        }
    }
    false
}

pub fn resume_runtime_download(category: &str, package_id: &str) -> bool {
    let key = download_control_key(category, package_id);
    if let Ok(map) = active_download_controls().lock() {
        if let Some(ctrl) = map.get(&key) {
            ctrl.paused.store(false, Ordering::Release);
            return true;
        }
    }
    false
}

pub fn cancel_runtime_download(category: &str, package_id: &str) -> bool {
    let key = download_control_key(category, package_id);
    if let Ok(map) = active_download_controls().lock() {
        if let Some(ctrl) = map.get(&key) {
            ctrl.canceled.store(true, Ordering::Release);
            ctrl.paused.store(false, Ordering::Release);
            return true;
        }
    }
    false
}

async fn sleep_nonblocking(dur: Duration) {
    let _ = tauri::async_runtime::spawn_blocking(move || std::thread::sleep(dur)).await;
}

async fn download_artifact_with_mirrors(
    app: Option<&AppHandle>,
    spec: &RuntimePackageSpec,
    file: &RuntimeArtifactFile,
    file_index: usize,
    total_files: usize,
    ctrl: &DownloadControl,
) -> LukitResult<Vec<u8>> {
    if file.urls.is_empty() {
        return Err(LukitError::InvalidPluginAction(format!(
            "运行时文件 {} 缺少下载地址",
            file.name
        )));
    }
    let client = shared_http_client();
    let mut candidates = Vec::new();
    for raw in &file.urls {
        let trimmed = raw.trim();
        if !trimmed.to_ascii_lowercase().starts_with("https://") {
            continue;
        }
        for expanded in build_download_candidates(trimmed) {
            if !candidates.contains(&expanded) {
                candidates.push(expanded);
            }
        }
    }
    if candidates.is_empty() {
        return Err(LukitError::InvalidPluginAction(format!(
            "运行时文件 {} 无有效 HTTPS 下载地址",
            file.name
        )));
    }

    let mut last_err: Option<LukitError> = None;
    for url in candidates {
        if ctrl.is_canceled() {
            emit_runtime_progress(app, spec, &file.name, file_index, total_files, 0, file.size_bytes, "canceled");
            return Err(LukitError::InvalidPluginAction("已取消下载".into()));
        }

        let mut buf: Vec<u8> = Vec::with_capacity(
            file.size_bytes.unwrap_or(131_072).min(32 * 1024 * 1024) as usize,
        );
        let mut total = file.size_bytes;
        let mut failed = false;
        let mut resume_attempts: u8 = 0;

        'resume_loop: loop {
            if ctrl.is_canceled() {
                emit_runtime_progress(app, spec, &file.name, file_index, total_files, buf.len() as u64, total, "canceled");
                return Err(LukitError::InvalidPluginAction("已取消下载".into()));
            }

            let offset = buf.len() as u64;
            emit_runtime_progress(
                app,
                spec,
                &file.name,
                file_index,
                total_files,
                offset,
                total,
                "downloading",
            );

            let mut req = client.get(&url).timeout(Duration::from_secs(90));
            if offset > 0 {
                req = req.header(reqwest::header::RANGE, format!("bytes={offset}-"));
            }

            let resp = match req.send().await {
                Ok(r) => match r.error_for_status() {
                    Ok(ok) => ok,
                    Err(err) => {
                        last_err = Some(err.into());
                        failed = true;
                        break 'resume_loop;
                    }
                },
                Err(err) => {
                    last_err = Some(err.into());
                    failed = true;
                    break 'resume_loop;
                }
            };

            if ctrl.is_canceled() {
                emit_runtime_progress(app, spec, &file.name, file_index, total_files, buf.len() as u64, total, "canceled");
                return Err(LukitError::InvalidPluginAction("已取消下载".into()));
            }

            if offset > 0 && resp.status() != reqwest::StatusCode::PARTIAL_CONTENT {
                // 服务端不支持 Range 续传，清空已缓冲数据从头下载
                buf.clear();
                total = resp.content_length().or(file.size_bytes);
            } else if offset == 0 {
                total = resp.content_length().or(file.size_bytes);
            } else if total.is_none() {
                total = resp.content_length().map(|rem| offset.saturating_add(rem));
            }

            let mut resp = resp;
            let mut last_emit = Instant::now();
            let mut last_pct: Option<u8> = None;
            let mut paused_during_stream = false;

            loop {
                if ctrl.is_canceled() {
                    emit_runtime_progress(
                        app,
                        spec,
                        &file.name,
                        file_index,
                        total_files,
                        buf.len() as u64,
                        total,
                        "canceled",
                    );
                    return Err(LukitError::InvalidPluginAction("已取消下载".into()));
                }

                if ctrl.is_paused() {
                    paused_during_stream = true;
                    emit_runtime_progress(
                        app,
                        spec,
                        &file.name,
                        file_index,
                        total_files,
                        buf.len() as u64,
                        total,
                        "paused",
                    );
                    while ctrl.is_paused() && !ctrl.is_canceled() {
                        sleep_nonblocking(Duration::from_millis(120)).await;
                    }
                    if ctrl.is_canceled() {
                        emit_runtime_progress(
                            app,
                            spec,
                            &file.name,
                            file_index,
                            total_files,
                            buf.len() as u64,
                            total,
                            "canceled",
                        );
                        return Err(LukitError::InvalidPluginAction("已取消下载".into()));
                    }
                    emit_runtime_progress(
                        app,
                        spec,
                        &file.name,
                        file_index,
                        total_files,
                        buf.len() as u64,
                        total,
                        "downloading",
                    );
                    last_emit = Instant::now();
                }

                match resp.chunk().await {
                    Ok(Some(chunk)) => {
                        if (buf.len() as u64).saturating_add(chunk.len() as u64)
                            > MAX_RUNTIME_SINGLE_FILE_BYTES
                        {
                            last_err = Some(LukitError::InvalidPluginAction(format!(
                                "运行时文件 {} 超出单文件体积上限",
                                file.name
                            )));
                            failed = true;
                            break 'resume_loop;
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
                            emit_runtime_progress(
                                app,
                                spec,
                                &file.name,
                                file_index,
                                total_files,
                                cur_len,
                                total,
                                "downloading",
                            );
                            last_emit = Instant::now();
                            last_pct = cur_pct;
                        }
                    }
                    Ok(None) => break 'resume_loop,
                    Err(err) => {
                        if ctrl.is_canceled() {
                            emit_runtime_progress(
                                app,
                                spec,
                                &file.name,
                                file_index,
                                total_files,
                                buf.len() as u64,
                                total,
                                "canceled",
                            );
                            return Err(LukitError::InvalidPluginAction("已取消下载".into()));
                        }
                        // 长时间暂停后若对端主动断开连接，自动尝试通过 HTTP Range 断点续传
                        if paused_during_stream && !buf.is_empty() && resume_attempts < 2 {
                            resume_attempts += 1;
                            continue 'resume_loop;
                        }
                        last_err = Some(err.into());
                        failed = true;
                        break 'resume_loop;
                    }
                }
            }
        }

        if !failed && !buf.is_empty() {
            if ctrl.is_canceled() {
                emit_runtime_progress(
                    app,
                    spec,
                    &file.name,
                    file_index,
                    total_files,
                    buf.len() as u64,
                    total,
                    "canceled",
                );
                return Err(LukitError::InvalidPluginAction("已取消下载".into()));
            }
            emit_runtime_progress(
                app,
                spec,
                &file.name,
                file_index,
                total_files,
                buf.len() as u64,
                total.or(Some(buf.len() as u64)),
                "verifying",
            );
            match verify_sha256(&buf, &file.sha256) {
                Ok(()) => return Ok(buf),
                Err(err) => {
                    last_err = Some(err);
                    continue;
                }
            }
        }
    }

    Err(last_err.unwrap_or_else(|| {
        LukitError::InvalidPluginAction(format!("下载运行时文件 {} 失败", file.name))
    }))
}

fn extract_verified_zip_into(zip_bytes: &[u8], dest_dir: &Path) -> LukitResult<Vec<String>> {
    let cursor = Cursor::new(zip_bytes);
    let mut archive = ZipArchive::new(cursor)?;
    if archive.len() > MAX_RUNTIME_ZIP_ENTRIES {
        return Err(LukitError::InvalidPluginPackage(format!(
            "运行时压缩包条目数超出上限（最多 {}）",
            MAX_RUNTIME_ZIP_ENTRIES
        )));
    }
    let mut total_extracted = 0u64;
    let mut extracted_files = Vec::new();
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i)?;
        if entry.size() > MAX_RUNTIME_SINGLE_FILE_BYTES {
            return Err(LukitError::InvalidPluginPackage(
                "运行时包内单文件超出体积上限".into(),
            ));
        }
        total_extracted = total_extracted.saturating_add(entry.size());
        if total_extracted > MAX_RUNTIME_TOTAL_BYTES {
            return Err(LukitError::InvalidPluginPackage(
                "运行时包解压总体积超出安全上限".into(),
            ));
        }
        let Some(enclosed) = entry.enclosed_name().map(|p| p.to_path_buf()) else {
            return Err(LukitError::InvalidPluginPackage(
                "运行时包检测到非法路径穿越条目（Zip Slip）".into(),
            ));
        };
        let out_path = dest_dir.join(&enclosed);
        if entry.is_dir() {
            fs::create_dir_all(&out_path)?;
        } else {
            if let Some(parent) = out_path.parent() {
                fs::create_dir_all(parent)?;
            }
            let mut buf = Vec::new();
            entry.read_to_end(&mut buf)?;
            fs::write(&out_path, buf)?;
            extracted_files.push(enclosed.to_string_lossy().replace('\\', "/"));
        }
    }
    Ok(extracted_files)
}

/// 将已校验字节数组原子安装到 `~/.lukit/runtimes/<category>/<id>/<version>/`（同时供在线下载和单元测试复用）
pub fn install_runtime_from_verified_files(
    paths: &LukitPaths,
    spec: &RuntimePackageSpec,
    verified_files: &[(RuntimeArtifactFile, Vec<u8>)],
) -> LukitResult<InstalledRuntimePackage> {
    validate_plugin_id(&spec.id)?;
    let category = validate_safe_segment(&spec.category, "runtime category")?;
    let version = validate_safe_segment(&spec.version, "runtime version")?;
    if verified_files.is_empty() {
        return Err(LukitError::InvalidPluginAction(
            "运行时安装包不包含任何文件".into(),
        ));
    }

    let pkg_parent = paths.runtime_category_dir(&category).join(&spec.id);
    fs::create_dir_all(&pkg_parent)?;

    let staging_dir = pkg_parent.join(format!(
        ".staging-{}-{}",
        version,
        std::process::id()
    ));
    if staging_dir.exists() {
        let _ = remove_dir_all_with_retry(&staging_dir);
    }
    fs::create_dir_all(&staging_dir)?;

    let write_res = (|| -> LukitResult<Vec<String>> {
        let mut recorded_files = Vec::new();
        for (meta, bytes) in verified_files {
            verify_sha256(bytes, &meta.sha256)?;
            if meta.extract_zip {
                let extracted = extract_verified_zip_into(bytes, &staging_dir)?;
                recorded_files.extend(extracted);
            } else {
                let rel = validate_safe_rel_path(&meta.name)?;
                let target = staging_dir.join(&rel);
                if let Some(parent) = target.parent() {
                    fs::create_dir_all(parent)?;
                }
                fs::write(&target, bytes)?;
                recorded_files.push(rel.to_string_lossy().replace('\\', "/"));
            }
        }

        if let Some(ref entry_rel) = spec.entry_binary {
            let safe_entry = validate_safe_rel_path(entry_rel)?;
            let bin_path = staging_dir.join(&safe_entry);
            if !bin_path.is_file() {
                return Err(LukitError::InvalidPluginAction(format!(
                    "运行时包缺少声明的入口可执行文件：{}",
                    entry_rel
                )));
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let mut perms = fs::metadata(&bin_path)?.permissions();
                perms.set_mode(0o755);
                let _ = fs::set_permissions(&bin_path, perms);
            }
        }

        let receipt = RuntimeInstallReceipt {
            id: spec.id.clone(),
            category: category.clone(),
            version: version.clone(),
            installed_at_ms: now_epoch_ms(),
            entry_binary: spec.entry_binary.clone(),
            meta: spec.meta.clone(),
            files: recorded_files.clone(),
        };
        let receipt_json = serde_json::to_string_pretty(&receipt)?;
        fs::write(staging_dir.join(RECEIPT_FILENAME), receipt_json)?;
        Ok(recorded_files)
    })();

    if let Err(err) = write_res {
        let _ = remove_dir_all_with_retry(&staging_dir);
        return Err(err);
    }

    let target_dir = paths.runtime_package_dir(&category, &spec.id, &version);
    if target_dir.exists() {
        let backup_dir = pkg_parent.join(format!(
            ".backup-{}-{}",
            version,
            std::process::id()
        ));
        if backup_dir.exists() {
            let _ = remove_dir_all_with_retry(&backup_dir);
        }
        rename_dir_with_retry(&target_dir, &backup_dir).map_err(|e| {
            LukitError::InvalidPluginAction(format!("替换旧版本运行时目录失败：{e}"))
        })?;
        if let Err(e) = rename_dir_with_retry(&staging_dir, &target_dir) {
            let _ = rename_dir_with_retry(&backup_dir, &target_dir);
            let _ = remove_dir_all_with_retry(&staging_dir);
            return Err(e.into());
        }
        let _ = remove_dir_all_with_retry(&backup_dir);
    } else {
        rename_dir_with_retry(&staging_dir, &target_dir)?;
    }

    load_installed_from_dir(&target_dir).ok_or_else(|| {
        LukitError::InvalidPluginAction("运行时安装完成但无法读取安装回执".into())
    })
}

/// 按需下载、强制 SHA-256 校验并原子安装单个运行时/模型包
pub async fn download_and_install_runtime_package(
    app: Option<&AppHandle>,
    paths: &LukitPaths,
    spec: &RuntimePackageSpec,
) -> LukitResult<InstalledRuntimePackage> {
    if !spec.matches_current_platform() {
        return Err(LukitError::InvalidPluginAction(format!(
            "运行时包 {} 不支持当前平台（{}/{}）",
            spec.id,
            current_platform_os(),
            current_platform_arch()
        )));
    }
    if spec.files.is_empty() {
        return Err(LukitError::InvalidPluginAction(format!(
            "运行时包 {} 未声明任何文件",
            spec.id
        )));
    }

    let ctrl_guard = register_download_control(&spec.category, &spec.id);
    let total_files = spec.files.len();
    let mut verified = Vec::with_capacity(total_files);
    for (idx, file) in spec.files.iter().enumerate() {
        let bytes = download_artifact_with_mirrors(
            app,
            spec,
            file,
            idx + 1,
            total_files,
            &ctrl_guard.ctrl,
        )
        .await?;
        verified.push((file.clone(), bytes));
    }
    if ctrl_guard.ctrl.is_canceled() {
        emit_runtime_progress(app, spec, &spec.id, total_files, total_files, 0, None, "canceled");
        return Err(LukitError::InvalidPluginAction("已取消下载".into()));
    }

    emit_runtime_progress(
        app,
        spec,
        &spec.id,
        total_files,
        total_files,
        0,
        None,
        "installing",
    );

    let paths_owned = paths.clone();
    let spec_owned = spec.clone();
    let installed = tauri::async_runtime::spawn_blocking(move || {
        install_runtime_from_verified_files(&paths_owned, &spec_owned, &verified)
    })
    .await
    .map_err(|e| LukitError::InvalidPluginAction(format!("运行时安装任务异常：{e}")))??;

    emit_runtime_progress(
        app,
        spec,
        &spec.id,
        total_files,
        total_files,
        0,
        None,
        "done",
    );

    Ok(installed)
}

fn load_installed_from_dir(version_dir: &Path) -> Option<InstalledRuntimePackage> {
    let raw = fs::read_to_string(version_dir.join(RECEIPT_FILENAME)).ok()?;
    let receipt: RuntimeInstallReceipt = serde_json::from_str(&raw).ok()?;
    let entry_binary_path = receipt
        .entry_binary
        .as_deref()
        .and_then(|rel| validate_safe_rel_path(rel).ok())
        .map(|rel| version_dir.join(rel));
    if let Some(ref bin) = entry_binary_path {
        if !bin.is_file() {
            return None;
        }
    }
    Some(InstalledRuntimePackage {
        id: receipt.id,
        category: receipt.category,
        version: receipt.version,
        dir: version_dir.to_path_buf(),
        entry_binary_path,
        installed_at_ms: receipt.installed_at_ms,
        meta: receipt.meta,
    })
}

/// 查找某个运行时/模型包的最新已安装版本
pub fn find_installed_runtime_package(
    paths: &LukitPaths,
    category: &str,
    package_id: &str,
) -> Option<InstalledRuntimePackage> {
    let safe_cat = validate_safe_segment(category, "category").ok()?;
    if validate_plugin_id(package_id).is_err() {
        return None;
    }
    let pkg_root = paths.runtime_category_dir(&safe_cat).join(package_id);
    if !pkg_root.is_dir() {
        return None;
    }
    let mut found: Vec<InstalledRuntimePackage> = fs::read_dir(&pkg_root)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.is_dir()
                && !p
                    .file_name()
                    .and_then(|n| n.to_str())
                    .map(|n| n.starts_with('.'))
                    .unwrap_or(true)
        })
        .filter_map(|dir| load_installed_from_dir(&dir))
        .collect();

    found.sort_by(|a, b| {
        if crate::store::is_newer_version(&a.version, &b.version) {
            std::cmp::Ordering::Less
        } else if crate::store::is_newer_version(&b.version, &a.version) {
            std::cmp::Ordering::Greater
        } else {
            b.installed_at_ms.cmp(&a.installed_at_ms)
        }
    });
    found.into_iter().next()
}

/// 列出指定分类（或全部分类）下已安装的运行时/模型包
pub fn list_installed_runtime_packages(
    paths: &LukitPaths,
    category_filter: Option<&str>,
) -> Vec<InstalledRuntimePackage> {
    let root = paths.runtimes_dir();
    if !root.is_dir() {
        return Vec::new();
    }
    let categories: Vec<String> = match category_filter.map(str::trim).filter(|s| !s.is_empty()) {
        Some(cat) => vec![cat.to_string()],
        None => fs::read_dir(&root)
            .ok()
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.path().is_dir())
            .filter_map(|e| e.file_name().into_string().ok())
            .filter(|n| !n.starts_with('.'))
            .collect(),
    };

    let mut out = Vec::new();
    for cat in categories {
        let cat_dir = paths.runtime_category_dir(&cat);
        let Ok(entries) = fs::read_dir(&cat_dir) else {
            continue;
        };
        for entry in entries.flatten() {
            if !entry.path().is_dir() {
                continue;
            }
            let Ok(pkg_id) = entry.file_name().into_string() else {
                continue;
            };
            if pkg_id.starts_with('.') {
                continue;
            }
            if let Some(latest) = find_installed_runtime_package(paths, &cat, &pkg_id) {
                out.push(latest);
            }
        }
    }
    out.sort_by(|a, b| a.category.cmp(&b.category).then(a.id.cmp(&b.id)));
    out
}

/// 卸载指定运行时或模型包（清理该包下全部已安装版本）
pub fn remove_runtime_package(
    paths: &LukitPaths,
    category: &str,
    package_id: &str,
) -> LukitResult<bool> {
    let safe_cat = validate_safe_segment(category, "runtime category")?;
    validate_plugin_id(package_id)?;
    let pkg_root = paths.runtime_category_dir(&safe_cat).join(package_id);
    if !pkg_root.exists() {
        return Ok(false);
    }
    remove_dir_all_with_retry(&pkg_root)?;
    Ok(true)
}


static INFLIGHT_CAPABILITY_PROVISION: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();

fn inflight_capability_provision() -> &'static Mutex<HashSet<String>> {
    INFLIGHT_CAPABILITY_PROVISION.get_or_init(|| Mutex::new(HashSet::new()))
}

struct InflightCapabilityGuard(String);
impl Drop for InflightCapabilityGuard {
    fn drop(&mut self) {
        if let Ok(mut guard) = inflight_capability_provision().lock() {
            guard.remove(&self.0);
        }
    }
}

/// 根据插件 manifest 的显式 `runtimes` 声明与 `permissions` 推导其依赖的本地运行时能力列表（如 "ocr" / "tts" / "stt"）
pub fn infer_required_capabilities_for_plugin(manifest: &PluginManifest) -> Vec<String> {
    let mut caps: Vec<String> = Vec::new();
    let mut push_unique = |cap: &str| {
        let norm = cap.trim().to_ascii_lowercase();
        if !norm.is_empty() && !caps.iter().any(|c| c == &norm) {
            caps.push(norm);
        }
    };

    for declared in &manifest.runtimes {
        let trimmed = declared.trim().to_ascii_lowercase();
        let stripped = trimmed
            .strip_suffix("-runtime")
            .or_else(|| trimmed.strip_suffix("-model"))
            .unwrap_or(&trimmed);
        push_unique(stripped);
    }

    const KNOWN_PERMISSION_CAPS: &[&str] = &["ocr", "tts", "stt", "llm", "embedding", "asr"];
    for perm in &manifest.permissions {
        let norm = perm.trim().to_ascii_lowercase();
        for cap in KNOWN_PERMISSION_CAPS {
            if norm == *cap || norm.starts_with(&format!("{cap}.")) {
                push_unique(cap);
            }
        }
    }

    caps
}

fn pick_recommended_package<'a>(
    packages: &'a [RuntimePackageSpec],
    category: &str,
    preferred_id: Option<&str>,
) -> Option<&'a RuntimePackageSpec> {
    let candidates: Vec<&RuntimePackageSpec> = packages
        .iter()
        .filter(|p| p.category.eq_ignore_ascii_case(category) && p.matches_current_platform())
        .collect();
    if candidates.is_empty() {
        return None;
    }
    if let Some(pref) = preferred_id.map(str::trim).filter(|s| !s.is_empty()) {
        if let Some(found) = candidates.iter().find(|p| p.id == pref) {
            return Some(*found);
        }
    }
    candidates
        .iter()
        .find(|p| p.meta.get("recommended").and_then(|v| v.as_bool()) == Some(true))
        .copied()
        .or_else(|| candidates.first().copied())
}

/// 安装依赖本地运行时的插件后，在后台静默下载缺失的对应运行时与默认模型（不阻塞插件安装）
pub fn spawn_background_runtime_provision_for_plugin(
    app: AppHandle,
    paths: LukitPaths,
    manifest: PluginManifest,
    preferred_ocr_model_id: Option<String>,
) {
    let capabilities = infer_required_capabilities_for_plugin(&manifest);
    if capabilities.is_empty() {
        return;
    }

    tauri::async_runtime::spawn(async move {
        for cap in capabilities {
            let runtime_cat = format!("{cap}-runtime");
            let model_cat = format!("{cap}-model");

            let has_runtime = !list_installed_runtime_packages(&paths, Some(&runtime_cat)).is_empty();
            let has_model = !list_installed_runtime_packages(&paths, Some(&model_cat)).is_empty();
            if has_runtime && has_model {
                continue;
            }

            // 同一能力去重，避免连续安装多个插件时并发重复拉取同一运行时
            let acquired = inflight_capability_provision()
                .lock()
                .map(|mut g| g.insert(cap.clone()))
                .unwrap_or(false);
            if !acquired {
                continue;
            }
            let _guard = InflightCapabilityGuard(cap.clone());

            let Ok(doc) = fetch_runtimes_manifest(&paths, false).await else {
                continue;
            };

            let mut changed = false;
            if !has_runtime {
                if let Some(rt_pkg) = pick_recommended_package(&doc.packages, &runtime_cat, None) {
                    if download_and_install_runtime_package(Some(&app), &paths, rt_pkg)
                        .await
                        .is_ok()
                    {
                        changed = true;
                    } else {
                        // 运行时安装失败时不继续拉取模型，保持“先有运行时，再装模型”一致
                        continue;
                    }
                } else {
                    continue;
                }
            }

            if !has_model {
                let preferred_model = if cap == "ocr" {
                    preferred_ocr_model_id
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .or_else(|| {
                            Some(
                                crate::plugin::gateway::ocr::detect_ocr_hardware()
                                    .recommended_model_id
                                    .as_str(),
                            )
                        })
                } else {
                    None
                };
                if let Some(model_pkg) =
                    pick_recommended_package(&doc.packages, &model_cat, preferred_model)
                {
                    if download_and_install_runtime_package(Some(&app), &paths, model_pkg)
                        .await
                        .is_ok()
                    {
                        changed = true;
                    }
                }
            }

            if changed && cap == "ocr" {
                crate::plugin::gateway::ocr::shutdown_ocr_sidecar();
            }
        }
    });
}


/// 跨设备同步拉取到新的 OCR 模型 ID 时，若本地已装 OCR 运行时但缺少该模型，则在后台按需拉取
pub fn spawn_background_provision_ocr_model_if_missing(
    app: AppHandle,
    paths: LukitPaths,
    model_id: String,
) {
    let target_id = model_id.trim().to_string();
    if target_id.is_empty() {
        return;
    }
    // 仅在本地已安装 OCR 运行时且目标模型尚未安装时触发，避免无 OCR 需求设备额外下载
    if list_installed_runtime_packages(&paths, Some(RUNTIME_CATEGORY_OCR_ENGINE)).is_empty() {
        return;
    }
    if find_installed_runtime_package(&paths, RUNTIME_CATEGORY_OCR_MODEL, &target_id).is_some() {
        return;
    }

    let guard_key = format!("ocr-model:{target_id}");
    tauri::async_runtime::spawn(async move {
        let acquired = inflight_capability_provision()
            .lock()
            .map(|mut g| g.insert(guard_key.clone()))
            .unwrap_or(false);
        if !acquired {
            return;
        }
        let _guard = InflightCapabilityGuard(guard_key);

        let Ok(doc) = fetch_runtimes_manifest(&paths, false).await else {
            return;
        };
        let Some(model_pkg) = doc.packages.iter().find(|p| {
            p.category.eq_ignore_ascii_case(RUNTIME_CATEGORY_OCR_MODEL)
                && p.id == target_id
                && p.matches_current_platform()
        }) else {
            return;
        };
        if download_and_install_runtime_package(Some(&app), &paths, model_pkg)
            .await
            .is_ok()
        {
            crate::plugin::gateway::ocr::shutdown_ocr_sidecar();
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use sha2::{Digest, Sha256};

    #[test]
    fn test_install_verify_and_remove_runtime_package() {
        let tmp = std::env::temp_dir().join(format!("lukit_rt_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        let paths = LukitPaths::from_root(tmp.clone());

        let det_bytes = b"fake-det-onnx-model".to_vec();
        let rec_bytes = b"fake-rec-onnx-model".to_vec();
        let det_sha = hex::encode(Sha256::digest(&det_bytes));
        let rec_sha = hex::encode(Sha256::digest(&rec_bytes));

        let spec = RuntimePackageSpec {
            id: "pp-ocrv5-zh-en-mobile".to_string(),
            category: RUNTIME_CATEGORY_OCR_MODEL.to_string(),
            name: "PP-OCRv5 Mobile".to_string(),
            version: "1.0.0".to_string(),
            description: "test model".to_string(),
            platforms: vec![],
            arches: vec![],
            entry_binary: None,
            meta: serde_json::json!({ "engine": "rapidocr" }),
            files: vec![
                RuntimeArtifactFile {
                    name: "det.onnx".to_string(),
                    urls: vec!["https://example.com/det.onnx".to_string()],
                    sha256: det_sha.clone(),
                    size_bytes: Some(det_bytes.len() as u64),
                    extract_zip: false,
                },
                RuntimeArtifactFile {
                    name: "rec.onnx".to_string(),
                    urls: vec!["https://example.com/rec.onnx".to_string()],
                    sha256: rec_sha.clone(),
                    size_bytes: Some(rec_bytes.len() as u64),
                    extract_zip: false,
                },
            ],
        };

        // SHA-256 不匹配必须拒绝
        let tampered = vec![
            (spec.files[0].clone(), b"tampered".to_vec()),
            (spec.files[1].clone(), rec_bytes.clone()),
        ];
        assert!(install_runtime_from_verified_files(&paths, &spec, &tampered).is_err());

        // 正常校验并原子落盘
        let valid = vec![
            (spec.files[0].clone(), det_bytes),
            (spec.files[1].clone(), rec_bytes),
        ];
        let installed =
            install_runtime_from_verified_files(&paths, &spec, &valid).expect("install ok");
        assert_eq!(installed.id, "pp-ocrv5-zh-en-mobile");
        assert!(installed.dir.join("det.onnx").is_file());
        assert!(installed.dir.join("rec.onnx").is_file());

        let found = find_installed_runtime_package(
            &paths,
            RUNTIME_CATEGORY_OCR_MODEL,
            "pp-ocrv5-zh-en-mobile",
        )
        .expect("found installed");
        assert_eq!(found.version, "1.0.0");

        let all = list_installed_runtime_packages(&paths, Some(RUNTIME_CATEGORY_OCR_MODEL));
        assert_eq!(all.len(), 1);

        assert!(
            remove_runtime_package(&paths, RUNTIME_CATEGORY_OCR_MODEL, "pp-ocrv5-zh-en-mobile")
                .expect("remove ok")
        );
        assert!(find_installed_runtime_package(
            &paths,
            RUNTIME_CATEGORY_OCR_MODEL,
            "pp-ocrv5-zh-en-mobile"
        )
        .is_none());

        let _ = fs::remove_dir_all(&tmp);
    }
}
