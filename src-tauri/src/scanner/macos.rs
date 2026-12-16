use std::collections::HashSet;
use std::path::{Path, PathBuf};

use plist::Value;

use super::ScannedApp;

/// 扫描 macOS `/Applications`、`/System/Applications` 与 `~/Applications` 中的 `.app` 包
pub fn scan_apps() -> Vec<ScannedApp> {
    let mut roots = vec![
        PathBuf::from("/Applications"),
        PathBuf::from("/System/Applications"),
    ];
    if let Some(home) = dirs::home_dir() {
        roots.push(home.join("Applications"));
    }

    let mut seen_ids = HashSet::new();
    let mut apps = Vec::new();

    for root in roots {
        if !root.exists() {
            continue;
        }
        scan_dir_for_bundles(&root, 0, &mut seen_ids, &mut apps);
    }

    apps
}

fn scan_dir_for_bundles(
    dir: &Path,
    depth: usize,
    seen_ids: &mut HashSet<String>,
    apps: &mut Vec<ScannedApp>,
) {
    if depth > 2 {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };

    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) == Some("app") {
            if let Some(app) = parse_app_bundle(&path) {
                if seen_ids.insert(app.id.clone()) {
                    apps.push(app);
                }
            }
        } else if path.is_dir() {
            scan_dir_for_bundles(&path, depth + 1, seen_ids, apps);
        }
    }
}

fn parse_app_bundle(bundle_path: &Path) -> Option<ScannedApp> {
    let fallback_name = bundle_path.file_stem()?.to_string_lossy().to_string();
    let info_plist = bundle_path.join("Contents/Info.plist");

    let mut display_name = fallback_name.clone();
    let mut bundle_id = fallback_name.to_lowercase();
    let mut aliases = Vec::new();

    if let Ok(Value::Dictionary(dict)) = Value::from_file(&info_plist) {
        if let Some(name) = dict
            .get("CFBundleDisplayName")
            .or_else(|| dict.get("CFBundleName"))
            .and_then(|v| v.as_string())
        {
            if !name.trim().is_empty() {
                display_name = name.trim().to_string();
            }
        }
        if let Some(id) = dict.get("CFBundleIdentifier").and_then(|v| v.as_string()) {
            bundle_id = id.to_string();
            aliases.push(id.to_string());
        }
    }

    if fallback_name != display_name {
        aliases.push(fallback_name);
    }

    let exec_path = bundle_path.to_string_lossy().to_string();
    Some(ScannedApp {
        id: format!("app:{bundle_id}"),
        name: display_name,
        exec: exec_path.clone(),
        args: Vec::new(),
        working_dir: None,
        icon_path: None,
        description: exec_path,
        aliases,
    })
}
