//! The preview: what its command has written, how far that is scrolled, and the picture of it. Ported from the preview
//! parts of `terminal.go` of the original, including when it says how far it is scrolled.

use crate::ansi;
use crate::draw;
use crate::opts::Opts;
use crate::placeholder::{self, Item, Source};
use crate::runner::{Event, Job, Runner};
use crate::screen::Screen;
use crate::theme::{DIM, REVERSE, Slot, Style, Theme};
use crate::width::{text_width, width};
use crate::window::{Placed, PreviewWindow, Rect, Shape};

/// What was true when the window was last redrawn.
#[derive(Default, Clone, Copy)]
struct Drawn {
    version: u64,
    lines: usize,
    offset: usize,
    /// The content reached the end of the window.
    filled: bool,
}

pub struct Preview {
    runner: Runner,
    lines: Vec<Vec<u8>>,
    /// The content the lines belong to, and the one that is awaited or shown; while it takes long they differ.
    held: u64,
    version: u64,
    offset: usize,
    spinner: Option<usize>,
    /// `follow`: the end stays in sight.
    following: bool,
    scrollable: bool,
    loading: bool,
    drawn: Drawn,
}

/// How writing into the window went.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Fill {
    Continue,
    /// The row was filled to its end; the pen is in the next one.
    NextLine,
    /// There is no next row.
    Suspend,
}

/// Where writing goes. Without a screen only the way of the pen is followed.
struct Pen<'s> {
    screen: Option<&'s mut Screen>,
    area: Rect,
    x: usize,
    y: usize,
}

impl Pen<'_> {
    fn put(&mut self, ch: char, mut style: Style) {
        if ch == '\r' {
            style.attr |= DIM;
        }
        let ch = shown(ch);
        if let Some(screen) = &mut self.screen {
            screen.put(self.area.x + self.x, self.area.y + self.y, ch, style, self.area.x + self.area.width);
        }
        self.x += width(ch);
    }

    /// To the start of the next row; false when there is none.
    fn newline(&mut self) -> bool {
        if self.y + 1 >= self.area.height {
            return false;
        }
        (self.x, self.y) = (0, self.y + 1);
        true
    }

    fn sign(&mut self, sign: &str, style: Style) {
        for ch in sign.chars() {
            if self.x + width(ch) <= self.area.width {
                self.put(ch, style);
            }
        }
    }

    /// Text from where the pen stands. With `wrap` (its sign and the style of that) it goes on in further rows.
    fn write(&mut self, text: &[char], style: Style, wrap: Option<(&str, Style)>) -> Fill {
        for &ch in text {
            if self.x + width(shown(ch)) > self.area.width {
                let Some((sign, dim)) = wrap else { break };
                if !self.newline() {
                    return Fill::Suspend;
                }
                self.sign(sign, dim);
            }
            self.put(ch, style);
        }
        if self.x < self.area.width {
            Fill::Continue
        } else if self.newline() {
            Fill::NextLine
        } else {
            Fill::Suspend
        }
    }
}

/// What is drawn for a character of the output: a carriage return is shown as a sign.
fn shown(c: char) -> char {
    if c == '\r' { '␍' } else { c }
}

/// The characters of a piece of output that count: a backspace takes the one before it, a carriage return stays,
/// other control characters are left out.
fn printable(bytes: &[u8]) -> Vec<char> {
    let mut out = Vec::new();
    let mut one = |c: char| match c {
        '\x08' => {
            out.pop();
        }
        c if matches!(c, '\t' | '\r') || !c.is_control() => out.push(c),
        _ => {}
    };
    for chunk in bytes.utf8_chunks() {
        chunk.valid().chars().for_each(&mut one);
        chunk.invalid().iter().for_each(|_| one(char::REPLACEMENT_CHARACTER));
    }
    out
}

fn columns(c: char, at: usize, tabstop: usize) -> usize {
    if c == '\t' { tabstop - at % tabstop } else { width(shown(c)) }
}

/// How many of the characters fit into `room` columns.
fn fitting(text: &[char], room: usize, tabstop: usize) -> usize {
    let mut used = 0;
    text.iter()
        .take_while(|&&c| {
            used += columns(c, used, tabstop);
            used <= room
        })
        .count()
}

/// Tabs as blanks, counted from `at`, which moves to the end of the text.
fn expand(text: &[char], at: &mut usize, tabstop: usize) -> Vec<char> {
    let mut out = Vec::with_capacity(text.len());
    for &c in text {
        let n = columns(c, *at, tabstop);
        if c == '\t' {
            out.extend(std::iter::repeat_n(' ', n));
        } else {
            out.push(c);
        }
        *at += n;
    }
    out
}

/// The next piece of a line from `at`: text, or an escape sequence.
fn piece(line: &[u8], at: usize) -> (usize, Option<(usize, Option<(&[u8], u8)>)>) {
    if line[at] == 0x1b && at + 1 < line.len() {
        let (length, csi) = ansi::sequence(&line[at..]);
        (at + length, Some((length, csi)))
    } else {
        let end = line[at + 1..].iter().position(|&b| b == 0x1b).map_or(line.len(), |n| at + 1 + n);
        (end, None)
    }
}

/// A line cut at blanks into parts that fit; all but the first have `sign` columns less.
fn words(line: &[u8], room: usize, sign: usize, tabstop: usize) -> Vec<&[u8]> {
    let mut parts = Vec::new();
    if room == 0 {
        return vec![line];
    }
    let (mut start, mut used, mut limit, mut at) = (0, 0, room, 0);
    // the last blank: where it starts and ends, the columns before it and its own
    let mut blank: Option<(usize, usize, usize, usize)> = None;
    while at < line.len() {
        let (end, escape) = piece(line, at);
        if escape.is_none() {
            let mut i = at;
            for chunk in line[at..end].utf8_chunks() {
                let invalid = chunk.invalid().iter().map(|_| (char::REPLACEMENT_CHARACTER, 1));
                for (c, bytes) in chunk.valid().chars().map(|c| (c, c.len_utf8())).chain(invalid) {
                    let n = columns(c, used, tabstop);
                    if c == ' ' || c == '\t' {
                        blank = Some((i, i + bytes, used, n));
                    }
                    used += n;
                    i += bytes;
                    if used > limit {
                        if let Some((from, to, before, own)) = blank.filter(|b| b.1 > start) {
                            parts.push(&line[start..from]);
                            start = to;
                            used -= before + own;
                            blank = None;
                            limit = room.saturating_sub(sign);
                        }
                    }
                }
            }
        }
        at = end;
    }
    parts.push(&line[start..]);
    parts
}

/// The settings that stay the same for a whole picture of the window.
struct Look<'a> {
    window: &'a PreviewWindow,
    theme: &'a Theme,
    tabstop: usize,
    base: Style,
    sign: &'static str,
}

impl<'a> Look<'a> {
    fn new(window: &'a PreviewWindow, opts: &Opts, theme: &'a Theme) -> Look<'a> {
        let sign = if opts.unicode { "↳ " } else { "> " };
        Look { window, theme, tabstop: opts.tabstop, base: theme[Slot::Preview], sign }
    }

    fn dim(&self) -> Style {
        Style { attr: DIM, ..self.base }
    }

    /// The style of text the command coloured like `own`.
    fn colour(&self, own: Style) -> Style {
        if own == Style::PLAIN {
            self.base
        } else if self.theme.coloured() {
            Style::new(if own.fg >= 0 { own.fg } else { self.base.fg }, if own.bg >= 0 { own.bg } else { self.base.bg }, own.attr)
        } else {
            Style::new(self.base.fg, self.base.bg, own.attr)
        }
    }

    /// The rows a line of output takes when it is wrapped.
    fn rows(&self, line: &[u8], room: usize) -> usize {
        let sign = text_width(self.sign);
        let length = |part: &[u8], from: usize| {
            let mut at = from;
            expand(&printable(&ansi::strip(part)), &mut at, self.tabstop);
            at - from
        };
        if room == 0 {
            1
        } else if self.window.wrap_word {
            words(line, room, sign, self.tabstop)
                .into_iter()
                .enumerate()
                .map(|(n, part)| {
                    let (from, cols) = if n == 0 { (0, room) } else { (sign, room.saturating_sub(sign).max(1)) };
                    length(part, from).div_ceil(cols).max(1)
                })
                .sum()
        } else {
            let all = length(line, 0);
            if all <= room { 1 } else { 1 + (all - room).div_ceil(room.saturating_sub(sign).max(1)) }
        }
    }
}

impl Preview {
    pub fn new(runner: Runner) -> Preview {
        Preview { runner, lines: Vec::new(), held: 0, version: 0, offset: 0, spinner: None, following: false, scrollable: false, loading: false, drawn: Drawn::default() }
    }

    pub fn run(&self, job: Option<Job>) {
        self.runner.run(job);
    }

    /// Whether the end of the output is to stay in sight.
    pub fn follow(&mut self, follow: bool) {
        self.following = follow;
    }

    /// The number of lines of the output.
    pub fn length(&self) -> usize {
        self.lines.len()
    }

    /// Takes in what the command has written since the last time; true when the picture changed.
    pub fn receive(&mut self, placed: Option<&Placed>, opts: &Opts, theme: &Theme) -> bool {
        let spec = placed.map_or(&opts.preview_window, |p| p.window);
        let mut any = false;
        while let Ok(event) = self.runner.events.try_recv() {
            any = true;
            match event {
                Event::Output { version, lines, offset, spinner } => {
                    if self.version != version {
                        self.version = version;
                        self.following = spec.follow;
                        if self.following {
                            self.offset = 0;
                        }
                    }
                    if self.held != version {
                        self.held = version;
                        self.lines.clear();
                    }
                    self.lines.extend(lines);
                    self.spinner = spinner;
                    match placed {
                        Some(p) if self.following => self.offset = self.followed(p, opts, theme),
                        _ => {
                            if let Some(offset) = offset {
                                self.offset = offset.min(self.lines.len().saturating_sub(1)).max(spec.header_lines);
                            }
                        }
                    }
                    if let Some(p) = placed {
                        self.redraw(p, opts, theme);
                    }
                }
                Event::Delayed(version) => {
                    self.version = version;
                    if let Some(p) = placed {
                        self.delayed(p, opts, theme);
                    }
                }
            }
        }
        any
    }

    /// The offset that shows the end of the output.
    fn followed(&self, placed: &Placed, opts: &Opts, theme: &Theme) -> usize {
        let (window, area) = (placed.window, placed.inner);
        let fixed = window.header_lines;
        let height = area.height.saturating_sub(fixed);
        if height == 0 || self.lines.len() <= fixed {
            return fixed;
        }
        if !window.wrap {
            return self.offset.max(self.lines.len().saturating_sub(height));
        }
        let look = Look::new(window, opts, theme);
        let mut rows = 0;
        for i in (fixed..self.lines.len()).rev() {
            rows += look.rows(&self.lines[i], area.width);
            if rows > height {
                return (self.lines.len() - 1).min(i + 1);
            }
        }
        fixed
    }

    /// Works out what a redraw of the window finds: whether there is more than it shows.
    fn redraw(&mut self, placed: &Placed, opts: &Opts, theme: &Theme) {
        if placed.inner.height == 0 {
            return;
        }
        let (count, drawn) = (self.lines.len(), self.drawn);
        let unchanged = (drawn.filled || count == drawn.lines) && self.version == drawn.version && self.offset == drawn.offset;
        self.scrollable = self.offset > placed.window.header_lines || count > placed.inner.height;
        self.follow_through(placed, opts, theme, unchanged);
        self.drawn = Drawn { version: self.version, lines: count, offset: self.offset, filled: self.drawn.filled };
        self.loading = false;
    }

    /// Goes through the content without drawing it, for `scrollable` and `filled`.
    fn follow_through(&mut self, placed: &Placed, opts: &Opts, theme: &Theme, unchanged: bool) {
        let mut filled = unchanged && self.drawn.filled;
        let mut pen = Pen { screen: None, area: placed.inner, x: 0, y: 0 };
        let look = Look::new(placed.window, opts, theme);
        let more = self.content(&mut pen, &look, unchanged, &mut filled);
        self.scrollable |= more;
        self.drawn.filled = filled;
    }

    /// The next content takes long: what is there stays, with a note.
    fn delayed(&mut self, placed: &Placed, opts: &Opts, theme: &Theme) {
        if !self.lines.is_empty() && self.drawn.version == self.version {
            return;
        }
        self.scrollable = false;
        self.follow_through(placed, opts, theme, true);
        self.loading = true;
    }

    /// The window is new: the screen or the layout changed.
    pub fn resized(&mut self, placed: Option<&Placed>, opts: &Opts, theme: &Theme) {
        self.drawn.version = 0;
        if let Some(p) = placed {
            self.redraw(p, opts, theme);
        }
    }

    /// Shows the content from another line, if there is anything to scroll.
    pub fn scroll_to(&mut self, line: isize, placed: &Placed, opts: &Opts, theme: &Theme) {
        if !self.scrollable {
            return;
        }
        let (count, fixed) = (self.lines.len() as isize, placed.window.header_lines as isize);
        let line = if placed.window.cycle && count > fixed { (line - fixed).rem_euclid(count - fixed) + fixed } else { line };
        let line = line.min(count - 1).max(fixed).max(0) as usize;
        if line != self.offset {
            self.offset = line;
            self.following = line as isize >= count - (placed.inner.height as isize - fixed);
            self.redraw(placed, opts, theme);
        }
    }

    pub fn scroll(&mut self, by: isize, placed: &Placed, opts: &Opts, theme: &Theme) {
        self.scroll_to(self.offset as isize + by, placed, opts, theme);
    }

    /// Text lines from the row of the pen on; `line` is the row, counted in lines, of the first of them. Returns whether
    /// there is more than was gone through.
    fn text(&self, pen: &mut Pen, look: &Look, lines: &[Vec<u8>], mut line: isize, unchanged: bool, filled: &mut bool) -> bool {
        let area = pen.area;
        let skipped = line.min(0).unsigned_abs().min(lines.len());
        line += skipped as isize;
        let mut reached = skipped.saturating_sub(1);
        let mut state = Style::PLAIN;
        let mut scrollable = false;
        'lines: for (index, text) in lines.iter().enumerate().skip(skipped) {
            reached = index;
            if line >= area.height as isize || (pen.y + 1 == area.height && pen.x > 0) {
                *filled = true;
                scrollable = true;
                break;
            }
            if line >= 0 {
                let mut text = &text[..];
                while let [rest @ .., b'\r' | b'\n'] = text {
                    text = rest;
                }
                while let [b'\r', rest @ ..] = text {
                    text = rest;
                }
                let parts = if look.window.wrap_word { words(text, area.width, text_width(look.sign), look.tabstop) } else { vec![text] };
                let wrap = look.window.wrap.then(|| (look.sign, look.dim()));
                let mut ground = None;
                let mut fill = Fill::Continue;
                for (n, part) in parts.into_iter().enumerate() {
                    if n > 0 {
                        if fill == Fill::Continue && !pen.newline() {
                            *filled = true;
                            break 'lines;
                        }
                        pen.sign(look.sign, look.dim());
                        fill = Fill::Continue;
                    }
                    let mut at = pen.x;
                    let mut i = 0;
                    while i < part.len() {
                        let (end, escape) = piece(part, i);
                        match escape {
                            Some((_, Some((parameters, b'm')))) => ansi::change(&mut state, parameters),
                            Some((_, Some((_, b'K')))) => ground = (state.bg >= 0).then_some(state.bg),
                            Some(_) => {}
                            None => {
                                let mut chars = printable(&part[i..end]);
                                if !chars.is_empty() && fill == Fill::NextLine {
                                    pen.sign(look.sign, look.dim());
                                    fill = Fill::Continue;
                                    at = pen.x;
                                }
                                let mut cut = false;
                                if !look.window.wrap {
                                    let n = fitting(&chars, area.width.saturating_sub(pen.x), look.tabstop);
                                    cut = n < chars.len();
                                    chars.truncate(n);
                                }
                                if !chars.is_empty() {
                                    let chars = expand(&chars, &mut at, look.tabstop);
                                    fill = pen.write(&chars, look.colour(state), wrap);
                                }
                                if cut || !(fill == Fill::Continue || look.window.wrap && fill == Fill::NextLine) {
                                    // as in the original, colours do not outlast a line that was cut off
                                    if cut {
                                        state = Style::PLAIN;
                                    }
                                    break;
                                }
                            }
                        }
                        i = end;
                    }
                    if fill == Fill::Suspend {
                        *filled = true;
                        break 'lines;
                    }
                }
                scrollable |= *filled || (pen.y + 1 == area.height && pen.x == area.width);
                match fill {
                    Fill::NextLine => continue,
                    Fill::Suspend => break,
                    Fill::Continue => {}
                }
                if unchanged && line == 0 {
                    break;
                }
                if let Some(bg) = ground.filter(|_| look.theme.coloured()) {
                    let rest = vec![' '; area.width - pen.x.min(area.width)];
                    let style = Style::new(look.base.fg, bg, 0);
                    // the blanks end the row by themselves
                    match pen.write(&rest, style, None) {
                        Fill::NextLine => {}
                        Fill::Suspend => {
                            *filled = true;
                            break;
                        }
                        Fill::Continue => {}
                    }
                    if pen.x == 0 {
                        line += 1;
                        continue;
                    }
                }
                if !pen.newline() {
                    *filled = true;
                    break;
                }
            }
            line += 1;
        }
        scrollable || *filled || reached + 1 < lines.len()
    }

    /// The fixed lines and the rest, from the offset.
    fn content(&self, pen: &mut Pen, look: &Look, unchanged: bool, filled: &mut bool) -> bool {
        let fixed = look.window.header_lines;
        let mut body = &self.lines[..];
        let mut more = false;
        if fixed > 0 && fixed < self.lines.len().min(pen.area.height) {
            more = self.text(pen, look, &self.lines[..fixed], 0, false, filled);
            pen.x = 0;
            body = &self.lines[fixed..];
        }
        more | self.text(pen, look, body, fixed as isize - self.offset as isize, unchanged, filled)
    }

    pub fn draw(&self, screen: &mut Screen, placed: &Placed, opts: &Opts, theme: &Theme) {
        let (window, area) = (placed.window, placed.inner);
        let look = Look::new(window, opts, theme);
        frame(screen, placed, opts, theme);
        if area.height == 0 {
            return;
        }
        let mut filled = false;
        self.content(&mut Pen { screen: Some(screen), area, x: 0, y: 0 }, &look, false, &mut filled);

        let info = {
            let s = theme[Slot::Info];
            Style::new(s.fg, theme[Slot::Normal].bg, s.attr | REVERSE)
        };
        if self.loading {
            let mut message = "Loading ..".to_string();
            if message.len() > area.width {
                message.truncate(area.width.saturating_sub(2));
                message.push_str("..");
            }
            let x = area.width.saturating_sub(message.len());
            screen.text(area.x + x, area.y, &message, info, area.width - x);
        } else {
            self.position(screen, window, area, opts, theme, info);
        }

        let bar = opts.preview_scrollbar();
        if bar.is_empty() {
            return;
        }
        let fixed = window.header_lines;
        let mut total = self.lines.len();
        if fixed > 0 && fixed < total.min(area.height) {
            total -= fixed;
        }
        let height = area.height.saturating_sub(fixed);
        let (length, start) = if total == 0 || total <= height || height == 0 {
            (0, 0)
        } else {
            let length = (height * height / total).max(1);
            let offset = self.offset.saturating_sub(fixed).min(total - height);
            (length, ((height - length) * offset / (total - height)).min(height - length))
        };
        let style = on_preview(theme, Slot::PreviewScrollbar);
        for row in fixed..area.height {
            let thumb = (fixed + start..fixed + start + length).contains(&row);
            screen.text(area.x + area.width, area.y + row, if thumb { &bar } else { " " }, style, 1);
        }
    }

    /// The spinner of a command that runs, and where in a long output the window is.
    fn position(&self, screen: &mut Screen, window: &PreviewWindow, area: Rect, opts: &Opts, theme: &Theme, info: Style) {
        let frames = draw::frames(opts.unicode);
        let spin = self.spinner.map(|n| frames[n % frames.len()]);
        let spinning = on_preview(theme, Slot::Spinner);
        if area.width == 0 {
        } else if !self.scrollable || !window.info {
            if let Some(spin) = spin {
                screen.text(area.x + area.width - 1, area.y, spin, spinning, 1);
            }
        } else {
            let room = area.width.saturating_sub(if spin.is_some() { 2 } else { 0 });
            let mut text = format!("{}/{}", self.offset + 1, self.lines.len());
            text.truncate(room);
            if room > 0 {
                let mut x = area.x + room - text.len();
                if let Some(spin) = spin {
                    x += screen.text(x, area.y, spin, spinning, 1);
                    x += screen.text(x, area.y, " ", spinning, 1);
                }
                screen.text(x, area.y, &text, info, text.len());
            }
        }
    }
}

/// The line the `+SCROLL` of `--preview-window` asks the preview to start at: sums and fractions of the height of the
/// window, with placeholders for the current line.
pub fn start_line(placed: Option<&Placed>, opts: &Opts, current: &[Item]) -> usize {
    let Some(placed) = placed.filter(|p| !p.window.scroll.is_empty()) else { return 0 };
    let source = Source { query: "", prompt: &opts.prompt, action: "", current, selected: current, matched: &[] };
    let (text, files) = placeholder::expand(opts, &placed.window.scroll, &source);
    for file in files {
        let _ = std::fs::remove_file(file);
    }
    let kept: Vec<u8> = text.into_iter().filter(|b| b.is_ascii_digit() || b"/+-".contains(b)).collect();
    sum(&kept, placed.inner.height.saturating_sub(placed.window.header_lines))
}

/// `[+-]N` adds, `/D` takes away the Dth part of the height and ends it; the count starts at the first line.
fn sum(mut text: &[u8], height: usize) -> usize {
    let number = |digits: &[u8]| {
        let n = digits.iter().take_while(|b| b.is_ascii_digit()).count();
        let value = digits[..n].iter().fold(0i64, |v, &d| v.saturating_mul(10).saturating_add(i64::from(d - b'0')));
        (n, value)
    };
    let mut base = -1i64;
    while let Some((&first, rest)) = text.split_first() {
        let (slash, sign) = match (first, rest.first()) {
            (b'/', _) => (Some(rest), 0),
            (b'-', Some(b'/')) => (Some(&rest[1..]), 0),
            (b'+', _) => (None, 1),
            (b'-', _) => (None, -1),
            _ => (None, 0),
        };
        if let Some(digits) = slash.filter(|d| d.first().is_some_and(|b| (b'1'..=b'9').contains(b))) {
            base = base.saturating_sub(height as i64 / number(digits).1);
            break;
        }
        let (n, value) = if sign == 0 { (0, 0) } else { number(rest) };
        base = base.saturating_add(sign * value);
        text = &rest[n..];
    }
    base.max(0) as usize
}

/// The colour of a part of the preview, on its ground.
fn on_preview(theme: &Theme, slot: Slot) -> Style {
    let s = theme[slot];
    Style::new(s.fg, theme[Slot::Preview].bg, s.attr)
}

/// The ground of the window and its border.
fn frame(screen: &mut Screen, placed: &Placed, opts: &Opts, theme: &Theme) {
    let (window, outer) = (placed.window, placed.outer);
    if outer.width == 0 || outer.height == 0 {
        return;
    }
    for y in outer.y..outer.y + outer.height {
        screen.fill(outer.x, y, outer.width, theme[Slot::Preview]);
    }
    let sides = window.sides();
    // top, bottom, left, right, then the corners in the same order: top left, top right, bottom left, bottom right
    let glyphs: [char; 8] = match window.border() {
        _ if !opts.unicode => ['-', '-', '|', '|', '+', '+', '+', '+'],
        Shape::Sharp => ['─', '─', '│', '│', '┌', '┐', '└', '┘'],
        Shape::Bold => ['━', '━', '┃', '┃', '┏', '┓', '┗', '┛'],
        Shape::Double => ['═', '═', '║', '║', '╔', '╗', '╚', '╝'],
        Shape::Block => ['▀', '▄', '▌', '▐', '▛', '▜', '▙', '▟'],
        Shape::ThinBlock => ['▔', '▁', '▏', '▕', '🭽', '🭾', '🭼', '🭿'],
        Shape::Dashed => ['╶', '╶', '┆', '┆', '╭', '╮', '╰', '╯'],
        _ => ['─', '─', '│', '│', '╭', '╮', '╰', '╯'],
    };
    let style = on_preview(theme, Slot::PreviewBorder);
    let (right, bottom, end) = (outer.x + outer.width - 1, outer.y + outer.height - 1, outer.x + outer.width);
    let mut put = |x, y, n: usize| {
        screen.put(x, y, glyphs[n], style, end);
    };
    for (shown, y, n) in [(sides.top, outer.y, 0), (sides.bottom, bottom, 1)] {
        if shown {
            (outer.x..end).for_each(|x| put(x, y, n));
        }
    }
    for (shown, x, n) in [(sides.left, outer.x, 2), (sides.right, right, 3)] {
        if shown {
            (outer.y..=bottom).for_each(|y| put(x, y, n));
        }
    }
    for (first, second, x, y, n) in [(sides.top, sides.left, outer.x, outer.y, 4), (sides.top, sides.right, right, outer.y, 5), (sides.bottom, sides.left, outer.x, bottom, 6), (sides.bottom, sides.right, right, bottom, 7)] {
        if first && second {
            put(x, y, n);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(parts: Vec<&[u8]>) -> Vec<&str> {
        parts.into_iter().map(|p| std::str::from_utf8(p).unwrap()).collect()
    }

    #[test]
    fn lines_are_cut_at_blanks() {
        assert_eq!(text(words(b"alpha beta gamma delta", 16, 2, 8)), ["alpha beta gamma", "delta"]);
        // a word longer than the window is left whole: it wraps by characters
        assert_eq!(text(words(b"a supercalifragilistic b", 10, 2, 8)), ["a", "supercalifragilistic", "b"]);
        assert_eq!(text(words(b"\x1b[31mred green\x1b[0m blue", 9, 2, 8)), ["\x1b[31mred green\x1b[0m", "blue"]);
    }

    #[test]
    fn where_it_starts() {
        assert_eq!(sum(b"+5", 10), 4);
        assert_eq!(sum(b"+3-/2", 10), 0);
        assert_eq!(sum(b"+40+3-/2", 10), 37);
        assert_eq!(sum(b"/3", 12), 0);
        assert_eq!(sum(b"-3+10", 10), 6);
        assert_eq!(sum(b"", 10), 0);
    }

    #[test]
    fn what_is_shown_of_control_characters() {
        assert_eq!(printable(b"ab\x08c a\x07\x00b\rd\t").iter().collect::<String>(), "ac ab\rd\t");
        let chars: Vec<char> = "a\tbc".chars().collect();
        assert_eq!(fitting(&chars, 9, 8), 3);
        assert_eq!(expand(&chars, &mut 2, 8).iter().collect::<String>(), "a     bc");
    }
}
