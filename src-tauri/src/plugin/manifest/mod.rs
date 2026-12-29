mod loader;
mod pages;
mod schema;
#[cfg(test)]
mod tests;

#[allow(unused_imports)]
pub use loader::{
    build_indexed_items_for_manifest, build_indexed_plugins, list_installed_summaries,
    resolve_plugin_asset_url, resolve_plugin_icon_url, scan_installed_manifests,
    validate_plugin_id,
};
pub use pages::{
    build_installed_summary, find_declared_window_page, format_shortcut_target,
    format_shortcut_target_with_mode, is_safe_relative_entry, normalize_shortcut_open_mode,
    parse_shortcut_target, parse_shortcut_target_full, resolve_declared_pages,
};
#[allow(unused_imports)]
pub use schema::{
    normalize_plugin_lifecycle, normalize_seed_input_policy, InstalledPluginFeatureSummary,
    InstalledPluginPageSummary, InstalledPluginSummary, PluginAutostartSpec, PluginFeature,
    PluginFileMatchRule, PluginHeadlessActionSpec, PluginInlineProviderSpec, PluginManifest,
    PluginOverMatchRule,
    PluginPageDeclaration, PluginPageShortcutSpec, PluginSettingField, PluginSettingOption,
    PluginSidecarSpec, PluginWindowSpec,
};
