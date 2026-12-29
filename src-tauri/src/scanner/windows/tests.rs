use super::apps_folder::build_apps_folder_win32_app;
use super::shortcuts::strip_lnk_suffix;
use super::uwp::{build_uwp_scanned_app, extract_manifest_logo_relpath};

#[test]
fn builds_uwp_scanned_app_from_com_fields() {
    let app = build_uwp_scanned_app(
        "终端",
        "Microsoft.WindowsTerminal_8wekyb3d8bbwe!App",
        None,
    )
    .expect("should build valid UWP app");
    assert_eq!(app.name, "终端");
    assert_eq!(
        app.exec,
        r"shell:AppsFolder\Microsoft.WindowsTerminal_8wekyb3d8bbwe!App"
    );
    assert!(app.aliases.iter().any(|a| a == "wt"));
    assert!(app.aliases.iter().any(|a| a == "Windows Terminal"));
    assert!(
        build_uwp_scanned_app("卸载终端", "Microsoft.WindowsTerminal_8wekyb3d8bbwe!App", None)
            .is_none()
    );
    assert!(build_uwp_scanned_app("普通应用", "NoBangAppId", None).is_none());
}

#[test]
fn builds_win32_apps_folder_system_tool() {
    let app = build_apps_folder_win32_app(
        "磁盘清理",
        r"{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}\cleanmgr.exe",
        None,
    )
    .expect("should build Disk Cleanup from AppsFolder");
    assert_eq!(app.name, "磁盘清理");
    assert_eq!(strip_lnk_suffix("终端"), "终端");
    assert_eq!(strip_lnk_suffix("记事本"), "记事本");
    assert_eq!(strip_lnk_suffix("磁盘清理"), "磁盘清理");
    assert_eq!(strip_lnk_suffix("磁盘清理.LNK"), "磁盘清理");
    assert_eq!(strip_lnk_suffix("Disk Cleanup.lnk"), "Disk Cleanup");
    assert!(app.aliases.iter().any(|a| a.eq_ignore_ascii_case("cleanmgr")));
    assert!(app
        .icon_path
        .as_deref()
        .unwrap_or("")
        .to_ascii_lowercase()
        .ends_with(r"\system32\cleanmgr.exe"));
    assert!(build_apps_folder_win32_app("官网", "https://example.com", None).is_none());
    assert!(build_apps_folder_win32_app("卸载应用", r"C:\foo\unins000.exe", None).is_none());
}

#[test]
fn extracts_logo_from_appx_manifest() {
    let xml = r#"
            <Package>
              <Applications>
                <Application Id="App" Executable="WindowsTerminal.exe">
                  <uap:VisualElements DisplayName="终端" Square150x150Logo="Images\Square150x150Logo.png" Square44x44Logo="Images\Square44x44Logo.png" />
                </Application>
              </Applications>
            </Package>
        "#;
    let logo = extract_manifest_logo_relpath(xml, "App");
    assert_eq!(logo.as_deref(), Some(r"Images\Square44x44Logo.png"));
}
