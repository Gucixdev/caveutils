//! Keys, as the terminal sends them and as options name them. Ported from `fzf/term.c` and `fzf/keys.c`.

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Code {
    Char(char),
    Enter,
    Tab,
    BackTab,
    Esc,
    Backspace,
    Up,
    Down,
    Left,
    Right,
    Home,
    End,
    PageUp,
    PageDown,
    Insert,
    Delete,
    F(u8),
    Click,
    DoubleClick,
    RightClick,
    ScrollUp,
    ScrollDown,
}

pub const SHIFT: u8 = 1;
pub const ALT: u8 = 2;
pub const CTRL: u8 = 4;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Key {
    pub code: Code,
    pub mods: u8,
}

impl Key {
    pub const fn plain(code: Code) -> Key {
        Key { code, mods: 0 }
    }
    pub const fn ctrl(c: char) -> Key {
        Key { code: Code::Char(c), mods: CTRL }
    }
}

#[derive(PartialEq, Eq, Debug)]
pub enum Input {
    Key(Key),
    /// A mouse button or the wheel, at a column and row counted from 0.
    Mouse(Key, usize, usize),
    Paste(Vec<u8>),
    /// The answer to a question about where the cursor is: row and column from 1.
    Cursor(usize, usize),
}

const PASTE_START: &[u8] = b"\x1b[200~";
const PASTE_END: &[u8] = b"\x1b[201~";

/// How long to wait for the rest of bytes that do not make an input yet.
pub fn patience_ms(buf: &[u8]) -> u64 {
    if buf.starts_with(PASTE_START) { 500 } else { 25 }
}

fn key(code: Code) -> Option<Input> {
    Some(Input::Key(Key::plain(code)))
}

/// The modifier parameter of xterm: one more than the bits of shift, alt and ctrl.
fn modifiers(parameter: usize) -> u8 {
    (parameter.saturating_sub(1) & 7) as u8
}

/// Takes one input off the front of `buf`: how many bytes it used and what they mean (nothing of interest: None).
/// None as a whole says that the bytes are the start of something longer; with `flush` no more is waited for.
pub fn decode(buf: &[u8], flush: bool) -> Option<(usize, Option<Input>)> {
    let &first = buf.first()?;
    match first {
        0x1b => escape(buf, flush),
        13 => Some((1, key(Code::Enter))),
        9 => Some((1, key(Code::Tab))),
        127 => Some((1, key(Code::Backspace))),
        0 => Some((1, Some(Input::Key(Key::ctrl(' '))))),
        1..=26 => Some((1, Some(Input::Key(Key::ctrl((b'a' + first - 1) as char))))),
        28..=31 => Some((1, Some(Input::Key(Key::ctrl(['\\', ']', '^', '_'][first as usize - 28]))))),
        _ => {
            let len = match first {
                0xc2..=0xdf => 2,
                0xe0..=0xef => 3,
                0xf0..=0xf4 => 4,
                _ => 1,
            };
            if buf.len() < len && !flush && buf[1..].iter().all(|&b| b & 0xc0 == 0x80) {
                return None;
            }
            match buf.get(..len).and_then(|b| std::str::from_utf8(b).ok()) {
                Some(s) => Some((len, s.chars().next().and_then(|c| key(Code::Char(c))))),
                None => Some((1, key(Code::Char(char::REPLACEMENT_CHARACTER)))),
            }
        }
    }
}

fn escape(buf: &[u8], flush: bool) -> Option<(usize, Option<Input>)> {
    let incomplete = |used: usize, input: Option<Input>| flush.then_some((used, input));
    match buf.get(1) {
        None => incomplete(1, key(Code::Esc)),
        // the Linux console sends F1 to F5 as ESC [ [ A to E
        Some(b'[') if buf.get(2) == Some(&b'[') => match buf.get(3) {
            Some(&c @ b'A'..=b'E') => Some((4, key(Code::F(c - b'A' + 1)))),
            Some(_) => Some((4, None)),
            None => incomplete(buf.len(), None),
        },
        Some(b'[') => csi(buf, flush),
        Some(b'O') if buf.len() >= 3 => {
            let code = match buf[2] {
                c @ b'P'..=b'S' => Some(Code::F(c - b'P' + 1)),
                b'A' => Some(Code::Up),
                b'B' => Some(Code::Down),
                b'C' => Some(Code::Right),
                b'D' => Some(Code::Left),
                b'H' => Some(Code::Home),
                b'F' => Some(Code::End),
                _ => None,
            };
            Some((3, code.and_then(key)))
        }
        Some(b'O') if !flush => None,
        // anything else after an escape is that key with alt
        Some(_) => {
            let (used, input) = decode(&buf[1..], flush)?;
            let with_alt = |k: Key| Key { mods: k.mods | ALT, ..k };
            let input = input.map(|input| match input {
                Input::Key(k) => Input::Key(with_alt(k)),
                other => other,
            });
            Some((used + 1, input))
        }
    }
}

/// `ESC [`, an optional `<`, `?` or `>`, numbers, and a final letter or `~`.
fn csi(buf: &[u8], flush: bool) -> Option<(usize, Option<Input>)> {
    let lead = buf.get(2).copied().filter(|b| matches!(b, b'<' | b'?' | b'>'));
    let mut i = if lead.is_some() { 3 } else { 2 };
    let mut numbers = [0usize; 8];
    let mut count = 0;
    while let Some(&c) = buf.get(i) {
        match c {
            b'0'..=b'9' => {
                count = count.max(1);
                if count <= numbers.len() {
                    numbers[count - 1] = (numbers[count - 1] * 10 + (c - b'0') as usize).min(1 << 24);
                }
            }
            b';' | b':' => count = count.max(1) + 1,
            0x20..=0x2f => {}
            _ => break,
        }
        i += 1;
    }
    let Some(&last) = buf.get(i) else {
        return match flush {
            // "ESC [" and nothing more is alt-[
            true if buf.len() == 2 => Some((2, Some(Input::Key(Key { code: Code::Char('['), mods: ALT })))),
            true => Some((buf.len(), None)),
            false => None,
        };
    };
    let used = i + 1;
    let [a, b, c, ..] = numbers;
    if lead == Some(b'<') && matches!(last, b'M' | b'm') {
        // SGR mouse: button; column; row. Releases and movements are of no interest.
        let code = match (a & 64 != 0, a & 3) {
            _ if a & 32 != 0 => None,
            (true, 0) => Some(Code::ScrollUp),
            (true, 1) => Some(Code::ScrollDown),
            (false, 0) if last == b'M' => Some(Code::Click),
            (false, 2) if last == b'M' => Some(Code::RightClick),
            _ => None,
        };
        let mods = (if a & 4 != 0 { SHIFT } else { 0 }) | (if a & 8 != 0 { ALT } else { 0 }) | (if a & 16 != 0 { CTRL } else { 0 });
        return Some((used, code.map(|code| Input::Mouse(Key { code, mods }, b.saturating_sub(1), c.saturating_sub(1)))));
    }
    if lead.is_some() {
        return Some((used, None));
    }
    let mut mods = if count > 1 { modifiers(b) } else { 0 };
    let code = match last {
        b'A' => Code::Up,
        b'B' => Code::Down,
        b'C' => Code::Right,
        b'D' => Code::Left,
        b'H' => Code::Home,
        b'F' => Code::End,
        b'Z' => {
            mods = 0;
            Code::BackTab
        }
        b'P' => Code::F(1),
        b'Q' => Code::F(2),
        b'R' if count == 2 => return Some((used, Some(Input::Cursor(a, b)))),
        b'R' => Code::F(3),
        b'S' => Code::F(4),
        b'~' => match a {
            1 | 7 => Code::Home,
            2 => Code::Insert,
            3 => Code::Delete,
            4 | 8 => Code::End,
            5 => Code::PageUp,
            6 => Code::PageDown,
            11..=15 => Code::F(a as u8 - 10),
            17..=21 => Code::F(a as u8 - 11),
            23 | 24 => Code::F(a as u8 - 12),
            200 => {
                let body = &buf[used..];
                return match body.windows(PASTE_END.len()).position(|w| w == PASTE_END) {
                    Some(at) => Some((used + at + PASTE_END.len(), Some(Input::Paste(body[..at].to_vec())))),
                    None => flush.then(|| (buf.len(), Some(Input::Paste(body.to_vec())))),
                };
            }
            _ => return Some((used, None)),
        },
        _ => return Some((used, None)),
    };
    Some((used, Some(Input::Key(Key { code, mods }))))
}

/// A key as `--expect` names it.
pub fn parse_name(name: &str) -> Option<Key> {
    let mut mods = 0;
    let mut rest = name;
    loop {
        let lower = rest.to_ascii_lowercase();
        let prefix = [("ctrl-", CTRL), ("alt-", ALT), ("shift-", SHIFT)]
            .into_iter()
            .find(|(p, _)| lower.starts_with(p) && lower.len() > p.len() && lower != "shift-tab");
        let Some((prefix, bit)) = prefix else { break };
        mods |= bit;
        rest = &rest[prefix.len()..];
    }
    let lower = rest.to_ascii_lowercase();
    let code = match &*lower {
        "enter" | "return" => Code::Enter,
        "space" => Code::Char(' '),
        "tab" => Code::Tab,
        "btab" | "shift-tab" => Code::BackTab,
        "esc" | "escape" => Code::Esc,
        "bspace" | "bs" | "backspace" => Code::Backspace,
        "del" | "delete" => Code::Delete,
        "ins" | "insert" => Code::Insert,
        "up" => Code::Up,
        "down" => Code::Down,
        "left" => Code::Left,
        "right" => Code::Right,
        "home" => Code::Home,
        "end" => Code::End,
        "pgup" | "page-up" => Code::PageUp,
        "pgdn" | "page-down" => Code::PageDown,
        "click" | "left-click" => Code::Click,
        "double-click" => Code::DoubleClick,
        "right-click" => Code::RightClick,
        "scroll-up" => Code::ScrollUp,
        "scroll-down" => Code::ScrollDown,
        _ => match lower.strip_prefix('f').and_then(|n| n.parse::<u8>().ok()) {
            Some(n @ 1..=12) => Code::F(n),
            _ => {
                let mut chars = rest.chars();
                let c = chars.next()?;
                if chars.next().is_some() {
                    return None;
                }
                Code::Char(c)
            }
        },
    };
    if mods & CTRL != 0 {
        if let Code::Char(c) = code {
            let c = match c.to_ascii_lowercase() {
                '/' => '_',
                '@' => ' ',
                c => c,
            };
            return Some(match c {
                'i' if mods == CTRL => Key::plain(Code::Tab),
                'm' if mods == CTRL => Key::plain(Code::Enter),
                '[' if mods == CTRL => Key::plain(Code::Esc),
                'a'..='z' | '_' | '\\' | ']' | '^' | ' ' => Key { code: Code::Char(c), mods },
                _ => return None,
            });
        }
    }
    Some(Key { code, mods })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all(mut bytes: &[u8]) -> Vec<Input> {
        let mut out = Vec::new();
        while let Some((used, input)) = decode(bytes, true) {
            out.extend(input);
            bytes = &bytes[used..];
        }
        out
    }

    #[test]
    fn what_terminals_send() {
        let k = |code, mods| Input::Key(Key { code, mods });
        assert_eq!(all(b"a\xc5\x82\r"), [k(Code::Char('a'), 0), k(Code::Char('ł'), 0), k(Code::Enter, 0)]);
        assert_eq!(all(b"\x1b[A\x1bOB\x1b[1;5C\x1b[3~\x1b[Z"), [k(Code::Up, 0), k(Code::Down, 0), k(Code::Right, CTRL), k(Code::Delete, 0), k(Code::BackTab, 0)]);
        assert_eq!(all(b"\x1bb\x1b\x7f\x1b"), [k(Code::Char('b'), ALT), k(Code::Backspace, ALT), k(Code::Esc, 0)]);
        assert_eq!(all(b"\x15\x1f\x1b[24~\x1b[[C"), [k(Code::Char('u'), CTRL), k(Code::Char('_'), CTRL), k(Code::F(12), 0), k(Code::F(3), 0)]);
        assert_eq!(all(b"\x1b[200~a b\x1b[201~x"), [Input::Paste(b"a b".to_vec()), k(Code::Char('x'), 0)]);
        assert_eq!(all(b"\x1b[<0;5;3M\x1b[<0;5;3m\x1b[<65;1;1M"), [
            Input::Mouse(Key::plain(Code::Click), 4, 2),
            Input::Mouse(Key::plain(Code::ScrollDown), 0, 0)
        ]);
        assert_eq!(all(b"\x1b[12;1R"), [Input::Cursor(12, 1)]);
    }

    #[test]
    fn an_unfinished_sequence_is_waited_for() {
        for partial in [&b"\x1b"[..], b"\x1b[", b"\x1b[1;5", b"\xc5", b"\x1b[200~abc"] {
            assert_eq!(decode(partial, false), None, "{partial:?}");
        }
        assert_eq!(decode(b"\x1b", true), Some((1, Some(Input::Key(Key::plain(Code::Esc))))));
    }

    #[test]
    fn names() {
        assert_eq!(parse_name("ctrl-t"), Some(Key::ctrl('t')));
        assert_eq!(parse_name("ctrl-m"), Some(Key::plain(Code::Enter)));
        assert_eq!(parse_name("f10"), Some(Key::plain(Code::F(10))));
        assert_eq!(parse_name("alt-A"), Some(Key { code: Code::Char('A'), mods: ALT }));
        assert_eq!(parse_name("shift-up"), Some(Key { code: Code::Up, mods: SHIFT }));
        assert_eq!(parse_name("x"), Some(Key::plain(Code::Char('x'))));
        assert_eq!(parse_name("nope"), None);
    }
}
