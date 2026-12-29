use std::collections::{HashMap, VecDeque};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::error::{LukitError, LukitResult};
use crate::paths::LukitPaths;

use super::{load_enabled_manifest, verify_plugin_permission};

/// 与 tauri.conf.json identifier 及 NSIS BUNDLEID 保持一致的 Windows AppUserModelId
pub const APP_USER_MODEL_ID: &str = "com.taolito.lukit";
const APP_DISPLAY_NAME: &str = "Lukit";

const MAX_TITLE_CHARS: usize = 120;
const MAX_BODY_CHARS: usize = 500;
const MAX_SUBTITLE_CHARS: usize = 120;
const MAX_TAG_CHARS: usize = 16;

/// 单插件通知防刷屏限流：10 秒内最多 5 条，避免异常插件淹没系统通知中心
const RATE_WINDOW: Duration = Duration::from_secs(10);
const MAX_NOTIFICATIONS_PER_WINDOW: usize = 5;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotificationLevel {
    Info,
    Success,
    Warning,
    Error,
}

impl NotificationLevel {
    fn parse(raw: Option<&str>) -> Self {
        match raw.map(|s| s.trim().to_ascii_lowercase()).as_deref() {
            Some("success") => Self::Success,
            Some("warning") | Some("warn") => Self::Warning,
            Some("error") | Some("danger") | Some("critical") => Self::Error,
            _ => Self::Info,
        }
    }

    #[cfg(target_os = "linux")]
    fn linux_urgency(self) -> &'static str {
        match self {
            Self::Error => "critical",
            Self::Warning | Self::Info | Self::Success => "normal",
        }
    }
}

#[derive(Debug, Clone)]
pub struct OsNotificationRequest {
    pub title: String,
    pub body: String,
    pub subtitle: Option<String>,
    pub silent: bool,
    pub tag: Option<String>,
    pub group: String,
    #[allow(dead_code)]
    pub level: NotificationLevel,
}

fn rate_limiter() -> &'static Mutex<HashMap<String, VecDeque<Instant>>> {
    static LIMITER: OnceLock<Mutex<HashMap<String, VecDeque<Instant>>>> = OnceLock::new();
    LIMITER.get_or_init(|| Mutex::new(HashMap::new()))
}

fn check_rate_limit(plugin_id: &str) -> LukitResult<()> {
    let now = Instant::now();
    let mut map = rate_limiter()
        .lock()
        .map_err(|_| LukitError::StateLock)?;
    let queue = map.entry(plugin_id.to_string()).or_default();
    while let Some(&front) = queue.front() {
        if now.duration_since(front) >= RATE_WINDOW {
            queue.pop_front();
        } else {
            break;
        }
    }
    if queue.len() >= MAX_NOTIFICATIONS_PER_WINDOW {
        return Err(LukitError::InvalidPluginAction(
            "系统通知发送过于频繁，请稍后再试".into(),
        ));
    }
    queue.push_back(now);
    Ok(())
}

fn truncate_chars(raw: &str, max_chars: usize) -> String {
    raw.trim().chars().take(max_chars).collect()
}

/// 清洗 WinRT Toast Tag / Group（仅保留 ASCII 字母数字与 -_，最长 16 字符）
fn sanitize_toast_token(raw: &str) -> Option<String> {
    let cleaned: String = raw
        .trim()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .take(MAX_TAG_CHARS)
        .collect();
    if cleaned.is_empty() {
        None
    } else {
        Some(cleaned)
    }
}

#[cfg(any(target_os = "windows", test))]
pub(super) fn escape_xml(input: &str) -> String {
    let mut out = String::with_capacity(input.len() + 16);
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            c if c.is_control() && c != '\n' && c != '\r' && c != '\t' => {}
            c => out.push(c),
        }
    }
    out
}

#[cfg(any(target_os = "windows", test))]
pub(super) fn build_windows_toast_xml(req: &OsNotificationRequest) -> String {
    let title = escape_xml(&req.title);
    let body = escape_xml(&req.body);
    let subtitle_xml = req
        .subtitle
        .as_deref()
        .filter(|s| !s.is_empty())
        .map(|s| format!(r#"<text placement="attribution">{}</text>"#, escape_xml(s)))
        .unwrap_or_default();
    let audio_xml = if req.silent {
        r#"<audio silent="true"/>"#
    } else {
        ""
    };
    format!(
        r#"<toast><visual><binding template="ToastGeneric"><text>{title}</text><text>{body}</text>{subtitle_xml}</binding></visual>{audio_xml}</toast>"#
    )
}

#[cfg(target_os = "windows")]
fn ensure_windows_aumid_registered() {
    use std::sync::Once;
    static INIT: Once = Once::new();
    INIT.call_once(|| {
        use windows_sys::Win32::System::Registry::{
            RegCloseKey, RegCreateKeyExW, RegSetValueExW, HKEY, HKEY_CURRENT_USER, KEY_WRITE,
            REG_OPTION_NON_VOLATILE, REG_SZ,
        };
        use windows_sys::Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID;

        let aumid_w: Vec<u16> = APP_USER_MODEL_ID
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        unsafe {
            let _ = SetCurrentProcessExplicitAppUserModelID(aumid_w.as_ptr());

            // 补写当前用户的 AppUserModelId 展示名，确保未安装便携/开发版 exe 也能弹出原生 Win10/11 Toast
            let subkey: Vec<u16> = format!(r"Software\Classes\AppUserModelId\{APP_USER_MODEL_ID}")
                .encode_utf16()
                .chain(std::iter::once(0))
                .collect();
            let mut hkey: HKEY = std::ptr::null_mut();
            let status = RegCreateKeyExW(
                HKEY_CURRENT_USER,
                subkey.as_ptr(),
                0,
                std::ptr::null(),
                REG_OPTION_NON_VOLATILE,
                KEY_WRITE,
                std::ptr::null(),
                &mut hkey,
                std::ptr::null_mut(),
            );
            if status == 0 && !hkey.is_null() {
                let val_name: Vec<u16> = "DisplayName"
                    .encode_utf16()
                    .chain(std::iter::once(0))
                    .collect();
                let val_data: Vec<u16> = APP_DISPLAY_NAME
                    .encode_utf16()
                    .chain(std::iter::once(0))
                    .collect();
                let _ = RegSetValueExW(
                    hkey,
                    val_name.as_ptr(),
                    0,
                    REG_SZ,
                    val_data.as_ptr() as *const u8,
                    (val_data.len() * std::mem::size_of::<u16>()) as u32,
                );
                let _ = RegCloseKey(hkey);
            }
        }
    });
}

#[cfg(target_os = "windows")]
fn send_os_notification_blocking(req: &OsNotificationRequest) -> LukitResult<()> {
    use windows::Data::Xml::Dom::XmlDocument;
    use windows::UI::Notifications::{ToastNotification, ToastNotificationManager};
    use windows_core::HSTRING;
    use windows_sys::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};

    ensure_windows_aumid_registered();

    unsafe {
        let _ = CoInitializeEx(std::ptr::null(), COINIT_MULTITHREADED as u32);
    }

    let xml = build_windows_toast_xml(req);
    let doc = XmlDocument::new()
        .map_err(|e| LukitError::InvalidPluginAction(format!("创建系统通知 XML 失败：{e}")))?;
    doc.LoadXml(&HSTRING::from(&xml))
        .map_err(|e| LukitError::InvalidPluginAction(format!("解析系统通知 XML 失败：{e}")))?;

    let toast = ToastNotification::CreateToastNotification(&doc)
        .map_err(|e| LukitError::InvalidPluginAction(format!("创建系统通知失败：{e}")))?;
    if let Some(ref tag) = req.tag {
        let _ = toast.SetTag(&HSTRING::from(tag));
        let _ = toast.SetGroup(&HSTRING::from(&req.group));
    }

    let notifier =
        ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(APP_USER_MODEL_ID))
            .map_err(|e| LukitError::InvalidPluginAction(format!("获取系统通知通道失败：{e}")))?;
    notifier
        .Show(&toast)
        .map_err(|e| LukitError::InvalidPluginAction(format!("发送系统通知失败：{e}")))?;
    Ok(())
}

#[cfg(target_os = "macos")]
fn send_os_notification_blocking(req: &OsNotificationRequest) -> LukitResult<()> {
    use std::process::Command;

    let esc = |s: &str| s.replace('\\', "\\\\").replace('"', "\\\"");
    let mut script = format!(
        r#"display notification "{}" with title "{}""#,
        esc(&req.body),
        esc(&req.title)
    );
    if let Some(ref sub) = req.subtitle {
        if !sub.is_empty() {
            script.push_str(&format!(r#" subtitle "{}""#, esc(sub)));
        }
    }
    if !req.silent {
        script.push_str(r#" sound name "default""#);
    }
    let status = Command::new("osascript").args(["-e", &script]).status()?;
    if !status.success() {
        return Err(LukitError::InvalidPluginAction(
            "macOS 发送系统通知失败".into(),
        ));
    }
    Ok(())
}

#[cfg(target_os = "linux")]
fn send_os_notification_blocking(req: &OsNotificationRequest) -> LukitResult<()> {
    use std::process::Command;

    let body = if let Some(ref sub) = req.subtitle {
        if !sub.is_empty() {
            format!("{sub}\n{}", req.body)
        } else {
            req.body.clone()
        }
    } else {
        req.body.clone()
    };
    let status = Command::new("notify-send")
        .args([
            "-a",
            APP_DISPLAY_NAME,
            "-u",
            req.level.linux_urgency(),
            "--",
            &req.title,
            &body,
        ])
        .status()
        .map_err(|_| LukitError::InvalidPluginAction("Linux 系统通知需要安装 notify-send".into()))?;
    if !status.success() {
        return Err(LukitError::InvalidPluginAction(
            "Linux 发送系统通知失败".into(),
        ));
    }
    Ok(())
}

/// 统一处理 `notification.send`（需声明 `notification.send` 权限）与兼容入口 `ui.notify`
pub(super) async fn handle_notification_send(
    paths: &LukitPaths,
    plugin_id: &str,
    payload: Value,
    require_explicit_permission: bool,
) -> LukitResult<Value> {
    let manifest = if require_explicit_permission {
        verify_plugin_permission(paths, plugin_id, "notification.send")?
    } else {
        load_enabled_manifest(paths, plugin_id)?
    };

    let raw_body = payload
        .get("body")
        .or_else(|| payload.get("message"))
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            LukitError::InvalidPluginAction("发送系统通知缺少 body（或 message）内容".into())
        })?;
    let body = truncate_chars(raw_body, MAX_BODY_CHARS);

    let title = payload
        .get("title")
        .and_then(|v| v.as_str())
        .map(|s| truncate_chars(s, MAX_TITLE_CHARS))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| truncate_chars(&manifest.name, MAX_TITLE_CHARS));
    let title = if title.is_empty() {
        APP_DISPLAY_NAME.to_string()
    } else {
        title
    };

    let subtitle = payload
        .get("subtitle")
        .and_then(|v| v.as_str())
        .map(|s| truncate_chars(s, MAX_SUBTITLE_CHARS))
        .filter(|s| !s.is_empty());

    let silent = payload
        .get("silent")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let tag = payload
        .get("tag")
        .and_then(|v| v.as_str())
        .and_then(sanitize_toast_token);
    let group = payload
        .get("group")
        .and_then(|v| v.as_str())
        .and_then(sanitize_toast_token)
        .or_else(|| sanitize_toast_token(plugin_id))
        .unwrap_or_else(|| "lukit".to_string());
    let level = NotificationLevel::parse(payload.get("level").and_then(|v| v.as_str()));

    check_rate_limit(plugin_id)?;

    let req = OsNotificationRequest {
        title,
        body,
        subtitle,
        silent,
        tag: tag.clone(),
        group,
        level,
    };

    tauri::async_runtime::spawn_blocking(move || send_os_notification_blocking(&req))
        .await
        .map_err(|e| LukitError::InvalidPluginAction(format!("系统通知线程异常：{e}")))??;

    Ok(json!({
        "ok": true,
        "channel": "os",
        "tag": tag,
    }))
}
