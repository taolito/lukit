use std::collections::BTreeMap;
use std::fs;

use serde_json::json;

use crate::config::{OcrConfig, SearchConfig, WindowConfig};
use crate::error::LukitError;
use crate::paths::LukitPaths;

use super::*;

fn sample_bundle(updated_at: u64) -> SyncBundle {
    let mut plugin_shortcuts = BTreeMap::new();
    plugin_shortcuts.insert("p-base".to_string(), "Alt+1".to_string());

    let mut plugin_sync_data = BTreeMap::new();
    plugin_sync_data.insert(
        "p-base".to_string(),
        json!({ "host": "https://a.example", "mode": "fast", "keep": true }),
    );

    SyncBundle {
        version: 2,
        updated_at,
        config: SyncableAppConfig {
            shortcut: "Alt+Space".to_string(),
            theme: "dark".to_string(),
            material: "mica".to_string(),
            max_recent_items: 5,
            recent_ids: vec!["app:a".to_string()],
            search: SearchConfig::default(),
            color_scheme: "fluent".to_string(),
            window: WindowConfig::default(),
            plugin_shortcuts,
            custom_regex_rules: Vec::new(),
            ocr: OcrConfig::default(),
            auto_install_plugin_runtimes: true,
        },
        enabled_plugins: vec!["p-base".to_string(), "p-old".to_string()],
        plugin_sync_data,
    }
}

#[test]
fn test_plugin_sync_quota_enforcement() {
    let tmp = std::env::temp_dir().join(format!("lukit_sync_test_{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    let paths = LukitPaths::from_root(tmp.clone());
    paths.ensure_dirs().unwrap();

    let small = json!({ "endpoint": "https://api.example.com", "token": "lukit:enc:v1:abc" });
    let written = write_plugin_sync_data(&paths, "demo-plugin", &small, 1024).unwrap();
    assert!(written > 0 && written <= 1024);

    let loaded = read_plugin_sync_data(&paths, "demo-plugin").unwrap();
    assert_eq!(loaded, small);

    // 超出上限必须被拒绝
    let huge = json!({ "blob": "x".repeat(2048) });
    let err = write_plugin_sync_data(&paths, "demo-plugin", &huge, 1024);
    assert!(matches!(err, Err(LukitError::SyncQuotaExceeded { .. })));

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn test_resolve_remote_url() {
    let (dirs1, file1) =
        resolve_remote_urls("https://dav.jianguoyun.com/dav/", "lukit", "lukit-sync.json")
            .unwrap();
    assert_eq!(dirs1, vec!["https://dav.jianguoyun.com/dav/lukit/"]);
    assert_eq!(file1, "https://dav.jianguoyun.com/dav/lukit/lukit-sync.json");

    // 已以 /lukit 结尾时不重复拼接
    let (dirs2, file2) =
        resolve_remote_urls("https://dav.jianguoyun.com/dav/lukit/", "lukit", "lukit-sync.json")
            .unwrap();
    assert_eq!(dirs2, vec!["https://dav.jianguoyun.com/dav/lukit/"]);
    assert_eq!(file2, "https://dav.jianguoyun.com/dav/lukit/lukit-sync.json");

    assert!(resolve_remote_urls("ftp://bad.host", "lukit", "a.json").is_err());
}

#[test]
fn test_field_level_three_way_merge() {
    let base = sample_bundle(100);

    // 设备 A（本地）：改了 shortcut、新增插件 p-local、改了 p-base.host、禁用了 p-old
    let mut local = base.clone();
    local.updated_at = 200;
    local.config.shortcut = "Ctrl+Space".to_string();
    local.config.ocr.model_id = "pp-ocrv6-tiny".to_string();
    local
        .config
        .plugin_shortcuts
        .insert("p-local".to_string(), "Alt+2".to_string());
    local.enabled_plugins = vec!["p-base".to_string(), "p-local".to_string()];
    local.plugin_sync_data.insert(
        "p-base".to_string(),
        json!({ "host": "https://local.example", "mode": "fast", "keep": true }),
    );

    // 设备 B（云端）：改了 theme、新增插件 p-remote、改了 p-base.mode、保留了 p-old
    let mut remote = base.clone();
    remote.updated_at = 250;
    remote.config.theme = "light".to_string();
    remote.config.ocr.idle_timeout_seconds = 300;
    remote.config.auto_install_plugin_runtimes = false;
    remote
        .config
        .plugin_shortcuts
        .insert("p-remote".to_string(), "Alt+3".to_string());
    remote.enabled_plugins = vec![
        "p-base".to_string(),
        "p-old".to_string(),
        "p-remote".to_string(),
    ];
    remote.plugin_sync_data.insert(
        "p-base".to_string(),
        json!({ "host": "https://a.example", "mode": "accurate", "keep": true }),
    );

    let (merged, fields) = merge_sync_bundles(Some(&base), &local, &remote, 300);
    assert!(fields > 0);
    // 两边分别修改的不同字段全部保留
    assert_eq!(merged.config.shortcut, "Ctrl+Space");
    assert_eq!(merged.config.theme, "light");
    assert_eq!(merged.config.ocr.model_id, "pp-ocrv6-tiny");
    assert_eq!(merged.config.ocr.idle_timeout_seconds, 300);
    assert!(!merged.config.auto_install_plugin_runtimes);
    assert_eq!(
        merged.config.plugin_shortcuts.get("p-local").map(String::as_str),
        Some("Alt+2")
    );
    assert_eq!(
        merged.config.plugin_shortcuts.get("p-remote").map(String::as_str),
        Some("Alt+3")
    );
    // p-old 被本地删除、云端未改动 -> 传播删除；两边新增插件均保留
    assert!(merged.enabled_plugins.contains(&"p-base".to_string()));
    assert!(merged.enabled_plugins.contains(&"p-local".to_string()));
    assert!(merged.enabled_plugins.contains(&"p-remote".to_string()));
    assert!(!merged.enabled_plugins.contains(&"p-old".to_string()));
    // 插件同步 JSON 对象按子字段递归合并
    assert_eq!(
        merged.plugin_sync_data.get("p-base"),
        Some(&json!({ "host": "https://local.example", "mode": "accurate", "keep": true }))
    );
}

#[test]
fn test_three_way_merge_without_base_initial_join() {
    let mut local = sample_bundle(500);
    local.config.theme = "dark".to_string();
    local.enabled_plugins = vec!["p-local".to_string()];

    let mut remote = sample_bundle(200);
    remote.config.theme = "light".to_string();
    remote.enabled_plugins = vec!["p-remote".to_string()];

    let (merged, _) = merge_sync_bundles(None, &local, &remote, 600);
    // 首次接入无基准时，标量配置以云端为准，启用插件做并集
    assert_eq!(merged.config.theme, "light");
    assert!(merged.enabled_plugins.contains(&"p-remote".to_string()));
    assert!(merged.enabled_plugins.contains(&"p-local".to_string()));
}
