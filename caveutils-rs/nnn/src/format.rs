//! Sizes, counts and permissions as nnn writes them.

use crate::entry::{BLOCK, CHARACTER, DIRECTORY, FILE, KIND, LINK, PIPE, SOCKET};

/// `123B`, `1.50KB`, `36.663GB`: the part after the point is rounded to one, two or three digits.
pub fn size(bytes: u64) -> String {
    let (mut whole, mut rest, mut unit) = (bytes, 0, 0);
    while whole >= 1024 {
        rest = whole & 0x3FF;
        whole >>= 10;
        unit += 1;
    }
    if unit > 0 {
        // `rest` becomes the part after the point with one digit more than is kept, which then rounds it
        let (scaled, full) = match unit {
            1 => ((rest * 1000) >> 10, 10),
            2 => ((rest * 1000) >> 10, 100),
            _ => ((rest * 10000) >> 10, 1000),
        };
        let scaled = if unit == 1 { scaled / 10 } else { scaled };
        rest = scaled / 10 + u64::from(scaled % 10 >= 5);
        if scaled % 10 >= 5 && rest == full {
            whole += 1;
            rest = 0;
        }
    }
    let mut text = whole.to_string();
    if unit > 0 && unit < 6 && rest > 0 {
        text += &format!(".{rest:0width$}", width = unit.min(3));
    }
    text.push(['B', 'K', 'M', 'G', 'T', 'P', 'E'][unit]);
    if unit > 0 {
        text.push('B');
    }
    text
}

/// `999`, `1.5k`, `15k`, `2m`.
pub fn count(n: u64) -> String {
    if n < 1000 {
        return n.to_string();
    }
    let (mut divisor, mut unit) = (1000, 0);
    while unit < 2 && n >= divisor * 1000 {
        divisor *= 1000;
        unit += 1;
    }
    let letter = ['k', 'm', 'b'][unit];
    let (whole, tenth) = (n / divisor, (n % divisor) / (divisor / 10));
    if whole < 10 && tenth > 0 { format!("{whole}.{tenth}{letter}") } else { format!("{whole}{letter}") }
}

/// `drwxr-xr-x`. `set_group` stands for a set-group-ID bit without the group's `x`: the C version writes `S` in the
/// list and `l` on the status line.
pub fn permissions(mode: u32, set_group: char) -> String {
    let kind = match mode & KIND {
        FILE => b'-',
        DIRECTORY => b'd',
        LINK => b'l',
        SOCKET => b's',
        PIPE => b'p',
        BLOCK => b'b',
        CHARACTER => b'c',
        _ => b'?',
    };
    let mut bits = vec![kind];
    for shift in [6, 3, 0] {
        for (bit, letter) in [(4, b'r'), (2, b'w'), (1, b'x')] {
            bits.push(if (mode >> shift) & bit != 0 { letter } else { b'-' });
        }
    }
    if mode & 0o4000 != 0 {
        bits[3] = if mode & 0o100 != 0 { b's' } else { b'S' };
    }
    if mode & 0o2000 != 0 {
        bits[6] = if mode & 0o010 != 0 { b's' } else { set_group as u8 };
    }
    if mode & 0o1000 != 0 {
        bits[9] = if mode & 0o001 != 0 { b't' } else { b'T' };
    }
    bits.into_iter().map(char::from).collect()
}

/// What stands in the size column of an entry that is neither a file nor a directory.
pub fn kind_mark(mode: u32) -> char {
    match mode & KIND {
        DIRECTORY | FILE => ' ',
        LINK => '@',
        SOCKET => '=',
        PIPE => '|',
        BLOCK => 'b',
        CHARACTER => 'c',
        _ => '?',
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_like_the_c_version() {
        for (bytes, text) in [
            (0, "0B"),
            (1023, "1023B"),
            (1024, "1KB"),
            (6246, "6.1KB"),
            (2047, "2KB"),
            (1024 * 1024 - 1, "1024KB"),
            (1024 * 1024, "1MB"),
            (1024 * 1024 + 52_429, "1.05MB"),
            (39_366_000_000, "36.662GB"),
            (3 << 50, "3PB"),
        ] {
            assert_eq!(size(bytes), text, "{bytes}");
        }
    }

    #[test]
    fn counts() {
        for (n, text) in [(0, "0"), (999, "999"), (1000, "1k"), (1599, "1.5k"), (15_999, "15k"), (1_000_000, "1m"), (2_500_000_000, "2.5b")] {
            assert_eq!(count(n), text, "{n}");
        }
    }

    #[test]
    fn permission_bits() {
        assert_eq!(permissions(0o040755, 'S'), "drwxr-xr-x");
        assert_eq!(permissions(0o100640, 'S'), "-rw-r-----");
        assert_eq!(permissions(0o104755, 'S'), "-rwsr-xr-x");
        assert_eq!(permissions(0o102644, 'S'), "-rw-r-Sr--");
        assert_eq!(permissions(0o102644, 'l'), "-rw-r-lr--");
        assert_eq!(permissions(0o041777, 'S'), "drwxrwxrwt");
    }
}
