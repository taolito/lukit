use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::error::{LukitError, LukitResult};

pub const EVENT_STORE_CATALOG_UPDATED: &str = "lukit://store-catalog-updated";
pub const EVENT_PLUGIN_INSTALL_PROGRESS: &str = "lukit://plugin-install-progress";
pub const EVENT_PLUGINS_AUTO_UPDATED: &str = "lukit://plugins-auto-updated";
pub const DEFAULT_STORE_NAME: &str = "Lukit 官方社区源";

pub(super) const MAX_ZIP_ENTRIES: usize = 500;
pub(super) const MAX_SINGLE_FILE_BYTES: u64 = 20 * 1024 * 1024;
pub(super) const MAX_TOTAL_EXTRACTED_BYTES: u64 = 50 * 1024 * 1024;

/// 多源 CDN 节点（按优先级错峰竞速：1.2s 无响应即并发回退下一节点，并记住本次会话最快节点）
pub(super) const OFFICIAL_STORE_BASES: &[&str] = &[
    "https://taolito.github.io/lukit-store/",
    "https://cdn.jsdelivr.net/gh/taolito/lukit-store@main/",
    "https://raw.githubusercontent.com/taolito/lukit-store/main/",
];

pub(super) const CDN_STAGGER_MS: u64 = 1200;
pub(super) const STORE_CATALOG_CACHE_TTL: Duration = Duration::from_secs(120);

fn deserialize_null_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    T: Default + Deserialize<'de>,
    D: serde::Deserializer<'de>,
{
    Ok(Option::<T>::deserialize(deserializer)?.unwrap_or_default())
}

pub(super) fn now_epoch_ms() -> u64 {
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
    /// 插件当前版本更新时间（ISO-8601，取 Release 发布时间与产物更新时间的较新值）
    #[serde(default)]
    pub updated_at: Option<String>,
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
    /// 插件要求的最低 Lukit 宿主版本号（如 "0.2.56"），低版本宿主安装前直接提示升级
    #[serde(default)]
    pub min_host_version: Option<String>,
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
    #[serde(default)]
    pub published_at: Option<String>,
    #[serde(default)]
    pub updated_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct DiskStoreDetailCache {
    pub(super) version: String,
    pub(super) active_base: Option<String>,
    pub(super) detail: StorePluginDetail,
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

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct RemoteStoreDocument {
    #[serde(default)]
    pub(super) name: Option<String>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub(super) featured: Vec<String>,
    #[serde(default)]
    pub(super) plugins: Vec<StorePluginEntry>,
}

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
pub(super) struct DiskStoreCatalog {
    pub(super) source_name: String,
    pub(super) etag: Option<String>,
    pub(super) active_base: Option<String>,
    pub(super) saved_at_ms: u64,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub(super) featured: Vec<String>,
    pub(super) plugins: Vec<StorePluginEntry>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AutoUpdatedPluginInfo {
    pub id: String,
    pub name: String,
    pub from_version: String,
    pub to_version: String,
}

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

/// 判断当前宿主版本是否满足插件声明的最低宿主版本要求（min_required 为空时一律兼容）
pub fn is_host_version_compatible(current_host: &str, min_required: Option<&str>) -> bool {
    let Some(req) = min_required.map(str::trim).filter(|s| !s.is_empty()) else {
        return true;
    };
    !is_newer_version(req, current_host)
}

/// 安装前强校验当前 Lukit 宿主版本是否满足插件声明的 `minHostVersion`
pub fn ensure_host_version_compatible(
    plugin_name: &str,
    min_required: Option<&str>,
) -> LukitResult<()> {
    let current = env!("CARGO_PKG_VERSION");
    if is_host_version_compatible(current, min_required) {
        return Ok(());
    }
    let req = min_required.unwrap_or_default().trim();
    Err(LukitError::InvalidPluginPackage(format!(
        "插件「{plugin_name}」要求 Lukit v{req} 或更高版本（当前宿主版本为 v{current}），请先升级 Lukit 后再安装"
    )))
}
