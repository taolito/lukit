mod cache;
mod image_util;
mod platform;

#[cfg(test)]
#[path = "tests.rs"]
mod icon_mem_tests;

pub use cache::{
    clear_icon_mem_cache, extract_app_icon_data_uri, extract_app_icons_batch,
    prune_icon_cache_dir,
};
#[allow(unused_imports)]
pub(crate) use image_util::downscale_png_if_needed;
