mod connection_test;
mod merge;
mod plugin_data;
mod types;
mod webdav;

#[cfg(test)]
mod tests;

pub use connection_test::{test_sync_connection, SyncConnectionTestResult};

#[allow(unused_imports)]
pub use merge::merge_sync_bundles;
#[allow(unused_imports)]
pub use plugin_data::{
    auto_install_missing_plugins, collect_all_plugin_sync_data, delete_plugin_sync_data,
    plugin_sync_used_bytes, read_plugin_sync_data, restore_all_plugin_sync_data,
    write_plugin_sync_data,
};
#[allow(unused_imports)]
pub use types::{
    compute_bundle_content_hash, load_sync_base, max_plugin_sync_bytes, save_sync_base,
    SyncBundle, SyncReport, SyncableAppConfig, DEFAULT_MAX_PLUGIN_SYNC_KB, MAX_PLUGIN_SYNC_KB,
    MIN_PLUGIN_SYNC_KB,
};
#[allow(unused_imports)]
pub use webdav::{
    pull_sync_bundle, push_sync_bundle, resolve_remote_urls, sanitize_sync_folder,
    smart_sync_bundle,
};
