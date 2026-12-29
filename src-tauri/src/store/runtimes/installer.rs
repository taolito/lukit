use std::fs;
use std::io::{Cursor, Read, Seek};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use zip::ZipArchive;

use crate::error::{LukitError, LukitResult};
use crate::paths::LukitPaths;
use crate::plugin::manifest::validate_plugin_id;
use crate::store::{remove_dir_all_with_retry, rename_dir_with_retry, verify_sha256};

use super::manifest::{
    now_epoch_ms, validate_safe_rel_path, validate_safe_segment, InstalledRuntimePackage,
    RuntimeArtifactFile, RuntimePackageSpec,
};

use std::sync::atomic::{AtomicU64, Ordering};

const MAX_RUNTIME_ZIP_ENTRIES: usize = 2000;
pub(super) const MAX_RUNTIME_SINGLE_FILE_BYTES: u64 = 256 * 1024 * 1024;
const MAX_RUNTIME_TOTAL_BYTES: u64 = 512 * 1024 * 1024;
const RECEIPT_FILENAME: &str = ".installed.json";
static TEMP_DIR_SEQ: AtomicU64 = AtomicU64::new(1);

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

fn extract_verified_zip_reader<R: Read + Seek>(reader: R, dest_dir: &Path) -> LukitResult<Vec<String>> {
    let mut archive = ZipArchive::new(reader)?;
    if archive.len() > MAX_RUNTIME_ZIP_ENTRIES {
        return Err(LukitError::InvalidPluginPackage(format!(
            "运行时压缩包条目数超出上限（最多 {}）",
            MAX_RUNTIME_ZIP_ENTRIES
        )));
    }
    let mut total_extracted = 0u64;
    let mut extracted_files = Vec::new();
    for i in 0..archive.len() {
        let entry = archive.by_index(i)?;
        if entry.size() > MAX_RUNTIME_SINGLE_FILE_BYTES {
            return Err(LukitError::InvalidPluginPackage(
                "运行时包内单文件超出体积上限".into(),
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
            let remaining_total = MAX_RUNTIME_TOTAL_BYTES.saturating_sub(total_extracted);
            let read_cap = MAX_RUNTIME_SINGLE_FILE_BYTES.min(remaining_total);
            let mut out_file = fs::File::create(&out_path)?;
            let mut limited = entry.take(read_cap.saturating_add(1));
            let written = std::io::copy(&mut limited, &mut out_file)?;
            if written > read_cap {
                drop(out_file);
                let _ = fs::remove_file(&out_path);
                return Err(LukitError::InvalidPluginPackage(
                    "运行时包实际解压体积超出安全上限（疑似 Zip Bomb）".into(),
                ));
            }
            total_extracted = total_extracted.saturating_add(written);
            extracted_files.push(enclosed.to_string_lossy().replace('\\', "/"));
        }
    }
    Ok(extracted_files)
}

pub(super) fn verify_file_sha256(path: &Path, expected_hex: &str) -> LukitResult<()> {
    let expected = expected_hex.trim().to_ascii_lowercase();
    if expected.len() != 64 || !expected.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(LukitError::ChecksumMismatch {
            expected,
            actual: "invalid expected sha256 format".to_string(),
        });
    }
    let mut file = fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    let actual = hex::encode(hasher.finalize());
    if actual != expected {
        return Err(LukitError::ChecksumMismatch { expected, actual });
    }
    Ok(())
}

fn finalize_staging_dir(
    paths: &LukitPaths,
    spec: &RuntimePackageSpec,
    category: &str,
    version: &str,
    pkg_parent: &Path,
    staging_dir: &Path,
    recorded_files: Vec<String>,
) -> LukitResult<InstalledRuntimePackage> {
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
        category: category.to_string(),
        version: version.to_string(),
        installed_at_ms: now_epoch_ms(),
        entry_binary: spec.entry_binary.clone(),
        meta: spec.meta.clone(),
        files: recorded_files,
    };
    let receipt_json = serde_json::to_string_pretty(&receipt)?;
    fs::write(staging_dir.join(RECEIPT_FILENAME), receipt_json)?;

    let target_dir = paths.runtime_package_dir(category, &spec.id, version);
    if target_dir.exists() {
        let seq = TEMP_DIR_SEQ.fetch_add(1, Ordering::Relaxed);
        let backup_dir =
            pkg_parent.join(format!(".backup-{}-{}-{seq}", version, std::process::id()));
        if backup_dir.exists() {
            let _ = remove_dir_all_with_retry(&backup_dir);
        }
        rename_dir_with_retry(&target_dir, &backup_dir).map_err(|e| {
            LukitError::InvalidPluginAction(format!("替换旧版本运行时目录失败：{e}"))
        })?;
        if let Err(e) = rename_dir_with_retry(staging_dir, &target_dir) {
            let _ = rename_dir_with_retry(&backup_dir, &target_dir);
            return Err(e.into());
        }
        let _ = remove_dir_all_with_retry(&backup_dir);
    } else {
        rename_dir_with_retry(staging_dir, &target_dir)?;
    }

    load_installed_from_dir(&target_dir).ok_or_else(|| {
        LukitError::InvalidPluginAction("运行时安装完成但无法读取安装回执".into())
    })
}

/// 从已落盘并完成流式 SHA-256 校验的临时文件原子安装运行时包（零全量内存缓冲）
pub(super) fn install_runtime_from_temp_files(
    paths: &LukitPaths,
    spec: &RuntimePackageSpec,
    artifacts: &[(RuntimeArtifactFile, PathBuf)],
) -> LukitResult<InstalledRuntimePackage> {
    validate_plugin_id(&spec.id)?;
    let category = validate_safe_segment(&spec.category, "runtime category")?;
    let version = validate_safe_segment(&spec.version, "runtime version")?;
    if artifacts.is_empty() {
        return Err(LukitError::InvalidPluginAction(
            "运行时安装包不包含任何文件".into(),
        ));
    }

    let pkg_parent = paths.runtime_category_dir(&category).join(&spec.id);
    fs::create_dir_all(&pkg_parent)?;

    let seq = TEMP_DIR_SEQ.fetch_add(1, Ordering::Relaxed);
    let staging_dir =
        pkg_parent.join(format!(".staging-{}-{}-{seq}", version, std::process::id()));
    if staging_dir.exists() {
        let _ = remove_dir_all_with_retry(&staging_dir);
    }
    fs::create_dir_all(&staging_dir)?;

    let install_res = (|| -> LukitResult<InstalledRuntimePackage> {
        let mut recorded_files = Vec::new();
        for (meta, temp_path) in artifacts {
            verify_file_sha256(temp_path, &meta.sha256)?;
            if meta.extract_zip {
                let file = fs::File::open(temp_path)?;
                let extracted = extract_verified_zip_reader(file, &staging_dir)?;
                recorded_files.extend(extracted);
            } else {
                let rel = validate_safe_rel_path(&meta.name)?;
                let target = staging_dir.join(&rel);
                if let Some(parent) = target.parent() {
                    fs::create_dir_all(parent)?;
                }
                if fs::rename(temp_path, &target).is_err() {
                    fs::copy(temp_path, &target)?;
                    let _ = fs::remove_file(temp_path);
                }
                recorded_files.push(rel.to_string_lossy().replace('\\', "/"));
            }
        }
        finalize_staging_dir(
            paths,
            spec,
            &category,
            &version,
            &pkg_parent,
            &staging_dir,
            recorded_files,
        )
    })();

    if install_res.is_err() {
        let _ = remove_dir_all_with_retry(&staging_dir);
    }
    install_res
}

/// 将已校验字节数组原子安装到 `~/.lukit/runtimes/<category>/<id>/<version>/`（供单元测试复用）
#[allow(dead_code)]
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

    let seq = TEMP_DIR_SEQ.fetch_add(1, Ordering::Relaxed);
    let staging_dir =
        pkg_parent.join(format!(".staging-{}-{}-{seq}", version, std::process::id()));
    if staging_dir.exists() {
        let _ = remove_dir_all_with_retry(&staging_dir);
    }
    fs::create_dir_all(&staging_dir)?;

    let install_res = (|| -> LukitResult<InstalledRuntimePackage> {
        let mut recorded_files = Vec::new();
        for (meta, bytes) in verified_files {
            verify_sha256(bytes, &meta.sha256)?;
            if meta.extract_zip {
                let extracted = extract_verified_zip_reader(Cursor::new(bytes), &staging_dir)?;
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
        finalize_staging_dir(
            paths,
            spec,
            &category,
            &version,
            &pkg_parent,
            &staging_dir,
            recorded_files,
        )
    })();

    if install_res.is_err() {
        let _ = remove_dir_all_with_retry(&staging_dir);
    }
    install_res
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
        Some(cat) => match validate_safe_segment(cat, "runtime category") {
            Ok(safe) => vec![safe],
            Err(_) => return Vec::new(),
        },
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
