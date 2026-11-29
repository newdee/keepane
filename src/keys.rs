//! Logical keys: tmux-style names (`C-b`, `M-x`, `S-Up`, `F5`), parsing,
//! and conversion from raw Windows key records.

use serde::{Deserialize, Serialize};
use std::fmt;

/// Raw Windows `KEY_EVENT_RECORD`, forwarded verbatim so the server can hand it
/// to ConPTY in win32-input-mode without loss of fidelity. Here, where keys
/// are read from it, and passed on by `ipc` (which only carries it).
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub struct KeyRecord {
    pub down: bool,
    pub repeat: u16,
    pub vk: u16,
    pub sc: u16,
    pub ch: u16,
    pub ctrl: u32,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum KeyCode {
    Char(char),
    Enter,
    Escape,
    Tab,
    BSpace,
    Up,
    Down,
    Left,
    Right,
    Home,
    End,
    PPage,
    NPage,
    IC,
    DC,
    F(u8),
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Key {
    pub code: KeyCode,
    pub ctrl: bool,
    pub alt: bool,
    /// Only meaningful for non-character keys; for characters shift is folded
    /// into the character itself.
    pub shift: bool,
}

impl Key {
    pub const fn plain(code: KeyCode) -> Self {
        Key { code, ctrl: false, alt: false, shift: false }
    }
    pub const fn ch(c: char) -> Self {
        Key::plain(KeyCode::Char(c))
    }
    pub const fn ctrl(c: char) -> Self {
        Key { code: KeyCode::Char(c), ctrl: true, alt: false, shift: false }
    }
    pub const fn alt(c: char) -> Self {
        Key { code: KeyCode::Char(c), ctrl: false, alt: true, shift: false }
    }
    pub const fn with_ctrl(code: KeyCode) -> Self {
        Key { code, ctrl: true, alt: false, shift: false }
    }
    pub const fn with_alt(code: KeyCode) -> Self {
        Key { code, ctrl: false, alt: true, shift: false }
    }
    pub const fn with_shift(code: KeyCode) -> Self {
        Key { code, ctrl: false, alt: false, shift: true }
    }

    /// Parse a tmux-style key name.
    pub fn parse(s: &str) -> Option<Key> {
        let mut ctrl = false;
        let mut alt = false;
        let mut shift = false;
        let mut rest = s;
        loop {
            if let Some(r) = rest.strip_prefix("C-") {
                ctrl = true;
                rest = r;
            } else if let Some(r) = rest.strip_prefix("M-") {
                alt = true;
                rest = r;
            } else if let Some(r) = rest.strip_prefix("S-") {
                shift = true;
                rest = r;
            } else {
                break;
            }
            if rest.is_empty() {
                // "C--" style: the key itself is '-'
                return None;
            }
        }
        // Allow "C--" meaning ctrl + '-'.
        if rest.is_empty() && s.ends_with("--") {
            return Some(Key { code: KeyCode::Char('-'), ctrl, alt, shift: false });
        }
        let code = match rest {
            "Enter" | "Return" | "CR" => KeyCode::Enter,
            "Escape" | "Esc" => KeyCode::Escape,
            "Tab" => KeyCode::Tab,
            "BTab" => {
                shift = true;
                KeyCode::Tab
            }
            "BSpace" | "Backspace" | "BS" => KeyCode::BSpace,
            "Space" => KeyCode::Char(' '),
            "Up" => KeyCode::Up,
            "Down" => KeyCode::Down,
            "Left" => KeyCode::Left,
            "Right" => KeyCode::Right,
            "Home" => KeyCode::Home,
            "End" => KeyCode::End,
            "PPage" | "PageUp" | "PgUp" => KeyCode::PPage,
            "NPage" | "PageDown" | "PgDn" => KeyCode::NPage,
            "IC" | "Insert" => KeyCode::IC,
            "DC" | "Delete" => KeyCode::DC,
            _ => {
                if let Some(n) = rest.strip_prefix('F')
                    && let Ok(n) = n.parse::<u8>()
                    && (1..=24).contains(&n)
                {
                    return Some(Key { code: KeyCode::F(n), ctrl, alt, shift });
                }
                let mut it = rest.chars();
                let c = it.next()?;
                if it.next().is_some() {
                    return None;
                }
                KeyCode::Char(c)
            }
        };
        let shift = if matches!(code, KeyCode::Char(_)) { false } else { shift };
        let code = match code {
            // Fold ctrl-letter case: C-B == C-b.
            KeyCode::Char(c) if ctrl && c.is_ascii_uppercase() => KeyCode::Char(c.to_ascii_lowercase()),
            other => other,
        };
        Some(Key { code, ctrl, alt, shift })
    }
}

impl fmt::Display for Key {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.ctrl {
            f.write_str("C-")?;
        }
        if self.alt {
            f.write_str("M-")?;
        }
        if self.shift {
            f.write_str("S-")?;
        }
        match self.code {
            KeyCode::Char(' ') => f.write_str("Space"),
            KeyCode::Char(c) => write!(f, "{c}"),
            KeyCode::Enter => f.write_str("Enter"),
            KeyCode::Escape => f.write_str("Escape"),
            KeyCode::Tab => f.write_str("Tab"),
            KeyCode::BSpace => f.write_str("BSpace"),
            KeyCode::Up => f.write_str("Up"),
            KeyCode::Down => f.write_str("Down"),
            KeyCode::Left => f.write_str("Left"),
            KeyCode::Right => f.write_str("Right"),
            KeyCode::Home => f.write_str("Home"),
            KeyCode::End => f.write_str("End"),
            KeyCode::PPage => f.write_str("PPage"),
            KeyCode::NPage => f.write_str("NPage"),
            KeyCode::IC => f.write_str("IC"),
            KeyCode::DC => f.write_str("DC"),
            KeyCode::F(n) => write!(f, "F{n}"),
        }
    }
}

// Windows virtual key codes and control-key-state bits (winuser.h / wincon.h).
pub const VK_BACK: u16 = 0x08;
pub const VK_TAB: u16 = 0x09;
pub const VK_RETURN: u16 = 0x0D;
pub const VK_SHIFT: u16 = 0x10;
pub const VK_CONTROL: u16 = 0x11;
pub const VK_MENU: u16 = 0x12;
pub const VK_PAUSE: u16 = 0x13;
pub const VK_CAPITAL: u16 = 0x14;
pub const VK_ESCAPE: u16 = 0x1B;
/// `\` (US layout), `]`, `-`: the keys of C-\, C-], C-_ on a console.
pub const VK_OEM_5: u16 = 0xDC;
pub const VK_OEM_6: u16 = 0xDD;
pub const VK_OEM_MINUS: u16 = 0xBD;
pub const VK_SPACE: u16 = 0x20;
pub const VK_PRIOR: u16 = 0x21;
pub const VK_NEXT: u16 = 0x22;
pub const VK_END: u16 = 0x23;
pub const VK_HOME: u16 = 0x24;
pub const VK_LEFT: u16 = 0x25;
pub const VK_UP: u16 = 0x26;
pub const VK_RIGHT: u16 = 0x27;
pub const VK_DOWN: u16 = 0x28;
pub const VK_INSERT: u16 = 0x2D;
pub const VK_DELETE: u16 = 0x2E;
pub const VK_LWIN: u16 = 0x5B;
pub const VK_RWIN: u16 = 0x5C;
pub const VK_APPS: u16 = 0x5D;
pub const VK_F1: u16 = 0x70;
pub const VK_F24: u16 = 0x87;
pub const VK_NUMLOCK: u16 = 0x90;
pub const VK_SCROLL: u16 = 0x91;
pub const VK_LSHIFT: u16 = 0xA0;
pub const VK_RMENU: u16 = 0xA5;

pub const RIGHT_ALT_PRESSED: u32 = 0x0001;
pub const LEFT_ALT_PRESSED: u32 = 0x0002;
pub const RIGHT_CTRL_PRESSED: u32 = 0x0004;
pub const LEFT_CTRL_PRESSED: u32 = 0x0008;
pub const SHIFT_PRESSED: u32 = 0x0010;
pub const ENHANCED_KEY: u32 = 0x0100;

/// Character produced by a virtual key on a US layout when the console does
/// not supply one (typically when Ctrl is held).
fn vk_to_char(vk: u16, shift: bool) -> Option<char> {
    let c = match vk {
        0x30..=0x39 => {
            let d = (vk - 0x30) as u8;
            if shift { b")!@#$%^&*("[d as usize] as char } else { (b'0' + d) as char }
        }
        0x41..=0x5A => ((vk - 0x41) as u8 + b'a') as char,
        VK_SPACE => ' ',
        0xBA => {
            if shift {
                ':'
            } else {
                ';'
            }
        }
        0xBB => {
            if shift {
                '+'
            } else {
                '='
            }
        }
        0xBC => {
            if shift {
                '<'
            } else {
                ','
            }
        }
        0xBD => {
            if shift {
                '_'
            } else {
                '-'
            }
        }
        0xBE => {
            if shift {
                '>'
            } else {
                '.'
            }
        }
        0xBF => {
            if shift {
                '?'
            } else {
                '/'
            }
        }
        0xC0 => {
            if shift {
                '~'
            } else {
                '`'
            }
        }
        0xDB => {
            if shift {
                '{'
            } else {
                '['
            }
        }
        0xDC => {
            if shift {
                '|'
            } else {
                '\\'
            }
        }
        0xDD => {
            if shift {
                '}'
            } else {
                ']'
            }
        }
        0xDE => {
            if shift {
                '"'
            } else {
                '\''
            }
        }
        _ => return None,
    };
    Some(c)
}

/// A key as keepane's own keys read it: a character an input method gives
/// in its full-width form (Chinese, Japanese, Korean: `【` for `[`, `：` for
/// `:`, `Ａ` for `A`, `１` for `1`, the ideographic space for a space) as
/// the ASCII one on the keyboard. Only for the keys keepane answers itself
/// (after the prefix, copy mode, pickers, menus, y/n): what is typed into a
/// pane or a text prompt stays as typed.
pub fn ascii_form(k: Key) -> Key {
    let KeyCode::Char(c) = k.code else { return k };
    let ascii = match c {
        // The full-width forms of the ASCII characters, one for one.
        '\u{FF01}'..='\u{FF5E}' => char::from_u32(c as u32 - 0xFEE0).unwrap_or(c),
        '\u{3000}' => ' ',
        // What a Chinese input method types for the keys that have no
        // full-width form of their own.
        '【' | '「' | '『' => '[',
        '】' | '」' | '』' => ']',
        '《' | '〈' => '<',
        '》' | '〉' => '>',
        '“' | '”' => '"',
        '‘' | '’' => '\'',
        '。' => '.',
        '、' => '\\',
        '·' => '`',
        '￥' => '$',
        _ => c,
    };
    Key { code: KeyCode::Char(ascii), ..k }
}

/// The most presses one record stands for: a console that merged a held key
/// counts it in the record; past this the count is taken as noise.
pub const PRESSES_MOST: u16 = 64;

/// A record as the presses it stands for, each a record of one. A console
/// merges the repeats of a held key that arrive before they are read into
/// one record (`wRepeatCount`), so a record is not one press: a list moved
/// once per record moves a step where the key was held for twenty. A key-up,
/// or a record of 0 or 1, is itself.
pub fn each_press(r: KeyRecord) -> impl Iterator<Item = KeyRecord> {
    let n = if r.down { r.repeat.clamp(1, PRESSES_MOST) } else { 1 };
    std::iter::repeat_n(KeyRecord { repeat: 1, ..r }, usize::from(n))
}

/// Convert a raw key-down record into a logical key, if it represents one.
/// Modifier-only presses, key-ups and lone surrogate halves yield `None`.
pub fn key_from_record(r: &KeyRecord) -> Option<Key> {
    if !r.down {
        return None;
    }
    let cs = r.ctrl;
    let lalt = cs & LEFT_ALT_PRESSED != 0;
    let ralt = cs & RIGHT_ALT_PRESSED != 0;
    let lctrl = cs & LEFT_CTRL_PRESSED != 0;
    let rctrl = cs & RIGHT_CTRL_PRESSED != 0;
    let shift = cs & SHIFT_PRESSED != 0;
    // AltGr shows up as LeftCtrl+RightAlt and produces a real character.
    let altgr = ralt && lctrl && r.ch != 0;
    let alt = (lalt || ralt) && !altgr;
    let ctrl = (lctrl || rctrl) && !altgr;

    let special = match r.vk {
        VK_RETURN => Some(KeyCode::Enter),
        VK_ESCAPE => Some(KeyCode::Escape),
        VK_TAB => Some(KeyCode::Tab),
        VK_BACK => Some(KeyCode::BSpace),
        VK_UP => Some(KeyCode::Up),
        VK_DOWN => Some(KeyCode::Down),
        VK_LEFT => Some(KeyCode::Left),
        VK_RIGHT => Some(KeyCode::Right),
        VK_HOME => Some(KeyCode::Home),
        VK_END => Some(KeyCode::End),
        VK_PRIOR => Some(KeyCode::PPage),
        VK_NEXT => Some(KeyCode::NPage),
        VK_INSERT => Some(KeyCode::IC),
        VK_DELETE => Some(KeyCode::DC),
        VK_F1..=VK_F24 => Some(KeyCode::F((r.vk - VK_F1 + 1) as u8)),
        VK_SHIFT
        | VK_CONTROL
        | VK_MENU
        | VK_CAPITAL
        | VK_NUMLOCK
        | VK_SCROLL
        | VK_PAUSE
        | VK_LWIN
        | VK_RWIN
        | VK_APPS
        | VK_LSHIFT..=VK_RMENU => return None,
        _ => None,
    };
    if let Some(code) = special {
        return Some(Key { code, ctrl, alt, shift });
    }

    let c = if ctrl {
        // The console gives control characters (or nothing) here; recover the
        // logical key from the virtual key code instead.
        match vk_to_char(r.vk, shift) {
            Some(c) => c,
            None => {
                if r.ch == 0 || (0xD800..=0xDFFF).contains(&r.ch) {
                    return None;
                }
                char::from_u32(r.ch as u32)?
            }
        }
    } else {
        if r.ch == 0 {
            // Alt+key without a character (e.g. Alt+arrow handled above) or
            // a dead key: derive from the virtual key code if possible.
            return vk_to_char(r.vk, shift).map(|c| Key { code: KeyCode::Char(c), ctrl, alt, shift: false });
        }
        if (0xD800..=0xDFFF).contains(&r.ch) {
            return None;
        }
        let c = char::from_u32(r.ch as u32)?;
        if c.is_control() {
            // A control character with no Ctrl flag and no key code: a host
            // that hands input over as bytes (SSH, VS Code's terminal, a
            // console fed by a program) rather than as key records. Read it
            // the way a terminal does, byte 0x02 being C-b.
            return control_char_key(c, alt);
        }
        c
    };
    Some(Key { code: KeyCode::Char(c), ctrl, alt, shift: false })
}

/// keepane's key as a Windows console gives it, for ConPTY's
/// win32-input-mode, which reads keys by their key code: one record (two
/// for a character outside the BMP, as its halves), with the key code a US
/// keyboard types it with. What a key typed on another machine is made into
/// on Windows (`link_proto::Keys`): a Mac's Enter, a record with no key
/// code, reached PSReadLine as `m` (2026-11-29).
pub fn console_records(k: &Key) -> Vec<KeyRecord> {
    let mut ctrl = 0;
    if k.ctrl {
        ctrl |= LEFT_CTRL_PRESSED;
    }
    if k.alt {
        ctrl |= LEFT_ALT_PRESSED;
    }
    if k.shift {
        ctrl |= SHIFT_PRESSED;
    }
    let rec = |vk: u16, sc: u16, ch: u16, ctrl: u32| KeyRecord { down: true, repeat: 1, vk, sc, ch, ctrl };
    let one = |vk: u16, sc: u16, ch: u16| vec![rec(vk, sc, ch, ctrl)];
    match k.code {
        KeyCode::Enter => one(VK_RETURN, 0x1C, 0x0D),
        KeyCode::Tab => one(VK_TAB, 0x0F, 0x09),
        KeyCode::BSpace => one(VK_BACK, 0x0E, 0x08),
        KeyCode::Escape => one(VK_ESCAPE, 0x01, 0x1B),
        KeyCode::Up => one(VK_UP, 0x48, 0),
        KeyCode::Down => one(VK_DOWN, 0x50, 0),
        KeyCode::Left => one(VK_LEFT, 0x4B, 0),
        KeyCode::Right => one(VK_RIGHT, 0x4D, 0),
        KeyCode::Home => one(VK_HOME, 0x47, 0),
        KeyCode::End => one(VK_END, 0x4F, 0),
        KeyCode::PPage => one(VK_PRIOR, 0x49, 0),
        KeyCode::NPage => one(VK_NEXT, 0x51, 0),
        KeyCode::IC => one(VK_INSERT, 0x52, 0),
        KeyCode::DC => one(VK_DELETE, 0x53, 0),
        KeyCode::F(n @ 1..=24) => one(VK_F1 + u16::from(n) - 1, 0, 0),
        KeyCode::F(_) => Vec::new(),
        KeyCode::Char(c) => {
            let (vk, shifted) = char_vk(c).unwrap_or((0, false));
            let ctrl = if shifted { ctrl | SHIFT_PRESSED } else { ctrl };
            // Ctrl and a letter: the console gives the control character.
            if k.ctrl && c.is_ascii_alphabetic() {
                return vec![rec(vk, 0, (c.to_ascii_uppercase() as u16) & 0x1F, ctrl)];
            }
            let mut units = [0u16; 2];
            let units = c.encode_utf16(&mut units);
            let vk = if units.len() == 1 { vk } else { 0 };
            units.iter().map(|u| rec(vk, 0, *u, ctrl)).collect()
        }
    }
}

/// The key code a US keyboard types `c` with, and whether with Shift
/// (`vk_to_char` the other way); none for a character it has no key for.
fn char_vk(c: char) -> Option<(u16, bool)> {
    if c.is_ascii_uppercase() {
        return Some((c as u16, true));
    }
    let vks = (0x30..=0x39).chain(0x41..=0x5A).chain([VK_SPACE]).chain(0xBA..=0xC0).chain(0xDB..=0xDE);
    for vk in vks {
        for shift in [false, true] {
            if vk_to_char(vk, shift) == Some(c) {
                return Some((vk, shift));
            }
        }
    }
    None
}
/// The key a control character stands for, read as tmux reads it: Tab for
/// 0x09, Enter for 0x0d, Escape for 0x1b, BSpace for 0x7f, C-a..C-z for the
/// rest of 0x01..0x1a (0x08 stays C-h and 0x0a C-j, so `bind -n C-h` and
/// `bind -n C-j` hold), and C-\ C-] C-^ C-_ for the others. (NUL cannot
/// get here: a record with character 0 carries no character at all.)
fn control_char_key(c: char, alt: bool) -> Option<Key> {
    let code = c as u32;
    let key = |code: KeyCode, ctrl: bool| Some(Key { code, ctrl, alt, shift: false });
    match code {
        0x7f => key(KeyCode::BSpace, false),
        0x09 => key(KeyCode::Tab, false),
        0x0d => key(KeyCode::Enter, false),
        0x1b => key(KeyCode::Escape, false),
        0x01..=0x1a => key(KeyCode::Char((b'a' + (code as u8 - 1)) as char), true),
        0x1c => key(KeyCode::Char('\\'), true),
        0x1d => key(KeyCode::Char(']'), true),
        0x1e => key(KeyCode::Char('^'), true),
        0x1f => key(KeyCode::Char('_'), true),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// keepane's key as console records reads back as the same key (as
    /// `key_from_record` reads a console's): every character, named key and
    /// modifier, but Ctrl with a capital (a console gives Ctrl+Shift+A as
    /// C-a, so keepane never has it). Enter has Enter's key code, Ctrl+C the
    /// C key with Ctrl, as ConPTY reads them.
    #[test]
    fn a_key_as_console_records_is_the_same_key() {
        let mut codes: Vec<KeyCode> = (0x20u8..0x7f).map(|b| KeyCode::Char(b as char)).collect();
        codes.extend("中é😀€".chars().map(KeyCode::Char));
        codes.extend([
            KeyCode::Enter,
            KeyCode::Escape,
            KeyCode::Tab,
            KeyCode::BSpace,
            KeyCode::Up,
            KeyCode::Down,
            KeyCode::Left,
            KeyCode::Right,
            KeyCode::Home,
            KeyCode::End,
            KeyCode::PPage,
            KeyCode::NPage,
            KeyCode::IC,
            KeyCode::DC,
        ]);
        codes.extend((1..=24).map(KeyCode::F));
        let mut bad = Vec::new();
        for code in codes {
            for m in 0..8u8 {
                let is_char = matches!(code, KeyCode::Char(_));
                let key = Key { code, ctrl: m & 1 != 0, alt: m & 2 != 0, shift: m & 4 != 0 && !is_char };
                if key.ctrl && matches!(code, KeyCode::Char(c) if c.is_ascii_uppercase()) {
                    continue;
                }
                let recs = console_records(&key);
                // Outside the BMP: its two halves, as a console gives them (put
                // together where they are read, not by `key_from_record`).
                if let KeyCode::Char(c) = code
                    && c.len_utf16() == 2
                {
                    let mut units = [0u16; 2];
                    c.encode_utf16(&mut units);
                    assert_eq!(recs.iter().map(|r| r.ch).collect::<Vec<_>>(), units, "{key:?}");
                    continue;
                }
                let back: Vec<Key> = recs.iter().filter_map(key_from_record).collect();
                if back != [key] {
                    bad.push(format!("{key:?} -> {recs:?} -> {back:?}"));
                }
            }
        }
        assert!(bad.is_empty(), "{} keys differ:\n{}", bad.len(), bad.join("\n"));
        let enter = console_records(&Key::parse("Enter").unwrap())[0];
        assert_eq!((enter.vk, enter.ch), (VK_RETURN, 0x0D));
        let ctrl_c = console_records(&Key::parse("C-c").unwrap())[0];
        assert_eq!((ctrl_c.vk, ctrl_c.ch, ctrl_c.ctrl), (u16::from(b'C'), 0x03, LEFT_CTRL_PRESSED));
        let s_enter = console_records(&Key::parse("S-Enter").unwrap())[0];
        assert_eq!((s_enter.vk, s_enter.ctrl), (VK_RETURN, SHIFT_PRESSED), "Shift+Enter, as PSReadLine reads it");
    }
    /// Every key that is not a character comes back from its name alone,
    /// as it goes between machines (`link_proto::Key::named`; modifiers and
    /// characters go in fields of their own).
    #[test]
    fn every_named_key_comes_back_from_its_name() {
        let codes = [
            KeyCode::Enter,
            KeyCode::Escape,
            KeyCode::Tab,
            KeyCode::BSpace,
            KeyCode::Up,
            KeyCode::Down,
            KeyCode::Left,
            KeyCode::Right,
            KeyCode::Home,
            KeyCode::End,
            KeyCode::PPage,
            KeyCode::NPage,
            KeyCode::IC,
            KeyCode::DC,
        ]
        .into_iter()
        .chain((1..=24).map(KeyCode::F));
        for code in codes {
            let key = Key { code, ctrl: false, alt: false, shift: false };
            assert_eq!(Key::parse(&key.to_string()), Some(key), "{key:?}");
        }
    }
    /// What a Chinese input method types for a key, read as the key.
    #[test]
    fn full_width_keys_read_as_their_ascii_form() {
        for (typed, key) in [
            ('【', '['),
            ('】', ']'),
            ('：', ':'),
            ('？', '?'),
            ('，', ','),
            ('；', ';'),
            ('！', '!'),
            ('（', '('),
            ('）', ')'),
            ('《', '<'),
            ('》', '>'),
            ('“', '"'),
            ('’', '\''),
            ('。', '.'),
            ('、', '\\'),
            ('·', '`'),
            ('￥', '$'),
            ('～', '~'),
            ('Ａ', 'A'),
            ('ｚ', 'z'),
            ('１', '1'),
            ('\u{3000}', ' '),
        ] {
            assert_eq!(ascii_form(Key::ch(typed)), Key::ch(key), "{typed}");
        }
        assert_eq!(ascii_form(Key::ctrl('ｂ')), Key::ctrl('b'), "modifiers kept");
        for same in ['中', 'a', '[', 'é'] {
            assert_eq!(ascii_form(Key::ch(same)), Key::ch(same), "{same}: as it is");
        }
        assert_eq!(ascii_form(Key::plain(KeyCode::Enter)), Key::plain(KeyCode::Enter));
    }

    fn rec(vk: u16, ch: u16, ctrl: u32) -> KeyRecord {
        KeyRecord { down: true, repeat: 1, vk, sc: 0, ch, ctrl }
    }

    /// A record of a held key the console merged stands for that many
    /// presses, each a record of one; a key-up and a record of 0 or 1 are one.
    #[test]
    fn a_merged_record_is_as_many_presses() {
        let j = KeyRecord { repeat: 5, ..rec(0x4A, u16::from(b'j'), 0) };
        let presses: Vec<KeyRecord> = each_press(j).collect();
        assert_eq!(presses, vec![KeyRecord { repeat: 1, ..j }; 5]);
        assert_eq!(each_press(KeyRecord { repeat: 1, ..j }).count(), 1, "one as it is");
        assert_eq!(each_press(KeyRecord { repeat: 0, ..j }).count(), 1, "0 is still a press");
        assert_eq!(each_press(KeyRecord { down: false, ..j }).count(), 1, "a key-up is one, whatever it says");
        assert_eq!(each_press(KeyRecord { repeat: 5000, ..j }).count(), usize::from(PRESSES_MOST), "capped");
    }

    /// Input handed over as bytes (no Ctrl flag, no key code) still reads
    /// as the keys a terminal would make of it; with a key code and the
    /// Ctrl flag (Windows Terminal, a real console) nothing changes.
    #[test]
    fn control_bytes_without_a_key_code_are_ctrl_keys() {
        assert_eq!(key_from_record(&rec(0, 0x02, 0)), Some(Key::ctrl('b')), "the prefix as a byte");
        assert_eq!(key_from_record(&rec(0, 0x01, 0)), Some(Key::ctrl('a')));
        assert_eq!(key_from_record(&rec(0, 0x1a, 0)), Some(Key::ctrl('z')));
        assert_eq!(key_from_record(&rec(0, 0x0d, 0)), Some(Key::plain(KeyCode::Enter)));
        assert_eq!(key_from_record(&rec(0, 0x09, 0)), Some(Key::plain(KeyCode::Tab)));
        // As tmux reads them: 0x08 and 0x0a are C-h and C-j, so the
        // pane-movement bindings people make with them still fire.
        assert_eq!(key_from_record(&rec(0, 0x08, 0)), Some(Key::ctrl('h')));
        assert_eq!(key_from_record(&rec(0, 0x0a, 0)), Some(Key::ctrl('j')));
        assert_eq!(key_from_record(&rec(0, 0x1f, 0)), Some(Key::ctrl('_')));
        assert_eq!(key_from_record(&rec(0, 0x7f, 0)), Some(Key::plain(KeyCode::BSpace)));
        assert_eq!(key_from_record(&rec(0, 0x1b, 0)), Some(Key::plain(KeyCode::Escape)));
        assert_eq!(key_from_record(&rec(0, 0x1d, 0)), Some(Key::ctrl(']')));
        // The full record, as Windows Terminal and conhost send it: unchanged.
        assert_eq!(key_from_record(&rec(b'B' as u16, 0x02, LEFT_CTRL_PRESSED)), Some(Key::ctrl('b')));
        // Alt with a control byte: M-C-b.
        assert_eq!(
            key_from_record(&rec(0, 0x02, LEFT_ALT_PRESSED)),
            Some(Key { code: KeyCode::Char('b'), ctrl: true, alt: true, shift: false })
        );
    }

    #[test]
    fn parse_names() {
        assert_eq!(Key::parse("C-b"), Some(Key::ctrl('b')));
        assert_eq!(Key::parse("C-B"), Some(Key::ctrl('b')));
        assert_eq!(Key::parse("M-x"), Some(Key::alt('x')));
        assert_eq!(Key::parse("S-Up"), Some(Key::with_shift(KeyCode::Up)));
        assert_eq!(Key::parse("C-M-Left"), Some(Key { code: KeyCode::Left, ctrl: true, alt: true, shift: false }));
        assert_eq!(Key::parse("F12"), Some(Key::plain(KeyCode::F(12))));
        assert_eq!(Key::parse("Space"), Some(Key::ch(' ')));
        assert_eq!(Key::parse("%"), Some(Key::ch('%')));
        assert_eq!(Key::parse("\""), Some(Key::ch('"')));
        assert_eq!(Key::parse("C--"), Some(Key::ctrl('-')));
        assert_eq!(Key::parse("F99"), None);
        assert_eq!(Key::parse("abc"), None);
        assert_eq!(Key::parse(""), None);
    }

    #[test]
    fn display_roundtrip() {
        for name in ["C-b", "M-x", "S-Up", "F5", "Space", "Enter", "C-M-S-Left", "x", "PPage"] {
            let k = Key::parse(name).unwrap();
            assert_eq!(k.to_string(), name);
            assert_eq!(Key::parse(&k.to_string()), Some(k));
        }
    }

    /// Every byte as a bare record: each C0 byte and DEL is some key, each
    /// printable one is itself, and the C1 range is nothing.
    #[test]
    fn every_bare_byte() {
        let (mut c0, mut printable, mut none) = (0, 0, 0);
        for b in 0x01u16..=0xff {
            let got = key_from_record(&rec(0, b, 0));
            match b {
                0x01..=0x1f | 0x7f => {
                    let k = got.unwrap_or_else(|| panic!("{b:#x}"));
                    assert!(!k.alt && !k.shift, "{b:#x}: {k}");
                    c0 += 1;
                }
                0x80..=0x9f => {
                    assert_eq!(got, None, "{b:#x}");
                    none += 1;
                }
                _ => {
                    assert_eq!(got, Some(Key::ch(char::from_u32(b as u32).unwrap())), "{b:#x}");
                    printable += 1;
                }
            }
        }
        assert_eq!((c0, printable, none), (32, 191, 32));
    }

    #[test]
    fn records_to_keys() {
        // Ctrl+B: console reports ch=0x02.
        assert_eq!(key_from_record(&rec(0x42, 0x02, LEFT_CTRL_PRESSED)), Some(Key::ctrl('b')));
        // Plain 'B' with shift is the character 'B'.
        assert_eq!(key_from_record(&rec(0x42, b'B' as u16, SHIFT_PRESSED)), Some(Key::ch('B')));
        // Enter.
        assert_eq!(key_from_record(&rec(VK_RETURN, 13, 0)), Some(Key::plain(KeyCode::Enter)));
        // Shift+Enter keeps its shift flag.
        assert_eq!(key_from_record(&rec(VK_RETURN, 13, SHIFT_PRESSED)), Some(Key::with_shift(KeyCode::Enter)));
        // Modifier alone.
        assert_eq!(key_from_record(&rec(VK_CONTROL, 0, LEFT_CTRL_PRESSED)), None);
        // Key up.
        let mut up = rec(0x42, b'b' as u16, 0);
        up.down = false;
        assert_eq!(key_from_record(&up), None);
        // AltGr+2 on a German layout gives '²' with LCTRL|RALT: not ctrl, not alt.
        assert_eq!(key_from_record(&rec(0x32, 0xB2, LEFT_CTRL_PRESSED | RIGHT_ALT_PRESSED)), Some(Key::ch('²')));
        // Alt+x.
        assert_eq!(key_from_record(&rec(0x58, b'x' as u16, LEFT_ALT_PRESSED)), Some(Key::alt('x')));
        // Ctrl+Space.
        assert_eq!(key_from_record(&rec(VK_SPACE, 0x20, LEFT_CTRL_PRESSED)), Some(Key::ctrl(' ')));
        // F1.
        assert_eq!(key_from_record(&rec(VK_F1, 0, 0)), Some(Key::plain(KeyCode::F(1))));
        // Lone surrogate is not a logical key.
        assert_eq!(key_from_record(&rec(0, 0xD83D, 0)), None);
    }
}
