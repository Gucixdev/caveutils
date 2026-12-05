//! The picture: a grid of styled cells, drawn anew for every change and compared with what the terminal already shows.

use std::io::Write;

use crate::theme::Style;
use crate::width::width;
use crate::window::Rect;

#[derive(Clone, Copy, PartialEq, Eq)]
struct Cell {
    /// `'\0'` in the second column of a wide character.
    ch: char,
    /// A combining mark on top of it, or `'\0'`.
    mark: char,
    style: Style,
}

const BLANK: Cell = Cell { ch: ' ', mark: '\0', style: Style::PLAIN };

#[derive(Default)]
pub struct Screen {
    /// The part that is drawn into, and its coordinates: all of the screen, or what `view` gave.
    pub width: usize,
    pub height: usize,
    left: usize,
    top: usize,
    columns: usize,
    rows: usize,
    cells: Vec<Cell>,
    shown: Vec<Cell>,
    /// Where the terminal's cursor was left, when it is shown.
    cursor: Option<(usize, usize)>,
    /// Nothing is known about what the terminal shows.
    unknown: bool,
}

impl Screen {
    pub fn resize(&mut self, width: usize, height: usize) {
        (self.columns, self.rows) = (width, height);
        self.whole();
        self.cells = vec![BLANK; width * height];
        self.shown = vec![BLANK; width * height];
        self.unknown = true;
    }

    /// Narrows drawing to a part of the screen, until `whole`.
    pub fn view(&mut self, part: Rect) {
        (self.left, self.top) = (part.x.min(self.columns), part.y.min(self.rows));
        (self.width, self.height) = (part.width.min(self.columns - self.left), part.height.min(self.rows - self.top));
    }

    pub fn whole(&mut self) {
        (self.left, self.top, self.width, self.height) = (0, 0, self.columns, self.rows);
    }

    /// The place of a cell among all of them.
    fn at(&self, x: usize, y: usize) -> usize {
        (self.top + y) * self.columns + self.left + x
    }

    /// Makes the next `present` write everything.
    pub fn forget(&mut self) {
        self.unknown = true;
    }

    pub fn fill(&mut self, x: usize, y: usize, columns: usize, style: Style) {
        if y < self.height {
            let row = self.at(0, y);
            let (from, to) = (x.min(self.width), x.saturating_add(columns).min(self.width));
            self.cells[row + from..row + to].fill(Cell { ch: ' ', mark: '\0', style });
        }
    }

    /// One character; returns the columns it takes. Nothing is drawn right of `end`.
    pub fn put(&mut self, x: usize, y: usize, ch: char, style: Style, end: usize) -> usize {
        let end = end.min(self.width);
        let w = width(ch);
        if y >= self.height || x >= end {
            return 0;
        }
        let at = self.at(x, y);
        if w == 0 {
            if x > 0 {
                let before = if self.cells[at - 1].ch == '\0' && x > 1 { at - 2 } else { at - 1 };
                self.cells[before].mark = ch;
            }
            return 0;
        }
        if w == 2 && x + 1 >= end {
            self.cells[at] = Cell { ch: ' ', mark: '\0', style };
            return 1;
        }
        self.cells[at] = Cell { ch, mark: '\0', style };
        if w == 2 {
            self.cells[at + 1] = Cell { ch: '\0', mark: '\0', style };
        }
        w
    }

    /// Text as it is, control characters left out, in at most `columns`; returns the columns used.
    pub fn text(&mut self, x: usize, y: usize, text: &str, style: Style, columns: usize) -> usize {
        let mut used = 0;
        let end = x.saturating_add(columns).min(self.width);
        for ch in text.chars() {
            if used + width(ch) > end.saturating_sub(x) {
                break;
            }
            used += self.put(x + used, y, ch, style, end);
        }
        used
    }

    /// Writes what turns the picture on the terminal into this one. `top` is the terminal row of the first row here.
    pub fn present(&mut self, top: usize, cursor: Option<(usize, usize)>, out: &mut Vec<u8>) {
        out.clear();
        out.extend_from_slice(b"\x1b[?2026h\x1b[?25l");
        let bare = out.len();
        let mut style = None;
        let mut utf8 = [0; 4];
        for y in 0..self.rows {
            let row = y * self.columns..(y + 1) * self.columns;
            let (new, old) = (&self.cells[row.clone()], &self.shown[row]);
            let (mut from, mut to) = (0, self.columns);
            if !self.unknown {
                let Some(first) = (0..self.columns).find(|&x| new[x] != old[x]) else { continue };
                let last = (0..self.columns).rfind(|&x| new[x] != old[x]).unwrap_or(first);
                (from, to) = (first, last + 1);
                // a wide character is written as a whole, the old one and the new one
                while from > 0 && (new[from].ch == '\0' || old[from].ch == '\0') {
                    from -= 1;
                }
                while to < self.columns && (new[to].ch == '\0' || old[to].ch == '\0') {
                    to += 1;
                }
            }
            let _ = write!(out, "\x1b[{};{}H", top + y + 1, from + 1);
            for cell in &new[from..to] {
                if cell.ch == '\0' {
                    continue;
                }
                if style != Some(cell.style) {
                    style = Some(cell.style);
                    cell.style.sgr(out);
                }
                out.extend_from_slice(cell.ch.encode_utf8(&mut utf8).as_bytes());
                if cell.mark != '\0' {
                    out.extend_from_slice(cell.mark.encode_utf8(&mut utf8).as_bytes());
                }
            }
        }
        if out.len() == bare && cursor == self.cursor && !self.unknown {
            out.clear();
            return;
        }
        out.extend_from_slice(b"\x1b[0m");
        if let Some((x, y)) = cursor {
            let _ = write!(out, "\x1b[{};{}H\x1b[?25h", top + y + 1, x.min(self.columns.saturating_sub(1)) + 1);
        }
        out.extend_from_slice(b"\x1b[?2026l");
        self.cursor = cursor;
        self.unknown = false;
        self.shown.copy_from_slice(&self.cells);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_changes_are_written() {
        let mut screen = Screen::default();
        screen.resize(8, 2);
        let mut out = Vec::new();
        screen.text(0, 0, "abc", Style::PLAIN, 8);
        screen.present(0, Some((3, 0)), &mut out);
        screen.present(0, Some((3, 0)), &mut out);
        assert!(out.is_empty());
        screen.put(1, 0, 'X', Style::PLAIN, 8);
        screen.present(4, Some((3, 0)), &mut out);
        assert_eq!(out, b"\x1b[?2026h\x1b[?25l\x1b[5;2H\x1b[0mX\x1b[0m\x1b[5;4H\x1b[?25h\x1b[?2026l");
    }

    #[test]
    fn wide_characters_stay_whole() {
        let mut screen = Screen::default();
        screen.resize(5, 1);
        assert_eq!(screen.text(0, 0, "中文字", Style::PLAIN, 5), 4);
        let mut out = Vec::new();
        screen.present(0, None, &mut out);
        screen.put(1, 0, 'x', Style::PLAIN, 5);
        screen.fill(0, 0, 1, Style::PLAIN);
        screen.present(0, None, &mut out);
        assert!(String::from_utf8_lossy(&out).contains("\x1b[1;1H\x1b[0m x"));
    }
}
