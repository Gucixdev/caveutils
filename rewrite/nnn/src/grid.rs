//! The screen as a grid of cells. A frame is drawn whole; only the rows that changed are sent to the terminal.

use std::fmt::Write;

use crate::width::width;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub struct Style {
    /// A colour of the 256; None is the one of the terminal.
    pub colour: Option<u8>,
    pub bold: bool,
    pub dim: bool,
    pub underline: bool,
    pub reverse: bool,
}

impl Style {
    pub fn colour(colour: Option<u8>) -> Style {
        Style { colour, ..Style::default() }
    }
    pub fn bold(self) -> Style {
        Style { bold: true, ..self }
    }
    pub fn dim(self) -> Style {
        Style { dim: true, ..self }
    }
    pub fn underline(self) -> Style {
        Style { underline: true, ..self }
    }
    pub fn reverse(self) -> Style {
        Style { reverse: true, ..self }
    }

    fn sequence(self, out: &mut String) {
        out.push_str("\x1b[0");
        for (on, code) in [(self.bold, ";1"), (self.dim, ";2"), (self.underline, ";4"), (self.reverse, ";7")] {
            if on {
                out.push_str(code);
            }
        }
        let _ = match self.colour {
            None => Ok(()),
            Some(c @ 0..8) => write!(out, ";{}", 30 + c),
            Some(c @ 8..16) => write!(out, ";{}", 82 + c),
            Some(c) => write!(out, ";38;5;{c}"),
        };
        out.push('m');
    }
}

#[derive(Clone, PartialEq, Eq)]
struct Cell {
    /// The character and the ones of no width on it; empty in the second column of a wide one.
    text: String,
    style: Style,
}

impl Cell {
    fn blank() -> Cell {
        Cell { text: " ".into(), style: Style::default() }
    }
}

pub struct Grid {
    pub rows: usize,
    pub columns: usize,
    cells: Vec<Cell>,
}

impl Grid {
    pub fn new(rows: usize, columns: usize) -> Grid {
        Grid { rows, columns, cells: vec![Cell::blank(); rows * columns] }
    }

    /// Writes from a place to the right, cut at the edge; returns the column after the text. Nothing is written outside
    /// the screen.
    pub fn put(&mut self, row: isize, column: usize, text: &str, style: Style) -> usize {
        let Some(row) = usize::try_from(row).ok().filter(|&r| r < self.rows) else { return column };
        let mut at = column;
        for c in text.chars() {
            let wide = width(c);
            if wide == 0 {
                if let Some(before) = self.cells[row * self.columns..][..at.min(self.columns)].iter_mut().rfind(|cell| !cell.text.is_empty()) {
                    before.text.push(c);
                }
                continue;
            }
            if at + wide > self.columns {
                break;
            }
            self.free(row, at);
            self.free(row, at + wide - 1);
            self.cells[row * self.columns + at] = Cell { text: c.to_string(), style };
            if wide == 2 {
                self.cells[row * self.columns + at + 1] = Cell { text: String::new(), style };
            }
            at += wide;
        }
        at
    }

    /// Writes from a place on and over the end of a row to the next one, as curses does; returns where the cursor ends
    /// up. In the last column of the screen it stays there and the rest of the text is lost.
    pub fn flow(&mut self, (mut row, mut column): (usize, usize), text: &str, style: Style) -> (usize, usize) {
        for c in text.chars() {
            if column + width(c) > self.columns {
                if row + 1 >= self.rows {
                    break;
                }
                self.clear_from(row as isize, column);
                (row, column) = (row + 1, 0);
            }
            column = self.put(row as isize, column, c.encode_utf8(&mut [0; 4]), style);
            if column >= self.columns {
                if row + 1 >= self.rows {
                    return (row, self.columns.saturating_sub(1));
                }
                (row, column) = (row + 1, 0);
            }
        }
        (row, column)
    }

    /// Blanks a wide character of which one column is about to be written over.
    fn free(&mut self, row: usize, column: usize) {
        let start = row * self.columns;
        let i = start + column;
        if self.cells[i].text.is_empty() && column > 0 {
            self.cells[i - 1] = Cell::blank();
            self.cells[i] = Cell::blank();
        } else if column + 1 < self.columns && self.cells[i + 1].text.is_empty() {
            self.cells[i + 1] = Cell::blank();
        }
    }

    pub fn clear_from(&mut self, row: isize, column: usize) {
        let Some(row) = usize::try_from(row).ok().filter(|&r| r < self.rows) else { return };
        if column < self.columns {
            self.free(row, column);
            self.cells[row * self.columns + column..(row + 1) * self.columns].fill(Cell::blank());
        }
    }

    /// What turns a terminal showing `before` into this frame.
    pub fn changes(&self, before: Option<&Grid>) -> String {
        let before = before.filter(|b| b.rows == self.rows && b.columns == self.columns);
        let mut out = String::new();
        if before.is_none() {
            out.push_str("\x1b[0m\x1b[2J");
        }
        for row in 0..self.rows {
            let cells = &self.cells[row * self.columns..(row + 1) * self.columns];
            if before.is_some_and(|b| &b.cells[row * self.columns..(row + 1) * self.columns] == cells) {
                continue;
            }
            let _ = write!(out, "\x1b[{};1H", row + 1);
            let mut style = None;
            for cell in cells {
                if cell.text.is_empty() {
                    continue;
                }
                if style != Some(cell.style) {
                    cell.style.sequence(&mut out);
                    style = Some(cell.style);
                }
                out.push_str(&cell.text);
            }
            out.push_str("\x1b[0m");
        }
        out
    }

    /// The characters of a row, for the tests.
    #[cfg(test)]
    pub fn text(&self, row: usize) -> String {
        self.cells[row * self.columns..(row + 1) * self.columns].iter().map(|c| c.text.as_str()).collect::<String>().trim_end().into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wide_and_combining_characters() {
        let mut grid = Grid::new(1, 6);
        assert_eq!(grid.put(0, 0, "a漢b", Style::default()), 4);
        assert_eq!(grid.text(0), "a漢b");
        grid.put(0, 2, "x", Style::default());
        assert_eq!(grid.text(0), "a xb");
        assert_eq!(grid.put(0, 4, "e\u{301}漢", Style::default()), 5);
        assert_eq!(grid.text(0), "a xbe\u{301}");
        assert_eq!(grid.put(3, 0, "outside", Style::default()), 0);
    }

    #[test]
    fn text_flows_to_the_next_row() {
        let mut grid = Grid::new(2, 4);
        assert_eq!(grid.flow((0, 2), "abc", Style::default()), (1, 1));
        assert_eq!((grid.text(0), grid.text(1)), ("  ab".into(), "c".into()));
        assert_eq!(grid.flow((1, 1), "defgh", Style::default()), (1, 3));
        assert_eq!(grid.text(1), "cdef");
        assert_eq!(grid.flow((0, 3), "漢", Style::default()), (1, 2));
        assert_eq!((grid.text(0), grid.text(1)), ("  a".into(), "漢ef".into()));
    }

    #[test]
    fn only_changed_rows_are_sent() {
        let mut first = Grid::new(3, 4);
        first.put(1, 0, "ab", Style::default());
        let mut second = Grid::new(3, 4);
        second.put(1, 0, "ab", Style::default());
        assert_eq!(second.changes(Some(&first)), "");
        second.put(2, 0, "c", Style::colour(Some(39)).bold());
        assert_eq!(second.changes(Some(&first)), "\x1b[3;1H\x1b[0;1;38;5;39mc\x1b[0m   \x1b[0m");
        assert!(second.changes(None).starts_with("\x1b[0m\x1b[2J\x1b[1;1H"));
    }
}
