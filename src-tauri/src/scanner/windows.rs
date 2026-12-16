use std::collections::HashSet;
use std::path::{Path, PathBuf};

use walkdir::WalkDir;

use super::ScannedApp;

/// 扫描 Windows 开始菜单快捷方式 (.lnk)
pub fn scan_apps() -> Vec<ScannedApp> {
    let mut roots = Vec::new();
    if let Ok(program_data) = std::env::var("ProgramData") {
        roots.push(
            PathBuf::from(program_data)
                .join("Microsoft")
                .join("Windows")
                .join("Start Menu")
                .join("Programs"),
        );
    }
    if let Ok(app_data) = std::env::var("APPDATA") {
        roots.push(
            PathBuf::from(app_data)
                .join("Microsoft")
                .join("Windows")
                .join("Start Menu")
                .join("Programs"),
        );
    }

    let mut seen_ids = HashSet::new();
    let mut apps = Vec::new();

    for root in roots {
        if !root.exists() {
            continue;
        }
        for entry in WalkDir::new(&root).max_depth(4).into_iter().flatten() {
            let path = entry.path();
            let is_lnk = path
                .extension()
                .and_then(|e| e.to_str())
                .map(|e| e.eq_ignore_ascii_case("lnk"))
                .unwrap_or(false);
            if !is_lnk {
                continue;
            }
            if let Some(app) = parse_lnk(path) {
                if seen_ids.insert(app.id.clone()) {
                    apps.push(app);
                }
            }
        }
    }

    apps
}

fn parse_lnk(path: &Path) -> Option<ScannedApp> {
    let name = path.file_stem()?.to_string_lossy().trim().to_string();
    if name.is_empty() || name.to_lowercase().contains("uninstall") {
        return None;
    }

    let link = lnk::ShellLink::open(path).ok()?;
    let target = link
        .link_info()
        .as_ref()
        .and_then(|info| info.local_base_path().clone())
        .or_else(|| link.relative_path().clone())
        .unwrap_or_else(|| path.to_string_lossy().to_string());

    let working_dir = link.working_dir().clone();
    let description = link
        .name()
        .clone()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| target.clone());

    let id = format!("app:{}", name.to_lowercase());
    Some(ScannedApp {
        id,
        name,
        exec: path.to_string_lossy().to_string(),
        args: Vec::new(),
        working_dir,
        icon_path: link.icon_location().clone(),
        description,
        aliases: vec![target],
    })
}
