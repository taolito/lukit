mod authorized_fs;
mod capture;
mod dxgi_capture;
mod file_dialog;
mod image_codec;
mod input_sim;
mod selection;
mod uia_snapshot;
mod watchers;
mod window_inspect;

pub use image_codec::{
    decode_image_base64_to_rgba, decode_png_bytes_to_rgba, rgba_to_png_base64, rgba_to_png_bytes,
    rgba_to_png_bytes_with_compression, PngCompression,
};
#[allow(unused_imports)]
pub use watchers::{
    get_fullscreen_state, get_taskbar_appearance, get_taskbar_rect, start_fullscreen_watcher,
    start_system_event_watchers, FullscreenStateInfo, RectBox, TaskbarAppearanceInfo,
    TaskbarRectInfo, EVENT_DISPLAY_CHANGED, EVENT_FULLSCREEN_CHANGED, EVENT_POWER_EVENT,
};

pub(crate) use file_dialog::{open_external_url, pick_open_file, FileDialogFilter};

pub(in crate::plugin::gateway) use authorized_fs::{
    list_authorized_dirs, register_authorized_dir, register_save_target, revoke_authorized_dir,
    take_save_target, write_file_in_authorized_dir,
};
pub(in crate::plugin::gateway) use capture::{
    capture_screen_png_bytes, capture_screen_raw_rgba_bytes, parse_capture_format,
    parse_capture_region, CaptureFormat, CaptureRegion,
};
pub(in crate::plugin::gateway) use file_dialog::{
    dir_total_bytes, parse_filters, pick_directory, pick_save_file, reveal_in_explorer,
    write_bytes_atomic,
};
pub(in crate::plugin::gateway) use image_codec::{
    attach_encoded_image, parse_frame_crop_region, parse_image_encoding, parse_png_compression,
    resolve_frame_png_bytes, resolve_frame_rgba, strip_base64_prefix, FrameCropRegion,
    ImageEncoding,
};
pub(in crate::plugin::gateway) use input_sim::{
    hide_windows_on_main_thread_sync, restore_external_foreground_on_main_thread_sync,
    simulate_mouse_wheel, simulate_paste,
};
pub(in crate::plugin::gateway) use uia_snapshot::{
    capture_ui_tree_snapshot, UiTreeSnapshotOptions,
};
pub(in crate::plugin::gateway) use window_inspect::{
    inspect_element_at, list_desktop_windows, InspectElementOptions,
};

pub(in crate::plugin::gateway) use selection::{read_selection, SelectionReadOptions};
