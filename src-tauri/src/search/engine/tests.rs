use super::*;
use crate::clipboard_history::ClipboardFileEntry;
use crate::config::{CustomAppEntry, CustomRegexRule};
use crate::plugin::manifest::{PluginFileMatchRule, PluginOverMatchRule};
use crate::scanner::ScannedApp;

#[test]
fn test_pinyin_acronym_and_apps_first_search() {
    let mut engine = SearchEngine::new(builtin_items());
    let apps = vec![
        ScannedApp {
            id: "app:wechat".into(),
            name: "微信".into(),
            exec: "/usr/bin/wechat".into(),
            args: Vec::new(),
            working_dir: None,
            icon_path: None,
            description: "即时通讯".into(),
            aliases: vec!["WeChat".into()],
        },
        ScannedApp {
            id: "app:vscode".into(),
            name: "Visual Studio Code".into(),
            exec: "/usr/bin/code".into(),
            args: Vec::new(),
            working_dir: None,
            icon_path: None,
            description: "代码编辑器".into(),
            aliases: vec!["vscode".into()],
        },
    ];

    let indexed = SearchEngine::build_indexed_apps(apps);
    engine.merge_indexed_apps(indexed);

    let wx = engine.search("wx", 5);
    assert_eq!(wx.first().map(|r| r.item.id.as_str()), Some("app:wechat"));

    let weixin = engine.search("weixin", 5);
    assert_eq!(
        weixin.first().map(|r| r.item.id.as_str()),
        Some("app:wechat")
    );

    let vsc = engine.search("vsc", 5);
    assert_eq!(vsc.first().map(|r| r.item.id.as_str()), Some("app:vscode"));

    let recent = engine.get_recent_items(&["cmd:settings".into(), "app:wechat".into()], 3);
    assert_eq!(recent.len(), 3);
    assert_eq!(recent[0].item.id, "cmd:settings");
    assert_eq!(recent[1].item.id, "app:wechat");
}

#[test]
fn test_plugin_regex_matching() {
    let mut items = builtin_items();
    items.push(SearchItem {
        id: "plugin:json-formatter:format".into(),
        title: "JSON 格式化".into(),
        subtitle: "JSON 工具".into(),
        category: ItemCategory::Plugin,
        icon: "braces".into(),
        aliases: vec!["json".into()],
        over_rules: Vec::new(),
        file_rules: Vec::new(),
        accept_image: false,
        regex_patterns: vec![
            r"^\s*\{[\s\S]*\}\s*$".into(),
            r"^\s*\[[\s\S]*\]\s*$".into(),
        ],
        frecency: 40,
        exec: None,
        args: Vec::new(),
        working_dir: None,
    });
    items.push(SearchItem {
        id: "plugin:calculator:calc".into(),
        title: "快速计算器".into(),
        subtitle: "表达式计算".into(),
        category: ItemCategory::Plugin,
        icon: "calculator".into(),
        aliases: vec!["calc".into()],
        over_rules: Vec::new(),
        file_rules: Vec::new(),
        accept_image: false,
        regex_patterns: vec![
            r"^\s*[\d(][\d\s.+\-*/%^()]*[+\-*/%^][\d\s.+\-*/%^()]*\d\)?\s*$".into(),
        ],
        frecency: 40,
        exec: None,
        args: Vec::new(),
        working_dir: None,
    });

    let mut engine = SearchEngine::new(items);

    let json_res = engine.search(r#"{"name": "lukit", "ok": true}"#, 5);
    assert_eq!(
        json_res.first().map(|r| (r.item.id.as_str(), r.matched_by_regex)),
        Some(("plugin:json-formatter:format", true))
    );

    let calc_res = engine.search("128 * 36 + 500", 5);
    assert_eq!(
        calc_res.first().map(|r| (r.item.id.as_str(), r.matched_by_regex)),
        Some(("plugin:calculator:calc", true))
    );
}

#[test]
fn test_tiered_ranking_prevents_frecency_alias_hijack() {
    let mut engine = SearchEngine::new(Vec::new());
    let apps = vec![
        ScannedApp {
            id: "app:terminal".into(),
            name: "终端".into(),
            exec: "wt.exe".into(),
            args: Vec::new(),
            working_dir: None,
            icon_path: None,
            description: "Windows Terminal 命令行".into(),
            aliases: vec![
                "WindowsTerminal".into(),
                "Windows Terminal".into(),
                "terminal".into(),
                "wt".into(),
            ],
        },
        ScannedApp {
            id: "app:idea".into(),
            name: "IntelliJ IDEA 2024.3".into(),
            exec: "idea64.exe".into(),
            args: Vec::new(),
            working_dir: None,
            icon_path: None,
            description: "Java IDE".into(),
            aliases: Vec::new(),
        },
        ScannedApp {
            id: "app:idea-ce".into(),
            name: "IntelliJ IDEA Community".into(),
            exec: "idea-ce.exe".into(),
            args: Vec::new(),
            working_dir: None,
            icon_path: None,
            description: "Java IDE".into(),
            aliases: Vec::new(),
        },
    ];

    engine.merge_indexed_apps(SearchEngine::build_indexed_apps(apps));
    // 模拟高频使用终端（打开 20 次）
    for _ in 0..20 {
        engine.record_usage("app:terminal");
    }

    // 输入 "idea"：IntelliJ IDEA 必须排第一，且终端不应因 WindowsTerminal 离散字母误命中混入结果
    let idea_res = engine.search("idea", 5);
    assert_eq!(idea_res.first().map(|r| r.item.id.as_str()), Some("app:idea"));
    assert!(
        !idea_res.iter().any(|r| r.item.id == "app:terminal"),
        "WindowsTerminal should not match 'idea' via scattered subsequence"
    );

    // 输入 "wt" / "terminal" / "zd" 仍能精准置顶终端
    assert_eq!(
        engine.search("wt", 5).first().map(|r| r.item.id.as_str()),
        Some("app:terminal")
    );
    assert_eq!(
        engine.search("terminal", 5).first().map(|r| r.item.id.as_str()),
        Some("app:terminal")
    );
    assert_eq!(
        engine.search("zd", 5).first().map(|r| r.item.id.as_str()),
        Some("app:terminal")
    );

    // 同 Tier 内（两个 IntelliJ IDEA 均为词边界 Tier 5），常用度更高的应排前面
    for _ in 0..5 {
        engine.record_usage("app:idea-ce");
    }
    let idea_after = engine.search("idea", 5);
    assert_eq!(
        idea_after.first().map(|r| r.item.id.as_str()),
        Some("app:idea-ce")
    );
}

#[test]
fn test_plugins_first_ranking_for_clipboard_append_search() {
    let items = vec![
        SearchItem {
            id: "app:json-viewer".into(),
            title: "JSON Viewer".into(),
            subtitle: "Desktop app".into(),
            category: ItemCategory::App,
            icon: "app".into(),
            aliases: vec!["json".into()],
            regex_patterns: Vec::new(),
            over_rules: Vec::new(),
            file_rules: Vec::new(),
            accept_image: false,
            frecency: 100,
            exec: Some("json.exe".into()),
            args: Vec::new(),
            working_dir: None,
        },
        SearchItem {
            id: "plugin:json-formatter:default".into(),
            title: "JSON 格式化".into(),
            subtitle: "插件".into(),
            category: ItemCategory::Plugin,
            icon: "plugin".into(),
            aliases: vec!["json".into()],
            regex_patterns: Vec::new(),
            over_rules: Vec::new(),
            file_rules: Vec::new(),
            accept_image: false,
            frecency: 10,
            exec: None,
            args: Vec::new(),
            working_dir: None,
        },
    ];
    let mut engine = SearchEngine::new(items);

    // 普通模式：应用优先
    let normal = engine.search_with_options(
        "json",
        5,
        &SearchOptions {
            apps_first: true,
            plugins_first: false,
            ..SearchOptions::default()
        },
    );
    assert_eq!(normal[0].item.category, ItemCategory::App);

    // 剪贴板附带追加搜索模式：插件优先于应用
    let plugins_first = engine.search_with_options(
        "json",
        5,
        &SearchOptions {
            apps_first: false,
            plugins_first: true,
            ..SearchOptions::default()
        },
    );
    assert_eq!(plugins_first[0].item.category, ItemCategory::Plugin);
    assert_eq!(plugins_first[1].item.category, ItemCategory::App);
}

#[test]
fn test_custom_apps_preserved_across_rescan_and_searchable() {
    let mut engine = SearchEngine::new(builtin_items());
    engine.merge_custom_apps(&[CustomAppEntry {
        id: "custom:app:portable-tool".into(),
        name: "绿色工具箱".into(),
        exec: r"D:\Tools\Portable\toolbox.exe".into(),
        args: vec!["--tray".into()],
        working_dir: Some(r"D:\Tools\Portable".into()),
        aliases: vec!["ptb".into()],
        description: "便携工具".into(),
    }]);

    // 模拟重新扫描系统应用，不应覆盖用户手动导入的应用
    engine.merge_indexed_apps(SearchEngine::build_indexed_apps(vec![ScannedApp {
        id: "app:notepad".into(),
        name: "Notepad".into(),
        exec: "notepad.exe".into(),
        args: vec![],
        working_dir: None,
        icon_path: None,
        description: "记事本".into(),
        aliases: vec![],
    }]));

    let hits = engine.search("ptb", 5);
    assert_eq!(hits.first().map(|r| r.item.id.as_str()), Some("custom:app:portable-tool"));
    assert_eq!(engine.export_indexed_apps().len(), 1);
}

#[test]
fn test_custom_regex_rules_match_apps_and_plugins() {
    let mut items = builtin_items();
    items.push(SearchItem {
        id: "app:vscode".into(),
        title: "Visual Studio Code".into(),
        subtitle: "代码编辑器".into(),
        category: ItemCategory::App,
        icon: "app".into(),
        aliases: vec!["code".into()],
        over_rules: Vec::new(),
        file_rules: Vec::new(),
        accept_image: false,
        regex_patterns: vec![],
        frecency: 10,
        exec: Some("code.exe".into()),
        args: vec![],
        working_dir: None,
    });
    items.push(SearchItem {
        id: "plugin:jira-helper:open".into(),
        title: "Jira 助手".into(),
        subtitle: "打开工单".into(),
        category: ItemCategory::Plugin,
        icon: "plugin".into(),
        aliases: vec!["jira".into()],
        over_rules: Vec::new(),
        file_rules: Vec::new(),
        accept_image: false,
        regex_patterns: vec![],
        frecency: 10,
        exec: None,
        args: vec![],
        working_dir: None,
    });

    let mut engine = SearchEngine::new(items);
    engine.set_custom_regex_rules(&[
        CustomRegexRule {
            id: "r1".into(),
            target_id: "app:vscode".into(),
            target_label: "Visual Studio Code".into(),
            target_category: "app".into(),
            pattern: r"^code://.+".into(),
            note: "快速打开 VSCode".into(),
            enabled: true,
        },
        CustomRegexRule {
            id: "r2".into(),
            target_id: "plugin:jira-helper".into(),
            target_label: "Jira 助手".into(),
            target_category: "plugin".into(),
            pattern: r"^[A-Z]{2,}-\d+$".into(),
            note: "工单号".into(),
            enabled: true,
        },
    ]);

    let app_hits = engine.search("code://repo", 5);
    assert_eq!(app_hits.first().map(|r| (r.item.id.as_str(), r.matched_by_regex)), Some(("app:vscode", true)));

    let plugin_hits = engine.search("PROJ-1234", 5);
    assert_eq!(plugin_hits.first().map(|r| (r.item.id.as_str(), r.matched_by_regex)), Some(("plugin:jira-helper:open", true)));
}

#[test]
fn test_plugin_file_and_image_attachment_matching() {
    let mut engine = SearchEngine::new(Vec::new());
    engine.items.push(IndexedItem::from_item(SearchItem {
        id: "plugin:img-compress:run".to_string(),
        title: "图片压缩".to_string(),
        subtitle: "压缩 PNG/JPG/WebP".to_string(),
        category: ItemCategory::Plugin,
        icon: "braces".to_string(),
        aliases: vec!["compress".to_string()],
        regex_patterns: Vec::new(),
        over_rules: Vec::new(),
        file_rules: vec![PluginFileMatchRule {
            file_type: Some("file".to_string()),
            extensions: vec!["png".to_string(), ".JPG".to_string(), "webp".to_string()],
            regex: None,
            min_length: Some(1),
            max_length: None,
        }],
        accept_image: true,
        frecency: 50,
        exec: None,
        args: Vec::new(),
        working_dir: None,
    }));
    engine.items.push(IndexedItem::from_item(SearchItem {
        id: "plugin:pdf-merge:run".to_string(),
        title: "PDF 合并".to_string(),
        subtitle: "合并多个 PDF".to_string(),
        category: ItemCategory::Plugin,
        icon: "braces".to_string(),
        aliases: vec!["pdf".to_string()],
        regex_patterns: Vec::new(),
        over_rules: Vec::new(),
        file_rules: vec![PluginFileMatchRule {
            file_type: Some("file".to_string()),
            extensions: vec!["pdf".to_string()],
            regex: None,
            min_length: Some(2),
            max_length: Some(10),
        }],
        accept_image: false,
        frecency: 40,
        exec: None,
        args: Vec::new(),
        working_dir: None,
    }));

    let opts = SearchOptions::default();

    let img_res = engine.search_with_attachment("", 10, &opts, Some(&SearchAttachmentContext::Image));
    assert_eq!(img_res.len(), 1);
    assert_eq!(img_res[0].item.id, "plugin:img-compress:run");
    assert!(img_res[0].matched_by_attachment);

    let png_files = SearchAttachmentContext::Files {
        files: vec![ClipboardFileEntry {
            path: "C:\\pic\\a.PNG".to_string(),
            name: "a.PNG".to_string(),
            ext: "png".to_string(),
            is_dir: false,
            size: Some(1024),
        }],
    };
    let png_res = engine.search_with_attachment("", 10, &opts, Some(&png_files));
    assert_eq!(png_res.len(), 1);
    assert_eq!(png_res[0].item.id, "plugin:img-compress:run");

    let one_pdf = SearchAttachmentContext::Files {
        files: vec![ClipboardFileEntry {
            path: "C:\\a.pdf".to_string(),
            name: "a.pdf".to_string(),
            ext: "pdf".to_string(),
            is_dir: false,
            size: Some(100),
        }],
    };
    assert!(engine.search_with_attachment("", 10, &opts, Some(&one_pdf)).is_empty());

    let two_pdfs = SearchAttachmentContext::Files {
        files: vec![
            ClipboardFileEntry {
                path: "C:\\a.pdf".to_string(),
                name: "a.pdf".to_string(),
                ext: "pdf".to_string(),
                is_dir: false,
                size: Some(100),
            },
            ClipboardFileEntry {
                path: "C:\\b.pdf".to_string(),
                name: "b.pdf".to_string(),
                ext: "pdf".to_string(),
                is_dir: false,
                size: Some(200),
            },
        ],
    };
    let pdf_res = engine.search_with_attachment("", 10, &opts, Some(&two_pdfs));
    assert_eq!(pdf_res.len(), 1);
    assert_eq!(pdf_res[0].item.id, "plugin:pdf-merge:run");
}

#[test]
fn test_over_fallback_matching_priority_and_exclude() {
    let items = vec![
        SearchItem {
            id: "app:chrome".to_string(),
            title: "Google Chrome".to_string(),
            subtitle: "Browser".to_string(),
            category: ItemCategory::App,
            icon: "globe".to_string(),
            aliases: vec!["chrome".to_string()],
            regex_patterns: Vec::new(),
            over_rules: Vec::new(),
            file_rules: Vec::new(),
            accept_image: false,
            frecency: 50,
            exec: None,
            args: Vec::new(),
            working_dir: None,
        },
        SearchItem {
            id: "plugin:translate:tr".to_string(),
            title: "翻译".to_string(),
            subtitle: "中英互译".to_string(),
            category: ItemCategory::Plugin,
            icon: "languages".to_string(),
            aliases: vec!["translate".to_string(), "fanyi".to_string()],
            regex_patterns: vec![r"^翻译\s+.+".to_string()],
            over_rules: vec![PluginOverMatchRule {
                min_length: Some(2),
                max_length: Some(500),
                exclude: vec![r"^https?://".to_string(), r"^\s*[\{\[]".to_string()],
                include: Vec::new(),
                label: None,
            }],
            file_rules: Vec::new(),
            accept_image: false,
            frecency: 100,
            exec: None,
            args: Vec::new(),
            working_dir: None,
        },
    ];
    let mut engine = SearchEngine::new(items);

    // 1. 搜 chrome：Chrome 排第 1（普通命中），翻译排第 2（over 兜底）
    let res_chrome = engine.search("chrome", 10);
    assert_eq!(res_chrome.len(), 2);
    assert_eq!(res_chrome[0].item.id, "app:chrome");
    assert!(!res_chrome[0].matched_by_over);
    assert_eq!(res_chrome[1].item.id, "plugin:translate:tr");
    assert!(res_chrome[1].matched_by_over);

    // 2. 搜无本地应用命中的单词 ephemeral：翻译通过 over 自动排第 1
    let res_word = engine.search("ephemeral", 10);
    assert_eq!(res_word.len(), 1);
    assert_eq!(res_word[0].item.id, "plugin:translate:tr");
    assert!(res_word[0].matched_by_over);
    assert!(!res_word[0].matched_by_regex);

    // 3. 粘贴 URL 或 JSON：被 over.exclude 排除，不触发翻译
    assert!(engine.search("https://github.com/taolito/lukit", 10).is_empty());
    assert!(engine.search("{\"hello\": \"world\"}", 10).is_empty());

    // 4. 搜精确插件名「翻译」：按标题正常命中，不标记 matched_by_over
    let res_title = engine.search("翻译", 10);
    assert_eq!(res_title[0].item.id, "plugin:translate:tr");
    assert!(!res_title[0].matched_by_over);

    // 5. 显式正则前缀「翻译 hello」：走高优先级 regex 命中
    let res_rx = engine.search("翻译 hello", 10);
    assert_eq!(res_rx[0].item.id, "plugin:translate:tr");
    assert!(res_rx[0].matched_by_regex);
    assert!(!res_rx[0].matched_by_over);

    // 6. 超长粘贴文本 (> 120 chars 且 <= maxLength 500)：依然能触发 over 兜底
    let long_text = "This is a long natural language paragraph pasted into the launcher to verify that over fallback matching works beyond the 120 character fuzzy threshold.";
    assert!(long_text.chars().count() > 120);
    let res_long = engine.search(long_text, 10);
    assert_eq!(res_long.len(), 1);
    assert_eq!(res_long[0].item.id, "plugin:translate:tr");
    assert!(res_long[0].matched_by_over);

    // 7. 超过 maxLength (500) 或小于 minLength (2) 不触发 over（选用不命中任何标题/别名的单字符）
    assert!(engine.search("z", 10).is_empty());
    let too_long = "word ".repeat(120);
    assert!(engine.search(&too_long, 10).is_empty());
}
