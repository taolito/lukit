use serde::Serialize;
use tauri::{AppHandle, Manager, State};

use crate::config::{save_config, LukitConfig, WebDavConfig};
use crate::crypto::{
    decrypt_secret, encrypt_secret, has_master_passphrase, set_master_passphrase,
};
use crate::error::{LukitError, LukitResult};
use crate::paths::LukitPaths;
use crate::sync::{self, SyncReport};
use crate::window;

use super::{hot_reload_plugins, reregister_all_shortcuts, AppState};

#[tauri::command]
pub fn get_config(state: State<'_, AppState>) -> LukitResult<LukitConfig> {
    let cfg = state.config.lock().map_err(|_| LukitError::StateLock)?;
    Ok(cfg.clone())
}

#[tauri::command]
pub fn update_config(
    mut config: LukitConfig,
    app: AppHandle,
    state: State<'_, AppState>,
) -> LukitResult<LukitConfig> {
    let (custom_apps_changed, regex_rules_changed, appearance_changed, auto_update_enabled_now) = {
        let mut guard = state.config.lock().map_err(|_| LukitError::StateLock)?;
        // 保留后端权威的 recent_ids，防止前端设置页保存配置时用旧状态覆盖最近访问记录
        config.recent_ids = guard.recent_ids.clone();
        let apps_changed = guard.custom_apps != config.custom_apps;
        let rules_changed = guard.custom_regex_rules != config.custom_regex_rules;
        let appear_changed = guard.theme != config.theme || guard.material != config.material;
        let auto_update_now = !guard.auto_update_plugins && config.auto_update_plugins;
        *guard = config.clone();
        (apps_changed, rules_changed, appear_changed, auto_update_now)
    };
    save_config(&state.paths, &config)?;
    if appearance_changed {
        window::broadcast_theme_changed(&app, &config.theme, &config.material);
    }
    if auto_update_enabled_now {
        crate::store::trigger_auto_update_from_cache(app.clone(), state.paths.clone());
    }
    if custom_apps_changed || regex_rules_changed {
        let app_count = {
            let mut engine = state
                .search_engine
                .lock()
                .map_err(|_| LukitError::StateLock)?;
            if custom_apps_changed {
                engine.merge_custom_apps(&config.custom_apps);
            }
            if regex_rules_changed {
                engine.set_custom_regex_rules(&config.custom_regex_rules);
            }
            engine.app_count()
        };
        window::emit_index_updated(&app, app_count);
    }
    Ok(config)
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PickedLocalApp {
    pub path: String,
    pub name: String,
    pub working_dir: Option<String>,
}

/// 打开系统原生文件选择器，挑选本地快捷方式或可执行应用
#[tauri::command]
pub async fn pick_local_app_file() -> LukitResult<Option<PickedLocalApp>> {
    let picked = tauri::async_runtime::spawn_blocking(|| {
        #[cfg(target_os = "windows")]
        let filters = vec![
            crate::plugin::gateway::FileDialogFilter {
                name: "快捷方式与应用".to_string(),
                extensions: vec![
                    "lnk".to_string(),
                    "exe".to_string(),
                    "url".to_string(),
                    "bat".to_string(),
                    "cmd".to_string(),
                    "ps1".to_string(),
                    "msc".to_string(),
                ],
            },
            crate::plugin::gateway::FileDialogFilter {
                name: "所有文件".to_string(),
                extensions: vec!["*".to_string()],
            },
        ];
        #[cfg(not(target_os = "windows"))]
        let filters = vec![crate::plugin::gateway::FileDialogFilter {
            name: "所有文件".to_string(),
            extensions: vec!["*".to_string()],
        }];
        crate::plugin::gateway::pick_open_file(Some("选择本地快捷方式或应用程序"), &filters)
    })
    .await
    .map_err(|e| LukitError::Io(std::io::Error::other(e.to_string())))??;

    Ok(picked.map(|p| {
        let name = p
            .file_stem()
            .and_then(|s| s.to_str())
            .filter(|s| !s.trim().is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| p.display().to_string());
        let working_dir = p.parent().map(|d| d.display().to_string());
        PickedLocalApp {
            path: p.display().to_string(),
            name,
            working_dir,
        }
    }))
}

#[tauri::command]
pub async fn test_webdav_connection(webdav: WebDavConfig) -> LukitResult<String> {
    sync::test_webdav_connection(&webdav).await
}

#[tauri::command]
pub async fn webdav_sync_push(state: State<'_, AppState>) -> LukitResult<SyncReport> {
    let (paths, cfg) = {
        let guard = state.config.lock().map_err(|_| LukitError::StateLock)?;
        (state.paths.clone(), guard.clone())
    };

    let report = sync::push_sync_bundle(&paths, &cfg, true).await?;

    if let Ok(mut guard) = state.config.lock() {
        guard.webdav.last_sync_at = Some(report.synced_at);
        guard.webdav.last_sync_hash = Some(report.content_hash.clone());
        if report.etag.is_some() {
            guard.webdav.last_sync_etag = report.etag.clone();
        }
        let _ = save_config(&state.paths, &guard);
    }

    Ok(report)
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PullSyncResponse {
    pub config: LukitConfig,
    pub report: SyncReport,
}

/// 同步落盘后统一刷新插件索引，并在全局快捷键或插件快捷键变更时重新注册
fn apply_synced_runtime_changes(
    app: &AppHandle,
    state: &AppState,
    prev_cfg: &LukitConfig,
    next_cfg: &LukitConfig,
) {
    let _ = hot_reload_plugins(app, state);
    if let Ok(mut engine) = state.search_engine.lock() {
        engine.merge_custom_apps(&next_cfg.custom_apps);
        engine.set_custom_regex_rules(&next_cfg.custom_regex_rules);
    }
    if next_cfg.ocr != prev_cfg.ocr {
        crate::plugin::gateway::ocr::shutdown_ocr_sidecar();
        if next_cfg.auto_install_plugin_runtimes && !next_cfg.ocr.model_id.trim().is_empty() {
            crate::store::runtimes::spawn_background_provision_ocr_model_if_missing(
                app.clone(),
                state.paths.clone(),
                next_cfg.ocr.model_id.clone(),
            );
        }
    }
    #[cfg(desktop)]
    {
        if next_cfg.shortcut != prev_cfg.shortcut
            || next_cfg.plugin_shortcuts != prev_cfg.plugin_shortcuts
        {
            let _ = reregister_all_shortcuts(app, next_cfg);
        }
    }
}

#[tauri::command]
pub async fn webdav_sync_merge(
    app: AppHandle,
    state: State<'_, AppState>,
) -> LukitResult<PullSyncResponse> {
    let (paths, current_cfg) = {
        let guard = state.config.lock().map_err(|_| LukitError::StateLock)?;
        (state.paths.clone(), guard.clone())
    };

    let (merged, report) = sync::smart_sync_bundle(&paths, &current_cfg).await?;

    {
        let mut guard = state.config.lock().map_err(|_| LukitError::StateLock)?;
        *guard = merged.clone();
    }

    if report.local_updated || !report.auto_installed_plugins.is_empty() {
        apply_synced_runtime_changes(&app, &state, &current_cfg, &merged);
    }

    Ok(PullSyncResponse {
        config: merged,
        report,
    })
}

#[tauri::command]
pub async fn webdav_sync_pull(
    app: AppHandle,
    state: State<'_, AppState>,
) -> LukitResult<PullSyncResponse> {
    let (paths, current_cfg) = {
        let guard = state.config.lock().map_err(|_| LukitError::StateLock)?;
        (state.paths.clone(), guard.clone())
    };

    let (merged, report) = sync::pull_sync_bundle(&paths, &current_cfg).await?;

    {
        let mut guard = state.config.lock().map_err(|_| LukitError::StateLock)?;
        *guard = merged.clone();
    }

    apply_synced_runtime_changes(&app, &state, &current_cfg, &merged);

    Ok(PullSyncResponse {
        config: merged,
        report,
    })
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncEncryptionStatus {
    pub configured: bool,
    pub key_file: String,
    pub max_plugin_sync_kb: usize,
}

#[tauri::command]
pub fn get_sync_encryption_status(state: State<'_, AppState>) -> LukitResult<SyncEncryptionStatus> {
    let max_kb = state
        .config
        .lock()
        .map(|c| c.webdav.max_plugin_sync_kb)
        .unwrap_or(sync::DEFAULT_MAX_PLUGIN_SYNC_KB);
    Ok(SyncEncryptionStatus {
        configured: has_master_passphrase(&state.paths),
        key_file: state.paths.sync_key_path().to_string_lossy().to_string(),
        max_plugin_sync_kb: max_kb,
    })
}

#[tauri::command]
pub fn set_sync_encryption_key(
    passphrase: String,
    state: State<'_, AppState>,
) -> LukitResult<bool> {
    set_master_passphrase(&state.paths, &passphrase)?;
    Ok(has_master_passphrase(&state.paths))
}

#[tauri::command]
pub fn encrypt_sync_secret(
    plaintext: String,
    state: State<'_, AppState>,
) -> LukitResult<String> {
    encrypt_secret(&state.paths, &plaintext)
}

#[tauri::command]
pub fn decrypt_sync_secret(
    ciphertext: String,
    state: State<'_, AppState>,
) -> LukitResult<String> {
    decrypt_secret(&state.paths, &ciphertext)
}

#[tauri::command]
pub fn get_autostart_status() -> bool {
    crate::autostart::is_autostart_enabled()
}

#[tauri::command]
pub fn set_autostart(
    enabled: bool,
    state: State<'_, AppState>,
) -> LukitResult<LukitConfig> {
    let actual = crate::autostart::set_autostart_enabled(enabled)?;
    let mut cfg = state.config.lock().map_err(|_| LukitError::StateLock)?;
    cfg.launch_at_login = actual;
    save_config(&state.paths, &cfg)?;
    Ok(cfg.clone())
}

const APP_REPO_URL: &str = "https://github.com/taolito/lukit";
const APP_RELEASES_URL: &str = "https://github.com/taolito/lukit/releases";
const APP_ISSUES_URL: &str = "https://github.com/taolito/lukit/issues";
const APP_LATEST_RELEASE_API: &str = "https://api.github.com/repos/taolito/lukit/releases/latest";

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppInfo {
    pub name: String,
    pub version: String,
    pub os: String,
    pub arch: String,
    pub repo_url: String,
    pub releases_url: String,
    pub issues_url: String,
    pub license: String,
    pub data_dir: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateCheckResult {
    pub current_version: String,
    pub latest_version: Option<String>,
    pub has_update: bool,
    pub release_name: Option<String>,
    pub release_notes: Option<String>,
    pub release_url: String,
    pub published_at: Option<String>,
    pub message: String,
}

#[derive(Debug, serde::Deserialize)]
struct GithubLatestRelease {
    tag_name: String,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    body: Option<String>,
    #[serde(default)]
    html_url: Option<String>,
    #[serde(default)]
    published_at: Option<String>,
}

fn parse_semver_tuple(raw: &str) -> Option<(u64, u64, u64)> {
    let clean = raw
        .trim()
        .trim_start_matches('v')
        .trim_start_matches('V')
        .split(['-', '+'])
        .next()?
        .trim();
    let mut parts = clean.split('.');
    let major = parts.next()?.parse::<u64>().ok()?;
    let minor = parts.next().unwrap_or("0").parse::<u64>().ok()?;
    let patch = parts.next().unwrap_or("0").parse::<u64>().ok()?;
    Some((major, minor, patch))
}

pub(super) fn is_newer_semver(current: &str, candidate: &str) -> bool {
    match (parse_semver_tuple(current), parse_semver_tuple(candidate)) {
        (Some(cur), Some(cand)) => cand > cur,
        _ => candidate.trim().trim_start_matches(['v', 'V'])
            != current.trim().trim_start_matches(['v', 'V']),
    }
}

#[tauri::command]
pub fn get_app_info(state: State<'_, AppState>) -> AppInfo {
    AppInfo {
        name: "Lukit".to_string(),
        version: env!("CARGO_PKG_VERSION").to_string(),
        os: std::env::consts::OS.to_string(),
        arch: std::env::consts::ARCH.to_string(),
        repo_url: APP_REPO_URL.to_string(),
        releases_url: APP_RELEASES_URL.to_string(),
        issues_url: APP_ISSUES_URL.to_string(),
        license: "MIT".to_string(),
        data_dir: state.paths.root.display().to_string(),
    }
}

#[tauri::command]
pub async fn check_app_update() -> LukitResult<UpdateCheckResult> {
    let current = env!("CARGO_PKG_VERSION").to_string();
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(12))
        .user_agent(format!("Lukit/{current}"))
        .build()
        .map_err(LukitError::Network)?;

    let resp = client
        .get(APP_LATEST_RELEASE_API)
        .header("Accept", "application/vnd.github+json")
        .send()
        .await
        .map_err(|e| LukitError::SyncError(format!("检查更新失败，无法连接 GitHub：{e}")))?;

    let status = resp.status();
    if status.as_u16() == 404 {
        return Ok(UpdateCheckResult {
            current_version: current,
            latest_version: None,
            has_update: false,
            release_name: None,
            release_notes: None,
            release_url: APP_RELEASES_URL.to_string(),
            published_at: None,
            message: "仓库暂未发布正式 Release，当前已是最新开发版本".to_string(),
        });
    }
    if !status.is_success() {
        return Err(LukitError::SyncError(format!(
            "检查更新失败（GitHub 返回 HTTP {}）",
            status.as_u16()
        )));
    }

    let release: GithubLatestRelease = resp
        .json()
        .await
        .map_err(|e| LukitError::SyncError(format!("解析版本信息失败：{e}")))?;
    let latest_clean = release
        .tag_name
        .trim()
        .trim_start_matches(['v', 'V'])
        .to_string();
    let has_update = is_newer_semver(&current, &latest_clean);
    let release_url = release
        .html_url
        .filter(|u| !u.trim().is_empty())
        .unwrap_or_else(|| APP_RELEASES_URL.to_string());
    let message = if has_update {
        format!("发现新版本 v{latest_clean}（当前 v{current}）")
    } else {
        format!("当前已是最新版本（v{current}）")
    };

    Ok(UpdateCheckResult {
        current_version: current,
        latest_version: Some(latest_clean),
        has_update,
        release_name: release.name,
        release_notes: release.body.map(|b| b.chars().take(600).collect()),
        release_url,
        published_at: release.published_at,
        message,
    })
}

#[tauri::command]
pub fn open_external_url(url: String) -> LukitResult<()> {
    let safe_url = crate::plugin::gateway::validate_external_url(&url)?;
    crate::plugin::gateway::open_external_url(&safe_url)
}

#[tauri::command]
pub fn open_data_dir(state: State<'_, AppState>) -> LukitResult<()> {
    let dir = &state.paths.root;
    std::fs::create_dir_all(dir)?;
    #[cfg(target_os = "windows")]
    {
        std::process::Command::new("explorer")
            .arg(dir)
            .spawn()?;
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .arg(dir)
            .spawn()?;
    }
    #[cfg(target_os = "linux")]
    {
        std::process::Command::new("xdg-open")
            .arg(dir)
            .spawn()?;
    }
    Ok(())
}

/// 判断当前时刻是否到达定时同步触发条件
pub fn is_auto_sync_due(webdav: &WebDavConfig, now_unix_secs: u64) -> bool {
    if !webdav.enabled || !webdav.auto_sync_enabled {
        return false;
    }
    if webdav.protocol != "webdav" || webdav.url.trim().is_empty() {
        return false;
    }
    let interval_secs = webdav.auto_sync_interval_minutes.clamp(5, 1440) * 60;
    let last = webdav.last_sync_at.unwrap_or(0);
    now_unix_secs.saturating_sub(last) >= interval_secs
}

fn apply_background_smart_sync(
    app: &AppHandle,
    paths: &LukitPaths,
    current_cfg: &LukitConfig,
) -> LukitResult<SyncReport> {
    use tauri::Emitter;
    let (merged, report) =
        tauri::async_runtime::block_on(sync::smart_sync_bundle(paths, current_cfg))?;

    let state = app.state::<AppState>();
    if let Ok(mut guard) = state.config.lock() {
        *guard = merged.clone();
    }

    if report.local_updated || !report.auto_installed_plugins.is_empty() {
        apply_synced_runtime_changes(app, &state, current_cfg, &merged);
    }

    if !report.skipped {
        let _ = app.emit("lukit:auto-sync-completed", &merged);
        if !report.auto_installed_plugins.is_empty() {
            let msg = format!(
                "已同步云端配置并自动补装插件：{}",
                report.auto_installed_plugins.join("、")
            );
            let _ = app.emit("lukit:sync-notice", &msg);
        } else if report.local_updated {
            let _ = app.emit("lukit:sync-notice", "已从云端合并最新配置");
        }
    }

    Ok(report)
}

/// 后台同步调度器：启动时自动检查拉取/合并，并按设定间隔执行双向智能合并同步（含失败指数退避）
pub fn spawn_background_auto_sync(app: AppHandle) {
    std::thread::spawn(move || {
        const BACKOFF_SECS: [u64; 4] = [120, 300, 900, 1800];
        let mut consecutive_failures: usize = 0;
        let mut next_retry_at: u64 = 0;
        let mut last_endpoint = String::new();

        // 启动后延迟 2 秒自动检查云端配置并执行字段级合并与缺失插件补装
        std::thread::sleep(std::time::Duration::from_secs(2));
        let startup_snapshot = {
            let state = app.state::<AppState>();
            state.config.lock().ok().and_then(|guard| {
                if guard.webdav.enabled
                    && guard.webdav.protocol == "webdav"
                    && !guard.webdav.url.trim().is_empty()
                {
                    last_endpoint = guard.webdav.url.clone();
                    Some((state.paths.clone(), guard.clone()))
                } else {
                    None
                }
            })
        };
        if let Some((paths, cfg)) = startup_snapshot {
            if let Err(err) = apply_background_smart_sync(&app, &paths, &cfg) {
                eprintln!("[lukit] startup auto-sync check failed: {err}");
            }
        }

        loop {
            std::thread::sleep(std::time::Duration::from_secs(60));
            let now_secs = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0);

            let snapshot = {
                let state = app.state::<AppState>();
                let Ok(guard) = state.config.lock() else {
                    continue;
                };
                if guard.webdav.url != last_endpoint {
                    last_endpoint = guard.webdav.url.clone();
                    consecutive_failures = 0;
                    next_retry_at = 0;
                }
                if now_secs < next_retry_at || !is_auto_sync_due(&guard.webdav, now_secs) {
                    continue;
                }
                (state.paths.clone(), guard.clone())
            };

            let (paths, cfg) = snapshot;
            match apply_background_smart_sync(&app, &paths, &cfg) {
                Ok(_) => {
                    consecutive_failures = 0;
                    next_retry_at = 0;
                }
                Err(err) => {
                    let delay = BACKOFF_SECS[consecutive_failures.min(BACKOFF_SECS.len() - 1)];
                    consecutive_failures = consecutive_failures.saturating_add(1);
                    next_retry_at = now_secs.saturating_add(delay);
                    eprintln!("[lukit] background auto-sync failed (retry in {delay}s): {err}");
                }
            }
        }
    });
}
