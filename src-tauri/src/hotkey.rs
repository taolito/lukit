#[cfg(desktop)]
use tauri_plugin_global_shortcut::{Code, Modifiers, Shortcut};

use crate::error::{LukitError, LukitResult};

/// 解析并规范化快捷键字符串（如 "Alt+Space", "Ctrl+Shift+K", "Super+Space"）
#[cfg(desktop)]
pub fn parse_hotkey(raw: &str) -> LukitResult<(Shortcut, String)> {
    let parts: Vec<String> = raw
        .split('+')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();

    if parts.is_empty() {
        return Err(LukitError::InvalidHotkey("快捷键不能为空".to_string()));
    }

    let mut mods = Modifiers::empty();
    let mut mod_labels: Vec<&'static str> = Vec::new();
    let mut key_code: Option<(Code, String)> = None;

    for token in parts {
        let lower = token.to_ascii_lowercase();
        match lower.as_str() {
            "ctrl" | "control" => {
                if !mods.contains(Modifiers::CONTROL) {
                    mods |= Modifiers::CONTROL;
                    mod_labels.push("Ctrl");
                }
            }
            "alt" | "option" => {
                if !mods.contains(Modifiers::ALT) {
                    mods |= Modifiers::ALT;
                    mod_labels.push("Alt");
                }
            }
            "shift" => {
                if !mods.contains(Modifiers::SHIFT) {
                    mods |= Modifiers::SHIFT;
                    mod_labels.push("Shift");
                }
            }
            "super" | "meta" | "win" | "cmd" | "command" => {
                if !mods.contains(Modifiers::SUPER) {
                    mods |= Modifiers::SUPER;
                    mod_labels.push("Super");
                }
            }
            _ => {
                if key_code.is_some() {
                    return Err(LukitError::InvalidHotkey(format!(
                        "快捷键只能包含一个主键，多余按键: {token}"
                    )));
                }
                let parsed = parse_key_code(&lower)?;
                key_code = Some(parsed);
            }
        }
    }

    let Some((code, key_label)) = key_code else {
        return Err(LukitError::InvalidHotkey(
            "请至少按下一个非修饰键（例如 Space、K、F2 等）".to_string(),
        ));
    };

    if mods.is_empty() && !matches!(
        code,
        Code::F1
            | Code::F2
            | Code::F3
            | Code::F4
            | Code::F5
            | Code::F6
            | Code::F7
            | Code::F8
            | Code::F9
            | Code::F10
            | Code::F11
            | Code::F12
    ) {
        return Err(LukitError::InvalidHotkey(
            "全局快捷键需包含修饰键（Ctrl / Alt / Shift / Super）或使用功能键 F1-F12".to_string(),
        ));
    }

    let shortcut = Shortcut::new(if mods.is_empty() { None } else { Some(mods) }, code);
    let mut canonical = mod_labels
        .into_iter()
        .map(String::from)
        .collect::<Vec<_>>();
    canonical.push(key_label);

    Ok((shortcut, canonical.join("+")))
}

#[cfg(desktop)]
fn parse_key_code(lower: &str) -> LukitResult<(Code, String)> {
    let pair = match lower {
        "space" | " " => (Code::Space, "Space".to_string()),
        "tab" => (Code::Tab, "Tab".to_string()),
        "enter" | "return" => (Code::Enter, "Enter".to_string()),
        "backquote" | "`" => (Code::Backquote, "`".to_string()),
        "minus" | "-" => (Code::Minus, "-".to_string()),
        "equal" | "=" => (Code::Equal, "=".to_string()),
        "slash" | "/" => (Code::Slash, "/".to_string()),
        "backslash" | "\\" => (Code::Backslash, "\\".to_string()),
        "semicolon" | ";" => (Code::Semicolon, ";".to_string()),
        "comma" | "," => (Code::Comma, ",".to_string()),
        "period" | "." => (Code::Period, ".".to_string()),
        "a" | "keya" => (Code::KeyA, "A".to_string()),
        "b" | "keyb" => (Code::KeyB, "B".to_string()),
        "c" | "keyc" => (Code::KeyC, "C".to_string()),
        "d" | "keyd" => (Code::KeyD, "D".to_string()),
        "e" | "keye" => (Code::KeyE, "E".to_string()),
        "f" | "keyf" => (Code::KeyF, "F".to_string()),
        "g" | "keyg" => (Code::KeyG, "G".to_string()),
        "h" | "keyh" => (Code::KeyH, "H".to_string()),
        "i" | "keyi" => (Code::KeyI, "I".to_string()),
        "j" | "keyj" => (Code::KeyJ, "J".to_string()),
        "k" | "keyk" => (Code::KeyK, "K".to_string()),
        "l" | "keyl" => (Code::KeyL, "L".to_string()),
        "m" | "keym" => (Code::KeyM, "M".to_string()),
        "n" | "keyn" => (Code::KeyN, "N".to_string()),
        "o" | "keyo" => (Code::KeyO, "O".to_string()),
        "p" | "keyp" => (Code::KeyP, "P".to_string()),
        "q" | "keyq" => (Code::KeyQ, "Q".to_string()),
        "r" | "keyr" => (Code::KeyR, "R".to_string()),
        "s" | "keys" => (Code::KeyS, "S".to_string()),
        "t" | "keyt" => (Code::KeyT, "T".to_string()),
        "u" | "keyu" => (Code::KeyU, "U".to_string()),
        "v" | "keyv" => (Code::KeyV, "V".to_string()),
        "w" | "keyw" => (Code::KeyW, "W".to_string()),
        "x" | "keyx" => (Code::KeyX, "X".to_string()),
        "y" | "keyy" => (Code::KeyY, "Y".to_string()),
        "z" | "keyz" => (Code::KeyZ, "Z".to_string()),
        "0" | "digit0" => (Code::Digit0, "0".to_string()),
        "1" | "digit1" => (Code::Digit1, "1".to_string()),
        "2" | "digit2" => (Code::Digit2, "2".to_string()),
        "3" | "digit3" => (Code::Digit3, "3".to_string()),
        "4" | "digit4" => (Code::Digit4, "4".to_string()),
        "5" | "digit5" => (Code::Digit5, "5".to_string()),
        "6" | "digit6" => (Code::Digit6, "6".to_string()),
        "7" | "digit7" => (Code::Digit7, "7".to_string()),
        "8" | "digit8" => (Code::Digit8, "8".to_string()),
        "9" | "digit9" => (Code::Digit9, "9".to_string()),
        "f1" => (Code::F1, "F1".to_string()),
        "f2" => (Code::F2, "F2".to_string()),
        "f3" => (Code::F3, "F3".to_string()),
        "f4" => (Code::F4, "F4".to_string()),
        "f5" => (Code::F5, "F5".to_string()),
        "f6" => (Code::F6, "F6".to_string()),
        "f7" => (Code::F7, "F7".to_string()),
        "f8" => (Code::F8, "F8".to_string()),
        "f9" => (Code::F9, "F9".to_string()),
        "f10" => (Code::F10, "F10".to_string()),
        "f11" => (Code::F11, "F11".to_string()),
        "f12" => (Code::F12, "F12".to_string()),
        other => {
            return Err(LukitError::InvalidHotkey(format!("不支持的按键: {other}")));
        }
    };
    Ok(pair)
}

#[cfg(all(test, desktop))]
mod tests {
    use super::*;

    #[test]
    fn test_parse_hotkey_variants() {
        let (_, norm1) = parse_hotkey("alt + space").expect("alt+space");
        assert_eq!(norm1, "Alt+Space");

        let (_, norm2) = parse_hotkey("Ctrl+Shift+KeyK").expect("ctrl+shift+k");
        assert_eq!(norm2, "Ctrl+Shift+K");

        assert!(parse_hotkey("a").is_err(), "single letter without modifier must fail");
        assert!(parse_hotkey("F4").is_ok(), "function key alone is allowed");
    }
}
