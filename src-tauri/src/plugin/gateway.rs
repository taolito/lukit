use std::fs;
use std::process::Command;

use serde_json::{json, Value};

use crate::config::{load_config, load_enabled_plugins, write_json_atomic};
use crate::crypto::{
    decrypt_secret, decrypt_secrets_in_value, encrypt_marked_secrets_in_value, encrypt_secret,
};
use crate::error::{LukitError, LukitResult};
use crate::paths::LukitPaths;
use crate::plugin::manifest::{validate_plugin_id, PluginManifest};
use crate::sync::{
    delete_plugin_sync_data, max_plugin_sync_bytes, plugin_sync_used_bytes, read_plugin_sync_data,
    write_plugin_sync_data,
};

/// Rust 侧强校验：验证插件已启用且 manifest.json 中明确声明了对应权限
pub fn verify_plugin_permission(
    paths: &LukitPaths,
    plugin_id: &str,
    required_permission: &str,
) -> LukitResult<PluginManifest> {
    validate_plugin_id(plugin_id)?;

    let enabled = load_enabled_plugins(paths)?;
    if !enabled.iter().any(|id| id == plugin_id) {
        return Err(LukitError::PluginNotEnabled(plugin_id.to_string()));
    }

    let manifest_path = paths.plugin_dir(plugin_id).join("manifest.json");
    let raw = fs::read_to_string(&manifest_path)
        .map_err(|_| LukitError::PluginNotEnabled(plugin_id.to_string()))?;
    let manifest: PluginManifest = serde_json::from_str(&raw)?;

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

/// 统一的高危 IPC 权限网关分发入口
pub fn dispatch_plugin_action(
    paths: &LukitPaths,
    plugin_id: &str,
    action: &str,
    payload: Value,
) -> LukitResult<Value> {
    match action {
        "clipboard.read" => {
            verify_plugin_permission(paths, plugin_id, "clipboard.read")?;
            let mut clipboard =
                arboard::Clipboard::new().map_err(|e| LukitError::Clipboard(e.to_string()))?;
            let text = clipboard
                .get_text()
                .map_err(|e| LukitError::Clipboard(e.to_string()))?;
            Ok(json!({ "text": text }))
        }
        "clipboard.write" => {
            verify_plugin_permission(paths, plugin_id, "clipboard.write")?;
            let text = payload
                .get("text")
                .and_then(|v| v.as_str())
                .ok_or_else(|| {
                    LukitError::InvalidPluginAction("clipboard.write 缺少字符串参数 text".into())
                })?;
            let mut clipboard =
                arboard::Clipboard::new().map_err(|e| LukitError::Clipboard(e.to_string()))?;
            clipboard
                .set_text(text.to_string())
                .map_err(|e| LukitError::Clipboard(e.to_string()))?;
            Ok(json!({ "ok": true }))
        }
        // 仅本地持久化配置（不参与 WebDAV 同步）
        "fs.read" => {
            verify_plugin_permission(paths, plugin_id, "fs.read")?;
            let data_path = paths.plugin_dir(plugin_id).join("data.json");
            if !data_path.exists() {
                return Ok(json!({}));
            }
            let raw = fs::read_to_string(&data_path)?;
            let parsed: Value = serde_json::from_str(&raw)?;
            Ok(parsed)
        }
        "fs.write" => {
            verify_plugin_permission(paths, plugin_id, "fs.write")?;
            let data = payload.get("data").cloned().ok_or_else(|| {
                LukitError::InvalidPluginAction("fs.write 缺少参数 data".into())
            })?;
            let data_path = paths.plugin_dir(plugin_id).join("data.json");
            write_json_atomic(&data_path, &data)?;
            Ok(json!({ "ok": true }))
        }
        // 可同步配置 API（随 WebDAV 同步，受单插件最大数据量限制；系统自动处理隐私字段加解密）
        "sync.read" => {
            verify_plugin_permission(paths, plugin_id, "sync.read")?;
            let mut data = read_plugin_sync_data(paths, plugin_id)?;
            let cfg = load_config(paths);
            if cfg.webdav.encrypt_enabled {
                decrypt_secrets_in_value(paths, &mut data)?;
            }
            Ok(data)
        }
        "sync.write" => {
            verify_plugin_permission(paths, plugin_id, "sync.write")?;
            let mut data = payload.get("data").cloned().ok_or_else(|| {
                LukitError::InvalidPluginAction("sync.write 缺少参数 data".into())
            })?;
            let secret_fields: Vec<String> = payload
                .get("secretFields")
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|v| v.as_str().map(String::from))
                        .collect()
                })
                .unwrap_or_default();
            let cfg = load_config(paths);
            encrypt_marked_secrets_in_value(
                paths,
                &mut data,
                &secret_fields,
                cfg.webdav.encrypt_enabled,
            )?;
            let max_bytes = max_plugin_sync_bytes(&cfg);
            let size_bytes = write_plugin_sync_data(paths, plugin_id, &data, max_bytes)?;
            Ok(json!({
                "ok": true,
                "sizeBytes": size_bytes,
                "maxBytes": max_bytes,
                "encrypted": cfg.webdav.encrypt_enabled,
            }))
        }
        "sync.delete" => {
            verify_plugin_permission(paths, plugin_id, "sync.write")?;
            delete_plugin_sync_data(paths, plugin_id)?;
            Ok(json!({ "ok": true }))
        }
        "sync.quota" => {
            if verify_plugin_permission(paths, plugin_id, "sync.read").is_err() {
                verify_plugin_permission(paths, plugin_id, "sync.write")?;
            }
            let cfg = load_config(paths);
            let max_bytes = max_plugin_sync_bytes(&cfg);
            let used_bytes = plugin_sync_used_bytes(paths, plugin_id)?;
            Ok(json!({
                "usedBytes": used_bytes,
                "maxBytes": max_bytes,
            }))
        }
        // 统一隐私信息加解密入口（与主程序共用 AES-256-GCM 主密钥）
        "crypto.encrypt" => {
            verify_plugin_permission(paths, plugin_id, "crypto")?;
            let plaintext = payload
                .get("plaintext")
                .and_then(|v| v.as_str())
                .ok_or_else(|| {
                    LukitError::InvalidPluginAction("crypto.encrypt 缺少字符串参数 plaintext".into())
                })?;
            let ciphertext = encrypt_secret(paths, plaintext)?;
            Ok(json!({ "ciphertext": ciphertext }))
        }
        "crypto.decrypt" => {
            verify_plugin_permission(paths, plugin_id, "crypto")?;
            let ciphertext = payload
                .get("ciphertext")
                .and_then(|v| v.as_str())
                .ok_or_else(|| {
                    LukitError::InvalidPluginAction("crypto.decrypt 缺少字符串参数 ciphertext".into())
                })?;
            let plaintext = decrypt_secret(paths, ciphertext)?;
            Ok(json!({ "plaintext": plaintext }))
        }
        "shell.exec" => {
            verify_plugin_permission(paths, plugin_id, "shell.exec")?;
            let command = payload
                .get("command")
                .and_then(|v| v.as_str())
                .filter(|s| !s.trim().is_empty())
                .ok_or_else(|| {
                    LukitError::InvalidPluginAction("shell.exec 缺少参数 command".into())
                })?;
            let args: Vec<String> = payload
                .get("args")
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|v| v.as_str().map(String::from))
                        .collect()
                })
                .unwrap_or_default();
            let output = Command::new(command).args(&args).output()?;
            Ok(json!({
                "status": output.status.code(),
                "stdout": String::from_utf8_lossy(&output.stdout),
                "stderr": String::from_utf8_lossy(&output.stderr),
            }))
        }
        other => Err(LukitError::InvalidPluginAction(other.to_string())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::ensure_default_files;
    use crate::plugin::builtin::{ensure_builtin_plugins, BUILTIN_JSON_FORMATTER_ID};

    #[test]
    fn test_permission_gateway_allows_and_denies() {
        let tmp = std::env::temp_dir().join(format!("lukit_gw_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        let paths = LukitPaths::from_root(tmp.clone());

        ensure_default_files(&paths).expect("defaults");
        ensure_builtin_plugins(&paths).expect("builtin");

        assert!(
            verify_plugin_permission(&paths, BUILTIN_JSON_FORMATTER_ID, "clipboard.read").is_ok()
        );
        let denied = dispatch_plugin_action(
            &paths,
            BUILTIN_JSON_FORMATTER_ID,
            "shell.exec",
            json!({"command": "echo", "args": ["hi"]}),
        );
        assert!(matches!(denied, Err(LukitError::PermissionDenied { .. })));

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn test_plugin_private_data_read_write() {
        let tmp = std::env::temp_dir().join(format!("lukit_fs_gw_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        let paths = LukitPaths::from_root(tmp.clone());

        ensure_default_files(&paths).expect("defaults");
        ensure_builtin_plugins(&paths).expect("builtin");

        dispatch_plugin_action(
            &paths,
            BUILTIN_JSON_FORMATTER_ID,
            "fs.write",
            json!({ "data": { "indent": 4 } }),
        )
        .expect("write data.json");

        let read_back = dispatch_plugin_action(
            &paths,
            BUILTIN_JSON_FORMATTER_ID,
            "fs.read",
            json!({}),
        )
        .expect("read data.json");
        assert_eq!(read_back.get("indent").and_then(|v| v.as_u64()), Some(4));

        let _ = fs::remove_dir_all(&tmp);
    }
}
