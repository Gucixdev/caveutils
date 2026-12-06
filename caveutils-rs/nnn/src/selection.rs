//! The files picked out: their paths in the order they were picked, kept in the selection file as the C version writes
//! it (`NNN_SEL` or `.selection` beside the configuration, a zero byte between two paths).

use std::collections::HashSet;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::PathBuf;

#[derive(Default)]
pub struct Selection {
    paths: Vec<Vec<u8>>,
    known: HashSet<Vec<u8>>,
    /// Something is being picked: the status line says so.
    pub on: bool,
    /// A range was begun: the inode of its directory and the place it starts at.
    pub range: Option<(u64, usize)>,
    file: Option<PathBuf>,
    /// The file holds what this program put there.
    written: bool,
}

impl Selection {
    pub fn new(file: Option<PathBuf>) -> Selection {
        Selection { file, ..Selection::default() }
    }

    pub fn count(&self) -> usize {
        self.paths.len()
    }

    pub fn contains(&self, path: &[u8]) -> bool {
        self.known.contains(path)
    }

    pub fn clear(&mut self) -> io::Result<()> {
        self.paths.clear();
        self.known.clear();
        self.on = false;
        self.write()
    }

    pub fn toggle(&mut self, path: Vec<u8>) -> io::Result<()> {
        self.on = true;
        if self.known.remove(&path) {
            self.paths.retain(|p| *p != path);
            if self.paths.is_empty() {
                return self.clear();
            }
        } else {
            self.known.insert(path.clone());
            self.paths.push(path);
        }
        self.write()
    }

    /// Picks those of `paths` that are not picked yet.
    pub fn add(&mut self, paths: impl Iterator<Item = Vec<u8>>) -> io::Result<()> {
        self.on = true;
        for path in paths {
            if self.known.insert(path.clone()) {
                self.paths.push(path);
            }
        }
        self.write()
    }

    /// Lets go of those of `paths` that are picked and picks the others.
    pub fn invert(&mut self, paths: &[Vec<u8>]) -> io::Result<()> {
        let dropped: HashSet<&Vec<u8>> = paths.iter().filter(|p| self.known.contains(*p)).collect();
        self.paths.retain(|p| !dropped.contains(p));
        for path in &dropped {
            self.known.remove(*path);
        }
        let picked = paths.iter().filter(|p| !dropped.contains(p)).cloned();
        self.add(picked)?;
        if self.paths.is_empty() { self.clear() } else { Ok(()) }
    }

    /// The paths with `separator` between them.
    pub fn joined(&self, separator: u8) -> Vec<u8> {
        self.paths.join(&separator)
    }

    fn write(&mut self) -> io::Result<()> {
        let Some(file) = &self.file else { return Ok(()) };
        if let Some(above) = file.parent() {
            fs::create_dir_all(above)?;
        }
        let mut out = OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(file)?;
        self.written = true;
        out.write_all(&self.joined(0))
    }

    /// At the end of the program: what it picked goes with it. A file it never wrote is left alone.
    pub fn drop_file(&mut self) {
        if let (Some(file), true) = (&self.file, self.written) {
            // gone already, or no longer ours to remove
            let _ = fs::remove_file(file);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paths(list: &[&str]) -> Vec<Vec<u8>> {
        list.iter().map(|p| p.as_bytes().to_vec()).collect()
    }

    #[test]
    fn picking_in_order() {
        let mut selection = Selection::default();
        selection.add(paths(&["/b", "/a", "/b"]).into_iter()).expect("no file");
        assert_eq!(selection.joined(b' '), b"/b /a");
        selection.toggle(b"/c".to_vec()).expect("no file");
        selection.invert(&paths(&["/a", "/d", "/c"])).expect("no file");
        assert_eq!(selection.joined(b' '), b"/b /d");
        assert!(selection.on && selection.contains(b"/d") && !selection.contains(b"/a"));
        selection.invert(&paths(&["/b", "/d"])).expect("no file");
        assert!(!selection.on && selection.count() == 0);
        selection.toggle(b"/a".to_vec()).expect("no file");
        selection.toggle(b"/a".to_vec()).expect("no file");
        assert!(!selection.on);
    }
}
