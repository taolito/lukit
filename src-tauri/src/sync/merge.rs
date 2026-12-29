use std::collections::{BTreeMap, BTreeSet, HashSet};

use serde_json::Value;

use crate::config::{OcrConfig, SearchConfig, WindowConfig};

use super::types::{SyncBundle, SyncableAppConfig};

fn merge_scalar<T: PartialEq + Clone>(
    base: Option<&T>,
    local: &T,
    remote: &T,
    prefer_remote: bool,
    merged_fields: &mut usize,
) -> T {
    if local == remote {
        return local.clone();
    }
    if let Some(b) = base {
        if local == b {
            *merged_fields += 1;
            return remote.clone();
        }
        if remote == b {
            *merged_fields += 1;
            return local.clone();
        }
    }
    *merged_fields += 1;
    if prefer_remote {
        remote.clone()
    } else {
        local.clone()
    }
}

fn merge_string_map(
    base: Option<&BTreeMap<String, String>>,
    local: &BTreeMap<String, String>,
    remote: &BTreeMap<String, String>,
    prefer_remote: bool,
    merged_fields: &mut usize,
) -> BTreeMap<String, String> {
    let mut keys: BTreeSet<&String> = BTreeSet::new();
    if let Some(b) = base {
        keys.extend(b.keys());
    }
    keys.extend(local.keys());
    keys.extend(remote.keys());

    let mut out = BTreeMap::new();
    for k in keys {
        let b_val = base.and_then(|b| b.get(k));
        let l_val = local.get(k);
        let r_val = remote.get(k);

        let chosen = if l_val == r_val {
            l_val
        } else if base.is_some() && l_val == b_val {
            *merged_fields += 1;
            r_val
        } else if base.is_some() && r_val == b_val {
            *merged_fields += 1;
            l_val
        } else if base.is_none() {
            // 首次合并（无基准）：保留两边独有项，冲突键以 prefer_remote 为准
            *merged_fields += 1;
            match (l_val, r_val) {
                (Some(_), None) => l_val,
                (None, Some(_)) => r_val,
                _ => {
                    if prefer_remote {
                        r_val
                    } else {
                        l_val
                    }
                }
            }
        } else {
            *merged_fields += 1;
            if prefer_remote {
                r_val
            } else {
                l_val
            }
        };

        if let Some(v) = chosen {
            out.insert(k.clone(), v.clone());
        }
    }
    out
}

fn merge_json_value(
    base: Option<&Value>,
    local: Option<&Value>,
    remote: Option<&Value>,
    prefer_remote: bool,
    merged_fields: &mut usize,
) -> Option<Value> {
    if local == remote {
        return local.cloned();
    }
    if base.is_some() && local == base {
        *merged_fields += 1;
        return remote.cloned();
    }
    if base.is_some() && remote == base {
        *merged_fields += 1;
        return local.cloned();
    }

    // 两边都是 JSON 对象时，递归执行键级三方合并
    if let (Some(Value::Object(l_obj)), Some(Value::Object(r_obj))) = (local, remote) {
        let b_obj = base.and_then(|v| v.as_object());
        let mut keys: BTreeSet<&String> = BTreeSet::new();
        if let Some(b) = b_obj {
            keys.extend(b.keys());
        }
        keys.extend(l_obj.keys());
        keys.extend(r_obj.keys());

        let mut merged_obj = serde_json::Map::new();
        for k in keys {
            let b_child = b_obj.and_then(|b| b.get(k));
            let l_child = l_obj.get(k);
            let r_child = r_obj.get(k);
            if let Some(v) = merge_json_value(
                b_child,
                l_child,
                r_child,
                prefer_remote,
                merged_fields,
            ) {
                merged_obj.insert(k.clone(), v);
            }
        }
        return Some(Value::Object(merged_obj));
    }

    // 首次无基准合并时保留单边新增的插件数据，不丢失
    if base.is_none() {
        *merged_fields += 1;
        return match (local, remote) {
            (Some(v), None) => Some(v.clone()),
            (None, Some(v)) => Some(v.clone()),
            _ => {
                if prefer_remote {
                    remote.cloned()
                } else {
                    local.cloned()
                }
            }
        };
    }

    *merged_fields += 1;
    if prefer_remote {
        remote.cloned()
    } else {
        local.cloned()
    }
}

fn merge_enabled_plugins(
    base: Option<&[String]>,
    local: &[String],
    remote: &[String],
    merged_fields: &mut usize,
) -> Vec<String> {
    if local == remote {
        return local.to_vec();
    }
    *merged_fields += 1;

    if let Some(b) = base {
        let b_set: HashSet<&str> = b.iter().map(String::as_str).collect();
        let l_set: HashSet<&str> = local.iter().map(String::as_str).collect();
        let r_set: HashSet<&str> = remote.iter().map(String::as_str).collect();

        let mut out = Vec::new();
        let mut seen = HashSet::new();

        // 保留本地已有且未被云端删除的插件
        for id in local {
            let removed_remotely = b_set.contains(id.as_str()) && !r_set.contains(id.as_str());
            if !removed_remotely && seen.insert(id.clone()) {
                out.push(id.clone());
            }
        }
        // 加入云端新增的插件（本地未主动删除）
        for id in remote {
            let removed_locally = b_set.contains(id.as_str()) && !l_set.contains(id.as_str());
            if !removed_locally && seen.insert(id.clone()) {
                out.push(id.clone());
            }
        }
        out
    } else {
        // 无基准时做有序并集（云端优先，追加本地独有）
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        for id in remote.iter().chain(local.iter()) {
            if seen.insert(id.clone()) {
                out.push(id.clone());
            }
        }
        out
    }
}

fn merge_recent_ids(
    base: Option<&[String]>,
    local: &[String],
    remote: &[String],
    max_items: usize,
    prefer_remote: bool,
    merged_fields: &mut usize,
) -> Vec<String> {
    if local == remote {
        return local.to_vec();
    }
    if let Some(b) = base {
        if local == b {
            *merged_fields += 1;
            return remote.to_vec();
        }
        if remote == b {
            *merged_fields += 1;
            return local.to_vec();
        }
    }
    *merged_fields += 1;
    let cap = max_items.max(1);
    let mut out = Vec::with_capacity(cap);
    let mut seen = HashSet::new();
    let (first, second) = if prefer_remote {
        (remote, local)
    } else {
        (local, remote)
    };
    for id in first.iter().chain(second.iter()) {
        if seen.insert(id.clone()) {
            out.push(id.clone());
            if out.len() >= cap {
                break;
            }
        }
    }
    out
}

/// 字段级三方合并：以本地基准快照（若存在）为共同祖先，逐字段合并本地与云端变更
pub fn merge_sync_bundles(
    base: Option<&SyncBundle>,
    local: &SyncBundle,
    remote: &SyncBundle,
    synced_at: u64,
) -> (SyncBundle, usize) {
    let mut merged_fields = 0usize;
    // 无基准快照（新设备首次接入）时，冲突标量字段默认以云端为准；有基准时按最新修改时间裁决双边同时修改的冲突字段
    let prefer_remote = if base.is_none() {
        true
    } else {
        remote.updated_at >= local.updated_at
    };

    let bc = base.map(|b| &b.config);
    let lc = &local.config;
    let rc = &remote.config;

    let max_recent_items = merge_scalar(
        bc.map(|c| &c.max_recent_items),
        &lc.max_recent_items,
        &rc.max_recent_items,
        prefer_remote,
        &mut merged_fields,
    );

    let merged_config = SyncableAppConfig {
        shortcut: merge_scalar(
            bc.map(|c| &c.shortcut),
            &lc.shortcut,
            &rc.shortcut,
            prefer_remote,
            &mut merged_fields,
        ),
        theme: merge_scalar(
            bc.map(|c| &c.theme),
            &lc.theme,
            &rc.theme,
            prefer_remote,
            &mut merged_fields,
        ),
        material: merge_scalar(
            bc.map(|c| &c.material),
            &lc.material,
            &rc.material,
            prefer_remote,
            &mut merged_fields,
        ),
        max_recent_items,
        recent_ids: merge_recent_ids(
            bc.map(|c| c.recent_ids.as_slice()),
            &lc.recent_ids,
            &rc.recent_ids,
            max_recent_items,
            prefer_remote,
            &mut merged_fields,
        ),
        search: SearchConfig {
            pinyin: merge_scalar(
                bc.map(|c| &c.search.pinyin),
                &lc.search.pinyin,
                &rc.search.pinyin,
                prefer_remote,
                &mut merged_fields,
            ),
            frecency: merge_scalar(
                bc.map(|c| &c.search.frecency),
                &lc.search.frecency,
                &rc.search.frecency,
                prefer_remote,
                &mut merged_fields,
            ),
            apps_first: merge_scalar(
                bc.map(|c| &c.search.apps_first),
                &lc.search.apps_first,
                &rc.search.apps_first,
                prefer_remote,
                &mut merged_fields,
            ),
            regex_match: merge_scalar(
                bc.map(|c| &c.search.regex_match),
                &lc.search.regex_match,
                &rc.search.regex_match,
                prefer_remote,
                &mut merged_fields,
            ),
            clipboard_auto_fill_seconds: merge_scalar(
                bc.map(|c| &c.search.clipboard_auto_fill_seconds),
                &lc.search.clipboard_auto_fill_seconds,
                &rc.search.clipboard_auto_fill_seconds,
                prefer_remote,
                &mut merged_fields,
            ),
        },
        color_scheme: merge_scalar(
            bc.map(|c| &c.color_scheme),
            &lc.color_scheme,
            &rc.color_scheme,
            prefer_remote,
            &mut merged_fields,
        ),
        window: WindowConfig {
            width: merge_scalar(
                bc.map(|c| &c.window.width),
                &lc.window.width,
                &rc.window.width,
                prefer_remote,
                &mut merged_fields,
            ),
            height: merge_scalar(
                bc.map(|c| &c.window.height),
                &lc.window.height,
                &rc.window.height,
                prefer_remote,
                &mut merged_fields,
            ),
            hide_on_blur: merge_scalar(
                bc.map(|c| &c.window.hide_on_blur),
                &lc.window.hide_on_blur,
                &rc.window.hide_on_blur,
                prefer_remote,
                &mut merged_fields,
            ),
            view_retention_seconds: merge_scalar(
                bc.map(|c| &c.window.view_retention_seconds),
                &lc.window.view_retention_seconds,
                &rc.window.view_retention_seconds,
                prefer_remote,
                &mut merged_fields,
            ),
        },
        plugin_shortcuts: merge_string_map(
            bc.map(|c| &c.plugin_shortcuts),
            &lc.plugin_shortcuts,
            &rc.plugin_shortcuts,
            prefer_remote,
            &mut merged_fields,
        ),
        custom_regex_rules: merge_scalar(
            bc.map(|c| &c.custom_regex_rules),
            &lc.custom_regex_rules,
            &rc.custom_regex_rules,
            prefer_remote,
            &mut merged_fields,
        ),
        ocr: OcrConfig {
            provider: merge_scalar(
                bc.map(|c| &c.ocr.provider),
                &lc.ocr.provider,
                &rc.ocr.provider,
                prefer_remote,
                &mut merged_fields,
            ),
            model_id: merge_scalar(
                bc.map(|c| &c.ocr.model_id),
                &lc.ocr.model_id,
                &rc.ocr.model_id,
                prefer_remote,
                &mut merged_fields,
            ),
            idle_timeout_seconds: merge_scalar(
                bc.map(|c| &c.ocr.idle_timeout_seconds),
                &lc.ocr.idle_timeout_seconds,
                &rc.ocr.idle_timeout_seconds,
                prefer_remote,
                &mut merged_fields,
            ),
            skip_cls: merge_scalar(
                bc.map(|c| &c.ocr.skip_cls),
                &lc.ocr.skip_cls,
                &rc.ocr.skip_cls,
                prefer_remote,
                &mut merged_fields,
            ),
        },
        auto_install_plugin_runtimes: merge_scalar(
            bc.map(|c| &c.auto_install_plugin_runtimes),
            &lc.auto_install_plugin_runtimes,
            &rc.auto_install_plugin_runtimes,
            prefer_remote,
            &mut merged_fields,
        ),
    };

    let enabled_plugins = merge_enabled_plugins(
        base.map(|b| b.enabled_plugins.as_slice()),
        &local.enabled_plugins,
        &remote.enabled_plugins,
        &mut merged_fields,
    );

    let mut plugin_ids: BTreeSet<&String> = BTreeSet::new();
    if let Some(b) = base {
        plugin_ids.extend(b.plugin_sync_data.keys());
    }
    plugin_ids.extend(local.plugin_sync_data.keys());
    plugin_ids.extend(remote.plugin_sync_data.keys());

    let mut plugin_sync_data = BTreeMap::new();
    for pid in plugin_ids {
        let b_val = base.and_then(|b| b.plugin_sync_data.get(pid));
        let l_val = local.plugin_sync_data.get(pid);
        let r_val = remote.plugin_sync_data.get(pid);
        if let Some(v) = merge_json_value(b_val, l_val, r_val, prefer_remote, &mut merged_fields) {
            plugin_sync_data.insert(pid.clone(), v);
        }
    }

    (
        SyncBundle {
            version: 2,
            updated_at: synced_at,
            config: merged_config,
            enabled_plugins,
            plugin_sync_data,
        },
        merged_fields,
    )
}
