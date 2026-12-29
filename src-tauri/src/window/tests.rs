use super::*;
use crate::plugin::manifest::PluginWindowSpec;
use crate::window::plugin_windows::state::{
    clear_plugin_window_tracking, should_debounce_plugin_toggle,
};


#[test]
fn test_plugin_window_label_isolation() {
    assert_eq!(
        build_plugin_window_label("com.lukit.snap", None),
        "plugin-win-com_lukit_snap-main"
    );
    assert_eq!(
        build_plugin_window_label("clipboard-dock", Some("bar 1")),
        "plugin-win-clipboard-dock-bar_1"
    );
    assert!(build_plugin_window_label("snap", Some("overlay"))
        .starts_with(&plugin_window_prefix("snap")));
}

#[test]
fn test_compute_plugin_window_rect_modes() {
    // fullscreen-overlay 覆盖完整显示器区域（含任务栏）
    assert_eq!(
        compute_plugin_window_rect(
            "fullscreen-overlay",
            1920,
            0,
            2560,
            1440,
            1920,
            0,
            2560,
            1392,
            1.5,
            None,
            None,
            None,
            None
        ),
        (1920, 0, 2560, 1440)
    );

    // floating 默认居中
    assert_eq!(
        compute_plugin_window_rect(
            "floating",
            0,
            0,
            1920,
            1080,
            0,
            0,
            1920,
            1040,
            1.0,
            Some(800.0),
            Some(500.0),
            None,
            None
        ),
        (560, 270, 800, 500)
    );
}

#[test]
fn test_merge_plugin_window_spec_overrides_anchor_and_clears_conflicting_size() {
    let base = PluginWindowSpec {
        mode: "custom".to_string(),
        anchor: Some("right".to_string()),
        width: Some(360.0),
        height_percent: Some(92.0),
        hide_on_blur: Some(true),
        ..PluginWindowSpec::default_custom()
    };
    let ov = PluginWindowSpec {
        mode: "custom".to_string(),
        anchor: Some("bottom".to_string()),
        width_percent: Some(85.0),
        height: Some(320.0),
        ..PluginWindowSpec::default_custom()
    };
    let merged = merge_plugin_window_spec(&base, &ov);
    assert_eq!(merged.anchor.as_deref(), Some("bottom"));
    assert_eq!(merged.width_percent, Some(85.0));
    assert_eq!(merged.width, None);
    assert_eq!(merged.height, Some(320.0));
    assert_eq!(merged.height_percent, None);
    assert_eq!(merged.hide_on_blur, Some(true));
}

#[test]
fn test_show_grace_period_blocks_immediate_transient_blur() {
    mark_window_shown();
    assert!(is_within_show_grace_period());
    // 一旦拿到过前台焦点，立即结束激活宽限，确保“打开瞬间点击外部”能立刻隐藏
    mark_main_had_foreground();
    assert!(!is_within_show_grace_period());

    // 决策状态机覆盖全部边界场景：
    // 1. 刚打开已拿到前台焦点，50ms 时用户点击外部 -> 立即隐藏（不吞事件）
    assert_eq!(
        decide_unfocused_action(true, false, true, 50, 0, false),
        UnfocusedAction::Hide
    );
    // 2. 刚打开尚未拿到前台焦点、未达重试上限、未点外部、在宽限内 -> 允许补发置前激活
    assert_eq!(
        decide_unfocused_action(true, false, false, 80, 0, false),
        UnfocusedAction::RetryActivate
    );
    // 3. 刚打开但用户正在外部点击鼠标 -> 不抢回焦点，直接隐藏
    assert_eq!(
        decide_unfocused_action(true, false, false, 80, 0, true),
        UnfocusedAction::Hide
    );
    // 4. 达到重试上限或超过宽限且用户未点击外部（例如管理员窗口 UIPI 限制）-> 保持置顶可见而非静默自杀隐藏
    assert_eq!(
        decide_unfocused_action(true, false, false, 120, 3, false),
        UnfocusedAction::KeepOpen
    );
    assert_eq!(
        decide_unfocused_action(true, false, false, 500, 1, false),
        UnfocusedAction::KeepOpen
    );
    // 5. 即使处于 UIPI 保持可见状态，只要用户点击外部立即隐藏
    assert_eq!(
        decide_unfocused_action(true, false, false, 500, 3, true),
        UnfocusedAction::Hide
    );
    // 6. 窗口固定或关闭失焦隐藏 -> 保持打开
    assert_eq!(
        decide_unfocused_action(true, true, true, 50, 0, false),
        UnfocusedAction::KeepOpen
    );
    assert_eq!(
        decide_unfocused_action(false, false, true, 50, 0, false),
        UnfocusedAction::KeepOpen
    );
}

#[test]
fn start_menu_process_detection_matches_shell_hosts_only() {
    assert!(is_windows_start_menu_process_name(
        r"C:\Windows\SystemApps\Microsoft.Windows.StartMenuExperienceHost_cw5n1h2txyewy\StartMenuExperienceHost.exe"
    ));
    assert!(is_windows_start_menu_process_name("SearchHost.exe"));
    assert!(is_windows_start_menu_process_name("ShellExperienceHost.exe"));
    assert!(!is_windows_start_menu_process_name(
        r"C:\Windows\System32
otepad.exe"
    ));
    assert!(!is_windows_start_menu_process_name("SystemSettings.exe"));
}

#[test]
fn test_plugin_window_grace_and_debounce_lifecycle() {
    let label = "plugin-win-clipboard-main";
    clear_plugin_window_tracking(label);
    assert!(!is_plugin_window_within_grace(label));
    mark_plugin_window_shown(label, PLUGIN_COLD_BLUR_GRACE_MS);
    assert!(is_plugin_window_within_grace(label));
    assert!(!should_debounce_plugin_toggle(label));
    assert!(should_debounce_plugin_toggle(label));
    clear_plugin_window_tracking(label);
    assert!(!is_plugin_window_within_grace(label));
}

#[test]
fn test_main_window_pin_toggle() {
    set_main_window_pinned(true);
    assert!(is_main_window_pinned());
    set_main_window_pinned(false);
    assert!(!is_main_window_pinned());
}

#[test]
fn test_modal_dialog_guard_prevents_blur_hide() {
    let guard = enter_modal_dialog();
    assert!(is_modal_dialog_active());
    drop(guard);
    // 对话框刚关闭后仍处于短宽限期内，避免焦点交接瞬间误隐藏
    assert!(is_modal_dialog_active());
}

#[test]
fn test_validate_window_mode() {
    assert_eq!(validate_window_mode("fullscreen-overlay").unwrap(), "fullscreen-overlay");
    assert_eq!(validate_window_mode("floating").unwrap(), "floating");
    assert_eq!(validate_window_mode("custom").unwrap(), "custom");
    assert_eq!(validate_window_mode("").unwrap(), "custom");
    assert!(validate_window_mode("bottom-dock").is_err());
    assert!(validate_window_mode("modal").is_err());
}

#[test]
fn test_compute_custom_percent_and_anchor_layout() {
    // 自定义底部 60% 宽 x 30% 高 + 12px 边距
    let layout_bottom = WindowLayoutSpec {
        width_percent: Some(60.0),
        height_percent: Some(30.0),
        anchor: Some("bottom".to_string()),
        margin: Some(12.0),
        ..WindowLayoutSpec::default()
    };
    assert_eq!(
        compute_plugin_window_rect_with_layout(
            "custom", 0, 0, 2000, 1100, 0, 0, 2000, 1000, 1.0, &layout_bottom, None
        ),
        (400, 688, 1200, 300)
    );

    // 右上角固定像素 400x300 + 16px 边距
    let layout_tr = WindowLayoutSpec {
        width: Some(400.0),
        height: Some(300.0),
        anchor: Some("top-right".to_string()),
        margin: Some(16.0),
        ..WindowLayoutSpec::default()
    };
    assert_eq!(
        compute_plugin_window_rect_with_layout(
            "custom", 0, 0, 1920, 1080, 0, 0, 1920, 1040, 1.0, &layout_tr, None
        ),
        (1504, 16, 400, 300)
    );

    // 相对百分比位置 xPercent=100, yPercent=50（右侧垂直居中）
    let layout_pct = WindowLayoutSpec {
        width_percent: Some(25.0),
        height_percent: Some(50.0),
        x_percent: Some(100.0),
        y_percent: Some(50.0),
        ..WindowLayoutSpec::default()
    };
    assert_eq!(
        compute_plugin_window_rect_with_layout(
            "custom", 0, 0, 2000, 1000, 0, 0, 2000, 1000, 1.0, &layout_pct, None
        ),
        (1500, 250, 500, 500)
    );

    // 鼠标位置锚点 cursor：常规位置 + 偏移
    let layout_cursor = WindowLayoutSpec {
        width: Some(300.0),
        height: Some(200.0),
        anchor: Some("cursor".to_string()),
        offset_x: Some(12.0),
        offset_y: Some(12.0),
        margin: Some(12.0),
        ..WindowLayoutSpec::default()
    };
    assert_eq!(
        compute_plugin_window_rect_with_layout(
            "custom", 0, 0, 1920, 1080, 0, 0, 1920, 1040, 1.0, &layout_cursor, Some((600, 400))
        ),
        (612, 412, 300, 200)
    );

    // 鼠标靠近右下角时自动夹紧在工作区内（不溢出屏幕）
    assert_eq!(
        compute_plugin_window_rect_with_layout(
            "custom", 0, 0, 1920, 1080, 0, 0, 1920, 1040, 1.0, &layout_cursor, Some((1880, 1000))
        ),
        (1608, 828, 300, 200)
    );
}
