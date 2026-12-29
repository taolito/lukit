use std::fs;
use std::path::PathBuf;
use std::sync::{OnceLock, RwLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use tauri::AppHandle;

use crate::error::{LukitError, LukitResult};
use crate::paths::LukitPaths;
use crate::store::{fetch_from_cdn_race, CdnFetchOutcome};

pub const EVENT_RUNTIME_INSTALL_PROGRESS: &str = "lukit://runtime-install-progress";

const RUNTIME_MANIFEST_TTL: Duration = Duration::from_secs(300);

fn default_schema_version() -> u32 {
    1
}

pub(super) fn now_epoch_ms() -> u64 {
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

pub(super) fn validate_safe_rel_path(raw: &str) -> LukitResult<PathBuf> {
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

pub(super) fn emit_runtime_progress(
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
        crate::window::emit_to_main(
            app_handle,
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
