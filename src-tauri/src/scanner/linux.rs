use std::collections::HashSet;

use freedesktop_desktop_entry::{default_paths, get_languages_from_env, Iter};

use super::ScannedApp;

/// 解析 Linux XDG `.desktop` 应用条目
pub fn scan_apps() -> Vec<ScannedApp> {
    let locales = get_languages_from_env();
    let mut seen_ids = HashSet::new();
    let mut apps = Vec::new();

    for entry in Iter::new(default_paths()).entries(Some(&locales)) {
        if entry.no_display() || entry.hidden() {
            continue;
        }
        if entry.type_() != Some("Application") {
            continue;
        }

        let Some(name) = entry.name(&locales).map(|n| n.trim().to_string()) else {
            continue;
        };
        if name.is_empty() {
            continue;
        }

        let Some(raw_exec) = entry.exec() else {
            continue;
        };
        let Some((exec, args)) = parse_desktop_exec(raw_exec) else {
            continue;
        };

        let app_id = format!("app:{}", entry.appid);
        if !seen_ids.insert(app_id.clone()) {
            continue;
        }

        let description = entry
            .comment(&locales)
            .or_else(|| entry.generic_name(&locales))
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| exec.clone());

        let mut aliases = Vec::new();
        if let Some(generic) = entry.generic_name(&locales) {
            let g = generic.trim();
            if !g.is_empty() && g != name {
                aliases.push(g.to_string());
            }
        }
        if let Some(keywords) = entry.keywords(&locales) {
            for kw in keywords {
                let trimmed = kw.trim();
                if !trimmed.is_empty() {
                    aliases.push(trimmed.to_string());
                }
            }
        }
        // 将桌面文件名作为英文别名补充（如 org.gnome.Terminal / code）
        if !entry.appid.is_empty() && entry.appid != name {
            aliases.push(entry.appid.clone());
        }

        let icon_path = entry.icon().map(|s| s.to_string());
        let working_dir = entry.path().map(|s| s.to_string());

        apps.push(ScannedApp {
            id: app_id,
            name,
            exec,
            args,
            working_dir,
            icon_path,
            description,
            aliases,
        });
    }

    apps
}

/// 拆分 freedesktop Exec 字段并剔除 %f/%F/%u/%U/%i/%c/%k 等占位符
pub fn parse_desktop_exec(raw: &str) -> Option<(String, Vec<String>)> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut in_quotes = false;
    let mut quote_char = '"';
    let mut escaped = false;

    for ch in raw.chars() {
        if escaped {
            current.push(ch);
            escaped = false;
            continue;
        }
        if ch == '\\' && (!in_quotes || quote_char == '"') {
            escaped = true;
            continue;
        }
        if in_quotes {
            if ch == quote_char {
                in_quotes = false;
            } else {
                current.push(ch);
            }
        } else if ch == '"' || ch == '\'' {
            in_quotes = true;
            quote_char = ch;
        } else if ch.is_whitespace() {
            if !current.is_empty() {
                tokens.push(std::mem::take(&mut current));
            }
        } else {
            current.push(ch);
        }
    }
    if !current.is_empty() {
        tokens.push(current);
    }

    let mut cleaned: Vec<String> = tokens
        .into_iter()
        .filter(|tok| !is_desktop_field_code(tok))
        .collect();

    if cleaned.is_empty() {
        return None;
    }

    let exec = cleaned.remove(0);
    Some((exec, cleaned))
}

fn is_desktop_field_code(token: &str) -> bool {
    matches!(
        token,
        "%f" | "%F" | "%u" | "%U" | "%d" | "%D" | "%n" | "%N" | "%i" | "%c" | "%k" | "%v" | "%m"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_desktop_exec_strips_field_codes() {
        let parsed = parse_desktop_exec("/usr/bin/code --new-window %F");
        assert_eq!(
            parsed,
            Some((
                "/usr/bin/code".to_string(),
                vec!["--new-window".to_string()]
            ))
        );

        let quoted = parse_desktop_exec(r#""/opt/My App/run" --flag %u"#);
        assert_eq!(
            quoted,
            Some(("/opt/My App/run".to_string(), vec!["--flag".to_string()]))
        );
    }
}
