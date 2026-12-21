//! The entries of a directory: what is read about each and in what order they are listed.

use std::ffi::CString;
use std::fs;
use std::io;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::MetadataExt;
use std::path::Path;

use crate::sys;

pub const KIND: u32 = 0o170000;
pub const SOCKET: u32 = 0o140000;
pub const LINK: u32 = 0o120000;
pub const FILE: u32 = 0o100000;
pub const BLOCK: u32 = 0o060000;
pub const DIRECTORY: u32 = 0o040000;
pub const CHARACTER: u32 = 0o020000;
pub const PIPE: u32 = 0o010000;

/// How long a file counts as new, in seconds.
const YOUNG: i64 = 300;

pub struct Entry {
    pub name: CString,
    /// The kind of the entry; for a link the rest of the bits are those of what it points to.
    pub mode: u32,
    /// 0 for a link.
    pub size: u64,
    pub modified: i64,
    pub device: u64,
    pub inode: u64,
    /// A directory or a link to one.
    pub enterable: bool,
    /// A file with more than one name.
    pub hard_link: bool,
    /// A link that points to nothing.
    pub orphan: bool,
    /// Nothing could be found out about it.
    pub missing: bool,
    /// Changed in the last five minutes.
    pub young: bool,
}

impl Entry {
    pub fn kind(&self) -> u32 {
        self.mode & KIND
    }
    pub fn name_bytes(&self) -> &[u8] {
        self.name.as_bytes()
    }
}

/// Which entries are left out.
#[derive(Clone, Copy)]
pub struct Shown {
    pub hidden: bool,
    pub links: bool,
}

/// What is read about one entry; `name` is how it is listed, `path` where it is.
fn make(path: &Path, name: CString, kind: fs::FileType, now: i64, shown: Shown) -> Option<Entry> {
    let (info, orphan) = match fs::metadata(path) {
        Ok(info) => (Some(info), false),
        Err(_) => match fs::symlink_metadata(path) {
            Ok(info) => (Some(info), true),
            Err(_) => (None, false),
        },
    };
    if !shown.links && kind.is_symlink() {
        return None;
    }
    let mode = info.as_ref().map_or(0, |i| i.mode());
    let is_directory = mode & KIND == DIRECTORY;
    Some(Entry {
        name,
        mode: if kind.is_symlink() { (mode & !KIND) | LINK } else { mode },
        size: if kind.is_symlink() { 0 } else { info.as_ref().map_or(0, |i| i.size()) },
        modified: info.as_ref().map_or(0, |i| i.mtime()),
        device: info.as_ref().map_or(0, |i| i.dev()),
        inode: info.as_ref().map_or(0, |i| i.ino()),
        enterable: kind.is_dir() || (kind.is_symlink() && is_directory),
        hard_link: !is_directory && info.as_ref().is_some_and(|i| i.nlink() > 1),
        orphan,
        missing: info.is_none(),
        young: info.as_ref().is_some_and(|i| now - i.mtime() <= YOUNG || now - i.ctime() <= YOUNG),
    })
}

/// Reads and orders the entries of `directory`.
pub fn read(directory: &Path, shown: Shown) -> io::Result<Vec<Entry>> {
    let now = sys::now();
    let mut entries = Vec::new();
    // an error while reading ends the listing with what was read
    for found in fs::read_dir(directory)?.map_while(Result::ok) {
        let name = found.file_name();
        if !shown.hidden && name.as_bytes().first() == Some(&b'.') {
            continue;
        }
        let Ok(kind) = found.file_type() else { continue };
        let Ok(name) = CString::new(name.into_vec()) else { continue };
        entries.extend(make(&found.path(), name, kind, now, shown));
    }
    sort(&mut entries);
    Ok(entries)
}

/// How many entries the find mode lists at most.
pub const DEEP_LIMIT: usize = 100_000;

/// Everything below `directory`, each named by its path from there, in the order of the paths (the find mode, `f`).
/// Links to directories are listed but not entered. True when it stopped at `DEEP_LIMIT`.
pub fn read_deep(directory: &Path, shown: Shown) -> io::Result<(Vec<Entry>, bool)> {
    let now = sys::now();
    let mut entries = Vec::new();
    // directories still to read, as the path from `directory` (empty for the first)
    let mut waiting = vec![Vec::<u8>::new()];
    fs::read_dir(directory)?;
    while let Some(above) = waiting.pop() {
        let here = directory.join(std::ffi::OsStr::from_bytes(&above));
        // a directory that cannot be read is left out; the first one was checked
        let Ok(found) = fs::read_dir(&here) else { continue };
        for found in found.map_while(Result::ok) {
            let name = found.file_name();
            if !shown.hidden && name.as_bytes().first() == Some(&b'.') {
                continue;
            }
            let Ok(kind) = found.file_type() else { continue };
            let mut listed = above.clone();
            if !listed.is_empty() {
                listed.push(b'/');
            }
            listed.extend_from_slice(name.as_bytes());
            if kind.is_dir() {
                waiting.push(listed.clone());
            }
            let Ok(listed) = CString::new(listed) else { continue };
            entries.extend(make(&found.path(), listed, kind, now, shown));
            if entries.len() >= DEEP_LIMIT {
                entries.sort_by(|a, b| sys::compare_names(&a.name, &b.name));
                return Ok((entries, true));
            }
        }
    }
    entries.sort_by(|a, b| sys::compare_names(&a.name, &b.name));
    Ok((entries, false))
}

/// Directories first, then by name.
pub fn sort(entries: &mut [Entry]) {
    entries.sort_by(|a, b| b.enterable.cmp(&a.enterable).then_with(|| sys::compare_names(&a.name, &b.name)));
}

/// Where the entry of this name is; the first entry when there is none.
pub fn find(entries: &[Entry], name: &[u8]) -> usize {
    entries.iter().position(|e| e.name_bytes() == name).unwrap_or(0)
}

/// An entry of which only the name is known, for the tests.
#[cfg(test)]
pub fn named(name: &str, enterable: bool) -> Entry {
    Entry {
        name: CString::new(name).expect("a name"),
        mode: 0,
        size: 0,
        modified: 0,
        device: 0,
        inode: 0,
        enterable,
        hard_link: false,
        orphan: false,
        missing: false,
        young: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn directories_then_numbers_by_value_then_names() {
        let mut entries: Vec<Entry> = ["b", "10 ten", "9 nine", "a", "-3 below"].iter().map(|n| named(n, false)).collect();
        entries.push(named("zz", true));
        entries.push(named("2020", true));
        sort(&mut entries);
        let names: Vec<&str> = entries.iter().map(|e| e.name.to_str().expect("text")).collect();
        assert_eq!(names, ["2020", "zz", "-3 below", "9 nine", "10 ten", "a", "b"]);
        assert_eq!(find(&entries, b"a"), 5);
        assert_eq!(find(&entries, b"not there"), 0);
    }
}
