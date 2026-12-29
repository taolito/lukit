pub mod media_cache;
pub mod runtimes;

mod catalog;
mod cdn;
mod installer;
mod types;
#[cfg(test)]
mod tests;

#[allow(unused_imports)]
pub use catalog::{
    fetch_default_store_catalog, fetch_store_plugin_detail, spawn_auto_update_plugins_if_enabled,
    spawn_store_catalog_prewarm, trigger_auto_update_from_cache,
};
pub(crate) use cdn::{fetch_from_cdn_race, shared_http_client, CdnFetchOutcome};
pub(crate) use installer::{
    build_download_candidates, is_safe_https_download_url, remove_dir_all_with_retry,
    rename_dir_with_retry,
};
#[cfg(test)]
pub use installer::install_plugin_from_zip_bytes;
#[allow(unused_imports)]
pub use installer::{
    download_and_install_plugin, install_local_plugin_from_zip_bytes, verify_sha256,
};
#[allow(unused_imports)]
pub use types::{
    ensure_host_version_compatible, is_host_version_compatible, is_newer_version,
    AutoUpdatedPluginInfo, PluginInstallProgressEvent, StoreCatalogResponse, StoreFetchError,
    StorePluginDetail, StorePluginEntry, StorePluginView, DEFAULT_STORE_NAME,
    EVENT_PLUGINS_AUTO_UPDATED, EVENT_PLUGIN_INSTALL_PROGRESS, EVENT_STORE_CATALOG_UPDATED,
};
