//! The candidates of the interface: read on a thread of their own and handed over in chunks of whole lines. They come
//! from standard input; when that is a terminal, from `$FZF_DEFAULT_COMMAND`, else from the files below the directory.

use std::collections::HashSet;
use std::fs::File;
use std::io::{self, ErrorKind, IsTerminal, Read, Write};
use std::os::fd::{AsFd, AsRawFd};
use std::path::{Path, PathBuf};
use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::OsStrExt;
use std::os::fd::OwnedFd;
use std::os::unix::ffi::OsStringExt;
use std::os::unix::process::CommandExt;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::opts::Walker;
use crate::scan::find2;
use crate::term::{self, Waker};

const CHUNK: usize = 256 * 1024;
/// Lines of a slow producer are not held back longer than this.
const PATIENCE: Duration = Duration::from_millis(20);

/// Some lines of the input, in the order they came.
pub struct Chunk {
    data: Vec<u8>,
    lines: Vec<(u32, u32)>,
    /// The number of the first line; `--header-lines` are not counted.
    pub first: usize,
}

impl Chunk {
    pub fn len(&self) -> usize {
        self.lines.len()
    }

    pub fn line(&self, i: usize) -> &[u8] {
        let (start, end) = self.lines[i];
        &self.data[start as usize..end as usize]
    }
}

#[cfg(test)]
pub fn chunk(text: &[u8], first: usize) -> Chunk {
    let mut start = 0;
    let lines = text
        .split(|&b| b == b'\n')
        .map(|l| {
            let at = (start as u32, (start + l.len()) as u32);
            start += l.len() + 1;
            at
        })
        .collect();
    Chunk { data: text.to_vec(), lines, first }
}

pub enum Feed {
    /// One of the `--header-lines`.
    Header(Vec<u8>),
    Chunk(Arc<Chunk>),
    /// The command of a `reload` did not end well; comes before `Done`.
    Failed,
    /// All has been read, or why it could not be.
    Done(Option<String>),
}

struct Cutter {
    separator: u8,
    headers: usize,
    count: usize,
    to: Sender<Feed>,
    waker: Waker,
}

impl Cutter {
    /// Hands out `data`, which ends after a separator or at the end of the input. False when nobody listens any more.
    fn hand_out(&mut self, data: Vec<u8>) -> bool {
        let mut lines = Vec::new();
        let mut start = 0;
        while start < data.len() {
            let end = find2(&data[start..], self.separator, self.separator).map_or(data.len(), |i| start + i);
            if self.headers > 0 {
                self.headers -= 1;
                if self.to.send(Feed::Header(data[start..end].to_vec())).is_err() {
                    return false;
                }
            } else {
                lines.push((start as u32, end as u32));
            }
            start = end + 1;
        }
        if !lines.is_empty() {
            let first = self.count;
            self.count += lines.len();
            if self.to.send(Feed::Chunk(Arc::new(Chunk { data, lines, first }))).is_err() {
                return false;
            }
        }
        self.waker.wake();
        true
    }

    fn pump(&mut self, mut input: File) -> io::Result<()> {
        let mut buf = Vec::new();
        let mut since = Instant::now();
        // how much of buf is known to hold no separator
        let mut searched = 0;
        loop {
            let old = buf.len();
            buf.resize(old + CHUNK, 0);
            let got = loop {
                match input.read(&mut buf[old..]) {
                    Err(e) if e.kind() == ErrorKind::Interrupted => {}
                    other => break other,
                }
            };
            buf.truncate(old + *got.as_ref().unwrap_or(&0));
            if got? == 0 {
                if !buf.is_empty() {
                    self.hand_out(buf);
                }
                return Ok(());
            }
            if u32::try_from(buf.len()).is_err() {
                return Err(io::Error::other("a line is longer than 4 GiB"));
            }
            if old == 0 {
                since = Instant::now();
            }
            // gather while more is on its way, so that a producer of single lines does not make a chunk of each
            if buf.len() < CHUNK && since.elapsed() < PATIENCE && term::readable(input.as_raw_fd(), 1) {
                continue;
            }
            if let Some(at) = buf[searched..].iter().rposition(|&b| b == self.separator) {
                let rest = buf.split_off(searched + at + 1);
                if !self.hand_out(std::mem::replace(&mut buf, rest)) {
                    return Ok(());
                }
                since = Instant::now();
            }
            // what is left holds no separator
            searched = buf.len();
        }
    }
}

/// Whether the directory a link points to is to be listed: not one the link is itself inside of, and each only once,
/// so that links in a circle end.
fn leads_on(here: &Path, link: &Path, seen: &mut HashSet<PathBuf>) -> bool {
    let (Ok(from), Ok(to)) = (std::fs::canonicalize(here), std::fs::canonicalize(link)) else { return false };
    !from.starts_with(&to) && seen.insert(to)
}

/// What the walker finds below the directories it starts from, as fzf lists it when nothing is piped in: files and
/// directories as `--walker` says, a directory with a slash at its end, the starting directory itself unless it is `.`.
fn walk(walker: &Walker, separator: u8, hand_out: &mut dyn FnMut(Vec<u8>) -> bool) {
    let mut out = Vec::new();
    let mut since = Instant::now();
    // directories reached through links
    let mut seen = HashSet::new();
    let roots: Vec<PathBuf> = if walker.roots.is_empty() { vec![PathBuf::new()] } else { walker.roots.iter().map(|r| clean(r)).collect() };
    let mut pending: Vec<PathBuf> = Vec::new();
    for root in roots.into_iter().rev() {
        let here = if root.as_os_str().is_empty() { Path::new(".") } else { &root };
        let Ok(meta) = std::fs::metadata(here) else { continue };
        if meta.is_dir() {
            if walker.dir && !root.as_os_str().is_empty() {
                out.extend_from_slice(root.as_os_str().as_encoded_bytes());
                out.push(b'/');
                out.push(separator);
            }
            pending.push(root);
        } else if walker.file {
            out.extend_from_slice(root.as_os_str().as_encoded_bytes());
            out.push(separator);
        }
    }
    while let Some(dir) = pending.pop() {
        let here = if dir.as_os_str().is_empty() { Path::new(".") } else { &dir };
        let Ok(entries) = std::fs::read_dir(here) else { continue };
        let mut below = Vec::new();
        for entry in entries.flatten() {
            let name = entry.file_name();
            let path = dir.join(&name);
            let Ok(mut kind) = entry.file_type() else { continue };
            let linked = kind.is_symlink();
            if linked {
                // a link that leads nowhere is listed as a file
                if let Ok(m) = std::fs::metadata(&path) {
                    kind = m.file_type();
                }
            }
            if kind.is_dir() {
                let bytes = name.as_encoded_bytes();
                let skip = walker.skip.iter().any(|s| s == bytes) || (!walker.hidden && bytes.first() == Some(&b'.'));
                if skip || (linked && !(walker.follow && leads_on(here, &path, &mut seen))) {
                    continue;
                }
                if walker.dir {
                    out.extend_from_slice(path.as_os_str().as_encoded_bytes());
                    out.push(b'/');
                    out.push(separator);
                }
                below.push(path);
            } else if walker.file {
                out.extend_from_slice(path.as_os_str().as_encoded_bytes());
                out.push(separator);
            }
        }
        below.sort_unstable_by(|a, b| b.cmp(a));
        pending.append(&mut below);
        if out.len() >= CHUNK || (!out.is_empty() && since.elapsed() >= PATIENCE) {
            if !hand_out(std::mem::take(&mut out)) {
                return;
            }
            since = Instant::now();
        }
    }
    if !out.is_empty() {
        hand_out(out);
    }
}

/// A path without the `.` parts and the slash at its end, as `filepath.Clean` leaves it; `.` alone is the empty path.
fn clean(path: &[u8]) -> PathBuf {
    let mut kept = PathBuf::new();
    for part in Path::new(OsStr::from_bytes(path)).components() {
        if !matches!(part, std::path::Component::CurDir) {
            kept.push(part);
        }
    }
    kept
}

fn read(cutter: &mut Cutter, walker: &Walker) -> io::Result<()> {
    let stdin = io::stdin();
    if !stdin.is_terminal() {
        let input = File::from(stdin.as_fd().try_clone_to_owned()?);
        return cutter.pump(input);
    }
    let command = std::env::var_os("FZF_DEFAULT_COMMAND").filter(|c| !c.is_empty());
    let Some(command) = command else {
        walk(walker, cutter.separator, &mut |out| cutter.hand_out(out));
        return Ok(());
    };
    let shell = std::env::var_os("SHELL").filter(|s| !s.is_empty()).unwrap_or_else(|| "sh".into());
    let mut child = Command::new(shell).arg("-c").arg(command).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn()?;
    let output = child.stdout.take().ok_or_else(|| io::Error::other("the command has no output"))?;
    let result = cutter.pump(File::from(OwnedFd::from(output)));
    let _ = child.wait();
    result
}

/// What the candidates are when standard input is a terminal and the filter has to read them: the output of
/// `$FZF_DEFAULT_COMMAND`, else what the walker finds. The command is left to finish by itself.
pub fn from_terminal(walker: Walker, separator: u8) -> io::Result<Box<dyn Read>> {
    if let Some(command) = std::env::var_os("FZF_DEFAULT_COMMAND").filter(|c| !c.is_empty()) {
        let shell = std::env::var_os("SHELL").filter(|s| !s.is_empty()).unwrap_or_else(|| "sh".into());
        let mut child = Command::new(shell).arg("-c").arg(command).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn()?;
        let output = child.stdout.take().ok_or_else(|| io::Error::other("the command has no output"))?;
        return Ok(Box::new(output));
    }
    let (reader, mut writer) = std::io::pipe()?;
    std::thread::spawn(move || walk(&walker, separator, &mut |out| writer.write_all(&out).is_ok()));
    Ok(Box::new(reader))
}

/// Starts the reading thread. It is left behind when the process ends, wherever it is.
pub fn start(separator: u8, header_lines: usize, walker: Walker, to: Sender<Feed>, waker: Waker) {
    std::thread::spawn(move || {
        let mut cutter = Cutter { separator, headers: header_lines, count: 0, to, waker };
        let error = read(&mut cutter, &walker).err().map(|e| format!("cannot read the input: {e}"));
        let _ = cutter.to.send(Feed::Done(error));
        cutter.waker.wake();
    });
}

/// A command and whether it has been waited for. Until then its number stays its own, and so does its process group.
struct Running {
    child: Child,
    waited: bool,
}

/// The command of a `reload` at work. Dropping this kills it with everything it started, and removes its files.
pub struct Reload {
    running: Arc<Mutex<Running>>,
    files: Vec<PathBuf>,
}

impl Drop for Reload {
    fn drop(&mut self) {
        if let Ok(mut running) = self.running.lock() {
            if !running.waited {
                term::kill_group(running.child.id());
                let _ = running.child.wait();
                running.waited = true;
            }
        }
        for file in &self.files {
            // our own temporary files, made for this one command
            let _ = std::fs::remove_file(file);
        }
    }
}

/// Starts a command whose output is the input from now on.
#[allow(clippy::too_many_arguments)]
pub fn reload(
    shell: &[String],
    command: Vec<u8>,
    env: Vec<(&'static str, OsString)>,
    files: Vec<PathBuf>,
    separator: u8,
    header_lines: usize,
    to: Sender<Feed>,
    waker: Waker,
) -> io::Result<Reload> {
    let mut process = Command::new(&shell[0]);
    process.args(&shell[1..]).arg(OsString::from_vec(command)).envs(env).process_group(0);
    let spawned = process.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn();
    let mut child = match spawned {
        Ok(child) => child,
        Err(e) => {
            for file in &files {
                let _ = std::fs::remove_file(file);
            }
            return Err(e);
        }
    };
    let output = child.stdout.take().map(|o| File::from(OwnedFd::from(o)));
    let running = Arc::new(Mutex::new(Running { child, waited: false }));
    let reload = Reload { running: running.clone(), files };
    let output = output.ok_or_else(|| io::Error::other("the command has no output"))?;
    std::thread::spawn(move || {
        let mut cutter = Cutter { separator, headers: header_lines, count: 0, to, waker };
        let _ = cutter.pump(output);
        // the output is closed; the command may still run for a while
        let failed = loop {
            let Ok(mut running) = running.lock() else { return };
            match running.child.try_wait() {
                Ok(Some(status)) => {
                    running.waited = true;
                    break !status.success();
                }
                Ok(None) => drop(running),
                Err(_) => break false,
            }
            std::thread::sleep(Duration::from_millis(5));
        };
        if failed {
            let _ = cutter.to.send(Feed::Failed);
        }
        let _ = cutter.to.send(Feed::Done(None));
        cutter.waker.wake();
    });
    Ok(reload)
}
