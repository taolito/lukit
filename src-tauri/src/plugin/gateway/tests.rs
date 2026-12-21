use super::*;
use crate::config::ensure_default_files;

const TEST_PLUGIN_ID: &str = "demo-plugin";

fn seed_test_plugin(paths: &LukitPaths) {
    let dir = paths.plugin_dir(TEST_PLUGIN_ID);
    fs::create_dir_all(&dir).expect("create test plugin dir");
    fs::write(
        dir.join("manifest.json"),
        r#"{"id":"demo-plugin","name":"Demo","version":"0.1.0","entry":"index.html","permissions":["clipboard.read","fs.read","fs.write"],"features":[]}"#,
    )
    .expect("write test manifest");
    crate::config::save_enabled_plugins(paths, &[TEST_PLUGIN_ID.to_string()])
        .expect("save enabled plugins");
}

#[test]
fn test_permission_gateway_allows_and_denies() {
    let tmp = std::env::temp_dir().join(format!("lukit_gw_test_{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    let paths = LukitPaths::from_root(tmp.clone());

    ensure_default_files(&paths).expect("defaults");
    seed_test_plugin(&paths);

    assert!(verify_plugin_permission(&paths, TEST_PLUGIN_ID, "clipboard.read").is_ok());
    let denied = dispatch_plugin_action(
        &paths,
        TEST_PLUGIN_ID,
        "shell.exec",
        json!({"command": "echo", "args": ["hi"]}),
    );
    assert!(matches!(denied, Err(LukitError::PermissionDenied { .. })));

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn test_plugin_private_data_read_write() {
    let tmp = std::env::temp_dir().join(format!("lukit_fs_gw_test_{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    let paths = LukitPaths::from_root(tmp.clone());

    ensure_default_files(&paths).expect("defaults");
    seed_test_plugin(&paths);

    dispatch_plugin_action(
        &paths,
        TEST_PLUGIN_ID,
        "fs.write",
        json!({ "data": { "indent": 4 } }),
    )
    .expect("write data.json");

    let read_back = dispatch_plugin_action(
        &paths,
        TEST_PLUGIN_ID,
        "fs.read",
        json!({}),
    )
    .expect("read data.json");
    assert_eq!(read_back.get("indent").and_then(|v| v.as_u64()), Some(4));

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn test_http_domain_allowlist() {
    let perms = vec![
        "http.fetch:api.deepl.com".to_string(),
        "http.fetch:*.github.com".to_string(),
    ];
    assert!(is_http_host_allowed(&perms, "api.deepl.com"));
    assert!(is_http_host_allowed(&perms, "API.DEEPL.COM"));
    assert!(is_http_host_allowed(&perms, "raw.github.com"));
    assert!(is_http_host_allowed(&perms, "api.github.com"));
    assert!(!is_http_host_allowed(&perms, "github.com"));
    assert!(!is_http_host_allowed(&perms, "evilgithub.com"));
    assert!(!is_http_host_allowed(&perms, "evil.com"));
}

#[test]
fn test_validate_external_url() {
    assert!(validate_external_url("https://github.com/taolito/lukit").is_ok());
    assert!(validate_external_url("http://example.com").is_ok());
    assert!(validate_external_url("mailto:test@example.com").is_ok());
    assert!(validate_external_url("file:///etc/passwd").is_err());
    assert!(validate_external_url("javascript:alert(1)").is_err());
}

#[test]
fn test_validate_blob_key() {
    assert!(validate_blob_key("thumb_01.png").is_ok());
    assert!(validate_blob_key("cache-v2.bin").is_ok());
    assert!(validate_blob_key("../secret").is_err());
    assert!(validate_blob_key("a/b.png").is_err());
    assert!(validate_blob_key(".hidden").is_err());
    assert!(validate_blob_key("").is_err());
}

#[test]
fn test_png_base64_rgba_roundtrip() {
    let rgba = vec![
        255, 0, 0, 255,
        0, 255, 0, 255,
        0, 0, 255, 255,
        255, 255, 255, 128,
    ];
    let b64 = rgba_to_png_base64(2, 2, &rgba).expect("encode");
    let (w, h, decoded) =
        decode_image_base64_to_rgba(&format!("data:image/png;base64,{b64}")).expect("decode");
    assert_eq!((w, h), (2, 2));
    assert_eq!(decoded, rgba);
}
