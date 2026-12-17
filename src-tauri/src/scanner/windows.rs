use std::collections::HashSet;
use std::path::{Path, PathBuf};

use walkdir::WalkDir;

use super::ScannedApp;

/// 扫描 Windows 开始菜单与桌面快捷方式 (.lnk / .url)
pub fn scan_apps() -> Vec<ScannedApp> {
    let mut roots: Vec<PathBuf> = Vec::new();

    // 1. 系统级开始菜单（支持 ProgramData 环境变量与默认 C:\ProgramData 兜底）
    let program_data = std::env::var("ProgramData")
        .or_else(|_| std::env::var("ALLUSERSPROFILE"))
        .unwrap_or_else(|_| r"C:\ProgramData".to_string());
    roots.push(
        PathBuf::from(&program_data)
            .join("Microsoft")
            .join("Windows")
            .join("Start Menu")
            .join("Programs"),
    );

    // 2. 当前用户开始菜单
    if let Ok(app_data) = std::env::var("APPDATA") {
        roots.push(
            PathBuf::from(app_data)
                .join("Microsoft")
                .join("Windows")
                .join("Start Menu")
                .join("Programs"),
        );
    } else if let Some(data_dir) = dirs::data_dir() {
        roots.push(
            data_dir
                .join("Microsoft")
                .join("Windows")
                .join("Start Menu")
                .join("Programs"),
        );
    }

    // 3. 当前用户桌面与公共桌面
    if let Some(desktop) = dirs::desktop_dir() {
        roots.push(desktop);
    }
    roots.push(PathBuf::from(r"C:\Users\Public\Desktop"));

    let mut seen_ids = HashSet::new();
    let mut apps = Vec::new();

    for root in roots {
        if !root.exists() {
            continue;
        }
        for entry in WalkDir::new(&root).max_depth(5).into_iter().flatten() {
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            let is_lnk = path
                .extension()
                .and_then(|e| e.to_str())
                .map(|e| e.eq_ignore_ascii_case("lnk"))
                .unwrap_or(false);
            if !is_lnk {
                continue;
            }
            if let Some(app) = parse_lnk_resilient(path) {
                if seen_ids.insert(app.id.clone()) {
                    apps.push(app);
                }
            }
        }
    }

    apps
}

/// 容错解析 .lnk：即使 lnk crate 无法解析新版 Windows 11/MSIX 快捷方式，也保留该应用条目
fn parse_lnk_resilient(path: &Path) -> Option<ScannedApp> {
    let name = path.file_stem()?.to_string_lossy().trim().to_string();
    if name.is_empty() {
        return None;
    }

    let lower = name.to_lowercase();
    if lower.contains("uninstall")
        || lower.contains("卸载")
        || lower.contains("readme")
        || lower.contains("help")
    {
        return None;
    }

    let mut target: Option<String> = None;
    let mut working_dir: Option<String> = None;
    let mut icon_path: Option<String> = None;
    let mut description: Option<String> = None;

    if let Ok(link) = lnk::ShellLink::open(path) {
        target = link
            .link_info()
            .as_ref()
            .and_then(|info| info.local_base_path().clone())
            .or_else(|| link.relative_path().clone());
        working_dir = link.working_dir().clone();
        icon_path = link.icon_location().clone();
        description = link.name().clone().filter(|s| !s.trim().is_empty());
    }

    let fallback_desc = path
        .parent()
        .and_then(|p| p.file_name())
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "Windows 应用".to_string());

    let mut aliases = Vec::new();
    if let Some(ref t) = target {
        if !t.is_empty() {
            aliases.push(t.clone());
            if let Some(stem) = Path::new(t).file_stem().and_then(|s| s.to_str()) {
                if !stem.eq_ignore_ascii_case(&name) {
                    aliases.push(stem.to_string());
                }
            }
        }
    }

    let id = format!("app:{}", lower);
    Some(ScannedApp {
        id,
        name,
        exec: path.to_string_lossy().to_string(),
        args: Vec::new(),
        working_dir,
        icon_path,
        description: description.or(target).unwrap_or(fallback_desc),
        aliases,
    })
}
