//! 模块化的本地媒体与目录能力底座：
//! - `grant_store`: 会话级目录/文件作用域授权与令牌校验
//! - `protocol`: `lukitmedia://` 异步协议、Range 分段、真 LRU 缓存、并发限流与 Single-Flight 去重
//! - `dir_watch`: 自然排序目录枚举与原生文件系统监听（Windows 内核通知 + 轮询兜底）
//! - `providers`: 可扩展媒体内容 Provider 层（当前内置图片元数据与缩放）

pub mod dir_watch;
pub mod grant_store;
pub mod protocol;
pub mod providers;

#[allow(unused_imports)]
pub use dir_watch::{
    list_dir_entries, natural_cmp, start_dir_watcher, stop_all_dir_watchers, stop_dir_watcher,
    DirEntryItem, EVENT_FS_DIR_CHANGED,
};
#[allow(unused_imports)]
pub use grant_store::{
    clear_plugin_media_scope, get_session_token, grant_dir, grant_file_with_sibling_dir,
    revoke_dir, verify_path_authorized,
};
pub use protocol::{
    build_media_file_url, build_media_thumb_url, clear_all_thumb_cache,
    handle_lukit_media_request_async,
};
#[allow(unused_imports)]
pub use providers::{extract_image_metadata, provider_for_ext, ImageMediaProvider, MediaProvider};

#[cfg(test)]
mod tests {
    use std::fs;
    use std::time::UNIX_EPOCH;

    use super::*;

    #[test]
    fn test_natural_cmp() {
        let mut list = vec!["img10.png", "img2.png", "img1.png", "Img20.png", "a.png"];
        list.sort_by(|a, b| natural_cmp(a, b));
        assert_eq!(list, vec!["a.png", "img1.png", "img2.png", "img10.png", "Img20.png"]);
    }

    #[test]
    fn test_scope_grant_and_metadata_png() {
        let tmp = std::env::temp_dir().join(format!(
            "lukit-media-scope-test-{}",
            std::time::SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&tmp).unwrap();
        let img1 = tmp.join("a2.png");
        let img2 = tmp.join("a10.png");
        let png_bytes = super::super::system_io::rgba_to_png_bytes(4, 3, &vec![255u8; 4 * 3 * 4]).unwrap();
        fs::write(&img1, &png_bytes).unwrap();
        fs::write(&img2, &png_bytes).unwrap();

        let tok = grant_file_with_sibling_dir("test-viewer", &img1).unwrap();
        assert!(!tok.is_empty());
        assert!(verify_path_authorized("test-viewer", &img2.to_string_lossy()).is_ok());

        let (_, entries) = list_dir_entries(
            "test-viewer",
            &tmp.to_string_lossy(),
            &["png".to_string()],
            "name",
            false,
            true,
            128,
        )
        .unwrap();
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].name, "a2.png");
        assert_eq!(entries[1].name, "a10.png");
        assert!(entries[0].file_url.as_deref().unwrap().contains("token="));

        let meta = extract_image_metadata(&img1).unwrap();
        assert_eq!(meta["format"], "PNG");
        assert_eq!(meta["width"], 4);
        assert_eq!(meta["height"], 3);

        clear_plugin_media_scope("test-viewer");
        let _ = fs::remove_dir_all(&tmp);
    }
}
