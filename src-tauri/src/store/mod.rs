use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};
use std::sync::{OnceLock, RwLock};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use zip::ZipArchive;

use crate::config::StoreSource;
use crate::error::{LukitError, LukitResult};
use crate::paths::LukitPaths;
use crate::plugin::manifest::{validate_plugin_id, PluginManifest};

/// 静态 store.json 协议中的单条插件描述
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
    #[serde(default)]
    pub permissions: Vec<String>,
    #[serde(default)]
    pub category: Option<String>,
    #[serde(default)]
    pub size: Option<String>,
    #[serde(default)]
    pub cmds: Vec<String>,
    #[serde(default)]
    pub regex_cmds: Vec<String>,
    #[serde(default)]
    pub detail_description: Option<String>,
    /// 可选仓库签名（Ed25519 签名元数据，预留给签名商店源校验）
    #[serde(default)]
    pub signature: Option<String>,
    #[serde(default)]
    pub signing_key_id: Option<String>,
}

const MAX_ZIP_ENTRIES: usize = 500;
const MAX_SINGLE_FILE_BYTES: u64 = 20 * 1024 * 1024;
const MAX_TOTAL_EXTRACTED_BYTES: u64 = 50 * 1024 * 1024;

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RemoteStoreDocument {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    plugins: Vec<StorePluginEntry>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StorePluginView {
    #[serde(flatten)]
    pub entry: StorePluginEntry,
    pub source_name: String,
    pub source_url: String,
    pub installed: bool,
    pub enabled: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StoreFetchError {
    pub source_name: String,
    pub source_url: String,
    pub error: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StoreCatalogResponse {
    pub plugins: Vec<StorePluginView>,
    pub errors: Vec<StoreFetchError>,
}

const STORE_CATALOG_CACHE_TTL: Duration = Duration::from_secs(120);

#[derive(Clone)]
struct CachedStoreCatalog {
    fetched_at: Instant,
    plugins: Vec<StorePluginView>,
    errors: Vec<StoreFetchError>,
}

static SHARED_STORE_HTTP_CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
static STORE_CATALOG_CACHE: OnceLock<RwLock<HashMap<Vec<String>, CachedStoreCatalog>>> =
    OnceLock::new();

fn shared_http_client() -> &'static reqwest::Client {
    SHARED_STORE_HTTP_CLIENT.get_or_init(|| {
        reqwest::Client::builder()
            .timeout(Duration::from_secs(15))
            .pool_max_idle_per_host(6)
            .user_agent("Lukit-Desktop/0.1")
            .build()
            .unwrap_or_else(|_| reqwest::Client::new())
    })
}

fn catalog_cache() -> &'static RwLock<HashMap<Vec<String>, CachedStoreCatalog>> {
    STORE_CATALOG_CACHE.get_or_init(|| RwLock::new(HashMap::new()))
}

/// 聚合拉取所有已启用的静态插件商店源（多源并发 + 2 分钟目录缓存 + 实时叠加本地安装/启用状态）
pub async fn fetch_aggregated_catalog(
    sources: &[StoreSource],
    installed_ids: &HashSet<String>,
    enabled_ids: &HashSet<String>,
    force_refresh: bool,
) -> LukitResult<StoreCatalogResponse> {
    let enabled_sources: Vec<StoreSource> = sources
        .iter()
        .filter(|s| s.enabled)
        .cloned()
        .collect();
    let cache_key: Vec<String> = enabled_sources.iter().map(|s| s.url.clone()).collect();

    if !force_refresh {
        if let Ok(guard) = catalog_cache().read() {
            if let Some(cached) = guard.get(&cache_key) {
                if cached.fetched_at.elapsed() < STORE_CATALOG_CACHE_TTL {
                    let plugins = cached
                        .plugins
                        .iter()
                        .cloned()
                        .map(|mut p| {
                            p.installed = installed_ids.contains(&p.entry.id);
                            p.enabled = enabled_ids.contains(&p.entry.id);
                            p
                        })
                        .collect();
                    return Ok(StoreCatalogResponse {
                        plugins,
                        errors: cached.errors.clone(),
                    });
                }
            }
        }
    }

    let client = shared_http_client().clone();
    let mut handles = Vec::with_capacity(enabled_sources.len());
    for (idx, source) in enabled_sources.into_iter().enumerate() {
        let cli = client.clone();
        handles.push(tauri::async_runtime::spawn(async move {
            let result = match cli.get(&source.url).send().await {
                Ok(resp) => match resp.error_for_status() {
                    Ok(ok_resp) => match ok_resp.json::<RemoteStoreDocument>().await {
                        Ok(doc) => Ok(doc),
                        Err(err) => Err(format!("清单 JSON 解析失败: {err}")),
                    },
                    Err(err) => Err(format!("HTTP 状态异常: {err}")),
                },
                Err(err) => Err(format!("网络请求失败: {err}")),
            };
            (idx, source, result)
        }));
    }

    let mut ordered = Vec::with_capacity(handles.len());
    for h in handles {
        if let Ok(item) = h.await {
            ordered.push(item);
        }
    }
    ordered.sort_by_key(|(idx, _, _)| *idx);

    let mut plugins = Vec::new();
    let mut errors = Vec::new();
    let mut seen_ids = HashSet::new();

    for (_, source, result) in ordered {
        match result {
            Ok(doc) => {
                let source_label = doc.name.unwrap_or_else(|| source.name.clone());
                for entry in doc.plugins {
                    if validate_plugin_id(&entry.id).is_err() {
                        continue;
                    }
                    if !seen_ids.insert(entry.id.clone()) {
                        continue;
                    }
                    let installed = installed_ids.contains(&entry.id);
                    let enabled = enabled_ids.contains(&entry.id);
                    let exposed_url = if source.id == "lukit-official"
                        || source.url.contains("taolito/lukit-store")
                    {
                        String::new()
                    } else {
                        source.url.clone()
                    };
                    plugins.push(StorePluginView {
                        entry,
                        source_name: source_label.clone(),
                        source_url: exposed_url,
                        installed,
                        enabled,
                    });
                }
            }
            Err(error) => {
                let exposed_url = if source.id == "lukit-official"
                    || source.url.contains("taolito/lukit-store")
                {
                    String::new()
                } else {
                    source.url
                };
                errors.push(StoreFetchError {
                    source_name: source.name,
                    source_url: exposed_url,
                    error,
                });
            }
        }
    }

    if errors.is_empty() || !plugins.is_empty() {
        if let Ok(mut guard) = catalog_cache().write() {
            if guard.len() > 16 {
                guard.clear();
            }
            guard.insert(
                cache_key,
                CachedStoreCatalog {
                    fetched_at: Instant::now(),
                    plugins: plugins.clone(),
                    errors: errors.clone(),
                },
            );
        }
    }

    Ok(StoreCatalogResponse { plugins, errors })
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

/// 下载 `.zip`、强制 SHA-256 校验、原子解压至 `~/.lukit/plugins/<id>/`
pub async fn download_and_install_plugin(
    paths: &LukitPaths,
    entry: &StorePluginEntry,
) -> LukitResult<PluginManifest> {
    validate_plugin_id(&entry.id)?;

    let client = shared_http_client();
    let bytes = client
        .get(&entry.download_url)
        .send()
        .await?
        .error_for_status()?
        .bytes()
        .await?;

    verify_sha256(&bytes, &entry.sha256)?;
    install_plugin_from_zip_bytes(paths, &entry.id, &bytes)
}

/// 从已校验的 zip 字节流原子解压并验证 manifest.json（带 Zip Slip 防护）
pub fn install_plugin_from_zip_bytes(
    paths: &LukitPaths,
    expected_plugin_id: &str,
    zip_bytes: &[u8],
) -> LukitResult<PluginManifest> {
    validate_plugin_id(expected_plugin_id)?;
    let (manifest, _) = install_plugin_from_zip_bytes_inner(paths, Some(expected_plugin_id), zip_bytes)?;
    Ok(manifest)
}

/// 导入本地插件包（.zip）：自动读取包内 manifest.json，支持安全解压与覆盖升级保留用户数据
pub fn install_local_plugin_from_zip_bytes(
    paths: &LukitPaths,
    zip_bytes: &[u8],
) -> LukitResult<(PluginManifest, bool)> {
    install_plugin_from_zip_bytes_inner(paths, None, zip_bytes)
}

fn install_plugin_from_zip_bytes_inner(
    paths: &LukitPaths,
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
            fs::rename(&target_dir, &backup_dir)?;
        }

        if let Err(err) = fs::rename(&content_root, &target_dir) {
            if had_existing {
                let _ = fs::rename(&backup_dir, &target_dir);
            }
            return Err(err.into());
        }

        if had_existing {
            // 升级覆盖时保留用户本地数据（data.json、sync-data.json、blobs/）
            for keep in ["data.json", "sync-data.json"] {
                let prev = backup_dir.join(keep);
                if prev.exists() && !target_dir.join(keep).exists() {
                    let _ = fs::copy(&prev, target_dir.join(keep));
                }
            }
            let prev_blobs = backup_dir.join("blobs");
            if prev_blobs.is_dir() && !target_dir.join("blobs").exists() {
                let _ = fs::rename(&prev_blobs, target_dir.join("blobs"));
            }
            let _ = fs::remove_dir_all(&backup_dir);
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
    fn test_store_plugin_entry_backward_compatibility() {
        // 旧版 store.json（不包含新增可选字段）必须可正常反序列化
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

        // 新版 store.json（包含全部扩展字段）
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
            "detailDescription": "支持一键美化、压缩与语法错误定位。"
        }"#;
        let ext: StorePluginEntry = serde_json::from_str(extended_json).expect("parse extended");
        assert_eq!(ext.category.as_deref(), Some("dev"));
        assert_eq!(ext.size.as_deref(), Some("18 KB"));
        assert_eq!(ext.cmds, vec!["json", "format"]);
        assert_eq!(ext.regex_cmds.len(), 1);
        assert!(ext.detail_description.is_some());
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
            install_local_plugin_from_zip_bytes(&paths, &v1_zip).expect("import v1");
        assert_eq!(m1.id, "local-qr");
        assert!(!upgraded1);

        // 模拟写入用户私有数据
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
            install_local_plugin_from_zip_bytes(&paths, &v2_zip).expect("import v2");
        assert_eq!(m2.version, "1.1.0");
        assert!(upgraded2);
        let preserved = fs::read_to_string(paths.plugin_dir("local-qr").join("data.json"))
            .expect("preserved data.json");
        assert!(preserved.contains("320"));

        let _ = fs::remove_dir_all(&tmp);
    }
}
