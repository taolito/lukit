use std::collections::HashMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

use tauri::AppHandle;

use crate::error::{LukitError, LukitResult};
use crate::paths::LukitPaths;
use crate::plugin::manifest::validate_plugin_id;
use crate::store::{build_download_candidates, is_safe_https_download_url, shared_http_client};

use super::installer::{
    install_runtime_from_temp_files, verify_file_sha256, MAX_RUNTIME_SINGLE_FILE_BYTES,
};
use super::manifest::{
    current_platform_arch, current_platform_os, emit_runtime_progress, validate_safe_segment,
    InstalledRuntimePackage, RuntimeArtifactFile, RuntimePackageSpec,
};

#[derive(Default)]
struct DownloadControl {
    paused: AtomicBool,
    canceled: AtomicBool,
    wake: (Mutex<()>, Condvar),
}

impl DownloadControl {
    fn is_paused(&self) -> bool {
        self.paused.load(Ordering::Acquire)
    }

    fn is_canceled(&self) -> bool {
        self.canceled.load(Ordering::Acquire)
    }

    fn notify(&self) {
        let _g = self.wake.0.lock();
        self.wake.1.notify_all();
    }

    fn wait_while_paused(&self) {
        let guard = self.wake.0.lock().unwrap_or_else(|e| e.into_inner());
        let _guard = self
            .wake
            .1
            .wait_while(guard, |_| self.is_paused() && !self.is_canceled());
    }
}

static ACTIVE_DOWNLOAD_CONTROLS: OnceLock<Mutex<HashMap<String, Arc<DownloadControl>>>> =
    OnceLock::new();

fn active_download_controls() -> &'static Mutex<HashMap<String, Arc<DownloadControl>>> {
    ACTIVE_DOWNLOAD_CONTROLS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn download_control_key(category: &str, package_id: &str) -> String {
    format!("{}:{}", category.trim().to_ascii_lowercase(), package_id.trim())
}

struct DownloadControlGuard {
    key: String,
    ctrl: Arc<DownloadControl>,
}

impl Drop for DownloadControlGuard {
    fn drop(&mut self) {
        if let Ok(mut map) = active_download_controls().lock() {
            if let Some(cur) = map.get(&self.key) {
                if Arc::ptr_eq(cur, &self.ctrl) {
                    map.remove(&self.key);
                }
            }
        }
    }
}

static DOWNLOAD_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

fn register_download_control(category: &str, package_id: &str) -> LukitResult<DownloadControlGuard> {
    let key = download_control_key(category, package_id);
    let ctrl = Arc::new(DownloadControl::default());
    let mut map = active_download_controls()
        .lock()
        .map_err(|_| LukitError::StateLock)?;
    if let std::collections::hash_map::Entry::Vacant(slot) = map.entry(key.clone()) {
        slot.insert(Arc::clone(&ctrl));
        Ok(DownloadControlGuard { key, ctrl })
    } else {
        Err(LukitError::InvalidPluginAction(format!(
            "运行时包 {package_id} 正在下载中，请勿重复启动"
        )))
    }
}

pub fn pause_runtime_download(category: &str, package_id: &str) -> bool {
    let key = download_control_key(category, package_id);
    if let Ok(map) = active_download_controls().lock() {
        if let Some(ctrl) = map.get(&key) {
            ctrl.paused.store(true, Ordering::Release);
            return true;
        }
    }
    false
}

pub fn resume_runtime_download(category: &str, package_id: &str) -> bool {
    let key = download_control_key(category, package_id);
    if let Ok(map) = active_download_controls().lock() {
        if let Some(ctrl) = map.get(&key) {
            ctrl.paused.store(false, Ordering::Release);
            ctrl.notify();
            return true;
        }
    }
    false
}

pub fn cancel_runtime_download(category: &str, package_id: &str) -> bool {
    let key = download_control_key(category, package_id);
    if let Ok(map) = active_download_controls().lock() {
        if let Some(ctrl) = map.get(&key) {
            ctrl.canceled.store(true, Ordering::Release);
            ctrl.paused.store(false, Ordering::Release);
            ctrl.notify();
            return true;
        }
    }
    false
}

struct TempDownloadFilesGuard {
    paths: Vec<PathBuf>,
}

impl Drop for TempDownloadFilesGuard {
    fn drop(&mut self) {
        for p in &self.paths {
            let _ = fs::remove_file(p);
        }
    }
}

async fn download_artifact_with_mirrors(
    app: Option<&AppHandle>,
    spec: &RuntimePackageSpec,
    file: &RuntimeArtifactFile,
    temp_path: &Path,
    file_index: usize,
    total_files: usize,
    ctrl: &Arc<DownloadControl>,
) -> LukitResult<()> {
    if file.urls.is_empty() {
        return Err(LukitError::InvalidPluginAction(format!(
            "运行时文件 {} 缺少下载地址",
            file.name
        )));
    }
    let client = shared_http_client();
    let mut candidates = Vec::new();
    for raw in &file.urls {
        let trimmed = raw.trim();
        if !is_safe_https_download_url(trimmed) {
            continue;
        }
        for expanded in build_download_candidates(trimmed) {
            if !candidates.contains(&expanded) {
                candidates.push(expanded);
            }
        }
    }
    if candidates.is_empty() {
        return Err(LukitError::InvalidPluginAction(format!(
            "运行时文件 {} 无有效 HTTPS 下载地址",
            file.name
        )));
    }

    let mut last_err: Option<LukitError> = None;
    for url in candidates {
        if ctrl.is_canceled() {
            emit_runtime_progress(
                app,
                spec,
                &file.name,
                file_index,
                total_files,
                0,
                file.size_bytes,
                "canceled",
            );
            return Err(LukitError::InvalidPluginAction("已取消下载".into()));
        }

        let mut out_file = fs::File::create(temp_path)?;
        let mut written_bytes: u64 = 0;
        let mut total = file.size_bytes;
        let mut failed = false;
        let mut resume_attempts: u8 = 0;

        'resume_loop: loop {
            if ctrl.is_canceled() {
                drop(out_file);
                let _ = fs::remove_file(temp_path);
                emit_runtime_progress(
                    app,
                    spec,
                    &file.name,
                    file_index,
                    total_files,
                    written_bytes,
                    total,
                    "canceled",
                );
                return Err(LukitError::InvalidPluginAction("已取消下载".into()));
            }

            let offset = written_bytes;
            emit_runtime_progress(
                app,
                spec,
                &file.name,
                file_index,
                total_files,
                offset,
                total,
                "downloading",
            );

            let mut req = client.get(&url).timeout(Duration::from_secs(90));
            if offset > 0 {
                req = req.header(reqwest::header::RANGE, format!("bytes={offset}-"));
            }

            let resp = match req.send().await {
                Ok(r) => match r.error_for_status() {
                    Ok(ok) => ok,
                    Err(err) => {
                        last_err = Some(err.into());
                        failed = true;
                        break 'resume_loop;
                    }
                },
                Err(err) => {
                    last_err = Some(err.into());
                    failed = true;
                    break 'resume_loop;
                }
            };

            if ctrl.is_canceled() {
                drop(out_file);
                let _ = fs::remove_file(temp_path);
                emit_runtime_progress(
                    app,
                    spec,
                    &file.name,
                    file_index,
                    total_files,
                    written_bytes,
                    total,
                    "canceled",
                );
                return Err(LukitError::InvalidPluginAction("已取消下载".into()));
            }

            if offset > 0 && resp.status() != reqwest::StatusCode::PARTIAL_CONTENT {
                out_file = fs::File::create(temp_path)?;
                written_bytes = 0;
                total = resp.content_length().or(file.size_bytes);
            } else if offset == 0 {
                total = resp.content_length().or(file.size_bytes);
            } else if total.is_none() {
                total = resp.content_length().map(|rem| offset.saturating_add(rem));
            }

            let mut resp = resp;
            let mut last_emit = Instant::now();
            let mut last_pct: Option<u8> = None;
            let mut paused_during_stream = false;

            loop {
                if ctrl.is_canceled() {
                    drop(out_file);
                    let _ = fs::remove_file(temp_path);
                    emit_runtime_progress(
                        app,
                        spec,
                        &file.name,
                        file_index,
                        total_files,
                        written_bytes,
                        total,
                        "canceled",
                    );
                    return Err(LukitError::InvalidPluginAction("已取消下载".into()));
                }

                if ctrl.is_paused() {
                    paused_during_stream = true;
                    let _ = out_file.flush();
                    emit_runtime_progress(
                        app,
                        spec,
                        &file.name,
                        file_index,
                        total_files,
                        written_bytes,
                        total,
                        "paused",
                    );
                    let ctrl_wait = Arc::clone(ctrl);
                    let _ = tauri::async_runtime::spawn_blocking(move || {
                        ctrl_wait.wait_while_paused();
                    })
                    .await;
                    if ctrl.is_canceled() {
                        drop(out_file);
                        let _ = fs::remove_file(temp_path);
                        emit_runtime_progress(
                            app,
                            spec,
                            &file.name,
                            file_index,
                            total_files,
                            written_bytes,
                            total,
                            "canceled",
                        );
                        return Err(LukitError::InvalidPluginAction("已取消下载".into()));
                    }
                    emit_runtime_progress(
                        app,
                        spec,
                        &file.name,
                        file_index,
                        total_files,
                        written_bytes,
                        total,
                        "downloading",
                    );
                    last_emit = Instant::now();
                }

                match resp.chunk().await {
                    Ok(Some(chunk)) => {
                        let next_len = written_bytes.saturating_add(chunk.len() as u64);
                        if next_len > MAX_RUNTIME_SINGLE_FILE_BYTES {
                            last_err = Some(LukitError::InvalidPluginAction(format!(
                                "运行时文件 {} 超出单文件体积上限",
                                file.name
                            )));
                            failed = true;
                            break 'resume_loop;
                        }
                        if let Err(err) = out_file.write_all(&chunk) {
                            last_err = Some(err.into());
                            failed = true;
                            break 'resume_loop;
                        }
                        written_bytes = next_len;
                        let cur_pct = total.and_then(|t| {
                            if t > 0 {
                                Some(((written_bytes.saturating_mul(100)) / t).min(100) as u8)
                            } else {
                                None
                            }
                        });
                        let should_emit = last_emit.elapsed() >= Duration::from_millis(120)
                            || cur_pct
                                .zip(last_pct)
                                .map(|(a, b)| a.saturating_sub(b) >= 5)
                                .unwrap_or(cur_pct.is_some());
                        if should_emit {
                            emit_runtime_progress(
                                app,
                                spec,
                                &file.name,
                                file_index,
                                total_files,
                                written_bytes,
                                total,
                                "downloading",
                            );
                            last_emit = Instant::now();
                            last_pct = cur_pct;
                        }
                    }
                    Ok(None) => break 'resume_loop,
                    Err(err) => {
                        if ctrl.is_canceled() {
                            drop(out_file);
                            let _ = fs::remove_file(temp_path);
                            emit_runtime_progress(
                                app,
                                spec,
                                &file.name,
                                file_index,
                                total_files,
                                written_bytes,
                                total,
                                "canceled",
                            );
                            return Err(LukitError::InvalidPluginAction("已取消下载".into()));
                        }
                        if paused_during_stream && written_bytes > 0 && resume_attempts < 2 {
                            resume_attempts += 1;
                            continue 'resume_loop;
                        }
                        last_err = Some(err.into());
                        failed = true;
                        break 'resume_loop;
                    }
                }
            }
        }

        if let Err(err) = out_file.flush() {
            last_err = Some(err.into());
            failed = true;
        }
        drop(out_file);

        if !failed && written_bytes > 0 {
            if ctrl.is_canceled() {
                let _ = fs::remove_file(temp_path);
                emit_runtime_progress(
                    app,
                    spec,
                    &file.name,
                    file_index,
                    total_files,
                    written_bytes,
                    total,
                    "canceled",
                );
                return Err(LukitError::InvalidPluginAction("已取消下载".into()));
            }
            emit_runtime_progress(
                app,
                spec,
                &file.name,
                file_index,
                total_files,
                written_bytes,
                total.or(Some(written_bytes)),
                "verifying",
            );
            let tp = temp_path.to_path_buf();
            let sha = file.sha256.clone();
            let verify_res =
                tauri::async_runtime::spawn_blocking(move || verify_file_sha256(&tp, &sha))
                    .await
                    .map_err(|e| LukitError::InvalidPluginAction(format!("校验线程异常：{e}")))?;
            match verify_res {
                Ok(()) => return Ok(()),
                Err(err) => {
                    let _ = fs::remove_file(temp_path);
                    last_err = Some(err);
                    continue;
                }
            }
        }
        let _ = fs::remove_file(temp_path);
    }

    Err(last_err.unwrap_or_else(|| {
        LukitError::InvalidPluginAction(format!("下载运行时文件 {} 失败", file.name))
    }))
}

/// 按需流式落盘下载、增量 SHA-256 校验并原子安装单个运行时/模型包（低内存峰值）
pub async fn download_and_install_runtime_package(
    app: Option<&AppHandle>,
    paths: &LukitPaths,
    spec: &RuntimePackageSpec,
) -> LukitResult<InstalledRuntimePackage> {
    if !spec.matches_current_platform() {
        return Err(LukitError::InvalidPluginAction(format!(
            "运行时包 {} 不支持当前平台（{}/{}）",
            spec.id,
            current_platform_os(),
            current_platform_arch()
        )));
    }
    if spec.files.is_empty() {
        return Err(LukitError::InvalidPluginAction(format!(
            "运行时包 {} 未声明任何文件",
            spec.id
        )));
    }
    validate_plugin_id(&spec.id)?;
    let category = validate_safe_segment(&spec.category, "runtime category")?;
    let version = validate_safe_segment(&spec.version, "runtime version")?;
    let pkg_parent = paths.runtime_category_dir(&category).join(&spec.id);
    fs::create_dir_all(&pkg_parent)?;

    let ctrl_guard = register_download_control(&spec.category, &spec.id)?;
    let dl_seq = DOWNLOAD_SEQ.fetch_add(1, Ordering::Relaxed);
    let total_files = spec.files.len();
    let mut temp_guard = TempDownloadFilesGuard {
        paths: Vec::with_capacity(total_files),
    };
    let mut verified = Vec::with_capacity(total_files);
    for (idx, file) in spec.files.iter().enumerate() {
        let temp_path = pkg_parent.join(format!(
            ".dl-{version}-{}-{dl_seq}-{idx}.part",
            std::process::id()
        ));
        temp_guard.paths.push(temp_path.clone());
        download_artifact_with_mirrors(
            app,
            spec,
            file,
            &temp_path,
            idx + 1,
            total_files,
            &ctrl_guard.ctrl,
        )
        .await?;
        verified.push((file.clone(), temp_path));
    }
    if ctrl_guard.ctrl.is_canceled() {
        emit_runtime_progress(
            app,
            spec,
            &spec.id,
            total_files,
            total_files,
            0,
            None,
            "canceled",
        );
        return Err(LukitError::InvalidPluginAction("已取消下载".into()));
    }

    emit_runtime_progress(
        app,
        spec,
        &spec.id,
        total_files,
        total_files,
        0,
        None,
        "installing",
    );

    let paths_owned = paths.clone();
    let spec_owned = spec.clone();
    let installed = tauri::async_runtime::spawn_blocking(move || {
        install_runtime_from_temp_files(&paths_owned, &spec_owned, &verified)
    })
    .await
    .map_err(|e| LukitError::InvalidPluginAction(format!("运行时安装任务异常：{e}")))??;

    emit_runtime_progress(
        app,
        spec,
        &spec.id,
        total_files,
        total_files,
        0,
        None,
        "done",
    );

    Ok(installed)
}
