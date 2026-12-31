use std::collections::HashMap;
use std::hash::Hash;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::error::{LukitError, LukitResult};

const DEFAULT_MAX_SKIP_LINES: usize = 32;
const MAX_NDJSON_LINE_BYTES: usize = 8 * 1024 * 1024;
const STREAM_CANCEL_POLL_MS: u64 = 120;
const STREAM_CANCEL_GRACE_MS: u64 = 500;
const MAX_STDERR_TAIL_BYTES: usize = 4096;
const MAX_STDERR_DISPLAY_CHARS: usize = 512;

/// 有界按行读取（防恶意或异常子进程输出超大无换行流打爆宿主内存）
fn read_bounded_line<R: BufRead>(reader: &mut R, max_bytes: usize) -> std::io::Result<Option<String>> {
    let mut buf = Vec::new();
    loop {
        let available = reader.fill_buf()?;
        if available.is_empty() {
            if buf.is_empty() {
                return Ok(None);
            }
            return Ok(Some(String::from_utf8_lossy(&buf).into_owned()));
        }
        if let Some(nl_pos) = available.iter().position(|&b| b == b'\n') {
            let take_len = nl_pos + 1;
            if buf.len().saturating_add(take_len) > max_bytes {
                reader.consume(take_len);
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    format!("NDJSON response line exceeds {max_bytes} bytes limit"),
                ));
            }
            buf.extend_from_slice(&available[..take_len]);
            reader.consume(take_len);
            return Ok(Some(String::from_utf8_lossy(&buf).into_owned()));
        }
        let chunk_len = available.len();
        if buf.len().saturating_add(chunk_len) > max_bytes {
            reader.consume(chunk_len);
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!("NDJSON response line exceeds {max_bytes} bytes limit"),
            ));
        }
        buf.extend_from_slice(available);
        reader.consume(chunk_len);
    }
}

fn terminate_pid(pid: u32) {
    if pid == 0 {
        return;
    }
    #[cfg(target_os = "windows")]
    {
        use windows_sys::Win32::Foundation::CloseHandle;
        use windows_sys::Win32::System::Threading::{
            OpenProcess, TerminateProcess, PROCESS_TERMINATE,
        };
        unsafe {
            let h = OpenProcess(PROCESS_TERMINATE, 0, pid);
            if !h.is_null() {
                let _ = TerminateProcess(h, 1);
                let _ = CloseHandle(h);
            }
        }
    }
    #[cfg(unix)]
    {
        extern "C" {
            fn kill(pid: i32, sig: i32) -> i32;
        }
        unsafe {
            let _ = kill(pid as i32, 9);
        }
    }
}

/// 通用 NDJSON 子进程启动配置（供共享运行时池、OCR Sidecar 与无头行内预览共用）
#[derive(Debug, Clone)]
pub(crate) struct WorkerSpawnSpec {
    pub binary_path: PathBuf,
    pub current_dir: PathBuf,
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
    pub shutdown_line: String,
    pub label: String,
    pub max_skip_lines: usize,
}

impl WorkerSpawnSpec {
    pub fn new(
        binary_path: PathBuf,
        current_dir: PathBuf,
        shutdown_line: impl Into<String>,
        label: impl Into<String>,
    ) -> Self {
        Self {
            binary_path,
            current_dir,
            args: Vec::new(),
            env: Vec::new(),
            shutdown_line: shutdown_line.into(),
            label: label.into(),
            max_skip_lines: DEFAULT_MAX_SKIP_LINES,
        }
    }
}

/// RPC 失败分类：决定是否销毁进程与是否重试（不依赖错误文案匹配）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RpcFailureKind {
    /// 硬超时或用户取消：销毁卡死/中止进程，不盲目重跑耗时任务
    Timeout,
    /// 运行时返回的业务错误：进程健康，保留复用且不重试
    Remote,
    /// 管道断开 / EOF / 无效响应：销毁后重启重试 1 次
    Transport,
}

pub(crate) struct RpcFailure {
    pub err: LukitError,
    pub kind: RpcFailureKind,
}

impl RpcFailure {
    pub fn timeout(label: &str, timeout: Duration) -> Self {
        Self {
            err: LukitError::InvalidPluginAction(format!(
                "{label}调用超时（>{} ms）",
                timeout.as_millis()
            )),
            kind: RpcFailureKind::Timeout,
        }
    }

    pub fn cancelled(label: &str) -> Self {
        Self {
            err: LukitError::InvalidPluginAction(format!("{label}已取消")),
            kind: RpcFailureKind::Timeout,
        }
    }

    pub fn remote(err: LukitError) -> Self {
        Self {
            err,
            kind: RpcFailureKind::Remote,
        }
    }

    pub fn transport(err: LukitError) -> Self {
        Self {
            err,
            kind: RpcFailureKind::Transport,
        }
    }
}

/// 流式行读取控制指令
pub(crate) enum StreamLineControl {
    Continue,
    Finished(Value),
}

/// 单个带独立 stdout 读线程、硬超时与 Job Object 托管的 NDJSON 工作进程
pub(crate) struct NdjsonWorker {
    child: Child,
    stdin: ChildStdin,
    stdout_rx: Receiver<std::io::Result<Option<String>>>,
    stderr_tail: Arc<Mutex<Vec<u8>>>,
    shutdown_line: String,
    label: String,
    max_skip_lines: usize,
    pub(crate) last_used: Instant,
    pub(crate) idle_timeout: Duration,
}

impl NdjsonWorker {
    pub fn spawn(spec: &WorkerSpawnSpec, idle_timeout: Duration) -> LukitResult<Self> {
        if !spec.binary_path.is_file() {
            return Err(LukitError::InvalidPluginAction(format!(
                "{}入口文件不存在：{}",
                spec.label,
                spec.binary_path.display()
            )));
        }

        let clean_cwd = crate::plugin::gateway::strip_windows_verbatim_prefix(&spec.current_dir);
        let mut cmd = Command::new(&spec.binary_path);
        cmd.current_dir(&clean_cwd)
            .args(&spec.args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        for (k, v) in &spec.env {
            cmd.env(k, v);
        }

        #[cfg(target_os = "windows")]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }

        let mut child = cmd.spawn().map_err(|e| {
            LukitError::InvalidPluginAction(format!("启动{}进程失败：{e}", spec.label))
        })?;
        crate::plugin::sidecar_sessions::assign_child_to_host_job(&child);

        let stdin = child.stdin.take().ok_or_else(|| {
            LukitError::InvalidPluginAction(format!("{} stdin 管道不可用", spec.label))
        })?;
        let stdout = child.stdout.take().ok_or_else(|| {
            LukitError::InvalidPluginAction(format!("{} stdout 管道不可用", spec.label))
        })?;
        let stderr_tail = Arc::new(Mutex::new(Vec::<u8>::new()));
        if let Some(mut stderr) = child.stderr.take() {
            let tail_ref = Arc::clone(&stderr_tail);
            let stderr_thread_name = format!("lukit-ndjson-stderr-{}", spec.label);
            let _ = std::thread::Builder::new()
                .name(stderr_thread_name)
                .spawn(move || {
                    let mut chunk = [0u8; 1024];
                    loop {
                        match stderr.read(&mut chunk) {
                            Ok(0) | Err(_) => break,
                            Ok(n) => {
                                if let Ok(mut buf) = tail_ref.lock() {
                                    buf.extend_from_slice(&chunk[..n]);
                                    if buf.len() > MAX_STDERR_TAIL_BYTES {
                                        let excess = buf.len() - MAX_STDERR_TAIL_BYTES;
                                        buf.drain(..excess);
                                    }
                                }
                            }
                        }
                    }
                });
        }
        let (tx, stdout_rx) = mpsc::channel::<std::io::Result<Option<String>>>();
        let thread_name = format!("lukit-ndjson-{}", spec.label);
        let _ = std::thread::Builder::new()
            .name(thread_name)
            .spawn(move || {
                let mut reader = BufReader::new(stdout);
                loop {
                    match read_bounded_line(&mut reader, MAX_NDJSON_LINE_BYTES) {
                        Ok(None) => {
                            let _ = tx.send(Ok(None));
                            break;
                        }
                        Ok(Some(line)) => {
                            if tx.send(Ok(Some(line))).is_err() {
                                break;
                            }
                        }
                        Err(e) => {
                            let _ = tx.send(Err(e));
                            break;
                        }
                    }
                }
            });

        Ok(Self {
            child,
            stdin,
            stdout_rx,
            stderr_tail,
            shutdown_line: spec.shutdown_line.clone(),
            label: spec.label.clone(),
            max_skip_lines: spec.max_skip_lines.max(1),
            last_used: Instant::now(),
            idle_timeout,
        })
    }

    pub fn is_alive(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    pub fn pid(&self) -> u32 {
        self.child.id()
    }

    fn stderr_tail_summary(&self) -> Option<String> {
        let raw = self.stderr_tail.lock().ok().map(|b| b.clone())?;
        if raw.is_empty() {
            return None;
        }
        let text = String::from_utf8_lossy(&raw);
        let lines: Vec<&str> = text
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .collect();
        if lines.is_empty() {
            return None;
        }
        let joined = lines.join(" | ");
        let char_count = joined.chars().count();
        if char_count <= MAX_STDERR_DISPLAY_CHARS {
            Some(joined)
        } else {
            let tail: String = joined
                .chars()
                .skip(char_count - MAX_STDERR_DISPLAY_CHARS)
                .collect();
            Some(format!("...{tail}"))
        }
    }

    fn format_transport_error(&mut self, base: String) -> LukitError {
        let exit_code = match self.child.try_wait() {
            Ok(Some(status)) => status.code(),
            _ => None,
        };
        if exit_code.is_some() && self.stderr_tail_summary().is_none() {
            std::thread::sleep(Duration::from_millis(20));
        }
        let stderr_info = self.stderr_tail_summary();
        let mut msg = base;
        if let Some(code) = exit_code {
            msg.push_str(&format!("（退出码 {code}）"));
        }
        if let Some(detail) = stderr_info {
            msg.push_str(&format!("：{detail}"));
        }
        LukitError::InvalidPluginAction(msg)
    }

    pub fn call_line_json<F>(
        &mut self,
        req_line: &str,
        timeout: Duration,
        classify: F,
    ) -> Result<Value, RpcFailure>
    where
        F: Fn(Value) -> Result<Value, RpcFailure>,
    {
        if let Err(e) = self
            .stdin
            .write_all(req_line.as_bytes())
            .and_then(|_| self.stdin.write_all(b"\n"))
            .and_then(|_| self.stdin.flush())
        {
            let msg = format!("向{}写入请求失败（{e}）", self.label);
            return Err(RpcFailure::transport(self.format_transport_error(msg)));
        }

        let deadline = Instant::now() + timeout;
        for _ in 0..self.max_skip_lines {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err(RpcFailure::timeout(&self.label, timeout));
            }
            let raw_line = match self.stdout_rx.recv_timeout(remaining) {
                Ok(Ok(Some(s))) => s,
                Ok(Ok(None)) => {
                    let msg = format!("{}进程意外退出（EOF）", self.label);
                    return Err(RpcFailure::transport(self.format_transport_error(msg)));
                }
                Ok(Err(e)) => {
                    let msg = format!("读取{}输出失败（{e}）", self.label);
                    return Err(RpcFailure::transport(self.format_transport_error(msg)));
                }
                Err(RecvTimeoutError::Timeout) => {
                    return Err(RpcFailure::timeout(&self.label, timeout));
                }
                Err(RecvTimeoutError::Disconnected) => {
                    let msg = format!("{}输出通道已断开", self.label);
                    return Err(RpcFailure::transport(self.format_transport_error(msg)));
                }
            };
            let trimmed = raw_line.trim();
            if trimmed.is_empty() || !trimmed.starts_with('{') {
                continue;
            }
            let Ok(parsed) = serde_json::from_str::<Value>(trimmed) else {
                continue;
            };
            self.last_used = Instant::now();
            return classify(parsed);
        }

        Err(RpcFailure::transport(LukitError::InvalidPluginAction(
            format!("{}未返回有效 JSON 响应", self.label),
        )))
    }

    pub fn call_line_stream<F>(
        &mut self,
        req_line: &str,
        idle_timeout: Duration,
        total_timeout: Duration,
        cancel_flag: &AtomicBool,
        cancel_line: Option<&str>,
        mut on_line: F,
    ) -> Result<Value, RpcFailure>
    where
        F: FnMut(Value) -> Result<StreamLineControl, RpcFailure>,
    {
        if let Err(e) = self
            .stdin
            .write_all(req_line.as_bytes())
            .and_then(|_| self.stdin.write_all(b"\n"))
            .and_then(|_| self.stdin.flush())
        {
            let msg = format!("向{}写入请求失败（{e}）", self.label);
            return Err(RpcFailure::transport(self.format_transport_error(msg)));
        }

        let total_deadline = Instant::now() + total_timeout;
        let mut idle_deadline = Instant::now() + idle_timeout;
        let mut cancel_sent_at: Option<Instant> = None;

        loop {
            let now = Instant::now();
            if cancel_flag.load(Ordering::Acquire) {
                if cancel_sent_at.is_none() {
                    if let Some(cl) = cancel_line {
                        let _ = self.stdin.write_all(cl.as_bytes());
                        let _ = self.stdin.write_all(b"\n");
                        let _ = self.stdin.flush();
                    }
                    cancel_sent_at = Some(now);
                }
                if now.duration_since(cancel_sent_at.unwrap_or(now))
                    >= Duration::from_millis(STREAM_CANCEL_GRACE_MS)
                {
                    return Err(RpcFailure::cancelled(&self.label));
                }
            }

            if now >= total_deadline {
                return Err(RpcFailure::timeout(&self.label, total_timeout));
            }
            if now >= idle_deadline {
                return Err(RpcFailure::timeout(&self.label, idle_timeout));
            }

            let rem_total = total_deadline.saturating_duration_since(now);
            let rem_idle = idle_deadline.saturating_duration_since(now);
            let step = rem_total
                .min(rem_idle)
                .min(Duration::from_millis(STREAM_CANCEL_POLL_MS));

            match self.stdout_rx.recv_timeout(step) {
                Ok(Ok(Some(raw_line))) => {
                    if cancel_flag.load(Ordering::Acquire) {
                        continue;
                    }
                    let trimmed = raw_line.trim();
                    if trimmed.is_empty() || !trimmed.starts_with('{') {
                        continue;
                    }
                    let Ok(parsed) = serde_json::from_str::<Value>(trimmed) else {
                        continue;
                    };
                    self.last_used = Instant::now();
                    idle_deadline = Instant::now() + idle_timeout;
                    match on_line(parsed)? {
                        StreamLineControl::Continue => continue,
                        StreamLineControl::Finished(val) => return Ok(val),
                    }
                }
                Ok(Ok(None)) => {
                    if cancel_flag.load(Ordering::Acquire) {
                        return Err(RpcFailure::cancelled(&self.label));
                    }
                    let msg = format!("{}流式进程意外退出（EOF）", self.label);
                    return Err(RpcFailure::transport(self.format_transport_error(msg)));
                }
                Ok(Err(e)) => {
                    let msg = format!("读取{}流式输出失败（{e}）", self.label);
                    return Err(RpcFailure::transport(self.format_transport_error(msg)));
                }
                Err(RecvTimeoutError::Timeout) => continue,
                Err(RecvTimeoutError::Disconnected) => {
                    let msg = format!("{}输出通道已断开", self.label);
                    return Err(RpcFailure::transport(self.format_transport_error(msg)));
                }
            }
        }
    }

    pub fn graceful_shutdown(mut self) {
        if !self.shutdown_line.is_empty() {
            let _ = self.stdin.write_all(self.shutdown_line.as_bytes());
            let _ = self.stdin.write_all(b"\n");
            let _ = self.stdin.flush();
        }
        drop(self.stdin);

        let deadline = Instant::now() + Duration::from_millis(200);
        while Instant::now() < deadline {
            if matches!(self.child.try_wait(), Ok(Some(_))) {
                return;
            }
            std::thread::sleep(Duration::from_millis(15));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

struct WorkerSlot {
    worker: Mutex<Option<NdjsonWorker>>,
    busy: (Mutex<bool>, Condvar),
    active_pid: AtomicU32,
    aborted: AtomicBool,
}

impl WorkerSlot {
    fn new() -> Self {
        Self {
            worker: Mutex::new(None),
            busy: (Mutex::new(false), Condvar::new()),
            active_pid: AtomicU32::new(0),
            aborted: AtomicBool::new(false),
        }
    }
}

struct SlotLease<'a> {
    slot: &'a WorkerSlot,
}

impl Drop for SlotLease<'_> {
    fn drop(&mut self) {
        let (lock, cv) = &self.slot.busy;
        if let Ok(mut b) = lock.lock() {
            *b = false;
            cv.notify_one();
        }
    }
}

/// 泛型 NDJSON 进程池：按 key 懒启动、并发有界排队、断管自愈重试 1 次、Condvar 精准空闲回收与非阻塞强制清理
pub(crate) struct NdjsonProcessPool<K> {
    workers: Mutex<HashMap<K, Arc<WorkerSlot>>>,
    watchdog_running: AtomicBool,
    watchdog_wake: (Mutex<u64>, Condvar),
    watchdog_name: &'static str,
}

impl<K> NdjsonProcessPool<K>
where
    K: Eq + Hash + Clone + Send + Sync + 'static,
{
    pub fn new(watchdog_name: &'static str) -> Self {
        Self {
            workers: Mutex::new(HashMap::new()),
            watchdog_running: AtomicBool::new(false),
            watchdog_wake: (Mutex::new(0), Condvar::new()),
            watchdog_name,
        }
    }

    fn notify_watchdog(&self) {
        let (lock, cvar) = &self.watchdog_wake;
        if let Ok(mut seq) = lock.lock() {
            *seq = seq.wrapping_add(1);
            cvar.notify_all();
        }
    }

    fn ensure_watchdog(self: &Arc<Self>) {
        if self
            .watchdog_running
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            // 若新加入的 Worker 拥有更短的空闲超时，唤醒休眠中的 Watchdog 重新计算最短等待时长
            self.notify_watchdog();
            return;
        }
        let pool_ref = Arc::clone(self);
        let _ = std::thread::Builder::new()
            .name(self.watchdog_name.into())
            .spawn(move || loop {
                let mut next_wait: Option<Duration> = None;
                let mut active_count = 0usize;
                let slots: Vec<(K, Arc<WorkerSlot>)> = {
                    let Ok(guard) = pool_ref.workers.lock() else {
                        break;
                    };
                    guard.iter().map(|(k, v)| (k.clone(), Arc::clone(v))).collect()
                };

                let mut empty_keys = Vec::new();
                for (key, slot) in slots {
                    let mut expired_worker: Option<NdjsonWorker> = None;
                    if let Ok(mut wguard) = slot.worker.try_lock() {
                        if let Some(worker) = wguard.as_mut() {
                            if !worker.is_alive() {
                                *wguard = None;
                                slot.active_pid.store(0, Ordering::Release);
                                empty_keys.push(key);
                            } else {
                                let elapsed = worker.last_used.elapsed();
                                if elapsed >= worker.idle_timeout {
                                    expired_worker = wguard.take();
                                    slot.active_pid.store(0, Ordering::Release);
                                    empty_keys.push(key);
                                } else {
                                    active_count += 1;
                                    let rem = worker
                                        .idle_timeout
                                        .saturating_sub(elapsed)
                                        .max(Duration::from_millis(100));
                                    next_wait = Some(match next_wait {
                                        Some(cur) => cur.min(rem),
                                        None => rem,
                                    });
                                }
                            }
                        } else {
                            empty_keys.push(key);
                        }
                    } else {
                        active_count += 1;
                        let busy_poll = Duration::from_secs(5);
                        next_wait = Some(match next_wait {
                            Some(cur) => cur.min(busy_poll),
                            None => busy_poll,
                        });
                    }
                    if let Some(worker) = expired_worker {
                        worker.graceful_shutdown();
                    }
                }

                // 上方 `for (key, slot) in slots` 已消费并释放全部本地 Arc<WorkerSlot> 引用；
                // 持有 workers 锁时强引用计数仅剩 map 本身才安全摘除空槽位，杜绝孤儿 Worker 竞态
                if !empty_keys.is_empty() {
                    if let Ok(mut map) = pool_ref.workers.lock() {
                        for k in empty_keys {
                            let remove = map
                                .get(&k)
                                .map(|s| {
                                    Arc::strong_count(s) == 1
                                        && s.busy.0.try_lock().map(|b| !*b).unwrap_or(false)
                                        && s.worker.try_lock().ok().map(|g| g.is_none()).unwrap_or(false)
                                })
                                .unwrap_or(false);
                            if remove {
                                map.remove(&k);
                            }
                        }
                    }
                }

                if active_count == 0 {
                    if let Ok(map) = pool_ref.workers.lock() {
                        if map.is_empty() {
                            pool_ref.watchdog_running.store(false, Ordering::SeqCst);
                            return;
                        }
                    }
                }
                let wait_dur = next_wait.unwrap_or_else(|| Duration::from_secs(5));
                let (lock, cvar) = &pool_ref.watchdog_wake;
                let guard = lock.lock().unwrap_or_else(|e| e.into_inner());
                let _ = cvar.wait_timeout(guard, wait_dur);
            });
    }

    fn acquire_slot_with_timeout<'a>(
        slot: &'a WorkerSlot,
        wait_timeout: Duration,
        label: &str,
    ) -> LukitResult<(SlotLease<'a>, std::sync::MutexGuard<'a, Option<NdjsonWorker>>)> {
        let deadline = Instant::now() + wait_timeout;
        let (lock, cv) = &slot.busy;
        let mut busy = lock.lock().map_err(|_| LukitError::StateLock)?;
        while *busy {
            let rem = deadline.saturating_duration_since(Instant::now());
            if rem.is_zero() {
                return Err(LukitError::InvalidPluginAction(format!(
                    "{label}繁忙，等待超时（>{} ms）",
                    wait_timeout.as_millis()
                )));
            }
            let (next, _) = cv.wait_timeout(busy, rem).map_err(|_| LukitError::StateLock)?;
            busy = next;
        }
        *busy = true;
        drop(busy);
        let lease = SlotLease { slot };
        let guard = slot.worker.lock().map_err(|_| LukitError::StateLock)?;
        Ok((lease, guard))
    }

    #[allow(clippy::too_many_arguments)]
    pub fn call_with_retry<FSpawn, FReq, FClassify>(
        self: &Arc<Self>,
        key: K,
        spec: &WorkerSpawnSpec,
        idle_timeout: Duration,
        rpc_timeout: Duration,
        mut on_spawn: Option<FSpawn>,
        req_line_for_attempt: FReq,
        classify: FClassify,
    ) -> LukitResult<Value>
    where
        FSpawn: FnMut(&mut NdjsonWorker),
        FReq: Fn(bool) -> String,
        FClassify: Fn(Value) -> Result<Value, RpcFailure>,
    {
        if idle_timeout.is_zero() {
            let mut worker = NdjsonWorker::spawn(spec, Duration::from_secs(1))?;
            if let Some(ref mut hook) = on_spawn {
                hook(&mut worker);
            }
            let line = req_line_for_attempt(false);
            let res = worker.call_line_json(&line, rpc_timeout, &classify);
            worker.graceful_shutdown();
            return res.map_err(|f| f.err);
        }

        let slot = {
            let mut map = self.workers.lock().map_err(|_| LukitError::StateLock)?;
            Arc::clone(
                map.entry(key)
                    .or_insert_with(|| Arc::new(WorkerSlot::new())),
            )
        };

        let (_lease, mut guard) = Self::acquire_slot_with_timeout(&slot, rpc_timeout, &spec.label)?;
        if slot.aborted.load(Ordering::Acquire) {
            return Err(RpcFailure::cancelled(&spec.label).err);
        }
        if guard.as_mut().map(|w| !w.is_alive()).unwrap_or(true) {
            if let Some(old) = guard.take() {
                slot.active_pid.store(0, Ordering::Release);
                old.graceful_shutdown();
            }
            let mut fresh = match NdjsonWorker::spawn(spec, idle_timeout) {
                Ok(w) => w,
                Err(err) => {
                    drop(guard);
                    self.ensure_watchdog();
                    return Err(err);
                }
            };
            if slot.aborted.load(Ordering::Acquire) {
                fresh.graceful_shutdown();
                return Err(RpcFailure::cancelled(&spec.label).err);
            }
            if let Some(ref mut hook) = on_spawn {
                hook(&mut fresh);
            }
            slot.active_pid.store(fresh.pid(), Ordering::Release);
            *guard = Some(fresh);
        } else if let Some(w) = guard.as_mut() {
            w.idle_timeout = idle_timeout;
        }

        let first_line = req_line_for_attempt(false);
        let first_try = guard
            .as_mut()
            .ok_or_else(|| LukitError::InvalidPluginAction(format!("{}进程不可用", spec.label)))?
            .call_line_json(&first_line, rpc_timeout, &classify);

        let result = match first_try {
            Ok(val) => Ok(val),
            Err(RpcFailure {
                err,
                kind: RpcFailureKind::Remote,
            }) => Err(err),
            Err(RpcFailure {
                err,
                kind: RpcFailureKind::Timeout,
            }) => {
                if let Some(dead) = guard.take() {
                    slot.active_pid.store(0, Ordering::Release);
                    dead.graceful_shutdown();
                }
                Err(err)
            }
            Err(RpcFailure {
                kind: RpcFailureKind::Transport,
                ..
            }) => {
                if let Some(dead) = guard.take() {
                    slot.active_pid.store(0, Ordering::Release);
                    dead.graceful_shutdown();
                }
                let mut respawned = match NdjsonWorker::spawn(spec, idle_timeout) {
                    Ok(w) => w,
                    Err(err) => {
                        drop(guard);
                        self.ensure_watchdog();
                        return Err(err);
                    }
                };
                if slot.aborted.load(Ordering::Acquire) {
                    respawned.graceful_shutdown();
                    return Err(RpcFailure::cancelled(&spec.label).err);
                }
                if let Some(ref mut hook) = on_spawn {
                    hook(&mut respawned);
                }
                slot.active_pid.store(respawned.pid(), Ordering::Release);
                let retry_line = req_line_for_attempt(true);
                match respawned.call_line_json(&retry_line, rpc_timeout, &classify) {
                    Ok(val) => {
                        *guard = Some(respawned);
                        Ok(val)
                    }
                    Err(f) => {
                        if f.kind == RpcFailureKind::Remote {
                            *guard = Some(respawned);
                        } else {
                            slot.active_pid.store(0, Ordering::Release);
                            respawned.graceful_shutdown();
                        }
                        Err(f.err)
                    }
                }
            }
        };

        drop(guard);
        self.ensure_watchdog();
        result
    }

    #[allow(clippy::too_many_arguments)]
    pub fn call_stream<F>(
        self: &Arc<Self>,
        key: K,
        spec: &WorkerSpawnSpec,
        idle_timeout: Duration,
        stream_idle_timeout: Duration,
        total_timeout: Duration,
        cancel_flag: &AtomicBool,
        req_line: &str,
        cancel_line: Option<&str>,
        on_line: F,
    ) -> LukitResult<Value>
    where
        F: FnMut(Value) -> Result<StreamLineControl, RpcFailure>,
    {
        if idle_timeout.is_zero() {
            let mut worker = NdjsonWorker::spawn(spec, Duration::from_secs(1))?;
            let res = worker.call_line_stream(
                req_line,
                stream_idle_timeout,
                total_timeout,
                cancel_flag,
                cancel_line,
                on_line,
            );
            worker.graceful_shutdown();
            return res.map_err(|f| f.err);
        }

        let slot = {
            let mut map = self.workers.lock().map_err(|_| LukitError::StateLock)?;
            Arc::clone(
                map.entry(key)
                    .or_insert_with(|| Arc::new(WorkerSlot::new())),
            )
        };

        let (_lease, mut guard) =
            Self::acquire_slot_with_timeout(&slot, stream_idle_timeout, &spec.label)?;
        if slot.aborted.load(Ordering::Acquire) {
            return Err(RpcFailure::cancelled(&spec.label).err);
        }
        if guard.as_mut().map(|w| !w.is_alive()).unwrap_or(true) {
            if let Some(old) = guard.take() {
                slot.active_pid.store(0, Ordering::Release);
                old.graceful_shutdown();
            }
            let fresh = match NdjsonWorker::spawn(spec, idle_timeout) {
                Ok(w) => w,
                Err(err) => {
                    drop(guard);
                    self.ensure_watchdog();
                    return Err(err);
                }
            };
            if slot.aborted.load(Ordering::Acquire) {
                fresh.graceful_shutdown();
                return Err(RpcFailure::cancelled(&spec.label).err);
            }
            slot.active_pid.store(fresh.pid(), Ordering::Release);
            *guard = Some(fresh);
        } else if let Some(w) = guard.as_mut() {
            w.idle_timeout = idle_timeout;
        }

        let call_res = guard
            .as_mut()
            .ok_or_else(|| LukitError::InvalidPluginAction(format!("{}进程不可用", spec.label)))?
            .call_line_stream(
                req_line,
                stream_idle_timeout,
                total_timeout,
                cancel_flag,
                cancel_line,
                on_line,
            );

        let out = match call_res {
            Ok(v) => Ok(v),
            Err(f) => {
                if f.kind != RpcFailureKind::Remote {
                    if let Some(dead) = guard.take() {
                        slot.active_pid.store(0, Ordering::Release);
                        dead.graceful_shutdown();
                    }
                }
                Err(f.err)
            }
        };

        drop(guard);
        self.ensure_watchdog();
        out
    }

    pub fn is_any_alive(&self) -> bool {
        let slots: Vec<Arc<WorkerSlot>> = {
            let Ok(map) = self.workers.lock() else {
                return false;
            };
            map.values().cloned().collect()
        };
        for slot in slots {
            if let Ok(mut g) = slot.worker.try_lock() {
                if let Some(w) = g.as_mut() {
                    if w.is_alive() {
                        return true;
                    }
                    *g = None;
                    slot.active_pid.store(0, Ordering::Release);
                }
            } else {
                // 正在执行 RPC，视作存活
                return true;
            }
        }
        false
    }

    fn shutdown_slots(&self, slots: Vec<Arc<WorkerSlot>>) {
        for slot in slots {
            slot.aborted.store(true, Ordering::Release);
            match slot.worker.try_lock() {
                Ok(mut g) => {
                    if let Some(w) = g.take() {
                        slot.active_pid.store(0, Ordering::Release);
                        w.graceful_shutdown();
                    }
                }
                Err(std::sync::TryLockError::WouldBlock) => {
                    // RPC 正在阻塞执行中：按 PID 立即终止子进程以打断管道，绝不阻塞宿主退出或插件停用
                    let pid = slot.active_pid.swap(0, Ordering::AcqRel);
                    terminate_pid(pid);
                }
                Err(std::sync::TryLockError::Poisoned(_)) => {}
            }
        }
        self.notify_watchdog();
    }

    pub fn shutdown_where(&self, pred: impl Fn(&K) -> bool) {
        let slots: Vec<Arc<WorkerSlot>> = {
            let Ok(mut map) = self.workers.lock() else {
                return;
            };
            let keys: Vec<K> = map.keys().filter(|k| pred(k)).cloned().collect();
            keys.into_iter().filter_map(|k| map.remove(&k)).collect()
        };
        self.shutdown_slots(slots);
    }

    pub fn shutdown_all(&self) {
        let slots: Vec<Arc<WorkerSlot>> = {
            let Ok(mut map) = self.workers.lock() else {
                return;
            };
            map.drain().map(|(_, v)| v).collect()
        };
        self.shutdown_slots(slots);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_pool_empty_state_and_failure_kinds() {
        let pool: Arc<NdjsonProcessPool<String>> = Arc::new(NdjsonProcessPool::new("test-pool"));
        assert!(!pool.is_any_alive());
        pool.shutdown_where(|k| k == "missing");
        pool.shutdown_all();

        let tf = RpcFailure::timeout("test", Duration::from_millis(500));
        assert_eq!(tf.kind, RpcFailureKind::Timeout);
        let cf = RpcFailure::cancelled("test");
        assert_eq!(cf.kind, RpcFailureKind::Timeout);
        let rf = RpcFailure::remote(LukitError::InvalidPluginAction("bad".into()));
        assert_eq!(rf.kind, RpcFailureKind::Remote);
    }

    #[test]
    fn test_read_bounded_line_enforces_cap() {
        let mut ok_reader = std::io::Cursor::new(b"{\"ok\":true}\n");
        let line = read_bounded_line(&mut ok_reader, 64).expect("read ok");
        assert_eq!(line.as_deref(), Some("{\"ok\":true}\n"));
        assert_eq!(read_bounded_line(&mut ok_reader, 64).expect("eof"), None);

        let oversized = vec![b'a'; 128];
        let mut bad_reader = std::io::Cursor::new(oversized);
        assert!(read_bounded_line(&mut bad_reader, 64).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn test_worker_surfaces_stderr_and_exit_code_on_crash() {
        let mut spec = WorkerSpawnSpec::new(
            PathBuf::from("/bin/sh"),
            std::env::temp_dir(),
            "",
            "测试 Sidecar",
        );
        spec.args = vec![
            "-c".into(),
            "echo '[sidecar] graph_optimization_level is not valid' >&2; exit 42".into(),
        ];
        let mut worker = NdjsonWorker::spawn(&spec, Duration::from_secs(5)).expect("spawn ok");
        std::thread::sleep(Duration::from_millis(50));
        let err = worker
            .call_line_json(r#"{"id":1}"#, Duration::from_secs(2), Ok)
            .expect_err("should fail on crashed worker");
        assert_eq!(err.kind, RpcFailureKind::Transport);
        let msg = err.err.to_string();
        assert!(msg.contains("42"), "expected exit code 42 in: {msg}");
        assert!(
            msg.contains("graph_optimization_level is not valid"),
            "expected stderr detail in: {msg}"
        );
    }
}
