use tauri::{AppHandle, State};

use crate::config::{save_config, LukitConfig};
use crate::error::{LukitError, LukitResult};
use crate::plugin::manifest::validate_plugin_id;

use super::{require_main_window, AppState};

/// 检查快捷键是否与主唤起键或其他插件冲突（忽略大小写）
pub fn check_shortcut_conflict(
    cfg: &LukitConfig,
    target_plugin_id: Option<&str>,
    canonical: &str,
) -> LukitResult<()> {
    let target_lower = canonical.to_ascii_lowercase();
    if target_plugin_id.is_some() && cfg.shortcut.to_ascii_lowercase() == target_lower {
        return Err(LukitError::InvalidHotkey(format!(
            "快捷键 {canonical} 已被主搜索框占用，请更换其他组合键"
        )));
    }
    for (pid, bound) in &cfg.plugin_shortcuts {
        if target_plugin_id == Some(pid.as_str()) {
            continue;
        }
        if bound.to_ascii_lowercase() == target_lower {
            return Err(LukitError::InvalidHotkey(format!(
                "快捷键 {canonical} 已被插件「{pid}」占用，请更换其他组合键"
            )));
        }
    }
    Ok(())
}

/// 统一重新注册主唤起快捷键与全部已启用插件的专属快捷键（已禁用插件自动释放系统热键，避免占用其他应用）
#[cfg(desktop)]
pub fn reregister_all_shortcuts(app: &AppHandle, cfg: &LukitConfig) -> LukitResult<()> {
    use std::collections::HashSet;
    use tauri::Manager;
    use tauri_plugin_global_shortcut::{Code, GlobalShortcutExt, Modifiers, Shortcut};

    let _ = app.global_shortcut().unregister_all();

    let main_sc = crate::hotkey::parse_hotkey(&cfg.shortcut)
        .map(|(s, _)| s)
        .unwrap_or_else(|_| Shortcut::new(Some(Modifiers::ALT), Code::Space));

    if let Err(err) = app.global_shortcut().register(main_sc) {
        return Err(LukitError::InvalidHotkey(format!(
            "注册主快捷键 {} 失败（可能已被其他程序占用）: {err}",
            cfg.shortcut
        )));
    }

    let enabled_set: Option<HashSet<String>> = app
        .try_state::<AppState>()
        .and_then(|state| crate::config::load_enabled_plugins(&state.paths).ok())
        .map(|list| list.into_iter().collect());

    for (target_key, raw_key) in &cfg.plugin_shortcuts {
        let (owner_plugin_id, _) = crate::plugin::manifest::parse_shortcut_target(target_key);
        if let Some(ref enabled) = enabled_set {
            if !enabled.contains(owner_plugin_id) {
                continue;
            }
        }
        if let Ok((sc, _)) = crate::hotkey::parse_hotkey(raw_key) {
            if let Err(err) = app.global_shortcut().register(sc) {
                eprintln!(
                    "[lukit] failed to register plugin shortcut {raw_key} for {target_key}: {err}"
                );
            }
        }
    }
    Ok(())
}

#[tauri::command]
pub fn start_hotkey_recording(
    window: tauri::WebviewWindow,
    app: AppHandle,
    state: State<'_, AppState>,
) -> LukitResult<()> {
    require_main_window(&window, "start_hotkey_recording")?;
    use std::sync::atomic::Ordering;

    let my_gen = state.hotkey_recording_gen.fetch_add(1, Ordering::SeqCst) + 1;
    state.hotkey_shortcuts_paused.store(true, Ordering::SeqCst);

    #[cfg(desktop)]
    {
        use tauri_plugin_global_shortcut::GlobalShortcutExt;
        let _ = app.global_shortcut().unregister_all();
    }

    #[cfg(target_os = "windows")]
    {
        crate::hotkey::spawn_windows_hotkey_recorder(
            app.clone(),
            state.hotkey_recording_gen.clone(),
            my_gen,
        );
    }

    #[cfg(not(target_os = "windows"))]
    let _ = (&app, my_gen);

    Ok(())
}

#[tauri::command]
pub fn stop_hotkey_recording(
    window: tauri::WebviewWindow,
    app: AppHandle,
    state: State<'_, AppState>,
) -> LukitResult<()> {
    require_main_window(&window, "stop_hotkey_recording")?;
    use std::sync::atomic::Ordering;

    state.hotkey_recording_gen.fetch_add(1, Ordering::SeqCst);
    let was_paused = state.hotkey_shortcuts_paused.swap(false, Ordering::SeqCst);

    #[cfg(desktop)]
    if was_paused {
        if let Ok(cfg) = state.config.lock() {
            let _ = reregister_all_shortcuts(&app, &cfg);
        }
    }

    #[cfg(not(desktop))]
    let _ = (&app, was_paused);

    Ok(())
}

#[tauri::command]
pub fn update_hotkey(
    hotkey: String,
    window: tauri::WebviewWindow,
    app: AppHandle,
    state: State<'_, AppState>,
) -> LukitResult<LukitConfig> {
    require_main_window(&window, "update_hotkey")?;
    use std::sync::atomic::Ordering;
    state.hotkey_recording_gen.fetch_add(1, Ordering::SeqCst);
    let was_paused = state.hotkey_shortcuts_paused.swap(false, Ordering::SeqCst);

    #[cfg(desktop)]
    {
        let (_new_shortcut, canonical) = match crate::hotkey::parse_hotkey(&hotkey) {
            Ok(v) => v,
            Err(err) => {
                if was_paused {
                    if let Ok(cfg) = state.config.lock() {
                        let _ = reregister_all_shortcuts(&app, &cfg);
                    }
                }
                return Err(err);
            }
        };
        let prev_cfg = {
            let cfg = state.config.lock().map_err(|_| LukitError::StateLock)?;
            if let Err(err) = check_shortcut_conflict(&cfg, None, &canonical) {
                if was_paused {
                    let _ = reregister_all_shortcuts(&app, &cfg);
                }
                return Err(err);
            }
            cfg.clone()
        };

        let mut next_cfg = prev_cfg.clone();
        next_cfg.shortcut = canonical;

        if let Err(err) = reregister_all_shortcuts(&app, &next_cfg) {
            let _ = reregister_all_shortcuts(&app, &prev_cfg);
            return Err(err);
        }

        let updated = {
            let mut cfg = state.config.lock().map_err(|_| LukitError::StateLock)?;
            cfg.shortcut = next_cfg.shortcut;
            save_config(&state.paths, &cfg)?;
            cfg.clone()
        };
        let _ = crate::plugin::plugin_tray::rebuild_lukit_tray_menu(&app);
        Ok(updated)
    }

    #[cfg(not(desktop))]
    {
        let _ = (hotkey, app, state);
        Err(LukitError::InvalidHotkey("当前平台不支持全局快捷键".to_string()))
    }
}

/// 供前端设置页与插件网关复用的快捷键绑定/解绑核心函数（支持 @window / @main 打开目标）
pub fn bind_plugin_shortcut_internal(
    app: &AppHandle,
    state: &AppState,
    plugin_id: &str,
    feature_code: Option<&str>,
    open_mode: Option<&str>,
    hotkey: Option<&str>,
) -> LukitResult<(LukitConfig, String)> {
    validate_plugin_id(plugin_id)?;
    let clean_feature = feature_code.map(str::trim).filter(|s| !s.is_empty());
    if let Some(fc) = clean_feature {
        validate_plugin_id(fc)?;
    }
    // 严格校验目标页面是否在已启用插件 manifest.pages 中声明且允许绑定快捷键（解绑时不阻拦，允许清理历史键）
    let is_binding = hotkey.map(str::trim).filter(|s| !s.is_empty()).is_some();
    let mut resolved_page_id: Option<String> = clean_feature.map(str::to_string);
    let mut is_default_page = clean_feature.is_none();
    let manifest_opt = if is_binding {
        Some(crate::plugin::cache::get_enabled_manifest_cached(
            &state.paths,
            plugin_id,
        )?)
    } else {
        crate::plugin::cache::get_enabled_manifest_cached(&state.paths, plugin_id).ok()
    };
    if let Some(manifest) = manifest_opt {
        let pages = crate::plugin::manifest::resolve_declared_pages(&manifest);
        let matched = match clean_feature {
            Some(pid) => pages.iter().find(|p| p.id == pid),
            None => pages.iter().find(|p| p.default).or_else(|| pages.first()),
        };
        if is_binding {
            let page = matched.ok_or_else(|| {
                LukitError::InvalidPluginAction(format!(
                    "页面「{}」未在插件 manifest.json 的 pages 中声明或权限不足，无法绑定快捷键",
                    clean_feature.unwrap_or("main")
                ))
            })?;
            if !page.shortcut.as_ref().map(|s| s.allow).unwrap_or(true) {
                return Err(LukitError::InvalidPluginAction(format!(
                    "页面「{}」已禁用快捷键绑定",
                    page.title
                )));
            }
            resolved_page_id = Some(page.id.clone());
            is_default_page = page.default;
        } else if let Some(page) = matched {
            resolved_page_id = Some(page.id.clone());
            is_default_page = page.default;
        }
    }
    let target_key = if hotkey.map(str::trim).filter(|s| !s.is_empty()).is_some() {
        crate::plugin::manifest::format_shortcut_target(plugin_id, resolved_page_id.as_deref())
    } else {
        crate::plugin::manifest::format_shortcut_target_with_mode(plugin_id, clean_feature, open_mode)
    };
    let mut legacy_keys = Vec::new();
    let plain_key = crate::plugin::manifest::format_shortcut_target(plugin_id, resolved_page_id.as_deref());
    let win_key = crate::plugin::manifest::format_shortcut_target_with_mode(
        plugin_id,
        resolved_page_id.as_deref(),
        Some("window"),
    );
    let main_key = crate::plugin::manifest::format_shortcut_target_with_mode(
        plugin_id,
        resolved_page_id.as_deref(),
        Some("main"),
    );
    for k in [plain_key, win_key, main_key] {
        if k != target_key && !legacy_keys.contains(&k) {
            legacy_keys.push(k);
        }
    }
    if is_default_page {
        for k in [
            plugin_id.to_string(),
            crate::plugin::manifest::format_shortcut_target_with_mode(plugin_id, None, Some("main")),
            crate::plugin::manifest::format_shortcut_target_with_mode(plugin_id, None, Some("window")),
        ] {
            if k != target_key && !legacy_keys.contains(&k) {
                legacy_keys.push(k);
            }
        }
    }

    #[cfg(desktop)]
    {
        use tauri_plugin_global_shortcut::GlobalShortcutExt;

        let normalized = match hotkey.map(str::trim).filter(|s| !s.is_empty()) {
            Some(raw) => Some(crate::hotkey::parse_hotkey(raw)?),
            None => None,
        };

        let prev_cfg = {
            let cfg = state.config.lock().map_err(|_| LukitError::StateLock)?;
            if let Some((_, ref canonical)) = normalized {
                let mut check_cfg = cfg.clone();
                for lk in &legacy_keys {
                    check_cfg.plugin_shortcuts.remove(lk);
                }
                check_shortcut_conflict(&check_cfg, Some(&target_key), canonical)?;
            }
            cfg.clone()
        };

        let mut next_cfg = prev_cfg.clone();
        for lk in &legacy_keys {
            next_cfg.plugin_shortcuts.remove(lk);
        }
        if let Some((sc, canonical)) = normalized {
            next_cfg
                .plugin_shortcuts
                .insert(target_key.clone(), canonical.clone());
            // 先试注册目标快捷键确保未被外部应用占用
            let _ = app.global_shortcut().unregister_all();
            if let Err(err) = app.global_shortcut().register(sc) {
                let _ = reregister_all_shortcuts(app, &prev_cfg);
                return Err(LukitError::InvalidHotkey(format!(
                    "注册插件快捷键 {canonical} 失败（可能已被其他程序占用）: {err}"
                )));
            }
            let _ = reregister_all_shortcuts(app, &next_cfg);
        } else {
            next_cfg.plugin_shortcuts.remove(&target_key);
            let _ = reregister_all_shortcuts(app, &next_cfg);
        }

        let updated = {
            let mut cfg = state.config.lock().map_err(|_| LukitError::StateLock)?;
            cfg.plugin_shortcuts = next_cfg.plugin_shortcuts;
            save_config(&state.paths, &cfg)?;
            cfg.clone()
        };
        crate::window::emit_to_main(app, "lukit:config-updated", &updated);
        Ok((updated, target_key))
    }

    #[cfg(not(desktop))]
    {
        let _ = (target_key, hotkey, app, state);
        Err(LukitError::InvalidHotkey("当前平台不支持全局快捷键".to_string()))
    }
}

#[tauri::command]
pub fn set_plugin_shortcut(
    plugin_id: String,
    feature_code: Option<String>,
    open_mode: Option<String>,
    hotkey: Option<String>,
    window: tauri::WebviewWindow,
    app: AppHandle,
    state: State<'_, AppState>,
) -> LukitResult<LukitConfig> {
    require_main_window(&window, "set_plugin_shortcut")?;
    use std::sync::atomic::Ordering;
    state.hotkey_recording_gen.fetch_add(1, Ordering::SeqCst);
    let was_paused = state.hotkey_shortcuts_paused.swap(false, Ordering::SeqCst);
    match bind_plugin_shortcut_internal(
        &app,
        &state,
        &plugin_id,
        feature_code.as_deref(),
        open_mode.as_deref(),
        hotkey.as_deref(),
    ) {
        Ok((updated, _)) => Ok(updated),
        Err(err) => {
            #[cfg(desktop)]
            if was_paused {
                if let Ok(cfg) = state.config.lock() {
                    let _ = reregister_all_shortcuts(&app, &cfg);
                }
            }
            #[cfg(not(desktop))]
            let _ = was_paused;
            Err(err)
        }
    }
}
