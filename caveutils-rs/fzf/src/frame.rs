//! What is around the finder: `--margin`, `--border` with its label, `--padding`; and the borders of the parts inside
//! it, drawn the way the border of the preview is.

use crate::opts::Opts;
use crate::screen::Screen;
use crate::theme::Style;
use crate::width::text_width;
use crate::window::{self, Rect, Sides};

/// A margin or a padding: a number of cells, or a share of the screen.
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct Size {
    pub value: f64,
    pub percent: bool,
}

/// `TRBL`, `TB,RL`, `T,RL,B` or `T,R,B,L`, as top, right, bottom and left.
pub fn parse_sides(name: &str, text: &str) -> Result<[Size; 4], String> {
    let one = |part: &str| -> Result<Size, String> {
        if let Some(number) = part.strip_suffix('%') {
            let value: f64 = number.trim().parse().map_err(|_| format!("not a valid number: {number}"))?;
            if value < 0.0 {
                return Err(format!("{name} must be non-negative"));
            }
            return Ok(Size { value, percent: true });
        }
        if part.contains('.') {
            return Err(format!("{name} (without %) must be a non-negative integer"));
        }
        let value: i64 = part.trim().parse().map_err(|_| format!("not a valid integer: {part}"))?;
        if value < 0 {
            return Err(format!("{name} must be non-negative"));
        }
        Ok(Size { value: value as f64, percent: false })
    };
    let parts: Vec<&str> = text.split(',').collect();
    let mut sizes = Vec::new();
    for part in &parts {
        sizes.push(one(part)?);
    }
    Ok(match sizes[..] {
        [all] => [all; 4],
        [vertical, horizontal] => [vertical, horizontal, vertical, horizontal],
        [top, horizontal, bottom] => [top, horizontal, bottom, horizontal],
        [top, right, bottom, left] => [top, right, bottom, left],
        _ => return Err(format!("invalid {name}: {text}")),
    })
}

/// The cells of a size on a screen of `width` and `height`; `n` is 0 top, 1 right, 2 bottom, 3 left.
fn cells(size: Size, n: usize, width: usize, height: usize) -> usize {
    if size.percent {
        let of = if n.is_multiple_of(2) { height } else { width };
        (of as f64 * size.value * 0.01) as usize
    } else {
        size.value as usize
    }
}

/// The border as drawn: `line` is a rule above the finder, when it does not fill the terminal.
pub fn shape(o: &Opts) -> window::Shape {
    match o.border {
        window::Shape::Line if o.height.is_some_and(|h| !(h.percent && h.value >= 100 && !h.short_of && !h.fit)) => window::Shape::Top,
        window::Shape::Line => window::Shape::None,
        other => other,
    }
}

/// What the finder needs to be worth drawing, inside its margin and padding.
const LEAST_ROWS: usize = 3;
const LEAST_COLUMNS: usize = 4;

/// The finder's place: the box of the border, and the room inside it.
#[derive(Clone, Copy, Debug)]
pub struct Frame {
    pub outer: Rect,
    pub inner: Rect,
}

/// The rows a part with this border takes around it, and the columns on each side of it.
pub fn room(sides: Sides) -> (usize, usize, usize, usize) {
    (usize::from(sides.top), 2 * usize::from(sides.right), usize::from(sides.bottom), 2 * usize::from(sides.left))
}

pub fn frame(o: &Opts, width: usize, height: usize) -> Frame {
    let mut margin: Vec<usize> = (0..4).map(|n| cells(o.margin[n], n, width, height)).collect();
    let mut padding: Vec<usize> = (0..4).map(|n| cells(o.padding[n], n, width, height)).collect();
    // where the room left would be smaller than the finder needs, margins and paddings shrink in proportion, a margin
    // never below the room its border takes (the way fzf does it)
    let (top, right, bottom, left) = room(window::sides_of(shape(o)));
    let border = [top, right, bottom, left];
    for m in 0..4 {
        margin[m] += border[m];
    }
    let rows = LEAST_ROWS - usize::from(o.no_input);
    for (of, least, sides) in [(width, LEAST_COLUMNS, [1, 3]), (height, rows, [0, 2])] {
        let least = least.min(of);
        let total: usize = sides.iter().map(|&n| margin[n] + padding[n]).sum();
        if of.saturating_sub(total) < least {
            let desired = (of - least) as f64;
            let ratio = desired / total as f64;
            for n in sides {
                padding[n] = (padding[n] as f64 * ratio) as usize;
                margin[n] = ((margin[n] as f64 * ratio) as usize).max(border[n]);
            }
        }
    }
    for m in 0..4 {
        margin[m] -= border[m];
    }
    let outer = Rect {
        x: margin[3].min(width),
        y: margin[0].min(height),
        width: width.saturating_sub(margin[1] + margin[3]),
        height: height.saturating_sub(margin[0] + margin[2]),
    };
    let inner = Rect {
        x: outer.x + left + padding[3],
        y: outer.y + top + padding[0],
        width: outer.width.saturating_sub(left + right + padding[1] + padding[3]),
        height: outer.height.saturating_sub(top + bottom + padding[0] + padding[2]),
    };
    Frame { outer, inner }
}

/// The rows the margin, the border and the padding take together.
pub fn rows(o: &Opts, height: usize) -> usize {
    let f = frame(o, 80, height);
    height.saturating_sub(f.inner.height)
}

/// A border around `outer`: lines on the sides that are given, corners where two of them meet.
pub fn draw_border(screen: &mut Screen, outer: Rect, sides: Sides, glyphs: [char; 8], style: Style) {
    if outer.width == 0 || outer.height == 0 {
        return;
    }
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
    for (first, second, x, y, n) in [
        (sides.top, sides.left, outer.x, outer.y, 4),
        (sides.top, sides.right, right, outer.y, 5),
        (sides.bottom, sides.left, outer.x, bottom, 6),
        (sides.bottom, sides.right, right, bottom, 7),
    ] {
        if first && second {
            put(x, y, n);
        }
    }
}

/// Where a label sits on the line of a border.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct LabelPos {
    /// 0 is the middle, a positive number the column from the left, a negative one from the right.
    pub column: i64,
    pub bottom: bool,
}

/// `N[:top|bottom]` or `center`.
pub fn parse_label_pos(text: &str) -> Result<LabelPos, String> {
    let (column, side) = text.split_once(':').map_or((text, None), |(c, s)| (c, Some(s)));
    let column = if column == "center" { 0 } else { column.trim().parse().map_err(|_| format!("not a valid integer: {column}"))? };
    let bottom = match side {
        None | Some("top") => false,
        Some("bottom") => true,
        Some(other) => return Err(format!("invalid label position: {other}")),
    };
    Ok(LabelPos { column, bottom })
}

/// Puts a label on the top or bottom line of a box; the label is cut to the line, with a blank on either side.
pub fn draw_label(screen: &mut Screen, outer: Rect, label: &str, pos: LabelPos, ellipsis: &str, style: Style) {
    if outer.width == 0 || outer.height == 0 || label.is_empty() {
        return;
    }
    let y = if pos.bottom { outer.y + outer.height - 1 } else { outer.y };
    // a label wider than the border is cut short and ends in the ellipsis
    let mut shown = text_width(label);
    let mut cut = String::new();
    let mut text = label;
    if shown > outer.width {
        let keep = outer.width.saturating_sub(text_width(ellipsis));
        let mut used = 0;
        for c in label.chars() {
            let w = text_width(c.encode_utf8(&mut [0; 4]));
            if used + w > keep {
                break;
            }
            used += w;
            cut.push(c);
        }
        cut.push_str(ellipsis);
        shown = text_width(&cut).min(outer.width);
        text = &cut;
    }
    // a column counts from the left end of the border, or from the right end when negative; corners are not spared
    let room = outer.width - shown;
    let at = match pos.column {
        0 => room / 2,
        c if c > 0 => (c as usize - 1).min(room),
        c => room.saturating_sub((-c) as usize - 1),
    };
    screen.text(outer.x + at, y, text, style, shown);
}
