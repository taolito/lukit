mod registry;

use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager};

use crate::config::load_enabled_plugins;
use crate::error::LukitResult;
use crate::paths::LukitPaths;
use crate::plugin::cache::get_enabled_manifest_cached;
use crate::plugin::gateway::media_scope::{
    build_media_file_url, build_media_thumb_url, grant_file_with_sibling_dir,
};
use crate::plugin::gateway::strip_windows_verbatim_prefix;
use crate::plugin::manifest::{find_declared_window_page, is_safe_relative_entry, PluginManifest};
use crate::window::{open_plugin_window, validate_window_mode, PluginWindowOptions, WindowLayoutSpec};

pub use registry::{
    get_file_association_status, open_default_apps_settings, register_file_associations,
    unregister_file_associations, FileAssociationStatus,
};

pub const EVENT_OPEN_FILES: &str = "lukit://open-files";
pub const DEFAULT_IMAGE_EXTENSIONS: &[&str] = &[
    "png", "jpg", "jpeg", "webp", "gif", "bmp", "ico", "svg", "avif", "heic", "heif", "tif", "tiff",
];

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenFilePayloadItem {
    pub path: String,
    pub name: String,
    pub ext: String,
    pub dir: String,
    pub file_url: String,
    pub thumb_url: String,
}

fn open_queue_dir(paths: &LukitPaths) -> PathBuf {
    paths.root.join("ipc").join("open")
}

/// 从启动参数中筛选真实存在的本地文件路径（跳过自身 exe 与 `--flag` 参数）
pub fn extract_file_paths_from_args<I, S>(args: I) -> Vec<PathBuf>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let mut out = Vec::new();
    for raw in args.into_iter().skip(1) {
        let s = raw.as_ref().trim();
        if s.is_empty() || s.starts_with('-') {
            continue;
        }
        let cleaned = s.trim_matches('"');
        let p = PathBuf::from(cleaned);
        if p.exists() && p.is_file() {
            out.push(p);
        }
    }
    out
}

/// 二次启动时把待打开的文件路径写入无锁 IPC 队列文件，供常驻主实例唤醒后消费
pub fn enqueue_open_files(paths: &LukitPaths, files: &[PathBuf]) -> LukitResult<()> {
    if files.is_empty() {
        return Ok(());
    }
    let dir = open_queue_dir(paths);
    fs::create_dir_all(&dir)?;
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let pid = std::process::id();
    let list: Vec<String> = files
        .iter()
        .map(|p| p.to_string_lossy().to_string())
        .collect();
    let tmp = dir.join(format!("open-{pid}-{ts}.tmp"));
    let target = dir.join(format!("open-{pid}-{ts}.json"));
    fs::write(&tmp, serde_json::to_string(&list)?)?;
    fs::rename(&tmp, &target)?;
    Ok(())
}

/// 常驻主实例消费并清理所有待打开的外部文件路径
pub fn drain_pending_open_files(paths: &LukitPaths) -> Vec<PathBuf> {
    let dir = open_queue_dir(paths);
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
                for s in list {
                    let p = PathBuf::from(s);
                    if p.exists() && p.is_file() {
                        out.push(p);
                    }
                }
            }
        }
        let _ = fs::remove_file(&entry);
    }
    out
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileAssociationCandidate {
    pub plugin_id: String,
    pub plugin_name: String,
    pub label: String,
    pub feature_code: Option<String>,
    pub window_id: Option<String>,
    pub is_default_declared: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileAssociationArbitrationItem {
    pub ext: String,
    pub candidates: Vec<FileAssociationCandidate>,
    pub selected_plugin_id: String,
    pub has_conflict: bool,
    /// "user" | "manifest" | "fallback"
    pub source: String,
}

/// 扫描所有已启用插件声明的文件关联，返回按扩展名聚合的仲裁视图
pub fn list_file_association_arbitration(
    paths: &LukitPaths,
    user_defaults: &HashMap<String, String>,
) -> Vec<FileAssociationArbitrationItem> {
    let Ok(enabled) = load_enabled_plugins(paths) else {
        return Vec::new();
    };
    let mut by_ext: std::collections::BTreeMap<String, Vec<FileAssociationCandidate>> =
        std::collections::BTreeMap::new();

    for plugin_id in &enabled {
        let Ok(m) = get_enabled_manifest_cached(paths, plugin_id) else {
            continue;
        };
        let mut seen_for_plugin = std::collections::HashSet::new();
        for assoc in &m.file_associations {
            let label = assoc.label.clone().unwrap_or_else(|| m.name.clone());
            for raw_ext in &assoc.extensions {
                let ext = raw_ext.trim().trim_start_matches('.').to_ascii_lowercase();
                if ext.is_empty() || !seen_for_plugin.insert(ext.clone()) {
                    continue;
                }
                by_ext.entry(ext).or_default().push(FileAssociationCandidate {
                    plugin_id: m.id.clone(),
                    plugin_name: m.name.clone(),
                    label: label.clone(),
                    feature_code: assoc.feature_code.clone(),
                    window_id: assoc.window_id.clone(),
                    is_default_declared: assoc.default_handler,
                });
            }
        }
    }

    by_ext
        .into_iter()
        .map(|(ext, candidates)| {
            let has_conflict = candidates.len() > 1;
            let (selected_plugin_id, source) = if let Some(user_pid) = user_defaults
                .get(&ext)
                .filter(|pid| candidates.iter().any(|c| &c.plugin_id == *pid))
            {
                (user_pid.clone(), "user".to_string())
            } else if let Some(decl) = candidates.iter().find(|c| c.is_default_declared) {
                (decl.plugin_id.clone(), "manifest".to_string())
            } else {
                (
                    candidates
                        .first()
                        .map(|c| c.plugin_id.clone())
                        .unwrap_or_default(),
                    "fallback".to_string(),
                )
            };
            FileAssociationArbitrationItem {
                ext,
                candidates,
                selected_plugin_id,
                has_conflict,
                source,
            }
        })
        .collect()
}

/// 查找能够接管指定扩展名的已启用插件（使用内存仲裁配置，避免重复读盘）
pub fn find_handler_plugin_for_extension_with_defaults(
    paths: &LukitPaths,
    ext: &str,
    user_defaults: &HashMap<String, String>,
) -> Option<(String, Option<String>, Option<String>)> {
    let norm = ext.trim().trim_start_matches('.').to_ascii_lowercase();
    if norm.is_empty() {
        return None;
    }
    let enabled = load_enabled_plugins(paths).ok()?;

    let mut manifests = Vec::new();
    for plugin_id in &enabled {
        if let Ok(m) = get_enabled_manifest_cached(paths, plugin_id) {
            manifests.push(m);
        }
    }

    // 0. 最高优先级：用户在设置页显式仲裁指定的默认插件
    if let Some(preferred_id) = user_defaults.get(&norm) {
        if let Some(m) = manifests.iter().find(|m| &m.id == preferred_id) {
            for assoc in &m.file_associations {
                let matches = assoc
                    .extensions
                    .iter()
                    .any(|e| e.trim().trim_start_matches('.').eq_ignore_ascii_case(&norm));
                if matches {
                    return Some((
                        m.id.clone(),
                        assoc.feature_code.clone(),
                        assoc.window_id.clone(),
                    ));
                }
            }
            for feat in &m.features {
                let matches = feat.file_cmds.iter().any(|rule| {
                    rule.extensions
                        .iter()
                        .any(|e| e.trim().trim_start_matches('.').eq_ignore_ascii_case(&norm))
                });
                if matches {
                    return Some((m.id.clone(), Some(feat.code.clone()), None));
                }
            }
        }
    }

    // 1. 其次 file_associations（default_handler = true 优先）
    let mut fallback_assoc = None;
    for m in &manifests {
        for assoc in &m.file_associations {
            let matches = assoc
                .extensions
                .iter()
                .any(|e| e.trim().trim_start_matches('.').eq_ignore_ascii_case(&norm));
            if matches {
                let candidate = (
                    m.id.clone(),
                    assoc.feature_code.clone(),
                    assoc.window_id.clone(),
                );
                if assoc.default_handler {
                    return Some(candidate);
                }
                if fallback_assoc.is_none() {
                    fallback_assoc = Some(candidate);
                }
            }
        }
    }
    if fallback_assoc.is_some() {
        return fallback_assoc;
    }

    // 2. 兜底匹配 feature.file_cmds 中声明了对应扩展名的插件
    for m in &manifests {
        for feat in &m.features {
            let matches = feat.file_cmds.iter().any(|rule| {
                rule.extensions
                    .iter()
                    .any(|e| e.trim().trim_start_matches('.').eq_ignore_ascii_case(&norm))
            });
            if matches {
                return Some((m.id.clone(), Some(feat.code.clone()), None));
            }
        }
    }

    None
}

/// 兼容旧调用：从磁盘加载默认仲裁配置后查找处理器
#[allow(dead_code)]
pub fn find_handler_plugin_for_extension(
    paths: &LukitPaths,
    ext: &str,
) -> Option<(String, Option<String>, Option<String>)> {
    let cfg = crate::config::load_config(paths);
    find_handler_plugin_for_extension_with_defaults(paths, ext, &cfg.file_association_defaults)
}

/// 解析文件关联目标插件的独立窗口规格（优先按 `windowId` 查 `manifest.pages`，其次读 `manifest.window_mode`），
/// 严格校验 `window.create` / `window.overlay` 权限与相对 `entry` 路径安全性；
/// 返回 `None` 表示该插件无独立窗口权限（应走主窗内嵌接力会话）。
fn resolve_file_association_window_target(
    manifest: &PluginManifest,
    window_id: Option<&str>,
) -> Option<(String, String, Option<String>, Option<crate::plugin::manifest::PluginWindowSpec>)> {
    let declared_page = window_id
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .and_then(|wid| find_declared_window_page(manifest, wid).ok());

    let (spec_opt, page_entry, label_suffix) = if let Some(page) = declared_page {
        (page.window_mode, page.entry, Some(page.id))
    } else {
        (
            manifest.window_mode.clone(),
            None,
            window_id.map(str::trim).filter(|s| !s.is_empty()).map(str::to_string),
        )
    };

    let raw_mode = spec_opt
        .as_ref()
        .map(|w| w.mode.as_str())
        .unwrap_or("custom");
    let mode = validate_window_mode(raw_mode).ok()?;
    if !crate::commands::manifest_allows_standalone_window(manifest, mode) {
        return None;
    }

    let safe_entry = page_entry
        .filter(|e| is_safe_relative_entry(e))
        .or_else(|| {
            spec_opt
                .as_ref()
                .and_then(|w| w.entry.clone())
                .filter(|e| is_safe_relative_entry(e))
        })
        .or_else(|| {
            if is_safe_relative_entry(&manifest.entry) && manifest.entry.ends_with(".html") {
                Some(manifest.entry.clone())
            } else {
                None
            }
        })
        .unwrap_or_else(|| "index.html".to_string());

    Some((mode.to_string(), safe_entry, label_suffix, spec_opt))
}

/// 路由外部双击/“打开方式”传入的文件到目标插件：
/// - 具备独立窗口权限时直达独立窗口（绕过主搜索框）；
/// - 仅声明 `fileCmds` 的纯内嵌插件自动降级经由主窗接力会话打开，绝不绕过 `window.create` 权限。
pub fn route_open_files_to_plugin(
    app: &AppHandle,
    paths: &LukitPaths,
    files: &[PathBuf],
) -> bool {
    let Some(first) = files.first() else {
        return false;
    };
    let ext = first
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let user_defaults = app
        .try_state::<crate::commands::AppState>()
        .and_then(|s| s.config.lock().ok().map(|c| c.file_association_defaults.clone()))
        .unwrap_or_else(|| crate::config::load_config(paths).file_association_defaults);
    let Some((plugin_id, feature_code, window_id)) =
        find_handler_plugin_for_extension_with_defaults(paths, &ext, &user_defaults)
    else {
        return false;
    };
    let Ok(manifest) = get_enabled_manifest_cached(paths, &plugin_id) else {
        return false;
    };

    let mut payload_items = Vec::new();
    let mut handoff_files = Vec::new();
    for file in files {
        let Ok(token) = grant_file_with_sibling_dir(&plugin_id, file) else {
            continue;
        };
        let canonical = fs::canonicalize(file).unwrap_or_else(|_| file.clone());
        let clean_path = strip_windows_verbatim_prefix(&canonical);
        let f_ext = canonical
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        let name = canonical
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("")
            .to_string();
        let dir = canonical
            .parent()
            .map(strip_windows_verbatim_prefix)
            .unwrap_or_default();
        let size = fs::metadata(&canonical).map(|m| m.len()).unwrap_or(0);
        handoff_files.push(serde_json::json!({
            "path": clean_path,
            "name": name,
            "ext": f_ext,
            "isDir": false,
            "size": size,
        }));
        payload_items.push(OpenFilePayloadItem {
            path: clean_path,
            name,
            ext: f_ext,
            dir,
            file_url: build_media_file_url(&plugin_id, &token, &canonical),
            thumb_url: build_media_thumb_url(&plugin_id, &token, &canonical, 256),
        });
    }

    if payload_items.is_empty() {
        return false;
    }

    let Some((mode, entry, resolved_label_suffix, win_spec_opt)) =
        resolve_file_association_window_target(&manifest, window_id.as_deref())
    else {
        // 纯内嵌插件无独立窗权限：通过主窗标准文件接力路径安全送入该插件
        return crate::window::emit_handoff_to_launcher(
            app,
            serde_json::json!({
                "sourcePluginId": "file-association",
                "attachment": {
                    "kind": "files",
                    "files": handoff_files,
                },
                "targetPluginId": plugin_id,
                "featureCode": feature_code,
                "route": serde_json::Value::Null,
                "params": serde_json::Value::Null,
            }),
        )
        .is_ok();
    };

    let payload = serde_json::json!({
        "pluginId": plugin_id,
        "featureCode": feature_code,
        "files": payload_items,
    });
    let win_spec = win_spec_opt.as_ref();
    let has_overlay_perm = manifest.permissions.iter().any(|p| p == "window.overlay");
    let in_taskbar = win_spec.and_then(|w| w.skip_taskbar) == Some(false);
    let prefix = crate::window::plugin_window_prefix(&plugin_id);
    let base_label = crate::window::build_plugin_window_label(&plugin_id, resolved_label_suffix.as_deref());

    // 进入系统任务栏的插件按正常桌面多窗口应用处理：
    // - 若已有隐藏态热复用窗口（例如刚按 Esc 隐藏），优先复用该隐藏窗口实现 0ms 秒开；
    // - 若已有窗口均处于打开/最小化可见态，则再打开新文件时自动新建独立窗口（不覆盖已有图片窗口）。
    let (target_label_suffix, target_reusable, reused_window_label) = if in_taskbar {
        let hidden_standby = app
            .webview_windows()
            .into_iter()
            .find(|(lbl, win)| lbl.starts_with(&prefix) && !win.is_visible().unwrap_or(false))
            .map(|(lbl, _)| lbl);
        if let Some(standby_label) = hidden_standby {
            let suffix = standby_label
                .strip_prefix(&prefix)
                .map(str::trim)
                .filter(|s| !s.is_empty() && *s != "main")
                .map(str::to_string);
            (suffix, win_spec.and_then(|w| w.reusable).or(Some(true)), Some(standby_label))
        } else if app.get_webview_window(&base_label).is_none() {
            (resolved_label_suffix, win_spec.and_then(|w| w.reusable).or(Some(true)), None)
        } else {
            static FILE_OPEN_INSTANCE_SEQ: std::sync::atomic::AtomicU64 =
                std::sync::atomic::AtomicU64::new(1);
            let seq = FILE_OPEN_INSTANCE_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let extra_suffix = match resolved_label_suffix.as_deref() {
                Some(base) if !base.is_empty() => format!("{base}-{seq}"),
                _ => format!("win-{seq}"),
            };
            // 额外多开窗口关闭时直接销毁释放内存，保留首个主窗口热复用即可
            (Some(extra_suffix), Some(false), None)
        }
    } else {
        let existing_base = app.get_webview_window(&base_label).map(|_| base_label.clone());
        (resolved_label_suffix, win_spec.and_then(|w| w.reusable).or(Some(true)), existing_base)
    };

    let opts = PluginWindowOptions {
        mode,
        entry,
        label_suffix: target_label_suffix,
        feature_code,
        title: Some(manifest.name.clone()),
        layout: win_spec
            .map(WindowLayoutSpec::from_spec)
            .unwrap_or_else(|| WindowLayoutSpec {
                width: Some(1120.0),
                height: Some(740.0),
                width_percent: None,
                height_percent: None,
                anchor: Some("center".to_string()),
                x: None,
                y: None,
                x_percent: None,
                y_percent: None,
                offset_x: None,
                offset_y: None,
                margin: None,
            }),
        display_target: win_spec.and_then(|w| w.display.clone()),
        transparent: win_spec.and_then(|w| w.transparent),
        always_on_top: win_spec.and_then(|w| w.always_on_top),
        hide_on_blur: Some(if in_taskbar {
            false
        } else {
            win_spec.and_then(|w| w.hide_on_blur).unwrap_or(true)
        }),
        hide_main_window: false,
        decorations: win_spec.and_then(|w| w.decorations),
        resizable: win_spec.and_then(|w| w.resizable),
        skip_taskbar: win_spec.and_then(|w| w.skip_taskbar).or(Some(true)),
        taskbar_group: win_spec.and_then(|w| w.taskbar_group.clone()),
        taskbar_icon: win_spec.and_then(|w| w.taskbar_icon.clone()),
        reusable: target_reusable,
        shadow: win_spec.and_then(|w| w.shadow),
        focus: win_spec.and_then(|w| w.focus).or(Some(true)),
        exclude_from_capture: if has_overlay_perm {
            win_spec.and_then(|w| w.exclude_from_capture)
        } else {
            None
        },
        ignore_cursor_events: if has_overlay_perm {
            win_spec.and_then(|w| w.ignore_cursor_events)
        } else {
            None
        },
        opacity: win_spec.and_then(|w| w.opacity),
        max_windows: if in_taskbar {
            Some(crate::window::MAX_OVERLAY_WINDOWS_PER_PLUGIN)
        } else {
            None
        },
        performance_profile: win_spec.and_then(|w| w.performance_profile.clone()),
        params: Some(payload.clone()),
        silent_prewarm: false,
    };
    // 仅在热复用已有窗口时向该目标窗口派发 open-files 事件（避免覆盖其他已打开的独立窗口）；
    // 新建冷启动窗口已通过 params（lukit:enter）投递一次，无需重复广播。
    let _ = open_plugin_window(app, &plugin_id, opts);
    if let Some(target_label) = reused_window_label {
        let mut msg = payload.clone();
        if let Some(obj) = msg.as_object_mut() {
            obj.insert("protocolVersion".to_string(), serde_json::json!(2));
            obj.insert("type".to_string(), serde_json::json!(EVENT_OPEN_FILES));
        }
        if let Some(win) = app.get_webview_window(&target_label) {
            crate::window::dispatch_plugin_window_message(&win, &msg);
        }
        crate::window::emit_to_main(app, EVENT_OPEN_FILES, msg);
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plugin::manifest::{PluginPageDeclaration, PluginWindowSpec};

    #[test]
    fn test_enqueue_and_drain_open_files() {
        let tmp = std::env::temp_dir().join(format!(
            "lukit-open-queue-test-{}",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&tmp).unwrap();
        let sample = tmp.join("sample.png");
        fs::write(&sample, b"png").unwrap();

        let paths = LukitPaths::from_root(tmp.clone());
        enqueue_open_files(&paths, &[sample.clone()]).unwrap();
        let drained = drain_pending_open_files(&paths);
        assert_eq!(drained, vec![sample]);
        assert!(drain_pending_open_files(&paths).is_empty());

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn test_file_assoc_window_target_enforces_permission_and_resolves_pages() {
        let mut manifest: PluginManifest = serde_json::from_value(serde_json::json!({
            "id": "demo-viewer",
            "name": "Demo Viewer",
            "version": "1.0.0",
            "entry": "index.html",
            "permissions": ["fs.read"],
            "pages": [
                {
                    "id": "viewer",
                    "title": "Viewer",
                    "kind": "window",
                    "entry": "viewer.html",
                    "windowMode": { "mode": "custom", "width": 900, "height": 600 }
                }
            ]
        }))
        .unwrap();

        // 无 window.create 权限时必须返回 None（走主窗内嵌接力，不允许私开独立窗）
        assert!(resolve_file_association_window_target(&manifest, Some("viewer")).is_none());

        // 授予 window.create 后，正确解析 pages 中声明的 viewer.html 与 windowMode
        manifest.permissions.push("window.create".into());
        let resolved =
            resolve_file_association_window_target(&manifest, Some("viewer")).expect("resolved");
        assert_eq!(resolved.0, "custom");
        assert_eq!(resolved.1, "viewer.html");
        assert_eq!(resolved.2.as_deref(), Some("viewer"));

        // 恶意相对路径遍历 entry 不得逃逸，自动回退安全入口
        manifest.pages = vec![PluginPageDeclaration {
            id: "evil".into(),
            title: "Evil".into(),
            kind: "window".into(),
            default: false,
            entry: Some("../../evil.html".into()),
            route: None,
            params: None,
            window_mode: Some(PluginWindowSpec {
                entry: Some("../escape.html".into()),
                ..PluginWindowSpec::default_custom()
            }),
            shortcut: None,
        }];
        let fallback =
            resolve_file_association_window_target(&manifest, Some("evil")).expect("fallback");
        assert_eq!(fallback.1, "index.html");
    }
}
