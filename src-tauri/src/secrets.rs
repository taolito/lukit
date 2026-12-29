use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::config::write_json_atomic;
use crate::crypto::{decrypt_vault_secret, encrypt_vault_secret};
use crate::error::{LukitError, LukitResult};
use crate::paths::LukitPaths;
use crate::plugin::manifest::validate_plugin_id;

static PENDING_SECRET_PROMPTS: OnceLock<Mutex<HashMap<String, Sender<serde_json::Value>>>> =
    OnceLock::new();
static SECRET_PROMPT_SEQ: AtomicU64 = AtomicU64::new(1);

fn pending_secret_prompts() -> &'static Mutex<HashMap<String, Sender<serde_json::Value>>> {
    PENDING_SECRET_PROMPTS.get_or_init(|| Mutex::new(HashMap::new()))
}

/// 为独立插件窗口发起的 `secrets.requestInput` 注册等待通道（由主窗原生安全弹窗回填）
pub fn register_secret_prompt() -> LukitResult<(String, Receiver<serde_json::Value>)> {
    let request_id = format!("sec-{}", SECRET_PROMPT_SEQ.fetch_add(1, Ordering::Relaxed));
    let (tx, rx) = mpsc::channel();
    let mut map = pending_secret_prompts()
        .lock()
        .map_err(|_| LukitError::StateLock)?;
    if !map.is_empty() {
        return Err(LukitError::InvalidPluginAction(
            "当前已有正在等待录入的凭证弹窗，请先完成或取消".into(),
        ));
    }
    map.insert(request_id.clone(), tx);
    Ok((request_id, rx))
}

pub fn resolve_secret_prompt(request_id: &str, result: serde_json::Value) -> bool {
    let tx = pending_secret_prompts()
        .lock()
        .ok()
        .and_then(|mut map| map.remove(request_id.trim()));
    if let Some(sender) = tx {
        let _ = sender.send(result);
        true
    } else {
        false
    }
}

pub fn cancel_secret_prompt(request_id: &str) {
    if let Ok(mut map) = pending_secret_prompts().lock() {
        map.remove(request_id.trim());
    }
}

/// 参考 DBX 凭证安全模型：插件凭证由宿主隔离加密托管于 ~/.lukit/secrets.vault.json
/// - 永不以明文落盘，永不上传至 WebDAV，日志与元数据仅返回脱敏摘要
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoredSecretEntry {
    pub key: String,
    #[serde(default)]
    pub label: String,
    /// AES-256-GCM 密文（格式：enc:v1:...）
    pub ciphertext: String,
    /// 仅用于 UI 展示的脱敏摘要（如 sk-•••••9a2f）
    pub masked_preview: String,
    pub updated_at: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SecretMetadata {
    pub key: String,
    pub label: String,
    pub masked_preview: String,
    pub updated_at: u64,
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct VaultFile {
    version: u32,
    /// plugin_id -> (secret_key -> StoredSecretEntry)
    plugins: BTreeMap<String, BTreeMap<String, StoredSecretEntry>>,
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

pub fn validate_secret_key(key: &str) -> LukitResult<()> {
    let valid = !key.is_empty()
        && key.len() <= 64
        && key
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-' || c == '.');
    if !valid {
        return Err(LukitError::InvalidPluginAction(format!(
            "非法的凭证键名：{key}"
        )));
    }
    Ok(())
}

pub fn mask_secret_preview(plaintext: &str) -> String {
    let chars: Vec<char> = plaintext.chars().collect();
    let len = chars.len();
    if len == 0 {
        return String::new();
    }
    if len <= 4 {
        return "••••".to_string();
    }
    if len <= 10 {
        let tail: String = chars[len - 2..].iter().collect();
        return format!("••••{tail}");
    }
    let head: String = chars[..3].iter().collect();
    let tail: String = chars[len - 4..].iter().collect();
    format!("{head}•••••{tail}")
}

fn load_vault(paths: &LukitPaths) -> LukitResult<VaultFile> {
    let p = paths.secrets_vault_path();
    if !p.exists() {
        return Ok(VaultFile {
            version: 1,
            plugins: BTreeMap::new(),
        });
    }
    let raw = fs::read_to_string(&p)?;
    let vault: VaultFile = serde_json::from_str(&raw)?;
    Ok(vault)
}

fn save_vault(paths: &LukitPaths, vault: &VaultFile) -> LukitResult<()> {
    paths.ensure_dirs()?;
    write_json_atomic(&paths.secrets_vault_path(), vault)
}

pub fn set_plugin_secret(
    paths: &LukitPaths,
    plugin_id: &str,
    key: &str,
    label: Option<&str>,
    plaintext: &str,
) -> LukitResult<SecretMetadata> {
    validate_plugin_id(plugin_id)?;
    validate_secret_key(key)?;
    if plaintext.is_empty() {
        return Err(LukitError::InvalidPluginAction("凭证内容不能为空".into()));
    }

    let ciphertext = encrypt_vault_secret(paths, plugin_id, plaintext)?;
    let masked = mask_secret_preview(plaintext);
    let ts = now_ms();
    let display_label = label
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(key)
        .to_string();

    let mut vault = load_vault(paths)?;
    vault.version = 1;
    let bucket = vault.plugins.entry(plugin_id.to_string()).or_default();
    bucket.insert(
        key.to_string(),
        StoredSecretEntry {
            key: key.to_string(),
            label: display_label.clone(),
            ciphertext,
            masked_preview: masked.clone(),
            updated_at: ts,
        },
    );
    save_vault(paths, &vault)?;

    Ok(SecretMetadata {
        key: key.to_string(),
        label: display_label,
        masked_preview: masked,
        updated_at: ts,
    })
}

pub fn get_plugin_secret_plaintext(
    paths: &LukitPaths,
    plugin_id: &str,
    key: &str,
) -> LukitResult<Option<String>> {
    validate_plugin_id(plugin_id)?;
    validate_secret_key(key)?;
    let vault = load_vault(paths)?;
    let Some(entry) = vault.plugins.get(plugin_id).and_then(|m| m.get(key)) else {
        return Ok(None);
    };
    let plain = decrypt_vault_secret(paths, plugin_id, &entry.ciphertext)?;
    Ok(Some(plain))
}

pub fn list_plugin_secrets(paths: &LukitPaths, plugin_id: &str) -> LukitResult<Vec<SecretMetadata>> {
    validate_plugin_id(plugin_id)?;
    let vault = load_vault(paths)?;
    let Some(bucket) = vault.plugins.get(plugin_id) else {
        return Ok(Vec::new());
    };
    Ok(bucket
        .values()
        .map(|e| SecretMetadata {
            key: e.key.clone(),
            label: e.label.clone(),
            masked_preview: e.masked_preview.clone(),
            updated_at: e.updated_at,
        })
        .collect())
}

pub fn delete_plugin_secret(
    paths: &LukitPaths,
    plugin_id: &str,
    key: &str,
) -> LukitResult<bool> {
    validate_plugin_id(plugin_id)?;
    validate_secret_key(key)?;
    let mut vault = load_vault(paths)?;
    let Some(bucket) = vault.plugins.get_mut(plugin_id) else {
        return Ok(false);
    };
    let removed = bucket.remove(key).is_some();
    if removed {
        save_vault(paths, &vault)?;
    }
    Ok(removed)
}

/// 插件卸载时清理其在凭证库中的全部托管凭证
pub fn delete_all_plugin_secrets(paths: &LukitPaths, plugin_id: &str) -> LukitResult<usize> {
    validate_plugin_id(plugin_id)?;
    let mut vault = load_vault(paths)?;
    let removed = vault
        .plugins
        .remove(plugin_id)
        .map(|b| b.len())
        .unwrap_or(0);
    if removed > 0 {
        save_vault(paths, &vault)?;
    }
    Ok(removed)
}

/// 在宿主边界将字符串中的 `{{secret:<key>}}` 占位符替换为该插件托管库中的明文凭证
/// 用于 http.fetch 请求头/请求体注入，插件代码本身无需接触明文
pub fn resolve_secret_placeholders(
    paths: &LukitPaths,
    plugin_id: &str,
    input: &str,
) -> LukitResult<(String, bool)> {
    if !input.contains("{{secret:") {
        return Ok((input.to_string(), false));
    }

    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    let mut injected = false;

    while let Some(start) = rest.find("{{secret:") {
        out.push_str(&rest[..start]);
        let after_prefix = &rest[start + "{{secret:".len()..];
        let Some(end) = after_prefix.find("}}") else {
            out.push_str(&rest[start..]);
            rest = "";
            break;
        };
        let key = after_prefix[..end].trim();
        validate_secret_key(key)?;
        let secret = get_plugin_secret_plaintext(paths, plugin_id, key)?.ok_or_else(|| {
            LukitError::ItemNotFound(format!("未找到插件凭证 '{key}'，请先在宿主录入"))
        })?;
        out.push_str(&secret);
        injected = true;
        rest = &after_prefix[end + 2..];
    }
    out.push_str(rest);
    Ok((out, injected))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crypto::set_master_passphrase;

    #[test]
    fn test_vault_secret_lifecycle_and_placeholder_injection() {
        let tmp = std::env::temp_dir().join(format!("lukit_vault_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        let paths = LukitPaths::from_root(tmp.clone());
        set_master_passphrase(&paths, "vault-master-pass").expect("master key");

        let meta = set_plugin_secret(
            &paths,
            "translator",
            "deepl_key",
            Some("DeepL API Key"),
            "sk-live-1234567890abcd",
        )
        .expect("store secret");
        assert_eq!(meta.masked_preview, "sk-•••••abcd");

        // 元数据不包含明文
        let list = list_plugin_secrets(&paths, "translator").expect("list");
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].key, "deepl_key");
        assert_eq!(list[0].masked_preview, "sk-•••••abcd");

        // 宿主边界注入占位符
        let (hdr, used) =
            resolve_secret_placeholders(&paths, "translator", "Bearer {{secret:deepl_key}}")
                .expect("resolve");
        assert!(used);
        assert_eq!(hdr, "Bearer sk-live-1234567890abcd");

        // 删除凭证
        assert!(delete_plugin_secret(&paths, "translator", "deepl_key").expect("delete"));
        assert!(list_plugin_secrets(&paths, "translator").expect("list").is_empty());

        let _ = fs::remove_dir_all(&tmp);
    }
}
