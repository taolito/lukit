use std::collections::HashSet;
use std::fs;

use serde::Serialize;
use serde_json::Value;
use tauri::{AppHandle, Emitter, Manager, State};

use crate::config::{load_config, load_enabled_plugins, save_config, save_enabled_plugins, write_json_atomic};
use crate::error::{LukitError, LukitResult};
use crate::plugin::manifest::{
    build_installed_summary, list_installed_summaries, parse_shortcut_target,
    scan_installed_manifests, validate_plugin_id, InstalledPluginSummary, PluginManifest,
};
use crate::plugin::protocol::build_plugin_entry_url;
use crate::secrets::{self, SecretMetadata};
use crate::store::{
    download_and_install_plugin, fetch_default_store_catalog,
    fetch_store_plugin_detail as fetch_store_detail_impl, StoreCatalogResponse, StorePluginDetail,
    StorePluginEntry,
};
use crate::sync;
use crate::window;

use super::{hot_reload_plugins, require_main_window, reregister_all_shortcuts, AppState, PluginSession};

#[tauri::command]
pub async fn fetch_store_plugins(
    force_refresh: Option<bool>,
    window: tauri::WebviewWindow,
    app: AppHandle,
    state: State<'_, AppState>,
) -> LukitResult<StoreCatalogResponse> {
    require_main_window(&window, "fetch_store_plugins")?;
    let installed_ids: HashSet<String> = scan_installed_manifests(&state.paths)
        .into_iter()
        .map(|m| m.id)
        .collect();
    let enabled_ids: HashSet<String> = load_enabled_plugins(&state.paths)?.into_iter().collect();

    fetch_default_store_catalog(
        Some(&app),
        &state.paths,
        &installed_ids,
        &enabled_ids,
        force_refresh.unwrap_or(false),
    )
    .await
}

#[tauri::command]
pub async fn fetch_store_plugin_detail(
    plugin_id: String,
    version: String,
    detail_path: Option<String>,
    detail_url: Option<String>,
    window: tauri::WebviewWindow,
    state: State<'_, AppState>,
) -> LukitResult<StorePluginDetail> {
    require_main_window(&window, "fetch_store_plugin_detail")?;
    fetch_store_detail_impl(
        &state.paths,
        &plugin_id,
        &version,
        detail_path.as_deref(),
        detail_url.as_deref(),
    )
    .await
}

#[tauri::command]
pub async fn install_store_plugin(
    plugin: StorePluginEntry,
    window: tauri::WebviewWindow,
    app: AppHandle,
    state: State<'_, AppState>,
) -> LukitResult<InstalledPluginSummary> {
    require_main_window(&window, "install_store_plugin")?;
    let paths = state.paths.clone();
    let manifest = download_and_install_plugin(Some(&app), &paths, &plugin).await?;

    let mut enabled = load_enabled_plugins(&paths)?;
    if !enabled.iter().any(|id| id == &manifest.id) {
        enabled.push(manifest.id.clone());
        save_enabled_plugins(&paths, &enabled)?;
    }

    window::invalidate_plugin_runtime(&app, &manifest.id);
    hot_reload_plugins(&app, &state)?;
    crate::plugin::task_manager::relaunch_autostart_plugins_if_enabled(
        app.clone(),
        vec![manifest.id.clone()],
    );

    let (shortcuts, auto_install_runtimes, preferred_ocr_model) = state
        .config
        .lock()
        .map(|c| {
            (
                c.plugin_shortcuts.clone(),
                c.auto_install_plugin_runtimes,
                c.ocr.model_id.clone(),
            )
        })
        .unwrap_or_else(|_| (Default::default(), true, String::new()));
    if auto_install_runtimes {
        crate::store::runtimes::spawn_background_runtime_provision_for_plugin(
            app.clone(),
            paths.clone(),
            manifest.clone(),
            Some(preferred_ocr_model),
        );
    }
    Ok(build_installed_summary(manifest, true, &shortcuts))
}

#[tauri::command]
pub fn list_installed_plugins(
    window: tauri::WebviewWindow,
    state: State<'_, AppState>,
) -> LukitResult<Vec<InstalledPluginSummary>> {
    require_main_window(&window, "list_installed_plugins")?;
    let enabled = load_enabled_plugins(&state.paths)?;
    let shortcuts = state
        .config
        .lock()
        .map(|c| c.plugin_shortcuts.clone())
        .unwrap_or_default();
    Ok(list_installed_summaries(&state.paths, &enabled, &shortcuts))
}

#[tauri::command]
pub fn toggle_plugin_enabled(
    plugin_id: String,
    enabled: bool,
    window: tauri::WebviewWindow,
    app: AppHandle,
    state: State<'_, AppState>,
) -> LukitResult<Vec<InstalledPluginSummary>> {
    require_main_window(&window, "toggle_plugin_enabled")?;
    validate_plugin_id(&plugin_id)?;
    let mut list = load_enabled_plugins(&state.paths)?;
    let target_id = plugin_id.clone();
    if enabled {
        if !list.iter().any(|id| id == &plugin_id) {
            list.push(plugin_id);
        }
    } else {
        window::invalidate_plugin_runtime(&app, &plugin_id);
        list.retain(|id| id != &plugin_id);
    }
    save_enabled_plugins(&state.paths, &list)?;
    hot_reload_plugins(&app, &state)?;
    if enabled {
        crate::plugin::task_manager::relaunch_autostart_plugins_if_enabled(
            app.clone(),
            vec![target_id],
        );
    }
    let cfg_snapshot = state.config.lock().ok().map(|c| c.clone());
    #[cfg(desktop)]
    if let Some(ref cfg) = cfg_snapshot {
        let _ = reregister_all_shortcuts(&app, cfg);
    }
    let shortcuts = cfg_snapshot
        .map(|c| c.plugin_shortcuts)
        .unwrap_or_default();
    Ok(list_installed_summaries(&state.paths, &list, &shortcuts))
}

#[tauri::command]
pub fn uninstall_plugin(
    plugin_id: String,
    window: tauri::WebviewWindow,
    app: AppHandle,
    state: State<'_, AppState>,
) -> LukitResult<Vec<InstalledPluginSummary>> {
    require_main_window(&window, "uninstall_plugin")?;
    validate_plugin_id(&plugin_id)?;
    window::invalidate_plugin_runtime(&app, &plugin_id);
    let _ = crate::file_associations::unregister_file_associations(&plugin_id);
    let _ = secrets::delete_all_plugin_secrets(&state.paths, &plugin_id);
    let dir = state.paths.plugin_dir(&plugin_id);
    if dir.exists() {
        crate::store::remove_dir_all_with_retry(&dir)?;
    }

    let mut list = load_enabled_plugins(&state.paths)?;
    list.retain(|id| id != &plugin_id);
    save_enabled_plugins(&state.paths, &list)?;

    let (shortcuts, updated_regex_rules) = {
        let mut cfg = state.config.lock().map_err(|_| LukitError::StateLock)?;
        let before_sc = cfg.plugin_shortcuts.len();
        cfg.plugin_shortcuts
            .retain(|k, _| parse_shortcut_target(k).0 != plugin_id);
        let shortcuts_changed = cfg.plugin_shortcuts.len() != before_sc;

        let before_auto = cfg.plugin_autostart.len();
        cfg.plugin_autostart.retain(|id| id != &plugin_id);

        let before_assoc = cfg.file_association_defaults.len();
        cfg.file_association_defaults.retain(|_, pid| pid != &plugin_id);

        let before_ov = cfg.plugin_window_overrides.len();
        let ov_prefix = format!("{plugin_id}:");
        cfg.plugin_window_overrides
            .retain(|k, _| k != &plugin_id && !k.starts_with(&ov_prefix));

        let item_prefix = format!("plugin:{plugin_id}:");
        let before_recent = cfg.recent_ids.len();
        cfg.recent_ids.retain(|id| !id.starts_with(&item_prefix));

        let before_regex = cfg.custom_regex_rules.len();
        cfg.custom_regex_rules
            .retain(|r| !r.target_id.starts_with(&item_prefix));
        let regex_changed = cfg.custom_regex_rules.len() != before_regex;

        let any_cfg_changed = shortcuts_changed
            || cfg.plugin_autostart.len() != before_auto
            || cfg.file_association_defaults.len() != before_assoc
            || cfg.plugin_window_overrides.len() != before_ov
            || cfg.recent_ids.len() != before_recent
            || regex_changed;
        if any_cfg_changed {
            let _ = save_config(&state.paths, &cfg);
        }
        if shortcuts_changed {
            #[cfg(desktop)]
            {
                let _ = reregister_all_shortcuts(&app, &cfg);
            }
        }
        (
            cfg.plugin_shortcuts.clone(),
            regex_changed.then(|| cfg.custom_regex_rules.clone()),
        )
    };
    if let Some(rules) = updated_regex_rules {
        if let Ok(mut engine) = state.search_engine.lock() {
            engine.set_custom_regex_rules(&rules);
        }
    }

    hot_reload_plugins(&app, &state)?;
    Ok(list_installed_summaries(&state.paths, &list, &shortcuts))
}

#[tauri::command]
pub fn open_plugin_settings_page(
    plugin_id: String,
    window: tauri::WebviewWindow,
    state: State<'_, AppState>,
) -> LukitResult<PluginSession> {
    require_main_window(&window, "open_plugin_settings_page")?;
    validate_plugin_id(&plugin_id)?;
    let manifest = crate::plugin::cache::get_enabled_manifest_cached(&state.paths, &plugin_id)?;
    let settings_entry = manifest
        .settings_entry
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            LukitError::InvalidPluginAction(format!("插件 {} 未提供自定义设置页面", manifest.name))
        })?;
    if !crate::plugin::manifest::is_safe_relative_entry(settings_entry) {
        return Err(LukitError::InvalidPluginAction(
            "插件设置页面入口路径不合法".to_string(),
        ));
    }
    let entry_path = state.paths.plugin_dir(&plugin_id).join(settings_entry);
    if !entry_path.is_file() {
        return Err(LukitError::InvalidPluginAction(format!(
            "未找到插件设置页面文件：{settings_entry}"
        )));
    }
    let icon_url = crate::plugin::manifest::resolve_plugin_icon_url(&state.paths, &manifest);
    Ok(PluginSession {
        plugin_id: manifest.id.clone(),
        feature_code: "__settings__".to_string(),
        name: format!("{} · 设置", manifest.name),
        version: manifest.version.clone(),
        entry_url: build_plugin_entry_url(&manifest.id, settings_entry),
        icon_url,
        placeholder: Some(format!("搜索 {} 设置", manifest.name)),
        seed_input_from_attachment: Some("none".to_string()),
        lifecycle: "ephemeral".to_string(),
        permissions: manifest.permissions.clone(),
        route_params: None,
    })
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginSettingsPayload {
    pub schema: Vec<crate::plugin::manifest::PluginSettingField>,
    pub values: serde_json::Map<String, Value>,
    pub secret_previews: serde_json::Map<String, Value>,
}

#[tauri::command]
pub fn get_plugin_settings(
    plugin_id: String,
    window: tauri::WebviewWindow,
    state: State<'_, AppState>,
) -> LukitResult<PluginSettingsPayload> {
    require_main_window(&window, "get_plugin_settings")?;
    validate_plugin_id(&plugin_id)?;
    let manifest_path = state.paths.plugin_dir(&plugin_id).join("manifest.json");
    let raw = fs::read_to_string(&manifest_path)
        .map_err(|_| LukitError::PluginNotEnabled(plugin_id.clone()))?;
    let manifest: PluginManifest = serde_json::from_str(&raw)?;

    let local_data: serde_json::Map<String, Value> = fs::read_to_string(
        state.paths.plugin_dir(&plugin_id).join("data.json"),
    )
    .ok()
    .and_then(|s| serde_json::from_str::<Value>(&s).ok())
    .and_then(|v| v.as_object().cloned())
    .unwrap_or_default();

    let sync_data: serde_json::Map<String, Value> =
        sync::read_plugin_sync_data(&state.paths, &plugin_id)
            .ok()
            .and_then(|v| v.as_object().cloned())
            .unwrap_or_default();

    let secret_meta = secrets::list_plugin_secrets(&state.paths, &plugin_id)?;
    let mut secret_previews = serde_json::Map::new();
    for m in secret_meta {
        secret_previews.insert(m.key, Value::String(m.masked_preview));
    }

    let mut values = serde_json::Map::new();
    for field in &manifest.settings_schema {
        if field.secret {
            // 凭证字段永不向设置 UI 回传明文，仅返回脱敏摘要于 secret_previews
            continue;
        }
        let val = if field.sync {
            sync_data.get(&field.key).cloned()
        } else {
            local_data.get(&field.key).cloned()
        }
        .or_else(|| field.default_value.clone())
        .unwrap_or(Value::Null);
        values.insert(field.key.clone(), val);
    }

    Ok(PluginSettingsPayload {
        schema: manifest.settings_schema,
        values,
        secret_previews,
    })
}

#[tauri::command]
pub fn save_plugin_settings(
    plugin_id: String,
    values: serde_json::Map<String, Value>,
    window: tauri::WebviewWindow,
    app: AppHandle,
    state: State<'_, AppState>,
) -> LukitResult<PluginSettingsPayload> {
    require_main_window(&window, "save_plugin_settings")?;
    validate_plugin_id(&plugin_id)?;
    let manifest_path = state.paths.plugin_dir(&plugin_id).join("manifest.json");
    let raw = fs::read_to_string(&manifest_path)
        .map_err(|_| LukitError::PluginNotEnabled(plugin_id.clone()))?;
    let manifest: PluginManifest = serde_json::from_str(&raw)?;

    let local_path = state.paths.plugin_dir(&plugin_id).join("data.json");
    let mut local_data: serde_json::Map<String, Value> = fs::read_to_string(&local_path)
        .ok()
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .and_then(|v| v.as_object().cloned())
        .unwrap_or_default();

    let mut sync_data: serde_json::Map<String, Value> =
        sync::read_plugin_sync_data(&state.paths, &plugin_id)
            .ok()
            .and_then(|v| v.as_object().cloned())
            .unwrap_or_default();

    let mut touched_local = false;
    let mut touched_sync = false;

    for field in &manifest.settings_schema {
        let Some(v) = values.get(&field.key) else {
            continue;
        };
        if field.secret {
            // 仅当用户输入了非空新凭证时更新加密托管库
            if let Some(plain) = v.as_str().map(str::trim).filter(|s| !s.is_empty()) {
                secrets::set_plugin_secret(
                    &state.paths,
                    &plugin_id,
                    &field.key,
                    Some(&field.label),
                    plain,
                )?;
            }
        } else if field.sync {
            sync_data.insert(field.key.clone(), v.clone());
            touched_sync = true;
        } else {
            local_data.insert(field.key.clone(), v.clone());
            touched_local = true;
        }
    }

    if touched_local {
        write_json_atomic(&local_path, &Value::Object(local_data))?;
    }
    if touched_sync {
        let cfg = load_config(&state.paths);
        let max_bytes = sync::max_plugin_sync_bytes(&cfg);
        sync::write_plugin_sync_data(&state.paths, &plugin_id, &Value::Object(sync_data), max_bytes)?;
    }

    let updated = get_plugin_settings(plugin_id.clone(), window, state)?;
    let event_payload = serde_json::json!({
        "type": "lukit:settings-changed",
        "pluginId": plugin_id,
        "values": updated.values,
    });
    if let Some(main_win) = app.get_webview_window(crate::window::MAIN_WINDOW_LABEL) {
        let _ = main_win.emit_to(
            main_win.label(),
            "lukit://plugin-settings-changed",
            event_payload.clone(),
        );
    }
    let prefix = crate::window::plugin_window_prefix(&plugin_id);
    for (label, win) in app.webview_windows() {
        if label.starts_with(&prefix) {
            crate::window::dispatch_plugin_window_message(&win, &event_payload);
        }
    }
    crate::plugin::sidecar_sessions::broadcast_host_event_to_sidecars(
        Some(&plugin_id),
        "settings-changed",
        serde_json::json!({ "values": updated.values }),
    );
    Ok(updated)
}

#[tauri::command]
pub fn set_plugin_secret_from_host(
    plugin_id: String,
    key: String,
    label: Option<String>,
    plaintext: String,
    window: tauri::WebviewWindow,
    state: State<'_, AppState>,
) -> LukitResult<SecretMetadata> {
    require_main_window(&window, "set_plugin_secret_from_host")?;
    secrets::set_plugin_secret(&state.paths, &plugin_id, &key, label.as_deref(), &plaintext)
}

#[tauri::command]
pub fn resolve_host_secret_prompt(
    request_id: String,
    result: Value,
    window: tauri::WebviewWindow,
) -> LukitResult<bool> {
    require_main_window(&window, "resolve_host_secret_prompt")?;
    Ok(secrets::resolve_secret_prompt(&request_id, result))
}

#[tauri::command]
pub fn list_plugin_secrets_meta(
    plugin_id: String,
    window: tauri::WebviewWindow,
    state: State<'_, AppState>,
) -> LukitResult<Vec<SecretMetadata>> {
    require_main_window(&window, "list_plugin_secrets_meta")?;
    secrets::list_plugin_secrets(&state.paths, &plugin_id)
}

#[tauri::command]
pub fn delete_plugin_secret_from_host(
    plugin_id: String,
    key: String,
    window: tauri::WebviewWindow,
    state: State<'_, AppState>,
) -> LukitResult<bool> {
    require_main_window(&window, "delete_plugin_secret_from_host")?;
    secrets::delete_plugin_secret(&state.paths, &plugin_id, &key)
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalImportResult {
    pub canceled: bool,
    pub upgraded: bool,
    pub plugin: Option<InstalledPluginSummary>,
}

#[tauri::command]
pub async fn import_local_plugin_package(
    window: tauri::WebviewWindow,
    app: AppHandle,
    state: State<'_, AppState>,
) -> LukitResult<LocalImportResult> {
    require_main_window(&window, "import_local_plugin_package")?;
    let picked = tauri::async_runtime::spawn_blocking(|| {
        let filters = vec![crate::plugin::gateway::FileDialogFilter {
            name: "Lukit 插件包 (*.zip)".to_string(),
            extensions: vec!["zip".to_string()],
        }];
        crate::plugin::gateway::pick_open_file(Some("选择 Lukit 本地插件包 (.zip)"), &filters)
    })
    .await
    .map_err(|e| LukitError::InvalidPluginAction(format!("打开文件选择器失败：{e}")))??;

    let Some(zip_path) = picked else {
        return Ok(LocalImportResult {
            canceled: true,
            upgraded: false,
            plugin: None,
        });
    };

    let meta = std::fs::metadata(&zip_path)?;
    if meta.len() > 50 * 1024 * 1024 {
        return Err(LukitError::InvalidPluginPackage(
            "本地插件包体积超出 50 MB 上限".to_string(),
        ));
    }

    let bytes = std::fs::read(&zip_path)?;
    let paths = state.paths.clone();
    let paths_for_install = paths.clone();
    let app_for_install = app.clone();
    let (manifest, upgraded) = tauri::async_runtime::spawn_blocking(move || {
        crate::store::install_local_plugin_from_zip_bytes(
            &paths_for_install,
            Some(&app_for_install),
            &bytes,
        )
    })
    .await
    .map_err(|e| LukitError::InvalidPluginAction(format!("导入本地插件包任务异常中断：{e}")))??;

    let mut enabled = load_enabled_plugins(&paths)?;
    if !enabled.iter().any(|id| id == &manifest.id) {
        enabled.push(manifest.id.clone());
        save_enabled_plugins(&paths, &enabled)?;
    }

    window::invalidate_plugin_runtime(&app, &manifest.id);
    hot_reload_plugins(&app, &state)?;
    crate::plugin::task_manager::relaunch_autostart_plugins_if_enabled(
        app.clone(),
        vec![manifest.id.clone()],
    );

    let (shortcuts, auto_install_runtimes, preferred_ocr_model) = state
        .config
        .lock()
        .map(|c| {
            (
                c.plugin_shortcuts.clone(),
                c.auto_install_plugin_runtimes,
                c.ocr.model_id.clone(),
            )
        })
        .unwrap_or_else(|_| (Default::default(), true, String::new()));
    if auto_install_runtimes {
        crate::store::runtimes::spawn_background_runtime_provision_for_plugin(
            app.clone(),
            paths.clone(),
            manifest.clone(),
            Some(preferred_ocr_model),
        );
    }

    Ok(LocalImportResult {
        canceled: false,
        upgraded,
        plugin: Some(build_installed_summary(manifest, true, &shortcuts)),
    })
}

/// 仅允许主启动器窗口同步当前会话授权给插件的附件文件路径白名单
#[tauri::command]
pub fn sync_plugin_attachment_scope(
    plugin_id: String,
    paths: Vec<String>,
    window: tauri::WebviewWindow,
) -> LukitResult<()> {
    require_main_window(&window, "sync_plugin_attachment_scope")?;
    validate_plugin_id(&plugin_id)?;
    crate::plugin::gateway::set_plugin_attachment_scope(&plugin_id, &paths);
    Ok(())
}


#[tauri::command]
pub fn get_task_manager_snapshot(
    window: tauri::WebviewWindow,
    app: AppHandle,
    state: State<'_, AppState>,
) -> LukitResult<crate::plugin::task_manager::TaskManagerSnapshot> {
    require_main_window(&window, "get_task_manager_snapshot")?;
    let cfg = state
        .config
        .lock()
        .map_err(|_| LukitError::StateLock)?
        .clone();
    Ok(crate::plugin::task_manager::collect_task_manager_snapshot(&app, &state.paths, &cfg))
}

#[tauri::command]
pub fn force_kill_plugin_runtime(
    plugin_id: String,
    disable_autostart: Option<bool>,
    window: tauri::WebviewWindow,
    app: AppHandle,
    state: State<'_, AppState>,
) -> LukitResult<bool> {
    require_main_window(&window, "force_kill_plugin_runtime")?;
    validate_plugin_id(&plugin_id)?;
    crate::plugin::task_manager::force_kill_plugin_runtime(
        &app,
        &state.paths,
        &plugin_id,
        disable_autostart.unwrap_or(false),
    )?;
    Ok(true)
}

#[tauri::command]
pub fn set_plugin_autostart(
    plugin_id: String,
    enabled: bool,
    window: tauri::WebviewWindow,
    state: State<'_, AppState>,
) -> LukitResult<bool> {
    require_main_window(&window, "set_plugin_autostart")?;
    validate_plugin_id(&plugin_id)?;
    let mut cfg = state.config.lock().map_err(|_| LukitError::StateLock)?;
    crate::plugin::task_manager::set_plugin_autostart(&state.paths, &mut cfg, &plugin_id, enabled)
}

#[tauri::command]
pub fn focus_plugin_window_by_label(
    label: String,
    window: tauri::WebviewWindow,
    app: AppHandle,
) -> LukitResult<bool> {
    require_main_window(&window, "focus_plugin_window_by_label")?;
    window::focus_plugin_window_by_label(&app, &label)
}
