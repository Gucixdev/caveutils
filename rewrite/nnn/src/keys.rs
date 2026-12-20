//! What was typed, as keys.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Char(char),
    /// A letter held with ctrl, in lower case.
    Ctrl(char),
    Alt(char),
    Up,
    Down,
    Left,
    Right,
    PageUp,
    PageDown,
    Home,
    End,
    Enter,
    /// Shift and Tab.
    BackTab,
    /// The key that erases backwards.
    Backspace,
    Delete,
    Escape,
    /// A sequence that means nothing here.
    Other,
}

/// The first key of the input and how many bytes it takes; None when more bytes have to come. With `all` there is
/// nothing more to wait for.
pub fn next(input: &[u8], all: bool) -> Option<(Key, usize)> {
    let first = *input.first()?;
    let unfinished = |key| all.then_some((key, input.len()));
    Some(match first {
        b'\r' => (Key::Enter, 1),
        0x1b => match input.get(1) {
            None => return unfinished(Key::Escape),
            // CSI and SS3: parameters, then a byte that ends the sequence
            Some(b'[' | b'O') => {
                let Some(end) = input[2..].iter().position(|b| (0x40..=0x7E).contains(b)) else {
                    return if input.len() == 2 { unfinished(Key::Alt(input[1] as char)) } else { unfinished(Key::Other) };
                };
                let key = match (&input[2..2 + end], input[2 + end]) {
                    (b"", b'A') => Key::Up,
                    (b"", b'B') => Key::Down,
                    (b"", b'C') => Key::Right,
                    (b"", b'D') => Key::Left,
                    (b"", b'H') | (b"1" | b"7", b'~') => Key::Home,
                    (b"", b'F') | (b"4" | b"8", b'~') => Key::End,
                    (b"5", b'~') => Key::PageUp,
                    (b"6", b'~') => Key::PageDown,
                    (b"3", b'~') => Key::Delete,
                    (b"", b'M') => Key::Enter,
                    (b"", b'Z') => Key::BackTab,
                    _ => Key::Other,
                };
                (key, end + 3)
            }
            // two Escapes at once are `Alt` and Escape, unless the second begins a sequence
            Some(0x1b) => match input.get(2) {
                None => return unfinished(Key::Alt('\x1b')),
                Some(b'[' | b'O') => (Key::Escape, 1),
                Some(_) => (Key::Alt('\x1b'), 2),
            },
            Some(&c) => (if c.is_ascii() { Key::Alt(c as char) } else { Key::Other }, 2),
        },
        1..=26 => (Key::Ctrl((b'a' + first - 1) as char), 1),
        0x20..0x7F => (Key::Char(first as char), 1),
        0x7F => (Key::Backspace, 1),
        0xC0.. => {
            let length = first.leading_ones() as usize;
            if input.len() < length {
                return unfinished(Key::Other);
            }
            match std::str::from_utf8(&input[..length.min(4)]).ok().and_then(|s| s.chars().next()) {
                Some(c) => (Key::Char(c), c.len_utf8()),
                None => (Key::Other, 1),
            }
        }
        _ => (Key::Other, 1),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all(mut input: &[u8]) -> Vec<Key> {
        let mut keys = Vec::new();
        while let Some((key, n)) = next(input, true) {
            keys.push(key);
            input = &input[n..];
        }
        keys
    }

    #[test]
    fn sequences_and_characters() {
        use Key::*;
        assert_eq!(all(b"j\x1b[B\x1bOA\x1b[5~\x1b[6~\x1b[H\x1b[4~"), [Char('j'), Down, Up, PageUp, PageDown, Home, End]);
        assert_eq!(all("\r\x01\x1bq\x1bOMż".as_bytes()), [Enter, Ctrl('a'), Alt('q'), Enter, Char('ż')]);
        assert_eq!(all(b"\x1b[1;5Bk\x1b\x1b"), [Other, Char('k'), Alt('\x1b')]);
        assert_eq!(all(b"\x1b\x1b[A\x1b\x1bk"), [Escape, Up, Alt('\x1b'), Char('k')]);
        assert_eq!(all(b"\x7f\x1b[3~"), [Backspace, Delete]);
        assert_eq!(all(b"\x1b["), [Alt('[')]);
        assert_eq!(all(b"\x1b[Z\t"), [BackTab, Ctrl('i')]);
    }

    #[test]
    fn waits_for_the_rest() {
        assert_eq!(next(b"\x1b", false), None);
        assert_eq!(next(b"\x1b[", false), None);
        assert_eq!(next(b"\x1b[5", false), None);
        assert_eq!(next(&"ż".as_bytes()[..1], false), None);
        assert_eq!(next(b"\x1b", true), Some((Key::Escape, 1)));
    }
}
