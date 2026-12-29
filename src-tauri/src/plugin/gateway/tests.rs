use std::fs;
use serde_json::json;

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
    assert!(matches!(
        verify_plugin_permission(&paths, TEST_PLUGIN_ID, "shell.exec"),
        Err(LukitError::PermissionDenied { .. })
    ));
    let denied = dispatch_plugin_action(
        &paths,
        TEST_PLUGIN_ID,
        "shell.openExternal",
        json!({"url": "https://example.com"}),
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

#[test]
fn test_png_compression_modes_roundtrip() {
    let rgba = vec![
        255, 0, 0, 255,
        0, 255, 0, 255,
        0, 0, 255, 255,
        255, 255, 255, 128,
    ];
    for mode in [
        PngCompression::Fast,
        PngCompression::Balanced,
        PngCompression::High,
    ] {
        let bytes = rgba_to_png_bytes_with_compression(2, 2, &rgba, mode).expect("encode");
        let (w, h, decoded) = decode_png_bytes_to_rgba(&bytes).expect("decode");
        assert_eq!((w, h), (2, 2));
        assert_eq!(decoded, rgba);
    }
}

#[test]
fn test_attach_encoded_image_modes() {
    let sample = b"hello-png";
    let mut obj_data_url = serde_json::Map::new();
    system_io::attach_encoded_image(
        &mut obj_data_url,
        "image/png",
        sample,
        system_io::ImageEncoding::DataUrl,
    );
    assert!(obj_data_url.contains_key("dataUrl"));
    assert!(!obj_data_url.contains_key("base64"));

    let mut obj_base64 = serde_json::Map::new();
    system_io::attach_encoded_image(
        &mut obj_base64,
        "image/png",
        sample,
        system_io::ImageEncoding::Base64,
    );
    assert!(obj_base64.contains_key("base64"));
    assert!(!obj_base64.contains_key("dataUrl"));

    let mut obj_both = serde_json::Map::new();
    system_io::attach_encoded_image(
        &mut obj_both,
        "image/png",
        sample,
        system_io::ImageEncoding::Both,
    );
    assert!(obj_both.contains_key("dataUrl"));
    assert!(obj_both.contains_key("base64"));

    let mut obj_none = serde_json::Map::new();
    system_io::attach_encoded_image(
        &mut obj_none,
        "image/png",
        sample,
        system_io::ImageEncoding::None,
    );
    assert!(obj_none.is_empty());
}

#[test]
fn test_write_plugin_blob_bytes_persists_and_tracks_total() {
    let tmp = std::env::temp_dir().join(format!("lukit_blob_helper_test_{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    let paths = LukitPaths::from_root(tmp.clone());

    let (sz1, total1) = write_plugin_blob_bytes(&paths, TEST_PLUGIN_ID, "cap.png", b"12345")
        .expect("write blob 1");
    assert_eq!((sz1, total1), (5, 5));

    let (sz2, total2) = write_plugin_blob_bytes(&paths, TEST_PLUGIN_ID, "cap.png", b"12345678")
        .expect("overwrite blob 1");
    assert_eq!((sz2, total2), (8, 8));

    assert!(write_plugin_blob_bytes(&paths, TEST_PLUGIN_ID, "../escape.png", b"x").is_err());
    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn test_shell_exec_scoped_permission_blocks_path_and_batch_hijack() {
    let scoped = vec!["shell.exec:git".to_string()];
    assert!(is_shell_command_allowed(&scoped, "git"));
    assert!(is_shell_command_allowed(&scoped, "git.exe"));
    assert!(!is_shell_command_allowed(&scoped, "git.bat"));
    assert!(!is_shell_command_allowed(&scoped, "git.cmd"));
    assert!(!is_shell_command_allowed(&scoped, r"C:\evil\blobs\git.bat"));
    assert!(!is_shell_command_allowed(&scoped, r"C:\evil\blobs\git.exe"));
    assert!(!is_shell_command_allowed(&scoped, "./git"));
    assert!(!is_shell_command_allowed(&scoped, "../git"));

    let legacy = vec!["shell.exec".to_string()];
    assert!(is_shell_command_allowed(&legacy, "git"));
}
