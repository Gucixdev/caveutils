//! Takes terminal escape sequences out of a line (`--ansi`). Ported from `fzf/ansi.c`; the colours are not kept yet.

pub fn strip(line: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(line.len());
    let (mut i, n) = (0, line.len());
    while i < n {
        if line[i] != 0x1b || i + 1 >= n {
            out.push(line[i]);
            i += 1;
            continue;
        }
        match line[i + 1] {
            b'[' => {
                let mut j = i + 2;
                while j < n && matches!(line[j], b'0'..=b'9' | b';' | b':') {
                    j += 1;
                }
                while j < n && (0x20..=0x2f).contains(&line[j]) {
                    j += 1;
                }
                i = (j + 1).min(n);
            }
            // OSC, ended by BEL or ST
            b']' => {
                let mut j = i + 2;
                while j < n && line[j] != 7 && !(line[j] == 0x1b && line.get(j + 1) == Some(&b'\\')) {
                    j += 1;
                }
                i = if j >= n { n } else if line[j] == 7 { j + 1 } else { j + 2 };
            }
            _ => i += 2,
        }
    }
    out
}
