//! The nnn fork of caveutils in Rust, ported from `../../nnn`. So far: the list with its columns, moving around, the
//! filter and the selection.

mod contexts;
mod cursor;
mod entry;
mod filter;
mod format;
mod grid;
mod keys;
mod lines;
mod ops;
mod preview;
mod query;
mod run;
mod selection;
mod session;
mod sys;
#[allow(dead_code)]
#[path = "../../fzf/src/term.rs"]
mod term;
#[allow(dead_code)]
#[path = "../../fzf/src/width.rs"]
mod width;
mod trash;
mod view;

use std::ffi::{OsStr, OsString};
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::os::fd::AsRawFd;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::os::unix::process::CommandExt;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::time::Duration;

use contexts::Contexts;
use cursor::Cursor;
use entry::{Entry, Shown};
use filter::Filter;
use grid::Grid;
use keys::Key;
use lines::{Counter, Lines};
use ops::{Ask, Job, Op};
use selection::Selection;
use view::Colours;

/// Screen rows at the bottom for the key hints.
const HINT_ROWS: isize = 2;
/// A terminal with fewer rows has no caption over the columns.
const CAPTION_ROWS: usize = 12;
/// How long the rest of a key sequence is waited for.
const SEQUENCE: Duration = Duration::from_millis(30);

const ENTER_SCREEN: &[u8] = b"\x1b[?1049h\x1b[?25l\x1b[?7l\x1b[?1h\x1b=";
const LEAVE_SCREEN: &[u8] = b"\x1b[?1l\x1b>\x1b[?7h\x1b[?25h\x1b[?1049l";

const USAGE: &str = "usage: nnn [-HdiRuV] [path]
  -H  show hidden files
  -d  detail columns
  -i  what the hovered file is, as `file` says it
  -R  do not go around at the ends of the list
  -S  keep the contexts for the next run (not read when a path is given)
  -u  a file operation asks about the selection only when nothing is picked in this run
  -V  version
This is a port in progress: the list, moving around, the filter, the selection and trash, remove, copy, move and rename (x X p v ^R). NNN_OPENER, NNN_TMPFILE, NNN_COLORS, NNN_FCOLORS, NNN_BAR and
NNN_CAPTION, NNN_SEL and NNN_TRASH are read as by the C version. NNN_OPTS holds option letters (Hdiu), the command line comes after it.";

/// Keys of the C version that do nothing here yet.
const NOT_YET: &str = "?*:;=>0'9BEJTbcprstuz";
const NOT_YET_CTRL: &str = "fnqtwj";

/// What a context that is not on the screen keeps: where it is and what it shows.
struct Slot {
    directory: PathBuf,
    last_directory: Option<PathBuf>,
    /// The name the cursor was on.
    hover: Vec<u8>,
    shown: Shown,
    filter: Filter,
    deep: bool,
}

pub struct App {
    contexts: Contexts<Slot>,
    directory: PathBuf,
    first_directory: PathBuf,
    last_directory: Option<PathBuf>,
    home: Option<PathBuf>,
    /// All that was read of the directory; the first `listed` of them are on the list.
    entries: Vec<Entry>,
    listed: usize,
    filter: Filter,
    /// The find mode (`f`): everything below the directory is listed, by its path from there.
    deep: bool,
    /// The prompt of the filter, while it is being typed.
    typing: Option<Prompt>,
    /// Escape was the last key: another one quits.
    escaped: bool,
    selection: Selection,
    /// A question or a line that waits for keys.
    ask: Option<Ask>,
    /// A command for the terminal, which the main loop runs.
    job: Option<Job>,
    /// With a selection made here, operations use it without asking which.
    prefer_selection: bool,
    /// `NNN_TRASH` is set: x trashes.
    trash: bool,
    cursor: Cursor,
    shown: Shown,
    detail: bool,
    caption: bool,
    file_info: bool,
    around: bool,
    /// The rows of the screen at the last key.
    screen_rows: usize,
    /// Said on the status line until the next key.
    message: Option<String>,
    /// After a command of `]` the screen is as it was before it, without the key hints; this holds what was marked.
    stale: Option<Vec<Vec<u8>>>,
    /// The status line is blank until the next key (the prompt that was there is gone).
    blank: bool,
    counter: Counter,
    colours: Colours,
    /// The items of the corner, `NNN_BAR`.
    corner: String,
    /// The last answer of `file` and what it was about.
    described: Option<(PathBuf, i64, u64, String)>,
    /// The preview pane is on (`P`).
    preview: bool,
    /// What the pane showed of the last file that is not text.
    preview_cache: Option<preview::Cached>,
    /// Keys are waiting: the pane does not spend time on a file that is gone in a moment.
    keys_waiting: bool,
}

/// The filter being typed.
struct Prompt {
    /// How many entries were listed when it was opened: erasing goes back to these.
    total: usize,
    /// Nothing can be made of the text yet.
    unmatched: bool,
    /// Until the list is drawn anew it keeps the key hints under the prompt, and the marks of this filter.
    before: Option<Filter>,
}

enum Quit {
    /// Leaves the directory for the shell to go to, if it asked.
    Leaving,
    /// The same even when it did not ask.
    ToDirectory,
    Staying,
    Failing,
    /// With the selection printed.
    Picked,
}

impl App {
    fn caption_shown(&self, rows: usize) -> bool {
        self.caption && rows >= CAPTION_ROWS
    }

    /// How many entries fit on a screen of so many rows.
    fn listed_rows(&self, rows: usize) -> isize {
        rows as isize - HINT_ROWS - 4 - isize::from(self.caption_shown(rows))
    }

    fn report(&mut self, error: &io::Error) {
        self.message = Some(sys::error_text(error));
    }

    /// Reads the directory and puts the cursor on the entry of the name `hover`.
    fn load(&mut self, hover: &[u8], rows: isize) {
        // a directory that has gone: the nearest one above that is there
        while let Err(error) = std::env::set_current_dir(&self.directory) {
            self.report(&error);
            if !self.directory.pop() {
                break;
            }
        }
        let read = if self.deep {
            entry::read_deep(&self.directory, self.shown).map(|(entries, cut)| {
                if cut {
                    self.message = Some(format!("find: only the first {} are listed", entry::DEEP_LIMIT));
                }
                entries
            })
        } else {
            entry::read(&self.directory, self.shown)
        };
        self.entries = match read {
            Ok(entries) => entries,
            Err(error) => {
                self.report(&error);
                Vec::new()
            }
        };
        self.listed = self.entries.len();
        if !self.entries.is_empty() {
            let at = if hover.is_empty() { 0 } else { entry::find(&self.entries, hover) };
            self.cursor.go(at as isize, self.listed, rows, false);
        }
    }

    fn change_directory(&mut self, to: PathBuf, hover: &[u8], rows: isize) {
        if let Err(error) = std::env::set_current_dir(&to) {
            self.report(&error);
            return;
        }
        self.last_directory = Some(std::mem::replace(&mut self.directory, to));
        self.counter.left_directory();
        self.deep = false;
        self.filter.clear();
        self.load(hover, rows);
    }

    fn reload(&mut self, rows: isize) {
        let hover = self.hovered().map(|e| e.name_bytes().to_vec()).unwrap_or_default();
        self.load(&hover, rows);
    }

    /// The directory is read again. What is typed in the filter stays applied.
    fn reread(&mut self, hover: &[u8]) {
        self.described = None;
        let rows = self.listed_rows(self.screen_rows);
        self.load(hover, rows);
        if !self.filter.text.is_empty() && self.narrow().is_some() && !hover.is_empty() && self.listed > 0 {
            // the list is shorter now: the cursor goes to where the name is in it
            let at = entry::find(&self.entries[..self.listed], hover);
            self.cursor.go(at as isize, self.listed, rows, false);
        }
    }

    fn slot(&self) -> Slot {
        Slot {
            directory: self.directory.clone(),
            last_directory: self.last_directory.clone(),
            hover: self.hovered().map(|e| e.name_bytes().to_vec()).unwrap_or_default(),
            shown: self.shown,
            filter: self.filter.clone(),
            deep: self.deep,
        }
    }

    /// Puts away what `restored` replaces: a context that was kept comes back, a new one starts as this one is.
    fn restore(&mut self, restored: Option<Slot>) {
        let Some(slot) = restored else { return };
        self.directory = slot.directory;
        self.last_directory = slot.last_directory;
        self.shown = slot.shown;
        self.filter = slot.filter;
        self.deep = slot.deep;
        self.counter.left_directory();
        self.reread(&slot.hover);
    }

    fn switch_context(&mut self, to: usize) {
        let here = self.slot();
        let restored = self.contexts.switch(to, here);
        self.restore(restored);
    }

    /// Tab: the next open context; alone, it opens the next one. Shift and Tab: the one before.
    fn cycle_context(&mut self, forward: bool) {
        let here = self.slot();
        let restored = self.contexts.cycle(forward, here);
        self.restore(restored);
    }

    /// `w`: closes this context only and shows its neighbour; the last one stays.
    fn close_context(&mut self) {
        if !self.contexts.can_close() {
            self.message = Some("the only context".into());
            return;
        }
        let here = self.slot();
        let restored = self.contexts.close(here);
        self.restore(restored);
    }

    /// `R`: the context that `w` closed last, in its place if that is free.
    fn reopen_context(&mut self) {
        let here = self.slot();
        match self.contexts.reopen(here) {
            Ok(kept) => self.restore(Some(kept)),
            Err(_) => self.message = Some("no closed context".into()),
        }
    }

    fn list(&self) -> &[Entry] {
        &self.entries[..self.listed]
    }

    fn hovered(&self) -> Option<&Entry> {
        self.list().get(self.cursor.at)
    }

    fn path_of(&self, entry: &Entry) -> PathBuf {
        self.directory.join(OsStr::from_bytes(entry.name_bytes()))
    }

    fn back(&mut self, rows: isize) {
        if self.deep {
            self.leave_find(rows);
            return;
        }
        let Some(above) = self.directory.parent().map(Path::to_path_buf) else { return };
        let left = self.directory.file_name().map(|n| n.as_bytes().to_vec()).unwrap_or_default();
        self.change_directory(above, &left, rows);
    }

    /// The find mode (`f`) is on or off; on, the filter is asked for at once.
    fn find(&mut self, rows: isize) {
        if self.deep {
            self.leave_find(rows);
            return;
        }
        self.deep = true;
        self.filter.clear();
        self.reload(rows);
        self.open_prompt(Filter::default());
    }

    /// The plain list again, the cursor where it was if the name is in this directory.
    fn leave_find(&mut self, rows: isize) {
        self.deep = false;
        self.filter.clear();
        self.reload(rows);
    }

    /// Into a directory; a file goes to the opener. In the find mode both go to where they are.
    fn open(&mut self, rows: isize) {
        let Some(entry) = self.hovered() else { return };
        let path = self.path_of(entry);
        if entry.enterable {
            self.change_directory(path, b"", rows);
            return;
        }
        if self.deep {
            if let (Some(parent), Some(name)) = (path.parent(), path.file_name()) {
                let name = name.as_bytes().to_vec();
                self.change_directory(parent.to_path_buf(), &name, rows);
            }
            return;
        }
        match fs::metadata(&path) {
            Err(error) => self.report(&error),
            // what the C version says of a file that is not a regular one
            Ok(info) if !info.is_file() => self.message = Some("?".into()),
            Ok(info) if info.len() == 0 => self.message = Some("empty! edit/open with".into()),
            Ok(_) => {
                if let Err(error) = start_opener(&path) {
                    self.report(&error);
                }
            }
        }
    }

    /// Home, the first directory or the root; asked for again there, back to where one came from.
    fn go_to(&mut self, to: Option<PathBuf>, again_goes_back: bool, rows: isize) {
        let to = match to {
            Some(to) if to == self.directory => {
                if !again_goes_back {
                    return;
                }
                self.last_directory.clone()
            }
            other => other,
        };
        match to {
            Some(to) => self.change_directory(to, b"", rows),
            None => self.message = Some("not set".into()),
        }
    }

    /// What `file` says about the hovered entry.
    fn describe(&mut self) -> String {
        let Some(entry) = self.hovered() else { return String::new() };
        let path = self.directory.join(OsStr::from_bytes(entry.name_bytes()));
        let (modified, size) = (entry.modified, entry.size);
        if let Some((about, m, s, text)) = &self.described
            && *about == path
            && *m == modified
            && *s == size
        {
            return text.clone();
        }
        let name = OsStr::from_bytes(entry.name_bytes());
        let answer = Command::new("file").arg("-b").arg("--").arg(name).current_dir(&self.directory).stdin(Stdio::null()).stderr(Stdio::null()).output();
        let text = answer.map(|a| view::printable(a.stdout.split(|&b| b == b'\n').next().unwrap_or_default())).unwrap_or_default();
        self.described = Some((path, modified, size, text.clone()));
        text
    }

    fn open_prompt(&mut self, before: Filter) {
        self.typing = Some(Prompt { total: self.listed, unmatched: false, before: Some(before) });
    }

    /// The list is drawn anew under the prompt.
    fn redrawn(&mut self) {
        if let Some(prompt) = &mut self.typing {
            (prompt.before, prompt.unmatched) = (None, false);
        }
    }

    /// Applies the filter to what is listed.
    fn narrow(&mut self) -> Option<usize> {
        let (counter, directory) = (&mut self.counter, &self.directory);
        let kept = filter::apply(&self.filter, &mut self.entries[..self.listed], |entry| match counter.at_once(directory, entry) {
            Lines::Counted(n) => Some(n),
            _ => None,
        });
        if let Some(kept) = kept {
            self.listed = kept;
        }
        kept
    }

    /// The filter has become shorter: it is applied to all that was listed when the prompt was opened.
    fn widen(&mut self) {
        let Some(prompt) = &mut self.typing else { return };
        prompt.unmatched = false;
        let before = std::mem::replace(&mut self.listed, prompt.total);
        self.cursor.at = 0;
        match self.narrow() {
            Some(_) => self.redrawn(),
            None => self.listed = before,
        }
    }

    /// A key while the filter is typed. One that means nothing to the prompt closes it and does what it always does.
    fn type_key(&mut self, key: Key, screen: usize) -> Option<Quit> {
        use Key::*;
        match key {
            Backspace | Delete | Ctrl('h') => {
                if self.filter.text.pop().is_some() {
                    self.widen();
                } else {
                    // nothing left to erase: the directory is read again and the prompt stays
                    self.typing = None;
                    self.reload(self.listed_rows(screen));
                    self.open_prompt(self.filter.clone());
                }
            }
            Ctrl('l') => {
                if !self.filter.text.is_empty() {
                    self.filter.clear();
                    self.widen();
                } else if self.filter.restore() {
                    self.cursor.at = 0;
                    if self.narrow().is_some() {
                        self.redrawn();
                    }
                } else {
                    self.typing = None;
                    return self.press(key, screen);
                }
            }
            Escape => self.typing = None,
            Char('?') if self.filter.text.is_empty() => {
                self.typing = None;
                return self.press(key, screen);
            }
            Char(c) => return self.type_character(c, screen),
            // Alt and a key runs a plugin in the C version
            Alt(c) if c != '\x1b' => {
                self.typing = None;
                return self.press(Char(';'), screen);
            }
            Other => {}
            _ => {
                self.typing = None;
                return self.press(key, screen);
            }
        }
        None
    }

    fn type_character(&mut self, c: char, screen: usize) -> Option<Quit> {
        if self.filter.text.is_empty() {
            if c == ':' || c == '/' {
                if c == ':' {
                    self.filter.exact_case = !self.filter.exact_case;
                } else {
                    self.filter.next_mode();
                }
                if let Some(prompt) = &mut self.typing {
                    prompt.unmatched = false;
                }
                return None;
            }
            self.cursor.at = 0;
        } else if self.filter.full() {
            return None;
        }
        // `/` is never part of the filter: after a name it asks to go into the directory of exactly that name
        if c != '/' {
            self.filter.text.push(c);
        }
        // a longer fzf query can keep more (`a | b`, `!a`): it is applied to all that was listed
        if self.filter.mode == filter::Mode::Fzf {
            if let Some(prompt) = &self.typing {
                self.listed = prompt.total;
            }
        }
        match self.narrow() {
            None => {
                if let Some(prompt) = &mut self.typing {
                    prompt.unmatched = true;
                }
            }
            // fzf asks for what is not there yet while it is typed (`type:d` starts as `t`): it may show nothing
            Some(0) if self.filter.mode != filter::Mode::Fzf => {
                self.filter.text.pop();
                self.widen();
            }
            Some(kept) => {
                // an fzf query is written to the end: Enter opens what is left
                let enter = if self.filter.mode == filter::Mode::Fzf {
                    None
                } else if kept == 1 {
                    Some(0)
                } else {
                    (c == '/').then(|| self.list().iter().position(|e| e.name_bytes() == self.filter.text.as_bytes())).flatten()
                };
                let enter = enter.filter(|&at| {
                    let entry = &self.entries[at];
                    entry.enterable && fs::read_dir(self.path_of(entry)).is_ok()
                });
                if let Some(at) = enter {
                    self.cursor.at = at;
                    self.typing = None;
                    return self.press(Key::Enter, screen);
                }
                self.redrawn();
            }
        }
        None
    }

    fn listed_paths(&self, range: std::ops::Range<usize>) -> Vec<Vec<u8>> {
        self.list()[range].iter().map(|e| self.path_of(e).into_os_string().into_vec()).collect()
    }

    /// Picks the hovered entry or lets it go, and moves on.
    fn select_one(&mut self, rows: isize) {
        let Some(entry) = self.hovered() else { return };
        let path = self.path_of(entry).into_os_string().into_vec();
        self.selection.range = None;
        if let Err(error) = self.selection.toggle(path) {
            self.report(&error);
        }
        if self.cursor.at + 1 < self.listed {
            self.cursor.go(self.cursor.at as isize + 1, self.listed, rows, false);
        }
    }

    /// Marks where a range starts; marked again, picks all from there to here. Twice on one entry lets everything go.
    fn select_range(&mut self) {
        if self.listed == 0 {
            return;
        }
        self.selection.on = true;
        let started = self.selection.range.take();
        let inode = match fs::metadata(&self.directory) {
            Ok(info) => info.ino(),
            Err(error) => return self.report(&error),
        };
        let done = match started {
            None => {
                self.selection.range = Some((inode, self.cursor.at));
                Ok(())
            }
            Some((from, _)) if from != inode => {
                self.message = Some("dir changed, range sel off".into());
                Ok(())
            }
            Some((_, start)) if start == self.cursor.at => self.selection.clear(),
            Some((_, start)) => {
                let (first, last) = (start.min(self.cursor.at), start.max(self.cursor.at));
                // a filter may have made the list shorter since
                let paths = self.listed_paths(first.min(self.listed)..(last + 1).min(self.listed));
                self.selection.add(paths.into_iter())
            }
        };
        if let Err(error) = done {
            self.report(&error);
        }
    }

    /// Turns the selection of every listed entry around; `all` picks them all unless all are picked.
    fn select_listed(&mut self, all: bool) {
        if self.listed == 0 {
            return;
        }
        self.selection.range = None;
        let paths = self.listed_paths(0..self.listed);
        let done = if all && !paths.iter().all(|p| self.selection.contains(p)) {
            self.selection.add(paths.into_iter())
        } else {
            self.selection.invert(&paths)
        };
        if let Err(error) = done {
            self.report(&error);
        }
    }

    fn selected_size(&self) -> u64 {
        let picked = |e: &&Entry| self.selection.contains(self.path_of(e).as_os_str().as_bytes());
        self.list().iter().filter(picked).map(|e| e.size).sum()
    }

    fn press(&mut self, key: Key, screen: usize) -> Option<Quit> {
        use Key::*;
        self.screen_rows = screen;
        if self.ask.is_some() {
            let rows = self.listed_rows(screen);
            self.answer(key, rows);
            return None;
        }
        self.message = None;
        self.blank = false;
        if self.typing.is_some() {
            return self.type_key(key, screen);
        }
        let escaped = std::mem::take(&mut self.escaped);
        let rows = self.listed_rows(screen);
        let n = self.listed;
        match key {
            Escape if escaped => return Some(Quit::Leaving),
            Escape => self.escaped = true,
            Alt('\x1b') => return Some(Quit::Leaving),
            Char('/') => {
                let before = self.filter.clone();
                self.filter.clear();
                self.open_prompt(before);
            }
            Char(' ' | '+') => self.select_one(rows),
            Char('m') => self.select_range(),
            Char('a') => self.select_listed(true),
            Char('A') => self.select_listed(false),
            Char('x') | Ctrl('x') => self.operate(Op::Trash),
            Char('X') => self.operate(Op::Remove),
            Char('p') | Ctrl('p') => self.operate(Op::Copy),
            Char('v') | Ctrl('v') => self.operate(Op::Move),
            Ctrl('r') => self.operate(Op::Rename),
            Char('S') => self.message = Some(format::size(self.selected_size())),
            Down | Char('j') => self.cursor.down(n, rows, self.around),
            Up | Char('k') => self.cursor.up(n, rows, self.around),
            PageDown => self.cursor.page(true, false, n, rows),
            PageUp => self.cursor.page(false, false, n, rows),
            Ctrl('d') => self.cursor.page(true, true, n, rows),
            Ctrl('u') => self.cursor.page(false, true, n, rows),
            Home | Char('g') | Ctrl('a') => self.cursor.go(0, n, rows, true),
            End | Char('G') | Ctrl('e') => self.cursor.go(n as isize - 1, n, rows, true),
            Ctrl('y') => {
                let next = (1..n).map(|i| (self.cursor.at + i) % n).find(|&i| self.entries[i].young);
                if let Some(next) = next {
                    self.cursor.go(next as isize, n, rows, false);
                }
            }
            Left => self.back(rows),
            Right | Enter => self.open(rows),
            Char('~') => self.go_to(self.home.clone(), true, rows),
            Char('@') => self.go_to(Some(self.first_directory.clone()), false, rows),
            Char('-') => self.go_to(self.last_directory.clone(), true, rows),
            Char('`') => self.go_to(Some("/".into()), true, rows),
            Char('.' | 'h') => {
                self.shown.hidden = !self.shown.hidden;
                self.filter.clear();
                self.reload(rows);
            }
            Char('l') => {
                self.shown.links = !self.shown.links;
                self.filter.clear();
                self.reload(rows);
            }
            Char('d') => self.detail = !self.detail,
            Char('C') => {
                self.caption = !self.caption;
                let rows = self.listed_rows(screen);
                self.cursor.go(self.cursor.at as isize, n, rows, true);
            }
            Char('f') => self.find(rows),
            Ctrl('l') => {
                self.described = None;
                self.deep = false;
                self.filter.clear();
                self.reload(rows);
            }
            Char(c @ '1'..='8') => self.switch_context(c as usize - '1' as usize),
            Ctrl('i') => self.cycle_context(true),
            BackTab => self.cycle_context(false),
            Char('w') => self.close_context(),
            Char('R') => self.reopen_context(),
            Char('e') => self.edit(),
            Char('P') => self.preview = !self.preview,
            Char('!') => self.shell(),
            Char(']') => self.commands(),
            Char('o') | Ctrl('o') => self.open_with(),
            Char('q') | Ctrl('q') => return Some(Quit::Leaving),
            Ctrl('g') => return Some(Quit::ToDirectory),
            Alt('q') => return Some(Quit::Staying),
            Char('Q') => return Some(if self.selection.count() > 0 { Quit::Picked } else { Quit::Failing }),
            Char(c) if NOT_YET.contains(c) => self.message = Some(format!("'{c}' is not in the Rust version yet")),
            Ctrl(c) if NOT_YET_CTRL.contains(c) => self.message = Some(format!("ctrl-{c} is not in the Rust version yet")),
            _ => {}
        }
        None
    }
}

/// Runs a command with the terminal as it was before the program: the screen of the list is left, and the command asks
/// what it wants. When it fails the user has the time to read what it said.
fn run_job(tty: &mut term::Tty, directory: &Path, job: &Job) -> io::Result<bool> {
    tty.restore();
    term::lend(true);
    let ran = (|| {
        // a program that is not there ends the way the C version's child does: it does nothing and exits well
        let succeeded = match Command::new(&job.program).args(&job.args).envs(job.env.iter().map(|(k, v)| (k, v))).current_dir(directory).stdin(tty.handle()?).stdout(tty.handle()?).status() {
            Ok(status) => status.success(),
            Err(error) if error.kind() == io::ErrorKind::NotFound => true,
            Err(error) => return Err(error),
        };
        if job.confirm == ops::Confirm::Always || (job.confirm == ops::Confirm::Failure && !succeeded) {
            tty.send(b"\n'Enter' to continue")?;
            let mut terminal = tty.handle()?;
            let mut byte = [0u8];
            while io::Read::read(&mut terminal, &mut byte)? > 0 && byte[0] != b'\n' {}
        }
        Ok(succeeded)
    })();
    term::lend(false);
    tty.raw()?;
    tty.switch(ENTER_SCREEN, LEAVE_SCREEN)?;
    ran
}

fn start_opener(path: &Path) -> io::Result<()> {
    let opener = std::env::var_os("NNN_OPENER").filter(|o| !o.is_empty()).unwrap_or_else(|| "xdg-open".into());
    let mut child = Command::new(opener).arg(path).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).process_group(0).spawn()?;
    std::thread::spawn(move || child.wait());
    Ok(())
}

/// `'it'\''s'`.
fn quoted(path: &Path) -> Vec<u8> {
    let mut out = vec![b'\''];
    for &b in path.as_os_str().as_bytes() {
        if b == b'\'' {
            out.extend_from_slice(b"'\\''");
        } else {
            out.push(b);
        }
    }
    out.push(b'\'');
    out
}

/// `nnn` under the directory of configuration files.
fn configuration(home: Option<&Path>) -> Option<PathBuf> {
    let config = std::env::var_os("XDG_CONFIG_HOME").filter(|c| !c.is_empty()).map(PathBuf::from);
    config.or_else(|| home.map(|h| h.join(".config"))).map(|c| c.join("nnn"))
}

/// Writes `cd 'directory'` for the shell that ran this to read.
fn leave_directory(directory: &Path, file: Option<OsString>, home: Option<&Path>) -> io::Result<()> {
    let file = match file {
        Some(file) => match (file.as_bytes().strip_prefix(b"~/"), home) {
            (Some(rest), Some(home)) => home.join(OsStr::from_bytes(rest)),
            _ => file.into(),
        },
        None => {
            let config = configuration(home).ok_or_else(|| io::Error::other("HOME is not set"))?;
            fs::create_dir_all(&config)?;
            config.join(".lastd")
        }
    };
    let mut text = b"cd ".to_vec();
    text.extend(quoted(directory));
    OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(file)?.write_all(&text)
}

/// The path as said, from the current directory, with `.` and `..` worked out on the text: links stay as they are.
fn absolute(path: &Path) -> io::Result<PathBuf> {
    let mut out = PathBuf::new();
    for part in std::path::absolute(path)?.components() {
        match part {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            other => out.push(other),
        }
    }
    Ok(out)
}

/// Where to begin: the directory, and the name in it to put the cursor on.
fn start(path: &Path) -> io::Result<(PathBuf, Vec<u8>)> {
    let bytes = path.as_os_str().as_bytes();
    let path = absolute(Path::new(OsStr::from_bytes(bytes.strip_prefix(b"file://").filter(|rest| !rest.is_empty()).unwrap_or(bytes))))?;
    let found = fs::metadata(&path);
    if found.as_ref().is_ok_and(|info| info.is_dir()) {
        return Ok((path, Vec::new()));
    }
    // a file, or a name that cannot be followed: its directory, if that is there
    match (path.parent(), path.file_name()) {
        (Some(above), Some(name)) if above.is_dir() && !bytes.ends_with(b"/") => Ok((above.to_path_buf(), name.as_bytes().to_vec())),
        _ => Err(found.err().unwrap_or_else(|| io::ErrorKind::NotADirectory.into())),
    }
}

struct Options {
    shown: Shown,
    file_info: bool,
    around: bool,
    prefer_selection: bool,
    session: bool,
    path: Option<PathBuf>,
}

fn options(arguments: impl Iterator<Item = OsString>) -> Result<Option<Options>, String> {
    let mut options = Options { shown: Shown { hidden: false, links: true }, file_info: false, around: true, prefer_selection: false, session: false, path: None };
    let mut only_paths = false;
    for argument in arguments {
        let bytes = argument.as_bytes();
        if !only_paths && bytes == b"--" {
            only_paths = true;
        } else if !only_paths && bytes.len() > 1 && bytes[0] == b'-' {
            for &letter in &bytes[1..] {
                match letter {
                    b'H' => options.shown.hidden = true,
                    b'i' => options.file_info = true,
                    b'R' => options.around = false,
                    b'u' => options.prefer_selection = true,
                    b'S' => options.session = true,
                    // the details are on anyway
                    b'd' => {}
                    b'h' => {
                        let _ = writeln!(io::stdout(), "{USAGE}");
                        return Ok(None);
                    }
                    b'V' => {
                        let _ = writeln!(io::stdout(), "nnn-rs {}", env!("CARGO_PKG_VERSION"));
                        return Ok(None);
                    }
                    _ => return Err(format!("-{} is not in the Rust version yet\n{USAGE}", letter.escape_ascii())),
                }
            }
        } else if options.path.is_none() {
            options.path = Some(PathBuf::from(OsString::from_vec(bytes.to_vec())));
        } else {
            return Err(format!("one path at most\n{USAGE}"));
        }
    }
    Ok(Some(options))
}

/// `NNN_OPTS` is the option letters without the dash (`Hdiu`). It is read first, so the command line comes after it
/// and has the last word; `h` and `V` are not options to keep.
fn env_options(value: &OsStr) -> Option<OsString> {
    let letters: Vec<u8> = value.as_bytes().iter().copied().filter(|b| b.is_ascii_alphabetic() && !b"hV".contains(b)).collect();
    (!letters.is_empty()).then(|| OsString::from_vec([b"-", letters.as_slice()].concat()))
}

/// The contexts of a session whose directories are still there; None when the one that was on the screen is not.
fn kept_places(saved: session::Saved) -> Option<(usize, Vec<(usize, Slot)>)> {
    let active = saved.active;
    let slots: Vec<_> = saved
        .contexts
        .into_iter()
        .filter(|p| p.directory.is_dir())
        .map(|p| (p.which, Slot { directory: p.directory, last_directory: None, hover: p.hover, shown: Shown { hidden: p.hidden, links: p.links }, filter: Filter::default(), deep: false }))
        .collect();
    slots.iter().any(|(which, _)| *which == active).then_some((active, slots))
}

/// Writes the contexts for the next run; a session that cannot be written is not worth failing the quit for.
fn save_session(file: &Path, app: &App) {
    let place = |which: usize, slot: &Slot| session::Place { which, hidden: slot.shown.hidden, links: slot.shown.links, directory: slot.directory.clone(), hover: slot.hover.clone() };
    let mut contexts: Vec<_> = app.contexts.others().map(|(which, slot)| place(which, slot)).collect();
    contexts.push(place(app.contexts.active, &app.slot()));
    let bytes = session::encode(&session::Saved { active: app.contexts.active, contexts });
    let Some(folder) = file.parent() else { return };
    let new = file.with_extension("new");
    if std::fs::create_dir_all(folder).and_then(|()| std::fs::write(&new, bytes)).and_then(|()| std::fs::rename(&new, file)).is_err() {
        let _ = std::fs::remove_file(&new);
    }
}

fn run() -> Result<ExitCode, String> {
    let from_env = std::env::var_os("NNN_OPTS").and_then(|v| env_options(&v));
    let Some(options) = options(from_env.into_iter().chain(std::env::args_os().skip(1)))? else { return Ok(ExitCode::SUCCESS) };
    sys::use_locale();
    let text = |name| std::env::var(name).ok();
    // the directory as the shell knows it, with the links it came through
    let here = || std::env::var_os("PWD").filter(|p| !p.is_empty()).map(PathBuf::from).map_or_else(std::env::current_dir, Ok);
    let here = here().unwrap_or_else(|_| "/".into());
    let (directory, hover) = match &options.path {
        Some(path) => start(path).map_err(|e| format!("{}: {}", path.display(), sys::error_text(&e)))?,
        None => (here.clone(), Vec::new()),
    };
    let mut shown = options.shown;
    // a hidden file or directory asked for by name is shown
    let named = if hover.is_empty() { directory.file_name().map(OsStr::as_bytes) } else { Some(hover.as_slice()) };
    shown.hidden |= options.path.is_some() && named.is_some_and(|n| n.starts_with(b"."));
    // `@` goes back to where a file was asked for from
    let first_directory = if hover.is_empty() { directory.clone() } else { here };

    let home = std::env::var_os("HOME").filter(|h| !h.is_empty()).map(PathBuf::from);
    // the contexts of the last run come back, unless a place was asked for
    let session_file = options.session.then(|| configuration(home.as_deref())).flatten().map(|c| c.join("session"));
    let restored = session_file.as_ref().filter(|_| options.path.is_none()).and_then(|f| std::fs::read(f).ok()).and_then(|b| session::decode(&b)).and_then(kept_places);
    let (directory, hover, shown, contexts) = match restored {
        Some((active, mut slots)) => {
            let at = slots.iter().position(|(which, _)| *which == active).unwrap_or(0);
            let (_, here) = slots.swap_remove(at);
            (here.directory, here.hover, here.shown, Contexts::restored(active, slots))
        }
        None => (directory, hover, shown, Contexts::new()),
    };
    let selection = match std::env::var_os("NNN_SEL").filter(|s| !s.is_empty()) {
        Some(file) => absolute(Path::new(&file)).ok(),
        None => configuration(home.as_deref()).map(|c| c.join(".selection")),
    };

    let (mut tty, waker) = term::Tty::open().map_err(|e| format!("cannot open the terminal: {}", sys::error_text(&e)))?;
    let mut app = App {
        contexts,
        first_directory,
        directory,
        last_directory: None,
        home,
        entries: Vec::new(),
        listed: 0,
        filter: Filter::default(),
        deep: false,
        typing: None,
        escaped: false,
        selection: Selection::new(selection),
        cursor: Cursor::default(),
        shown,
        detail: true,
        caption: text("NNN_CAPTION").as_deref() != Some("0"),
        file_info: options.file_info,
        around: options.around,
        prefer_selection: options.prefer_selection,
        trash: text("NNN_TRASH").is_some_and(|t| !t.is_empty()),
        screen_rows: 0,
        ask: None,
        job: None,
        message: None,
        stale: None,
        blank: false,
        counter: Counter::new(move || waker.wake()),
        colours: Colours::new(text("NNN_COLORS").as_deref(), text("NNN_FCOLORS").as_deref()),
        corner: text("NNN_BAR").unwrap_or_else(|| "time date disc cloc".into()),
        described: None,
        preview: false,
        preview_cache: None,
        keys_waiting: false,
    };

    let lost = |e: io::Error| format!("the terminal: {}", sys::error_text(&e));
    tty.raw().map_err(lost)?;
    tty.switch(ENTER_SCREEN, LEAVE_SCREEN).map_err(lost)?;
    let (mut rows, mut columns) = tty.size();
    app.load(&hover, app.listed_rows(rows));

    let mut on_screen: Option<Grid> = None;
    // where the cursor of the terminal is shown, while something is typed
    let mut caret = None;
    let mut input = Vec::new();
    let waiting = tty.handle().map_err(lost)?;
    let quit = 'run: loop {
        app.counter.take();
        app.keys_waiting = term::readable(waiting.as_raw_fd(), 0);
        app.screen_rows = rows;
        let mut grid = Grid::new(rows, columns);
        let at = view::draw(&mut grid, &mut app);
        let mut changes = grid.changes(on_screen.as_ref());
        if !changes.is_empty() || at != caret {
            match at {
                Some((row, column)) => changes += &format!("\x1b[{};{}H\x1b[?25h", row + 1, column + 1),
                None if caret.is_some() => changes += "\x1b[?25l",
                None => {}
            }
            tty.send(changes.as_bytes()).map_err(lost)?;
        }
        on_screen = Some(grid);
        caret = at;

        let unfinished = !input.is_empty();
        let before = input.len();
        tty.wait(unfinished.then_some(SEQUENCE), &mut input).map_err(lost)?;
        if term::stopped() {
            break None;
        }
        if term::resized() {
            (rows, columns) = tty.size();
            on_screen = None;
            app.redrawn();
        }
        let all = unfinished && input.len() == before;
        while let Some((key, taken)) = keys::next(&input, all) {
            input.drain(..taken);
            if let Some(quit) = app.press(key, rows) {
                break 'run Some(quit);
            }
            if let Some(job) = app.job.take() {
                let succeeded = run_job(&mut tty, &app.directory, &job).map_err(lost)?;
                // what was typed while the command had the terminal was for it
                input.clear();
                on_screen = None;
                caret = None;
                app.finished(job.then, succeeded);
                break;
            }
        }
    };
    tty.restore();
    if let Some(file) = &session_file {
        save_session(file, &app);
    }
    if matches!(quit, Some(Quit::Picked)) {
        // the selection is the answer: it goes to the output, and its file stays
        let mut out = io::stdout();
        let mut text = app.selection.joined(b'\n');
        text.push(b'\n');
        out.write_all(&text).and_then(|()| out.flush()).map_err(|e| format!("cannot write the selection: {}", sys::error_text(&e)))?;
    } else {
        app.selection.drop_file();
    }

    let file = std::env::var_os("NNN_TMPFILE").filter(|f| !f.is_empty());
    let write = match quit {
        Some(Quit::ToDirectory) => true,
        Some(Quit::Leaving | Quit::Failing | Quit::Picked) => file.is_some(),
        Some(Quit::Staying) | None => false,
    };
    if write {
        leave_directory(&app.directory, file, app.home.as_deref()).map_err(|e| format!("cannot write the last directory: {}", sys::error_text(&e)))?;
    }
    Ok(if matches!(quit, Some(Quit::Failing)) { ExitCode::FAILURE } else { ExitCode::SUCCESS })
}

fn main() -> ExitCode {
    run().unwrap_or_else(|message| {
        eprintln!("nnn: {message}");
        ExitCode::FAILURE
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nnn_opts_are_letters_before_the_command_line() {
        let from = |text: &str| env_options(OsStr::new(text));
        assert_eq!(from("Hdiu"), Some(OsString::from("-Hdiu")));
        assert_eq!(from("-H d;hV"), Some(OsString::from("-Hd")));
        assert_eq!(from(""), None);
        assert_eq!(from("hV"), None);
        let got = options(from("Hi").into_iter().chain([OsString::from("-R")])).expect("options").expect("not help");
        assert!(got.shown.hidden && got.file_info && !got.around);
    }

    #[test]
    fn the_line_for_the_shell() {
        assert_eq!(quoted(Path::new("/a b/it's")), b"'/a b/it'\\''s'");
    }

    #[test]
    fn paths_as_said() {
        assert_eq!(absolute(Path::new("/a/./b/../c")).expect("absolute"), Path::new("/a/c"));
        assert_eq!(absolute(Path::new("/..")).expect("absolute"), Path::new("/"));
    }

    #[test]
    fn where_to_begin() {
        let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
        let at = |path: &str| start(&manifest.join(path));
        assert_eq!(at("src").expect("a directory"), (manifest.join("src"), Vec::new()));
        assert_eq!(at("src/main.rs").expect("a file"), (manifest.join("src"), b"main.rs".to_vec()));
        assert_eq!(at("src/nothing").expect("a missing name"), (manifest.join("src"), b"nothing".to_vec()));
        assert!(at("src/nothing/more").is_err() && at("src/main.rs/").is_err());
    }

    #[test]
    fn the_options_of_the_alias() {
        let read = |words: &[&str]| options(words.iter().map(OsString::from));
        let all = read(&["-Hdiu", "--", "-x"]).expect("read").expect("to run");
        assert!(all.shown.hidden && all.file_info && all.around);
        assert_eq!(all.path, Some(PathBuf::from("-x")));
        assert!(read(&["-z"]).is_err());
        assert!(read(&["a", "b"]).is_err());
    }
}
