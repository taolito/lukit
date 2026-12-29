mod worker;

use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use serde_json::{json, Value};

use crate::error::{LukitError, LukitResult};
use crate::paths::LukitPaths;
use crate::store::runtimes::{
    find_capability, find_installed_runtime_package, list_installed_runtime_packages,
    InstalledRuntimePackage,
};

pub(crate) use worker::{
    NdjsonProcessPool, NdjsonWorker, RpcFailure, StreamLineControl, WorkerSpawnSpec,
};

const DEFAULT_IDLE_TIMEOUT_SECS: u64 = 90;
const MAX_IDLE_TIMEOUT_SECS: u64 = 600;
const DEFAULT_RPC_TIMEOUT_MS: u64 = 30_000;
const MIN_RPC_TIMEOUT_MS: u64 = 1_000;
const MAX_RPC_TIMEOUT_MS: u64 = 180_000;
const DEFAULT_STREAM_IDLE_TIMEOUT_MS: u64 = 30_000;
const DEFAULT_STREAM_TOTAL_TIMEOUT_MS: u64 = 600_000;
const JSONRPC_SHUTDOWN_LINE: &str =
    r#"{"jsonrpc":"2.0","method":"shutdown","params":{}}"#;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct WorkerKey {
    capability: String,
    runtime_id: String,
    model_id: Option<String>,
}

static RUNTIME_POOL: OnceLock<Arc<NdjsonProcessPool<WorkerKey>>> = OnceLock::new();
static RUNTIME_RPC_SEQ: AtomicU64 = AtomicU64::new(1);

fn pool() -> &'static Arc<NdjsonProcessPool<WorkerKey>> {
    RUNTIME_POOL.get_or_init(|| Arc::new(NdjsonProcessPool::new("lukit-runtime-pool-watchdog")))
}

fn resolve_runtime_and_model(
    paths: &LukitPaths,
    capability: &str,
    preferred_runtime_id: Option<&str>,
    preferred_model_id: Option<&str>,
) -> LukitResult<(InstalledRuntimePackage, Option<InstalledRuntimePackage>)> {
    let norm = capability.trim().to_ascii_lowercase();
    let (rt_cat, model_cat) = if let Some(desc) = find_capability(&norm) {
        (
            desc.runtime_category.to_string(),
            desc.model_category.to_string(),
        )
    } else {
        (format!("{norm}-runtime"), format!("{norm}-model"))
    };

    let runtime_pkg = if let Some(pref) = preferred_runtime_id.map(str::trim).filter(|s| !s.is_empty())
    {
        find_installed_runtime_package(paths, &rt_cat, pref)
    } else {
        list_installed_runtime_packages(paths, Some(&rt_cat))
            .into_iter()
            .find(|p| p.entry_binary_path.as_deref().map(Path::is_file).unwrap_or(false))
    }
    .ok_or_else(|| {
        LukitError::InvalidPluginAction(format!(
            "尚未安装能力「{norm}」对应的本地运行时（分类 {rt_cat}），请先在「设置 -> 运行时与模型」中安装"
        ))
    })?;

    let model_pkg = if let Some(pref) = preferred_model_id.map(str::trim).filter(|s| !s.is_empty()) {
        find_installed_runtime_package(paths, &model_cat, pref)
    } else {
        list_installed_runtime_packages(paths, Some(&model_cat))
            .into_iter()
            .next()
    };

    Ok((runtime_pkg, model_pkg))
}

fn build_runtime_spawn_spec(
    capability: &str,
    runtime_pkg: &InstalledRuntimePackage,
    model_pkg: Option<&InstalledRuntimePackage>,
) -> LukitResult<WorkerSpawnSpec> {
    let bin_path = runtime_pkg.entry_binary_path.as_deref().ok_or_else(|| {
        LukitError::InvalidPluginAction(format!(
            "运行时包 {} 缺少可执行的 entryBinary",
            runtime_pkg.id
        ))
    })?;
    let mut spec = WorkerSpawnSpec::new(
        bin_path.to_path_buf(),
        runtime_pkg.dir.clone(),
        JSONRPC_SHUTDOWN_LINE,
        format!("共享运行时 {capability}"),
    );
    spec.env.push(("LUKIT_RUNTIME_CAPABILITY".into(), capability.to_string()));
    spec.env.push(("LUKIT_RUNTIME_ID".into(), runtime_pkg.id.clone()));
    spec.env.push(("LUKIT_RUNTIME_VERSION".into(), runtime_pkg.version.clone()));
    spec.env.push((
        "LUKIT_RUNTIME_DIR".into(),
        runtime_pkg.dir.to_string_lossy().to_string(),
    ));
    spec.env.push(("LUKIT_RUNTIME_PROTOCOL".into(), "1".into()));
    if let Some(m) = model_pkg {
        spec.env.push(("LUKIT_MODEL_ID".into(), m.id.clone()));
        spec.env.push(("LUKIT_MODEL_VERSION".into(), m.version.clone()));
        spec.env.push(("LUKIT_MODEL_DIR".into(), m.dir.to_string_lossy().to_string()));
    }
    Ok(spec)
}

fn classify_jsonrpc_response(parsed: Value) -> Result<Value, RpcFailure> {
    if let Some(err_val) = parsed.get("error") {
        if !err_val.is_null() {
            return Err(RpcFailure::remote(LukitError::InvalidPluginAction(format!(
                "共享运行时 RPC 错误：{err_val}"
            ))));
        }
    }
    Ok(parsed.get("result").cloned().unwrap_or(parsed))
}

fn validate_runtime_rpc_method(method: &str) -> LukitResult<()> {
    let norm = method.trim().to_ascii_lowercase();
    if norm.is_empty() {
        return Err(LukitError::InvalidPluginAction(
            "共享运行时 RPC method 不能为空".into(),
        ));
    }
    if matches!(norm.as_str(), "shutdown" | "cancel") {
        return Err(LukitError::InvalidPluginAction(format!(
            "禁止插件调用保留的共享运行时控制方法：{method}"
        )));
    }
    Ok(())
}

/// 通用共享本地运行时调用入口：按需懒启动 -> 带硬超时 JSON-Line RPC -> 空闲自动退出（断管自愈重试 1 次）
#[allow(clippy::too_many_arguments)]
pub fn invoke_runtime_capability(
    paths: &LukitPaths,
    capability: &str,
    method: &str,
    params: &Value,
    preferred_runtime_id: Option<&str>,
    preferred_model_id: Option<&str>,
    idle_timeout_secs: Option<u64>,
    rpc_timeout_ms: Option<u64>,
) -> LukitResult<Value> {
    validate_runtime_rpc_method(method)?;
    let norm_cap = capability.trim().to_ascii_lowercase();
    let (runtime_pkg, model_pkg) =
        resolve_runtime_and_model(paths, &norm_cap, preferred_runtime_id, preferred_model_id)?;
    let spec = build_runtime_spawn_spec(&norm_cap, &runtime_pkg, model_pkg.as_ref())?;

    let idle_secs = idle_timeout_secs
        .unwrap_or(DEFAULT_IDLE_TIMEOUT_SECS)
        .min(MAX_IDLE_TIMEOUT_SECS);
    let idle_timeout = Duration::from_secs(idle_secs);
    let rpc_timeout = Duration::from_millis(
        rpc_timeout_ms
            .unwrap_or(DEFAULT_RPC_TIMEOUT_MS)
            .clamp(MIN_RPC_TIMEOUT_MS, MAX_RPC_TIMEOUT_MS),
    );
    let key = WorkerKey {
        capability: norm_cap,
        runtime_id: runtime_pkg.id.clone(),
        model_id: model_pkg.as_ref().map(|m| m.id.clone()),
    };

    pool().call_with_retry(
        key,
        &spec,
        idle_timeout,
        rpc_timeout,
        None::<fn(&mut NdjsonWorker)>,
        |_is_retry| {
            let req_id = RUNTIME_RPC_SEQ.fetch_add(1, Ordering::Relaxed);
            serde_json::to_string(&json!({
                "jsonrpc": "2.0",
                "id": req_id,
                "method": method,
                "params": params,
            }))
            .unwrap_or_default()
        },
        classify_jsonrpc_response,
    )
}

/// 通用共享本地运行时流式调用入口：转发中间 `stream: "chunk" | "progress"` 行直至 `result` 或 `error`
#[allow(clippy::too_many_arguments)]
pub fn invoke_runtime_capability_stream<F>(
    paths: &LukitPaths,
    capability: &str,
    method: &str,
    params: &Value,
    preferred_runtime_id: Option<&str>,
    preferred_model_id: Option<&str>,
    idle_timeout_secs: Option<u64>,
    stream_idle_timeout_ms: Option<u64>,
    total_timeout_ms: Option<u64>,
    cancel_flag: &AtomicBool,
    mut on_stream_event: F,
) -> LukitResult<Value>
where
    F: FnMut(Value),
{
    validate_runtime_rpc_method(method)?;
    let norm_cap = capability.trim().to_ascii_lowercase();
    let (runtime_pkg, model_pkg) =
        resolve_runtime_and_model(paths, &norm_cap, preferred_runtime_id, preferred_model_id)?;
    let spec = build_runtime_spawn_spec(&norm_cap, &runtime_pkg, model_pkg.as_ref())?;

    let idle_secs = idle_timeout_secs
        .unwrap_or(DEFAULT_IDLE_TIMEOUT_SECS)
        .min(MAX_IDLE_TIMEOUT_SECS);
    let idle_timeout = Duration::from_secs(idle_secs);
    let stream_idle = Duration::from_millis(
        stream_idle_timeout_ms
            .unwrap_or(DEFAULT_STREAM_IDLE_TIMEOUT_MS)
            .clamp(1_000, 120_000),
    );
    let total_timeout = Duration::from_millis(
        total_timeout_ms
            .unwrap_or(DEFAULT_STREAM_TOTAL_TIMEOUT_MS)
            .clamp(5_000, 1_800_000),
    );
    let req_id = RUNTIME_RPC_SEQ.fetch_add(1, Ordering::Relaxed);
    let req_line = serde_json::to_string(&json!({
        "jsonrpc": "2.0",
        "id": req_id,
        "method": method,
        "params": params,
        "stream": true,
    }))?;
    let cancel_line = serde_json::to_string(&json!({
        "jsonrpc": "2.0",
        "method": "cancel",
        "params": { "id": req_id },
    }))?;

    let key = WorkerKey {
        capability: norm_cap,
        runtime_id: runtime_pkg.id.clone(),
        model_id: model_pkg.as_ref().map(|m| m.id.clone()),
    };

    pool().call_stream(
        key,
        &spec,
        idle_timeout,
        stream_idle,
        total_timeout,
        cancel_flag,
        &req_line,
        Some(&cancel_line),
        |parsed| {
            if let Some(stream_kind) = parsed.get("stream").and_then(|v| v.as_str()) {
                if stream_kind == "chunk" || stream_kind == "progress" {
                    on_stream_event(parsed);
                    return Ok(StreamLineControl::Continue);
                }
            }
            let result = classify_jsonrpc_response(parsed)?;
            Ok(StreamLineControl::Finished(result))
        },
    )
}

/// 关闭指定能力下的全部共享运行时进程（运行时升级/卸载时自动触发）
pub fn shutdown_runtime_capability(capability: &str) {
    let norm = capability.trim().to_ascii_lowercase();
    pool().shutdown_where(|k| k.capability == norm);
}

/// 宿主退出时优雅关闭所有共享运行时进程
pub fn shutdown_all_runtime_workers() {
    pool().shutdown_all();
}
