#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use crate::plugin::manifest::{
        build_indexed_items_for_manifest, build_installed_summary, validate_plugin_id,
        PluginFeature, PluginManifest, PluginOverMatchRule,
    };

    #[test]
    fn test_validate_plugin_id_blocks_traversal() {
        assert!(validate_plugin_id("json-formatter").is_ok());
        assert!(validate_plugin_id("com.lukit.calc_v2").is_ok());
        assert!(validate_plugin_id("../evil").is_err());
        assert!(validate_plugin_id("a/b").is_err());
        assert!(validate_plugin_id(".hidden").is_err());
        assert!(validate_plugin_id("").is_err());
    }

    #[test]
    fn test_manifest_over_deserialization_variants() {
        // 1. Boolean shorthand
        let f_bool: PluginFeature = serde_json::from_str(r#"{
            "code": "tr",
            "explain": "翻译",
            "over": true
        }"#).unwrap();
        assert_eq!(f_bool.over.len(), 1);
        assert_eq!(f_bool.over[0], PluginOverMatchRule::default());

        // 2. Single object with exclude array and length bounds
        let f_obj: PluginFeature = serde_json::from_str(r#"{
            "code": "tr",
            "explain": "翻译",
            "over": {
                "minLength": 2,
                "maxLength": 2000,
                "exclude": ["^https?://", "^\\s*[\\{\\[]"],
                "include": "[A-Za-z\\p{Han}]",
                "label": "翻译文本"
            }
        }"#).unwrap();
        assert_eq!(f_obj.over.len(), 1);
        assert_eq!(f_obj.over[0].min_length, Some(2));
        assert_eq!(f_obj.over[0].max_length, Some(2000));
        assert_eq!(f_obj.over[0].exclude.len(), 2);
        assert_eq!(f_obj.over[0].include.len(), 1);
        assert_eq!(f_obj.over[0].label.as_deref(), Some("翻译文本"));

        // 3. Array of rules & over: false
        let f_arr: PluginFeature = serde_json::from_str(r#"{
            "code": "tr",
            "explain": "翻译",
            "over": [{ "minLength": 1, "exclude": "^https?://" }, { "minLength": 10 }]
        }"#).unwrap();
        assert_eq!(f_arr.over.len(), 2);
        assert_eq!(f_arr.over[0].exclude, vec!["^https?://"]);

        let f_false: PluginFeature = serde_json::from_str(r#"{
            "code": "tr",
            "explain": "翻译",
            "over": false
        }"#).unwrap();
        assert!(f_false.over.is_empty());
    }

    #[test]
    fn test_sub_feature_independent_matching_rules() {
        use crate::search::engine::{SearchEngine, SearchOptions};

        let manifest: PluginManifest = serde_json::from_str(r#"{
            "id": "calculator",
            "name": "计算器",
            "version": "1.0.0",
            "features": [
                {
                    "code": "calc",
                    "explain": "计算器",
                    "cmds": ["calc", "="],
                    "regexCmds": ["^\\s*\\d+\\s*[+\\-*/]\\s*\\d+\\s*$"]
                },
                {
                    "code": "sum",
                    "explain": "求和",
                    "cmds": ["sum"],
                    "regexCmds": ["^\\s*\\d+(?:\\s*,\\s*\\d+)+\\s*$"]
                },
                {
                    "code": "history",
                    "explain": "计算记录",
                    "cmds": ["hist"],
                    "matchPluginName": true
                }
            ]
        }"#).unwrap();

        let items = build_indexed_items_for_manifest(&manifest, "calculator");
        let mut engine = SearchEngine::from_indexed(items);
        let opts = SearchOptions::default();

        // 输入「计算器」应命中主入口 calc 与显式开启 matchPluginName 的 history，但绝不能命中子入口 sum
        let res_calc: Vec<String> = engine
            .search_with_options("计算器", 10, &opts)
            .into_iter()
            .map(|r| r.item.id)
            .collect();
        assert!(res_calc.contains(&"plugin:calculator:calc".to_string()));
        assert!(res_calc.contains(&"plugin:calculator:history".to_string()));
        assert!(!res_calc.contains(&"plugin:calculator:sum".to_string()));

        // 输入「calculator」同样不应命中子入口 sum
        let res_id: Vec<String> = engine
            .search_with_options("calculator", 10, &opts)
            .into_iter()
            .map(|r| r.item.id)
            .collect();
        assert!(res_id.contains(&"plugin:calculator:calc".to_string()));
        assert!(!res_id.contains(&"plugin:calculator:sum".to_string()));

        // 输入「求和」或「sum」仅命中子入口 sum
        let res_sum: Vec<String> = engine
            .search_with_options("求和", 10, &opts)
            .into_iter()
            .map(|r| r.item.id)
            .collect();
        assert_eq!(res_sum, vec!["plugin:calculator:sum".to_string()]);

        // 逗号分隔数字序列仅命中子入口 sum 的正则，不命中主入口 calc
        let res_sum_rx: Vec<String> = engine
            .search_with_options("10, 20, 30", 10, &opts)
            .into_iter()
            .map(|r| r.item.id)
            .collect();
        assert_eq!(res_sum_rx, vec!["plugin:calculator:sum".to_string()]);

        // 四则运算表达式仅命中主入口 calc 的正则，不命中子入口 sum
        let res_calc_rx: Vec<String> = engine
            .search_with_options("12 + 34", 10, &opts)
            .into_iter()
            .map(|r| r.item.id)
            .collect();
        assert_eq!(res_calc_rx, vec!["plugin:calculator:calc".to_string()]);

        // 校验 InstalledPluginSummary 中的逐入口元数据
        let summary = build_installed_summary(manifest, true, &HashMap::new());
        assert_eq!(summary.features.len(), 3);
        assert!(summary.features[0].is_main);
        assert!(summary.features[0].match_plugin_name);
        assert!(!summary.features[1].is_main);
        assert!(!summary.features[1].match_plugin_name);
        assert!(!summary.features[2].is_main);
        assert!(summary.features[2].match_plugin_name);
    }
}
