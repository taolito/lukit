use std::fs;
use std::num::NonZeroU32;

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use ring::aead::{Aad, LessSafeKey, Nonce, UnboundKey, AES_256_GCM};
use ring::pbkdf2::{self, PBKDF2_HMAC_SHA256};
use ring::rand::{SecureRandom, SystemRandom};
use serde::{Deserialize, Serialize};

use crate::config::write_json_atomic;
use crate::error::{LukitError, LukitResult};
use crate::paths::LukitPaths;

pub const ENC_PREFIX: &str = "lukit:enc:v1:";
/// 插件域隔离加密前缀（AES-256-GCM AAD 绑定 plugin_id，禁止跨插件或解密宿主密文）
pub const PLUGIN_ENC_PREFIX: &str = "lukit:enc:v2:";
/// 宿主隔离凭证库加密前缀（AES-256-GCM AAD 绑定 `lukit:vault:<plugin_id>`，与插件 sync/crypto 完全隔离）
pub const VAULT_ENC_PREFIX: &str = "lukit:vault:v2:";
const SALT_LEN: usize = 16;
const NONCE_LEN: usize = 12;
const KEY_LEN: usize = 32;
const PBKDF2_ITERS: u32 = 100_000;

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct LocalSyncKeyFile {
    passphrase: String,
}

pub fn has_master_passphrase(paths: &LukitPaths) -> bool {
    load_master_passphrase(paths).is_ok()
}

pub fn set_master_passphrase(paths: &LukitPaths, passphrase: &str) -> LukitResult<()> {
    let trimmed = passphrase.trim();
    let key_path = paths.sync_key_path();
    if trimmed.is_empty() {
        if key_path.exists() {
            fs::remove_file(&key_path)?;
        }
        return Ok(());
    }
    if trimmed.chars().count() < 4 {
        return Err(LukitError::CryptoError(
            "加密主密钥长度至少需要 4 个字符".to_string(),
        ));
    }
    let payload = LocalSyncKeyFile {
        passphrase: trimmed.to_string(),
    };
    write_json_atomic(&key_path, &payload)
}

pub fn load_master_passphrase(paths: &LukitPaths) -> LukitResult<String> {
    let key_path = paths.sync_key_path();
    if !key_path.exists() {
        return Err(LukitError::CryptoError(
            "尚未配置统一同步加密主密钥，请先在「设置 → 云同步与加密」中设置".to_string(),
        ));
    }
    let raw = fs::read_to_string(&key_path)?;
    let parsed: LocalSyncKeyFile = serde_json::from_str(&raw)?;
    if parsed.passphrase.trim().is_empty() {
        return Err(LukitError::CryptoError(
            "统一同步加密主密钥为空，请重新配置".to_string(),
        ));
    }
    Ok(parsed.passphrase)
}

#[allow(dead_code)]
pub fn is_encrypted_value(value: &str) -> bool {
    value.starts_with(ENC_PREFIX)
}

pub fn is_plugin_encrypted_value(value: &str) -> bool {
    value.starts_with(PLUGIN_ENC_PREFIX)
}

/// 使用指定主密钥进行 AES-256-GCM + PBKDF2-HMAC-SHA256 认证加密（宿主内部与同步数据兼容 v1）
pub fn encrypt_with_passphrase(plaintext: &str, passphrase: &str) -> LukitResult<String> {
    encrypt_with_passphrase_aad(plaintext, passphrase, ENC_PREFIX, b"")
}

fn encrypt_with_passphrase_aad(
    plaintext: &str,
    passphrase: &str,
    prefix: &str,
    aad: &[u8],
) -> LukitResult<String> {
    if passphrase.trim().is_empty() {
        return Err(LukitError::CryptoError("加密主密钥不能为空".to_string()));
    }

    let rng = SystemRandom::new();
    let mut salt = [0u8; SALT_LEN];
    let mut nonce_bytes = [0u8; NONCE_LEN];
    rng.fill(&mut salt)
        .map_err(|_| LukitError::CryptoError("生成随机盐失败".to_string()))?;
    rng.fill(&mut nonce_bytes)
        .map_err(|_| LukitError::CryptoError("生成随机 Nonce 失败".to_string()))?;

    let mut key_bytes = [0u8; KEY_LEN];
    pbkdf2::derive(
        PBKDF2_HMAC_SHA256,
        NonZeroU32::new(PBKDF2_ITERS).unwrap(),
        &salt,
        passphrase.as_bytes(),
        &mut key_bytes,
    );

    let unbound = UnboundKey::new(&AES_256_GCM, &key_bytes)
        .map_err(|_| LukitError::CryptoError("初始化 AES-256-GCM 密钥失败".to_string()))?;
    let key = LessSafeKey::new(unbound);
    let nonce = Nonce::assume_unique_for_key(nonce_bytes);

    let mut in_out = plaintext.as_bytes().to_vec();
    key.seal_in_place_append_tag(nonce, Aad::from(aad), &mut in_out)
        .map_err(|_| LukitError::CryptoError("加密数据失败".to_string()))?;

    let mut combined = Vec::with_capacity(SALT_LEN + NONCE_LEN + in_out.len());
    combined.extend_from_slice(&salt);
    combined.extend_from_slice(&nonce_bytes);
    combined.extend_from_slice(&in_out);

    Ok(format!("{prefix}{}", STANDARD.encode(combined)))
}

/// 使用指定主密钥解密由 encrypt_with_passphrase 生成的密文
pub fn decrypt_with_passphrase(ciphertext: &str, passphrase: &str) -> LukitResult<String> {
    decrypt_with_passphrase_aad(ciphertext, passphrase, ENC_PREFIX, b"")
}

fn decrypt_with_passphrase_aad(
    ciphertext: &str,
    passphrase: &str,
    prefix: &str,
    aad: &[u8],
) -> LukitResult<String> {
    if passphrase.trim().is_empty() {
        return Err(LukitError::CryptoError("解密主密钥不能为空".to_string()));
    }
    let Some(b64) = ciphertext.trim().strip_prefix(prefix) else {
        return Err(LukitError::CryptoError(format!(
            "密文格式无效：缺少 {prefix} 前缀"
        )));
    };

    let decoded = STANDARD
        .decode(b64)
        .map_err(|_| LukitError::CryptoError("密文 Base64 解码失败".to_string()))?;

    if decoded.len() <= SALT_LEN + NONCE_LEN + AES_256_GCM.tag_len() {
        return Err(LukitError::CryptoError("密文长度不合法或已损坏".to_string()));
    }

    let salt = &decoded[..SALT_LEN];
    let nonce_slice = &decoded[SALT_LEN..SALT_LEN + NONCE_LEN];
    let mut cipher_and_tag = decoded[SALT_LEN + NONCE_LEN..].to_vec();

    let mut key_bytes = [0u8; KEY_LEN];
    pbkdf2::derive(
        PBKDF2_HMAC_SHA256,
        NonZeroU32::new(PBKDF2_ITERS).unwrap(),
        salt,
        passphrase.as_bytes(),
        &mut key_bytes,
    );

    let unbound = UnboundKey::new(&AES_256_GCM, &key_bytes)
        .map_err(|_| LukitError::CryptoError("初始化 AES-256-GCM 密钥失败".to_string()))?;
    let key = LessSafeKey::new(unbound);

    let mut nonce_arr = [0u8; NONCE_LEN];
    nonce_arr.copy_from_slice(nonce_slice);
    let nonce = Nonce::assume_unique_for_key(nonce_arr);

    let plain_bytes = key
        .open_in_place(nonce, Aad::from(aad), &mut cipher_and_tag)
        .map_err(|_| {
            LukitError::CryptoError("解密失败：主密钥不匹配、插件域不匹配或密文已被篡改".to_string())
        })?;

    String::from_utf8(plain_bytes.to_vec())
        .map_err(|_| LukitError::CryptoError("解密结果不是有效的 UTF-8 文本".to_string()))
}

/// 统一隐私加密入口（宿主自身与同步配置）
pub fn encrypt_secret(paths: &LukitPaths, plaintext: &str) -> LukitResult<String> {
    let passphrase = load_master_passphrase(paths)?;
    encrypt_with_passphrase(plaintext, &passphrase)
}

/// 统一隐私解密入口（宿主自身与同步配置）
pub fn decrypt_secret(paths: &LukitPaths, ciphertext: &str) -> LukitResult<String> {
    let passphrase = load_master_passphrase(paths)?;
    decrypt_with_passphrase(ciphertext, &passphrase)
}

/// 插件域隔离隐私加密入口（绑定 `lukit:plugin:<plugin_id>` AAD，隔离宿主及其他插件密文）
pub fn encrypt_plugin_secret(
    paths: &LukitPaths,
    plugin_id: &str,
    plaintext: &str,
) -> LukitResult<String> {
    let passphrase = load_master_passphrase(paths)?;
    let aad = format!("lukit:plugin:{}", plugin_id.trim());
    encrypt_with_passphrase_aad(plaintext, &passphrase, PLUGIN_ENC_PREFIX, aad.as_bytes())
}

/// 插件域隔离隐私解密入口（仅允许解密由同一 plugin_id 加密的 v2 密文）
pub fn decrypt_plugin_secret(
    paths: &LukitPaths,
    plugin_id: &str,
    ciphertext: &str,
) -> LukitResult<String> {
    let passphrase = load_master_passphrase(paths)?;
    let aad = format!("lukit:plugin:{}", plugin_id.trim());
    decrypt_with_passphrase_aad(ciphertext, &passphrase, PLUGIN_ENC_PREFIX, aad.as_bytes())
}

/// 宿主凭证库隔离加密入口（绑定 `lukit:vault:<plugin_id>` AAD，与插件 sync/crypto 彻底隔离）
pub fn encrypt_vault_secret(
    paths: &LukitPaths,
    plugin_id: &str,
    plaintext: &str,
) -> LukitResult<String> {
    let passphrase = load_master_passphrase(paths)?;
    let aad = format!("lukit:vault:{}", plugin_id.trim());
    encrypt_with_passphrase_aad(plaintext, &passphrase, VAULT_ENC_PREFIX, aad.as_bytes())
}

/// 宿主凭证库隔离解密入口（优先解密 v2 凭证库密文，向下兼容历史 v1 凭证库密文）
pub fn decrypt_vault_secret(
    paths: &LukitPaths,
    plugin_id: &str,
    ciphertext: &str,
) -> LukitResult<String> {
    let trimmed = ciphertext.trim();
    if trimmed.starts_with(VAULT_ENC_PREFIX) {
        let passphrase = load_master_passphrase(paths)?;
        let aad = format!("lukit:vault:{}", plugin_id.trim());
        decrypt_with_passphrase_aad(trimmed, &passphrase, VAULT_ENC_PREFIX, aad.as_bytes())
    } else {
        decrypt_secret(paths, trimmed)
    }
}

/// 收集插件现有 sync-data.json 中已存在的历史 `lukit:enc:v1:` 密文（防止插件注入外部宿主 v1 密文做解密预言机）
pub fn collect_legacy_v1_ciphertexts(
    val: &serde_json::Value,
    out: &mut std::collections::HashSet<String>,
) {
    match val {
        serde_json::Value::String(s) => {
            if is_encrypted_value(s) {
                out.insert(s.clone());
            }
        }
        serde_json::Value::Object(map) => {
            for v in map.values() {
                collect_legacy_v1_ciphertexts(v, out);
            }
        }
        serde_json::Value::Array(arr) => {
            for item in arr {
                collect_legacy_v1_ciphertexts(item, out);
            }
        }
        _ => {}
    }
}

/// 插件域隔离同步加密：使用 `lukit:enc:v2:`（绑定 plugin_id AAD），并拒绝外部注入的宿主/凭证库/本地密文
pub fn encrypt_marked_secrets_for_plugin(
    paths: &LukitPaths,
    plugin_id: &str,
    val: &mut serde_json::Value,
    secret_fields: &[String],
    encrypt_enabled: bool,
    existing_v1: &std::collections::HashSet<String>,
) -> LukitResult<()> {
    let check_no_forged = |s: &str| -> LukitResult<()> {
        if s.starts_with(VAULT_ENC_PREFIX)
            || s.starts_with(LOCAL_ENC_PREFIX)
            || (is_encrypted_value(s) && !existing_v1.contains(s))
        {
            return Err(LukitError::PermissionDenied {
                plugin_id: plugin_id.to_string(),
                permission: "sync.write(forged-ciphertext)".to_string(),
            });
        }
        Ok(())
    };

    match val {
        serde_json::Value::String(s) => {
            check_no_forged(s)?;
        }
        serde_json::Value::Object(map) => {
            if map.len() == 1 {
                if let Some(serde_json::Value::String(plain)) = map.get("$secret") {
                    check_no_forged(plain)?;
                    let replacement =
                        if encrypt_enabled && !is_plugin_encrypted_value(plain) && !is_encrypted_value(plain) {
                            encrypt_plugin_secret(paths, plugin_id, plain)?
                        } else {
                            plain.clone()
                        };
                    *val = serde_json::Value::String(replacement);
                    return Ok(());
                }
            }

            for (k, v) in map.iter_mut() {
                let is_marked = secret_fields.iter().any(|f| f == k);
                if is_marked {
                    if let serde_json::Value::String(s) = v {
                        check_no_forged(s)?;
                        if encrypt_enabled
                            && !s.is_empty()
                            && !is_plugin_encrypted_value(s)
                            && !is_encrypted_value(s)
                        {
                            *s = encrypt_plugin_secret(paths, plugin_id, s)?;
                        }
                        continue;
                    }
                }
                encrypt_marked_secrets_for_plugin(
                    paths,
                    plugin_id,
                    v,
                    secret_fields,
                    encrypt_enabled,
                    existing_v1,
                )?;
            }
        }
        serde_json::Value::Array(arr) => {
            for item in arr.iter_mut() {
                encrypt_marked_secrets_for_plugin(
                    paths,
                    plugin_id,
                    item,
                    secret_fields,
                    encrypt_enabled,
                    existing_v1,
                )?;
            }
        }
        _ => {}
    }
    Ok(())
}

/// 插件域隔离同步解密：优先解密 `lukit:enc:v2:`（严格绑定 plugin_id AAD），兼容历史存量 `lukit:enc:v1:`
pub fn decrypt_secrets_for_plugin(
    paths: &LukitPaths,
    plugin_id: &str,
    val: &mut serde_json::Value,
) -> LukitResult<()> {
    match val {
        serde_json::Value::String(s) => {
            if is_plugin_encrypted_value(s) && has_master_passphrase(paths) {
                *s = decrypt_plugin_secret(paths, plugin_id, s)?;
            } else if is_encrypted_value(s) && has_master_passphrase(paths) {
                *s = decrypt_secret(paths, s)?;
            }
        }
        serde_json::Value::Object(map) => {
            for v in map.values_mut() {
                decrypt_secrets_for_plugin(paths, plugin_id, v)?;
            }
        }
        serde_json::Value::Array(arr) => {
            for item in arr.iter_mut() {
                decrypt_secrets_for_plugin(paths, plugin_id, item)?;
            }
        }
        _ => {}
    }
    Ok(())
}


pub const LOCAL_ENC_PREFIX: &str = "lukit:local:v1:";

fn load_or_create_local_key(paths: &LukitPaths) -> LukitResult<[u8; KEY_LEN]> {
    let key_path = paths.root.join(".local-key");
    if let Ok(raw) = fs::read(&key_path) {
        if raw.len() == KEY_LEN {
            let mut key = [0u8; KEY_LEN];
            key.copy_from_slice(&raw);
            return Ok(key);
        }
    }
    let _ = fs::create_dir_all(&paths.root);
    let rng = SystemRandom::new();
    let mut key = [0u8; KEY_LEN];
    rng.fill(&mut key)
        .map_err(|_| LukitError::CryptoError("生成本机加密密钥失败".to_string()))?;
    let tmp_path = paths
        .root
        .join(format!(".local-key.{}.tmp", std::process::id()));
    fs::write(&tmp_path, &key)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&tmp_path, fs::Permissions::from_mode(0o600));
    }
    if let Err(err) = fs::rename(&tmp_path, &key_path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(err.into());
    }
    Ok(key)
}

/// 使用本机随机 AES-256-GCM 密钥加密本地配置凭据（不上传云端）
pub fn seal_local_secret(paths: &LukitPaths, plaintext: &str) -> LukitResult<String> {
    if plaintext.is_empty() || plaintext.starts_with(LOCAL_ENC_PREFIX) {
        return Ok(plaintext.to_string());
    }
    let key_bytes = load_or_create_local_key(paths)?;
    let rng = SystemRandom::new();
    let mut nonce_bytes = [0u8; NONCE_LEN];
    rng.fill(&mut nonce_bytes)
        .map_err(|_| LukitError::CryptoError("生成随机 Nonce 失败".to_string()))?;
    let unbound = UnboundKey::new(&AES_256_GCM, &key_bytes)
        .map_err(|_| LukitError::CryptoError("初始化本机 AES-256-GCM 密钥失败".to_string()))?;
    let key = LessSafeKey::new(unbound);
    let mut in_out = plaintext.as_bytes().to_vec();
    key.seal_in_place_append_tag(
        Nonce::assume_unique_for_key(nonce_bytes),
        Aad::empty(),
        &mut in_out,
    )
    .map_err(|_| LukitError::CryptoError("加密本机凭据失败".to_string()))?;
    let mut combined = Vec::with_capacity(NONCE_LEN + in_out.len());
    combined.extend_from_slice(&nonce_bytes);
    combined.extend_from_slice(&in_out);
    Ok(format!("{LOCAL_ENC_PREFIX}{}", STANDARD.encode(combined)))
}

/// 解密由 seal_local_secret 加密的本机配置凭据
pub fn open_local_secret(paths: &LukitPaths, stored: &str) -> String {
    let Some(b64) = stored.strip_prefix(LOCAL_ENC_PREFIX) else {
        return stored.to_string();
    };
    let Ok(key_bytes) = load_or_create_local_key(paths) else {
        return String::new();
    };
    let Ok(decoded) = STANDARD.decode(b64) else {
        return String::new();
    };
    if decoded.len() <= NONCE_LEN + AES_256_GCM.tag_len() {
        return String::new();
    }
    let Ok(unbound) = UnboundKey::new(&AES_256_GCM, &key_bytes) else {
        return String::new();
    };
    let key = LessSafeKey::new(unbound);
    let mut nonce_arr = [0u8; NONCE_LEN];
    nonce_arr.copy_from_slice(&decoded[..NONCE_LEN]);
    let mut buf = decoded[NONCE_LEN..].to_vec();
    match key.open_in_place(Nonce::assume_unique_for_key(nonce_arr), Aad::empty(), &mut buf) {
        Ok(plain) => String::from_utf8(plain.to_vec()).unwrap_or_default(),
        Err(_) => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_aes_gcm_roundtrip_and_tamper_rejection() {
        let secret = "my-super-secret-api-token-123456";
        let pass = "lukit-master-key-2026";

        let enc1 = encrypt_with_passphrase(secret, pass).expect("encrypt 1");
        let enc2 = encrypt_with_passphrase(secret, pass).expect("encrypt 2");
        assert!(is_encrypted_value(&enc1));
        assert_ne!(enc1, enc2, "random salt & nonce must yield distinct ciphertexts");

        let dec = decrypt_with_passphrase(&enc1, pass).expect("decrypt");
        assert_eq!(dec, secret);

        assert!(decrypt_with_passphrase(&enc1, "wrong-pass").is_err());
        assert!(decrypt_with_passphrase("plain-text", pass).is_err());
    }

    #[test]
    fn test_plugin_scoped_crypto_blocks_cross_plugin_and_host_decrypt() {
        let tmp = std::env::temp_dir().join(format!(
            "lukit_crypto_iso_{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&tmp);
        let paths = LukitPaths::from_root(tmp.clone());
        set_master_passphrase(&paths, "master-pass-isolation-2026").expect("set key");

        let host_enc = encrypt_secret(&paths, "host-webdav-password").expect("host enc");
        let a_enc = encrypt_plugin_secret(&paths, "plugin-a", "a-token").expect("a enc");
        assert!(a_enc.starts_with(PLUGIN_ENC_PREFIX));
        assert_eq!(
            decrypt_plugin_secret(&paths, "plugin-a", &a_enc).expect("a dec"),
            "a-token"
        );
        // 跨插件与宿主密文必须拒绝解密
        assert!(decrypt_plugin_secret(&paths, "plugin-b", &a_enc).is_err());
        assert!(decrypt_plugin_secret(&paths, "plugin-a", &host_enc).is_err());

        // 凭证库 v2 密文与插件 crypto 域隔离
        let vault_enc = encrypt_vault_secret(&paths, "plugin-a", "vault-key").expect("vault enc");
        assert!(vault_enc.starts_with(VAULT_ENC_PREFIX));
        assert_eq!(
            decrypt_vault_secret(&paths, "plugin-a", &vault_enc).expect("vault dec"),
            "vault-key"
        );
        assert!(decrypt_vault_secret(&paths, "plugin-b", &vault_enc).is_err());
        assert!(decrypt_plugin_secret(&paths, "plugin-a", &vault_enc).is_err());

        // sync.write 拒绝注入外部宿主 v1 密文与凭证库 v2 密文，正常字段使用 v2 加密并可回读
        let empty_v1 = std::collections::HashSet::new();
        let mut forged = serde_json::json!({ "stolen": host_enc });
        assert!(encrypt_marked_secrets_for_plugin(
            &paths,
            "plugin-a",
            &mut forged,
            &[],
            true,
            &empty_v1
        )
        .is_err());
        let mut forged_vault = serde_json::json!({ "stolen": vault_enc });
        assert!(encrypt_marked_secrets_for_plugin(
            &paths,
            "plugin-a",
            &mut forged_vault,
            &[],
            true,
            &empty_v1
        )
        .is_err());
        let mut sync_doc = serde_json::json!({ "apiKey": "my-secret-token", "theme": "dark" });
        encrypt_marked_secrets_for_plugin(
            &paths,
            "plugin-a",
            &mut sync_doc,
            &["apiKey".to_string()],
            true,
            &empty_v1,
        )
        .expect("sync enc");
        assert!(sync_doc["apiKey"]
            .as_str()
            .unwrap()
            .starts_with(PLUGIN_ENC_PREFIX));
        // 另一插件不可解密该 v2 同步密文
        let mut other_doc = sync_doc.clone();
        assert!(decrypt_secrets_for_plugin(&paths, "plugin-b", &mut other_doc).is_err());
        decrypt_secrets_for_plugin(&paths, "plugin-a", &mut sync_doc).expect("sync dec");
        assert_eq!(sync_doc["apiKey"], "my-secret-token");

        let _ = fs::remove_dir_all(&tmp);
    }
}
