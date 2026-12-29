use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::error::{LukitError, LukitResult};
use crate::paths::LukitPaths;
use crate::store::runtimes::{
    find_installed_runtime_package, list_installed_runtime_packages, InstalledRuntimePackage,
    RUNTIME_CATEGORY_OCR_ENGINE, RUNTIME_CATEGORY_OCR_MODEL,
};
use crate::window::DisplayRect;

use super::{validate_rgba_input, OcrLine, OcrProvider, OcrRequest, OcrResult, OcrWord};

pub const DEFAULT_OCR_RUNTIME_ID: &str = "lukit-runtime-ocr";
pub const OCR_SIDECAR_PROTOCOL_VERSION: u32 = 1;

static REQ_SEQ: AtomicU64 = AtomicU64::new(1);
static GLOBAL_SIDECAR_MANAGER: OnceLock<Arc<OcrSidecarManager>> = OnceLock::new();

fn global_manager() -> Arc<OcrSidecarManager> {
    GLOBAL_SIDECAR_MANAGER
        .get_or_init(|| Arc::new(OcrSidecarManager::new()))
        .clone()
}

/// 关闭全局常驻的 OCR Sidecar（应用退出或配置切换时调用）
pub fn shutdown_sidecar() {
    if let Some(mgr) = GLOBAL_SIDECAR_MANAGER.get() {
        mgr.shutdown();
    }
}

/// 检查当前是否有活跃运行的 OCR Sidecar 进程
pub fn is_sidecar_running() -> bool {
    GLOBAL_SIDECAR_MANAGER
        .get()
        .map(|m| m.is_running())
        .unwrap_or(false)
}

/// 返回最近一次活跃 Sidecar 实例上报的实际推理后端（如 "onnxruntime-directml" | "onnxruntime-cpu"）
pub fn last_known_sidecar_backend() -> Option<String> {
    GLOBAL_SIDECAR_MANAGER
        .get()
        .and_then(|m| m.last_known_backend())
}

/// 检查已安装的 OCR 运行时目录是否随包携带 DirectML.dll（用于启动前静态判断加速能力）
pub fn runtime_has_directml_dll(binary_path: &Path) -> bool {
    binary_path
        .parent()
        .map(|dir| dir.join("DirectML.dll").is_file())
        .unwrap_or(false)
}

/// 解析已安装的 OCR Sidecar 运行时与模型目录
#[derive(Debug, Clone)]
pub struct ResolvedOcrSidecarAssets {
    pub runtime_id: String,
    pub runtime_version: String,
    pub binary_path: PathBuf,
    pub model_id: String,
    pub model_version: String,
    pub model_dir: PathBuf,
}

pub fn resolve_installed_sidecar_assets(
    paths: &LukitPaths,
    preferred_model_id: &str,
) -> Option<ResolvedOcrSidecarAssets> {
    let runtime_pkg = resolve_runtime_package(paths)?;
    let binary_path = resolve_runtime_entry_binary(&runtime_pkg)?;
    let model_pkg = resolve_model_package(paths, preferred_model_id)?;

    Some(ResolvedOcrSidecarAssets {
        runtime_id: runtime_pkg.id,
        runtime_version: runtime_pkg.version,
        binary_path,
        model_id: model_pkg.id,
        model_version: model_pkg.version,
        model_dir: model_pkg.dir,
    })
}

fn resolve_runtime_package(paths: &LukitPaths) -> Option<InstalledRuntimePackage> {
    if let Some(pkg) = find_installed_runtime_package(paths, RUNTIME_CATEGORY_OCR_ENGINE, DEFAULT_OCR_RUNTIME_ID) {
        return Some(pkg);
    }
    list_installed_runtime_packages(paths, Some(RUNTIME_CATEGORY_OCR_ENGINE))
        .into_iter()
        .next()
}

fn resolve_model_package(
    paths: &LukitPaths,
    preferred_model_id: &str,
) -> Option<InstalledRuntimePackage> {
    let trimmed = preferred_model_id.trim();
    if !trimmed.is_empty() {
        if let Some(pkg) = find_installed_runtime_package(paths, RUNTIME_CATEGORY_OCR_MODEL, trimmed) {
            return Some(pkg);
        }
    }
    let installed = list_installed_runtime_packages(paths, Some(RUNTIME_CATEGORY_OCR_MODEL));
    installed
        .iter()
        .find(|p| p.meta.get("recommended").and_then(|v| v.as_bool()) == Some(true))
        .cloned()
        .or_else(|| installed.into_iter().next())
}

fn resolve_runtime_entry_binary(pkg: &InstalledRuntimePackage) -> Option<PathBuf> {
    if let Some(p) = pkg.entry_binary_path.as_ref() {
        if p.is_file() {
            return Some(p.clone());
        }
    }
    let install_dir = &pkg.dir;
    // 兜底查找常见默认可执行文件名
    let fallback_names = if cfg!(target_os = "windows") {
        &["lukit-ocr-sidecar.exe", "rapidocr-sidecar.exe"][..]
    } else {
        &["lukit-ocr-sidecar", "rapidocr-sidecar"][..]
    };
    for name in fallback_names {
        let p = install_dir.join(name);
        if p.is_file() {
            return Some(p);
        }
    }
    None
}

/// NDJSON Sidecar 请求结构（Protocol v1）
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct SidecarRequest<'a> {
    id: u64,
    method: &'a str,
    params: serde_json::Value,
}

/// NDJSON Sidecar 响应结构（Protocol v1）
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SidecarResponse {
    #[allow(dead_code)]
    id: u64,
    ok: bool,
    #[serde(default)]
    result: Option<SidecarOcrPayload>,
    #[serde(default)]
    error: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SidecarOcrPayload {
    #[serde(default)]
    text: String,
    #[serde(default)]
    language: Option<String>,
    #[serde(default)]
    text_angle: Option<f64>,
    #[serde(default)]
    width: Option<u32>,
    #[serde(default)]
    height: Option<u32>,
    #[serde(default)]
    confidence: Option<f64>,
    #[serde(default)]
    lines: Vec<SidecarOcrLine>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SidecarOcrLine {
    text: String,
    bounds: DisplayRect,
    #[serde(default)]
    confidence: Option<f64>,
    #[serde(default)]
    words: Vec<OcrWord>,
}

struct RunningSidecar {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    binary_path: PathBuf,
    model_dir: PathBuf,
    last_used: Instant,
    idle_timeout: Duration,
}

impl RunningSidecar {
    fn spawn(binary_path: &Path, model_dir: &Path, idle_timeout: Duration) -> LukitResult<Self> {
        let mut cmd = Command::new(binary_path);
        cmd.arg("--model-dir")
            .arg(model_dir)
            .arg("--protocol-version")
            .arg(OCR_SIDECAR_PROTOCOL_VERSION.to_string())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());

        if let Some(parent) = binary_path.parent() {
            cmd.current_dir(parent);
        }

        #[cfg(target_os = "windows")]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }

        let mut child = cmd.spawn().map_err(|e| {
            LukitError::InvalidPluginAction(format!(
                "启动 OCR Sidecar 进程失败（{}）：{e}",
                binary_path.display()
            ))
        })?;

        let stdin = child.stdin.take().ok_or_else(|| {
            LukitError::InvalidPluginAction("无法获取 OCR Sidecar stdin 管道".into())
        })?;
        let stdout = child.stdout.take().ok_or_else(|| {
            LukitError::InvalidPluginAction("无法获取 OCR Sidecar stdout 管道".into())
        })?;

        Ok(Self {
            child,
            stdin,
            stdout: BufReader::new(stdout),
            binary_path: binary_path.to_path_buf(),
            model_dir: model_dir.to_path_buf(),
            last_used: Instant::now(),
            idle_timeout,
        })
    }

    fn matches(&self, binary_path: &Path, model_dir: &Path) -> bool {
        self.binary_path == binary_path && self.model_dir == model_dir
    }

    fn is_alive(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    fn send_and_recv(&mut self, req: &SidecarRequest<'_>) -> LukitResult<SidecarResponse> {
        let mut line = serde_json::to_string(req)?;
        line.push('\n');
        self.stdin.write_all(line.as_bytes()).map_err(|e| {
            LukitError::InvalidPluginAction(format!("写入 OCR Sidecar 请求失败：{e}"))
        })?;
        self.stdin.flush().map_err(|e| {
            LukitError::InvalidPluginAction(format!("刷新 OCR Sidecar 请求管道失败：{e}"))
        })?;

        let mut resp_line = String::new();
        let read_bytes = self.stdout.read_line(&mut resp_line).map_err(|e| {
            LukitError::InvalidPluginAction(format!("读取 OCR Sidecar 响应失败：{e}"))
        })?;
        if read_bytes == 0 {
            return Err(LukitError::InvalidPluginAction(
                "OCR Sidecar 进程意外提前退出（stdout EOF）".into(),
            ));
        }

        let resp: SidecarResponse = serde_json::from_str(resp_line.trim()).map_err(|e| {
            LukitError::InvalidPluginAction(format!(
                "解析 OCR Sidecar NDJSON 响应失败：{e}"
            ))
        })?;
        self.last_used = Instant::now();
        Ok(resp)
    }

    /// 启动后轻量探测一次 Sidecar `info` 方法以确认实际激活的推理后端（DirectML 或 CPU）
    fn probe_backend(&mut self) -> Option<String> {
        let req = SidecarRequest {
            id: 0,
            method: "info",
            params: serde_json::json!({}),
        };
        let mut line = serde_json::to_string(&req).ok()?;
        line.push('\n');
        self.stdin.write_all(line.as_bytes()).ok()?;
        self.stdin.flush().ok()?;

        let mut resp_line = String::new();
        let n = self.stdout.read_line(&mut resp_line).ok()?;
        if n == 0 {
            return None;
        }
        let val: serde_json::Value = serde_json::from_str(resp_line.trim()).ok()?;
        if val.get("ok").and_then(|v| v.as_bool()) != Some(true) {
            return None;
        }
        self.last_used = Instant::now();
        val.get("result")
            .and_then(|r| r.get("backend"))
            .and_then(|b| b.as_str())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    }

    fn graceful_shutdown(mut self) {
        let shutdown_req = SidecarRequest {
            id: 0,
            method: "shutdown",
            params: serde_json::json!({}),
        };
        if let Ok(mut line) = serde_json::to_string(&shutdown_req) {
            line.push('\n');
            let _ = self.stdin.write_all(line.as_bytes());
            let _ = self.stdin.flush();
        }
        drop(self.stdin);

        // 等待最多 250ms 优雅退出，超时则强杀并回收僵尸进程
        let deadline = Instant::now() + Duration::from_millis(250);
        while Instant::now() < deadline {
            if let Ok(Some(_)) = self.child.try_wait() {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// RAII 临时 RGBA 文件清理守卫：无论识别成功、报错还是 panic 都确保立即删除磁盘临时帧
struct TempRgbaFileGuard {
    path: PathBuf,
}

impl TempRgbaFileGuard {
    fn create(ipc_dir: &Path, rgba: &[u8]) -> LukitResult<Self> {
        fs::create_dir_all(ipc_dir)?;
        let seq = REQ_SEQ.fetch_add(1, Ordering::Relaxed);
        let pid = std::process::id();
        let path = ipc_dir.join(format!("req-{pid}-{seq}.rgba"));
        fs::write(&path, rgba)?;
        Ok(Self { path })
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempRgbaFileGuard {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

/// 带空闲自动退出看门狗的 OCR Sidecar 进程管理器
pub struct OcrSidecarManager {
    inner: Mutex<Option<RunningSidecar>>,
    watchdog_running: AtomicBool,
    last_known_backend: Mutex<Option<String>>,
}

impl OcrSidecarManager {
    pub fn new() -> Self {
        Self {
            inner: Mutex::new(None),
            watchdog_running: AtomicBool::new(false),
            last_known_backend: Mutex::new(None),
        }
    }

    pub fn last_known_backend(&self) -> Option<String> {
        self.last_known_backend.lock().ok().and_then(|g| g.clone())
    }

    fn set_last_known_backend(&self, backend: Option<String>) {
        if let Ok(mut g) = self.last_known_backend.lock() {
            *g = backend;
        }
    }

    pub fn is_running(&self) -> bool {
        let Ok(mut guard) = self.inner.lock() else {
            return false;
        };
        if let Some(proc) = guard.as_mut() {
            if proc.is_alive() {
                return true;
            }
            *guard = None;
        }
        false
    }

    pub fn shutdown(&self) {
        self.set_last_known_backend(None);
        let taken = self.inner.lock().ok().and_then(|mut g| g.take());
        if let Some(proc) = taken {
            proc.graceful_shutdown();
        }
    }

    fn ensure_watchdog(self: &Arc<Self>, idle_timeout: Duration) {
        if idle_timeout.is_zero() {
            return;
        }
        if self
            .watchdog_running
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            return;
        }

        let mgr = Arc::clone(self);
        std::thread::spawn(move || {
            loop {
                let sleep_dur = {
                    let Ok(mut guard) = mgr.inner.lock() else {
                        break;
                    };
                    match guard.as_mut() {
                        None => {
                            mgr.watchdog_running.store(false, Ordering::SeqCst);
                            return;
                        }
                        Some(proc) => {
                            if !proc.is_alive() {
                                *guard = None;
                                mgr.watchdog_running.store(false, Ordering::SeqCst);
                                return;
                            }
                            let elapsed = proc.last_used.elapsed();
                            if elapsed >= proc.idle_timeout {
                                if let Some(expired) = guard.take() {
                                    drop(guard);
                                    expired.graceful_shutdown();
                                }
                                // 回到循环顶部重新加锁检查：若 graceful_shutdown 期间有新请求拉起了新进程，
                                // 则继续监控新进程；若仍为 None，则在持锁状态下安全清零 watchdog_running 后退出。
                                continue;
                            }
                            let remaining = proc.idle_timeout.saturating_sub(elapsed);
                            remaining.min(Duration::from_secs(5)).max(Duration::from_millis(25))
                        }
                    }
                };
                std::thread::sleep(sleep_dur);
            }
        });
    }

    /// 执行一次 Sidecar OCR 识别（支持断管自动重启重试一次与空闲自动退出）
    pub fn recognize(
        self: &Arc<Self>,
        binary_path: &Path,
        model_dir: &Path,
        ipc_dir: &Path,
        idle_timeout: Duration,
        req: &OcrRequest<'_>,
    ) -> LukitResult<OcrResult> {
        let expected = validate_rgba_input(req.width, req.height, req.rgba)?;
        let started = Instant::now();
        let temp_file = TempRgbaFileGuard::create(ipc_dir, &req.rgba[..expected])?;
        let req_id = REQ_SEQ.fetch_add(1, Ordering::Relaxed);

        let sidecar_req = SidecarRequest {
            id: req_id,
            method: "recognize",
            params: serde_json::json!({
                "imagePath": temp_file.path().to_string_lossy().to_string(),
                "pixelFormat": "rgba8",
                "width": req.width,
                "height": req.height,
                "lang": req.lang.unwrap_or("auto"),
                "returnWordBox": req.return_word_box,
                "skipCls": req.skip_cls,
            }),
        };

        let mut last_err = None;
        let mut response_opt = None;

        // 最多尝试 2 次：若复用中的常驻进程已意外退出，自动拉起新进程重试 1 次
        for attempt in 0..2 {
            let mut guard = self.inner.lock().map_err(|_| LukitError::StateLock)?;

            let need_respawn = match guard.as_mut() {
                Some(proc) => !proc.matches(binary_path, model_dir) || !proc.is_alive(),
                None => true,
            };

            if need_respawn {
                if let Some(old) = guard.take() {
                    old.graceful_shutdown();
                }
                let mut fresh = RunningSidecar::spawn(binary_path, model_dir, idle_timeout)?;
                let detected_backend = fresh.probe_backend();
                self.set_last_known_backend(detected_backend);
                *guard = Some(fresh);
            } else if let Some(proc) = guard.as_mut() {
                proc.idle_timeout = idle_timeout;
            }

            let call_res = guard
                .as_mut()
                .expect("sidecar just initialized")
                .send_and_recv(&sidecar_req);

            match call_res {
                Ok(resp) => {
                    if idle_timeout.is_zero() {
                        if let Some(done) = guard.take() {
                            drop(guard);
                            done.graceful_shutdown();
                        }
                    }
                    response_opt = Some(resp);
                    break;
                }
                Err(err) => {
                    if let Some(dead) = guard.take() {
                        dead.graceful_shutdown();
                    }
                    last_err = Some(err);
                    if attempt == 1 {
                        break;
                    }
                }
            }
        }

        let resp = match response_opt {
            Some(r) => r,
            None => {
                return Err(last_err.unwrap_or_else(|| {
                    LukitError::InvalidPluginAction("OCR Sidecar 调用失败".into())
                }));
            }
        };

        if !idle_timeout.is_zero() {
            self.ensure_watchdog(idle_timeout);
        }

        if !resp.ok {
            return Err(LukitError::InvalidPluginAction(
                resp.error
                    .unwrap_or_else(|| "OCR Sidecar 返回未知识别错误".into()),
            ));
        }

        let payload = resp.result.ok_or_else(|| {
            LukitError::InvalidPluginAction("OCR Sidecar 响应缺少 result 字段".into())
        })?;

        let lines = payload
            .lines
            .into_iter()
            .map(|l| OcrLine {
                text: l.text,
                bounds: l.bounds,
                confidence: l.confidence,
                words: l.words,
            })
            .collect();

        Ok(OcrResult {
            text: payload.text,
            language: payload
                .language
                .unwrap_or_else(|| req.lang.unwrap_or("zh-en").to_string()),
            text_angle: payload.text_angle,
            width: payload.width.unwrap_or(req.width),
            height: payload.height.unwrap_or(req.height),
            engine: "rapidocr".to_string(),
            confidence: payload.confidence,
            elapsed_ms: started.elapsed().as_millis() as u64,
            lines,
        })
    }
}

/// 基于独立按需下载运行时（RapidOCR / PP-OCRv5 ONNX）的 Sidecar OCR 提供器
pub struct SidecarOcrProvider {
    assets: Option<ResolvedOcrSidecarAssets>,
    ipc_dir: PathBuf,
    idle_timeout: Duration,
    manager: Arc<OcrSidecarManager>,
}

impl SidecarOcrProvider {
    pub fn from_paths(
        paths: &LukitPaths,
        preferred_model_id: &str,
        idle_timeout_seconds: u64,
    ) -> Self {
        let assets = resolve_installed_sidecar_assets(paths, preferred_model_id);
        Self {
            assets,
            ipc_dir: paths.ocr_ipc_dir(),
            idle_timeout: Duration::from_secs(idle_timeout_seconds),
            manager: global_manager(),
        }
    }

    pub fn resolved_assets(&self) -> Option<&ResolvedOcrSidecarAssets> {
        self.assets.as_ref()
    }
}

impl OcrProvider for SidecarOcrProvider {
    fn id(&self) -> &'static str {
        "rapidocr"
    }

    fn label(&self) -> &'static str {
        "高精度本地 OCR (RapidOCR / PP-OCR)"
    }

    fn kind(&self) -> &'static str {
        "sidecar"
    }

    fn is_available(&self) -> bool {
        self.assets.is_some()
    }

    fn needs_preprocessing(&self) -> bool {
        // PP-OCR 深度学习检测+识别模型原生适配暗色/彩色/小字截图，无需插件侧做放大反色预处理
        false
    }

    fn recognize(&self, req: &OcrRequest<'_>) -> LukitResult<OcrResult> {
        let assets = self.assets.as_ref().ok_or_else(|| {
            LukitError::InvalidPluginAction(
                "尚未安装高精度 OCR 运行时或模型包，请先在设置中下载安装".into(),
            )
        })?;
        self.manager.recognize(
            &assets.binary_path,
            &assets.model_dir,
            &self.ipc_dir,
            self.idle_timeout,
            req,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    fn create_mock_sidecar_script(dir: &Path) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let script_path = dir.join("mock-ocr-sidecar.py");
        let script = r#"#!/usr/bin/env python3
import json, os, sys

pid = os.getpid()
for raw in sys.stdin:
    line = raw.strip()
    if not line:
        continue
    req = json.loads(line)
    method = req.get("method")
    req_id = req.get("id", 0)
    if method == "shutdown":
        sys.exit(0)
    if method == "recognize":
        params = req.get("params", {})
        img_path = params.get("imagePath", "")
        size = os.path.getsize(img_path) if os.path.isfile(img_path) else -1
        w = params.get("width", 0)
        h = params.get("height", 0)
        resp = {
            "id": req_id,
            "ok": True,
            "result": {
                "text": f"pid={pid} bytes={size}",
                "language": params.get("lang", "zh-en"),
                "textAngle": 0.0,
                "width": w,
                "height": h,
                "confidence": 0.985,
                "lines": [
                    {
                        "text": f"pid={pid} bytes={size}",
                        "bounds": {"x": 0, "y": 0, "width": w, "height": h},
                        "confidence": 0.985,
                        "words": [
                            {"text": f"pid={pid}", "bounds": {"x": 0, "y": 0, "width": 10, "height": 10}}
                        ]
                    }
                ]
            }
        }
        sys.stdout.write(json.dumps(resp) + "\n")
        sys.stdout.flush()
"#;
        fs::write(&script_path, script).unwrap();
        let mut perms = fs::metadata(&script_path).unwrap().permissions();
        perms.set_mode(0o755);
        fs::set_permissions(&script_path, perms).unwrap();
        script_path
    }

    #[cfg(unix)]
    #[test]
    fn test_sidecar_ndjson_reuse_and_idle_auto_exit() {
        let tmp = std::env::temp_dir().join(format!(
            "lukit-ocr-sidecar-test-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let ipc_dir = tmp.join("ipc");
        let model_dir = tmp.join("model");
        fs::create_dir_all(&model_dir).unwrap();
        let script = create_mock_sidecar_script(&tmp);

        let mgr = Arc::new(OcrSidecarManager::new());
        let rgba = vec![255u8; 4 * 4 * 4]; // 4x4 RGBA = 64 bytes
        let req = OcrRequest {
            width: 4,
            height: 4,
            rgba: &rgba,
            lang: Some("zh-Hans"),
            skip_cls: true,
            return_word_box: true,
        };

        // 1. 首次调用：冷启动 sidecar，校验临时 RGBA 传递且识别后被 RAII 自动清理
        let r1 = mgr
            .recognize(&script, &model_dir, &ipc_dir, Duration::from_millis(300), &req)
            .expect("first recognize should succeed");
        assert_eq!(r1.engine, "rapidocr");
        assert_eq!(r1.confidence, Some(0.985));
        assert!(r1.text.contains("bytes=64"));
        assert!(mgr.is_running());
        // 验证临时 RGBA 文件已被清理
        let remaining_files: Vec<_> = fs::read_dir(&ipc_dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .collect();
        assert!(remaining_files.is_empty(), "temp RGBA file should be cleaned up");

        // 2. 紧接着二次调用：应复用同一个常驻进程（相同 PID）
        let r2 = mgr
            .recognize(&script, &model_dir, &ipc_dir, Duration::from_millis(300), &req)
            .expect("second recognize should succeed");
        assert_eq!(r1.text, r2.text, "warm sidecar should reuse the same process PID");

        // 3. 等待超过空闲超时（300ms），看门狗应自动发送 shutdown 并回收进程
        std::thread::sleep(Duration::from_millis(550));
        assert!(
            !mgr.is_running(),
            "sidecar should auto-exit after idle timeout"
        );

        // 4. 空闲退出后再次调用，应自动重新拉起新进程（不同 PID）
        let r3 = mgr
            .recognize(&script, &model_dir, &ipc_dir, Duration::ZERO, &req)
            .expect("third recognize after idle exit should respawn");
        assert_ne!(r1.text, r3.text, "respawned sidecar should have a new PID");
        // idle_timeout = 0 时应在调用结束后立即退出
        assert!(
            !mgr.is_running(),
            "sidecar with 0s idle timeout should exit immediately"
        );

        let _ = fs::remove_dir_all(&tmp);
    }

    #[cfg(unix)]
    #[test]
    fn test_watchdog_continues_monitoring_respawn_during_shutdown() {
        use std::os::unix::fs::PermissionsExt;

        let tmp = std::env::temp_dir().join(format!(
            "lukit-ocr-sidecar-race-test-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let ipc_dir = tmp.join("ipc");
        let model_dir = tmp.join("model");
        fs::create_dir_all(&model_dir).unwrap();

        // 模拟收到 shutdown 后耗时 180ms 释放 ONNX Session 的真实退出窗口
        let script_path = tmp.join("mock-slow-shutdown-sidecar.py");
        let script = r#"#!/usr/bin/env python3
import json, os, sys, time
pid = os.getpid()
for line in sys.stdin:
    line = line.strip()
    if not line:
        continue
    req = json.loads(line)
    if req.get("method") == "shutdown":
        time.sleep(0.18)
        sys.exit(0)
    if req.get("method") == "recognize":
        resp = {
            "id": req.get("id", 0),
            "ok": True,
            "result": {
                "text": f"pid={pid}",
                "language": "zh-en",
                "textAngle": 0.0,
                "width": 4,
                "height": 4,
                "confidence": 0.99,
                "lines": []
            }
        }
        sys.stdout.write(json.dumps(resp) + "\n")
        sys.stdout.flush()
"#;
        fs::write(&script_path, script).unwrap();
        let mut perms = fs::metadata(&script_path).unwrap().permissions();
        perms.set_mode(0o755);
        fs::set_permissions(&script_path, perms).unwrap();

        let mgr = Arc::new(OcrSidecarManager::new());
        let rgba = vec![255u8; 4 * 4 * 4];
        let req = OcrRequest {
            width: 4,
            height: 4,
            rgba: &rgba,
            lang: Some("zh-Hans"),
            skip_cls: true,
            return_word_box: false,
        };

        // 1. 首次调用（idle_timeout = 120ms）
        let r1 = mgr
            .recognize(&script_path, &model_dir, &ipc_dir, Duration::from_millis(120), &req)
            .expect("first recognize should succeed");
        assert!(mgr.is_running());

        // 2. 等待 160ms，使看门狗已取出旧进程并处于 180ms 的 graceful_shutdown 窗口内
        std::thread::sleep(Duration::from_millis(160));

        // 3. 在旧进程尚在优雅退出期间发起新请求，应立刻拉起新进程完成识别
        let r2 = mgr
            .recognize(&script_path, &model_dir, &ipc_dir, Duration::from_millis(150), &req)
            .expect("second recognize during shutdown window should succeed");
        assert_ne!(r1.text, r2.text, "should spawn a fresh sidecar process");
        assert!(mgr.is_running());

        // 4. 等待超过旧进程退出 + 新进程 150ms 空闲超时，新进程必须仍被看门狗回收
        std::thread::sleep(Duration::from_millis(480));
        assert!(
            !mgr.is_running(),
            "respawned sidecar during shutdown window must still be reaped by watchdog"
        );

        let _ = fs::remove_dir_all(&tmp);
    }
}
