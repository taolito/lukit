//! 统一流式输出管理中心（`http.fetchStream` + `runtime.invokeStream` + `stream.cancel`）：
//! - 128-bit 随机 streamId + `(plugin_id, target_window_label)` 归属绑定；
//! - 单插件并发流配额（最多 8 条）+ RAII 自动注销；
//! - 插件卸载/禁用、独立窗销毁、宿主退出时自动取消全部活跃流，贯彻“用完即走”；
//! - 内置零依赖 UTF-8 跨分块安全解码器与标准 SSE 帧解析器。

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

use ring::rand::{SecureRandom, SystemRandom};
use serde_json::{json, Value};
use tauri::{AppHandle, Emitter, Manager};

use crate::error::{LukitError, LukitResult};

pub const EVENT_STREAM_EVENT: &str = "lukit://stream-event";
pub const MAX_STREAM_FRAME_BYTES: usize = 4 * 1024 * 1024;
const MAX_CONCURRENT_STREAMS_PER_PLUGIN: usize = 8;

struct ActiveStreamEntry {
    app: Option<AppHandle>,
    plugin_id: String,
    target_window_label: String,
    cancelled: Arc<AtomicBool>,
    terminal_emitted: Arc<AtomicBool>,
    abort_handle: Option<tauri::async_runtime::JoinHandle<()>>,
}

static ACTIVE_STREAMS: OnceLock<Mutex<HashMap<String, ActiveStreamEntry>>> = OnceLock::new();

fn active_streams() -> &'static Mutex<HashMap<String, ActiveStreamEntry>> {
    ACTIVE_STREAMS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn generate_stream_id() -> String {
    let mut bytes = [0u8; 16];
    let rng = SystemRandom::new();
    if rng.fill(&mut bytes).is_err() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        return format!("st-{nanos:x}");
    }
    hex::encode(bytes)
}

pub struct StreamGuard {
    stream_id: String,
}

impl Drop for StreamGuard {
    fn drop(&mut self) {
        if let Ok(mut map) = active_streams().lock() {
            map.remove(&self.stream_id);
        }
    }
}

pub struct StreamRegistration {
    pub stream_id: String,
    pub cancelled: Arc<AtomicBool>,
    pub terminal_emitted: Arc<AtomicBool>,
    pub guard: StreamGuard,
}

/// 为指定插件注册一条活跃流（带并发配额校验与 RAII 自动清理）
pub fn register_stream(
    app: Option<AppHandle>,
    plugin_id: &str,
    target_window_label: &str,
) -> LukitResult<StreamRegistration> {
    let pid = plugin_id.trim();
    if pid.is_empty() {
        return Err(LukitError::InvalidPluginAction("plugin_id 不能为空".into()));
    }
    let mut map = active_streams().lock().map_err(|_| LukitError::StateLock)?;
    let count = map.values().filter(|e| e.plugin_id == pid).count();
    if count >= MAX_CONCURRENT_STREAMS_PER_PLUGIN {
        return Err(LukitError::InvalidPluginAction(format!(
            "插件 {pid} 同时活跃的流式请求已达上限（{MAX_CONCURRENT_STREAMS_PER_PLUGIN}）"
        )));
    }
    let stream_id = generate_stream_id();
    let cancelled = Arc::new(AtomicBool::new(false));
    let terminal_emitted = Arc::new(AtomicBool::new(false));
    map.insert(
        stream_id.clone(),
        ActiveStreamEntry {
            app,
            plugin_id: pid.to_string(),
            target_window_label: target_window_label.to_string(),
            cancelled: Arc::clone(&cancelled),
            terminal_emitted: Arc::clone(&terminal_emitted),
            abort_handle: None,
        },
    );
    Ok(StreamRegistration {
        stream_id: stream_id.clone(),
        cancelled,
        terminal_emitted,
        guard: StreamGuard { stream_id },
    })
}

/// 绑定异步流任务句柄，供 `stream.cancel` 在 0ms 内立即中断阻塞中的网络读取
pub fn attach_stream_task(stream_id: &str, handle: tauri::async_runtime::JoinHandle<()>) {
    let Ok(mut map) = active_streams().lock() else {
        handle.abort();
        return;
    };
    if let Some(entry) = map.get_mut(stream_id) {
        if entry.cancelled.load(Ordering::Acquire) {
            handle.abort();
        } else {
            entry.abort_handle = Some(handle);
        }
    } else {
        // 已在绑定前完成或被取消
        handle.abort();
    }
}

fn finalize_cancelled_entry(stream_id: &str, entry: ActiveStreamEntry) {
    entry.cancelled.store(true, Ordering::Release);
    if let Some(h) = entry.abort_handle {
        h.abort();
    }
    if let Some(ref app) = entry.app {
        emit_terminal_stream_event(
            app,
            &entry.plugin_id,
            &entry.target_window_label,
            &entry.terminal_emitted,
            json!({
                "streamId": stream_id,
                "kind": "error",
                "error": "流式请求已取消",
                "code": "CANCELLED",
            }),
        );
    }
}

/// 取消指定插件名下的单条活跃流（跨插件取消返回 false）
pub fn cancel_stream(plugin_id: &str, stream_id: &str) -> bool {
    let pid = plugin_id.trim();
    let sid = stream_id.trim();
    if pid.is_empty() || sid.is_empty() {
        return false;
    }
    let entry = {
        let Ok(mut map) = active_streams().lock() else {
            return false;
        };
        if map.get(sid).map(|e| e.plugin_id.as_str()) == Some(pid) {
            map.remove(sid)
        } else {
            None
        }
    };
    if let Some(e) = entry {
        finalize_cancelled_entry(sid, e);
        true
    } else {
        false
    }
}

/// 仅取消指定插件在特定窗口（如内嵌 iframe 所在的 "main" 窗）上发起的活跃流
pub fn cancel_plugin_window_streams(plugin_id: &str, target_window_label: &str) -> usize {
    let pid = plugin_id.trim();
    if pid.is_empty() {
        return 0;
    }
    let entries: Vec<(String, ActiveStreamEntry)> = {
        let Ok(mut map) = active_streams().lock() else {
            return 0;
        };
        let keys: Vec<String> = map
            .iter()
            .filter(|(_, e)| e.plugin_id == pid && e.target_window_label == target_window_label)
            .map(|(k, _)| k.clone())
            .collect();
        keys.into_iter()
            .filter_map(|k| map.remove(&k).map(|e| (k, e)))
            .collect()
    };
    let n = entries.len();
    for (sid, e) in entries {
        finalize_cancelled_entry(&sid, e);
    }
    n
}

/// 取消指定插件的全部活跃流（插件禁用/卸载/独立窗销毁时自动调用）
pub fn cancel_plugin_streams(plugin_id: &str) -> usize {
    let pid = plugin_id.trim();
    if pid.is_empty() {
        return 0;
    }
    let entries: Vec<(String, ActiveStreamEntry)> = {
        let Ok(mut map) = active_streams().lock() else {
            return 0;
        };
        let keys: Vec<String> = map
            .iter()
            .filter(|(_, e)| e.plugin_id == pid)
            .map(|(k, _)| k.clone())
            .collect();
        keys.into_iter()
            .filter_map(|k| map.remove(&k).map(|e| (k, e)))
            .collect()
    };
    let n = entries.len();
    for (sid, e) in entries {
        finalize_cancelled_entry(&sid, e);
    }
    n
}

/// 宿主退出时取消全部活跃流
pub fn cancel_all_streams() {
    let entries: Vec<(String, ActiveStreamEntry)> = {
        let Ok(mut map) = active_streams().lock() else {
            return;
        };
        map.drain().collect()
    };
    for (sid, e) in entries {
        finalize_cancelled_entry(&sid, e);
    }
}

/// 保证单条流仅发送一次终止事件（`done` 或 `error`/`CANCELLED`），防止 abort 与任务尾沿竞争
pub fn emit_terminal_stream_event(
    app: &AppHandle,
    plugin_id: &str,
    target_window_label: &str,
    terminal_emitted: &AtomicBool,
    event: Value,
) {
    if terminal_emitted.swap(true, Ordering::AcqRel) {
        return;
    }
    emit_stream_event(app, plugin_id, target_window_label, event);
}

/// 向流创建方窗口精准派发流式事件（主窗经 Tauri 事件转发给对应 iframe，独立窗直接 postMessage）
pub fn emit_stream_event(
    app: &AppHandle,
    plugin_id: &str,
    target_window_label: &str,
    mut event: Value,
) {
    if let Some(obj) = event.as_object_mut() {
        obj.insert("protocolVersion".into(), json!(2));
        obj.insert("type".into(), json!("lukit:stream-event"));
        obj.insert("pluginId".into(), json!(plugin_id));
    }
    if target_window_label == crate::window::MAIN_WINDOW_LABEL {
        if let Some(main_win) = app.get_webview_window(crate::window::MAIN_WINDOW_LABEL) {
            let _ = main_win.emit_to(main_win.label(), EVENT_STREAM_EVENT, event);
        }
    } else if let Some(win) = app.get_webview_window(target_window_label) {
        crate::window::dispatch_plugin_window_message(&win, &event);
    }
}

/// 跨分块 UTF-8 边界安全解码器：缓存尾部不完整多字节序列，防止中文字符跨 TCP 分片拆成 `\uFFFD`
#[derive(Default)]
pub struct Utf8StreamDecoder {
    pending: Vec<u8>,
}

impl Utf8StreamDecoder {
    pub fn push(&mut self, chunk: &[u8]) -> String {
        if chunk.is_empty() {
            return String::new();
        }
        self.pending.extend_from_slice(chunk);
        let mut out = String::new();
        loop {
            match std::str::from_utf8(&self.pending) {
                Ok(valid) => {
                    out.push_str(valid);
                    self.pending.clear();
                    break;
                }
                Err(err) => {
                    let valid_up_to = err.valid_up_to();
                    if valid_up_to > 0 {
                        if let Ok(prefix) = std::str::from_utf8(&self.pending[..valid_up_to]) {
                            out.push_str(prefix);
                        }
                    }
                    match err.error_len() {
                        Some(bad_len) => {
                            out.push('\u{FFFD}');
                            self.pending.drain(..valid_up_to + bad_len);
                        }
                        None => {
                            // 尾部不完整 UTF-8 序列：保留待下一块补齐
                            if valid_up_to > 0 {
                                self.pending.drain(..valid_up_to);
                            }
                            break;
                        }
                    }
                }
            }
        }
        out
    }

    pub fn finish(&mut self) -> String {
        if self.pending.is_empty() {
            return String::new();
        }
        let s = String::from_utf8_lossy(&self.pending).to_string();
        self.pending.clear();
        s
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SseFrame {
    pub event: Option<String>,
    pub data: String,
    pub id: Option<String>,
}

/// 标准 Server-Sent Events（SSE）增量帧解析器（兼容 LF / CRLF、多行 `data:` 与注释行，带单帧 4 MiB 上限）
#[derive(Default)]
pub struct SseFrameParser {
    line_buf: String,
    cur_event: Option<String>,
    cur_id: Option<String>,
    cur_data: Vec<String>,
    cur_frame_bytes: usize,
}

impl SseFrameParser {
    pub fn push(&mut self, text: &str) -> Result<Vec<SseFrame>, &'static str> {
        if self.line_buf.len().saturating_add(text.len()) > MAX_STREAM_FRAME_BYTES {
            return Err("SSE 单行长度超出 4 MB 安全上限");
        }
        self.line_buf.push_str(text);
        let mut frames = Vec::new();
        while let Some(pos) = self.line_buf.find('\n') {
            let mut line = self.line_buf[..pos].to_string();
            self.line_buf.drain(..=pos);
            if line.ends_with('\r') {
                line.pop();
            }
            if line.is_empty() {
                if let Some(frame) = self.flush_frame() {
                    frames.push(frame);
                }
            } else {
                self.consume_line(&line)?;
            }
        }
        Ok(frames)
    }

    pub fn finish(&mut self) -> Result<Vec<SseFrame>, &'static str> {
        let mut frames = Vec::new();
        if !self.line_buf.is_empty() {
            let mut tail = std::mem::take(&mut self.line_buf);
            if tail.ends_with('\r') {
                tail.pop();
            }
            if !tail.is_empty() {
                self.consume_line(&tail)?;
            }
        }
        if let Some(frame) = self.flush_frame() {
            frames.push(frame);
        }
        Ok(frames)
    }

    fn consume_line(&mut self, line: &str) -> Result<(), &'static str> {
        if line.starts_with(':') {
            return Ok(());
        }
        let (field, val) = match line.split_once(':') {
            Some((f, v)) => (f, v.strip_prefix(' ').unwrap_or(v)),
            None => (line, ""),
        };
        match field {
            "event" => {
                self.cur_frame_bytes = self.cur_frame_bytes.saturating_add(val.len());
                if self.cur_frame_bytes > MAX_STREAM_FRAME_BYTES {
                    return Err("SSE 单帧体积超出 4 MB 安全上限");
                }
                self.cur_event = Some(val.to_string());
            }
            "data" => {
                self.cur_frame_bytes = self.cur_frame_bytes.saturating_add(val.len() + 1);
                if self.cur_frame_bytes > MAX_STREAM_FRAME_BYTES {
                    return Err("SSE 单帧体积超出 4 MB 安全上限");
                }
                self.cur_data.push(val.to_string());
            }
            "id" => {
                self.cur_frame_bytes = self.cur_frame_bytes.saturating_add(val.len());
                if self.cur_frame_bytes > MAX_STREAM_FRAME_BYTES {
                    return Err("SSE 单帧体积超出 4 MB 安全上限");
                }
                self.cur_id = Some(val.to_string());
            }
            _ => {}
        }
        Ok(())
    }

    fn flush_frame(&mut self) -> Option<SseFrame> {
        if self.cur_data.is_empty() && self.cur_event.is_none() {
            self.cur_frame_bytes = 0;
            return None;
        }
        let frame = SseFrame {
            event: self.cur_event.take(),
            data: self.cur_data.join("\n"),
            id: self.cur_id.take(),
        };
        self.cur_data.clear();
        self.cur_frame_bytes = 0;
        Some(frame)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_utf8_stream_decoder_handles_split_cjk_bytes() {
        let mut dec = Utf8StreamDecoder::default();
        let bytes = "你好Lukit世界".as_bytes();
        // 故意在“你”（3 字节）中间切开
        let p1 = dec.push(&bytes[..2]);
        let p2 = dec.push(&bytes[2..7]);
        let p3 = dec.push(&bytes[7..]);
        let tail = dec.finish();
        assert_eq!(format!("{p1}{p2}{p3}{tail}"), "你好Lukit世界");
    }

    #[test]
    fn test_sse_frame_parser_multiline_and_crlf() {
        let mut parser = SseFrameParser::default();
        let f1 = parser
            .push(": keep-alive\r\nevent: delta\r\ndata: {\"t\":\"a\"}\r\ndata: {\"t\":\"b\"}\r\n\r\n")
            .expect("valid sse");
        assert_eq!(f1.len(), 1);
        assert_eq!(f1[0].event.as_deref(), Some("delta"));
        assert_eq!(f1[0].data, "{\"t\":\"a\"}\n{\"t\":\"b\"}");
        let f2 = parser.push("data: [DONE]\n\n").expect("valid done");
        assert_eq!(f2.len(), 1);
        assert_eq!(f2[0].data, "[DONE]");

        let oversized = "x".repeat(MAX_STREAM_FRAME_BYTES + 16);
        assert!(parser.push(&oversized).is_err());
    }

    #[test]
    fn test_stream_quota_and_cross_plugin_cancel_isolation() {
        let pid_a = format!("stream-test-a-{}", std::process::id());
        let pid_b = format!("stream-test-b-{}", std::process::id());
        let mut regs = Vec::new();
        for _ in 0..MAX_CONCURRENT_STREAMS_PER_PLUGIN {
            regs.push(register_stream(None, &pid_a, "main").expect("register ok"));
        }
        assert!(register_stream(None, &pid_a, "main").is_err(), "exceeding quota must fail");
        assert!(
            !cancel_stream(&pid_b, &regs[0].stream_id),
            "plugin B must not cancel plugin A stream"
        );
        assert!(cancel_stream(&pid_a, &regs[0].stream_id));
        assert!(regs[0].cancelled.load(Ordering::Acquire));

        // 验证按窗口精准取消不会误杀其他窗口
        let win_only = cancel_plugin_window_streams(&pid_a, "plugin-win-other");
        assert_eq!(win_only, 0);
        let cancelled_rest = cancel_plugin_window_streams(&pid_a, "main");
        assert_eq!(cancelled_rest, MAX_CONCURRENT_STREAMS_PER_PLUGIN - 1);
        drop(regs);
    }
}
