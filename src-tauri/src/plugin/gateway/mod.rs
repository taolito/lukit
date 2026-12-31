pub mod media_scope;
pub mod ocr;
pub mod runtime_pool;
pub mod stream;
mod attachment;
mod codec_crypto;
mod dispatch_async;
mod dispatch_sync;
mod http;
mod notification;
pub(crate) use notification::APP_USER_MODEL_ID;
mod system_io;
#[cfg(test)]
mod tests;

use crate::error::{LukitError, LukitResult};
use crate::paths::LukitPaths;
use crate::plugin::cache::get_enabled_manifest_cached;
use crate::plugin::manifest::PluginManifest;

#[allow(unused_imports)]
pub use dispatch_async::dispatch_plugin_action_async;
pub(crate) use dispatch_async::invoke_oneshot_sidecar_rpc;
#[allow(unused_imports)]
pub use dispatch_sync::dispatch_plugin_action;
#[allow(unused_imports)]
pub use system_io::{
    decode_image_base64_to_rgba, decode_png_bytes_to_rgba, rgba_to_png_base64, rgba_to_png_bytes,
    rgba_to_png_bytes_with_compression, PngCompression,
};
pub use attachment::{clear_plugin_attachment_scope, set_plugin_attachment_scope};
pub(crate) use system_io::{
    open_external_url, pick_open_file, strip_windows_verbatim_prefix, FileDialogFilter,
};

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

fn is_private_ipv4(v4: std::net::Ipv4Addr) -> bool {
    let octets = v4.octets();
    let is_cgnat = octets[0] == 100 && (octets[1] & 0b1100_0000) == 64; // 100.64.0.0/10 RFC 6598
    v4.is_loopback()
        || v4.is_private()
        || v4.is_link_local()
        || v4.is_unspecified()
        || v4.is_broadcast()
        || v4.is_multicast()
        || is_cgnat
}

pub(crate) fn is_private_ip(ip: std::net::IpAddr) -> bool {
    match ip {
        std::net::IpAddr::V4(v4) => is_private_ipv4(v4),
        std::net::IpAddr::V6(v6) => {
            if let Some(mapped_v4) = v6.to_ipv4_mapped() {
                return is_private_ipv4(mapped_v4);
            }
            v6.is_loopback()
                || v6.is_unspecified()
                || v6.is_multicast()
                || (v6.segments()[0] & 0xfe00) == 0xfc00 // fc00::/7 ULA
                || (v6.segments()[0] & 0xffc0) == 0xfe80 // fe80::/10 link-local
        }
    }
}

/// 判断目标主机名是否为回环/内网私有地址（用于拦截通过重定向或通配权限触发的 SSRF）
pub fn is_private_or_loopback_host(host: &str) -> bool {
    let trimmed = host.trim().trim_matches(['[', ']']).to_ascii_lowercase();
    if trimmed.is_empty()
        || trimmed == "localhost"
        || trimmed.ends_with(".localhost")
        || trimmed.ends_with(".local")
    {
        return true;
    }
    if let Ok(ip) = trimmed.parse::<std::net::IpAddr>() {
        return is_private_ip(ip);
    }
    false
}

/// 校验插件是否显式精确声明了该主机权限（不接受通配符），用于按需放行本地开发服务如 `http.fetch:localhost`
pub fn is_http_host_explicitly_declared(permissions: &[String], host: &str) -> bool {
    let target = host.trim().to_ascii_lowercase();
    permissions.iter().any(|perm| {
        perm.strip_prefix("http.fetch:")
            .map(|p| p.trim().to_ascii_lowercase() == target)
            .unwrap_or(false)
    })
}

/// 校验插件是否具备执行指定命令的权限（兼容旧 `shell.exec` 与细粒度 `shell.exec:<binary>`；
/// 细粒度权限仅允许裸命令名走系统 PATH 解析，严禁路径分隔符与 `.bat`/`.cmd` 劫持）
pub fn is_shell_command_allowed(permissions: &[String], command: &str) -> bool {
    if permissions.iter().any(|p| p == "shell.exec") {
        return true;
    }
    let cmd_trimmed = command.trim();
    if cmd_trimmed.is_empty()
        || cmd_trimmed.contains('/')
        || cmd_trimmed.contains('\\')
        || cmd_trimmed.contains(':')
        || cmd_trimmed.contains("..")
    {
        return false;
    }
    let cmd_name = cmd_trimmed.to_ascii_lowercase();
    let cmd_stem = cmd_name.strip_suffix(".exe").unwrap_or(&cmd_name);

    permissions.iter().any(|p| {
        let Some(allowed_raw) = p.strip_prefix("shell.exec:") else {
            return false;
        };
        let allowed = allowed_raw.trim().to_ascii_lowercase();
        if allowed.is_empty()
            || allowed.contains('/')
            || allowed.contains('\\')
            || allowed.contains(':')
        {
            return false;
        }
        let allowed_stem = allowed.strip_suffix(".exe").unwrap_or(&allowed);
        allowed == cmd_name || (allowed_stem == cmd_stem && (cmd_name == cmd_stem || cmd_name.ends_with(".exe")))
    })
}

/// 针对细粒度 `shell.exec:<binary>` 权限，显式从系统 `PATH` 解析可执行文件绝对路径：
/// 跳过空段、`.`、`plugin_dir` 与当前 `cwd`，且在 Windows 上仅允许直接 PE（`.exe`/`.com`），杜绝 `.bat`/`.cmd` 与同目录劫持。
pub(crate) fn resolve_shell_exec_from_path(
    command: &str,
    excluded_dirs: &[&std::path::Path],
) -> LukitResult<std::path::PathBuf> {
    let cmd_trimmed = command.trim();
    let excluded_canon: Vec<std::path::PathBuf> = excluded_dirs
        .iter()
        .map(|d| std::fs::canonicalize(d).unwrap_or_else(|_| d.to_path_buf()))
        .collect();
    let path_var = std::env::var_os("PATH").unwrap_or_default();

    #[cfg(target_os = "windows")]
    let candidates: Vec<String> = {
        let lower = cmd_trimmed.to_ascii_lowercase();
        if lower.ends_with(".exe") || lower.ends_with(".com") {
            vec![cmd_trimmed.to_string()]
        } else if lower.contains('.') {
            return Err(LukitError::InvalidPluginAction(format!(
                "细粒度 shell.exec 仅允许直接可执行文件（.exe/.com）：{cmd_trimmed}"
            )));
        } else {
            vec![format!("{cmd_trimmed}.exe"), format!("{cmd_trimmed}.com")]
        }
    };
    #[cfg(not(target_os = "windows"))]
    let candidates: Vec<String> = vec![cmd_trimmed.to_string()];

    for raw_dir in std::env::split_paths(&path_var) {
        if raw_dir.as_os_str().is_empty() || raw_dir == std::path::Path::new(".") || !raw_dir.is_absolute() {
            continue;
        }
        let dir_canon = std::fs::canonicalize(&raw_dir).unwrap_or_else(|_| raw_dir.clone());
        if excluded_canon
            .iter()
            .any(|ex| dir_canon == *ex || dir_canon.starts_with(ex))
        {
            continue;
        }
        for name in &candidates {
            let full = raw_dir.join(name);
            if full.is_file() {
                return Ok(full);
            }
        }
    }

    Err(LukitError::InvalidPluginAction(format!(
        "在系统 PATH 中未找到受信任的可执行文件：{cmd_trimmed}"
    )))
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

/// 将原始字节原子写入插件私有二进制存储并执行配额校验，返回 (size_bytes, total_bytes)
pub(super) fn write_plugin_blob_bytes(
    paths: &LukitPaths,
    plugin_id: &str,
    key: &str,
    bytes: &[u8],
) -> LukitResult<(usize, usize)> {
    validate_blob_key(key)?;
    if bytes.len() > MAX_BLOB_BYTES {
        return Err(LukitError::InvalidPluginAction(format!(
            "单个二进制附件不能超过 {} MB",
            MAX_BLOB_BYTES / (1024 * 1024)
        )));
    }
    let blobs_dir = paths.plugin_blobs_dir(plugin_id);
    let target = blobs_dir.join(key);
    let existing = std::fs::metadata(&target)
        .map(|m| m.len() as usize)
        .unwrap_or(0);
    let total = system_io::dir_total_bytes(&blobs_dir).saturating_sub(existing) + bytes.len();
    if total > MAX_PLUGIN_BLOBS_TOTAL_BYTES {
        return Err(LukitError::InvalidPluginAction(format!(
            "插件二进制存储总容量超出 {} MB 上限",
            MAX_PLUGIN_BLOBS_TOTAL_BYTES / (1024 * 1024)
        )));
    }
    system_io::write_bytes_atomic(&target, bytes)?;
    Ok((bytes.len(), total))
}

pub(crate) use http::clear_pinned_http_clients;
pub use system_io::{
    clear_plugin_save_targets, get_taskbar_appearance, notify_fullscreen_watcher,
    release_dxgi_state, start_fullscreen_watcher, start_system_event_watchers,
};
