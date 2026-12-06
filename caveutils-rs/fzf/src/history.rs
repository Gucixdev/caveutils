//! `--history`: the queries of earlier runs, kept one to a line in a file.

use std::fs;
use std::io::ErrorKind;
use std::os::unix::fs::OpenOptionsExt;

pub struct History {
    path: String,
    /// The entries, then one more, which is the query being typed.
    lines: Vec<String>,
    /// Entries edited while walking through the history; they are not written.
    modified: std::collections::HashMap<usize, String>,
    max: usize,
    cursor: usize,
}

impl History {
    /// Reads the file, which is made when it is not there yet.
    pub fn open(path: &str, max: usize) -> Result<History, String> {
        let failed = |e: std::io::Error| {
            if e.kind() == ErrorKind::PermissionDenied { format!("permission denied: {path}") } else { format!("invalid history file: {e}") }
        };
        let data = match fs::read(path) {
            Ok(data) => data,
            Err(e) if e.kind() == ErrorKind::NotFound => {
                write(path, "").map_err(failed)?;
                Vec::new()
            }
            Err(e) => return Err(failed(e)),
        };
        let text = String::from_utf8_lossy(&data);
        let mut lines: Vec<String> = text.trim_matches('\n').split('\n').map(String::from).collect();
        if lines.last().is_some_and(|l| !l.is_empty()) {
            lines.push(String::new());
        }
        let cursor = lines.len() - 1;
        Ok(History { path: path.into(), lines, modified: Default::default(), max, cursor })
    }

    /// Adds a query to the end and writes the file; an empty query is not kept.
    pub fn append(&mut self, line: &str) -> std::io::Result<()> {
        if line.is_empty() {
            return Ok(());
        }
        self.lines.pop();
        self.lines.push(line.into());
        if self.lines.len() > self.max {
            self.lines.drain(..self.lines.len() - self.max);
        }
        self.lines.push(String::new());
        write(&self.path, &self.lines.join("\n"))
    }

    /// Remembers what the query is now, so that coming back to this entry brings it back.
    pub fn override_current(&mut self, text: &str) {
        let last = self.lines.len() - 1;
        if self.cursor == last {
            self.lines[last] = text.into();
        } else if self.cursor < last {
            self.modified.insert(self.cursor, text.into());
        }
    }

    fn current(&self) -> String {
        self.modified.get(&self.cursor).unwrap_or(&self.lines[self.cursor]).clone()
    }

    pub fn previous(&mut self) -> String {
        self.cursor = self.cursor.saturating_sub(1);
        self.current()
    }

    pub fn next(&mut self) -> String {
        if self.cursor + 1 < self.lines.len() {
            self.cursor += 1;
        }
        self.current()
    }
}

fn write(path: &str, text: &str) -> std::io::Result<()> {
    use std::io::Write;
    let mut file = fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(path)?;
    file.write_all(text.as_bytes())
}
