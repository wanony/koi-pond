use gpui::Keystroke;

/// Translate a GPUI `Keystroke` into VT100/xterm terminal input bytes.
pub fn keystroke_to_vt(ks: &Keystroke, app_cursor: bool) -> Option<Vec<u8>> {
    let ctrl = ks.modifiers.control;
    let alt = ks.modifiers.alt;
    let shift = ks.modifiers.shift;

    // Ctrl + single ASCII letter -> control code 0x01..=0x1A
    if ctrl && !alt && ks.key.len() == 1 {
        let ch = ks.key.as_bytes()[0];
        if ch.is_ascii_alphabetic() {
            let code = ch.to_ascii_lowercase() - b'a' + 1;
            return Some(vec![code]);
        }
        match ch {
            b'[' => return Some(vec![0x1b]),
            b'\\' => return Some(vec![0x1c]),
            b']' => return Some(vec![0x1d]),
            b'^' | b'6' => return Some(vec![0x1e]),
            b'_' | b'-' => return Some(vec![0x1f]),
            b' ' | b'2' => return Some(vec![0x00]),
            _ => {}
        }
    }

    let bytes: Vec<u8> = match ks.key.as_str() {
        "enter" => {
            if shift {
                // Shift+Enter newline for modern agents (Claude Code, Codex)
                b"\x1b[13;2u".to_vec()
            } else {
                b"\r".to_vec()
            }
        }
        "backspace" => {
            if ctrl {
                vec![0x17] // Ctrl+W word erase
            } else {
                vec![0x7f]
            }
        }
        "tab" => {
            if shift {
                b"\x1b[Z".to_vec()
            } else {
                b"\t".to_vec()
            }
        }
        "escape" => vec![0x1b],
        "up" => if app_cursor { b"\x1bOA" } else { b"\x1b[A" }.to_vec(),
        "down" => if app_cursor { b"\x1bOB" } else { b"\x1b[B" }.to_vec(),
        "right" => if app_cursor { b"\x1bOC" } else { b"\x1b[C" }.to_vec(),
        "left" => if app_cursor { b"\x1bOD" } else { b"\x1b[D" }.to_vec(),
        "home" => b"\x1b[H".to_vec(),
        "end" => b"\x1b[F".to_vec(),
        "delete" => b"\x1b[3~".to_vec(),
        "insert" => b"\x1b[2~".to_vec(),
        "pageup" => b"\x1b[5~".to_vec(),
        "pagedown" => b"\x1b[6~".to_vec(),
        "f1" => b"\x1bOP".to_vec(),
        "f2" => b"\x1bOQ".to_vec(),
        "f3" => b"\x1bOR".to_vec(),
        "f4" => b"\x1bOS".to_vec(),
        "f5" => b"\x1b[15~".to_vec(),
        "f6" => b"\x1b[17~".to_vec(),
        "f7" => b"\x1b[18~".to_vec(),
        "f8" => b"\x1b[19~".to_vec(),
        "f9" => b"\x1b[20~".to_vec(),
        "f10" => b"\x1b[21~".to_vec(),
        "f11" => b"\x1b[23~".to_vec(),
        "f12" => b"\x1b[24~".to_vec(),
        _ => {
            if let Some(kc) = &ks.key_char
                && !kc.is_empty()
                && !ctrl
            {
                let mut out = Vec::new();
                if alt {
                    out.push(0x1b);
                }
                out.extend_from_slice(kc.as_bytes());
                return Some(out);
            }
            if alt && ks.key.len() == 1 {
                let mut out = vec![0x1b];
                out.extend_from_slice(ks.key.as_bytes());
                return Some(out);
            }
            return None;
        }
    };

    Some(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::Modifiers;

    fn ks(key: &str, key_char: Option<&str>, ctrl: bool, shift: bool, alt: bool) -> Keystroke {
        Keystroke {
            modifiers: Modifiers {
                control: ctrl,
                shift,
                alt,
                platform: false,
                function: false,
            },
            key: key.to_string(),
            key_char: key_char.map(str::to_string),
        }
    }

    #[test]
    fn encodes_control_and_navigation_keys() {
        assert_eq!(keystroke_to_vt(&ks("c", None, true, false, false), false), Some(vec![0x03]));
        assert_eq!(keystroke_to_vt(&ks("enter", None, false, false, false), false), Some(b"\r".to_vec()));
        assert_eq!(
            keystroke_to_vt(&ks("enter", None, false, true, false), false),
            Some(b"\x1b[13;2u".to_vec())
        );
        assert_eq!(keystroke_to_vt(&ks("up", None, false, false, false), false), Some(b"\x1b[A".to_vec()));
        assert_eq!(keystroke_to_vt(&ks("up", None, false, false, false), true), Some(b"\x1bOA".to_vec()));
        assert_eq!(keystroke_to_vt(&ks("a", Some("a"), false, false, false), false), Some(b"a".to_vec()));
    }
}
