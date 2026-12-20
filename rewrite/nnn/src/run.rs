//! Programs started from the list: the editor (`e`), a shell (`!`), commands (`]`) and "open with" (`o`). They all run on
//! the terminal as a `Job` (the main loop gives it up and takes it back), except an application with a window, which is
//! started on its own.

use std::ffi::{OsStr, OsString};
use std::io;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::App;
use crate::ops::{Ask, Confirm, Job, Line, Purpose, Then};

const PROMPT: &str = ">>> ";

/// The words of a command, split at blanks and nothing else (no quotes), as the C version does; a blank right after a
/// blank is the first character of the next word, and a blank at the very end begins no word.
pub fn words(command: &[u8]) -> Vec<OsString> {
    let mut out = Vec::new();
    let (mut start, mut at) = (0, 0);
    while at < command.len() {
        if matches!(command[at], b' ' | b'\t') {
            out.push(OsString::from_vec(command[start..at].to_vec()));
            at += 1;
            if at == command.len() {
                return out;
            }
            start = at;
        }
        at += 1;
    }
    out.push(OsString::from_vec(command[start..].to_vec()));
    out
}

/// A variable that is set and not empty.
fn variable(name: &str) -> Option<OsString> {
    std::env::var_os(name).filter(|v| !v.is_empty())
}

/// What the program for the shell is, with the words it was given as.
fn shell() -> Vec<OsString> {
    words(variable("SHELL").unwrap_or_else(|| "sh".into()).as_bytes())
}

/// `%j` and `%J` of a command: how it is run on the selection.
#[derive(Debug, PartialEq, Eq)]
enum Each {
    No,
    /// once for every file: `xargs -0 -I{}`
    One(Vec<u8>),
    /// once with all the files: `xargs -0`
    All(Vec<u8>),
    /// both of them are not understood
    Both,
}

fn count(text: &[u8], pattern: &[u8; 2]) -> usize {
    text.windows(2).filter(|w| *w == pattern).count()
}

fn each(command: &[u8]) -> Each {
    let (ones, alls) = (count(command, b"%j"), count(command, b"%J"));
    match (ones, alls) {
        (0, 0) => Each::No,
        (_, 1..) if ones > 0 => Each::Both,
        (1.., 0) => {
            let mut text = Vec::with_capacity(command.len());
            let mut at = 0;
            while at < command.len() {
                if command[at..].starts_with(b"%j") {
                    text.extend_from_slice(b"{}");
                    at += 2;
                } else {
                    text.push(command[at]);
                    at += 1;
                }
            }
            Each::One(text)
        }
        _ => Each::All(command.strip_suffix(b"%J").unwrap_or(command).to_vec()),
    }
}

impl App {
    /// What the programs started from here are told: the hovered file and where it is, as the C version sets them.
    fn exports(&self) -> Vec<(OsString, OsString)> {
        let mut env = Vec::new();
        if let Some(entry) = self.hovered() {
            env.push(("nnn".into(), OsStr::from_bytes(entry.name_bytes()).to_owned()));
            env.push(("d1".into(), self.directory.clone().into_os_string()));
            env.push(("f1".into(), self.path_of(entry).into_os_string()));
        } else {
            env.push(("d1".into(), self.directory.clone().into_os_string()));
        }
        env.push(("NNN_INCLUDE_HIDDEN".into(), (self.shown.hidden as u8).to_string().into()));
        env.push(("NNN_PREFER_SELECTION".into(), (self.prefer_selection as u8).to_string().into()));
        env.push(("PWD".into(), self.directory.clone().into_os_string()));
        env
    }

    fn run(&mut self, command: Vec<OsString>, env: Vec<(OsString, OsString)>, confirm: Confirm, then: Then) {
        let mut command = command.into_iter();
        if let Some(program) = command.next() {
            self.job = Some(Job { program, args: command.collect(), env, confirm, then });
        }
    }

    /// `e`: the hovered file in the editor.
    pub fn edit(&mut self) {
        let Some(entry) = self.hovered() else { return };
        let path = self.path_of(entry);
        let editor = variable("VISUAL").or_else(|| variable("EDITOR")).unwrap_or_else(|| "vi".into());
        let mut command = words(editor.as_bytes());
        command.push(path.into_os_string());
        self.run(command, Vec::new(), Confirm::Never, Then::Nothing);
    }

    /// `!`: a shell, one level deeper than this one.
    pub fn shell(&mut self) {
        let level: u32 = std::env::var("NNNLVL").ok().and_then(|l| l.trim().parse().ok()).unwrap_or(0);
        let mut env = self.exports();
        env.push(("NNNLVL".into(), (level + 1).to_string().into()));
        self.run(shell(), env, Confirm::Never, Then::Reread);
    }

    /// `]`: commands one after the other, until an empty line.
    pub fn commands(&mut self) {
        self.command_line(false);
    }

    pub fn command_line(&mut self, ran: bool) {
        let mut line = Line::new(PROMPT, b"", false);
        line.purpose = Purpose::Command { ran };
        self.ask(Ask::Line(line), PROMPT.into());
    }

    /// A line of the commands is done; `ran` is whether one was run before it.
    pub fn command_typed(&mut self, typed: Vec<u8>, ran: bool) {
        if typed.is_empty() {
            self.stale = None;
            if ran {
                self.reread_here();
            } else {
                self.blank = true;
            }
            return;
        }
        let selection = self.selection.file().map_or_else(|| PathBuf::from("/dev/null"), Path::to_path_buf);
        let (text, xargs) = match each(&typed) {
            Each::No => (typed, false),
            Each::Both => {
                self.stale = None;
                self.reread_here();
                return;
            }
            Each::One(text) => ([b"xargs -0 -I{} ".as_slice(), &text, b" < ", &crate::quoted(&selection)].concat(), true),
            Each::All(text) => ([b"xargs -0 ".as_slice(), &text, b" < ", &crate::quoted(&selection)].concat(), true),
        };
        let mut command = shell();
        command.push("-c".into());
        command.push(OsString::from_vec(text));
        let env = self.exports();
        self.run(command, env, Confirm::Always, Then::Command { xargs });
    }

    /// `o`: what to open the hovered file with.
    pub fn open_with(&mut self) {
        if self.hovered().is_none() {
            return;
        }
        let mut line = Line::new("open with: ", b"", false);
        line.purpose = Purpose::OpenWith;
        self.ask(Ask::Line(line), "open with: ".into());
    }

    pub fn open_with_typed(&mut self, typed: Vec<u8>) {
        if typed.is_empty() || typed.len() >= crate::ops::PATH_MAX || typed.last() == Some(&b'/') {
            return;
        }
        self.ask(Ask::Open(typed), "['g'ui]/'c'li?".into());
    }

    /// The answer to `['g'ui]/'c'li?`.
    pub fn open_answered(&mut self, command: Vec<u8>, key: crate::keys::Key) {
        let Some(entry) = self.hovered() else { return };
        let mut command = words(&command);
        command.push(self.path_of(entry).into_os_string());
        match key {
            crate::keys::Key::Char('c') => self.run(command, Vec::new(), Confirm::Never, Then::Nothing),
            crate::keys::Key::Char('g') | crate::keys::Key::Enter => {
                let _ = detach(command);
            }
            _ => {}
        }
    }
}

/// A program of its own, with no terminal: it is not waited for, and what it says is not shown.
pub fn detach(command: Vec<OsString>) -> io::Result<()> {
    let mut command = command.into_iter();
    let Some(program) = command.next() else { return Ok(()) };
    let mut child = Command::new(program).args(command).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).process_group(0).spawn()?;
    std::thread::spawn(move || child.wait());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn w(text: &str) -> Vec<String> {
        words(text.as_bytes()).into_iter().map(|w| w.to_string_lossy().into_owned()).collect()
    }

    #[test]
    fn words_split_at_blanks_like_the_c_version() {
        assert_eq!(w("vi"), ["vi"]);
        assert_eq!(w("emacs -nw"), ["emacs", "-nw"]);
        assert_eq!(w("a  b"), ["a", " b"]);
        assert_eq!(w("a "), ["a"]);
        assert_eq!(w("a\tb c"), ["a", "b", "c"]);
        assert_eq!(w("'a b'"), ["'a", "b'"]);
    }

    #[test]
    fn the_selection_is_given_to_a_command_as_it_asks() {
        assert_eq!(each(b"echo"), Each::No);
        assert_eq!(each(b"cp %j /x"), Each::One(b"cp {} /x".to_vec()));
        assert_eq!(each(b"ls %J"), Each::All(b"ls ".to_vec()));
        assert_eq!(each(b"ls %J -l"), Each::All(b"ls %J -l".to_vec()));
        assert_eq!(each(b"ls %j %J"), Each::Both);
    }
}
