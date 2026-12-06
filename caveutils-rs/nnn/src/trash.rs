//! The trash of freedesktop.org (trash spec 1.0), as `../../nnn/src/trash.h` has it, so that trashing needs neither gio nor
//! trash-cli:
//!
//! - the home trash, `$XDG_DATA_HOME/Trash` (or `~/.local/share/Trash`), for what is on the device of the data directory;
//! - on other devices `$topdir/.Trash/$uid` (when `.Trash` is a real directory with the sticky bit) or `$topdir/.Trash-$uid`,
//!   and `Path=` is then relative to `$topdir`;
//! - `files/NAME` and `info/NAME.trashinfo`; a name taken becomes `NAME.2`, `NAME.3`, ... and the `.trashinfo` is made with
//!   `create_new`, so two programs never take the same name;
//! - with no usable trash on the device the item is copied to the home trash, and the original is removed only after the
//!   whole copy is there; a copy that fails is cleaned up and the original stays: nothing is lost on any error.
//!
//! `NNN_TRASH_HOME_ONLY=1` skips the trash of the device, so that the copy can be tried.

use std::ffi::{CString, OsStr, c_char, c_int, c_long};
use std::fs::{self, DirBuilder, OpenOptions};
use std::io::{self, Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, FileTypeExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use crate::sys;

/// The longest name kept: ".trashinfo" and ".NNN" still fit in a name.
const KEEP: usize = 200;
const EXDEV: i32 = 18;
const ENOTSUP: i32 = 95;
const AT_FDCWD: c_int = -100;
const AT_SYMLINK_NOFOLLOW: c_int = 0x100;

#[repr(C)]
struct Time {
    seconds: c_long,
    nanos: c_long,
}

unsafe extern "C" {
    fn getuid() -> u32;
    fn mkfifo(path: *const c_char, mode: u32) -> c_int;
    fn utimensat(directory: c_int, path: *const c_char, times: *const Time, flags: c_int) -> c_int;
}

/// What goes on the status line: `trash: name: what: why`.
fn fail(what: &str, name: &OsStr, error: Option<&io::Error>) -> String {
    let mut text = String::from("trash: ");
    if !name.is_empty() {
        text += &format!("{}: ", String::from_utf8_lossy(name.as_bytes()));
    }
    text += what;
    if let Some(error) = error {
        text += &format!(": {}", sys::error_text(error));
    }
    text
}

fn c_path(path: &Path) -> io::Result<CString> {
    CString::new(path.as_os_str().as_bytes()).map_err(|_| io::ErrorKind::InvalidInput.into())
}

/// `%` and the bytes that are not unreserved, as the spec wants `Path=`.
fn encode(path: &[u8]) -> String {
    let mut out = String::new();
    for &b in path {
        if b.is_ascii_alphanumeric() || b"-_.~/".contains(&b) {
            out.push(b as char);
        } else {
            out += &format!("%{b:02X}");
        }
    }
    out
}

/// Removes `path` and what is below it. Stays on the device `device` (0: that of `path`).
fn remove_tree(path: &Path, device: u64) -> io::Result<()> {
    let info = match fs::symlink_metadata(path) {
        Ok(info) => info,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e),
    };
    if !info.is_dir() {
        return fs::remove_file(path);
    }
    let device = if device == 0 { info.dev() } else { device };
    if info.dev() != device {
        // a mount point below: not ours to empty
        return Ok(());
    }
    if info.mode() & 0o700 != 0o700 {
        let _ = fs::set_permissions(path, fs::Permissions::from_mode((info.mode() & 0o7777) | 0o700));
    }
    let mut result = Ok(());
    for child in fs::read_dir(path)? {
        let kept = child.and_then(|c| remove_tree(&c.path(), device));
        if kept.is_err() {
            result = kept;
        }
    }
    result?;
    fs::remove_dir(path)
}

fn copy_file(from: &Path, to: &Path, mode: u32) -> io::Result<()> {
    let mut input = OpenOptions::new().read(true).custom_flags(0o4000 | 0o400).open(from)?; // O_NONBLOCK | O_NOCTTY
    let mut output = OpenOptions::new().write(true).create_new(true).mode(0o600).open(to)?;
    let mut buffer = vec![0; 65536];
    loop {
        let n = match input.read(&mut buffer) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        };
        output.write_all(&buffer[..n])?;
    }
    output.set_permissions(fs::Permissions::from_mode(mode & 0o7777))?;
    output.sync_all().or_else(|e| if e.raw_os_error() == Some(22) { Ok(()) } else { Err(e) })
}

fn copy_times(to: &Path, info: &fs::Metadata) {
    let times = [Time { seconds: info.atime() as c_long, nanos: info.atime_nsec() as c_long }, Time { seconds: info.mtime() as c_long, nanos: info.mtime_nsec() as c_long }];
    if let Ok(path) = c_path(to) {
        // SAFETY: the path is a C string and `times` holds the two times the call reads.
        unsafe {
            utimensat(AT_FDCWD, path.as_ptr(), times.as_ptr(), AT_SYMLINK_NOFOLLOW);
        }
    }
}

/// Copies `from` (a file, a link as a link, a fifo, a directory with what is in it) to `to`, which is not there yet.
fn copy_tree(from: &Path, to: &Path) -> io::Result<()> {
    let info = fs::symlink_metadata(from)?;
    let kind = info.file_type();
    if kind.is_symlink() {
        std::os::unix::fs::symlink(fs::read_link(from)?, to)?;
    } else if kind.is_file() {
        copy_file(from, to, info.mode())?;
    } else if kind.is_fifo() {
        let path = c_path(to)?;
        // SAFETY: a C string and a mode.
        if unsafe { mkfifo(path.as_ptr(), info.mode() & 0o777) } != 0 {
            return Err(io::Error::last_os_error());
        }
    } else if kind.is_dir() {
        DirBuilder::new().mode(0o700).create(to)?;
        // a directory that cannot be read fails here, and the whole copy is undone
        for child in fs::read_dir(from)? {
            let child = child?;
            copy_tree(&child.path(), &to.join(child.file_name()))?;
        }
        fs::set_permissions(to, fs::Permissions::from_mode(info.mode() & 0o7777))?;
    } else {
        // a socket or a device: nothing sensible to copy
        return Err(io::Error::from_raw_os_error(ENOTSUP));
    }
    copy_times(to, &info);
    Ok(())
}

/// The mount point that holds `dir`.
fn top_directory(dir: &Path) -> PathBuf {
    let Ok(device) = fs::metadata(dir).map(|i| i.dev()) else { return "/".into() };
    let mut top = dir.to_path_buf();
    while let Some(above) = top.parent() {
        match fs::metadata(above) {
            Ok(info) if info.dev() == device => top = above.to_path_buf(),
            _ => break,
        }
    }
    top
}

/// The trash of the device with the top directory `top`, made if need be.
fn device_trash(top: &Path) -> Option<PathBuf> {
    // SAFETY: no arguments.
    let uid = unsafe { getuid() };
    let shared = top.join(".Trash");
    // 1) `.Trash/$uid`, when `.Trash` is a real directory (not a link) with the sticky bit
    let sticky = fs::symlink_metadata(&shared).is_ok_and(|i| i.is_dir() && i.mode() & 0o1000 != 0);
    if sticky {
        let own = shared.join(uid.to_string());
        let made = DirBuilder::new().mode(0o700).create(&own);
        let there = made.as_ref().is_ok() || made.as_ref().is_err_and(|e| e.kind() == io::ErrorKind::AlreadyExists);
        if there && fs::symlink_metadata(&own).is_ok_and(|i| i.is_dir() && i.uid() == uid) {
            return Some(own);
        }
    }
    // 2) `.Trash-$uid`
    let own = top.join(format!(".Trash-{uid}"));
    let made = DirBuilder::new().mode(0o700).create(&own);
    if made.is_err_and(|e| e.kind() != io::ErrorKind::AlreadyExists) {
        return None;
    }
    fs::symlink_metadata(&own).is_ok_and(|i| i.is_dir() && i.uid() == uid).then_some(own)
}

/// Takes a free name in `info` and the same one in `files`, and writes the `.trashinfo`. Returns both paths.
fn reserve(trash: &Path, base: &[u8], path_field: &[u8]) -> io::Result<(PathBuf, PathBuf)> {
    let name = &base[..base.len().min(KEEP)];
    let when = sys::date_time(sys::now(), true).replacen(' ', "T", 1);
    let body = format!("[Trash Info]\nPath={}\nDeletionDate={when}\n", encode(path_field));
    for n in 1..100000 {
        let mut candidate = name.to_vec();
        if n > 1 {
            candidate.extend_from_slice(format!(".{n}").as_bytes());
        }
        let file = trash.join("files").join(OsStr::from_bytes(&candidate));
        let mut info_name = candidate;
        info_name.extend_from_slice(b".trashinfo");
        let info = trash.join("info").join(OsStr::from_bytes(&info_name));
        // a leftover without a .trashinfo is still not ours to overwrite
        match fs::symlink_metadata(&file) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            _ => continue,
        }
        let mut out = match OpenOptions::new().write(true).create_new(true).mode(0o600).open(&info) {
            Ok(out) => out,
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        };
        if let Err(e) = out.write_all(body.as_bytes()).and_then(|()| out.flush()) {
            let _ = fs::remove_file(&info);
            return Err(e);
        }
        return Ok((info, file));
    }
    Err(io::ErrorKind::AlreadyExists.into())
}

/// Moves `path` to the trash. The item is either in the trash with its `.trashinfo`, or exactly where it was.
pub fn trash(path: &Path) -> Result<(), String> {
    let data = match std::env::var_os("XDG_DATA_HOME").filter(|d| d.as_bytes().starts_with(b"/")) {
        Some(data) => Some(PathBuf::from(data)),
        None => std::env::var_os("HOME").filter(|h| h.as_bytes().starts_with(b"/")).map(|h| PathBuf::from(h).join(".local/share")),
    };
    let only_home = std::env::var_os("NNN_TRASH_HOME_ONLY").is_some_and(|v| v.as_bytes() == b"1");
    trash_to(path, data.as_deref(), only_home)
}

fn trash_to(path: &Path, data: Option<&Path>, only_home: bool) -> Result<(), String> {
    let bytes = path.as_os_str().as_bytes();
    if bytes.is_empty() {
        return Err(fail("empty name", OsStr::new(""), None));
    }
    let label = match bytes.iter().rposition(|&b| b == b'/') {
        Some(slash) if slash + 1 < bytes.len() => OsStr::from_bytes(&bytes[slash + 1..]),
        _ => path.as_os_str(),
    };
    let info = fs::symlink_metadata(path).map_err(|e| fail("cannot stat", label, Some(&e)))?;

    // absolute, with the directory resolved (links above) and the entry itself left alone
    let mut full = if path.is_absolute() {
        bytes.to_vec()
    } else {
        let here = std::env::current_dir().map_err(|e| fail("cannot get the current directory", label, Some(&e)))?;
        [here.as_os_str().as_bytes(), b"/", bytes].concat()
    };
    while full.len() > 1 && full.ends_with(b"/") {
        full.pop();
    }
    let slash = full.iter().rposition(|&b| b == b'/').unwrap_or(0);
    let base = &full[slash + 1..];
    if base.is_empty() || base == b"." || base == b".." {
        return Err(fail("refusing to trash this path", label, None));
    }
    let base = base.to_vec();
    let dir = PathBuf::from(OsStr::from_bytes(if slash == 0 { b"/" } else { &full[..slash] }));
    let resolved = fs::canonicalize(&dir).map_err(|e| fail("cannot resolve the directory", label, Some(&e)))?;

    let Some(data) = data else { return Err(fail("no HOME or XDG_DATA_HOME", label, None)) };
    DirBuilder::new().recursive(true).mode(0o700).create(data).map_err(|e| fail("cannot create the data directory", data.as_os_str(), Some(&e)))?;
    let home_trash = data.join("Trash");
    let data_device = fs::metadata(data).map_err(|e| fail("cannot stat", label, Some(&e)))?.dev();
    let device = fs::metadata(&resolved).map_err(|e| fail("cannot stat", label, Some(&e)))?.dev();

    // never trash a trash directory or something inside the one in use
    let home_bytes = home_trash.as_os_str().as_bytes();
    if full.starts_with(home_bytes) && (full.len() == home_bytes.len() || full[home_bytes.len()] == b'/') {
        return Err(fail("this is already in the trash", label, None));
    }

    let mut trash = home_trash;
    let mut path_field = [if resolved.as_os_str().as_bytes() == b"/" { b"" } else { resolved.as_os_str().as_bytes() }, b"/", &base].concat();
    let mut via_top = false;
    if device != data_device {
        let top = top_directory(&resolved);
        if let Some(own) = Some(only_home).filter(|&h| !h).and_then(|_| device_trash(&top)) {
            let top_len = top.as_os_str().as_bytes().len();
            let relative = &path_field[if top_len > 1 { top_len } else { 0 }..];
            path_field = relative.strip_prefix(b"/").unwrap_or(relative).to_vec();
            trash = own;
            via_top = true;
        }
    }
    for sub in ["files", "info"] {
        DirBuilder::new().recursive(true).mode(0o700).create(trash.join(sub)).map_err(|e| fail("cannot create the trash directory", trash.as_os_str(), Some(&e)))?;
    }
    let (info_file, kept) = reserve(&trash, &base, &path_field).map_err(|e| fail("cannot create the trash entry", label, Some(&e)))?;

    // the original may have changed while the name was picked: the same path is taken again
    let source = resolved.join(OsStr::from_bytes(&base));
    let moved = fs::rename(&source, &kept);
    let Err(error) = moved else { return Ok(()) };
    if error.raw_os_error() != Some(EXDEV) || via_top {
        let _ = fs::remove_file(&info_file);
        return Err(fail("cannot move to the trash", label, Some(&error)));
    }
    // another device and no trash there: copy first, remove the original only when the copy is whole
    if let Err(error) = copy_tree(&source, &kept) {
        let _ = remove_tree(&kept, 0);
        let _ = fs::remove_file(&info_file);
        return Err(fail("copy to the trash failed, the original is untouched", label, Some(&error)));
    }
    remove_tree(&source, info.dev()).map_err(|e| fail("copied to the trash, but the original could not be removed", label, Some(&e)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("nnn-trash-{}-{name}", std::process::id()));
        let _ = remove_tree(&dir, 0);
        fs::create_dir_all(&dir).expect("scratch directory");
        dir
    }

    #[test]
    fn names_are_encoded_as_the_spec_wants() {
        assert_eq!(encode(b"/a b/\xc3\xa9~.txt"), "/a%20b/%C3%A9~.txt");
    }

    #[test]
    fn a_file_goes_to_the_trash_with_its_info() {
        let root = scratch("one");
        let (data, work) = (root.join("data"), root.join("work"));
        fs::create_dir_all(&work).expect("work");
        fs::write(work.join("a b"), "x").expect("file");
        trash_to(&work.join("a b"), Some(&data), false).expect("trashed");
        assert!(!work.join("a b").exists());
        assert_eq!(fs::read_to_string(data.join("Trash/files/a b")).expect("kept"), "x");
        let info = fs::read_to_string(data.join("Trash/info/a b.trashinfo")).expect("info");
        let real = fs::canonicalize(&work).expect("real");
        assert!(info.starts_with(&format!("[Trash Info]\nPath={}/a%20b\nDeletionDate=", real.display())), "{info}");
        // the same name again: numbered
        fs::write(work.join("a b"), "y").expect("file");
        trash_to(&work.join("a b"), Some(&data), false).expect("trashed again");
        assert_eq!(fs::read_to_string(data.join("Trash/files/a b.2")).expect("kept"), "y");
        let _ = remove_tree(&root, 0);
    }

    #[test]
    fn what_is_not_there_or_already_trashed_is_refused() {
        let root = scratch("two");
        let data = root.join("data");
        let gone = trash_to(&root.join("nothing"), Some(&data), false).expect_err("not there");
        assert_eq!(gone, "trash: nothing: cannot stat: No such file or directory");
        fs::create_dir_all(data.join("Trash/files")).expect("trash");
        fs::write(data.join("Trash/files/x"), "").expect("file");
        let again = trash_to(&data.join("Trash/files/x"), Some(&data), false).expect_err("in the trash");
        assert_eq!(again, "trash: x: this is already in the trash");
        assert_eq!(trash_to(&root.join("nothing"), None, false).expect_err("no home"), "trash: nothing: cannot stat: No such file or directory");
        let _ = remove_tree(&root, 0);
    }

    #[test]
    fn a_copy_keeps_links_and_modes() {
        let root = scratch("three");
        let (from, to) = (root.join("from"), root.join("to"));
        fs::create_dir_all(from.join("d")).expect("tree");
        fs::write(from.join("d/f"), "data").expect("file");
        fs::set_permissions(from.join("d/f"), fs::Permissions::from_mode(0o640)).expect("mode");
        std::os::unix::fs::symlink("d/f", from.join("link")).expect("link");
        copy_tree(&from, &to).expect("copied");
        assert_eq!(fs::read_to_string(to.join("d/f")).expect("file"), "data");
        assert_eq!(fs::metadata(to.join("d/f")).expect("info").mode() & 0o777, 0o640);
        assert_eq!(fs::read_link(to.join("link")).expect("link"), Path::new("d/f"));
        remove_tree(&to, 0).expect("removed");
        assert!(!to.exists());
        let _ = remove_tree(&root, 0);
    }
}
