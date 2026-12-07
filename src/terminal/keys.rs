//! Keystrokes to the bytes a terminal sends: xterm's, and the kitty keyboard
//! protocol's once the program in the terminal turns it on (Claude Code,
//! Neovim, Helix and fish do). That protocol tells Shift+Enter from Enter
//! and Ctrl+I from Tab, which xterm's bytes cannot.
//!
//! <https://sw.kovidgoyal.net/kitty/keyboard-protocol/>

use alacritty_terminal::term::TermMode;
use gpui_kit::Keystroke;

/// What happened to the key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Press,
    /// The key is held down.
    Repeat,
    Release,
}

/// The modes in which keys are written as kitty's escape codes at all.
const KITTY_CODES: TermMode = TermMode::DISAMBIGUATE_ESC_CODES
    .union(TermMode::REPORT_EVENT_TYPES)
    .union(TermMode::REPORT_ALL_KEYS_AS_ESC);

/// Bytes to send for `keystroke`, or `None` when the terminal should not
/// consume it (the platform key alone, a bare modifier, a release nobody
/// asked to hear of).
pub fn encode(keystroke: &Keystroke, mode: TermMode, phase: Phase) -> Option<Vec<u8>> {
    if keystroke.modifiers.platform {
        return None;
    }
    let key = keystroke.key.as_str();
    let all = mode.contains(TermMode::REPORT_ALL_KEYS_AS_ESC);
    if phase == Phase::Release {
        // Without all keys as escape codes, Enter, Tab and Backspace stay
        // silent on release: a shell left in this mode by a program that
        // crashed still takes "reset" and Enter.
        let silent = !all && matches!(key, "enter" | "tab" | "backspace");
        if !mode.contains(TermMode::REPORT_EVENT_TYPES) || silent {
            return None;
        }
        return kitty(keystroke, mode, phase);
    }
    if kitty_applies(keystroke, mode)
        && let Some(bytes) = kitty(keystroke, mode, phase)
    {
        return Some(bytes);
    }
    to_esc(keystroke, mode)
}

/// The text a key types although Ctrl or Alt is held, which makes it no
/// shortcut: a character typed with AltGr on Windows, which arrives as
/// Ctrl+Alt (`prefers_text` is the system saying that it types), or with
/// Option on a Mac, where many keyboard layouts have @ [ ] { } | \ there.
/// Keys without a character (Enter, Tab, Backspace, the arrows) stay Alt's.
pub fn typed_text(keystroke: &Keystroke, prefers_text: bool, mac: bool) -> Option<&str> {
    let mods = &keystroke.modifiers;
    // `prefers_text` alone is not enough: a key played back after a
    // shortcut of several keys did not complete has it too.
    let altgr = prefers_text && mods.control && mods.alt;
    let option = mac && mods.alt && !mods.control && !mods.platform && !mods.function;
    if !(altgr || option) {
        return None;
    }
    keystroke
        .key_char
        .as_deref()
        .filter(|text| !text.is_empty() && !text.chars().any(char::is_control))
}

/// Whether the kitty protocol, as far as the program turned it on, writes
/// this key as an escape code instead of xterm's bytes or plain text.
fn kitty_applies(keystroke: &Keystroke, mode: TermMode) -> bool {
    if !mode.intersects(KITTY_CODES) {
        return false;
    }
    if mode.contains(TermMode::REPORT_ALL_KEYS_AS_ESC) {
        return true;
    }
    let mods = &keystroke.modifiers;
    let key = keystroke.key.as_str();
    let modified = mods.shift || mods.alt || mods.control;
    let only_shift = mods.shift && !mods.alt && !mods.control;
    // Shift alone still types text, except on the keys it says nothing
    // about in xterm's bytes.
    let ambiguous = key == "escape"
        || (modified && (!only_shift || matches!(key, "tab" | "enter" | "backspace")));
    (mode.contains(TermMode::DISAMBIGUATE_ESC_CODES) && ambiguous) || is_functional(key)
}

fn is_functional(key: &str) -> bool {
    matches!(
        key,
        "up" | "down"
            | "left"
            | "right"
            | "home"
            | "end"
            | "insert"
            | "delete"
            | "pageup"
            | "pagedown"
            | "f1"
            | "f2"
            | "f3"
            | "f4"
            | "f5"
            | "f6"
            | "f7"
            | "f8"
            | "f9"
            | "f10"
            | "f11"
            | "f12"
    )
}

/// The key as a kitty escape code: `CSI number ; modifiers : event ; text
/// final`, with everything after the number left out when it says nothing.
fn kitty(keystroke: &Keystroke, mode: TermMode, phase: Phase) -> Option<Vec<u8>> {
    let mods = &keystroke.modifiers;
    let param = modifier_param(keystroke);
    let event = mode.contains(TermMode::REPORT_EVENT_TYPES) && phase != Phase::Press;
    // The text the key types, for programs that take every key as a code.
    let text = keystroke.key_char.as_deref().filter(|text| {
        mode.contains(TermMode::REPORT_ALL_KEYS_AS_ESC | TermMode::REPORT_ASSOCIATED_TEXT)
            && phase != Phase::Release
            && !mods.control
            && !mods.alt
            && !text.is_empty()
            && !text.chars().any(char::is_control)
    });
    let numbered = param > 1 || event || text.is_some();
    let one = if numbered { "1" } else { "" };

    let (number, last) = match keystroke.key.as_str() {
        "up" => (one.to_string(), 'A'),
        "down" => (one.to_string(), 'B'),
        "right" => (one.to_string(), 'C'),
        "left" => (one.to_string(), 'D'),
        "home" => (one.to_string(), 'H'),
        "end" => (one.to_string(), 'F'),
        "insert" => ("2".to_string(), '~'),
        "delete" => ("3".to_string(), '~'),
        "pageup" => ("5".to_string(), '~'),
        "pagedown" => ("6".to_string(), '~'),
        "f1" => (one.to_string(), 'P'),
        "f2" => (one.to_string(), 'Q'),
        // Not `CSI R`, which is also the answer to a cursor position request.
        "f3" => ("13".to_string(), '~'),
        "f4" => (one.to_string(), 'S'),
        "f5" => ("15".to_string(), '~'),
        "f6" => ("17".to_string(), '~'),
        "f7" => ("18".to_string(), '~'),
        "f8" => ("19".to_string(), '~'),
        "f9" => ("20".to_string(), '~'),
        "f10" => ("21".to_string(), '~'),
        "f11" => ("23".to_string(), '~'),
        "f12" => ("24".to_string(), '~'),
        "tab" => ("9".to_string(), 'u'),
        "enter" => ("13".to_string(), 'u'),
        "escape" => ("27".to_string(), 'u'),
        "space" => ("32".to_string(), 'u'),
        "backspace" => ("127".to_string(), 'u'),
        key => (character_number(key, keystroke, mode)?, 'u'),
    };

    let mut code = format!("\x1b[{number}");
    if numbered {
        code.push_str(&format!(";{param}"));
    }
    if event {
        code.push_str(if phase == Phase::Repeat { ":2" } else { ":3" });
    }
    for (ix, ch) in text.into_iter().flat_map(str::chars).enumerate() {
        code.push(if ix == 0 { ';' } else { ':' });
        code.push_str(&u32::from(ch).to_string());
    }
    code.push(last);
    Some(code.into_bytes())
}

/// A character key's number: its character without Shift, followed for
/// programs that asked for alternates by the one Shift makes of it.
fn character_number(key: &str, keystroke: &Keystroke, mode: TermMode) -> Option<String> {
    let mut chars = key.chars();
    let (Some(ch), None) = (chars.next(), chars.next()) else {
        return None;
    };
    let base = ch.to_lowercase().next().unwrap_or(ch);
    let shifted = (keystroke.modifiers.shift && mode.contains(TermMode::REPORT_ALTERNATE_KEYS))
        .then(|| {
            let typed = keystroke.key_char.as_deref().unwrap_or_default();
            let mut typed = typed.chars();
            match (typed.next(), typed.next()) {
                (Some(typed), None) => typed,
                _ => base.to_uppercase().next().unwrap_or(base),
            }
        })
        .filter(|shifted| *shifted != base);
    Some(match shifted {
        Some(shifted) => format!("{}:{}", u32::from(base), u32::from(shifted)),
        None => u32::from(base).to_string(),
    })
}

/// The xterm modifier parameter: 1 + shift + 2·alt + 4·ctrl.
fn modifier_param(keystroke: &Keystroke) -> u8 {
    let m = &keystroke.modifiers;
    1 + (m.shift as u8) + 2 * (m.alt as u8) + 4 * (m.control as u8)
}

/// xterm's bytes for a key press, or `None` when the terminal should not
/// consume it (the platform key alone, a bare modifier).
fn to_esc(keystroke: &Keystroke, mode: TermMode) -> Option<Vec<u8>> {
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

    const DISAMBIGUATE: TermMode = TermMode::DISAMBIGUATE_ESC_CODES;

    fn typing(keystroke: &'static str, text: &str) -> Keystroke {
        let mut keystroke = ks(keystroke);
        keystroke.key_char = Some(text.into());
        keystroke
    }

    #[test]
    fn option_and_altgr_type_text() {
        // A German Mac keyboard has @ on Option+L.
        let at = typing("alt-l", "@");
        assert_eq!(typed_text(&at, false, true), Some("@"));
        assert_eq!(
            typed_text(&typing("alt-shift-7", "\\"), false, true),
            Some("\\")
        );
        // Elsewhere Alt+L is Alt+L, which the program gets.
        assert_eq!(typed_text(&at, false, false), None);
        assert_eq!(press("alt-l", TermMode::NONE).as_deref(), Some("\x1bl"));

        // Windows: AltGr arrives as Ctrl+Alt, and the system says it types.
        let altgr = typing("ctrl-alt-q", "@");
        assert_eq!(typed_text(&altgr, true, false), Some("@"));
        assert_eq!(typed_text(&altgr, false, false), None);
        // A key played back after an unfinished shortcut is still Alt+X.
        assert_eq!(typed_text(&typing("alt-x", "x"), true, false), None);

        // Keys without a character keep Option as Alt.
        assert_eq!(typed_text(&typing("alt-enter", "\n"), false, true), None);
        assert_eq!(typed_text(&ks("alt-backspace"), false, true), None);
        assert_eq!(typed_text(&ks("alt-left"), false, true), None);
        // With Ctrl or Cmd it is a shortcut, and plain keys are not its business.
        assert_eq!(typed_text(&typing("ctrl-alt-l", "@"), false, true), None);
        assert_eq!(typed_text(&typing("cmd-alt-l", "@"), false, true), None);
        assert_eq!(typed_text(&typing("l", "l"), false, true), None);
    }

    fn press(keystroke: &'static str, mode: TermMode) -> Option<String> {
        encode(&ks(keystroke), mode, Phase::Press).map(|b| String::from_utf8(b).unwrap())
    }

    #[test]
    fn without_the_kitty_protocol_keys_are_xterms() {
        assert_eq!(
            press("shift-enter", TermMode::empty()).as_deref(),
            Some("\r")
        );
        assert_eq!(press("tab", TermMode::empty()).as_deref(), Some("\t"));
        assert_eq!(
            press("shift-tab", TermMode::empty()).as_deref(),
            Some("\x1b[Z")
        );
        assert_eq!(press("ctrl-c", TermMode::empty()).as_deref(), Some("\x03"));
        assert_eq!(press("up", TermMode::APP_CURSOR).as_deref(), Some("\x1bOA"));
        assert_eq!(encode(&ks("a"), TermMode::empty(), Phase::Release), None);
        assert_eq!(encode(&ks("cmd-a"), DISAMBIGUATE, Phase::Press), None);
    }

    /// What Claude Code, Neovim and Helix turn on.
    #[test]
    fn the_kitty_protocol_tells_modified_keys_apart() {
        // Shift+Enter is a new line in Claude Code; Enter sends.
        assert_eq!(
            press("shift-enter", DISAMBIGUATE).as_deref(),
            Some("\x1b[13;2u")
        );
        assert_eq!(press("enter", DISAMBIGUATE).as_deref(), Some("\r"));
        assert_eq!(
            press("ctrl-enter", DISAMBIGUATE).as_deref(),
            Some("\x1b[13;5u")
        );
        assert_eq!(press("tab", DISAMBIGUATE).as_deref(), Some("\t"));
        assert_eq!(
            press("shift-tab", DISAMBIGUATE).as_deref(),
            Some("\x1b[9;2u")
        );
        assert_eq!(press("backspace", DISAMBIGUATE).as_deref(), Some("\x7f"));
        assert_eq!(
            press("ctrl-backspace", DISAMBIGUATE).as_deref(),
            Some("\x1b[127;5u")
        );
        assert_eq!(press("escape", DISAMBIGUATE).as_deref(), Some("\x1b[27u"));
        // Text stays text, with Shift too.
        assert_eq!(press("a", DISAMBIGUATE).as_deref(), Some("a"));
        assert_eq!(press("shift-a", DISAMBIGUATE).as_deref(), Some("A"));
        assert_eq!(press("space", DISAMBIGUATE).as_deref(), Some(" "));
        // Ctrl and Alt make a key a code: Ctrl+I is no longer Tab.
        assert_eq!(press("ctrl-c", DISAMBIGUATE).as_deref(), Some("\x1b[99;5u"));
        assert_eq!(
            press("ctrl-i", DISAMBIGUATE).as_deref(),
            Some("\x1b[105;5u")
        );
        assert_eq!(press("alt-a", DISAMBIGUATE).as_deref(), Some("\x1b[97;3u"));
        assert_eq!(
            press("ctrl-shift-a", DISAMBIGUATE).as_deref(),
            Some("\x1b[97;6u")
        );
        assert_eq!(
            press("ctrl-space", DISAMBIGUATE).as_deref(),
            Some("\x1b[32;5u")
        );
    }

    #[test]
    fn the_kitty_protocol_keeps_function_keys_but_f3_and_cursor_mode() {
        assert_eq!(press("up", DISAMBIGUATE).as_deref(), Some("\x1b[A"));
        assert_eq!(
            press("up", DISAMBIGUATE | TermMode::APP_CURSOR).as_deref(),
            Some("\x1b[A")
        );
        assert_eq!(
            press("ctrl-left", DISAMBIGUATE).as_deref(),
            Some("\x1b[1;5D")
        );
        assert_eq!(press("delete", DISAMBIGUATE).as_deref(), Some("\x1b[3~"));
        assert_eq!(
            press("shift-f5", DISAMBIGUATE).as_deref(),
            Some("\x1b[15;2~")
        );
        assert_eq!(press("f1", DISAMBIGUATE).as_deref(), Some("\x1b[P"));
        assert_eq!(press("f3", DISAMBIGUATE).as_deref(), Some("\x1b[13~"));
        assert_eq!(press("f3", TermMode::empty()).as_deref(), Some("\x1bOR"));
    }

    #[test]
    fn repeats_and_releases_are_reported_when_asked_for() {
        let mode = DISAMBIGUATE | TermMode::REPORT_EVENT_TYPES;
        let send = |keystroke: &'static str, phase| {
            encode(&ks(keystroke), mode, phase).map(|b| String::from_utf8(b).unwrap())
        };
        assert_eq!(send("up", Phase::Press).as_deref(), Some("\x1b[A"));
        assert_eq!(send("up", Phase::Repeat).as_deref(), Some("\x1b[1;1:2A"));
        assert_eq!(send("up", Phase::Release).as_deref(), Some("\x1b[1;1:3A"));
        assert_eq!(
            send("ctrl-c", Phase::Release).as_deref(),
            Some("\x1b[99;5:3u")
        );
        assert_eq!(send("a", Phase::Repeat).as_deref(), Some("a"));
        assert_eq!(send("a", Phase::Release).as_deref(), Some("\x1b[97;1:3u"));
        // Silent, so a shell left in this mode still takes Enter.
        assert_eq!(send("enter", Phase::Release), None);
        assert_eq!(send("tab", Phase::Release), None);
        // Nobody asked: no releases.
        assert_eq!(encode(&ks("up"), DISAMBIGUATE, Phase::Release), None);
    }

    #[test]
    fn every_key_is_a_code_when_asked_for() {
        let all = TermMode::REPORT_ALL_KEYS_AS_ESC;
        assert_eq!(press("a", all).as_deref(), Some("\x1b[97u"));
        assert_eq!(press("enter", all).as_deref(), Some("\x1b[13u"));
        assert_eq!(press("tab", all).as_deref(), Some("\x1b[9u"));

        let mut shift_a = ks("shift-a");
        shift_a.key_char = Some("A".into());
        let send =
            |mode| encode(&shift_a, mode, Phase::Press).map(|b| String::from_utf8(b).unwrap());
        assert_eq!(send(all).as_deref(), Some("\x1b[97;2u"));
        // With the key Shift makes of it, and the text it types.
        assert_eq!(
            send(all | TermMode::REPORT_ALTERNATE_KEYS).as_deref(),
            Some("\x1b[97:65;2u")
        );
        assert_eq!(
            send(all | TermMode::REPORT_ASSOCIATED_TEXT).as_deref(),
            Some("\x1b[97;2;65u")
        );
        // A release has no text.
        assert_eq!(
            encode(
                &shift_a,
                all | TermMode::REPORT_EVENT_TYPES | TermMode::REPORT_ASSOCIATED_TEXT,
                Phase::Release
            )
            .map(|b| String::from_utf8(b).unwrap())
            .as_deref(),
            Some("\x1b[97;2:3u")
        );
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
