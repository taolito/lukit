use pinyin::ToPinyin;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PreprocessedText {
    pub full_pinyin: String,
    pub initials: String,
    pub acronym: String,
}

/// 索引期预处理：生成全拼、拼音/英文混合首字母、英文缩写
pub fn preprocess_text(input: &str) -> PreprocessedText {
    let mut full_pinyin = String::with_capacity(input.len() * 2);
    let mut initials = String::with_capacity(input.len());
    let mut acronym = String::new();

    let mut prev_is_sep = true;
    let mut prev_is_lower = false;

    for ch in input.chars() {
        if let Some(py) = ch.to_pinyin() {
            full_pinyin.push_str(py.plain());
            initials.push_str(py.first_letter());
            prev_is_sep = true;
            prev_is_lower = false;
        } else if ch.is_ascii_alphanumeric() {
            let lower = ch.to_ascii_lowercase();
            full_pinyin.push(lower);

            let is_word_start = prev_is_sep || (prev_is_lower && ch.is_ascii_uppercase());
            if is_word_start {
                initials.push(lower);
                acronym.push(lower);
            }
            prev_is_sep = false;
            prev_is_lower = ch.is_ascii_lowercase();
        } else {
            if !ch.is_whitespace() {
                full_pinyin.push(ch);
            }
            prev_is_sep = true;
            prev_is_lower = false;
        }
    }

    PreprocessedText {
        full_pinyin,
        initials,
        acronym,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_chinese_and_english_preprocess() {
        let res = preprocess_text("微信 WeChat");
        assert_eq!(res.full_pinyin, "weixinwechat");
        assert_eq!(res.initials, "wxwc");
        assert_eq!(res.acronym, "wc");

        let vsc = preprocess_text("Visual Studio Code");
        assert_eq!(vsc.acronym, "vsc");
    }
}
