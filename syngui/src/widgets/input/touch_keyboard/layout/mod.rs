use crate::input::Key;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TouchModifier {
    Shift,
    Ctrl,
    Alt,
    Super,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TouchPage {
    Letters,
    Symbols,
    Symbols2,
    Emoji,
}

pub const FLOAT_ICON: &str = "\u{E89F}";
pub const LANG_ICON: &str = "\u{E894}";
pub const HIDE_ICON: &str = "\u{E31A}";
pub const FN_ICON: &str = "\u{E312}";
pub const BACKSPACE_ICON: &str = "\u{E14A}";
pub const ENTER_ICON: &str = "\u{E31B}";
pub const SHIFT_ICON: &str = "\u{E5D8}";
pub const PASTE_ICON: &str = "\u{E14F}";
pub const UP_ICON: &str = "\u{E316}";
pub const DOWN_ICON: &str = "\u{E313}";
pub const LEFT_ICON: &str = "\u{E314}";
pub const RIGHT_ICON: &str = "\u{E315}";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TouchAction {
    Letter {
        lower: char,
        upper: char,
        key: Key,
    },
    Char {
        ch: char,
        key: Option<Key>,
    },
    Special {
        key: Key,
        repeat: bool,
    },
    Modifier(TouchModifier),
    Page(TouchPage),
    Layout,
    Fn,
    Float,
    Paste,
    Hide,
    Spacer,
}

#[derive(Debug, Clone)]
pub struct TouchKey {
    pub label: String,
    pub shifted: Option<String>,
    pub hint: Option<String>,
    pub action: TouchAction,
    pub width: f32,
    pub class: &'static str,
    pub alts: Vec<String>,
    pub long: Option<TouchAction>,
}

impl TouchKey {
    fn new(label: &str, action: TouchAction, width: f32, class: &'static str) -> Self {
        Self {
            label: label.into(),
            shifted: None,
            hint: None,
            action,
            width,
            class,
            alts: Vec::new(),
            long: None,
        }
    }

    fn letter(ch: char, key: Key) -> Self {
        let upper = ch.to_uppercase().next().unwrap_or(ch);
        let mut k = Self::new(
            &ch.to_string(),
            TouchAction::Letter {
                lower: ch,
                upper,
                key,
            },
            1.0,
            "tkb-key",
        );
        k.shifted = Some(upper.to_string());
        k
    }

    fn special(label: &str, action: TouchAction, width: f32) -> Self {
        Self::new(label, action, width, "tkb-key tkb-special")
    }

    fn repeat(label: &str, key: Key, width: f32) -> Self {
        Self::new(
            label,
            TouchAction::Special { key, repeat: true },
            width,
            "tkb-key tkb-special",
        )
    }

    fn alts(mut self, list: &[&str]) -> Self {
        self.alts = list.iter().map(|s| (*s).to_string()).collect();
        self
    }

    fn with_alts(mut self, list: Vec<String>) -> Self {
        self.alts = list;
        self
    }

    fn hint(mut self, h: &str) -> Self {
        self.hint = Some(h.into());
        self
    }

    fn wide(mut self, width: f32) -> Self {
        self.width = width;
        self
    }

    pub fn is_char(&self) -> bool {
        self.class == "tkb-key"
            && matches!(self.action, TouchAction::Letter { .. } | TouchAction::Char { .. })
    }

    pub fn is_letter(&self) -> bool {
        matches!(self.action, TouchAction::Letter { .. })
    }
}

pub struct TouchLang {
    pub name: &'static str,
    pub rows: [&'static str; 3],
}

pub const LANGS: &[TouchLang] = &[
    TouchLang {
        name: "EN",
        rows: ["qwertyuiop", "asdfghjkl", "zxcvbnm"],
    },
    TouchLang {
        name: "RU",
        rows: ["йцукенгшщзх", "фывапролджэ", "ячсмитьбю"],
    },
];

const ROW_KEYS: [&[Key]; 3] = [
    &[
        Key::Q,
        Key::W,
        Key::E,
        Key::R,
        Key::T,
        Key::Y,
        Key::U,
        Key::I,
        Key::O,
        Key::P,
        Key::BracketLeft,
    ],
    &[
        Key::A,
        Key::S,
        Key::D,
        Key::F,
        Key::G,
        Key::H,
        Key::J,
        Key::K,
        Key::L,
        Key::Semicolon,
        Key::Quote,
    ],
    &[
        Key::Z,
        Key::X,
        Key::C,
        Key::V,
        Key::B,
        Key::N,
        Key::M,
        Key::Comma,
        Key::Period,
    ],
];

const EMOJI_ROWS: [&str; 3] = [
    "😀😂🤣😊😍😘😎🤔😉🙂",
    "😅😭😢😡😱🥳🤗🙄👍👎",
    "👌🙏👏💪🔥🎉💯💖",
];

pub fn key_for_char(c: char) -> Option<Key> {
    Some(match c.to_ascii_lowercase() {
        'a' => Key::A,
        'b' => Key::B,
        'c' => Key::C,
        'd' => Key::D,
        'e' => Key::E,
        'f' => Key::F,
        'g' => Key::G,
        'h' => Key::H,
        'i' => Key::I,
        'j' => Key::J,
        'k' => Key::K,
        'l' => Key::L,
        'm' => Key::M,
        'n' => Key::N,
        'o' => Key::O,
        'p' => Key::P,
        'q' => Key::Q,
        'r' => Key::R,
        's' => Key::S,
        't' => Key::T,
        'u' => Key::U,
        'v' => Key::V,
        'w' => Key::W,
        'x' => Key::X,
        'y' => Key::Y,
        'z' => Key::Z,
        '0' | ')' => Key::Num0,
        '1' | '!' => Key::Num1,
        '2' | '@' => Key::Num2,
        '3' | '#' => Key::Num3,
        '4' | '$' => Key::Num4,
        '5' | '%' => Key::Num5,
        '6' | '^' => Key::Num6,
        '7' | '&' => Key::Num7,
        '8' | '*' => Key::Num8,
        '9' | '(' => Key::Num9,
        '-' | '_' => Key::Minus,
        '=' | '+' => Key::Equal,
        '[' | '{' => Key::BracketLeft,
        ']' | '}' => Key::BracketRight,
        ',' | '<' => Key::Comma,
        '.' | '>' => Key::Period,
        '/' | '?' => Key::Slash,
        ';' | ':' => Key::Semicolon,
        '\'' | '"' => Key::Quote,
        '`' | '~' => Key::Backquote,
        '\\' | '|' => Key::Backslash,
        ' ' => Key::Space,
        '\n' => Key::Enter,
        '\t' => Key::Tab,
        _ => return None,
    })
}

fn letter_alts(row: usize, i: usize, ch: char) -> Vec<String> {
    let mut out = Vec::new();
    let sym = match row {
        0 => "1234567890".chars().nth(i),
        1 => "@#$_&-+()".chars().nth(i),
        _ => "*\"':;!?".chars().nth(i),
    };
    match ch {
        'е' => out.push("ё".into()),
        'ь' => out.push("ъ".into()),
        _ => {}
    }
    if let Some(s) = sym {
        out.push(s.to_string());
    }
    out
}

fn sym(c: char) -> TouchKey {
    TouchKey::new(
        &c.to_string(),
        TouchAction::Char {
            ch: c,
            key: key_for_char(c),
        },
        1.0,
        "tkb-key",
    )
}

fn syms(s: &str) -> Vec<TouchKey> {
    s.chars().map(sym).collect()
}

pub fn columns(lang: &TouchLang) -> f32 {
    lang.rows
        .iter()
        .map(|r| r.chars().count() as f32)
        .fold(10.0, f32::max)
}

fn units(row: &[TouchKey]) -> f32 {
    row.iter().map(|k| k.width).sum()
}

fn pad_rows(rows: &mut [Vec<TouchKey>], max: f32) {
    for row in rows.iter_mut() {
        let extra = max - units(row);
        if extra > 0.05 {
            let spacer = || TouchKey::new("", TouchAction::Spacer, extra / 2.0, "tkb-spacer");
            row.insert(0, spacer());
            row.push(spacer());
        }
    }
}

fn edged(left: TouchKey, mid: Vec<TouchKey>, cols: f32) -> Vec<TouchKey> {
    let side = ((cols - units(&mid)) / 2.0).max(1.0);
    let mut row = vec![left.wide(side)];
    row.extend(mid);
    row.push(TouchKey::repeat(BACKSPACE_ICON, Key::Backspace, side));
    row
}

pub fn rows(page: TouchPage, lang: &TouchLang, number_row: bool) -> Vec<Vec<TouchKey>> {
    let cols = columns(lang);
    let mut out = Vec::new();
    match page {
        TouchPage::Letters => {
            if number_row {
                out.push(syms("1234567890"));
            }
            for (r, letters) in lang.rows.iter().enumerate() {
                let keys: Vec<TouchKey> = letters
                    .chars()
                    .zip(ROW_KEYS[r].iter())
                    .enumerate()
                    .map(|(i, (ch, key))| {
                        let mut k = TouchKey::letter(ch, *key).with_alts(letter_alts(r, i, ch));
                        if r == 0 && !number_row {
                            if let Some(d) = "1234567890".chars().nth(i) {
                                k.hint = Some(d.to_string());
                                k.alts.retain(|a| a != &d.to_string());
                                k.alts.insert(0, d.to_string());
                            }
                        }
                        k
                    })
                    .collect();
                out.push(if r == 2 {
                    edged(
                        TouchKey::special(SHIFT_ICON, TouchAction::Modifier(TouchModifier::Shift), 1.0),
                        keys,
                        cols,
                    )
                } else {
                    keys
                });
            }
        }
        TouchPage::Symbols => {
            out.push(syms("1234567890"));
            out.push(syms("@#$_&-+()/"));
            out.push(edged(
                TouchKey::special("=\\<", TouchAction::Page(TouchPage::Symbols2), 1.0),
                syms("*\"':;!?"),
                cols,
            ));
        }
        TouchPage::Symbols2 => {
            out.push(syms("~`|•√π÷×¶∆"));
            out.push(syms("£€¢^°={}<>"));
            out.push(edged(
                TouchKey::special("?123", TouchAction::Page(TouchPage::Symbols), 1.0),
                syms("\\©®™%[]"),
                cols,
            ));
        }
        TouchPage::Emoji => {
            for (i, s) in EMOJI_ROWS.iter().enumerate() {
                let mut row: Vec<TouchKey> = s
                    .chars()
                    .map(|c| {
                        TouchKey::new(
                            &c.to_string(),
                            TouchAction::Char { ch: c, key: None },
                            1.0,
                            "tkb-key",
                        )
                    })
                    .collect();
                if i == 2 {
                    row.push(TouchKey::repeat(BACKSPACE_ICON, Key::Backspace, 2.0));
                }
                out.push(row);
            }
        }
    }
    let n = out.len();
    pad_rows(&mut out[..n], cols);
    let layer = match page {
        TouchPage::Letters => TouchKey::special("?123", TouchAction::Page(TouchPage::Symbols), 1.5),
        _ => TouchKey::special("ABC", TouchAction::Page(TouchPage::Letters), 1.5),
    };
    let comma = TouchKey {
        long: Some(TouchAction::Page(TouchPage::Emoji)),
        ..sym(',')
    }
    .hint(":)");
    let space = TouchKey::special(
        lang.name,
        TouchAction::Special {
            key: Key::Space,
            repeat: false,
        },
        cols - 6.0,
    );
    out.push(vec![
        layer,
        comma,
        TouchKey::special(LANG_ICON, TouchAction::Layout, 1.0),
        space,
        sym('.').alts(&["!", "?", ",", ";", ":", "-", "\"", "'"]),
        TouchKey::special(
            ENTER_ICON,
            TouchAction::Special {
                key: Key::Enter,
                repeat: false,
            },
            1.5,
        ),
    ]);
    out
}

pub fn toolbar() -> Vec<TouchKey> {
    let k = |label: &str, key: Key, repeat: bool| {
        TouchKey::new(label, TouchAction::Special { key, repeat }, 1.0, "tkb-key tkb-fn")
    };
    let s = |label: &str, action: TouchAction| TouchKey::new(label, action, 1.0, "tkb-key tkb-fn");
    vec![
        k("Esc", Key::Escape, false),
        k("Tab", Key::Tab, false),
        s("Ctrl", TouchAction::Modifier(TouchModifier::Ctrl)),
        s("Alt", TouchAction::Modifier(TouchModifier::Alt)),
        k(LEFT_ICON, Key::Left, true),
        k(UP_ICON, Key::Up, true),
        k(DOWN_ICON, Key::Down, true),
        k(RIGHT_ICON, Key::Right, true),
        s(PASTE_ICON, TouchAction::Paste),
        s(FN_ICON, TouchAction::Fn),
        s(FLOAT_ICON, TouchAction::Float),
        s(HIDE_ICON, TouchAction::Hide),
    ]
}

pub fn fn_rows() -> Vec<Vec<TouchKey>> {
    fn k(label: &str, key: Key, repeat: bool) -> TouchKey {
        TouchKey::new(label, TouchAction::Special { key, repeat }, 1.0, "tkb-key tkb-fn")
    }
    fn f(n: u32) -> TouchKey {
        let key = match n {
            1 => Key::F1,
            2 => Key::F2,
            3 => Key::F3,
            4 => Key::F4,
            5 => Key::F5,
            6 => Key::F6,
            7 => Key::F7,
            8 => Key::F8,
            9 => Key::F9,
            10 => Key::F10,
            11 => Key::F11,
            _ => Key::F12,
        };
        TouchKey::new(
            &format!("F{n}"),
            TouchAction::Special { key, repeat: false },
            1.0,
            "tkb-key tkb-fn tkb-f",
        )
    }
    let row1 = vec![
        TouchKey::new("Win", TouchAction::Modifier(TouchModifier::Super), 1.0, "tkb-key tkb-fn"),
        k("Ins", Key::Insert, false),
        k("Del", Key::Delete, true),
        k("Home", Key::Home, false),
        k("End", Key::End, false),
        k("PgUp", Key::PageUp, true),
        k("PgDn", Key::PageDown, true),
    ];
    vec![row1, (1..=6).map(f).collect(), (7..=12).map(f).collect()]
}
