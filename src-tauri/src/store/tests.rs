use std::fs;
use std::io::{Cursor, Write};

use sha2::{Digest, Sha256};
use zip::write::SimpleFileOptions;
use zip::ZipWriter;

use super::*;
use crate::paths::LukitPaths;

fn build_test_zip(entries: &[(&str, &str)]) -> Vec<u8> {
    let mut cursor = Cursor::new(Vec::new());
    {
        let mut writer = ZipWriter::new(&mut cursor);
        let options = SimpleFileOptions::default();
        for (name, content) in entries {
            writer.start_file(*name, options).expect("start file");
            writer.write_all(content.as_bytes()).expect("write");
        }
        writer.finish().expect("finish zip");
    }
    cursor.into_inner()
}

#[test]
fn test_sha256_verification_pass_and_fail() {
    let data = b"lukit-plugin-archive";
    let expected = hex::encode(Sha256::digest(data));
    assert!(verify_sha256(data, &expected).is_ok());
    assert!(verify_sha256(data, &expected.to_uppercase()).is_ok());
    assert!(verify_sha256(b"tampered", &expected).is_err());
}

#[test]
fn test_atomic_zip_extract_and_zip_slip_protection() {
    let tmp = std::env::temp_dir().join(format!("lukit_zip_test_{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    let paths = LukitPaths::from_root(tmp.clone());

    let manifest_json = r#"{
        "id": "demo-tool",
        "name": "Demo Tool",
        "version": "1.0.0",
        "description": "Test plugin",
        "author": "taolito",
        "permissions": ["clipboard.read"],
        "features": [{"code": "open", "explain": "打开演示工具", "cmds": ["demo"]}]
    }"#;

    let valid_zip = build_test_zip(&[
        ("manifest.json", manifest_json),
        ("main.js", "console.log('ok');"),
    ]);
    let manifest =
        install_plugin_from_zip_bytes(&paths, "demo-tool", &valid_zip).expect("install ok");
    assert_eq!(manifest.id, "demo-tool");
    assert!(paths.plugin_dir("demo-tool").join("main.js").exists());

    // Zip Slip 攻击包必须被拒绝
    let evil_zip = build_test_zip(&[
        ("../escape.txt", "pwned"),
        ("manifest.json", manifest_json),
    ]);
    assert!(install_plugin_from_zip_bytes(&paths, "demo-tool", &evil_zip).is_err());

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn test_store_plugin_entry_minimal_fields() {
    let legacy_json = r#"{
        "id": "legacy-tool",
        "name": "Legacy Tool",
        "version": "1.0.0",
        "description": "Old format",
        "author": "taolito",
        "downloadUrl": "https://example.com/a.zip",
        "sha256": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
        "permissions": ["clipboard.read"]
    }"#;
    let legacy: StorePluginEntry = serde_json::from_str(legacy_json).expect("parse legacy");
    assert_eq!(legacy.id, "legacy-tool");
    assert!(legacy.category.is_none());
    assert!(legacy.size.is_none());
    assert!(legacy.cmds.is_empty());
    assert!(legacy.regex_cmds.is_empty());
    assert!(legacy.detail_description.is_none());

    let extended_json = r#"{
        "id": "json-formatter",
        "name": "JSON 格式化",
        "version": "1.2.0",
        "description": "快捷校验与格式化 JSON",
        "author": "taolito",
        "downloadUrl": "https://example.com/json.zip",
        "sha256": "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
        "permissions": ["clipboard.read", "clipboard.write"],
        "category": "dev",
        "size": "18 KB",
        "cmds": ["json", "format"],
        "regexCmds": ["^\\s*[\\{\\[].*[\\}\\]]\\s*$"],
        "detailDescription": "支持一键美化、压缩与语法错误定位。",
        "detailPath": "details/json-formatter.json",
        "screenshotThumbs": ["assets/media/json-formatter/shot-1-thumb.webp"]
    }"#;
    let ext: StorePluginEntry = serde_json::from_str(extended_json).expect("parse extended");
    assert_eq!(ext.category.as_deref(), Some("dev"));
    assert_eq!(ext.size.as_deref(), Some("18 KB"));
    assert_eq!(ext.cmds, vec!["json", "format"]);
    assert_eq!(ext.regex_cmds.len(), 1);
    assert!(ext.detail_description.is_some());
    assert_eq!(ext.detail_path.as_deref(), Some("details/json-formatter.json"));
    assert_eq!(ext.screenshot_thumbs.len(), 1);
}

#[test]
fn test_is_newer_version_semver() {
    assert!(is_newer_version("0.2.5", "0.2.4"));
    assert!(is_newer_version("v0.2.5", "0.2.4"));
    assert!(is_newer_version("0.2.10", "0.2.9"));
    assert!(is_newer_version("1.0.0", "0.9.9"));
    assert!(is_newer_version("0.2.5", "0.2.5-beta.1"));
    assert!(!is_newer_version("0.2.4", "0.2.4"));
    assert!(!is_newer_version("0.2.4", "0.2.5"));
    assert!(!is_newer_version("0.2.5-beta.1", "0.2.5"));
    assert!(!is_newer_version("", "0.2.4"));
}

#[test]
fn test_import_local_plugin_zip_and_upgrade_preserves_data() {
    let tmp = std::env::temp_dir().join(format!("lukit_local_import_{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    let paths = LukitPaths::from_root(tmp.clone());

    let v1_zip = build_test_zip(&[
        (
            "my-local-pkg/manifest.json",
            r#"{"id":"local-qr","name":"Local QR","version":"1.0.0","entry":"index.html"}"#,
        ),
        ("my-local-pkg/index.html", "<h1>v1</h1>"),
    ]);

    let (m1, upgraded1) =
        install_local_plugin_from_zip_bytes(&paths, None, &v1_zip).expect("import v1");
    assert_eq!(m1.id, "local-qr");
    assert!(!upgraded1);

    fs::write(paths.plugin_dir("local-qr").join("data.json"), r#"{"size":320}"#)
        .expect("write user data");

    let v2_zip = build_test_zip(&[
        (
            "manifest.json",
            r#"{"id":"local-qr","name":"Local QR","version":"1.1.0","entry":"index.html"}"#,
        ),
        ("index.html", "<h1>v2</h1>"),
    ]);

    let (m2, upgraded2) =
        install_local_plugin_from_zip_bytes(&paths, None, &v2_zip).expect("import v2");
    assert_eq!(m2.version, "1.1.0");
    assert!(upgraded2);
    let preserved = fs::read_to_string(paths.plugin_dir("local-qr").join("data.json"))
        .expect("preserved data.json");
    assert!(preserved.contains("320"));

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn test_min_host_version_compatibility_and_import_guard() {
    assert!(is_host_version_compatible("0.2.56", None));
    assert!(is_host_version_compatible("0.2.56", Some("")));
    assert!(is_host_version_compatible("0.2.56", Some("0.2.50")));
    assert!(is_host_version_compatible("0.2.56", Some("0.2.56")));
    assert!(!is_host_version_compatible("0.2.56", Some("0.3.0")));
    assert!(!is_host_version_compatible("0.2.56", Some("99.0.0")));

    let tmp = std::env::temp_dir().join(format!("lukit_min_host_{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    let paths = LukitPaths::from_root(tmp.clone());
    let future_zip = build_test_zip(&[
        (
            "manifest.json",
            r#"{"id":"future-tool","name":"Future Tool","version":"1.0.0","minHostVersion":"99.0.0","entry":"index.html"}"#,
        ),
        ("index.html", "<h1>future</h1>"),
    ]);
    let err = install_local_plugin_from_zip_bytes(&paths, None, &future_zip)
        .expect_err("should reject incompatible minHostVersion");
    assert!(err.to_string().contains("99.0.0"));
    let _ = fs::remove_dir_all(&tmp);
}
