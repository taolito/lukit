mod native;
mod store;
mod types;
mod watcher;
#[cfg(test)]
mod tests;

#[allow(unused_imports)]
pub use native::{
    capture_system_clipboard, image_mime_for_ext, load_local_image_preview,
    read_clipboard_files_native, read_clipboard_image_native, try_read_clipboard_files_native,
    write_clipboard_files_native, ImagePreviewData,
};
pub use store::ClipboardHistoryStore;
#[allow(unused_imports)]
pub use types::{
    ClipboardAttachment, ClipboardCapture, ClipboardFileEntry, ClipboardHistoryItem,
    ClipboardReadOutcome,
};
#[allow(unused_imports)]
pub use watcher::{
    spawn_clipboard_watcher, suppress_clipboard_watcher, ClipboardWatcherSuppressGuard,
};
