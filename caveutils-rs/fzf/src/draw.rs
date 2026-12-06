//! The picture of the interface, from the state of `ui`. Ported from `fzf/draw.c`, without frames; the preview is
//! drawn by `preview`.

use crate::ansi::{self, Span};
use crate::opts::{Info, Layout, Opts, Wrap};
use crate::pattern::{Pattern, Work};
use crate::screen::Screen;
use crate::theme::{BOLD, DIM, Slot, Style, Theme};
use crate::ui::Ui;
use std::collections::HashMap;
use crate::width::{text_width, width};
use crate::frame;
use crate::window::{self, Placed, Position, Rect};

/// Where the list was drawn last.
#[derive(Default, Clone, Copy)]
pub struct ListArea {
    y: usize,
    pub rows: usize,
    bottom_up: bool,
    /// The row of the window the list was drawn in, among those of the finder.
    at: usize,
}

impl ListArea {
    /// The place in the results that is shown at a row; `lines` are the rows of the items shown, from the top place, when
    /// they are more than one each.
    pub fn place(&self, row: usize, top: usize, lines: &[usize]) -> Option<usize> {
        let n = row.checked_sub(self.at + self.y).filter(|&n| n < self.rows)?;
        let from_base = if self.bottom_up { self.rows - 1 - n } else { n };
        if lines.is_empty() {
            return Some(top + from_base);
        }
        let mut used = 0;
        for (k, h) in lines.iter().enumerate() {
            used += h;
            if from_base < used {
                return Some(top + k);
            }
        }
        None
    }

    fn row(&self, n: usize) -> usize {
        if self.bottom_up { self.y + self.rows - 1 - n } else { self.y + n }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Part {
    Footer,
    FooterRule,
    List,
    HeaderRule,
    HeaderLines,
    Header,
    InputRule,
    Info,
    Input,
}

fn lines_of(text: &Option<Vec<u8>>) -> Vec<&[u8]> {
    match text {
        Some(t) => t.strip_suffix(b"\n").unwrap_or(t).split(|&b| b == b'\n').collect(),
        None => Vec::new(),
    }
}

/// The rows each part wants; the list gets what is left.
fn wanted(o: &Opts, part: Part) -> usize {
    match part {
        Part::Footer => lines_of(&o.footer).len(),
        Part::FooterRule => usize::from(o.footer.is_some() && o.footer_border == window::Shape::Line),
        Part::InputRule => usize::from(!o.no_input && o.input_border == window::Shape::Line),
        Part::HeaderRule => usize::from(has_header(o) && (o.header_border == window::Shape::Line || (o.header_lines_border == Some(window::Shape::Line) && o.header_lines > 0))),
        Part::List => 0,
        Part::HeaderLines | Part::Header if o.header_hidden => 0,
        Part::HeaderLines => o.header_lines,
        Part::Header => lines_of(&o.header).len(),
        Part::Info => usize::from(!o.no_input && (matches!(o.info, Info::Default | Info::Right) || (o.info != Info::Inline && separator_shown(o)))),
        Part::Input => usize::from(!o.no_input),
    }
}

/// Whether there is a header, of lines given or of the lines of the list.
fn has_header(o: &Opts) -> bool {
    !o.header_hidden && (o.header_lines > 0 || o.header.is_some())
}

/// Whether the input is set off from the list by a border line already, so that the info line has no rule of its own:
/// the border of the input towards the list, or one of the header towards the input.
fn separated(o: &Opts) -> bool {
    let above = o.layout == Layout::Reverse;
    let sides = window::sides_of(o.input_border);
    let input = o.input_border == window::Shape::Line || if above { sides.bottom } else { sides.top };
    let sides = window::sides_of(o.header_border);
    let lines = window::sides_of(o.header_lines_border.unwrap_or(window::Shape::None));
    let box_next = o.layout != Layout::ReverseList && o.header.is_none() && o.header_lines > 0 && !o.header_hidden && if above { lines.top } else { lines.bottom };
    input || box_next || (has_header(o) && !o.header_first && if above { sides.top } else { sides.bottom })
}

/// Whether the rule between the info and the list is drawn, unless it is told to be.
pub fn separator_shown(o: &Opts) -> bool {
    match o.separator.as_deref() {
        Some(text) => !text.is_empty(),
        None => !separated(o),
    }
}

/// The parts from the top of the screen down.
fn order(o: &Opts) -> Vec<Part> {
    use Part::*;
    let first = o.header_first;
    let mut parts = match o.layout {
        Layout::Default => vec![Footer, FooterRule, List, HeaderRule, HeaderLines, Header, InputRule, Info, Input],
        Layout::Reverse => vec![Input, Info, InputRule, Header, HeaderLines, HeaderRule, List, FooterRule, Footer],
        Layout::ReverseList if lines_rule(o) => vec![Footer, FooterRule, HeaderLines, HeaderRule, List, Header, InputRule, Info, Input],
        Layout::ReverseList => vec![Footer, FooterRule, HeaderLines, List, HeaderRule, Header, InputRule, Info, Input],
    };
    if first {
        parts.retain(|p| !matches!(p, Header | HeaderRule));
        if o.layout == Layout::Reverse {
            parts.splice(0..0, [Header, HeaderRule]);
        } else {
            parts.extend([HeaderRule, Header]);
        }
    }
    parts
}

/// A group of parts that share a border, from the top of the screen down.
struct Unit {
    /// Which section: the list, the input, the header, the footer.
    key: usize,
    shape: window::Shape,
    parts: Vec<Part>,
}

/// Whether the rule of the header is the one of `--header-lines-border=line`.
fn lines_rule(o: &Opts) -> bool {
    o.header_lines_border == Some(window::Shape::Line) && o.header_lines > 0 && o.header_border != window::Shape::Line
}

fn key_of(o: &Opts, part: Part) -> usize {
    match part {
        Part::HeaderLines if o.header_lines_border.is_some() => 4,
        Part::HeaderRule if lines_rule(o) => 4,
        Part::List => 0,
        Part::Info | Part::Input | Part::InputRule => 1,
        Part::Header | Part::HeaderLines | Part::HeaderRule => 2,
        Part::Footer | Part::FooterRule => 3,
    }
}

fn visible(shape: window::Shape) -> bool {
    let s = window::sides_of(shape);
    s.top || s.bottom || s.left || s.right
}

/// What surrounds the sections: those with a border of their own stand in it; the others are drawn inside the border of
/// the list when nothing else has one, and next to it when something has.
fn units(o: &Opts) -> Vec<Unit> {
    let shapes = [o.list_border, o.input_border, o.header_border, o.footer_border, o.header_lines_border.unwrap_or(window::Shape::None)];
    let mut units: Vec<Unit> = Vec::new();
    for part in order(o) {
        if wanted(o, part) == 0 && part != Part::List {
            continue;
        }
        let key = key_of(o, part);
        match units.last_mut() {
            Some(u) if u.key == key => u.parts.push(part),
            _ => units.push(Unit { key, shape: shapes[key], parts: vec![part] }),
        }
    }
    let list = units.iter().find(|u| u.key == 0).map_or(window::Shape::None, |u| u.shape);
    if visible(list) && units.iter().all(|u| matches!(u.key, 0 | 3) || u.shape == window::Shape::None) {
        let at = units.iter().position(|u| u.key != 3).unwrap_or(0);
        let mut core = Unit { key: 0, shape: list, parts: Vec::new() };
        let (mut before, mut after) = (Vec::new(), Vec::new());
        for (i, u) in units.into_iter().enumerate() {
            if u.key != 3 {
                core.parts.extend(u.parts);
            } else if i < at {
                before.push(u);
            } else {
                after.push(u);
            }
        }
        before.push(core);
        before.extend(after);
        return before;
    }
    units
}

/// The rows a border takes, top and bottom.
fn border_rows(shape: window::Shape) -> usize {
    let s = window::sides_of(shape);
    usize::from(s.top) + usize::from(s.bottom)
}

/// The room inside a border: a blank column on each side of a vertical line, the last of them kept for the scrollbar.
fn inside(shape: window::Shape, rect: Rect) -> Rect {
    let s = window::sides_of(shape);
    let left = if s.left { 2 } else { 0 };
    Rect {
        x: rect.x + left,
        y: rect.y + usize::from(s.top),
        width: rect.width.saturating_sub(left + usize::from(s.right)),
        height: rect.height.saturating_sub(border_rows(shape)),
    }
}

/// The rows `--height` takes on a terminal of so many rows.
pub fn height(ui: &Ui, terminal: usize) -> usize {
    let o = &ui.opts;
    let Some(h) = o.height else { return terminal };
    let others: usize = units(o).iter().map(|u| border_rows(u.shape) + u.parts.iter().map(|&p| wanted(o, p)).sum::<usize>()).sum::<usize>() + if o.border == window::Shape::Line { 0 } else { frame::rows(o, terminal) };
    let share = |v: usize| if h.percent { terminal * v / 100 } else { v };
    let mut rows = if h.short_of { terminal.saturating_sub(share(h.value)) } else { share(h.value) };
    if h.percent {
        let (least, of_list) = o.min_height;
        rows = rows.max(if of_list { least + others } else { least });
    }
    let preview = has_preview(o).then_some(&o.preview_window);
    // room for the prompt, a line, and a preview above or below
    let mut least = 3;
    if let Some(p) = preview.filter(|p| p.above_or_below()) {
        least += 1 + p.border_rows();
    }
    if wanted(o, Part::Info) == 0 {
        least -= 1;
    }
    rows = rows.max(least);
    if h.fit {
        rows = rows.min(others + ui.total);
        if let Some(p) = preview.filter(|p| p.visible()) {
            let bordered = 1 + p.border_rows();
            rows = if !p.above_or_below() {
                rows.max(bordered)
            } else if p.percent {
                (rows + bordered).max((rows as f64 * 100.0 / (100 - p.size) as f64) as usize)
            } else {
                rows.saturating_add(p.size).saturating_add(p.border_rows())
            };
        }
        rows = rows.max(3);
    }
    rows.min(terminal)
}

/// Whether there can be a preview: `--preview` was given a command, or `preview(...)` opened the window.
fn has_preview(o: &Opts) -> bool {
    o.preview_forced || o.preview.as_ref().is_some_and(|c| !c.is_empty())
}

/// Shares a screen between the list with its prompt and the preview.
pub fn areas(o: &Opts, width: usize, height: usize) -> (Rect, Option<Placed<'_>>) {
    let inside = frame::frame(o, width, height).inner;
    // the scrollbar of the list stands in the blank column inside a right border
    let wider = |list: Rect| {
        let reaches = list.width > 0 && list.x + list.width == inside.x + inside.width;
        Rect { width: list.width + usize::from(reaches && window::sides_of(frame::shape(o)).right && !o.list_scrollbar().is_empty()), ..list }
    };
    if !has_preview(o) {
        return (wider(inside), None);
    }
    let input = wanted(o, Part::Info) + wanted(o, Part::Input);
    let (list, placed) = window::place(&o.preview_window, inside.width, inside.height, input, !o.preview_scrollbar().is_empty());
    let moved = |r: Rect| Rect { x: r.x + inside.x, y: r.y + inside.y, ..r };
    (wider(moved(list)), placed.map(|p| Placed { outer: moved(p.outer), inner: moved(p.inner), ..p }))
}

#[derive(Clone, Copy)]
struct Glyph {
    ch: char,
    columns: usize,
    style: Style,
    /// Whether the query matched here.
    hit: bool,
}

/// Turns a text into styled characters: colours from escape codes, matched characters, tabs. Returns the columns of all
/// and the column at which the character `mark` starts.
#[allow(clippy::too_many_arguments)]
/// A line that did not match, in raw mode, is dim; what the query found in it, if anything, is not.
fn undim_hits(cells: &mut [Glyph], hit: bool) {
    if !hit {
        cells.iter_mut().filter(|g| g.hit).for_each(|g| g.style.attr &= !DIM);
    }
}

fn glyphs(text: &[u8], spans: &[Span], matched: &[usize], base: Style, hl: Style, tabstop: usize, mark: usize, out: &mut Vec<Glyph>) -> (usize, usize) {
    out.clear();
    let (mut at, mut index, mut columns, mut marked, mut span, mut next) = (0, 0, 0, None, 0, 0);
    let mut one = |c: char, bytes: usize| {
        let mut style = base;
        while spans.get(span).is_some_and(|s| s.end <= at) {
            span += 1;
        }
        if let Some(s) = spans.get(span).filter(|s| s.start <= at) {
            style = style.under(s.style);
        }
        let hit = matched.get(next) == Some(&index);
        if hit {
            style = style.under(hl);
            next += 1;
        }
        if index == mark {
            marked = Some(columns);
        }
        if c == '\t' {
            let n = tabstop - columns % tabstop;
            out.extend(std::iter::repeat_n(Glyph { ch: ' ', columns: 1, style, hit }, n));
            columns += n;
        } else if c == '\n' {
            out.push(Glyph { ch: '\n', columns: 0, style, hit });
        } else if !c.is_control() {
            let w = width(c);
            out.push(Glyph { ch: c, columns: w, style, hit });
            columns += w;
        }
        at += bytes;
        index += 1;
    };
    for chunk in text.utf8_chunks() {
        chunk.valid().chars().for_each(|c| one(c, c.len_utf8()));
        chunk.invalid().iter().for_each(|_| one(char::REPLACEMENT_CHARACTER, 1));
    }
    (columns, marked.unwrap_or(columns))
}

struct Cut<'a> {
    ellipsis: &'a str,
    /// Scroll so that this column can be seen.
    want: usize,
    keep_right: bool,
    margin: usize,
    style: Style,
}

/// Draws a line into `room` columns, cut at either end with an ellipsis when it does not fit. Returns the columns used.
fn line(screen: &mut Screen, x: usize, y: usize, room: usize, glyphs: &[Glyph], total: usize, cut: &Cut) -> usize {
    let end = x + room;
    let (mut from, mut to) = (0, glyphs.len());
    let (mut left, mut right) = (false, false);
    if total > room {
        let mark = text_width(cut.ellipsis).min(room);
        let offset = if cut.want + mark > room {
            // the text ends `margin` columns after the match, and the ellipsis on the right is beyond that
            let margin = cut.margin.min((room / 2).saturating_sub(text_width(cut.ellipsis).min(room / 2)));
            let stop = (cut.want + margin).saturating_sub(1);
            (stop + if stop < total { mark } else { 0 }).saturating_sub(room).min(total - room)
        } else if cut.keep_right {
            total - room
        } else {
            0
        };
        let mut skipped = 0;
        while from < glyphs.len() && skipped < offset {
            skipped += glyphs[from].columns;
            from += 1;
        }
        left = from > 0;
        if left {
            // the ellipsis takes the place of what it covers
            let mut covered = 0;
            while from < glyphs.len() && covered < mark {
                covered += glyphs[from].columns;
                from += 1;
            }
        }
        let mut space = room - if left { mark } else { 0 };
        let rest: usize = glyphs[from..].iter().map(|g| g.columns).sum();
        right = rest > space;
        if right {
            space = space.saturating_sub(mark);
        }
        let mut used = 0;
        to = from;
        while to < glyphs.len() && used + glyphs[to].columns <= space {
            used += glyphs[to].columns;
            to += 1;
        }
    }
    let mut cx = x;
    if left {
        cx += screen.text(cx, y, cut.ellipsis, cut.style, end - cx);
    }
    for g in &glyphs[from..to] {
        cx += screen.put(cx, y, g.ch, g.style, end);
    }
    if right {
        cx += screen.text(cx, y, cut.ellipsis, cut.style, end.saturating_sub(cx));
    }
    cx - x
}

/// The strings and widths that stay the same for a whole picture.
struct Look<'t> {
    theme: &'t Theme,
    plain: Style,
    pointer: String,
    marker: String,
    gutter: String,
    /// Raw mode: the gutter of the rows that are not the current one.
    gutter_raw: Option<String>,
    ellipsis: String,
    indent: usize,
    pointer_width: usize,
    /// The columns kept free right of the prompt.
    bar: usize,
    /// No rule on the info line.
    bare: bool,
}

impl Look<'_> {
    /// The style of a part: its own colours on the ground of the list.
    fn of(&self, slot: Slot) -> Style {
        let s = self.theme[slot];
        Style::new(s.fg, if s.bg >= 0 { s.bg } else { self.plain.bg }, s.attr)
    }

    fn rule(&self, ui_separator: Option<&str>, unicode: bool) -> String {
        ui_separator.map_or_else(|| if unicode { "─".into() } else { "-".into() }, str::to_string)
    }

    /// The rule on the info line.
    fn separator(&self, given: Option<&str>, unicode: bool) -> String {
        if self.bare { String::new() } else { self.rule(given, unicode) }
    }
}

/// Repeats `pattern` over the columns `from..to`.
fn repeat(screen: &mut Screen, from: usize, to: usize, y: usize, pattern: &str, style: Style) {
    let mut x = from;
    while x < to && text_width(pattern) > 0 {
        x += screen.text(x, y, pattern, style, to - x).max(1);
    }
}

pub fn draw(ui: &mut Ui) -> Option<(usize, usize)> {
    let opts = ui.opts.clone();
    let theme = ui.theme.clone();
    let unicode = opts.unicode;
    let pick = |given: &Option<String>, fancy: &str, ascii: &str| given.clone().unwrap_or_else(|| if unicode { fancy } else { ascii }.into());
    let pointer = pick(&opts.pointer, "▌", ">");
    let marker = pick(&opts.marker, "┃", ">");
    let pointer_width = text_width(&pointer);
    let normal = theme[Slot::Normal];
    let (area, placed) = areas(&opts, ui.screen.width, ui.screen.height);
    let bar = !opts.list_scrollbar().is_empty() || placed.is_some_and(|p| p.window.position == Position::Right);
    let look = Look {
        bar: usize::from(bar),
        bare: !separator_shown(&opts),
        theme: &theme,
        plain: normal,
        indent: pointer_width + text_width(&marker),
        pointer_width,
        gutter: pick(&opts.gutter, "▌", " "),
        gutter_raw: ui.matches.is_raw().then(|| pick(&opts.gutter_raw, "▖", ":")),
        ellipsis: pick(&opts.ellipsis, "··", ".."),
        pointer,
        marker,
    };

    for y in 0..ui.screen.height {
        ui.screen.fill(0, y, ui.screen.width, look.plain);
    }
    let boxed = frame::frame(&opts, ui.screen.width, ui.screen.height);
    let shape = frame::shape(&opts);
    if shape != window::Shape::None {
        let sides = window::sides_of(shape);
        let style = look.of(Slot::Border);
        frame::draw_border(&mut ui.screen, boxed.outer, sides, window::glyphs(shape, unicode), style);
        let on_bottom = frame::LabelPos { bottom: opts.border_label_pos.bottom, ..opts.border_label_pos };
        if (on_bottom.bottom && sides.bottom) || (!on_bottom.bottom && sides.top) {
            frame::draw_label(&mut ui.screen, boxed.outer, &opts.border_label, on_bottom, &look.ellipsis, look.of(Slot::Label));
        }
    }
    ui.screen.view(area);
    let (w, h) = (ui.screen.width, ui.screen.height);

    // share out the rows; when they are too few the headers give way first
    let units = units(&opts);
    let mut sizes: Vec<Vec<usize>> = units.iter().map(|u| u.parts.iter().map(|&p| wanted(&opts, p)).collect()).collect();
    let borders: usize = units.iter().map(|u| border_rows(u.shape)).sum();
    // with borders the sections are given their rows one after the other, the input first and the list what is left, and
    // one that gets less than it wants is cut short; without, the headers and the counts give way
    let bordered = units.iter().any(|u| visible(u.shape));
    let mut given = vec![0; units.len()];
    let rest = if bordered {
        let priority = |u: &Unit| match (u.parts.contains(&Part::List), u.parts.len()) {
            (true, 1) => 4,
            (true, _) => 0,
            _ => u.key.min(3),
        };
        let mut by: Vec<usize> = (0..units.len()).collect();
        by.sort_by_key(|&i| priority(&units[i]));
        let mut avail = h;
        for &i in &by {
            if priority(&units[i]) != 4 {
                let natural = border_rows(units[i].shape) + sizes[i].iter().sum::<usize>();
                given[i] = natural.min(avail);
                avail -= given[i];
            }
        }
        // the list: alone in its border it needs room for a row, in the border of the others it gets what is left
        let mut list_rows = avail;
        if let Some(i) = units.iter().position(|u| u.parts.contains(&Part::List)) {
            if priority(&units[i]) == 4 && avail <= border_rows(units[i].shape) {
                list_rows = 0;
            } else {
                given[i] += avail;
            }
            list_rows = list_rows.min(given[i].saturating_sub(border_rows(units[i].shape)));
        }
        // what a section gets short of is taken from its parts: the headers, the counts, the footer, the rules
        for (i, unit) in units.iter().enumerate() {
            let room = given[i].saturating_sub(border_rows(unit.shape));
            let mut excess = (sizes[i].iter().sum::<usize>() + if unit.parts.contains(&Part::List) { list_rows } else { 0 }).saturating_sub(room);
            if unit.parts.contains(&Part::List) && unit.parts.len() > 1 {
                // the list gives way last, the others first
                list_rows = list_rows.min(room.saturating_sub(sizes[i].iter().sum::<usize>().min(room)));
                excess = sizes[i].iter().sum::<usize>().saturating_sub(room);
            }
            for kinds in [&[Part::Header, Part::HeaderLines][..], &[Part::Info], &[Part::Footer], &[Part::HeaderRule, Part::InputRule, Part::FooterRule]] {
                for (part, size) in unit.parts.iter().zip(&mut sizes[i]) {
                    if kinds.contains(part) {
                        let cut = excess.min(*size);
                        *size -= cut;
                        excess -= cut;
                    }
                }
            }
        }
        list_rows
    } else {
        let mut excess = (sizes.iter().flatten().sum::<usize>() + borders).saturating_sub(h);
        // then the counts, so that the prompt stays
        for headers in [true, false] {
            for (unit, sized) in units.iter().zip(&mut sizes) {
                for (part, size) in unit.parts.iter().zip(sized) {
                    if if headers { matches!(part, Part::Header | Part::HeaderLines) } else { matches!(part, Part::Info) } {
                        let cut = excess.min(*size);
                        *size -= cut;
                        excess -= cut;
                    }
                }
            }
        }
        h.saturating_sub(sizes.iter().flatten().sum::<usize>() + borders)
    };

    let pattern = Pattern::new(&opts, &ui.matches.query);
    let mut cursor = None;
    let mut y = 0;
    ui.prompt_row = None;
    ui.prompt_x = 0;
    ui.list = ListArea::default();
    let whole = Rect { x: 0, y: 0, width: w, height: h };
    // a border of a section is drawn inside the border of the finder, not in the column of its scrollbar
    let narrow = Rect { width: w - (area.x + area.width).saturating_sub(boxed.inner.x + boxed.inner.width).min(w), ..whole };
    // where the list stands: what stands beside its border takes the same room
    let list_unit = units.iter().find(|u| u.key == 0).map_or(window::Shape::None, |u| u.shape);
    let list_room = if visible(list_unit) { inside(list_unit, narrow) } else { whole };
    let at = |r: Rect| Rect { x: area.x + r.x, y: area.y + r.y, ..r };
    for (n, (unit, sized)) in units.iter().zip(&sizes).enumerate() {
        let content: usize = sized.iter().sum::<usize>() + if unit.parts.contains(&Part::List) { rest } else { 0 };
        let rows = if bordered { given[n] } else { content + border_rows(unit.shape) }.min(h - y.min(h));
        if rows == 0 {
            continue;
        }
        let outer = Rect { x: 0, y, width: if visible(unit.shape) { narrow.width } else { w }, height: rows };
        let sides = window::sides_of(unit.shape);
        if visible(unit.shape) {
            let slot = [Slot::ListBorder, Slot::InputBorder, Slot::HeaderBorder, Slot::FooterBorder, Slot::HeaderBorder][unit.key];
            frame::draw_border(&mut ui.screen, outer, sides, window::glyphs(unit.shape, unicode), look.of(slot));
            let (text, pos) = &opts.labels[unit.key.min(3)];
            if unit.key < 4 && (pos.bottom && sides.bottom) || (!pos.bottom && sides.top) {
                let slot = [Slot::ListLabel, Slot::InputLabel, Slot::HeaderLabel, Slot::FooterLabel][unit.key.min(3)];
                frame::draw_label(&mut ui.screen, outer, text, *pos, &look.ellipsis, look.of(slot));
            }
        }
        let room = if unit.shape == window::Shape::None || unit.shape == window::Shape::Line {
            let width = if unit.parts.contains(&Part::List) { list_room.width } else { outer.width.saturating_sub(list_room.x) };
            Rect { x: list_room.x, width, ..outer }
        } else {
            inside(unit.shape, outer)
        };
        let mut local = 0;
        for (&part, &size) in unit.parts.iter().zip(sized) {
            let size = if part == Part::List { rest.min(room.height) } else { size };
            let size = size.min(room.height - local.min(room.height));
            if size == 0 {
                continue;
            }
            // the rules go all across
            let place = if matches!(part, Part::FooterRule | Part::InputRule | Part::HeaderRule) { Rect { x: 0, width: w, ..room } } else { room };
            ui.screen.view(at(place));
            let shift = (list_room.x + look.indent).saturating_sub(place.x);
            match part {
                Part::List => {
                    list(ui, &look, &pattern, local, size);
                    ui.list.at = room.y;
                }
                Part::Input => {
                    if let Some((cx, cy)) = input(ui, &look, local) {
                        cursor = Some((cx + place.x, cy + room.y));
                    }
                    (ui.prompt_row, ui.prompt_x) = (Some(room.y + local), place.x);
                }
                Part::Info => info(ui, &look, local),
                Part::Header => {
                    for (n, text) in lines_of(&opts.header).into_iter().take(size).enumerate() {
                        let (text, spans) = ansi::extract(text);
                        heading(ui, &look, local + n, look.of(Slot::Header), &text, &spans, shift);
                    }
                }
                Part::HeaderLines => {
                    let upwards = opts.layout == Layout::Default;
                    let mut shown = Vec::new();
                    for n in 0..size.min(ui.headers.len()) {
                        let spans = pattern.display(&ui.headers[n], &mut shown);
                        let row = if upwards { local + size - 1 - n } else { local + n };
                        heading(ui, &look, row, look.of(Slot::Header), &shown, &spans, shift);
                    }
                }
                Part::Footer => {
                    for (n, text) in lines_of(&opts.footer).into_iter().take(size).enumerate() {
                        let (text, spans) = ansi::extract(text);
                        heading(ui, &look, local + n, look.of(Slot::Footer), &text, &spans, shift);
                    }
                }
                Part::FooterRule | Part::InputRule | Part::HeaderRule => {
                    let rule = look.rule(None, unicode);
                    repeat(&mut ui.screen, 0, place.width, local, &rule, look.of(Slot::Border));
                }
            }
            local += size;
        }
        ui.screen.view(area);
        y += rows;
    }
    ui.screen.whole();
    if let (Some(placed), Some(preview)) = (&placed, &ui.preview) {
        preview.draw(&mut ui.screen, placed, &opts, &theme);
    }
    // no cursor while typing is not listened to
    cursor.filter(|_| !ui.waiting()).map(|(x, y)| (area.x + x, area.y + y))
}

/// A line of a header or the footer, indented like the lines of the list.
fn heading(ui: &mut Ui, look: &Look, y: usize, style: Style, text: &[u8], spans: &[Span], indent: usize) {
    let mut cells = Vec::new();
    let (total, _) = glyphs(text, spans, &[], style, style, ui.opts.tabstop, usize::MAX, &mut cells);
    let room = ui.screen.width.saturating_sub(indent + usize::from(!ui.opts.list_scrollbar().is_empty()));
    let cut = Cut { ellipsis: &look.ellipsis, want: 0, keep_right: false, margin: 0, style };
    line(&mut ui.screen, indent, y, room, &cells, total, &cut);
}

/// The first line to show, so that the pointer is in view with `--scroll-off` lines beyond it. As fzf does it: first
/// enough lines before the pointer, then enough after it, and neither where there is no room for both.
pub fn scrolled(top: usize, current: usize, rows: usize, found: usize, scroll_off: usize) -> usize {
    let least = (current + 1).saturating_sub(rows);
    let most = found.saturating_sub(rows).min(current).max(least);
    let mut top = top.clamp(least, most);
    let off = scroll_off.min(rows / 2);
    let before = |top: usize| current - top;
    let after = |top: usize| rows.saturating_sub(current - top + 1);
    while top > least && before(top) < off && after(top) >= off {
        top -= 1;
    }
    while top < most && after(top) < off && before(top) >= off {
        top += 1;
    }
    top
}

/// What stands left of an item on a row: the pointer or the gutter, the marker, and the ground of the current line.
#[allow(clippy::too_many_arguments)]
fn decorate(ui: &mut Ui, look: &Look, row: usize, current: bool, marker: Option<&str>, base: Style, room: usize) {
    let opts = ui.opts.clone();
    let theme = look.theme;
    let width = ui.screen.width;
    let ground = if current { base.bg } else { look.plain.bg };
    let sign = |slot: Slot| {
        let s = theme[slot];
        Style::new(if s.fg >= 0 { s.fg } else { look.plain.fg }, ground, s.attr)
    };
    if current {
        ui.screen.text(0, row, &look.pointer, sign(Slot::Pointer), width);
    } else if let Some(raw) = &look.gutter_raw {
        ui.screen.text(0, row, raw, look.of(Slot::Gutter), look.pointer_width);
    } else if !opts.unicode && opts.gutter.is_none() && theme[Slot::Gutter].fg >= 0 {
        // without the half block the gutter is a blank on a ground of its colour
        let ground = Style::new(look.plain.fg, theme[Slot::Gutter].fg, 0);
        ui.screen.fill(0, row, look.pointer_width, ground);
    } else {
        ui.screen.text(0, row, &look.gutter, look.of(Slot::Gutter), look.pointer_width);
    }
    let marker_width = look.indent - look.pointer_width;
    if let Some(marker) = marker {
        ui.screen.text(look.pointer_width, row, marker, sign(Slot::Marker), marker_width);
    } else if current {
        ui.screen.fill(look.pointer_width, row, marker_width, look.plain.on(ground));
    }
    if current && opts.highlight_line {
        ui.screen.fill(look.indent, row, room, base);
    }
}

/// The styles of an item: its own and the one of what matched.
fn item_styles(selected: bool, look: &Look, current: bool) -> (Style, Style) {
    let theme = look.theme;
    if current {
        let c = theme[Slot::Current];
        (look.plain.under(c), theme[Slot::CurrentMatch])
    } else {
        (if selected { look.plain.under(theme[Slot::Selected]) } else { look.plain }, theme[Slot::Match])
    }
}

fn list(ui: &mut Ui, look: &Look, pattern: &Pattern, y: usize, rows: usize) {
    let opts = ui.opts.clone();
    ui.list = ListArea { y, rows, bottom_up: opts.layout == Layout::Default, at: 0 };
    let found = ui.matches.len();
    if ui.spans() {
        return wrapped_list(ui, look, pattern, rows);
    }
    ui.lines.clear();
    ui.top = scrolled(ui.top, ui.current, rows, found, opts.scroll_off);

    let width = ui.screen.width;
    // the last column is left for the scrollbar
    let room = width.saturating_sub(look.indent + usize::from(!opts.list_scrollbar().is_empty()));
    let (mut work, mut shown, mut matched, mut cells) = (Work::default(), Vec::new(), Vec::new(), Vec::new());
    for n in 0..rows.min(found - ui.top) {
        let row = ui.list.row(n);
        let place = ui.top + n;
        let Some((id, text)) = ui.matches.get(place) else { break };
        let spans = pattern.display(text, &mut shown);
        let current = place == ui.current;
        let selected = ui.selected.contains_key(&id);
        let (base, hl) = item_styles(selected, look, current);
        let hit = ui.matches.hit(place);
        let base = if hit { base } else { Style { attr: base.attr | DIM, ..base } };
        decorate(ui, look, row, current, selected.then_some(look.marker.as_str()), base, room);

        let last = pattern.positions(&shown, &mut work, &mut matched);
        let mark = if matched.is_empty() { usize::MAX } else { last };
        let (mut total, end) = glyphs(&shown, &spans, &matched, base, hl, opts.tabstop, mark, &mut cells);
        undim_hits(&mut cells, hit);
        total += flatten(&mut cells);
        let want = if opts.hscroll && !matched.is_empty() { end + 1 } else { 0 };
        let cut = Cut { ellipsis: &look.ellipsis, want, keep_right: opts.keep_right, margin: opts.hscroll_off, style: base };
        line(&mut ui.screen, look.indent, row, room, &cells, total, &cut);
    }

    let bar = opts.list_scrollbar();
    if found > rows && !bar.is_empty() {
        let thumb = (rows * rows / found).max(1);
        let at = (rows - thumb) * ui.top / (found - rows);
        for n in at..at + thumb {
            ui.screen.text(width.saturating_sub(1), ui.list.row(n), &bar, look.of(Slot::Scrollbar), 1);
        }
    }
}

/// Shows each newline of an item as `␊`, on one row; returns the columns that added.
fn flatten(cells: &mut [Glyph]) -> usize {
    let mut added = 0;
    for g in cells.iter_mut().filter(|g| g.ch == '\n') {
        (g.ch, g.columns) = ('␊', 1);
        g.style.attr |= DIM;
        added += 1;
    }
    added
}

/// An item cut into the rows it is shown on, ranges of glyphs and whether the row goes on from the one before: the first
/// row has `first` columns, a row that goes on `rest`. A newline starts a row of its own.
fn cut_lines(cells: &[Glyph], first: usize, rest: usize, word: bool) -> Vec<(usize, usize, bool)> {
    let mut lines = Vec::new();
    let (mut start, mut used, mut limit, mut soft) = (0usize, 0usize, first.max(1), false);
    // the last blank of the line being made, and the columns before it
    let mut blank: Option<(usize, usize)> = None;
    let mut i = 0;
    while i < cells.len() {
        let g = cells[i];
        if g.ch == '\n' {
            lines.push((start, i, soft));
            (start, used, limit, soft, blank) = (i + 1, 0, first.max(1), false, None);
            i += 1;
            continue;
        }
        if used.saturating_add(g.columns) > limit && i > start {
            if let Some((at, before)) = blank.filter(|_| word) {
                // the line breaks after the blank, which stays at its end
                lines.push((start, at + 1, soft));
                start = at + 1;
                used -= before + cells[at].columns;
            } else {
                lines.push((start, i, soft));
                start = i;
                used = 0;
            }
            (blank, limit, soft) = (None, rest.max(1), true);
            if i < start {
                i = start;
                continue;
            }
            if used.saturating_add(g.columns) > limit && i > start {
                continue;
            }
        }
        if word && (g.ch == ' ' || g.ch == '\t') {
            blank = Some((i, used));
        }
        used += g.columns;
        i += 1;
    }
    lines.push((start, cells.len(), soft));
    lines
}

/// The rows of an item, by its newlines and, with `--wrap`, by the width.
fn split_item(ui: &Ui, look: &Look, cells: &mut [Glyph], sign: usize) -> Vec<(usize, usize, bool)> {
    if !ui.opts.multi_line {
        flatten(cells);
    }
    let room = ui.screen.width.saturating_sub(look.indent + usize::from(!ui.opts.list_scrollbar().is_empty()));
    if ui.wrap == Wrap::Off {
        cut_lines(cells, usize::MAX, usize::MAX, false)
    } else {
        cut_lines(cells, room, room.saturating_sub(sign), ui.wrap == Wrap::Word)
    }
}

/// The lines an item takes where it is wrapped.
struct Wrapped {
    id: usize,
    cells: Vec<Glyph>,
    lines: Vec<(usize, usize, bool)>,
}

#[allow(clippy::too_many_arguments)]
fn wrap_item(ui: &mut Ui, look: &Look, pattern: &Pattern, place: usize, sign: usize, work: &mut Work, shown: &mut Vec<u8>, matched: &mut Vec<usize>) -> Option<Wrapped> {
    let opts = ui.opts.clone();
    let (id, text) = ui.matches.get(place)?;
    let spans = pattern.display(text, shown);
    let current = place == ui.current;
    let (base, hl) = item_styles(ui.selected.contains_key(&id), look, current);
    let hit = ui.matches.hit(place);
    let base = if hit { base } else { Style { attr: base.attr | DIM, ..base } };
    let last = pattern.positions(shown, work, matched);
    let mark = if matched.is_empty() { usize::MAX } else { last };
    let mut cells = Vec::new();
    glyphs(shown, &spans, matched, base, hl, opts.tabstop, mark, &mut cells);
    undim_hits(&mut cells, hit);
    let lines = split_item(ui, look, &mut cells, sign);
    Some(Wrapped { id, cells, lines })
}

/// How many rows the item at a place takes under the wrapping of the last picture.
pub fn wrapped_height(ui: &mut Ui, pattern: &Pattern, place: usize) -> usize {
    let (first, rest) = ui.wrap_caps;
    let Some((_, text)) = ui.matches.get(place) else { return 1 };
    let mut shown = Vec::new();
    let spans = pattern.display(text, &mut shown);
    let mut cells = Vec::new();
    let plain = Style::new(-1, -1, 0);
    glyphs(&shown, &spans, &[], plain, plain, ui.opts.tabstop, usize::MAX, &mut cells);
    if !ui.opts.multi_line {
        flatten(&mut cells);
    }
    let gap = ui.opts.gap;
    if ui.wrap == Wrap::Off {
        return cut_lines(&cells, usize::MAX, usize::MAX, false).len() + gap;
    }
    cut_lines(&cells, first, rest, ui.wrap == Wrap::Word).len() + gap
}

/// The first place shown, so that the current item is whole in view with `scroll_off` lines beyond it on either side
/// where there are items for them. `height` is the lines of an item.
pub fn scrolled_lines(top: usize, current: usize, rows: usize, found: usize, scroll_off: usize, height: &mut dyn FnMut(usize) -> usize) -> usize {
    if found == 0 {
        return 0;
    }
    let off = scroll_off.min(rows / 2);
    let mut top = top.min(current);
    // the lowest first place that still shows the current item whole
    let mut least = current;
    let mut used = height(current);
    while least > 0 && used + height(least - 1) <= rows {
        least -= 1;
        used += height(least);
    }
    top = top.max(least);
    // how many lines of items there are beyond the current one, up to `off`
    let (mut beyond, mut at) = (0, current + 1);
    while beyond < off && at < found {
        beyond += height(at);
        at += 1;
    }
    let need = off.min(beyond);
    let lines_of = |top: usize, height: &mut dyn FnMut(usize) -> usize| (top..=current).map(|p| height(p)).sum::<usize>();
    let before = |top: usize, height: &mut dyn FnMut(usize) -> usize| (top..current).map(|p| height(p)).sum::<usize>();
    while top > least && before(top, height) < off && rows.saturating_sub(lines_of(top, height)) >= need {
        top -= 1;
    }
    while top < current && rows.saturating_sub(lines_of(top, height)) < need && before(top, height) >= off {
        top += 1;
    }
    top
}

fn room_for(look: &Look, width: usize, opts: &Opts) -> usize {
    width.saturating_sub(look.indent + usize::from(!opts.list_scrollbar().is_empty()))
}

fn wrapped_list(ui: &mut Ui, look: &Look, pattern: &Pattern, rows: usize) {
    let opts = ui.opts.clone();
    let found = ui.matches.len();
    let width = ui.screen.width;
    let reserve = usize::from(!opts.list_scrollbar().is_empty());
    let room = width.saturating_sub(look.indent + reserve);
    let sign_text = opts.wrap_sign.clone().unwrap_or_else(|| if opts.unicode { "↳ " } else { "> " }.into());
    let sign = text_width(&sign_text);
    ui.wrap_caps = (room_for(look, width, &opts), room_for(look, width, &opts).saturating_sub(sign));
    let multi = {
        let given = opts.marker_multi_line.clone().unwrap_or_else(|| if opts.unicode { "╻┃╹" } else { ".|'" }.into());
        let parts: Vec<String> = given.chars().map(String::from).collect();
        (parts.len() == 3).then_some(parts)
    };
    let gap_line = opts.gap_line.clone().unwrap_or_else(|| if opts.unicode { "┈" } else { "-" }.into());
    let (mut work, mut shown, mut matched) = (Work::default(), Vec::new(), Vec::new());
    let mut heights: HashMap<usize, usize> = HashMap::new();
    let (start, current) = (ui.top, ui.current);
    let top = scrolled_lines(start, current, rows, found, opts.scroll_off, &mut |place| {
        *heights.entry(place).or_insert_with(|| {
            wrap_item(ui, look, pattern, place, sign, &mut Work::default(), &mut Vec::new(), &mut Vec::new()).map_or(1, |w| w.lines.len()) + opts.gap
        })
    });
    ui.top = top;
    ui.lines.clear();
    // from the base of the list outwards
    let mut used = 0;
    let mut place = top;
    while used < rows && place < found {
        let Some(item) = wrap_item(ui, look, pattern, place, sign, &mut work, &mut shown, &mut matched) else { break };
        // the lines of the text, then the gap
        let th = item.lines.len();
        let h = th + opts.gap;
        ui.lines.push(h);
        let current = place == ui.current;
        let selected = ui.selected.contains_key(&item.id);
        let (base, _) = item_styles(selected, look, current);
        for (k, &(from, to, soft)) in item.lines.iter().enumerate() {
            // the rows past the far edge are not drawn: the first lines in a list that grows upwards, the last otherwise
            let n = if ui.list.bottom_up && !(used == 0 && th > rows) { used + (th - 1 - k) } else if ui.list.bottom_up { rows - 1 - k.min(rows) } else { used + k };
            if n >= rows || (used == 0 && th > rows && k >= rows) {
                continue;
            }
            let row = ui.list.row(n);
            let marker = selected.then(|| match (th, &multi) {
                (1, _) | (_, None) => look.marker.as_str(),
                (_, Some(m)) => if k == 0 { m[0].as_str() } else if k == th - 1 { m[2].as_str() } else { m[1].as_str() },
            });
            decorate(ui, look, row, current, marker, base, room);
            let mut x = look.indent;
            if soft {
                x += ui.screen.text(x, row, &sign_text, Style { attr: base.attr | DIM, ..base }, sign);
            }
            let mut part = item.cells[from..to].to_vec();
            // where the end of an item is cut off, a newline that goes on is shown
            let tail_cut = if ui.list.bottom_up { used == 0 && th > rows && k + 1 == rows } else { used + k + 1 == rows && k + 1 < th };
            if tail_cut && !item.lines[k + 1].2 {
                part.push(Glyph { ch: '␊', columns: 1, style: Style { attr: base.attr | DIM, ..base }, hit: false });
            }
            let part = &part[..];
            let total = part.iter().map(|g| g.columns).sum();
            // each row is scrolled to its own last match
            let want = match part.iter().rposition(|g| g.hit) {
                Some(at) if opts.hscroll && ui.wrap == Wrap::Off => part[..=at].iter().map(|g| g.columns).sum::<usize>() + 1,
                _ => 0,
            };
            let cut = Cut { ellipsis: &look.ellipsis, want, keep_right: opts.keep_right, margin: opts.hscroll_off, style: base };
            line(&mut ui.screen, x, row, room.saturating_sub(x - look.indent), part, total, &cut);
        }
        // the empty rows after the item, the last of them with the line
        for g in 0..opts.gap {
            let n = used + th + g;
            if n >= rows {
                break;
            }
            let row = ui.list.row(n);
            decorate(ui, look, row, false, None, look.plain, room);
            if g + 1 == opts.gap && !gap_line.is_empty() {
                let mut text = String::new();
                let mut columns = 0;
                for c in gap_line.chars().cycle() {
                    let w = text_width(c.encode_utf8(&mut [0; 4]));
                    if columns + w > room {
                        break;
                    }
                    text.push(c);
                    columns += w;
                }
                ui.screen.text(look.indent, row, &text, Style { fg: 59, ..look.plain }, room);
            }
        }
        used += h;
        place += 1;
    }
    ui.lines.truncate(place - top);
    let bar = opts.list_scrollbar();
    if !bar.is_empty() {
        // the lines an item takes are averaged over the items from the first one shown, as many as there are rows
        let from = top.min(found.saturating_sub(rows));
        let count = rows.min(found - from);
        let mut sum = 0;
        for p in from..from + count {
            // the gap does not count here
            sum += *heights.entry(p).or_insert_with(|| {
                wrap_item(ui, look, pattern, p, sign, &mut Work::default(), &mut Vec::new(), &mut Vec::new()).map_or(1, |w| w.lines.len()) + opts.gap
            }) - opts.gap;
        }
        let per = (sum / count.max(1)).max(1);
        if found * per > rows {
            let length = (rows * rows / (found * per)).max(1);
            let start = if found == rows { 0 } else { (rows - length).min((rows * per).saturating_sub(length) * top / (found * per - rows)) };
            for n in start..start + length {
                ui.screen.text(width.saturating_sub(1), ui.list.row(n), &bar, look.of(Slot::Scrollbar), 1);
            }
        }
    }
}

/// `found/total`, and with `--multi` how many are chosen.
fn counts(ui: &Ui) -> String {
    let found = ui.matches.found;
    let mut text = format!("{found}/{}", ui.total.max(found));
    match ui.opts.multi {
        0 => {}
        usize::MAX => text += &format!(" ({})", ui.selected.len()),
        most => text += &format!(" ({}/{most})", ui.selected.len()),
    }
    if ui.opts.toggle_sort {
        text += if ui.sorting() { " +S" } else { " -S" };
    }
    if ui.waiting() {
        text += " (..)";
    }
    match ui.failure() {
        Some(command) if ui.total == 0 => format!("[Command failed: {command}]"),
        _ => text,
    }
}

/// The counts in at most `room` columns, with dots where they are cut.
fn fitted(mut text: String, room: usize) -> String {
    if text.chars().count() > room {
        text = text.chars().take(room.saturating_sub(2)).collect();
        text += &".."[..room.min(2)];
    }
    text
}

/// The pictures of the spinner, in turn.
pub fn frames(unicode: bool) -> &'static [&'static str] {
    const DOTS: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];
    const BARS: [&str; 4] = ["|", "/", "-", "\\"];
    if unicode { &DOTS } else { &BARS }
}

fn spinner(ui: &Ui) -> &'static str {
    let frames = frames(ui.opts.unicode);
    frames[(ui.started.elapsed().as_millis() / 100) as usize % frames.len()]
}

/// The line of its own that the counts, or only the separator, are on.
fn info(ui: &mut Ui, look: &Look, y: usize) {
    let w = ui.screen.width;
    let rule = look.separator(ui.opts.separator.as_deref(), ui.opts.unicode);
    let separator = look.of(Slot::Separator);
    let style = look.of(Slot::Info);
    let text = counts(ui);
    match ui.opts.info {
        Info::Hidden | Info::InlineRight => repeat(&mut ui.screen, 0, w.saturating_sub(1), y, &rule, separator),
        Info::Right => {
            let text = fitted(text, w.saturating_sub(1));
            let start = w.saturating_sub(text_width(&text) + 2);
            repeat(&mut ui.screen, 0, start, y, &rule, separator);
            ui.screen.text(start + 1, y, &text, style, w);
        }
        Info::Default | Info::Inline => {
            if ui.reading {
                let s = spinner(ui);
                ui.screen.text(0, y, s, look.of(Slot::Spinner), w);
            }
            let used = ui.screen.text(2, y, &fitted(text, w.saturating_sub(3)), style, w.saturating_sub(2));
            repeat(&mut ui.screen, 2 + used + 1, w.saturating_sub(1), y, &rule, separator);
        }
    }
}

/// The prompt and the query; returns where the cursor goes.
fn input(ui: &mut Ui, look: &Look, y: usize) -> Option<(usize, usize)> {
    let opts = ui.opts.clone();
    let w = ui.screen.width;
    let prompt = look.of(Slot::Prompt);
    let blank = Style { attr: prompt.attr & !BOLD, ..prompt };
    let mut cells = Vec::new();
    let (start, _) = glyphs(opts.prompt.as_bytes(), &[], &[], prompt, prompt, opts.tabstop, usize::MAX, &mut cells);
    for g in cells.iter_mut().filter(|g| g.ch == ' ') {
        g.style = blank;
    }
    let cut = Cut { ellipsis: &look.ellipsis, want: 0, keep_right: opts.keep_right, margin: 0, style: prompt };
    // the query follows what is left of a prompt that was cut, the cursor and the room go by the whole prompt
    let after = line(&mut ui.screen, 0, y, w.saturating_sub(1 + look.bar), &cells, start, &cut);
    let mut style = look.of(if ui.paused { Slot::Disabled } else { Slot::Query });
    if !ui.paused && ui.waiting() {
        style.attr |= DIM;
    }
    let room = w.saturating_sub(start + 1).max(1);
    // a long query stays where it is while the cursor is on the screen with at least half of what could be before it
    let mut before: usize = ui.query[..ui.cursor].iter().map(|&c| width(c)).sum();
    let mut least = 0;
    while before > room && least < ui.cursor {
        before -= width(ui.query[least]);
        least += 1;
    }
    ui.query_off = ui.query_off.clamp(least, least + (ui.cursor - least) / 2);
    let (mut cursor, mut end) = (after, after);
    for (i, &c) in ui.query.iter().enumerate().skip(ui.query_off) {
        if end + width(c) > after + room {
            break;
        }
        end += ui.screen.put(end, y, c, style, w);
        if i + 1 == ui.cursor {
            cursor = end;
        }
    }
    if ui.query.is_empty() && !opts.ghost.is_empty() {
        ui.screen.text(after, y, &opts.ghost, look.of(Slot::Ghost), room);
    }
    (cursor, end) = (cursor - after + start, end - after + start);
    if matches!(opts.info, Info::Inline | Info::InlineRight) {
        let text = counts(ui);
        let inline = opts.info == Info::Inline;
        let lead = opts.info_prefix.clone().unwrap_or_else(|| if inline { " < ".into() } else { String::new() });
        let mut ix = if inline { end + 1 } else { w.saturating_sub(text_width(&text) + text_width(&lead) + 1) };
        ix = ix.max(start + 1);
        let sign = if ui.reading { look.of(Slot::Spinner) } else { prompt };
        for c in lead.chars() {
            ix += ui.screen.put(ix, y, c, if c == ' ' { blank } else { sign }, w);
        }
        ix += ui.screen.text(ix, y, &fitted(text, w.saturating_sub(ix + 1)), look.of(Slot::Info), w.saturating_sub(ix + 1));
        if inline {
            let rule = look.separator(opts.separator.as_deref(), opts.unicode);
            repeat(&mut ui.screen, ix + 1, w.saturating_sub(1), y, &rule, look.of(Slot::Separator));
        }
    }
    Some((cursor.min(w.saturating_sub(1)), y))
}
