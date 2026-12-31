mod appearance;
mod hit_region;
mod init_script;
mod lifecycle;
mod outside_click;
pub(in crate::window) mod state;
mod taskbar;

pub use outside_click::stop_no_activate_blur_watcher;
pub(in crate::window) use outside_click::{
    register_no_activate_blur_watch, unregister_no_activate_blur_watch,
};

pub use appearance::{
    broadcast_theme_changed, get_plugin_window_pinned, post_message_to_plugin_window,
    set_plugin_window_always_on_top, set_plugin_window_exclude_from_capture,
    set_plugin_window_ignore_cursor_events, set_plugin_window_opacity, set_plugin_window_pinned,
    start_plugin_window_dragging,
};
pub use hit_region::{
    set_plugin_window_hit_test_rects, HitCoordSpace, HitTestRect,
};
pub use lifecycle::{
    close_plugin_windows, hide_plugin_window, invalidate_plugin_runtime, list_plugin_windows,
    open_plugin_window, set_plugin_window_bounds, toggle_plugin_window_for_manifest,
    toggle_plugin_window_for_manifest_with_params,
};
#[allow(unused_imports)]
pub use state::{
    broadcast_clipboard_changed, dispatch_plugin_window_message, focus_plugin_window_by_label,
    get_plugin_window_bounds, is_plugin_window_within_grace, mark_plugin_window_shown,
    resolve_plugin_window_owner, set_plugin_window_above_taskbar, PLUGIN_COLD_BLUR_GRACE_MS,
    PLUGIN_WARM_BLUR_GRACE_MS,
};

pub(crate) use appearance::resolve_owned_plugin_window;
pub(in crate::window) use lifecycle::snapshot_window_info;
pub(in crate::window) use state::{is_plugin_window_in_taskbar, plugin_blur_map};
