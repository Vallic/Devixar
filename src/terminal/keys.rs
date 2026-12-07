//! Keystrokes to the bytes an xterm-compatible terminal sends.

use alacritty_terminal::term::TermMode;
use gpui_kit::Keystroke;

/// The xterm modifier parameter: 1 + shift + 2·alt + 4·ctrl.
fn modifier_param(keystroke: &Keystroke) -> u8 {
    let m = &keystroke.modifiers;
    1 + (m.shift as u8) + 2 * (m.alt as u8) + 4 * (m.control as u8)
}

/// Bytes to send for `keystroke`, or `None` when the terminal should not
/// consume it (the platform key alone, a bare modifier).
pub fn to_esc(keystroke: &Keystroke, mode: TermMode) -> Option<Vec<u8>> {
    let mods = &keystroke.modifiers;
    if mods.platform {
        return None;
    }
    let app_cursor = mode.contains(TermMode::APP_CURSOR);
    let param = modifier_param(keystroke);
    let key = keystroke.key.as_str();

    // Cursor keys: SS3 in application mode, CSI otherwise, CSI 1;m with modifiers.
    let cursor = |c: char| -> Vec<u8> {
        if param > 1 {
            format!("\x1b[1;{param}{c}").into_bytes()
        } else if app_cursor {
            format!("\x1bO{c}").into_bytes()
        } else {
            format!("\x1b[{c}").into_bytes()
        }
    };
    // Keys sent as CSI n ~ (with ;m for modifiers).
    let tilde = |n: u8| -> Vec<u8> {
        if param > 1 {
            format!("\x1b[{n};{param}~").into_bytes()
        } else {
            format!("\x1b[{n}~").into_bytes()
        }
    };
    // F1-F4 are SS3 P..S, or CSI 1;m P..S with modifiers.
    let ss3 = |c: char| -> Vec<u8> {
        if param > 1 {
            format!("\x1b[1;{param}{c}").into_bytes()
        } else {
            format!("\x1bO{c}").into_bytes()
        }
    };

    let bytes = match key {
        "up" => cursor('A'),
        "down" => cursor('B'),
        "right" => cursor('C'),
        "left" => cursor('D'),
        "home" => cursor('H'),
        "end" => cursor('F'),
        "insert" => tilde(2),
        "delete" => tilde(3),
        "pageup" => tilde(5),
        "pagedown" => tilde(6),
        "f1" => ss3('P'),
        "f2" => ss3('Q'),
        "f3" => ss3('R'),
        "f4" => ss3('S'),
        "f5" => tilde(15),
        "f6" => tilde(17),
        "f7" => tilde(18),
        "f8" => tilde(19),
        "f9" => tilde(20),
        "f10" => tilde(21),
        "f11" => tilde(23),
        "f12" => tilde(24),
        "enter" => {
            if mods.alt {
                b"\x1b\r".to_vec()
            } else {
                b"\r".to_vec()
            }
        }
        "tab" => {
            if mods.shift {
                b"\x1b[Z".to_vec()
            } else {
                b"\t".to_vec()
            }
        }
        "escape" => b"\x1b".to_vec(),
        "backspace" => {
            if mods.control {
                b"\x08".to_vec()
            } else if mods.alt {
                b"\x1b\x7f".to_vec()
            } else {
                b"\x7f".to_vec()
            }
        }
        "space" if mods.control => vec![0],
        _ => return text_bytes(keystroke),
    };
    Some(bytes)
}

/// Printable keys, with Ctrl turning letters into control codes and Alt
/// prefixing ESC.
fn text_bytes(keystroke: &Keystroke) -> Option<Vec<u8>> {
    let mods = &keystroke.modifiers;
    let key = keystroke.key.as_str();

    if mods.control {
        let code = match key {
            "space" | "@" | "2" => Some(0u8),
            "[" | "3" => Some(0x1b),
            "\\" | "4" => Some(0x1c),
            "]" | "5" => Some(0x1d),
            "^" | "6" => Some(0x1e),
            "_" | "-" | "/" | "7" => Some(0x1f),
            "8" | "?" => Some(0x7f),
            k if k.len() == 1 && k.as_bytes()[0].is_ascii_alphabetic() => {
                Some(k.as_bytes()[0].to_ascii_lowercase() - b'a' + 1)
            }
            _ => None,
        };
        let code = code?;
        let mut bytes = Vec::with_capacity(2);
        if mods.alt {
            bytes.push(0x1b);
        }
        bytes.push(code);
        return Some(bytes);
    }

    let text = match &keystroke.key_char {
        Some(text) => text.clone(),
        None if key == "space" => " ".to_string(),
        None if key.chars().count() == 1 => {
            if mods.shift {
                key.to_uppercase()
            } else {
                key.to_string()
            }
        }
        None => return None,
    };
    if text.is_empty() {
        return None;
    }
    let mut bytes = Vec::with_capacity(text.len() + 1);
    if mods.alt {
        bytes.push(0x1b);
    }
    bytes.extend_from_slice(text.as_bytes());
    Some(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ks(s: &'static str) -> Keystroke {
        Keystroke::parse(s).unwrap()
    }

    #[test]
    fn control_letters() {
        assert_eq!(to_esc(&ks("ctrl-c"), TermMode::empty()), Some(vec![3]));
        assert_eq!(to_esc(&ks("ctrl-a"), TermMode::empty()), Some(vec![1]));
    }

    #[test]
    fn arrows_follow_cursor_mode() {
        assert_eq!(
            to_esc(&ks("up"), TermMode::empty()),
            Some(b"\x1b[A".to_vec())
        );
        assert_eq!(
            to_esc(&ks("up"), TermMode::APP_CURSOR),
            Some(b"\x1bOA".to_vec())
        );
        assert_eq!(
            to_esc(&ks("ctrl-left"), TermMode::empty()),
            Some(b"\x1b[1;5D".to_vec())
        );
    }

    #[test]
    fn special_keys() {
        assert_eq!(
            to_esc(&ks("enter"), TermMode::empty()),
            Some(b"\r".to_vec())
        );
        assert_eq!(
            to_esc(&ks("backspace"), TermMode::empty()),
            Some(vec![0x7f])
        );
        assert_eq!(
            to_esc(&ks("shift-tab"), TermMode::empty()),
            Some(b"\x1b[Z".to_vec())
        );
        assert_eq!(
            to_esc(&ks("delete"), TermMode::empty()),
            Some(b"\x1b[3~".to_vec())
        );
    }
}
