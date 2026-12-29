use std::fs;
use std::path::{Path, PathBuf};

use crate::scanner::ScannedApp;

pub(super) fn build_uwp_scanned_app(
    raw_name: &str,
    raw_app_id: &str,
    install_location: Option<&str>,
) -> Option<ScannedApp> {
    let name = raw_name.trim().to_string();
    let app_id = raw_app_id.trim().to_string();
    if name.is_empty() || app_id.is_empty() || !app_id.contains('!') {
        return None;
    }

    let lower_name = name.to_lowercase();
    if lower_name.contains("uninstall") || lower_name.contains("卸载") {
        return None;
    }

    let (pfn, entry_id) = app_id.split_once('!').unwrap_or((&app_id, "App"));
    let icon_path = install_location
        .filter(|loc| !loc.trim().is_empty())
        .and_then(|loc| resolve_uwp_icon_from_install_dir(Path::new(loc), entry_id));

    let aliases = derive_uwp_aliases(pfn, &name);

    Some(ScannedApp {
        id: format!("app:uwp:{}", app_id.to_lowercase()),
        name,
        exec: format!("shell:AppsFolder\\{app_id}"),
        args: Vec::new(),
        working_dir: None,
        icon_path,
        description: "Microsoft Store 应用".to_string(),
        aliases,
    })
}

fn resolve_uwp_icon_from_install_dir(install_dir: &Path, entry_id: &str) -> Option<String> {
    let manifest_path = install_dir.join("AppxManifest.xml");
    let xml = fs::read_to_string(&manifest_path).ok()?;
    let rel_logo = extract_manifest_logo_relpath(&xml, entry_id)?;
    let resolved = resolve_uwp_logo_path(install_dir, &rel_logo)?;
    Some(resolved.to_string_lossy().to_string())
}

/// 从 AppxManifest.xml 提取最适合开始菜单/启动器显示的相对 Logo 路径
pub(super) fn extract_manifest_logo_relpath(xml: &str, entry_id: &str) -> Option<String> {
    // 若存在多个 <Application Id="...">，优先定位匹配 entry_id 的区段
    let scope = if !entry_id.is_empty() {
        let id_marker = format!("Id=\"{entry_id}\"");
        xml.find(&id_marker).map(|pos| &xml[pos..]).unwrap_or(xml)
    } else {
        xml
    };

    for attr in ["Square44x44Logo=\"", "Square150x150Logo=\"", "Logo=\""] {
        if let Some(val) = extract_xml_attr(scope, attr) {
            return Some(val);
        }
    }

    // 回退到整个 manifest 的 <Logo>...</Logo> 标签
    if let Some(start) = xml.find("<Logo>") {
        let rest = &xml[start + 6..];
        if let Some(end) = rest.find("</Logo>") {
            let val = rest[..end].trim();
            if !val.is_empty() {
                return Some(val.to_string());
            }
        }
    }

    None
}

fn extract_xml_attr(xml: &str, attr_prefix: &str) -> Option<String> {
    let start = xml.find(attr_prefix)? + attr_prefix.len();
    let rest = &xml[start..];
    let end = rest.find('"')?;
    let val = rest[..end].trim();
    if val.is_empty() {
        None
    } else {
        Some(val.to_string())
    }
}

/// 将 manifest 中的逻辑路径（如 Images\Square44x44Logo.png）解析为磁盘上的最佳高分/无底板 PNG
fn resolve_uwp_logo_path(install_dir: &Path, rel_logo: &str) -> Option<PathBuf> {
    let normalized = rel_logo.replace('\\', "/");
    let rel_path = PathBuf::from(&normalized);
    let full_candidate = install_dir.join(&rel_path);

    let parent = full_candidate.parent().unwrap_or(install_dir);
    let stem = full_candidate.file_stem()?.to_string_lossy().to_lowercase();

    let mut best: Option<(i32, PathBuf)> = None;

    if let Ok(entries) = fs::read_dir(parent) {
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            let Some(fname) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            let lower = fname.to_lowercase();
            if !lower.ends_with(".png") {
                continue;
            }
            let exact = lower == format!("{stem}.png");
            let qualified = lower.starts_with(&format!("{stem}."));
            if !exact && !qualified {
                continue;
            }

            let mut score = 0i32;
            if lower.contains("contrast-high")
                || lower.contains("contrast-black")
                || lower.contains("contrast-white")
            {
                score -= 100;
            }
            if lower.contains("altform-unplated") {
                score += 40;
            }
            if lower.contains("targetsize-96") {
                score += 38;
            } else if lower.contains("targetsize-256") {
                score += 36;
            } else if lower.contains("targetsize-64") {
                score += 32;
            } else if lower.contains("targetsize-48") {
                score += 24;
            } else if lower.contains("targetsize-32") {
                score += 14;
            } else if lower.contains("scale-400") {
                score += 26;
            } else if lower.contains("scale-200") {
                score += 18;
            } else if lower.contains("scale-150") {
                score += 15;
            } else if lower.contains("scale-125") {
                score += 12;
            } else if lower.contains("scale-100") {
                score += 10;
            } else if exact {
                score += 8;
            }

            if best.as_ref().map(|(s, _)| score > *s).unwrap_or(true) {
                best = Some((score, path));
            }
        }
    }

    if let Some((_, best_path)) = best {
        return Some(best_path);
    }

    if full_candidate.is_file() {
        return Some(full_candidate);
    }

    None
}

fn derive_uwp_aliases(pfn: &str, display_name: &str) -> Vec<String> {
    let mut aliases = Vec::new();
    let raw_name = pfn.split('_').next().unwrap_or(pfn);
    let short_token = raw_name.rsplit('.').next().unwrap_or(raw_name);
    if !short_token.is_empty() && !short_token.eq_ignore_ascii_case(display_name) {
        aliases.push(short_token.to_string());
    }

    let lower = raw_name.to_lowercase();
    if lower.contains("windowsterminal") {
        for a in ["Windows Terminal", "terminal", "wt", "终端"] {
            if !a.eq_ignore_ascii_case(display_name) {
                aliases.push(a.to_string());
            }
        }
    } else if lower.contains("windowsstore") {
        for a in ["Microsoft Store", "store", "应用商店"] {
            aliases.push(a.to_string());
        }
    } else if lower.contains("windowscalculator") {
        for a in ["Calculator", "calc", "计算器"] {
            aliases.push(a.to_string());
        }
    } else if lower.contains("windowsnotepad") {
        for a in ["Notepad", "记事本"] {
            aliases.push(a.to_string());
        }
    } else if lower.contains("paint") {
        for a in ["Paint", "mspaint", "画图"] {
            aliases.push(a.to_string());
        }
    } else if lower.contains("screensketch") {
        for a in ["Snipping Tool", "截图工具", "截图"] {
            aliases.push(a.to_string());
        }
    } else if lower.contains("photos") {
        for a in ["Photos", "照片"] {
            aliases.push(a.to_string());
        }
    }

    aliases
}
