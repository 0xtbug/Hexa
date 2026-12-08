use alacritty_terminal::term::TermMode;
use gpui_kit::Keystroke;

const NAMED_KEYS: &[&str] = &[
    "enter",
    "backspace",
    "tab",
    "escape",
    "up",
    "down",
    "right",
    "left",
    "home",
    "end",
    "pageup",
    "pagedown",
    "insert",
    "delete",
    "f1",
    "f2",
    "f3",
    "f4",
    "f5",
    "f6",
    "f7",
    "f8",
    "f9",
    "f10",
    "f11",
    "f12",
];

/// A keystroke that only produces text. On Windows that text also arrives as
/// `WM_CHAR` through the input handler, so the key-down path leaves it alone.
pub(crate) fn is_plain_text(keystroke: &Keystroke) -> bool {
    let m = &keystroke.modifiers;
    keystroke.key_char.is_some()
        && !m.control
        && !m.alt
        && !m.platform
        && !NAMED_KEYS.contains(&keystroke.key.as_str())
}

/// Translates a GPUI keystroke into the bytes a terminal program expects.
///
/// Returns `None` for keystrokes the terminal does not consume, so the
/// application's own key bindings keep working.
pub(crate) fn to_bytes(keystroke: &Keystroke, mode: TermMode) -> Option<Vec<u8>> {
    let m = &keystroke.modifiers;
    let app_cursor = mode.contains(TermMode::APP_CURSOR);

    let named: Option<&str> = match keystroke.key.as_str() {
        "enter" => Some(if m.alt { "\x1b\r" } else { "\r" }),
        "backspace" => Some(if m.control {
            "\x08"
        } else if m.alt {
            "\x1b\x7f"
        } else {
            "\x7f"
        }),
        "tab" => Some(if m.shift { "\x1b[Z" } else { "\t" }),
        "escape" => Some("\x1b"),
        "up" => Some(if app_cursor { "\x1bOA" } else { "\x1b[A" }),
        "down" => Some(if app_cursor { "\x1bOB" } else { "\x1b[B" }),
        "right" => Some(if app_cursor { "\x1bOC" } else { "\x1b[C" }),
        "left" => Some(if app_cursor { "\x1bOD" } else { "\x1b[D" }),
        "home" => Some(if app_cursor { "\x1bOH" } else { "\x1b[H" }),
        "end" => Some(if app_cursor { "\x1bOF" } else { "\x1b[F" }),
        "pageup" => Some("\x1b[5~"),
        "pagedown" => Some("\x1b[6~"),
        "insert" => Some("\x1b[2~"),
        "delete" => Some("\x1b[3~"),
        "f1" => Some("\x1bOP"),
        "f2" => Some("\x1bOQ"),
        "f3" => Some("\x1bOR"),
        "f4" => Some("\x1bOS"),
        "f5" => Some("\x1b[15~"),
        "f6" => Some("\x1b[17~"),
        "f7" => Some("\x1b[18~"),
        "f8" => Some("\x1b[19~"),
        "f9" => Some("\x1b[20~"),
        "f10" => Some("\x1b[21~"),
        "f11" => Some("\x1b[23~"),
        "f12" => Some("\x1b[24~"),
        _ => None,
    };
    if let Some(seq) = named {
        // Arrow keys with modifiers use the xterm `CSI 1;<mod>` form.
        let modifier = 1 + (m.shift as u8) + 2 * (m.alt as u8) + 4 * (m.control as u8);
        if modifier > 1 && matches!(keystroke.key.as_str(), "up" | "down" | "right" | "left") {
            let last = seq.chars().last()?;
            return Some(format!("\x1b[1;{modifier}{last}").into_bytes());
        }
        return Some(seq.as_bytes().to_vec());
    }

    if m.platform {
        return None;
    }

    if m.control && !m.alt {
        // Ctrl+Shift+letter is left to the app's key bindings (new tab, paste).
        if m.shift && keystroke.key.len() == 1 && keystroke.key.as_bytes()[0].is_ascii_alphabetic()
        {
            return None;
        }
        let key = keystroke.key.as_bytes();
        if key.len() == 1 {
            let byte = match key[0] {
                c @ b'a'..=b'z' => c - b'a' + 1,
                b'@' | b' ' | b'2' => 0,
                b'[' | b'3' => 0x1b,
                b'\\' | b'4' => 0x1c,
                b']' | b'5' => 0x1d,
                b'^' | b'6' => 0x1e,
                b'_' | b'-' | b'7' => 0x1f,
                _ => return None,
            };
            return Some(vec![byte]);
        }
        return None;
    }

    let text = keystroke
        .key_char
        .clone()
        .or_else(|| (keystroke.key == "space").then(|| " ".to_string()))?;
    if m.alt {
        let mut bytes = vec![0x1b];
        bytes.extend_from_slice(text.as_bytes());
        return Some(bytes);
    }
    Some(text.into_bytes())
}
