use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use tauri::AppHandle;

use crate::error::LukitResult;
use crate::paths::LukitPaths;
use crate::plugin::cache::get_enabled_manifest_cached;

fn deeplink_queue_dir(paths: &LukitPaths) -> PathBuf {
    paths.root.join("ipc").join("deeplink")
}

/// 解析后的 `lukit://` 外部深度链接目标
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LukitDeepLink {
    Plugin {
        plugin_id: String,
        feature_code: String,
        route: Option<String>,
        params: Option<serde_json::Value>,
    },
    View(String),
    HandoffText {
        text: String,
        target_plugin_id: Option<String>,
        feature_code: Option<String>,
    },
}

/// 解析 `lukit://plugin/<id>[/<feature>][?route=...&params=...]`、`lukit://view/<settings|store|task-manager>` 或 `lukit://handoff?text=...`
pub fn parse_lukit_deep_link(raw: &str) -> Option<LukitDeepLink> {
    let trimmed = raw.trim().trim_matches('"');
    let path_part = trimmed.split(['?', '#']).next().unwrap_or(trimmed);
    let path_lower = path_part.to_ascii_lowercase();
    if path_lower.contains("..") || path_lower.contains("%2e%2e") || path_lower.contains('\\') {
        return None;
    }
    let parsed = reqwest::Url::parse(trimmed).ok()?;
    if !parsed.scheme().eq_ignore_ascii_case("lukit") {
        return None;
    }
    let host = parsed.host_str()?.trim().to_ascii_lowercase();
    let segments: Vec<&str> = parsed
        .path_segments()
        .map(|s| s.filter(|p| !p.trim().is_empty()).collect())
        .unwrap_or_default();
    let query_map: std::collections::HashMap<String, String> = parsed
        .query_pairs()
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect();

    match host.as_str() {
        "plugin" => {
            let plugin_id = segments.first()?.trim().to_string();
            if crate::plugin::manifest::validate_plugin_id(&plugin_id).is_err() {
                return None;
            }
            let feature_code = segments
                .get(1)
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "default".to_string());
            let route = query_map
                .get("route")
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty());
            let params = query_map
                .get("params")
                .and_then(|raw_p| serde_json::from_str::<serde_json::Value>(raw_p).ok());
            Some(LukitDeepLink::Plugin {
                plugin_id,
                feature_code,
                route,
                params,
            })
        }
        "view" => {
            let view = segments.first()?.trim().to_ascii_lowercase();
            if matches!(view.as_str(), "settings" | "store" | "task-manager") {
                Some(LukitDeepLink::View(view))
            } else {
                None
            }
        }
        "handoff" => {
            let text = query_map.get("text")?.clone();
            if text.len() > 256 * 1024 {
                return None;
            }
            let target_plugin_id = query_map
                .get("target")
                .or_else(|| query_map.get("pluginId"))
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty() && crate::plugin::manifest::validate_plugin_id(s).is_ok());
            let feature_code = query_map
                .get("feature")
                .or_else(|| query_map.get("featureCode"))
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty());
            Some(LukitDeepLink::HandoffText {
                text,
                target_plugin_id,
                feature_code,
            })
        }
        _ => None,
    }
}

/// 从启动参数中筛选 `lukit://` 深度链接
pub fn extract_deep_links_from_args<I, S>(args: I) -> Vec<String>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let mut out = Vec::new();
    for raw in args.into_iter().skip(1) {
        let s = raw.as_ref().trim().trim_matches('"');
        if s.len() > 8 && s[..8].eq_ignore_ascii_case("lukit://") {
            out.push(s.to_string());
        }
    }
    out
}

pub fn enqueue_deep_links(paths: &LukitPaths, links: &[String]) -> LukitResult<()> {
    if links.is_empty() {
        return Ok(());
    }
    let dir = deeplink_queue_dir(paths);
    fs::create_dir_all(&dir)?;
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let pid = std::process::id();
    let tmp = dir.join(format!("dl-{pid}-{ts}.tmp"));
    let target = dir.join(format!("dl-{pid}-{ts}.json"));
    fs::write(&tmp, serde_json::to_string(links)?)?;
    fs::rename(&tmp, &target)?;
    Ok(())
}

pub fn drain_pending_deep_links(paths: &LukitPaths) -> Vec<String> {
    let dir = deeplink_queue_dir(paths);
    let Ok(rd) = fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut entries: Vec<PathBuf> = rd
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("json"))
        .collect();
    entries.sort();
    let mut out = Vec::new();
    for entry in entries {
        if let Ok(raw) = fs::read_to_string(&entry) {
            if let Ok(list) = serde_json::from_str::<Vec<String>>(&raw) {
                out.extend(list);
            }
        }
        let _ = fs::remove_file(&entry);
    }
    out
}

/// 路由外部 `lukit://` 深度链接至目标插件、视图或跨插件接力入口
pub fn route_deep_links(app: &AppHandle, paths: &LukitPaths, links: &[String]) -> bool {
    let Some(first) = links.iter().find_map(|raw| parse_lukit_deep_link(raw)) else {
        return false;
    };
    match first {
        LukitDeepLink::Plugin {
            plugin_id,
            feature_code,
            route,
            params,
        } => {
            if get_enabled_manifest_cached(paths, &plugin_id).is_err() {
                return false;
            }
            // 与搜索回车共用统一直达入口：尊重 entryMode="headless" / "window" / windowPageId
            crate::plugin::entry::spawn_open_plugin_feature(
                app,
                paths,
                plugin_id,
                feature_code,
                route,
                params,
            );
            true
        }
        LukitDeepLink::View(view) => crate::window::show_launcher_view(app, &view).is_ok(),
        LukitDeepLink::HandoffText {
            text,
            target_plugin_id,
            feature_code,
        } => {
            if let Some(ref tid) = target_plugin_id {
                if get_enabled_manifest_cached(paths, tid).is_err() {
                    return false;
                }
            }
            crate::window::emit_handoff_to_launcher(
                app,
                serde_json::json!({
                    "sourcePluginId": "deep-link",
                    "attachment": { "kind": "text", "text": text },
                    "targetPluginId": target_plugin_id,
                    "featureCode": feature_code,
                    "route": serde_json::Value::Null,
                    "params": serde_json::Value::Null,
                }),
            )
            .is_ok()
        }
    }
}

/// 在 Windows HKCU 下幂等注册 `lukit://` 自定义 URL 协议（无需管理员权限），
/// 使浏览器、快捷方式或外部工作流可直接通过 `lukit://plugin/...` / `lukit://handoff?...` 唤起 Lukit。
#[cfg(target_os = "windows")]
pub fn ensure_windows_url_protocol_registered() {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::System::Registry::{
        RegCloseKey, RegCreateKeyExW, RegSetValueExW, HKEY_CURRENT_USER, KEY_WRITE,
        REG_OPTION_NON_VOLATILE, REG_SZ,
    };

    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let exe_str = exe.to_string_lossy();
    let command = format!("\"{exe_str}\" \"%1\"");

    let write_sz = |subkey: &str, name: Option<&str>, value: &str| {
        let sub_w: Vec<u16> = OsStr::new(subkey).encode_wide().chain(Some(0)).collect();
        let mut hkey = std::ptr::null_mut();
        let rc = unsafe {
            RegCreateKeyExW(
                HKEY_CURRENT_USER,
                sub_w.as_ptr(),
                0,
                std::ptr::null(),
                REG_OPTION_NON_VOLATILE,
                KEY_WRITE,
                std::ptr::null(),
                &mut hkey,
                std::ptr::null_mut(),
            )
        };
        if rc != 0 || hkey.is_null() {
            return;
        }
        let name_w: Option<Vec<u16>> =
            name.map(|n| OsStr::new(n).encode_wide().chain(Some(0)).collect());
        let val_w: Vec<u16> = OsStr::new(value).encode_wide().chain(Some(0)).collect();
        unsafe {
            RegSetValueExW(
                hkey,
                name_w
                    .as_ref()
                    .map(|v| v.as_ptr())
                    .unwrap_or(std::ptr::null()),
                0,
                REG_SZ,
                val_w.as_ptr() as *const u8,
                (val_w.len() * 2) as u32,
            );
            RegCloseKey(hkey);
        }
    };

    write_sz(r"Software\Classes\lukit", None, "URL:Lukit Protocol");
    write_sz(r"Software\Classes\lukit", Some("URL Protocol"), "");
    write_sz(
        r"Software\Classes\lukit\DefaultIcon",
        None,
        &format!("\"{exe_str}\",0"),
    );
    write_sz(r"Software\Classes\lukit\shell\open\command", None, &command);
}

#[cfg(not(target_os = "windows"))]
pub fn ensure_windows_url_protocol_registered() {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_lukit_deep_link_variants() {
        assert_eq!(
            parse_lukit_deep_link("lukit://plugin/translate/en?route=%2Fquick"),
            Some(LukitDeepLink::Plugin {
                plugin_id: "translate".into(),
                feature_code: "en".into(),
                route: Some("/quick".into()),
                params: None,
            })
        );
        assert_eq!(
            parse_lukit_deep_link("lukit://view/settings"),
            Some(LukitDeepLink::View("settings".into()))
        );
        assert_eq!(
            parse_lukit_deep_link("lukit://handoff?text=hello&target=qrcode"),
            Some(LukitDeepLink::HandoffText {
                text: "hello".into(),
                target_plugin_id: Some("qrcode".into()),
                feature_code: None,
            })
        );
        assert!(parse_lukit_deep_link("lukit://plugin/../evil").is_none());
        assert!(parse_lukit_deep_link("https://example.com").is_none());
    }
}
