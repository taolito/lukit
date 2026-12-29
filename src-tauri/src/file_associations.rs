use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter};

use crate::config::load_enabled_plugins;
use crate::error::{LukitError, LukitResult};
use crate::paths::LukitPaths;
use crate::plugin::gateway::media_scope::{
    build_media_file_url, build_media_thumb_url, grant_file_with_sibling_dir,
};
use crate::plugin::cache::get_enabled_manifest_cached;
use crate::window::{open_plugin_window, PluginWindowOptions, WindowLayoutSpec};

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

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileAssociationStatus {
    pub supported: bool,
    pub registered: bool,
    pub prog_id: String,
    pub extensions: Vec<String>,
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
    user_defaults: &std::collections::HashMap<String, String>,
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
        for feat in &m.features {
            for rule in &feat.file_cmds {
                for raw_ext in &rule.extensions {
                    let ext = raw_ext.trim().trim_start_matches('.').to_ascii_lowercase();
                    if ext.is_empty() || !seen_for_plugin.insert(ext.clone()) {
                        continue;
                    }
                    by_ext.entry(ext).or_default().push(FileAssociationCandidate {
                        plugin_id: m.id.clone(),
                        plugin_name: m.name.clone(),
                        label: m.name.clone(),
                        feature_code: Some(feat.code.clone()),
                        window_id: None,
                        is_default_declared: false,
                    });
                }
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

/// 查找能够接管指定扩展名的已启用插件（优先显式声明 `fileAssociations` 的插件，其次匹配 `fileCmds`）
pub fn find_handler_plugin_for_extension(
    paths: &LukitPaths,
    ext: &str,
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
    { let cfg = crate::config::load_config(paths);
        if let Some(preferred_id) = cfg.file_association_defaults.get(&norm) {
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

/// 路由外部双击/“打开方式”传入的文件到目标插件独立窗口，绕过主搜索框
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
    let Some((plugin_id, feature_code, window_id)) =
        find_handler_plugin_for_extension(paths, &ext)
    else {
        return false;
    };

    let mut payload_items = Vec::new();
    for file in files {
        let Ok(token) = grant_file_with_sibling_dir(&plugin_id, file) else {
            continue;
        };
        let canonical = fs::canonicalize(file).unwrap_or_else(|_| file.clone());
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
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_default();
        payload_items.push(OpenFilePayloadItem {
            path: canonical.to_string_lossy().to_string(),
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

    let payload = serde_json::json!({
        "pluginId": plugin_id,
        "featureCode": feature_code,
        "files": payload_items,
    });

    // 拉起（或复用）目标插件独立窗口
    let manifest = get_enabled_manifest_cached(paths, &plugin_id).ok();
    let entry = manifest
        .as_ref()
        .map(|m| m.entry.clone())
        .unwrap_or_else(|| "index.html".to_string());
    let title = manifest.as_ref().map(|m| m.name.clone());
    let win_spec = manifest.as_ref().and_then(|m| m.window_mode.as_ref());
    // 遵循宿主“用完即走”原则：不进入任务栏、默认点击窗口外消失；需持续对照时由插件通过钉在前台（alwaysOnTop）实现
    let opts = PluginWindowOptions {
        mode: win_spec
            .map(|w| w.mode.clone())
            .unwrap_or_else(|| "custom".to_string()),
        entry: win_spec
            .and_then(|w| w.entry.clone())
            .unwrap_or(entry),
        label_suffix: window_id,
        feature_code,
        title,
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
        display_target: None,
        transparent: win_spec.and_then(|w| w.transparent),
        always_on_top: win_spec.and_then(|w| w.always_on_top),
        hide_on_blur: win_spec.and_then(|w| w.hide_on_blur).or(Some(true)),
        hide_main_window: false,
        decorations: win_spec.and_then(|w| w.decorations),
        resizable: win_spec.and_then(|w| w.resizable),
        skip_taskbar: Some(true),
        reusable: Some(true),
        shadow: win_spec.and_then(|w| w.shadow),
        focus: Some(true),
        exclude_from_capture: None,
        ignore_cursor_events: None,
        opacity: None,
        max_windows: None,
        performance_profile: win_spec.and_then(|w| w.performance_profile.clone()),
        params: Some(payload.clone()),
        silent_prewarm: false,
    };
    // 仅在目标插件已有存活窗口（热复用）时广播事件；冷启动窗口只通过 params（lukit:enter）投递一次
    let has_existing_window = crate::window::list_plugin_windows(app, &plugin_id)
        .map(|list| !list.is_empty())
        .unwrap_or(false);
    let _ = open_plugin_window(app, &plugin_id, opts);
    if has_existing_window {
        let _ = app.emit(EVENT_OPEN_FILES, payload);
    }
    true
}

fn sanitize_prog_id(plugin_id: &str) -> String {
    let cleaned: String = plugin_id
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect();
    if cleaned.is_empty() {
        "Lukit.ImageViewer".to_string()
    } else {
        format!("Lukit.FileAssoc.{cleaned}")
    }
}

pub fn get_file_association_status(plugin_id: &str) -> FileAssociationStatus {
    let prog_id = sanitize_prog_id(plugin_id);
    #[cfg(target_os = "windows")]
    {
        use std::ffi::OsStr;
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::System::Registry::{
            RegCloseKey, RegEnumValueW, RegOpenKeyExW, HKEY_CURRENT_USER, KEY_READ,
        };
        let key_path = format!("Software\\Classes\\{prog_id}");
        let key_w: Vec<u16> = OsStr::new(&key_path).encode_wide().chain(Some(0)).collect();
        let mut hkey = std::ptr::null_mut();
        let ok = unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, key_w.as_ptr(), 0, KEY_READ, &mut hkey) };
        if ok == 0 && !hkey.is_null() {
            unsafe { RegCloseKey(hkey) };
            // 从 Capabilities\<prog_id>\FileAssociations 读回真实已注册扩展名
            let mut exts = Vec::new();
            let fa_path = format!("Software\\Lukit\\Capabilities\\{prog_id}\\FileAssociations");
            let fa_w: Vec<u16> = OsStr::new(&fa_path).encode_wide().chain(Some(0)).collect();
            let mut fa_key = std::ptr::null_mut();
            if unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, fa_w.as_ptr(), 0, KEY_READ, &mut fa_key) }
                == 0
                && !fa_key.is_null()
            {
                let mut idx = 0u32;
                let mut name_buf = vec![0u16; 256];
                loop {
                    let mut name_len = name_buf.len() as u32;
                    let st = unsafe {
                        RegEnumValueW(
                            fa_key,
                            idx,
                            name_buf.as_mut_ptr(),
                            &mut name_len,
                            std::ptr::null_mut(),
                            std::ptr::null_mut(),
                            std::ptr::null_mut(),
                            std::ptr::null_mut(),
                        )
                    };
                    if st != 0 {
                        break;
                    }
                    let val = String::from_utf16_lossy(&name_buf[..name_len as usize]);
                    let clean = val.trim().trim_start_matches('.').to_ascii_lowercase();
                    if !clean.is_empty() {
                        exts.push(clean);
                    }
                    idx += 1;
                }
                unsafe { RegCloseKey(fa_key) };
            }
            exts.sort();
            exts.dedup();
            return FileAssociationStatus {
                supported: true,
                registered: true,
                prog_id,
                extensions: exts,
            };
        }
        return FileAssociationStatus {
            supported: true,
            registered: false,
            prog_id,
            extensions: Vec::new(),
        };
    }
    #[cfg(target_os = "linux")]
    {
        if let Ok(home) = std::env::var("HOME").map(PathBuf::from) {
            let desktop_path = home
                .join(".local/share/applications")
                .join(format!("lukit-plugin-{}.desktop", prog_id.to_ascii_lowercase()));
            if desktop_path.exists() {
                let mut exts = Vec::new();
                if let Ok(content) = fs::read_to_string(&desktop_path) {
                    for line in content.lines() {
                        if let Some(rest) = line.strip_prefix("MimeType=") {
                            for mime in rest.split(';').map(str::trim).filter(|s| !s.is_empty()) {
                                if let Some(sub) = mime.split('/').nth(1) {
                                    let ext = sub.split('+').next().unwrap_or(sub).to_ascii_lowercase();
                                    if !ext.is_empty() && ext != "octet-stream" {
                                        exts.push(ext);
                                    }
                                }
                            }
                        }
                    }
                }
                exts.sort();
                exts.dedup();
                return FileAssociationStatus {
                    supported: true,
                    registered: true,
                    prog_id,
                    extensions: exts,
                };
            }
        }
        return FileAssociationStatus {
            supported: true,
            registered: false,
            prog_id,
            extensions: Vec::new(),
        };
    }
    #[cfg(target_os = "macos")]
    {
        if let Ok(home) = std::env::var("HOME").map(PathBuf::from) {
            let plist_path = home
                .join("Library/Application Support/lukit/file-associations")
                .join(format!("{prog_id}.plist"));
            if plist_path.exists() {
                let mut exts = Vec::new();
                if let Ok(content) = fs::read_to_string(&plist_path) {
                    let mut in_array = false;
                    for line in content.lines() {
                        let t = line.trim();
                        if t == "<array>" {
                            in_array = true;
                        } else if t == "</array>" {
                            in_array = false;
                        } else if in_array {
                            if let Some(inner) = t
                                .strip_prefix("<string>")
                                .and_then(|s| s.strip_suffix("</string>"))
                            {
                                let clean = inner.trim().trim_start_matches('.').to_ascii_lowercase();
                                if !clean.is_empty() {
                                    exts.push(clean);
                                }
                            }
                        }
                    }
                }
                exts.sort();
                exts.dedup();
                return FileAssociationStatus {
                    supported: true,
                    registered: true,
                    prog_id,
                    extensions: exts,
                };
            }
        }
        return FileAssociationStatus {
            supported: true,
            registered: false,
            prog_id,
            extensions: Vec::new(),
        };
    }
    #[cfg(not(any(target_os = "windows", target_os = "linux", target_os = "macos")))]
    {
        FileAssociationStatus {
            supported: false,
            registered: false,
            prog_id,
            extensions: Vec::new(),
        }
    }
}

/// 在 Windows `HKCU\Software\Classes` 注册免 UAC 的文件关联 ProgID（支持在系统“打开方式”与“默认应用”中显示）
pub fn register_file_associations(
    plugin_id: &str,
    display_name: &str,
    extensions: &[String],
) -> LukitResult<FileAssociationStatus> {
    let prog_id = sanitize_prog_id(plugin_id);
    let norm_exts: Vec<String> = if extensions.is_empty() {
        DEFAULT_IMAGE_EXTENSIONS
            .iter()
            .map(|s| s.to_string())
            .collect()
    } else {
        extensions
            .iter()
            .map(|e| e.trim().trim_start_matches('.').to_ascii_lowercase())
            .filter(|e| !e.is_empty() && e.chars().all(|c| c.is_ascii_alphanumeric()))
            .collect()
    };
    if norm_exts.is_empty() {
        return Err(LukitError::InvalidPluginAction("扩展名列表为空".into()));
    }

    #[cfg(target_os = "windows")]
    {
        use std::ffi::OsStr;
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::System::Registry::{
            RegCloseKey, RegCreateKeyExW, RegSetValueExW, HKEY_CURRENT_USER, KEY_WRITE,
            REG_OPTION_NON_VOLATILE, REG_SZ,
        };

        let exe_path = std::env::current_exe()
            .map_err(|e| LukitError::InvalidPluginAction(format!("获取宿主路径失败：{e}")))?;
        let exe_str = exe_path.to_string_lossy().to_string();
        let open_cmd = format!("\"{exe_str}\" \"%1\"");

        let write_reg_sz = |subkey: &str, name: Option<&str>, value: &str| -> LukitResult<()> {
            let sub_w: Vec<u16> = OsStr::new(subkey).encode_wide().chain(Some(0)).collect();
            let mut hkey = std::ptr::null_mut();
            let st = unsafe {
                RegCreateKeyExW(
                    HKEY_CURRENT_USER,
                    sub_w.as_ptr(),
                    0,
                    std::ptr::null_mut(),
                    REG_OPTION_NON_VOLATILE,
                    KEY_WRITE,
                    std::ptr::null(),
                    &mut hkey,
                    std::ptr::null_mut(),
                )
            };
            if st != 0 || hkey.is_null() {
                return Err(LukitError::InvalidPluginAction(format!(
                    "写入注册表键失败（{subkey}，错误码：{st}）"
                )));
            }
            let name_w: Option<Vec<u16>> = name
                .map(|n| OsStr::new(n).encode_wide().chain(Some(0)).collect());
            let val_w: Vec<u16> = OsStr::new(value).encode_wide().chain(Some(0)).collect();
            let st2 = unsafe {
                RegSetValueExW(
                    hkey,
                    name_w.as_ref().map_or(std::ptr::null(), |v| v.as_ptr()),
                    0,
                    REG_SZ,
                    val_w.as_ptr() as *const u8,
                    (val_w.len() * 2) as u32,
                )
            };
            unsafe { RegCloseKey(hkey) };
            if st2 != 0 {
                return Err(LukitError::InvalidPluginAction(format!(
                    "写入注册表值失败（{subkey}，错误码：{st2}）"
                )));
            }
            Ok(())
        };

        // 1. 注册 ProgID
        let prog_key = format!("Software\\Classes\\{prog_id}");
        let label = if display_name.trim().is_empty() {
            "Lukit 文件查看器"
        } else {
            display_name.trim()
        };
        write_reg_sz(&prog_key, None, label)?;
        write_reg_sz(&format!("{prog_key}\\DefaultIcon"), None, &format!("\"{exe_str}\",0"))?;
        write_reg_sz(&format!("{prog_key}\\shell\\open\\command"), None, &open_cmd)?;

        // 2. 注册 Capabilities & FileAssociations & RegisteredApplications
        let cap_key = format!("Software\\Lukit\\Capabilities\\{prog_id}");
        write_reg_sz(&cap_key, Some("ApplicationName"), label)?;
        write_reg_sz(
            &cap_key,
            Some("ApplicationDescription"),
            &format!("{label}（由 Lukit 提供）"),
        )?;
        for ext in &norm_exts {
            let dot_ext = format!(".{ext}");
            write_reg_sz(&format!("{cap_key}\\FileAssociations"), Some(&dot_ext), &prog_id)?;
            write_reg_sz(
                &format!("Software\\Classes\\{dot_ext}\\OpenWithProgids"),
                Some(&prog_id),
                "",
            )?;
        }
        write_reg_sz(
            "Software\\RegisteredApplications",
            Some(&prog_id),
            &cap_key,
        )?;

        return Ok(FileAssociationStatus {
            supported: true,
            registered: true,
            prog_id,
            extensions: norm_exts,
        });
    }

    #[cfg(target_os = "linux")]
    {
        let home = std::env::var("HOME").map(PathBuf::from).map_err(|_| {
            LukitError::InvalidPluginAction("无法获取 HOME 目录以写入 .desktop 文件".into())
        })?;
        let apps_dir = home.join(".local/share/applications");
        fs::create_dir_all(&apps_dir)?;
        let exe = std::env::current_exe()?;
        let desktop_name = format!("lukit-plugin-{}.desktop", prog_id.to_ascii_lowercase());
        let desktop_path = apps_dir.join(&desktop_name);
        let label = if display_name.trim().is_empty() {
            "Lukit 文件查看器"
        } else {
            display_name.trim()
        };
        let mime_types: Vec<String> = norm_exts
            .iter()
            .map(|e| crate::plugin::gateway::attachment::infer_mime_from_ext(e).to_string())
            .collect();
        let mime_line = mime_types.join(";");
        let content = format!(
            "[Desktop Entry]\nType=Application\nName={label}\nExec=\"{}\" %F\nTerminal=false\nMimeType={mime_line};\nCategories=Utility;Viewer;\nNoDisplay=false\n",
            exe.to_string_lossy()
        );
        fs::write(&desktop_path, content)?;
        let _ = std::process::Command::new("update-desktop-database")
            .arg(&apps_dir)
            .output();
        for mime in &mime_types {
            let _ = std::process::Command::new("xdg-mime")
                .args(["default", &desktop_name, mime])
                .output();
        }
        return Ok(FileAssociationStatus {
            supported: true,
            registered: true,
            prog_id,
            extensions: norm_exts,
        });
    }

    #[cfg(target_os = "macos")]
    {
        let home = std::env::var("HOME").map(PathBuf::from).map_err(|_| {
            LukitError::InvalidPluginAction("无法获取 HOME 目录以保存文件关联元数据".into())
        })?;
        let assoc_dir = home.join("Library/Application Support/lukit/file-associations");
        fs::create_dir_all(&assoc_dir)?;
        let plist_path = assoc_dir.join(format!("{prog_id}.plist"));
        let exe = std::env::current_exe()?;
        let label = if display_name.trim().is_empty() {
            "Lukit 文件查看器"
        } else {
            display_name.trim()
        };
        let ext_items: String = norm_exts
            .iter()
            .map(|e| format!("    <string>{e}</string>"))
            .collect::<Vec<_>>()
            .join("\n");
        let plist = format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>ProgId</key><string>{prog_id}</string>
  <key>DisplayName</key><string>{label}</string>
  <key>Executable</key><string>{}</string>
  <key>Extensions</key>
  <array>
{ext_items}
  </array>
</dict>
</plist>
"#,
            exe.to_string_lossy()
        );
        fs::write(&plist_path, plist)?;
        return Ok(FileAssociationStatus {
            supported: true,
            registered: true,
            prog_id,
            extensions: norm_exts,
        });
    }
}

/// 注销指定插件的 Windows 文件关联注册表项
pub fn unregister_file_associations(plugin_id: &str) -> LukitResult<()> {
    let prog_id = sanitize_prog_id(plugin_id);
    #[cfg(target_os = "windows")]
    {
        use std::ffi::OsStr;
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::System::Registry::{
            RegCloseKey, RegDeleteTreeW, RegDeleteValueW, RegOpenKeyExW, HKEY_CURRENT_USER,
            KEY_WRITE,
        };
        let delete_tree = |subkey: &str| {
            let sub_w: Vec<u16> = OsStr::new(subkey).encode_wide().chain(Some(0)).collect();
            unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, sub_w.as_ptr()) };
        };
        delete_tree(&format!("Software\\Classes\\{prog_id}"));
        delete_tree(&format!("Software\\Lukit\\Capabilities\\{prog_id}"));

        let reg_apps: Vec<u16> = OsStr::new("Software\\RegisteredApplications")
            .encode_wide()
            .chain(Some(0))
            .collect();
        let mut hkey = std::ptr::null_mut();
        if unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, reg_apps.as_ptr(), 0, KEY_WRITE, &mut hkey) }
            == 0
            && !hkey.is_null()
        {
            let name_w: Vec<u16> = OsStr::new(&prog_id).encode_wide().chain(Some(0)).collect();
            unsafe {
                RegDeleteValueW(hkey, name_w.as_ptr());
                RegCloseKey(hkey);
            }
        }
        return Ok(());
    }
    #[cfg(target_os = "linux")]
    {
        if let Ok(home) = std::env::var("HOME").map(PathBuf::from) {
            let apps_dir = home.join(".local/share/applications");
            let desktop_path =
                apps_dir.join(format!("lukit-plugin-{}.desktop", prog_id.to_ascii_lowercase()));
            if desktop_path.exists() {
                let _ = fs::remove_file(&desktop_path);
                let _ = std::process::Command::new("update-desktop-database")
                    .arg(&apps_dir)
                    .output();
            }
        }
        return Ok(());
    }
    #[cfg(target_os = "macos")]
    {
        if let Ok(home) = std::env::var("HOME").map(PathBuf::from) {
            let plist_path = home
                .join("Library/Application Support/lukit/file-associations")
                .join(format!("{prog_id}.plist"));
            if plist_path.exists() {
                let _ = fs::remove_file(&plist_path);
            }
        }
        return Ok(());
    }
    #[cfg(not(any(target_os = "windows", target_os = "linux", target_os = "macos")))]
    {
        let _ = prog_id;
        Ok(())
    }
}

/// 打开系统“默认应用”设置页（引导用户将 Lukit 设为常见图片格式默认打开方式）
pub fn open_default_apps_settings() -> LukitResult<()> {
    #[cfg(target_os = "windows")]
    {
        std::process::Command::new("explorer.exe")
            .arg("ms-settings:defaultapps")
            .spawn()
            .map_err(|e| LukitError::InvalidPluginAction(format!("打开默认应用设置失败：{e}")))?;
        return Ok(());
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .arg("x-apple.systempreferences:com.apple.ExtensionsPreferences")
            .spawn()
            .map_err(|e| LukitError::InvalidPluginAction(format!("打开系统设置失败：{e}")))?;
        return Ok(());
    }
    #[cfg(target_os = "linux")]
    {
        let candidates = [
            ("gnome-control-center", vec!["default-apps"]),
            ("systemsettings5", vec!["kcm_componentchooser"]),
            ("systemsettings", vec!["kcm_componentchooser"]),
        ];
        for (cmd, args) in candidates {
            if std::process::Command::new(cmd).args(args).spawn().is_ok() {
                return Ok(());
            }
        }
        if let Ok(home) = std::env::var("HOME") {
            let _ = std::process::Command::new("xdg-open")
                .arg(format!("{home}/.local/share/applications"))
                .spawn();
            return Ok(());
        }
        Err(LukitError::InvalidPluginAction("未找到可用的系统默认应用设置程序".into()))
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
    {
        Err(LukitError::InvalidPluginAction(
            "当前平台暂不支持打开默认应用设置页".into(),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
