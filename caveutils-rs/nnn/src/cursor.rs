//! The cursor and the part of the list that is on the screen: the rules of `move_cursor` in `nnn.c`. The scroll position
//! is kept across directories, as there.

/// Rows kept between the cursor and the edge while moving by steps.
const MARGIN: isize = 3;

#[derive(Default)]
pub struct Cursor {
    pub at: usize,
    /// The first entry on the screen.
    pub first: usize,
}

impl Cursor {
    /// Moves to `target` in a list of `entries` of which `rows` fit on the screen. A jump may leave the cursor at the
    /// very edge; a step scrolls before it gets there.
    pub fn go(&mut self, target: isize, entries: usize, rows: isize, jump: bool) {
        let target = target.min(entries as isize - 1).max(0);
        let (last, mut first) = (self.at as isize, self.first as isize);
        if !jump {
            let delta = target - last;
            let margin = MARGIN.min(rows >> 1);
            if (target < first + margin && delta < 0) || (target > first + rows - margin - 1 && delta > 0) {
                first += delta;
            }
        }
        first = first.min(target.min(entries as isize - rows));
        first = first.max((target - (rows - 1)).max(0));
        self.at = target as usize;
        self.first = first as usize;
    }

    /// One down; from the last entry to the first when `around`.
    pub fn down(&mut self, entries: usize, rows: isize, around: bool) {
        if entries > 0 && (around || self.at + 1 < entries) {
            self.go(((self.at + 1) % entries) as isize, entries, rows, false);
        }
    }

    pub fn up(&mut self, entries: usize, rows: isize, around: bool) {
        if entries > 0 && (around || self.at > 0) {
            self.go(((self.at + entries - 1) % entries) as isize, entries, rows, false);
        }
    }

    /// A page, or half of one, down or up: the cursor goes to the edge of the screen and the list moves on under it.
    pub fn page(&mut self, down: bool, half: bool, entries: usize, rows: isize) {
        if entries == 0 {
            return;
        }
        let step = if half { rows >> 1 } else { rows - 1 };
        let first = self.first as isize;
        self.go(if down { first + rows - 1 } else { first }, entries, rows, true);
        self.first = (self.first as isize + if down { step } else { -step }).max(0) as usize;
        // what the next drawing does: back inside the list, with the cursor on the screen
        self.go(self.at as isize, entries, rows, true);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_keep_a_margin() {
        let mut cursor = Cursor::default();
        for _ in 0..6 {
            cursor.down(30, 10, true);
        }
        assert_eq!((cursor.at, cursor.first), (6, 0));
        cursor.down(30, 10, true);
        assert_eq!((cursor.at, cursor.first), (7, 1));
        cursor.go(29, 30, 10, true);
        assert_eq!((cursor.at, cursor.first), (29, 20));
        cursor.down(30, 10, true);
        assert_eq!((cursor.at, cursor.first), (0, 0));
        cursor.up(30, 10, true);
        assert_eq!((cursor.at, cursor.first), (29, 20));
        cursor.down(30, 10, false);
        assert_eq!(cursor.at, 29);
    }

    #[test]
    fn short_and_empty_lists() {
        let mut cursor = Cursor { at: 40, first: 30 };
        cursor.go(2, 3, 10, false);
        assert_eq!((cursor.at, cursor.first), (2, 0));
        cursor.go(0, 0, 10, true);
        assert_eq!((cursor.at, cursor.first), (0, 0));
        cursor.go(5, 9, -2, true);
        assert_eq!(cursor.at, 5);
    }
}
