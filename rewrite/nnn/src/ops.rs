//! Trash, remove, copy, move and rename, with the questions they ask. The C version waits for a key inside the call; here
//! a question is a state of the program (`Ask`) and the next key answers it. What has to run on the terminal (copy,
//! move and remove ask for themselves, on the tty) is handed to the main loop as a `Job`.

use std::ffi::{OsStr, OsString};
use std::fs;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::keys::Key;
use crate::{App, sys, trash, view, width};

/// The longest path.
pub const PATH_MAX: usize = 4096;
/// The longest line that is edited.
const LINE_MAX: usize = 256;
/// Removing more files than this asks twice.
const RECONFIRM: usize = 10;
/// What the built in trash says at most.
const TRASH_MESSAGE: usize = 512;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Op {
    Trash,
    Remove,
    Copy,
    Move,
    Rename,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Of {
    Current,
    Selection,
}

/// A question that waits for a key, or a line that is being edited.
pub enum Ask {
    /// `'c'urrent/'s'el?`
    Which(Op),
    /// `trash 'name'?`, `rm -rf 3 file(s)?`, and `Are you sure?` after it for many files.
    Sure { op: Op, of: Of, count: usize, again: bool },
    /// The name taken is there: `overwrite?`
    Overwrite { to: PathBuf, copy: bool },
    Line(Line),
    /// `['g'ui]/'c'li?` for the command that was typed after `open with: `
    Open(Vec<u8>),
}

/// What a line is for.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Purpose {
    Rename,
    /// A command of `]`; `ran` is whether one was run before it.
    Command { ran: bool },
    OpenWith,
}

/// The line of rename, in the place of the status line.
pub struct Line {
    pub prompt: &'static str,
    pub text: Vec<char>,
    pub at: usize,
    /// The name was left as it was: it is asked for again as the name of a copy.
    copy: bool,
    pub purpose: Purpose,
}

/// Whether a command waits for `Enter` when it ends, so that what it printed can be read.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Confirm {
    Never,
    /// when it failed
    Failure,
    Always,
}

/// A command for the terminal; `then` is what is done with its result.
pub struct Job {
    pub program: OsString,
    pub args: Vec<OsString>,
    pub env: Vec<(OsString, OsString)>,
    pub confirm: Confirm,
    pub then: Then,
}

pub enum Then {
    /// One entry was removed; the path is where it was.
    Current(PathBuf),
    /// What the selection was for. `single` is where the only file picked lands in this directory.
    Selection { single: Option<PathBuf> },
    /// Nothing changed in the directory.
    Nothing,
    /// The directory may have changed: it is read again.
    Reread,
    /// A command of `]`; with `xargs` it was run on the selection, which is then done with if it worked.
    Command { xargs: bool },
}

enum Which {
    Nothing,
    Ask,
    Current,
    Selection,
}

enum Edit {
    Going,
    Done,
    Cancelled,
}

/// The script of a job on the selection: the tool is given the files in as many calls as they need, and asks on the tty.
/// The selection file is `$0` of the script.
fn script(tool: &str, here: &str) -> String {
    format!(r#"exec xargs -0 sh -c '{tool} "$0" "$@"{here} < /dev/tty' < "$0""#)
}

fn too_long_or_directory(name: &[u8]) -> bool {
    name.len() >= PATH_MAX || name.last() == Some(&b'/')
}

/// The text of `name` for a line that is edited; what is not text is left out, as the C library does.
fn editable(name: &[u8]) -> Vec<char> {
    std::str::from_utf8(name).map(|s| s.chars().take(LINE_MAX - 1).collect()).unwrap_or_default()
}

impl Line {
    pub fn new(prompt: &'static str, name: &[u8], copy: bool) -> Line {
        let text = editable(name);
        Line { prompt, at: text.len(), text, copy, purpose: Purpose::Rename }
    }

    fn erase_before(&mut self) {
        if self.at > 0 {
            self.text.remove(self.at - 1);
            self.at -= 1;
        }
    }

    fn edit(&mut self, key: Key) -> Edit {
        use Key::*;
        match key {
            Enter | Ctrl('j') => return Edit::Done,
            Escape => {
                self.text.clear();
                return Edit::Cancelled;
            }
            Ctrl('d') => {
                if self.at < self.text.len() {
                    self.at += 1;
                    self.erase_before();
                } else if self.text.is_empty() {
                    return Edit::Cancelled;
                }
            }
            Backspace | Ctrl('h') => self.erase_before(),
            Delete => {
                if self.at < self.text.len() {
                    self.text.remove(self.at);
                }
            }
            Left | Ctrl('b') => self.at = self.at.saturating_sub(1),
            Right | Ctrl('f') => self.at = (self.at + 1).min(self.text.len()),
            Home | Ctrl('a') => self.at = 0,
            End | Ctrl('e') => self.at = self.text.len(),
            Ctrl('w') => {
                let end = self.at;
                while self.at > 0 && self.text[self.at - 1].is_whitespace() {
                    self.at -= 1;
                }
                while self.at > 0 && !self.text[self.at - 1].is_whitespace() {
                    self.at -= 1;
                }
                self.text.drain(self.at..end);
            }
            Ctrl('k') => self.text.truncate(self.at),
            Ctrl('l') => {
                self.text.clear();
                self.at = 0;
            }
            Ctrl('u') => {
                self.text.drain(..self.at);
                self.at = 0;
            }
            Char(c) if self.at < LINE_MAX - 1 => {
                self.text.insert(self.at, c);
                self.at += 1;
            }
            _ => {}
        }
        Edit::Going
    }

    fn bytes(&self) -> Vec<u8> {
        self.text.iter().collect::<String>().into_bytes()
    }

    /// What is shown after the prompt, and the column of the caret in the row of `columns`.
    pub fn shown(&self, columns: usize) -> (String, usize) {
        let x = width::text_width(self.prompt);
        let mut buffer = self.text.clone();
        buffer.extend([' ', ' ']);
        let room = columns.saturating_sub(x);
        if self.at > room {
            let from = self.at + 1 - room;
            (buffer[from..=self.at + 1].iter().collect(), columns.saturating_sub(1))
        } else {
            let before: String = self.text[..self.at].iter().collect();
            (buffer.iter().collect(), x + width::text_width(&before))
        }
    }
}

impl App {
    fn which(&self) -> Which {
        let picked = self.selection.count() > 0 || !self.selection.file_empty();
        match (picked, self.listed > 0) {
            (true, true) if self.prefer_selection && self.selection.count() > 0 => Which::Selection,
            (true, true) => Which::Ask,
            (true, false) => Which::Selection,
            (false, true) => Which::Current,
            (false, false) => Which::Nothing,
        }
    }

    /// The key of an operation.
    pub fn operate(&mut self, op: Op) {
        match op {
            Op::Trash | Op::Remove => match self.which() {
                Which::Nothing => {}
                Which::Ask => self.ask(Ask::Which(op), "'c'urrent/'s'el?".into()),
                Which::Current => self.sure(op, Of::Current),
                Which::Selection => self.selection_op(op),
            },
            Op::Copy | Op::Move => self.selection_op(op),
            Op::Rename => {
                let Some(entry) = self.hovered() else { return };
                let line = Line::new("", entry.name_bytes(), false);
                self.selection.on = false;
                self.ask(Ask::Line(line), String::new());
            }
        }
    }

    pub fn ask(&mut self, ask: Ask, prompt: String) {
        self.message = Some(prompt);
        self.ask = Some(ask);
    }

    fn use_trash(&self, op: Op) -> bool {
        op == Op::Trash && self.trash
    }

    /// Asks before the hovered entry or the selection is removed.
    fn sure(&mut self, op: Op, of: Of) {
        let count = match of {
            Of::Current => 0,
            Of::Selection if self.selection.count() > 0 => self.selection.count(),
            Of::Selection => self.selection.stored().len(),
        };
        self.sure_again(op, of, count, false);
    }

    fn sure_again(&mut self, op: Op, of: Of, count: usize, again: bool) {
        let prompt = if again {
            "Are you sure?".to_string()
        } else {
            let what = if self.use_trash(op) { "trash" } else { "rm -rf" };
            match of {
                Of::Selection => format!("{what} {count} file(s)?"),
                Of::Current => format!("{what} '{}'?", self.hovered().map(|e| view::printable(e.name_bytes())).unwrap_or_default()),
            }
        };
        self.ask(Ask::Sure { op, of, count, again }, prompt);
    }

    /// The operations on the selection: the first checks, and what goes wrong is said on the status line.
    fn selection_op(&mut self, op: Op) {
        self.selection.on = false;
        let single = (matches!(op, Op::Copy | Op::Move) && self.selection.count() == 1)
            .then(|| self.selection.joined(0))
            .and_then(|path| Path::new(OsStr::from_bytes(&path)).file_name().map(|name| self.directory.join(name)));
        if self.selection.file_empty() {
            // the C version asks for a selection to be typed into an editor here
            if self.selection.count() > 0 {
                self.drop_selection();
            }
            self.message = Some("0 selected".into());
            return;
        }
        let Some(file) = self.selection.file().map(Path::to_path_buf) else {
            self.message = Some("open failed".into());
            return;
        };
        if let Err(error) = fs::OpenOptions::new().read(true).write(true).open(&file) {
            self.message = Some(if error.kind() == std::io::ErrorKind::NotFound { "0 selected".into() } else { sys::error_text(&error) });
            return;
        }
        match op {
            Op::Trash | Op::Remove => self.sure(op, Of::Selection),
            _ => {
                let tool = if op == Op::Copy { "cp -iRp --" } else { "mv -i --" };
                self.selection_job(&file, script(tool, " ."), single);
            }
        }
    }

    fn selection_job(&mut self, file: &Path, script: String, single: Option<PathBuf>) {
        self.job = Some(Job { program: "sh".into(), args: vec!["-c".into(), script.into(), file.as_os_str().to_owned()], env: Vec::new(), confirm: Confirm::Failure, then: Then::Selection { single } });
    }

    fn drop_selection(&mut self) {
        if let Err(error) = self.selection.clear() {
            self.report(&error);
        }
    }

    /// A key while something is asked.
    pub fn answer(&mut self, key: Key, rows: isize) {
        let Some(ask) = self.ask.take() else { return };
        self.message = None;
        match ask {
            Ask::Which(op) => match key {
                Key::Char('c') => self.sure(op, Of::Current),
                Key::Char('s') => self.selection_op(op),
                _ => {}
            },
            Ask::Sure { op, of, count, again } => self.sure_answered(op, of, count, again, key),
            Ask::Open(command) => self.open_answered(command, key),
            Ask::Overwrite { to, copy } => {
                if matches!(key, Key::Char('y' | 'Y')) {
                    self.rename_to(&to, copy, rows);
                }
            }
            Ask::Line(mut line) => match line.edit(key) {
                Edit::Going => {
                    self.message = Some(line.prompt.to_string());
                    self.ask = Some(Ask::Line(line));
                }
                Edit::Done => self.line_done(line, rows),
                Edit::Cancelled => {
                    line.text.clear();
                    self.line_done(line, rows);
                }
            },
        }
        if self.ask.is_none() && self.message.as_deref() == Some("") {
            self.message = None;
        }
    }

    fn sure_answered(&mut self, op: Op, of: Of, count: usize, again: bool, key: Key) {
        let trash = self.use_trash(op);
        // 'f' goes on with force, 'i' with the questions of rm
        let answer = match key {
            Key::Escape | Key::Char('n' | 'N') => None,
            Key::Char('y' | 'Y') => Some('f'),
            _ => (!trash).then_some('i'),
        };
        let Some(answer) = answer else {
            // for one entry the question just goes away
            if of == Of::Selection {
                self.message = Some("cancelled".into());
            }
            return;
        };
        if of == Of::Selection && !again && !trash && count > RECONFIRM && answer == 'f' {
            self.sure_again(op, of, count, true);
            return;
        }
        match of {
            Of::Current => self.remove_current(op, answer),
            Of::Selection => self.remove_selection(op, answer),
        }
    }

    fn remove_current(&mut self, op: Op, answer: char) {
        let Some(entry) = self.hovered() else { return };
        let path = self.path_of(entry);
        if self.use_trash(op) {
            let failed = trash::trash(&path).err();
            self.removed_current(&path, failed);
        } else {
            let args = vec![format!("-vr{answer}").into(), "--".into(), path.clone().into_os_string()];
            self.job = Some(Job { program: "rm".into(), args, env: Vec::new(), confirm: Confirm::Failure, then: Then::Current(path) });
        }
    }

    /// The hovered entry was meant to go; where it was, it is gone or it is not.
    fn removed_current(&mut self, path: &Path, failed: Option<String>) {
        if fs::metadata(path).is_ok() {
            // the entry is still there: what the trash said is left on the status line
            self.message = failed;
            return;
        }
        let bytes = path.as_os_str().as_bytes().to_vec();
        let is_directory = self.hovered().is_some_and(|e| e.enterable);
        let done = if is_directory && self.selection.holds_inside(&bytes) {
            self.selection.clear()
        } else {
            self.selection.remove(&bytes)
        };
        if let Err(error) = done {
            self.report(&error);
        }
        // the cursor goes to the next entry, or to the one before the last
        let next = match self.cursor.at {
            0 => Vec::new(),
            at => self.list()[if at + 1 < self.listed { at + 1 } else { at - 1 }].name_bytes().to_vec(),
        };
        self.reread(&next);
    }

    fn remove_selection(&mut self, op: Op, answer: char) {
        if self.use_trash(op) {
            match self.trash_selection() {
                Err(message) => self.message = Some(message),
                Ok(()) => {
                    self.drop_selection();
                    self.after_selection(None);
                }
            }
            return;
        }
        let Some(file) = self.selection.file().map(Path::to_path_buf) else {
            self.message = Some("failed!".into());
            return;
        };
        self.selection_job(&file, script(&format!("rm -{answer}vr --"), ""), None);
    }

    fn trash_selection(&mut self) -> Result<(), String> {
        let paths = self.selection.stored();
        if paths.is_empty() {
            return Err("trash: cannot read the selection".into());
        }
        let (mut failed, mut first) = (0, String::new());
        for path in paths {
            if let Err(message) = trash::trash(Path::new(OsStr::from_bytes(&path))) {
                if failed == 0 {
                    first = message;
                }
                failed += 1;
            }
        }
        match failed {
            0 => Ok(()),
            1 => Err(first),
            _ if first.len() + 24 >= TRASH_MESSAGE => Err(first),
            _ => Err(format!("{first} (and others failed)")),
        }
    }

    /// The command of a job has ended.
    pub fn finished(&mut self, then: Then, succeeded: bool) {
        match then {
            Then::Current(path) => self.removed_current(&path, None),
            Then::Nothing => {}
            Then::Reread => self.reread_here(),
            Then::Command { xargs } => {
                let mut marks = self.stale.take().unwrap_or_default();
                if xargs && succeeded {
                    marks.extend(self.selection.stored());
                    self.drop_selection();
                }
                self.stale = Some(marks);
                self.command_line(true);
            }
            Then::Selection { single } => {
                if !succeeded {
                    self.message = Some("failed!".into());
                    return;
                }
                self.drop_selection();
                self.after_selection(single);
            }
        }
    }

    fn line_done(&mut self, line: Line, rows: isize) {
        match line.purpose {
            Purpose::Rename => self.named(line, rows),
            Purpose::Command { ran } => self.command_typed(line.bytes(), ran),
            Purpose::OpenWith => self.open_with_typed(line.bytes()),
        }
    }

    /// The directory is read again, whole, with the cursor where it was; the filter is not applied to it (what was typed
    /// stays marked in the names).
    pub fn reread_here(&mut self) {
        self.described = None;
        let rows = self.listed_rows(self.screen_rows);
        let hover = self.hovered().map(|e| e.name_bytes().to_vec()).unwrap_or_default();
        self.load(&hover, rows);
    }

    /// The directory is read again with the cursor on the file that came, or where it was.
    fn after_selection(&mut self, single: Option<PathBuf>) {
        self.filter.clear();
        let there = single.filter(|path| fs::metadata(path).is_ok()).and_then(|path| path.file_name().map(|n| n.as_bytes().to_vec()));
        let hover = there.or_else(|| self.hovered().map(|e| e.name_bytes().to_vec())).unwrap_or_default();
        self.reread(&hover);
    }

    /// A line of rename is done: what was typed.
    fn named(&mut self, line: Line, rows: isize) {
        let Some(entry) = self.hovered() else { return };
        let name = entry.name_bytes().to_vec();
        let typed = line.bytes();
        self.message = Some(String::new());
        if line.copy {
            if typed.is_empty() || too_long_or_directory(&typed) || typed == name {
                self.message = None;
                return;
            }
        } else {
            if typed.is_empty() || too_long_or_directory(&typed) {
                return;
            }
            if typed == name {
                let again = Line::new("copy [path/]name: ", &name, true);
                self.ask(Ask::Line(again), "copy [path/]name: ".into());
                return;
            }
        }
        let Some(to) = self.resolve(&typed) else {
            self.message = Some("File name too long".into());
            return;
        };
        if fs::symlink_metadata(&to).is_ok() {
            self.ask(Ask::Overwrite { to, copy: line.copy }, "overwrite?".into());
            return;
        }
        self.rename_to(&to, line.copy, rows);
    }

    /// Where a name typed goes: `~/` is home, the rest is from this directory, `.` and `..` are resolved.
    fn resolve(&self, typed: &[u8]) -> Option<PathBuf> {
        let (base, rest) = match (typed.strip_prefix(b"~/"), &self.home) {
            (Some(rest), Some(home)) => (home.clone(), rest),
            _ => (self.directory.clone(), typed),
        };
        let joined = if rest.starts_with(b"/") { PathBuf::from(OsStr::from_bytes(rest)) } else { base.join(OsStr::from_bytes(rest)) };
        let mut out = PathBuf::from("/");
        for part in joined.components() {
            match part {
                std::path::Component::ParentDir => {
                    out.pop();
                }
                std::path::Component::Normal(name) => out.push(name),
                _ => {}
            }
        }
        (out.as_os_str().len() < PATH_MAX).then_some(out)
    }

    fn rename_to(&mut self, to: &Path, copy: bool, _rows: isize) {
        let Some(entry) = self.hovered() else { return };
        let name = OsString::from_vec(entry.name_bytes().to_vec());
        if copy {
            // what the copy says is not shown, and what it does is what the list shows afterwards
            let _ = Command::new("cp").arg("-rp").arg("--").arg(&name).arg(to).current_dir(&self.directory).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status();
        } else if let Err(error) = fs::rename(self.directory.join(&name), to) {
            self.report(&error);
            return;
        }
        // when the new name is in this directory the cursor goes to it (or to the directory it is in)
        let (inside, here) = (to.as_os_str().as_bytes(), self.directory.as_os_str().as_bytes());
        let hover = match inside.strip_prefix(here) {
            Some(rest) if !rest.is_empty() => {
                let rest = if here == b"/" { rest } else { rest.get(1..).unwrap_or_default() };
                rest.split(|&b| b == b'/').next().unwrap_or_default().to_vec()
            }
            _ => name.into_vec(),
        };
        self.filter.clear();
        self.reread(&hover);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn typed(line: &mut Line, keys: &[Key]) {
        for key in keys {
            line.edit(*key);
        }
    }

    #[test]
    fn the_line_is_edited_like_the_c_one() {
        let mut line = Line::new("", b"top1", false);
        typed(&mut line, &[Key::Left, Key::Backspace, Key::Char('X')]);
        assert_eq!(line.bytes(), b"toX1");
        typed(&mut line, &[Key::Home, Key::Delete, Key::Ctrl('e'), Key::Ctrl('w')]);
        assert_eq!(line.bytes(), b"");
        typed(&mut line, &[Key::Char('a'), Key::Char(' '), Key::Char('b'), Key::Ctrl('a'), Key::Ctrl('k')]);
        assert_eq!(line.bytes(), b"");
        let mut line = Line::new("", b"abc", false);
        typed(&mut line, &[Key::Left, Key::Ctrl('u')]);
        assert_eq!(line.bytes(), b"c");
        // ^D deletes under the caret, and on an empty line it ends the line
        let mut line = Line::new("", b"abc", false);
        typed(&mut line, &[Key::Home, Key::Ctrl('d')]);
        assert_eq!(line.bytes(), b"bc");
        assert!(matches!(Line::new("", b"", false).edit(Key::Ctrl('d')), Edit::Cancelled));
        assert!(matches!(Line::new("", b"a", false).edit(Key::Enter), Edit::Done));
    }

    #[test]
    fn a_long_line_scrolls_and_the_caret_stays_in_the_row() {
        let mut line = Line::new("", b"", false);
        for _ in 0..40 {
            line.edit(Key::Char('x'));
        }
        let (shown, column) = line.shown(30);
        assert_eq!(column, 29);
        assert_eq!(shown.chars().count(), 31);
        line.edit(Key::Home);
        let (shown, column) = line.shown(30);
        assert_eq!((column, shown.chars().count()), (0, 42));
    }

    #[test]
    fn names_that_cannot_be_renamed_to() {
        assert!(too_long_or_directory(b"dir/"));
        assert!(too_long_or_directory(&[b'a'; PATH_MAX]));
        assert!(!too_long_or_directory(b"a/b"));
    }
}
