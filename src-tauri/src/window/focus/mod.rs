mod foreground;
mod start_menu;
mod state;
mod watchdog;

pub use foreground::{
    capture_external_foreground_window, force_activate_window, is_window_foreground_or_owned,
    restore_external_foreground_window, wait_for_external_foreground,
};
#[allow(unused_imports)]
pub use start_menu::{dismiss_windows_start_menu_if_open, is_windows_start_menu_process_name};
#[cfg(target_os = "windows")]
pub use state::active_dialog_owner_hwnd;
#[allow(unused_imports)]
pub use state::{
    current_main_show_gen, decide_unfocused_action, elapsed_since_shown_ms, enter_modal_dialog,
    extend_modal_dialog_grace, is_main_window_pinned, is_modal_dialog_active,
    is_within_show_grace_period, main_had_foreground, mark_main_had_foreground, mark_window_shown,
    set_main_window_pinned, take_main_window_pinned, ModalDialogGuard, UnfocusedAction,
    SHOW_BLUR_GRACE_MS,
};
pub use watchdog::{schedule_main_blur_hide, spawn_main_foreground_watchdog};

pub(crate) use state::pinned_plugin_set;
pub(crate) use watchdog::ensure_pinned_foreground_tracker;
pub(super) use state::BLUR_CONFIRM_DELAY_MS;
