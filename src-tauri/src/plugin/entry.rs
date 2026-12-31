//! 插件功能统一直达入口：搜索回车、全局快捷键、`lukit://` 深度链接共用同一套
//! `entryMode`（headless / window / windowPageId / windowMode）解析，避免多入口语义漂移。

use serde_json::Value;
use tauri::AppHandle;

use crate::error::{LukitError, LukitResult};
use crate::paths::LukitPaths;
use crate::window;

/// 直达入口执行结果；返回 `None` 表示应走默认的主窗内嵌 iframe 会话
pub enum DirectLaunch {
    /// 0-WebView 无头动作已执行完毕
    Headless { message: String },
    /// 已拉起独立窗口
    Window { message: String, should_hide: bool },
}

/// 尝试按功能声明直达执行（无头 Sidecar RPC 或独立窗口），不满足条件时返回 `Ok(None)`
pub async fn try_launch_direct_entry(
    app: &AppHandle,
    paths: &LukitPaths,
    plugin_id: &str,
    feature_code: &str,
    input: Option<String>,
    attachment: Option<Value>,
    extra_params: Option<Value>,
) -> LukitResult<Option<DirectLaunch>> {
    let Ok(manifest) = crate::plugin::cache::get_enabled_manifest_cached(paths, plugin_id) else {
        return Ok(None);
    };
    let matched_feature = manifest.features.iter().find(|f| f.code == feature_code);

    // 0) 0-WebView 无头动作直执行（entryMode="headless" + headlessAction）：跳过 iframe，执行 Sidecar RPC 并立即隐藏
    let effective_entry_mode = matched_feature
        .and_then(|f| f.entry_mode.as_deref())
        .or(manifest.entry_mode.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty());

    if let Some(feat) = matched_feature {
        let wants_headless = effective_entry_mode
            .map(|m| m.eq_ignore_ascii_case("headless"))
            .unwrap_or(false)
            || feat.headless_action.is_some();
        if wants_headless {
            if let (Some(action), Some(sc_spec)) =
                (feat.headless_action.as_ref(), manifest.sidecar.as_ref())
            {
                if manifest.permissions.iter().any(|p| p == "sidecar.exec") {
                    if let Some(resolved_entry) = sc_spec.resolve_entry() {
                        let bin_dir = paths.plugin_bin_dir(plugin_id);
                        let entry_owned = resolved_entry.to_string();
                        let method_owned = action.sidecar_method.clone();
                        let mut params_map = match action.params.clone() {
                            Value::Object(m) => m,
                            _ => serde_json::Map::new(),
                        };
                        params_map
                            .entry("featureCode".to_string())
                            .or_insert_with(|| Value::String(feature_code.to_string()));
                        if let Some(q_text) = input.as_ref().filter(|s| !s.is_empty()) {
                            params_map.insert("input".to_string(), Value::String(q_text.clone()));
                        }
                        if let Some(att) = attachment.as_ref().filter(|a| !a.is_null()) {
                            params_map.insert("attachment".to_string(), att.clone());
                        }
                        if let Some(extra) = extra_params {
                            if let Value::Object(extra_map) = extra {
                                for (k, v) in extra_map {
                                    params_map.insert(k, v);
                                }
                            } else if !extra.is_null() {
                                params_map.insert("params".to_string(), extra);
                            }
                        }
                        let params_owned = Value::Object(params_map);
                        let timeout_ms = sc_spec.timeout_ms.unwrap_or(15_000).clamp(1_000, 60_000);
                        let copy_field = action.copy_field.clone();
                        let _ = window::hide_launcher_and_exit_plugin(app);
                        let paths_owned = paths.clone();
                        let pid_owned = plugin_id.to_string();
                        tauri::async_runtime::spawn_blocking(move || -> LukitResult<()> {
                            let result = crate::plugin::gateway::invoke_oneshot_sidecar_rpc(
                                &paths_owned,
                                &pid_owned,
                                &bin_dir,
                                &entry_owned,
                                &method_owned,
                                params_owned,
                                timeout_ms,
                            )?;
                            if let Some(field) =
                                copy_field.as_deref().map(str::trim).filter(|s| !s.is_empty())
                            {
                                let text_opt = if field == "." {
                                    result
                                        .as_str()
                                        .map(str::to_string)
                                        .or_else(|| Some(result.to_string()))
                                } else {
                                    result.get(field).map(|v| {
                                        v.as_str()
                                            .map(str::to_string)
                                            .unwrap_or_else(|| v.to_string())
                                    })
                                };
                                if let Some(text) = text_opt {
                                    if let Ok(mut cb) = arboard::Clipboard::new() {
                                        let _ = cb.set_text(text);
                                    }
                                }
                            }
                            Ok(())
                        })
                        .await
                        .map_err(|e| {
                            LukitError::InvalidPluginAction(format!("无头插件执行线程异常：{e}"))
                        })??;
                        return Ok(Some(DirectLaunch::Headless {
                            message: format!("已执行 {}", manifest.name),
                        }));
                    }
                }
            }
        }
    }

    // 1) 优先解析功能级或顶层 windowPageId / entryMode="window" 指向的声明式窗口页
    let explicit_page_id = matched_feature
        .and_then(|f| f.window_page_id.as_deref())
        .or(manifest.window_page_id.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let wants_window = explicit_page_id.is_some()
        || effective_entry_mode
            .map(|m| m.eq_ignore_ascii_case("window"))
            .unwrap_or(false);
    let declared_window_target = if wants_window {
        let page = if let Some(pid) = explicit_page_id {
            crate::plugin::manifest::find_declared_window_page(&manifest, pid).ok()
        } else {
            crate::plugin::manifest::resolve_declared_pages(&manifest)
                .into_iter()
                .find(|p| p.kind == "window" && p.window_mode.is_some())
        };
        page.and_then(|p| {
            let mut spec = p.window_mode?;
            if spec.entry.as_deref().map(str::trim).unwrap_or("").is_empty() {
                spec.entry = p.entry;
            }
            Some((Some(p.id), spec))
        })
    } else {
        None
    };

    // 2) 回退到功能级或插件级 windowMode
    let direct_window_target = declared_window_target.or_else(|| {
        let spec = matched_feature
            .and_then(|f| f.window_mode.as_ref())
            .or(manifest.window_mode.as_ref())?;
        if !crate::commands::manifest_allows_standalone_window(&manifest, &spec.mode) {
            return None;
        }
        let fc_opt = (feature_code != "default").then(|| feature_code.to_string());
        Some((fc_opt, spec.clone()))
    });

    let Some((fc_owned, base_spec)) = direct_window_target else {
        return Ok(None);
    };
    let spec_owned = resolve_overridden_window_spec(app, plugin_id, fc_owned.as_deref(), base_spec);
    let mut merged_map = match extra_params {
        Some(Value::Object(m)) => m,
        Some(other) if !other.is_null() => {
            let mut m = serde_json::Map::new();
            m.insert("params".to_string(), other);
            m
        }
        _ => serde_json::Map::new(),
    };
    if let Some(q_text) = input.as_ref().filter(|s| !s.is_empty()) {
        merged_map
            .entry("input".to_string())
            .or_insert_with(|| Value::String(q_text.clone()));
    }
    if let Some(att) = attachment.as_ref().filter(|a| !a.is_null()) {
        merged_map
            .entry("attachment".to_string())
            .or_insert_with(|| att.clone());
    }
    let window_params = if merged_map.is_empty() {
        None
    } else {
        Some(Value::Object(merged_map))
    };

    let should_hide = spec_owned.hide_main_window.unwrap_or(true);
    if should_hide {
        let _ = window::hide_launcher_and_exit_plugin(app);
    }
    let app_clone = app.clone();
    let manifest_owned = manifest.clone();
    tauri::async_runtime::spawn(async move {
        if let Err(err) = window::toggle_plugin_window_for_manifest_with_params(
            &app_clone,
            &manifest_owned,
            fc_owned.as_deref(),
            &spec_owned,
            window_params,
        ) {
            eprintln!(
                "[lukit] failed to open standalone plugin window {}: {err}",
                manifest_owned.id
            );
        }
    });
    Ok(Some(DirectLaunch::Window {
        message: format!("已启动独立窗口插件 {}", manifest.name),
        should_hide,
    }))
}

/// 非搜索入口（快捷键 / 深度链接）的统一打开：优先直达执行，否则在主窗内嵌打开指定路由
pub fn spawn_open_plugin_feature(
    app: &AppHandle,
    paths: &LukitPaths,
    plugin_id: String,
    feature_code: String,
    route: Option<String>,
    params: Option<Value>,
) {
    let app_owned = app.clone();
    let paths_owned = paths.clone();
    tauri::async_runtime::spawn(async move {
        match try_launch_direct_entry(
            &app_owned,
            &paths_owned,
            &plugin_id,
            &feature_code,
            None,
            None,
            params.clone(),
        )
        .await
        {
            Ok(Some(_)) => {}
            Ok(None) => {
                let app_main = app_owned.clone();
                let _ = app_owned.run_on_main_thread(move || {
                    let _ = window::emit_open_plugin_with_route(
                        &app_main,
                        &plugin_id,
                        &feature_code,
                        route.as_deref(),
                        params,
                    );
                });
            }
            Err(err) => {
                eprintln!("[lukit] plugin entry {plugin_id}:{feature_code} failed: {err}");
                crate::window::emit_to_main(
                    &app_owned,
                    "lukit://launch-error",
                    format!("启动插件 {plugin_id} 失败：{err}"),
                );
            }
        }
    });
}

fn resolve_overridden_window_spec(
    app: &AppHandle,
    plugin_id: &str,
    page_id: Option<&str>,
    base_spec: crate::plugin::manifest::PluginWindowSpec,
) -> crate::plugin::manifest::PluginWindowSpec {
    use tauri::Manager;
    app.try_state::<crate::commands::AppState>()
        .and_then(|state| state.config.lock().ok().map(|c| c.plugin_window_overrides.clone()))
        .and_then(|overrides| {
            let fc_key = crate::config::plugin_window_override_key(plugin_id, page_id);
            overrides
                .get(&fc_key)
                .or_else(|| overrides.get(plugin_id))
                .map(|ov| {
                    let mut merged = window::merge_plugin_window_spec(&base_spec, ov);
                    if base_spec.skip_taskbar != Some(false) {
                        merged.skip_taskbar = Some(true);
                        merged.taskbar_group = None;
                        merged.taskbar_icon = None;
                    } else if merged.skip_taskbar == Some(false) {
                        merged.hide_on_blur = Some(false);
                    }
                    merged
                })
        })
        .unwrap_or(base_spec)
}

/// 全局快捷键命中插件/页面/功能目标时的统一调度入口：
/// 支持 `<plugin_id>`、`<plugin_id>:<page_id_or_feature_code>` 及 `@window`/`@main` 模式后缀，
/// 并确保 headless / window 功能走与搜索回车、深度链接一致的直达逻辑。
pub fn dispatch_plugin_shortcut_trigger(app: &AppHandle, paths: &LukitPaths, target_key: &str) {
    let (plugin_id, target_sub, open_mode_opt) =
        crate::plugin::manifest::parse_shortcut_target_full(target_key);
    let Ok(manifest) = crate::plugin::cache::get_enabled_manifest_cached(paths, plugin_id) else {
        return;
    };

    let declared_pages = crate::plugin::manifest::resolve_declared_pages(&manifest);
    let matched_page = match target_sub {
        Some(sub) => declared_pages.iter().find(|p| p.id == sub).cloned(),
        None => declared_pages
            .iter()
            .find(|p| p.default)
            .or_else(|| declared_pages.first())
            .cloned(),
    };
    let matched_feature = target_sub
        .and_then(|sub| manifest.features.iter().find(|f| f.code == sub))
        .or_else(|| manifest.features.first());
    let effective_feature = matched_feature
        .map(|f| f.code.clone())
        .unwrap_or_else(|| "default".to_string());

    // 1) 明确命中独立窗口页，或通过 @window 指定以窗口打开
    let target_window_page = matched_page
        .as_ref()
        .filter(|p| p.kind == "window" && open_mode_opt != Some("main"))
        .cloned()
        .or_else(|| {
            if open_mode_opt == Some("window") {
                declared_pages
                    .iter()
                    .find(|p| p.kind == "window" && p.window_mode.is_some())
                    .cloned()
            } else {
                None
            }
        });

    if let Some(win_page) = target_window_page {
        if let Some(base_spec) = win_page.window_mode.clone() {
            let spec_owned =
                resolve_overridden_window_spec(app, plugin_id, Some(&win_page.id), base_spec);
            if crate::commands::manifest_allows_standalone_window(&manifest, &spec_owned.mode) {
                let app_clone = app.clone();
                let manifest_owned = manifest.clone();
                let page_id_owned = win_page.id.clone();
                tauri::async_runtime::spawn(async move {
                    let _ = window::toggle_plugin_window_for_manifest(
                        &app_clone,
                        &manifest_owned,
                        Some(&page_id_owned),
                        &spec_owned,
                    );
                });
            }
        }
        return;
    }

    // 2) 未命中任何 page 且未命中任何 feature：放弃执行
    if matched_page.is_none() && target_sub.is_some() && matched_feature.is_none() {
        return;
    }

    let (route_owned, params_val) = if let Some(ref page) = matched_page {
        let mut params_map = match page.params.clone() {
            Some(Value::Object(map)) => map,
            _ => serde_json::Map::new(),
        };
        params_map.insert("pageId".to_string(), Value::String(page.id.clone()));
        (page.route.clone(), Some(Value::Object(params_map)))
    } else {
        (None, None)
    };

    // 3) 显式要求 @main，或显式切到某个带自定义 route 的内嵌子页：直接内嵌打开
    let is_explicit_inline_subpage = matched_page
        .as_ref()
        .map(|p| target_sub.is_some() && p.route.is_some())
        .unwrap_or(false);
    if open_mode_opt == Some("main") || is_explicit_inline_subpage {
        let pid_owned = plugin_id.to_string();
        let app_for_main = app.clone();
        let _ = app.run_on_main_thread(move || {
            let _ = window::emit_open_plugin_with_route(
                &app_for_main,
                &pid_owned,
                &effective_feature,
                route_owned.as_deref(),
                params_val,
            );
        });
        return;
    }

    // 4) 其余场景统一走直达入口（headless / entryMode="window" / windowPageId / 回退内嵌）
    spawn_open_plugin_feature(
        app,
        paths,
        plugin_id.to_string(),
        effective_feature,
        route_owned,
        params_val,
    );
}
