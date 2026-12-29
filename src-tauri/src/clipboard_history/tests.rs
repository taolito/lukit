use std::fs;

use super::types::{
    check_and_consume_attachment, hash_clipboard_files, hash_clipboard_text, note_observed_hash,
    AutoFillClipboardState,
};
use super::*;
use crate::paths::LukitPaths;
use crate::plugin::gateway::rgba_to_png_bytes;

#[test]
fn test_clipboard_history_text_pin_search_and_clear() {
    let tmp = std::env::temp_dir().join(format!("lukit_cb_hist_{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    let paths = LukitPaths::from_root(tmp.clone());
    let store = ClipboardHistoryStore::load_or_init(paths);

    let a = store.record_text("hello lukit").unwrap().unwrap();
    let b = store.record_text("second entry").unwrap().unwrap();
    // 去重校验
    let a_dup = store.record_text("hello lukit").unwrap().unwrap();
    assert_eq!(a.id, a_dup.id);

    let (all, total) = store.list(10, 0, None).unwrap();
    assert_eq!(total, 2);
    assert_eq!(all.len(), 2);

    store.set_pinned(&b.id, true).unwrap();
    let hits = store.search("lukit", 10).unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].id, a.id);

    // 清空未置顶条目
    let removed = store.clear(false).unwrap();
    assert_eq!(removed, 1);
    let (remaining, _) = store.list(10, 0, None).unwrap();
    assert_eq!(remaining.len(), 1);
    assert_eq!(remaining[0].id, b.id);

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn test_clipboard_history_files_record_dedup_and_search() {
    let tmp = std::env::temp_dir().join(format!("lukit_cb_files_{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    let paths = LukitPaths::from_root(tmp.clone());
    let store = ClipboardHistoryStore::load_or_init(paths);

    let files = vec![
        ClipboardFileEntry::from_path(r"C:\docs\quarterly_report.pdf"),
        ClipboardFileEntry::from_path(r"C:\docs\budget.xlsx"),
    ];
    let item = store.record_files(files.clone()).unwrap().unwrap();
    assert_eq!(item.kind, "files");
    assert_eq!(item.files.len(), 2);
    assert_eq!(item.preview, "quarterly_report.pdf 等 2 个文件");

    // 相同文件列表去重
    let dup = store.record_files(files).unwrap().unwrap();
    assert_eq!(item.id, dup.id);

    // 按扩展名与文件名检索
    let hits = store.search("xlsx", 10).unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].id, item.id);

    let (only_files, total) = store.list(10, 0, Some("files")).unwrap();
    assert_eq!(total, 1);
    assert_eq!(only_files[0].id, item.id);

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn test_clipboard_image_thumbnail_generation() {
    let tmp = std::env::temp_dir().join(format!("lukit_cb_thumb_{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    let paths = LukitPaths::from_root(tmp.clone());
    let store = ClipboardHistoryStore::load_or_init(paths.clone());

    let (w, h) = (560u32, 280u32);
    let rgba = vec![128u8; (w * h * 4) as usize];
    let png_bytes = rgba_to_png_bytes(w, h, &rgba).unwrap();
    let item = store
        .record_png_image(w, h, &png_bytes, Some(&rgba))
        .unwrap()
        .unwrap();
    assert!(item.thumb_file.is_some());
    let thumb_path = paths
        .clipboard_history_images_dir()
        .join(item.thumb_file.as_ref().unwrap());
    assert!(thumb_path.exists());
    let (_, _, thumb_bytes) = store.get_image_bytes(&item.id, true).unwrap();
    let (_, _, full_bytes) = store.get_image_bytes(&item.id, false).unwrap();
    assert!(thumb_bytes.len() <= full_bytes.len());

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn test_auto_fill_clipboard_consume_once_per_copy() {
    let mut state = AutoFillClipboardState::default();
    // 启动前陈旧内容种子化：首次打开不应被陈旧剪贴板干扰
    let old_hash = hash_clipboard_text("stale pre-launch text");
    note_observed_hash(&mut state, old_hash.clone(), 1_000, true);
    assert_eq!(
        check_and_consume_attachment(&mut state, 9, Some((old_hash, "stale pre-launch text")), 5_000, 180),
        None
    );

    // 复制新文本/文件/图片并在 3 分钟内打开应返回
    let h1 = hash_clipboard_text("hello world");
    note_observed_hash(&mut state, h1.clone(), 10_000, false);
    assert_eq!(
        check_and_consume_attachment(&mut state, 10, Some((h1.clone(), "hello world")), 40_000, 180),
        Some("hello world")
    );
    // 再次打开未复制新内容，返回 None
    assert_eq!(
        check_and_consume_attachment(&mut state, 10, Some((h1, "hello world")), 45_000, 180),
        None
    );
    // 超过时间窗口（>180s）的复制内容直接忽略
    let h_exp = hash_clipboard_text("expired copy");
    note_observed_hash(&mut state, h_exp.clone(), 100_000, false);
    assert_eq!(
        check_and_consume_attachment(&mut state, 11, Some((h_exp, "expired copy")), 300_000, 180),
        None
    );
    // 时间窗口为 0（关闭功能）时直接忽略
    let h_off = hash_clipboard_text("disabled copy");
    note_observed_hash(&mut state, h_off.clone(), 310_000, false);
    assert_eq!(
        check_and_consume_attachment(&mut state, 12, Some((h_off, "disabled copy")), 311_000, 0),
        None
    );
    // 复制新文件后立即打开（早于轮询）也应返回
    let files = vec![ClipboardFileEntry::from_path("C:\\docs\\report.pdf")];
    let h_files = hash_clipboard_files(&files);
    assert_eq!(
        check_and_consume_attachment(&mut state, 13, Some((h_files.clone(), files.clone())), 320_000, 180),
        Some(files)
    );
    // 空剪贴板清空上次已消费哈希
    assert_eq!(
        check_and_consume_attachment::<&str>(&mut state, 14, None, 325_000, 180),
        None
    );
    // 之后在有效时间内重新复制原内容应再次触发
    note_observed_hash(&mut state, h_files.clone(), 330_000, false);
    assert_eq!(
        check_and_consume_attachment(&mut state, 15, Some((h_files, "pdf-re-copied")), 335_000, 180),
        Some("pdf-re-copied")
    );
}
