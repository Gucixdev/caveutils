//! Lines of text of the listed files, for the `cloc` column and the total in the corner. A thread counts them; what is
//! not counted yet is shown as `...`.

use std::collections::HashMap;
use std::ffi::OsStr;
use std::fs::OpenOptions;
use std::io::{self, Read};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::time::{Duration, Instant};

use crate::entry::{Entry, FILE};

/// Longer files are not counted.
const LONGEST: u64 = 8 << 20;
/// A longer executable is a program and not a script.
const LONGEST_SCRIPT: u64 = 256 << 10;
const O_NONBLOCK: i32 = 0o4000;
const O_NOCTTY: i32 = 0o400;

const BINARY: &[&str] = &[
    "o", "a", "so", "ko", "bin", "exe", "dll", "dylib", "img", "iso", "zip", "gz", "xz", "bz2", "zst", "lz4", "7z", "rar", "tar",
    "tgz", "png", "jpg", "jpeg", "gif", "webp", "avif", "heic", "ico", "bmp", "tif", "tiff", "psd", "xcf", "kra", "blend", "mp3",
    "mp4", "mkv", "webm", "avi", "mov", "flac", "ogg", "opus", "wav", "m4a", "aac", "pdf", "epub", "ttf", "otf", "woff", "woff2",
    "jar", "class", "pyc", "wasm", "db", "sqlite", "safetensors", "gguf", "pt", "pth", "onnx", "npy", "npz", "deb", "rpm", "apk",
    "appimage", "qcow2", "vdi", "vmdk", "fseed",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lines {
    /// Not a file of text.
    None,
    NotYet,
    Counted(u64),
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct Key {
    device: u64,
    inode: u64,
    modified: i64,
    size: u64,
}

pub struct Counter {
    known: HashMap<Key, Lines>,
    ask: Sender<(u64, Key, PathBuf)>,
    answers: Receiver<(Key, Lines)>,
    /// Raised on a change of directory: what was asked for before is not needed any more.
    round: Arc<AtomicU64>,
}

impl Counter {
    /// `wake` is called from the counting thread when there is something new to show.
    pub fn new(wake: impl Fn() + Send + 'static) -> Counter {
        let (ask, asked) = mpsc::channel::<(u64, Key, PathBuf)>();
        let (answer, answers) = mpsc::channel();
        let round = Arc::new(AtomicU64::new(0));
        let current = Arc::clone(&round);
        std::thread::spawn(move || {
            let mut unannounced: Option<Instant> = None;
            loop {
                let job = match asked.try_recv() {
                    Ok(job) => job,
                    Err(TryRecvError::Disconnected) => return,
                    Err(TryRecvError::Empty) => {
                        if unannounced.take().is_some() {
                            wake();
                        }
                        let Ok(job) = asked.recv() else { return };
                        job
                    }
                };
                let (round, key, path) = job;
                if round != current.load(Ordering::Relaxed) {
                    continue;
                }
                if answer.send((key, count_file(&path))).is_err() {
                    return;
                }
                // a long queue shows its progress a few times a second
                if unannounced.get_or_insert_with(Instant::now).elapsed() > Duration::from_millis(100) {
                    unannounced = None;
                    wake();
                }
            }
        });
        Counter { known: HashMap::new(), ask, answers, round }
    }

    pub fn left_directory(&mut self) {
        self.round.fetch_add(1, Ordering::Relaxed);
        self.known.retain(|_, lines| *lines != Lines::NotYet);
    }

    /// Takes in what the thread has counted.
    pub fn take(&mut self) {
        while let Ok((key, lines)) = self.answers.try_recv() {
            self.known.insert(key, lines);
        }
    }

    /// The lines of an entry of `directory`; asks for them when they are not known.
    pub fn of(&mut self, directory: &Path, entry: &Entry) -> Lines {
        let key = match without_reading(entry) {
            Ok(lines) => return lines,
            Err(key) => key,
        };
        *self.known.entry(key).or_insert_with(|| {
            let path = directory.join(OsStr::from_bytes(entry.name_bytes()));
            match self.ask.send((self.round.load(Ordering::Relaxed), key, path)) {
                Ok(()) => Lines::NotYet,
                Err(_) => Lines::None,
            }
        })
    }

    /// The same, counted now when not known yet: a filter on the lines cannot wait.
    pub fn at_once(&mut self, directory: &Path, entry: &Entry) -> Lines {
        let key = match without_reading(entry) {
            Ok(lines) => return lines,
            Err(key) => key,
        };
        match self.known.get(&key) {
            Some(&lines) if lines != Lines::NotYet => lines,
            _ => {
                let lines = count_file(&directory.join(OsStr::from_bytes(entry.name_bytes())));
                self.known.insert(key, lines);
                lines
            }
        }
    }
}

/// What is known of an entry without reading it; for a file that has to be read, what its count is kept under.
fn without_reading(entry: &Entry) -> Result<Lines, Key> {
    if entry.kind() != FILE {
        return Ok(Lines::None);
    }
    if entry.size == 0 {
        return Ok(Lines::Counted(0));
    }
    if entry.size > LONGEST || (entry.mode & 0o111 != 0 && entry.size > LONGEST_SCRIPT) || binary_name(entry.name_bytes()) {
        return Ok(Lines::None);
    }
    Err(Key { device: entry.device, inode: entry.inode, modified: entry.modified, size: entry.size })
}

/// Whether the name ends like a file that is not text.
fn binary_name(name: &[u8]) -> bool {
    let Some(dot) = name.iter().rposition(|&b| b == b'.') else { return false };
    let ending = &name[dot + 1..];
    BINARY.iter().any(|b| ending.eq_ignore_ascii_case(b.as_bytes()))
}

fn count_file(path: &Path) -> Lines {
    match OpenOptions::new().read(true).custom_flags(O_NONBLOCK | O_NOCTTY).open(path) {
        Ok(file) => count(file).unwrap_or(Lines::None),
        Err(_) => Lines::None,
    }
}

/// A last line without a newline is a line too. A first block with a zero byte or an ELF header is not text.
fn count(mut input: impl Read) -> io::Result<Lines> {
    let mut buffer = vec![0; 65536];
    let (mut lines, mut first, mut ended) = (0, true, true);
    loop {
        let room = if first { 4096 } else { buffer.len() };
        let n = input.read(&mut buffer[..room])?;
        if n == 0 {
            return Ok(Lines::Counted(lines + u64::from(!ended)));
        }
        let block = &buffer[..n];
        if first && (block.starts_with(b"\x7fELF") || block.contains(&0)) {
            return Ok(Lines::None);
        }
        first = false;
        lines += block.iter().filter(|&&b| b == b'\n').count() as u64;
        ended = block.ends_with(b"\n");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_of_text_only() {
        let of = |text: &[u8]| count(text).expect("read from memory");
        assert_eq!(of(b""), Lines::Counted(0));
        assert_eq!(of(b"a\nb\n"), Lines::Counted(2));
        assert_eq!(of(b"a\nb"), Lines::Counted(2));
        assert_eq!(of(b"a\0b\n"), Lines::None);
        assert_eq!(of(b"\x7fELF\n"), Lines::None);
        assert_eq!(of(&b"x\n".repeat(100_000)), Lines::Counted(100_000));
        assert!(binary_name(b"photo.PNG") && binary_name(b"a.tar.gz"));
        assert!(!binary_name(b"main.rs") && !binary_name(b"png"));
    }
}
