//! `--preview-window`: what it says, and where that puts the preview on the screen. Ported from
//! `parsePreviewWindowImpl` and `resizePreviewWindows` of the original.

/// A part of the screen.
#[derive(Default, Clone, Copy, PartialEq, Eq, Debug)]
pub struct Rect {
    pub x: usize,
    pub y: usize,
    pub width: usize,
    pub height: usize,
}

impl Rect {
    pub fn holds(&self, column: usize, row: usize) -> bool {
        (self.x..self.x + self.width).contains(&column) && (self.y..self.y + self.height).contains(&row)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Position {
    Up,
    Down,
    Left,
    Right,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Shape {
    Rounded,
    Sharp,
    Bold,
    Block,
    ThinBlock,
    Double,
    Dashed,
    None,
    Horizontal,
    Vertical,
    Top,
    Bottom,
    Left,
    Right,
    /// One line on the side towards the list.
    Line,
    /// A section drawn inside the box of the one next to it.
    Inline,
}

/// Which sides of the preview have a border.
#[derive(Default, Clone, Copy)]
pub struct Sides {
    pub top: bool,
    pub bottom: bool,
    pub left: bool,
    pub right: bool,
}

#[derive(Clone, Debug)]
pub struct PreviewWindow {
    pub position: Position,
    /// Rows or columns of content, or a share of the screen with the border.
    pub size: usize,
    pub percent: bool,
    shape: Shape,
    pub hidden: bool,
    pub wrap: bool,
    pub wrap_word: bool,
    pub cycle: bool,
    pub follow: bool,
    pub info: bool,
    /// `~N`: so many lines stay at the top.
    pub header_lines: usize,
    /// `+SCROLL`: where the content is shown from, with placeholders.
    pub scroll: String,
    /// `<N(...)`: used instead when the size would come out below N.
    threshold: usize,
    alternative: Option<Box<PreviewWindow>>,
}

impl Default for PreviewWindow {
    fn default() -> Self {
        PreviewWindow {
            position: Position::Right,
            size: 50,
            percent: true,
            shape: Shape::Rounded,
            hidden: false,
            wrap: false,
            wrap_word: false,
            cycle: false,
            follow: false,
            info: true,
            header_lines: 0,
            scroll: String::new(),
            threshold: 0,
            alternative: None,
        }
    }
}

/// Which sides a border of this shape has; a line or nothing has none.
pub fn sides_of(shape: Shape) -> Sides {
    let (top, bottom, left, right) = match shape {
        Shape::None | Shape::Line | Shape::Inline => (false, false, false, false),
        Shape::Horizontal => (true, true, false, false),
        Shape::Vertical => (false, false, true, true),
        Shape::Top => (true, false, false, false),
        Shape::Bottom => (false, true, false, false),
        Shape::Left => (false, false, true, false),
        Shape::Right => (false, false, false, true),
        _ => (true, true, true, true),
    };
    Sides { top, bottom, left, right }
}

/// The characters of a border: top, bottom, left, right, then the corners top left, top right, bottom left, bottom right.
pub fn glyphs(shape: Shape, unicode: bool) -> [char; 8] {
    match shape {
        _ if !unicode => ['-', '-', '|', '|', '+', '+', '+', '+'],
        Shape::Sharp => ['─', '─', '│', '│', '┌', '┐', '└', '┘'],
        Shape::Bold => ['━', '━', '┃', '┃', '┏', '┓', '┗', '┛'],
        Shape::Double => ['═', '═', '║', '║', '╔', '╗', '╚', '╝'],
        Shape::Block => ['▀', '▄', '▌', '▐', '▛', '▜', '▙', '▟'],
        Shape::ThinBlock => ['▔', '▁', '▏', '▕', '🭽', '🭾', '🭼', '🭿'],
        Shape::Dashed => ['╶', '╶', '┆', '┆', '╭', '╮', '╰', '╯'],
        _ => ['─', '─', '│', '│', '╭', '╮', '╰', '╯'],
    }
}

pub fn shape(name: &str) -> Option<Shape> {
    Some(match name {
        "rounded" | "" => Shape::Rounded,
        "line" => Shape::Line,
        "inline" => Shape::Inline,
        "sharp" => Shape::Sharp,
        "bold" => Shape::Bold,
        "block" => Shape::Block,
        "thinblock" => Shape::ThinBlock,
        "double" => Shape::Double,
        "dashed" => Shape::Dashed,
        "none" => Shape::None,
        "horizontal" => Shape::Horizontal,
        "vertical" => Shape::Vertical,
        "up" | "top" => Shape::Top,
        "down" | "bottom" => Shape::Bottom,
        "left" => Shape::Left,
        "right" => Shape::Right,
        _ => return Option::None,
    })
}

fn digits(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

fn positive(s: &str) -> bool {
    digits(s) && !s.starts_with('0')
}

/// `(\+{(-?N|n)})?([+-]N)*(-?/N)?`
fn is_scroll(token: &str) -> bool {
    let mut rest = token;
    if let Some(after) = rest.strip_prefix("+{") {
        let Some((field, after)) = after.split_once('}') else { return false };
        if field != "n" && !digits(field.strip_prefix('-').unwrap_or(field)) {
            return false;
        }
        rest = after;
    }
    if let Some((offsets, denominator)) = rest.split_once('/') {
        if !positive(denominator) {
            return false;
        }
        rest = offsets.strip_suffix('-').unwrap_or(offsets);
    }
    let mut parts = rest.split(['+', '-']);
    parts.next() == Some("") && parts.all(digits)
}

/// The pieces of a specification: `Err` holds a threshold with its alternative.
fn tokens(spec: &str) -> Vec<Result<&str, (usize, &str)>> {
    let mut out = Vec::new();
    let mut rest = spec.trim_start_matches([':', ',']);
    while !rest.is_empty() {
        let threshold = rest.strip_prefix('<').and_then(|r| {
            let (n, r) = r.split_once('(')?;
            let (inner, after) = r.split_once(')')?;
            (positive(n) && !inner.is_empty() && !inner.contains('<')).then(|| (n.parse().unwrap_or(usize::MAX), inner, after))
        });
        if let Some((n, inner, after)) = threshold {
            out.push(Err((n, inner)));
            rest = after;
        } else {
            let end = rest.find([':', ',']).unwrap_or(rest.len());
            out.push(Ok(&rest[..end]));
            rest = &rest[end..];
        }
        rest = rest.trim_start_matches([':', ',']);
    }
    out
}

impl PreviewWindow {
    /// Changes what the specification names; the rest stays.
    pub fn parse(&mut self, spec: &str) -> Result<(), String> {
        let mut alternative = Option::None;
        for token in tokens(spec) {
            let token = match token {
                Ok(token) => token,
                Err((n, inner)) => {
                    self.threshold = n;
                    alternative = Some(inner);
                    continue;
                }
            };
            match token {
                "default" => *self = PreviewWindow::default(),
                "hidden" => self.hidden = true,
                "nohidden" => self.hidden = false,
                "wrap" => (self.wrap, self.wrap_word) = (true, false),
                "wrap-word" => (self.wrap, self.wrap_word) = (true, true),
                "nowrap" => (self.wrap, self.wrap_word) = (false, false),
                "cycle" => self.cycle = true,
                "nocycle" => self.cycle = false,
                "up" | "top" => self.position = Position::Up,
                "down" | "bottom" => self.position = Position::Down,
                "left" => self.position = Position::Left,
                "right" => self.position = Position::Right,
                "next" => return Err("--preview-window=next is not ported yet".into()),
                "rounded" | "border" => self.shape = Shape::Rounded,
                "sharp" => self.shape = Shape::Sharp,
                "noborder" => self.shape = Shape::None,
                "follow" => self.follow = true,
                "nofollow" => self.follow = false,
                "info" => self.info = true,
                "noinfo" => self.info = false,
                _ => {
                    let invalid = || format!("invalid preview window option: {token}");
                    if let Some(name) = token.strip_prefix("border-") {
                        self.shape = shape(name).filter(|_| !name.is_empty()).ok_or_else(invalid)?;
                    } else if let Some(n) = token.strip_prefix('~').filter(|n| *n == "0" || positive(n)) {
                        self.header_lines = n.parse().map_err(|_| invalid())?;
                    } else if digits(token.strip_suffix('%').unwrap_or(token)) {
                        let number = token.strip_suffix('%').unwrap_or(token);
                        self.size = number.parse().map_err(|_| invalid())?;
                        self.percent = token.ends_with('%');
                        if self.percent && self.size > 99 {
                            return Err("window size too large (max: 99%)".into());
                        }
                    } else if is_scroll(token) {
                        self.scroll = token.to_string();
                    } else {
                        return Err(invalid());
                    }
                }
            }
        }
        if let Some(inner) = alternative {
            let mut other = self.clone();
            other.hidden = false;
            other.alternative = Option::None;
            other.parse(inner)?;
            self.alternative = Some(Box::new(other));
        }
        Ok(())
    }

    /// Whether there can be a window at all, shown now or not.
    pub fn visible(&self) -> bool {
        self.size > 0 || self.alternative.as_ref().is_some_and(|other| other.size > 0)
    }

    /// Hides or shows the window, with the one that takes its place when it would be small.
    pub fn set_hidden(&mut self, hidden: bool) {
        self.hidden = hidden;
        if let Some(other) = &mut self.alternative {
            other.set_hidden(hidden);
        }
    }

    pub fn set_shape(&mut self, shape: Shape) {
        self.shape = shape;
    }

    /// The shape of the border, with `line` turned into the side it stands for.
    pub fn border(&self) -> Shape {
        match (self.shape, self.position) {
            (Shape::Line, Position::Right) => Shape::Left,
            (Shape::Line, Position::Left) => Shape::Right,
            (Shape::Line, Position::Up) => Shape::Bottom,
            (Shape::Line, Position::Down) => Shape::Top,
            (shape, _) => shape,
        }
    }

    pub fn sides(&self) -> Sides {
        sides_of(self.border())
    }

    pub fn above_or_below(&self) -> bool {
        matches!(self.position, Position::Up | Position::Down)
    }

    pub fn border_rows(&self) -> usize {
        usize::from(self.sides().top) + usize::from(self.sides().bottom)
    }

    /// The columns the border and the padding inside it take.
    fn border_columns(&self) -> usize {
        2 * (usize::from(self.sides().left) + usize::from(self.sides().right))
    }

    /// The least the window can be along its axis.
    fn least(&self, scrollbar: bool) -> usize {
        if self.above_or_below() {
            1 + self.border_rows()
        } else {
            1 + self.border_columns() + usize::from(scrollbar && !self.sides().right)
        }
    }

    /// Rows or columns for a screen that has `base` of them, of which the list wants `kept`.
    fn wanted(&self, base: usize, kept: usize, scrollbar: bool) -> usize {
        let least = self.least(scrollbar);
        let most = base.saturating_sub(kept).max(least);
        let size = if self.percent { (base as f64 * 0.01 * self.size as f64) as usize } else { self.size.saturating_add(least - 1) };
        size.clamp(least, most)
    }
}

/// Where the preview is: all of it, and the inside where the output of the command goes.
#[derive(Clone, Copy, Debug)]
pub struct Placed<'w> {
    pub window: &'w PreviewWindow,
    pub outer: Rect,
    pub inner: Rect,
}

/// Shares a screen between the list and the preview. `input` is the number of rows of the prompt and the counts.
pub fn place(spec: &PreviewWindow, width: usize, height: usize, input: usize, scrollbar: bool) -> (Rect, Option<Placed<'_>>) {
    let all = Rect { x: 0, y: 0, width, height };
    let size = |w: &PreviewWindow| if w.above_or_below() { w.wanted(height, 1 + input, scrollbar) } else { w.wanted(width, 4, scrollbar) };
    let mut window = spec;
    if let Some(other) = &spec.alternative {
        if spec.size > 0 && size(spec) < spec.threshold {
            window = other;
        }
    }
    if window.size == 0 || window.hidden {
        return (all, Option::None);
    }
    let (list, outer) = match window.position {
        Position::Up | Position::Down => {
            let least = window.least(scrollbar);
            let rows = size(window).min(height.saturating_sub(input + least)).max(least).min(height);
            let rest = height - rows;
            let (list_y, y) = if window.position == Position::Up { (rows, 0) } else { (0, rest) };
            (Rect { y: list_y, height: rest, ..all }, Rect { y, height: rows, ..all })
        }
        Position::Left => {
            let columns = size(window).min(width);
            // one column stays empty between the two
            let taken = (columns + 1).min(width);
            (Rect { x: taken, width: width - taken, ..all }, Rect { width: columns, ..all })
        }
        Position::Right => {
            let columns = size(window).min(width);
            (Rect { width: width - columns, ..all }, Rect { x: width - columns, width: columns, ..all })
        }
    };
    let sides = window.sides();
    let left = 2 * usize::from(sides.left);
    // the column of the scrollbar is the padding inside a right border, or one of its own
    let right = if sides.right { 2 } else { usize::from(scrollbar) };
    let inner = Rect {
        x: outer.x + left,
        y: outer.y + usize::from(sides.top),
        width: outer.width.saturating_sub(left + right),
        height: outer.height.saturating_sub(window.border_rows()),
    };
    (list, Some(Placed { window, outer, inner }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parsed(spec: &str) -> PreviewWindow {
        let mut w = PreviewWindow::default();
        w.parse(spec).unwrap();
        w
    }

    #[test]
    fn specifications() {
        let w = parsed("up,30%,wrap-word:cycle,~3,+{2}+3-/2");
        assert_eq!((w.position, w.size, w.percent, w.wrap, w.wrap_word, w.cycle), (Position::Up, 30, true, true, true, true));
        assert_eq!((w.header_lines, &*w.scroll), (3, "+{2}+3-/2"));
        for scroll in ["+5", "-/2", "/3", "+{n}", "+{-1}-2", "+1-2"] {
            assert!(is_scroll(scroll), "{scroll}");
        }
        for not in ["+", "5", "+{x}", "/0", "+1/", "a+1", "+{n"] {
            assert!(!is_scroll(not), "{not}");
        }
        let w = parsed("right,nowrap,<70(down,40%),border-left");
        let other = w.alternative.as_deref().unwrap();
        // what follows the threshold still reaches the alternative
        assert_eq!((w.threshold, other.position, other.size, other.shape), (70, Position::Down, 40, Shape::Left));
        for bad in ["100%", "sideways", "border-", "next"] {
            assert!(PreviewWindow::default().parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn places() {
        let inner = |spec: &str, w, h| {
            let window = parsed(spec);
            let r = place(&window, w, h, 2, true).1.unwrap().inner;
            (r.x, r.y, r.width, r.height)
        };
        // as the original reports them in FZF_PREVIEW_LEFT, _TOP, _COLUMNS and _LINES
        assert_eq!(inner("right", 90, 14), (47, 1, 41, 12));
        assert_eq!(inner("right,border-line", 90, 14), (47, 0, 42, 14));
        assert_eq!(inner("right,border-none", 90, 14), (45, 0, 44, 14));
        assert_eq!(inner("left", 90, 14), (2, 1, 41, 12));
        assert_eq!(inner("left,border-line", 90, 14), (0, 0, 43, 14));
        assert_eq!(inner("up", 90, 14), (2, 1, 86, 5));
        assert_eq!(inner("down,border-line", 90, 14), (0, 8, 89, 6));
        assert_eq!(inner("down,99%", 90, 14), (2, 6, 86, 7));
        assert_eq!(inner("right,<100(down,3)", 90, 14), (2, 10, 86, 3));
    }
}
