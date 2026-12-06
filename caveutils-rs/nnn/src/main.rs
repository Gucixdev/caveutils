//! The nnn fork of caveutils in Rust, ported from `../../nnn`. So far: the list with its columns and moving around.

mod cursor;
mod entry;
mod format;
mod grid;
mod keys;
mod lines;
mod sys;
#[allow(dead_code)]
#[path = "../../fzf/src/term.rs"]
mod term;
#[allow(dead_code)]
#[path = "../../fzf/src/width.rs"]
mod width;
mod view;

use std::ffi::{OsStr, OsString};
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::process::CommandExt;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::time::Duration;

use cursor::Cursor;
use entry::{Entry, Shown};
use grid::Grid;
use keys::Key;
use lines::Counter;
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
  -u  accepted for the C version's sake; nothing can be selected yet
  -V  version
This is a port in progress: the list and moving around. NNN_OPENER, NNN_TMPFILE, NNN_COLORS, NNN_FCOLORS, NNN_BAR and
NNN_CAPTION are read as by the C version.";

/// Keys of the C version that do nothing here yet.
const NOT_YET: &str = "/?!*+:;=>]0'123456789 ABEJPRSTXabcefmoprstuvwxz";
const NOT_YET_CTRL: &str = "fnopqrtvwxj";

pub struct App {
    directory: PathBuf,
    first_directory: PathBuf,
    last_directory: Option<PathBuf>,
    home: Option<PathBuf>,
    entries: Vec<Entry>,
    cursor: Cursor,
    shown: Shown,
    detail: bool,
    caption: bool,
    file_info: bool,
    around: bool,
    /// Said on the status line until the next key.
    message: Option<String>,
    counter: Counter,
    colours: Colours,
    /// The items of the corner, `NNN_BAR`.
    corner: String,
    /// The last answer of `file` and what it was about.
    described: Option<(PathBuf, i64, u64, String)>,
}

enum Quit {
    /// Leaves the directory for the shell to go to, if it asked.
    Leaving,
    /// The same even when it did not ask.
    ToDirectory,
    Staying,
    Failing,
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
        self.entries = match entry::read(&self.directory, self.shown) {
            Ok(entries) => entries,
            Err(error) => {
                self.report(&error);
                Vec::new()
            }
        };
        if !self.entries.is_empty() {
            let at = if hover.is_empty() { 0 } else { entry::find(&self.entries, hover) };
            self.cursor.go(at as isize, self.entries.len(), rows, false);
        }
    }

    fn change_directory(&mut self, to: PathBuf, hover: &[u8], rows: isize) {
        if let Err(error) = std::env::set_current_dir(&to) {
            self.report(&error);
            return;
        }
        self.last_directory = Some(std::mem::replace(&mut self.directory, to));
        self.counter.left_directory();
        self.load(hover, rows);
    }

    fn reload(&mut self, rows: isize) {
        let hover = self.hovered().map(|e| e.name_bytes().to_vec()).unwrap_or_default();
        self.load(&hover, rows);
    }

    fn hovered(&self) -> Option<&Entry> {
        self.entries.get(self.cursor.at)
    }

    fn back(&mut self, rows: isize) {
        let Some(above) = self.directory.parent().map(Path::to_path_buf) else { return };
        let left = self.directory.file_name().map(|n| n.as_bytes().to_vec()).unwrap_or_default();
        self.change_directory(above, &left, rows);
    }

    /// Into a directory; a file goes to the opener.
    fn open(&mut self, rows: isize) {
        let Some(entry) = self.hovered() else { return };
        let path = self.directory.join(OsStr::from_bytes(entry.name_bytes()));
        if entry.enterable {
            self.change_directory(path, b"", rows);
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

    fn press(&mut self, key: Key, screen: usize) -> Option<Quit> {
        use Key::*;
        self.message = None;
        let rows = self.listed_rows(screen);
        let n = self.entries.len();
        match key {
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
                self.reload(rows);
            }
            Char('l') => {
                self.shown.links = !self.shown.links;
                self.reload(rows);
            }
            Char('d') => self.detail = !self.detail,
            Char('C') => {
                self.caption = !self.caption;
                let rows = self.listed_rows(screen);
                self.cursor.go(self.cursor.at as isize, n, rows, true);
            }
            Ctrl('l') => {
                self.described = None;
                self.reload(rows);
            }
            Char('q') | Ctrl('q') => return Some(Quit::Leaving),
            Ctrl('g') => return Some(Quit::ToDirectory),
            Alt('q') => return Some(Quit::Staying),
            Char('Q') => return Some(Quit::Failing),
            Char(c) if NOT_YET.contains(c) => self.message = Some(format!("'{c}' is not in the Rust version yet")),
            Ctrl(c) if NOT_YET_CTRL.contains(c) => self.message = Some(format!("ctrl-{c} is not in the Rust version yet")),
            _ => {}
        }
        None
    }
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

/// Writes `cd 'directory'` for the shell that ran this to read.
fn leave_directory(directory: &Path, file: Option<OsString>, home: Option<&Path>) -> io::Result<()> {
    let file = match file {
        Some(file) => match (file.as_bytes().strip_prefix(b"~/"), home) {
            (Some(rest), Some(home)) => home.join(OsStr::from_bytes(rest)),
            _ => file.into(),
        },
        None => {
            let config = std::env::var_os("XDG_CONFIG_HOME").filter(|c| !c.is_empty()).map(PathBuf::from);
            let config = config.or_else(|| home.map(|h| h.join(".config"))).ok_or_else(|| io::Error::other("HOME is not set"))?;
            fs::create_dir_all(config.join("nnn"))?;
            config.join("nnn/.lastd")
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
    path: Option<PathBuf>,
}

fn options(arguments: impl Iterator<Item = OsString>) -> Result<Option<Options>, String> {
    let mut options = Options { shown: Shown { hidden: false, links: true }, file_info: false, around: true, path: None };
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
                    // the details are on anyway; nothing can be selected yet
                    b'd' | b'u' => {}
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

fn run() -> Result<ExitCode, String> {
    let Some(options) = options(std::env::args_os().skip(1))? else { return Ok(ExitCode::SUCCESS) };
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

    let (mut tty, waker) = term::Tty::open().map_err(|e| format!("cannot open the terminal: {}", sys::error_text(&e)))?;
    let mut app = App {
        first_directory,
        directory,
        last_directory: None,
        home: std::env::var_os("HOME").filter(|h| !h.is_empty()).map(PathBuf::from),
        entries: Vec::new(),
        cursor: Cursor::default(),
        shown,
        detail: true,
        caption: text("NNN_CAPTION").as_deref() != Some("0"),
        file_info: options.file_info,
        around: options.around,
        message: None,
        counter: Counter::new(move || waker.wake()),
        colours: Colours::new(text("NNN_COLORS").as_deref(), text("NNN_FCOLORS").as_deref()),
        corner: text("NNN_BAR").unwrap_or_else(|| "time date disc cloc".into()),
        described: None,
    };

    let lost = |e: io::Error| format!("the terminal: {}", sys::error_text(&e));
    tty.raw().map_err(lost)?;
    tty.switch(ENTER_SCREEN, LEAVE_SCREEN).map_err(lost)?;
    let (mut rows, mut columns) = tty.size();
    app.load(&hover, app.listed_rows(rows));

    let mut on_screen: Option<Grid> = None;
    let mut input = Vec::new();
    let quit = 'run: loop {
        app.counter.take();
        let mut grid = Grid::new(rows, columns);
        view::draw(&mut grid, &mut app);
        let changes = grid.changes(on_screen.as_ref());
        if !changes.is_empty() {
            tty.send(changes.as_bytes()).map_err(lost)?;
        }
        on_screen = Some(grid);

        let unfinished = !input.is_empty();
        let before = input.len();
        tty.wait(unfinished.then_some(SEQUENCE), &mut input).map_err(lost)?;
        if term::stopped() {
            break None;
        }
        if term::resized() {
            (rows, columns) = tty.size();
            on_screen = None;
        }
        let all = unfinished && input.len() == before;
        while let Some((key, taken)) = keys::next(&input, all) {
            input.drain(..taken);
            if let Some(quit) = app.press(key, rows) {
                break 'run Some(quit);
            }
        }
    };
    tty.restore();

    let file = std::env::var_os("NNN_TMPFILE").filter(|f| !f.is_empty());
    let write = match quit {
        Some(Quit::ToDirectory) => true,
        Some(Quit::Leaving | Quit::Failing) => file.is_some(),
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
