mod attachment;
mod dispatch_async;
mod dispatch_sync;
mod http;
mod system_io;
#[cfg(test)]
mod tests;

use crate::error::{LukitError, LukitResult};
use crate::paths::LukitPaths;
use crate::plugin::cache::get_enabled_manifest_cached;
use crate::plugin::manifest::PluginManifest;

#[allow(unused_imports)]
pub use dispatch_async::dispatch_plugin_action_async;
#[allow(unused_imports)]
pub use dispatch_sync::dispatch_plugin_action;
#[allow(unused_imports)]
pub use system_io::{
    decode_image_base64_to_rgba, decode_png_bytes_to_rgba, rgba_to_png_base64, rgba_to_png_bytes,
};
pub use attachment::{clear_plugin_attachment_scope, set_plugin_attachment_scope};
pub(crate) use system_io::{open_external_url, pick_open_file, FileDialogFilter};

pub(super) const MAX_HTTP_RESPONSE_BYTES: usize = 5 * 1024 * 1024;
pub(super) const HTTP_TIMEOUT_SECS: u64 = 15;
pub(super) const MAX_BLOB_BYTES: usize = 10 * 1024 * 1024;
pub(super) const MAX_PLUGIN_BLOBS_TOTAL_BYTES: usize = 50 * 1024 * 1024;

/// 读取并校验插件已启用（优先命中进程内存缓存）
pub(super) fn load_enabled_manifest(paths: &LukitPaths, plugin_id: &str) -> LukitResult<PluginManifest> {
    get_enabled_manifest_cached(paths, plugin_id)
}

/// Rust 侧强校验：验证插件已启用且 manifest.json 中明确声明了对应权限
pub fn verify_plugin_permission(
    paths: &LukitPaths,
    plugin_id: &str,
    required_permission: &str,
) -> LukitResult<PluginManifest> {
    let manifest = load_enabled_manifest(paths, plugin_id)?;

    if !manifest
        .permissions
        .iter()
        .any(|p| p == required_permission)
    {
        return Err(LukitError::PermissionDenied {
            plugin_id: plugin_id.to_string(),
            permission: required_permission.to_string(),
        });
    }

    Ok(manifest)
}

/// 严格校验插件二进制存储 key，杜绝目录穿越
pub fn validate_blob_key(key: &str) -> LukitResult<()> {
    let valid = !key.is_empty()
        && key.len() <= 96
        && !key.starts_with('.')
        && !key.contains("..")
        && key
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.');
    if !valid {
        return Err(LukitError::InvalidPluginAction(format!(
            "非法的二进制存储键名：{key}"
        )));
    }
    Ok(())
}

/// 校验插件是否声明了目标域名的 http.fetch 权限（支持 `http.fetch:api.example.com` 或 `http.fetch:*.example.com`）
pub fn is_http_host_allowed(permissions: &[String], host: &str) -> bool {
    let target = host.trim().to_ascii_lowercase();
    if target.is_empty() {
        return false;
    }

    for perm in permissions {
        let Some(pattern_raw) = perm.strip_prefix("http.fetch:") else {
            continue;
        };
        let pattern = pattern_raw.trim().to_ascii_lowercase();
        if pattern.is_empty() {
            continue;
        }
        if pattern == target {
            return true;
        }
        if let Some(suffix) = pattern.strip_prefix("*.") {
            if !suffix.is_empty() && target.ends_with(suffix) && target.len() > suffix.len() {
                let prefix_end = target.len() - suffix.len();
                if target.as_bytes().get(prefix_end - 1) == Some(&b'.') {
                    return true;
                }
            }
        }
    }

    false
}

/// 仅允许安全的外链协议，阻止 file:// / javascript: / cmd: 等危险 URI
pub fn validate_external_url(raw: &str) -> LukitResult<String> {
    let trimmed = raw.trim();
    let parsed = reqwest::Url::parse(trimmed)
        .map_err(|e| LukitError::InvalidPluginAction(format!("无效 URL：{e}")))?;
    match parsed.scheme() {
        "http" | "https" | "mailto" => Ok(parsed.to_string()),
        scheme => Err(LukitError::InvalidPluginAction(format!(
            "禁止打开不安全的协议：{scheme}"
        ))),
    }
}

