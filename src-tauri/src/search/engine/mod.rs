mod builtins;
mod matcher;
mod types;
#[cfg(test)]
mod tests;

pub use builtins::builtin_items;
pub use matcher::SearchEngine;
#[allow(unused_imports)]
pub use types::{
    item_matches_attachment, matches_single_file_rule, CompiledOverRule, IndexedItem,
    InlinePreview, ItemCategory, SearchAttachmentContext, SearchItem, SearchOptions, SearchResult,
    SearchRuntimeCache, SearchableTarget, CUSTOM_APP_ID_PREFIX,
};
