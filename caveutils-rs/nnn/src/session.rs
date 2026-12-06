//! Sessions: where the list was and how it was set, kept under a name in `CONFIG/nnn/sessions` and brought back later.
//! One directory, one filter and the settings of the list; the C version keeps its contexts too and writes its structs
//! as they are in memory, which is a file only that build can read. This one is a text with NUL between the fields.

use std::ffi::OsString;
use std::fs;
use std::io;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};

use crate::filter::{Filter, Mode};
use crate::{App, entry};

const MAGIC: &[u8] = b"nnn-rs-session";
const VERSION: &[u8] = b"1";
/// The session that is saved when another is loaded, and the one that `r` brings back.
pub const LAST: &str = "@";

/// What is kept of a screen.
#[derive(Debug, PartialEq, Eq)]
pub struct Saved {
    pub directory: PathBuf,
    pub last: Option<PathBuf>,
    pub name: Vec<u8>,
    pub filter: Filter,
    pub hidden: bool,
    pub links: bool,
    pub detail: bool,
}

impl PartialEq for Filter {
    fn eq(&self, other: &Filter) -> bool {
        self.mode == other.mode && self.exact_case == other.exact_case && self.text == other.text
    }
}
impl Eq for Filter {}
impl std::fmt::Debug for Filter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Filter({:?})", self.text)
    }
}

/// A name is one file of the sessions directory.
pub fn valid(name: &str) -> bool {
    !name.is_empty() && name != "." && name != ".." && !name.contains('/') && !name.contains('\0') && name.len() < 256
}

fn mode_letter(mode: Mode) -> u8 {
    match mode {
        Mode::Text => b't',
        Mode::Fuzzy => b'f',
        Mode::Regex => b'r',
    }
}

fn letter_mode(letter: u8) -> Option<Mode> {
    match letter {
        b't' => Some(Mode::Text),
        b'f' => Some(Mode::Fuzzy),
        b'r' => Some(Mode::Regex),
        _ => None,
    }
}

pub fn encode(saved: &Saved) -> Vec<u8> {
    let mut out = Vec::new();
    let mut field = |bytes: &[u8]| {
        out.extend_from_slice(bytes);
        out.push(0);
    };
    field(MAGIC);
    field(VERSION);
    field(saved.directory.as_os_str().as_bytes());
    field(saved.last.as_ref().map_or(&[][..], |p| p.as_os_str().as_bytes()));
    field(&saved.name);
    field(&[mode_letter(saved.filter.mode), if saved.filter.exact_case { b'c' } else { b'i' }]);
    field(saved.filter.text.as_bytes());
    let flags: Vec<u8> = [(saved.hidden, b'h'), (saved.links, b'l'), (saved.detail, b'd')].iter().filter(|(on, _)| *on).map(|&(_, c)| c).collect();
    field(&flags);
    out
}

pub fn decode(bytes: &[u8]) -> Option<Saved> {
    let mut fields = bytes.strip_suffix(&[0])?.split(|&b| b == 0);
    if fields.next()? != MAGIC || fields.next()? != VERSION {
        return None;
    }
    let directory = PathBuf::from(OsString::from_vec(fields.next()?.to_vec()));
    let last = Some(fields.next()?).filter(|l| !l.is_empty()).map(|l| PathBuf::from(OsString::from_vec(l.to_vec())));
    let name = fields.next()?.to_vec();
    let mode = fields.next()?;
    let text = String::from_utf8(fields.next()?.to_vec()).ok()?;
    let flags = fields.next()?;
    if fields.next().is_some() || !directory.is_absolute() || mode.len() != 2 {
        return None;
    }
    let mut filter = Filter::default();
    (filter.mode, filter.exact_case, filter.text) = (letter_mode(mode[0])?, mode[1] == b'c', text);
    Some(Saved { directory, last, name, filter, hidden: flags.contains(&b'h'), links: flags.contains(&b'l'), detail: flags.contains(&b'd') })
}

pub fn save(sessions: &Path, name: &str, saved: &Saved) -> io::Result<()> {
    if !valid(name) {
        return Err(io::Error::from(io::ErrorKind::InvalidInput));
    }
    fs::create_dir_all(sessions)?;
    // written beside and moved in, so that a session is never half a file
    let part = sessions.join(format!(".{name}.part"));
    fs::write(&part, encode(saved))?;
    fs::rename(&part, sessions.join(name)).inspect_err(|_| {
        let _ = fs::remove_file(&part);
    })
}

pub fn load(sessions: &Path, name: &str) -> Option<Saved> {
    if !valid(name) {
        return None;
    }
    decode(&fs::read(sessions.join(name)).ok()?)
}

impl App {
    fn snapshot(&self) -> Saved {
        Saved {
            directory: self.directory.clone(),
            last: self.last_directory.clone(),
            name: self.hovered().map(|e| e.name_bytes().to_vec()).unwrap_or_default(),
            filter: self.filter.clone(),
            hidden: self.shown.hidden,
            links: self.shown.links,
            detail: self.detail,
        }
    }

    /// Saves the screen under a name; what goes wrong is said on the status line.
    pub fn save_session(&mut self, name: &str) {
        let Some(sessions) = self.sessions.clone() else {
            self.message = Some("open failed".into());
            return;
        };
        if let Err(error) = save(&sessions, name, &self.snapshot()) {
            self.message = Some(if error.kind() == io::ErrorKind::InvalidInput { "failed!".into() } else { "open failed".into() });
        }
    }

    /// The screen of a session comes back; `restore` is the one saved as `@`, which is then used up.
    /// `dynamic` is a session loaded while working: the screen is kept as `@` first, and the filter is only marked on the
    /// names, not applied (as in the C version; when it begins with a session it is applied). Returns whether it did.
    pub fn load_session(&mut self, name: &str, restore: bool, dynamic: bool, rows: isize) -> bool {
        let Some(sessions) = self.sessions.clone() else { return false };
        let name = if restore { LAST } else { name };
        if !valid(name) {
            return false;
        }
        // what is on the screen is kept as `@`, unless that is what is asked for
        if dynamic && !restore && name != LAST {
            self.save_session(LAST);
            self.message = None;
        }
        let Some(saved) = load(&sessions, name) else { return false };
        self.directory = saved.directory;
        self.last_directory = saved.last;
        self.counter.left_directory();
        self.filter = saved.filter;
        self.shown = entry::Shown { hidden: saved.hidden, links: saved.links };
        self.detail = saved.detail;
        self.described = None;
        self.load(&saved.name, rows);
        if !dynamic && !self.filter.text.is_empty() && self.narrow().is_some() && !saved.name.is_empty() && self.listed > 0 {
            let at = entry::find(&self.entries[..self.listed], &saved.name);
            self.cursor.go(at as isize, self.listed, rows, false);
        }
        self.session = Some(name.to_string());
        if restore {
            let _ = fs::remove_file(sessions.join(name));
        }
        true
    }

    /// With `-S` the screen is kept as it is on leaving.
    pub fn keep_session(&mut self) {
        if let (true, Some(name)) = (self.persistent, self.session.clone()) {
            self.save_session(&name);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Saved {
        let mut filter = Filter::default();
        (filter.mode, filter.exact_case, filter.text) = (Mode::Fuzzy, true, "ab c".into());
        Saved { directory: "/a b/c".into(), last: Some("/".into()), name: b"it's\n".to_vec(), filter, hidden: true, links: false, detail: true }
    }

    #[test]
    fn a_session_comes_back_as_it_was() {
        let saved = sample();
        assert_eq!(decode(&encode(&saved)), Some(saved));
        let plain = Saved { last: None, name: Vec::new(), filter: Filter::default(), hidden: false, links: true, detail: false, ..sample() };
        assert_eq!(decode(&encode(&plain)), Some(plain));
    }

    #[test]
    fn what_is_not_a_session_is_refused() {
        let good = encode(&sample());
        assert!(decode(b"").is_none() && decode(b"x\0").is_none());
        assert!(decode(&good[..good.len() - 3]).is_none());
        let mut more = good.clone();
        more.extend_from_slice(b"extra\0");
        assert!(decode(&more).is_none());
        let relative = encode(&Saved { directory: "a".into(), ..sample() });
        assert!(decode(&relative).is_none());
    }

    #[test]
    fn names_stay_in_the_directory() {
        assert!(valid("work") && valid("@") && valid(".x"));
        assert!(!valid("") && !valid("..") && !valid("a/b") && !valid("/etc/passwd"));
    }

    #[test]
    fn saving_and_loading_use_the_directory() {
        let dir = std::env::temp_dir().join(format!("nnn-session-test-{}", std::process::id()));
        let sessions = dir.join("sessions");
        save(&sessions, "one", &sample()).expect("save");
        assert_eq!(load(&sessions, "one"), Some(sample()));
        assert!(load(&sessions, "two").is_none());
        assert!(save(&sessions, "a/b", &sample()).is_err());
        assert!(!sessions.join(".one.part").exists());
        let _ = fs::remove_dir_all(&dir);
    }
}
