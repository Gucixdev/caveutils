//! What is on the screen: the contexts and the path, the list with its columns, the status line or the prompt of the
//! filter, and the key hints. The places and colours are those of `redraw`, `statusbar` and `showfilter` in `nnn.c`.

use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

use crate::entry::{self, Entry};
use crate::filter;
use crate::format;
use crate::grid::{Grid, Style};
use crate::lines::Lines;
use crate::ops::{Ask, Line};
use crate::sys;
use crate::width::width;
use crate::{App, HINT_ROWS, preview};

use crate::contexts::CONTEXTS;
/// Narrower than this nothing is listed.
const NARROWEST: usize = CONTEXTS * 2;
/// Columns taken by the details with seconds and line counts, and without them.
const FULL_DETAILS: usize = 49;
const SHORT_DETAILS: usize = 38;
/// What has to be left for names beside the full details.
const NAME_ROOM: usize = 20;

const HINTS: &[(&str, &str)] = &[
    ("j/k", "move"),
    ("Left", "back"),
    ("Right/Enter", "open"),
    ("?", "help"),
    ("q", "quit (+cd)"),
    ("/", "filter"),
    ("h", "hidden"),
    ("l", "symlinks"),
    ("d", "detail"),
    ("P", "preview"),
    ("Space", "select"),
    ("a", "toggle all"),
    ("m", "multi"),
    ("p", "copy"),
    ("v", "move"),
    ("x", "trash"),
    ("r", "run"),
    ("R", "batch rename"),
    ("o", "open with"),
    ("e", "edit"),
    ("t", "sort menu"),
    (":", "command line"),
    ("b", "bookmark"),
    ("B", "save bookmark"),
    ("s", "sessions"),
    ("1-8", "context"),
    ("f", "find below"),
];

/// The colours of the contexts (`NNN_COLORS`) and of the kinds of entries (`NNN_FCOLORS`).
pub struct Colours {
    context: [u8; CONTEXTS],
    kind: [u8; 12],
}

#[derive(Clone, Copy)]
enum Kind {
    Block,
    Character,
    Directory,
    Executable,
    File,
    HardLink,
    Link,
    Details,
    Orphan,
    Pipe,
    Socket,
    Unknown,
}

const DEFAULT_KINDS: [u8; 12] = [0xc1, 0xe2, 0x27, 0x2e, 0x00, 0x60, 0x33, 0xf7, 0xc6, 0xd6, 0xab, 0xc4];

impl Colours {
    /// `contexts`: a digit 0-7 for each context, or `#` and two hex digits for each. `kinds`: two hex digits for each
    /// kind; 00 is no colour.
    pub fn new(contexts: Option<&str>, kinds: Option<&str>) -> Colours {
        let hex = |pair: &[u8]| std::str::from_utf8(pair).ok().and_then(|p| u8::from_str_radix(p, 16).ok());
        let mut colours = Colours { context: [4; CONTEXTS], kind: DEFAULT_KINDS };
        match contexts.map(str::as_bytes) {
            Some([b'#', pairs @ ..]) => {
                let pairs = pairs.split(|&b| b == b';').next().unwrap_or_default();
                for (to, pair) in colours.context.iter_mut().zip(pairs.as_chunks::<2>().0) {
                    *to = hex(pair).unwrap_or(4);
                }
            }
            Some(digits) => {
                for (to, digit) in colours.context.iter_mut().zip(digits) {
                    *to = if (b'0'..=b'7').contains(digit) { digit - b'0' } else { 4 };
                }
            }
            None => {}
        }
        for (to, pair) in colours.kind.iter_mut().zip(kinds.unwrap_or_default().as_bytes().as_chunks::<2>().0) {
            *to = hex(pair).unwrap_or(*to);
        }
        colours
    }

    /// The colour of the open context `which` (0 to 7).
    fn of_context(&self, which: usize) -> Style {
        Style::colour(Some(self.context[which]))
    }

    fn of(&self, kind: Kind) -> Style {
        let colour = self.kind[kind as usize];
        Style::colour((colour != 0).then_some(colour))
    }
}

/// Bytes as they may be shown: control characters as `?`.
pub fn printable(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).chars().map(|c| if c < ' ' || c == '\x7f' { '?' } else { c }).collect()
}

/// As many characters of the text as fit the columns.
fn fitting(text: &str, columns: usize) -> &str {
    let mut taken = 0;
    for (i, (at, c)) in text.char_indices().enumerate() {
        taken += width(c);
        if i >= columns || taken > columns {
            return &text[..at];
        }
    }
    text
}

/// The path with the home directory as `~`; of a path too long for the line the first letter of each directory, then
/// the last name.
fn short_path(path: &Path, home: Option<&Path>, columns: usize) -> String {
    let inside = home.filter(|h| h.parent().is_some()).and_then(|h| path.strip_prefix(h).ok());
    let path = match inside {
        Some(rest) if rest.as_os_str().is_empty() => "~".into(),
        Some(rest) => format!("~/{}", printable(rest.as_os_str().as_bytes())),
        None => printable(path.as_os_str().as_bytes()),
    };
    let text: Vec<char> = path.chars().collect();
    let room = columns.saturating_sub(NARROWEST);
    if text.len() <= room {
        return text.into_iter().collect();
    }
    let last = text.iter().rposition(|&c| c == '/').unwrap_or(0);
    let mut short = String::new();
    let mut at = 0;
    if inside.is_some() {
        short.push('~');
        at = 1;
    }
    while at < last {
        if text[at] == '/' {
            if columns < short.chars().count() + 2 + NARROWEST {
                return short;
            }
            short.push('/');
            at += 1;
            if let Some(&first) = text.get(at) {
                short.push(first);
            }
        }
        at += 1;
    }
    let left = columns.saturating_sub(NARROWEST + short.chars().count());
    short.extend(text[last..].iter().take(left));
    short
}

/// The colour and the mark after the name.
fn look(entry: &Entry, colours: &Colours) -> (Style, Option<char>) {
    let executable = entry.mode & 0o100 != 0;
    let (kind, mark, bold) = match entry.kind() {
        entry::FILE if entry.size == 0 => (Kind::Unknown, executable.then_some('*'), false),
        entry::FILE if entry.hard_link => (Kind::HardLink, executable.then_some('*'), false),
        entry::FILE if executable => (Kind::Executable, Some('*'), false),
        entry::FILE => (Kind::File, None, false),
        entry::DIRECTORY => (Kind::Directory, Some('/'), true),
        entry::LINK => {
            let kind = if entry.orphan { Kind::Orphan } else { Kind::Link };
            (kind, Some(if entry.enterable { '/' } else { '@' }), entry.enterable)
        }
        entry::SOCKET => (Kind::Socket, Some('='), false),
        entry::PIPE => (Kind::Pipe, Some('|'), false),
        entry::BLOCK => (Kind::Block, None, false),
        entry::CHARACTER => (Kind::Character, None, false),
        _ => (Kind::Unknown, Some('?'), false),
    };
    let mut style = colours.of(if entry.missing { Kind::Details } else { kind });
    style.bold = bold;
    (style, mark)
}

/// Which details fit beside the names.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Details {
    None,
    Short,
    Full,
}

impl Details {
    fn fitting(wanted: bool, columns: usize) -> Details {
        if !wanted || columns < 36 {
            Details::None
        } else if columns >= FULL_DETAILS + NAME_ROOM {
            Details::Full
        } else {
            Details::Short
        }
    }
    fn columns(self) -> usize {
        match self {
            Details::None => 0,
            Details::Short => SHORT_DETAILS,
            Details::Full => FULL_DETAILS,
        }
    }
}

fn draw_entry(grid: &mut Grid, row: isize, app: &mut App, index: usize, details: Details, columns: usize) {
    let entry = &app.entries[index];
    let mut column = 0;
    if details != Details::None {
        let style = app.colours.of(Kind::Details);
        let time = sys::date_time(entry.modified, details == Details::Full);
        column = grid.put(row, 0, " ", style);
        column = grid.put(row, column, &time, if entry.young { style.reverse() } else { style });
        let size = match entry.kind() {
            entry::FILE | entry::DIRECTORY => format::size(entry.size),
            _ => format::kind_mark(entry.mode).to_string(),
        };
        let permissions = format::permissions(entry.mode, 'S');
        let columns = if details == Details::Full {
            let lines = match app.counter.of(&app.directory, entry) {
                Lines::None => String::new(),
                Lines::NotYet => "...".into(),
                Lines::Counted(n) => format::count(n),
            };
            format!(" {permissions}{lines:>7} {size:>9} ")
        } else {
            format!(" {permissions}{size:>9} ")
        };
        column = grid.put(row, column, &columns, style);
    }
    let path = app.path_of(entry);
    let selected = (app.selection.count() > 0 && app.selection.contains(path.as_os_str().as_bytes()))
        || app.stale.as_ref().is_some_and(|marks| marks.iter().any(|m| m == path.as_os_str().as_bytes()));
    column = match selected {
        true => grid.put(row, column, "+", Style::default().reverse().bold()),
        false => grid.put(row, column, " ", Style::default()),
    };
    let (mut style, mark) = look(entry, &app.colours);
    if index == app.cursor.at {
        style = style.reverse().bold();
    }
    // a column before the name and one for the mark after it, which a name without a mark may use
    let room = columns.saturating_sub(details.columns() + 2) + usize::from(mark.is_none());
    let name = printable(entry.name_bytes());
    let filter = app.typing.as_ref().and_then(|p| p.before.as_ref()).unwrap_or(&app.filter);
    let dim = filter::matched(filter, &entry.name);
    if dim.contains(&true) {
        for (i, c) in fitting(&name, room).chars().enumerate() {
            let style = if dim.get(i) == Some(&true) { style.dim() } else { style };
            column = grid.put(row, column, c.encode_utf8(&mut [0; 4]), style);
        }
    } else {
        column = grid.put(row, column, fitting(&name, room), style);
    }
    if let Some(mark) = mark {
        grid.put(row, column, mark.encode_utf8(&mut [0; 4]), Style::default());
    }
}

/// The corner: the time, the day, the free space and the lines of the listed files.
fn corner(app: &mut App) -> String {
    let wanted = app.corner.clone();
    let mut items: Vec<String> = Vec::new();
    for item in wanted.split([' ', ',']) {
        let (clock, day) = sys::clock_and_day(sys::now());
        items.push(match item {
            "time" => clock,
            "date" => day,
            "disc" => match sys::free_space(&app.directory) {
                Some(free) if free > 0 => format!("{} free", format::size(free)),
                _ => continue,
            },
            "cloc" => {
                let (mut total, mut partial) = (0, false);
                for entry in &app.entries[..app.listed] {
                    match app.counter.of(&app.directory, entry) {
                        Lines::Counted(n) => total += n,
                        Lines::NotYet => partial = true,
                        Lines::None => {}
                    }
                }
                format!("{}{} loc", if partial { "~" } else { "" }, format::count(total))
            }
            "items" => format!("{} items", app.listed),
            "load" => match std::fs::read_to_string("/proc/loadavg").ok().and_then(|l| l.split(' ').next().map(str::to_string)) {
                Some(load) => format!("load {load}"),
                None => continue,
            },
            _ => continue,
        });
    }
    items.join("  ")
}

fn draw_list(grid: &mut Grid, app: &mut App) {
    let full = grid.columns;
    // with the preview the list has the left half
    let columns = preview::list_columns(app.preview, full);
    let list_end = grid.rows as isize - HINT_ROWS;
    let top = isize::from(app.caption_shown(grid.rows)) + 1;
    let rows = app.listed_rows(grid.rows);

    let mut column = 0;
    for context in 0..CONTEXTS {
        // as in the C version: the one on the screen reversed, the others that are open underlined
        let style = if context == app.contexts.active {
            app.colours.of_context(context).bold().reverse()
        } else if app.contexts.is_open(context) {
            app.colours.of_context(context).bold().underline()
        } else {
            Style::default()
        };
        column = grid.put(0, column, &(context + 1).to_string(), style);
        column = grid.put(0, column, " ", Style::default());
    }
    let path = short_path(&app.directory, app.home.as_deref(), columns);
    let mut path_end = grid.put(0, column, &path, app.colours.of_context(app.contexts.active).underline());
    if app.deep {
        path_end = grid.put(0, path_end, " find", Style::default().bold());
    }

    if app.cursor.first > 0 {
        grid.put(top, 0, "^", Style::default());
    }
    let details = Details::fitting(app.detail, columns);
    let first = app.cursor.first;
    let end = app.listed.min(first + rows.max(0) as usize);
    for (line, index) in (first..end).enumerate() {
        draw_entry(grid, top + 1 + line as isize, app, index, details, columns);
    }
    if end < app.listed {
        grid.put(list_end - 2, 0, "v", Style::default());
    }
    if app.detail && app.listed > 0 {
        grid.put(top + 1 + (app.cursor.at - first) as isize, 0, ">", Style::default().bold());
    }

    if app.caption_shown(grid.rows) {
        let style = Style::default().dim();
        let mut name = 1;
        if details != Details::None {
            let time = if details == Details::Full { 19 } else { 16 };
            grid.put(1, 1, "modified", style);
            grid.put(1, 1 + time + 1, "mode", style);
            if details == Details::Full {
                grid.put(1, 1 + time + 11 + 7 - 4, "cloc", style);
                grid.put(1, 1 + time + 11 + 7 + 9 + 1 - 4, "size", style);
            } else {
                grid.put(1, 1 + time + 11 + 9 - 4, "size", style);
            }
            name += details.columns();
        }
        if name + 4 <= columns {
            grid.put(1, name, "name", style);
        }
    }

    let corner = corner(app);
    if !corner.is_empty() && corner.len() + 2 < full.saturating_sub(path_end) {
        grid.put(0, full - corner.len() - 1, &corner, Style::default().dim());
    }
    preview::draw(grid, app, list_end);
}

fn draw_hints(grid: &mut Grid) {
    let top = grid.rows as isize - HINT_ROWS;
    if top < 6 {
        return;
    }
    let (mut column, mut row) = (0, 0);
    for (key, what) in HINTS {
        // the two overlap by a column, as in the C version
        let taken = key.len() + what.len() + 4;
        if column + taken - 1 > grid.columns {
            row += 1;
            if row >= HINT_ROWS {
                break;
            }
            column = 0;
        }
        grid.put(top + row, column, &format!(" {key} "), Style::default().reverse());
        grid.put(top + row, column + key.len() + 1, &format!(" {what} "), Style::default());
        column += taken;
    }
}

/// Clears the rest of the row a text has flowed to. As in curses, nothing is cleared when it has flowed to the last row
/// of the screen.
fn clear_after(grid: &mut Grid, (row, column): (usize, usize)) {
    if row + 1 < grid.rows {
        grid.clear_from(row as isize, column);
    }
}

/// The status line. It runs over the key hints when the screen is too narrow for it, and clears what is left of the
/// row it ends in.
fn draw_status(grid: &mut Grid, app: &mut App) {
    if app.stale.is_none() {
        draw_hints(grid);
    }
    let Some(last) = grid.rows.checked_sub(HINT_ROWS as usize + 1) else { return };
    let style = app.colours.of_context(app.contexts.active);
    // set when the space after a size has been stepped back over, which makes curses clear even in the last row
    let mut back = false;
    let end = if app.listed == 0 {
        grid.flow((last, 0), "0/0", style)
    } else {
        if app.file_info && last > 0 {
            let info = app.describe();
            // `file` ends its answer with a newline, which clears the rest of the row (the border of the preview)
            let end = grid.flow((last - 1, 2), &info, style);
            clear_after(grid, end);
        }
        let entry = &app.entries[app.cursor.at];
        let hidden = if app.shown.hidden { "H " } else { "" };
        let mut at = grid.flow((last, 0), &format!("{}/{} ", app.cursor.at + 1, app.listed), style);
        let count = app.selection.count();
        if app.selection.on || count > 0 {
            let mark = if app.selection.range.is_some() { "*" } else if app.selection.on { "+" } else { "" };
            let count = if count > 0 { count.to_string() } else { String::new() };
            at = grid.flow(at, &format!(" {mark}{count} "), style.reverse());
            at = grid.flow(at, " ", style);
        }
        at = grid.flow(at, &format!("{hidden}Name A-Z "), style);
        at = grid.flow(at, &sys::date_time(entry.modified, false), if entry.young { style.reverse() } else { style });
        at = grid.flow(at, &format!(" {} ", format::permissions(entry.mode, 'l')), style);
        let name = OsStr::from_bytes(entry.name_bytes());
        if entry.kind() == entry::LINK {
            if !app.file_info {
                let target = std::fs::read_link(app.directory.join(name)).map(|t| t.into_os_string()).unwrap_or_default();
                let target = target.as_bytes();
                at = grid.flow(at, &format::size(target.len() as u64), style);
                if target.len() > 1 {
                    at = grid.flow(at, " ->", style);
                    let room = grid.columns.saturating_sub(at.1);
                    at = grid.flow(at, &printable(&target[..target.len().min(room)]), style);
                }
            }
        } else {
            at = grid.flow(at, &format!("{} ", format::size(entry.size)), style);
            let bytes = entry.name_bytes();
            let ending = bytes.iter().rposition(|&b| b == b'.').filter(|&d| (2..=5).contains(&(bytes.len() - d)));
            match ending.filter(|_| entry.kind() == entry::FILE) {
                Some(dot) => at = grid.flow(at, &printable(&bytes[dot..]), style),
                // back over the space
                None if at.1 > 0 => (at.1, back) = (at.1 - 1, true),
                None => {}
            }
            if entry.hard_link
                && let Ok(info) = std::fs::metadata(app.directory.join(name))
            {
                use std::os::unix::fs::MetadataExt;
                at = grid.flow(at, &format!(" {}-{}", info.nlink(), info.ino()), style);
            }
        }
        at
    };
    if back {
        grid.clear_from(end.0 as isize, end.1);
    } else {
        clear_after(grid, end);
    }
    if let Some(message) = app.message.as_deref().or(app.blank.then_some("")) {
        let end = grid.flow((last, 0), message, style);
        clear_after(grid, end);
    }
}

/// The prompt of the filter in the place of the status line, and over the line above it what `file` says and how the
/// list is ordered, or how the filter matches. Returns where the prompt ends.
fn draw_prompt(grid: &mut Grid, app: &mut App) -> Option<(usize, usize)> {
    let last = grid.rows.checked_sub(HINT_ROWS as usize + 1)?;
    if last > 0 {
        let info = if app.file_info && app.listed > 0 { app.describe() } else { String::new() };
        let hidden = if app.shown.hidden { "H" } else { "" };
        let right = if info.is_empty() {
            format!("{hidden}{}", app.filter.described())
        } else {
            let end = grid.flow((last - 1, 2), &info, app.colours.of_context(app.contexts.active));
            clear_after(grid, end);
            if app.shown.hidden { "H ".into() } else { String::new() }
        };
        if let Some(column) = grid.columns.checked_sub(right.len()) {
            grid.flow((last - 1, column), &right, app.colours.of_context(app.contexts.active));
        }
    }
    let unmatched = app.typing.as_ref().is_some_and(|p| p.unmatched);
    let style = app.colours.of_context(app.contexts.active);
    let end = grid.flow((last, 0), &app.filter.prompt(), if unmatched { style.reverse() } else { style });
    clear_after(grid, end);
    Some(end)
}

/// The line of rename after its prompt: the text in the window of the row, and where the caret is.
fn draw_line(grid: &mut Grid, line: &Line, style: Style) -> Option<(usize, usize)> {
    let last = grid.rows.checked_sub(HINT_ROWS as usize + 1)?;
    let x = crate::width::text_width(line.prompt);
    grid.clear_from(last as isize, x);
    let (text, column) = line.shown(grid.columns);
    let end = grid.flow((last, x), &text, style);
    // curses refuses to move beyond the row: the caret stays where the text ended
    Some(if column < grid.columns { (last, column) } else { end })
}

/// Draws the whole screen; returns where the cursor of the terminal is to be seen.
pub fn draw(grid: &mut Grid, app: &mut App) -> Option<(usize, usize)> {
    let rows = app.listed_rows(grid.rows);
    app.cursor.go(app.cursor.at as isize, app.listed, rows, true);
    // too narrow for a list: only the status line
    if grid.columns > NARROWEST {
        draw_list(grid, app);
    }
    match &app.typing {
        None => {
            draw_status(grid, app);
            if let Some(Ask::Line(line)) = &app.ask {
                return draw_line(grid, line, app.colours.of_context(app.contexts.active));
            }
        }
        Some(prompt) => {
            if prompt.before.is_some() {
                draw_status(grid, app);
            }
            return draw_prompt(grid, app);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_paths_keep_first_letters() {
        let path = Path::new("/home/someone/projects/finedistro/apps");
        assert_eq!(short_path(path, None, 90), "/home/someone/projects/finedistro/apps");
        assert_eq!(short_path(path, None, 40), "/h/s/p/f/apps");
        assert_eq!(short_path(path, Some(Path::new("/home/someone")), 40), "~/p/f/apps");
        assert_eq!(short_path(Path::new("/home/someone"), Some(Path::new("/home/someone")), 80), "~");
        assert_eq!(short_path(path, Some(Path::new("/")), 80), "/home/someone/projects/finedistro/apps");
    }

    #[test]
    fn names_that_are_not_utf8_stay_visible() {
        assert_eq!(printable(b"bad\xffname\n"), "bad\u{fffd}name?");
    }

    #[test]
    fn names_are_cut_by_columns() {
        assert_eq!(fitting("abcdef", 3), "abc");
        assert_eq!(fitting("a漢b", 2), "a");
        assert_eq!(fitting("ab", 9), "ab");
    }

    #[test]
    fn colours_from_the_environment() {
        let colours = Colours::new(Some("2136"), Some("c1e2272e006033f7c6d6abc4"));
        assert_eq!(colours.context, [2, 1, 3, 6, 4, 4, 4, 4]);
        assert_eq!(colours.kind, DEFAULT_KINDS);
        assert_eq!(Colours::new(Some("#0aff;12"), Some("0102")).context[..3], [10, 255, 4]);
    }
}
