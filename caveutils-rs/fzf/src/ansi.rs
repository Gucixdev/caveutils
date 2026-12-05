//! Terminal escape sequences in a line (`--ansi`): taken out, with or without keeping the colours they set. Ported
//! from `fzf/ansi.c`.

use crate::theme::{BLINK, BOLD, DEFAULT, DIM, ITALIC, REVERSE, RGB, STRIKE, Style, UNDERLINE};

/// A piece of the stripped line, by its bytes, that was coloured.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Span {
    pub start: usize,
    pub end: usize,
    pub style: Style,
}

/// The length of the escape sequence at the start of `s` (an ESC with at least one byte after it), and for a CSI its
/// parameters and its last byte.
pub fn sequence(s: &[u8]) -> (usize, Option<(&[u8], u8)>) {
    let n = s.len();
    match s[1] {
        b'[' => {
            let mut j = 2;
            while j < n && matches!(s[j], b'0'..=b'9' | b';' | b':') {
                j += 1;
            }
            let parameters = &s[2..j];
            while j < n && (0x20..=0x2f).contains(&s[j]) {
                j += 1;
            }
            ((j + 1).min(n), s.get(j).map(|&last| (parameters, last)))
        }
        // OSC, ended by BEL or ST
        b']' => {
            let mut j = 2;
            while j < n && s[j] != 7 && !(s[j] == 0x1b && s.get(j + 1) == Some(&b'\\')) {
                j += 1;
            }
            (if j >= n { n } else if s[j] == 7 { j + 1 } else { j + 2 }, None)
        }
        _ => (2, None),
    }
}

/// Copies the text of a line to `out` and reports the parameters of every colour sequence, with the place reached.
fn walk(line: &[u8], out: &mut Vec<u8>, mut sgr: impl FnMut(usize, &[u8])) {
    let (mut i, n) = (0, line.len());
    while i < n {
        if line[i] != 0x1b || i + 1 >= n {
            out.push(line[i]);
            i += 1;
            continue;
        }
        let (length, csi) = sequence(&line[i..]);
        if let Some((parameters, b'm')) = csi {
            sgr(out.len(), parameters);
        }
        i += length;
    }
}

pub fn strip(line: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(line.len());
    walk(line, &mut out, |_, _| {});
    out
}

/// What a colour sequence with these parameters does to a style.
pub fn change(style: &mut Style, parameters: &[u8]) {
    let mut codes = [0u32; 32];
    let mut count = 0;
    for part in parameters.split(|&b| b == b';' || b == b':').take(codes.len()) {
        codes[count] = part.iter().fold(0u32, |v, &d| v.saturating_mul(10).saturating_add((d - b'0') as u32));
        count += 1;
    }
    let mut i = 0;
    while i < count {
        let code = codes[i];
        match code {
            0 => *style = Style::PLAIN,
            1 => style.attr |= BOLD,
            2 => style.attr |= DIM,
            3 => style.attr |= ITALIC,
            4 => style.attr |= UNDERLINE,
            5 => style.attr |= BLINK,
            7 => style.attr |= REVERSE,
            9 => style.attr |= STRIKE,
            22 => style.attr &= !(BOLD | DIM),
            23 => style.attr &= !ITALIC,
            24 => style.attr &= !UNDERLINE,
            25 => style.attr &= !BLINK,
            27 => style.attr &= !REVERSE,
            29 => style.attr &= !STRIKE,
            30..=37 => style.fg = code as i32 - 30,
            90..=97 => style.fg = code as i32 - 82,
            40..=47 => style.bg = code as i32 - 40,
            100..=107 => style.bg = code as i32 - 92,
            39 => style.fg = DEFAULT,
            49 => style.bg = DEFAULT,
            38 | 48 => {
                let colour = match codes[..count].get(i + 1) {
                    Some(5) if i + 2 < count => {
                        i += 2;
                        (codes[i] & 255) as i32
                    }
                    Some(2) if i + 4 < count => {
                        i += 4;
                        RGB | ((codes[i - 2] & 255) << 16 | (codes[i - 1] & 255) << 8 | (codes[i] & 255)) as i32
                    }
                    _ => return,
                };
                if code == 38 {
                    style.fg = colour;
                } else {
                    style.bg = colour;
                }
            }
            _ => {}
        }
        i += 1;
    }
}

/// The text of a line and the pieces of it that were coloured.
pub fn extract(line: &[u8]) -> (Vec<u8>, Vec<Span>) {
    let mut out = Vec::with_capacity(line.len());
    let mut spans = Vec::new();
    let (mut style, mut since) = (Style::PLAIN, 0);
    walk(line, &mut out, |at, parameters| {
        let before = style;
        change(&mut style, parameters);
        if style != before {
            if before != Style::PLAIN && at > since {
                spans.push(Span { start: since, end: at, style: before });
            }
            since = at;
        }
    });
    if style != Style::PLAIN && out.len() > since {
        spans.push(Span { start: since, end: out.len(), style });
    }
    (out, spans)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_and_colours() {
        let (text, spans) = extract(b"\x1b[31mred\x1b[0m and \x1b[1;38;5;208mbold\x1b[m\x1b]0;title\x07 \x1b[4;38;2;1;2;3mrgb");
        assert_eq!(text, b"red and bold rgb");
        assert_eq!(spans, [
            Span { start: 0, end: 3, style: Style::new(1, DEFAULT, 0) },
            Span { start: 8, end: 12, style: Style::new(208, DEFAULT, BOLD) },
            Span { start: 13, end: 16, style: Style::new(RGB | 0x010203, DEFAULT, UNDERLINE) },
        ]);
        assert_eq!(strip(b"a\x1b[1mb\x1b[0mc\x1b"), b"abc\x1b");
    }
}
