//! The preview pane (`P`): on the right half of the screen, what the hovered entry holds. A directory is a tree, a text
//! file its first bytes, any other file a block of information and what a tool installed can tell about the content, a
//! symbolic link its target first. It is built as the C version builds it, with the same limits.

use std::ffi::{OsStr, OsString};
use std::fs::{self, File, Metadata};
use std::io::{self, Read};
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use crate::grid::{Grid, Style};
use crate::{App, format, sys, term};

/// The least width of the pane.
const MIN_COLUMNS: usize = 24;
/// The longest line taken from a text.
const MAX_LINE: usize = 4096;
/// A directory tree: how deep it goes, how many directories it opens, how many names it keeps of each.
const TREE_DEPTH: i64 = 3;
const TREE_DIRS: usize = 48;
const TREE_NAMES: usize = 512;
/// What is read of a text file.
const TEXT_BYTES: usize = 16384;

/// The last preview of a file that is not text, which costs a few programs to make.
pub struct Cached {
    path: OsString,
    modified: i64,
    size: u64,
    info: Vec<u8>,
    tool: Option<Vec<u8>>,
}

/// The column of the border, and the width of the pane, when the screen is wide enough for the pane.
pub fn layout(columns: usize) -> Option<(usize, usize)> {
    let border = columns / 2;
    let width = columns.checked_sub(border + 2 + 1)?;
    (width >= MIN_COLUMNS).then_some((border, width))
}

/// How many columns the list has when the pane is on: the screen is split only when it is wide enough.
pub fn list_columns(on: bool, columns: usize) -> usize {
    if on && columns > MIN_COLUMNS * 2 { columns / 2 } else { columns }
}

/// The lines of a text for a pane of so many columns: control characters and sequences of the terminal are dropped,
/// tabs are blanks, long lines go over several rows (never in the middle of a UTF-8 sequence), and what is past
/// `MAX_LINE` in one line is dropped. Starts at `row`, stops at `maxrows`; the rows with their text, and the next row.
fn text_block(buf: &[u8], mut row: isize, maxrows: isize, width: usize) -> (Vec<(isize, Vec<u8>)>, isize) {
    // a NUL ends the text, as it does for a C string
    let buf = buf.split(|&b| b == 0).next().unwrap_or_default();
    let mut out = Vec::new();
    let mut at = 0;
    while at < buf.len() && row < maxrows {
        let mut line = Vec::new();
        while at < buf.len() && buf[at] != b'\n' && line.len() < MAX_LINE - 1 {
            let b = buf[at];
            if b == 0x1b {
                at += 1;
                if buf.get(at) == Some(&b'[') {
                    at += 1;
                    while at < buf.len() && !(0x40..=0x7e).contains(&buf[at]) {
                        at += 1;
                    }
                    if at < buf.len() {
                        at += 1;
                    }
                }
                continue;
            }
            line.push(if b < 0x20 || b == 0x7f { b' ' } else { b });
            at += 1;
        }
        if buf.get(at) == Some(&b'\n') {
            at += 1;
        } else {
            while at < buf.len() && buf[at] != b'\n' {
                at += 1;
            }
        }
        let mut off = 0;
        loop {
            let mut chunk = line.len() - off;
            if chunk > width {
                chunk = width;
                while chunk > 0 && line[off + chunk] & 0xc0 == 0x80 {
                    chunk -= 1;
                }
                if chunk == 0 {
                    chunk = width;
                }
            }
            out.push((row, line[off..off + chunk].to_vec()));
            row += 1;
            off += chunk;
            if off >= line.len() || row >= maxrows {
                break;
            }
        }
    }
    (out, row)
}

/// A name or a line cut to so many bytes, not in the middle of a character.
fn cut(text: &str, bytes: usize) -> &str {
    let mut end = bytes.min(text.len());
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

/// Whether a file looks like text: no known magic number of a binary and no control character but the usual ones in
/// its first bytes.
fn is_text(path: &Path) -> bool {
    const MAGIC: [&[u8]; 16] = [
        b"%PDF",
        b"\x89PNG",
        b"GIF8",
        b"\xff\xd8\xff",
        b"PK\x03\x04",
        b"\x7fELF",
        b"\x1f\x8b",
        b"BM",
        b"RIFF",
        b"OggS",
        b"fLaC",
        b"ID3",
        b"\xfe\xed\xfa",
        b"\xfd7zXZ\0",
        b"7z\xbc\xaf\x27\x1c",
        b"SQLite",
    ];
    let mut buf = [0; 512];
    let Ok(n) = File::open(path).and_then(|mut f| f.read(&mut buf)) else { return false };
    let buf = &buf[..n];
    if buf.is_empty() || MAGIC.iter().any(|m| buf.starts_with(m)) {
        return false;
    }
    // the sync word of an MP3
    if buf.len() >= 2 && buf[0] == 0xff && buf[1] & 0xe0 == 0xe0 {
        return false;
    }
    !buf.iter().any(|&c| c == 0 || (c < 0x20 && !matches!(c, b'\n' | b'\r' | b'\t' | 0x0c | 0x1b)))
}

/// Whether the extension of a name is in a list like `".png .jpg "`.
fn has_extension(name: &[u8], list: &str) -> bool {
    let Some(dot) = name.iter().rposition(|&b| b == b'.') else { return false };
    let extension = &name[dot..];
    if extension.len() > 10 {
        return false;
    }
    let key = format!("{} ", String::from_utf8_lossy(extension).to_lowercase());
    list.contains(&key)
}

/// Runs a program with no input and gathers what it writes (both outputs), at most `max` bytes and for `timeout`.
/// The status is 124 for a timeout, 128 and the signal for one that killed it, and 127 for a program that is not there.
fn capture(program: &str, args: &[&OsStr], max: usize, timeout: Duration) -> Option<(Vec<u8>, i32)> {
    let (mut reader, writer) = io::pipe().ok()?;
    let mut child = {
        let mut command = Command::new(program);
        command.args(args).stdin(Stdio::null()).stdout(writer.try_clone().ok()?).stderr(writer).process_group(0);
        match command.spawn() {
            Ok(child) => child,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Some((Vec::new(), 127)),
            Err(_) => return None,
        }
    };
    let start = Instant::now();
    let (mut out, mut chunk) = (Vec::new(), [0; 4096]);
    let (mut ended, mut late) = (false, false);
    while out.len() < max {
        let left = timeout.saturating_sub(start.elapsed());
        if left.is_zero() || !term::readable(reader.as_raw_fd(), left.as_millis().min(60_000) as i32) {
            late = true;
            break;
        }
        let want = chunk.len().min(max - out.len());
        match reader.read(&mut chunk[..want]) {
            Ok(n) if n > 0 => out.extend_from_slice(&chunk[..n]),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            _ => {
                ended = true;
                break;
            }
        }
    }
    if !ended {
        term::kill_group(child.id());
    }
    let status = child.wait().ok()?;
    let code = if late { 124 } else { status.code().unwrap_or_else(|| 128 + status.signal().unwrap_or(0)) };
    Some((out, code))
}

fn first_line(mut text: Vec<u8>) -> Vec<u8> {
    if let Some(end) = text.iter().position(|&b| b == b'\n') {
        text.truncate(end);
    }
    text
}

/// What a tool installed can tell about the content of a file: the first one that is there and says something.
fn tool_report(name: &[u8], path: &Path) -> Option<Vec<u8>> {
    let path = path.as_os_str();
    let os = |s: &'static str| OsStr::new(s);
    let tries: Vec<(&str, Vec<&OsStr>)> = if has_extension(name, ".jpg .jpeg .png .gif .webp .tif .tiff .bmp .heic .heif .avif .ico .svg .cr2 .nef .arw .dng .raw .psd .xcf ") {
        vec![
            (
                "exiftool",
                vec![
                    os("-S"),
                    os("-q"),
                    os("-fast2"),
                    os("-x"),
                    os("FileName"),
                    os("-x"),
                    os("Directory"),
                    os("-x"),
                    os("FilePermissions"),
                    os("-x"),
                    os("FileModifyDate"),
                    os("-x"),
                    os("FileAccessDate"),
                    os("-x"),
                    os("FileInodeChangeDate"),
                    os("-x"),
                    os("ExifToolVersion"),
                    path,
                ],
            ),
            (
                "identify",
                vec![
                    os("-format"),
                    os(
                        "Format      %m\nGeometry    %w x %h\nDepth       %z-bit\nColorspace  %[colorspace]\nType        %[type]\nAlpha       %A\nResolution  %x x %y %U\nCompression %C\nQuality     %Q\nFrames      %n\n%[EXIF:*]",
                    ),
                    path,
                ],
            ),
        ]
    } else if has_extension(name, ".mp3 .flac .ogg .oga .opus .wav .m4a .aac .wma .aiff .mka .mp4 .mkv .webm .avi .mov .m4v .flv .wmv .mpg .mpeg .ts ") {
        vec![
            (
                "ffprobe",
                vec![
                    os("-v"),
                    os("error"),
                    os("-show_entries"),
                    os("format=format_long_name,duration,size,bit_rate:format_tags:stream=codec_type,codec_name,width,height,r_frame_rate,sample_rate,channels,bit_rate"),
                    os("-of"),
                    os("default=noprint_wrappers=1"),
                    path,
                ],
            ),
            ("mediainfo", vec![path]),
        ]
    } else if has_extension(name, ".pdf ") {
        vec![("pdfinfo", vec![path])]
    } else if has_extension(name, ".zip .tar .tgz .gz .xz .bz2 .zst .7z .rar .iso .cpio .deb .rpm .jar .apk ") {
        vec![("bsdtar", vec![os("-tvf"), path])]
    } else {
        Vec::new()
    };
    tries.into_iter().find_map(|(program, args)| {
        capture(program, &args, 16384, Duration::from_secs(3)).filter(|(out, status)| *status == 0 && !out.is_empty()).map(|(out, _)| out)
    })
}

/// The block about a file that is not text.
fn information(path: &Path, meta: &Metadata) -> Vec<u8> {
    let seen = |seconds: i64| sys::date_time(seconds, true);
    let mut rwx = *b"----------";
    for i in 0..9 {
        if meta.mode() & (0o400 >> i) != 0 {
            rwx[i + 1] = b"rwxrwxrwx"[i];
        }
    }
    let said = |args: &[&str]| {
        let mut args: Vec<&OsStr> = args.iter().map(OsStr::new).collect();
        args.push(path.as_os_str());
        capture("file", &args, 1024, Duration::from_secs(2)).map(|(out, _)| out)
    };
    let mime = String::from_utf8_lossy(&first_line(said(&["-b", "--mime-type"]).unwrap_or_default())).into_owned();
    let kind = said(&["-b"]).map_or_else(|| "?\n".into(), |out| String::from_utf8_lossy(&out).into_owned());
    let owner = sys::user_name(meta.uid()).unwrap_or_else(|| meta.uid().to_string());
    let group = sys::group_name(meta.gid()).unwrap_or_else(|| meta.gid().to_string());
    format!(
        "Size      {} ({} bytes)\nMode      {:03o}  {}\nOwner     {}:{}   Links {}   Inode {}\nModified  {}\nAccessed  {}\nChanged   {}\nMIME      {}\nType      {}",
        format::size(meta.size()),
        meta.size(),
        meta.mode() & 0o777,
        String::from_utf8_lossy(&rwx),
        owner,
        group,
        meta.nlink(),
        meta.ino(),
        seen(meta.mtime()),
        seen(meta.atime()),
        seen(meta.ctime()),
        mime,
        kind
    )
    .into_bytes()
}

/// The rows of a tree under a directory, with what it has not shown: `full` when it stopped at a limit or at the end of
/// the pane.
struct Tree {
    rows: Vec<String>,
    max: usize,
    dirs: usize,
    full: bool,
    hidden: bool,
}

fn walk(tree: &mut Tree, dir: &Path, depth: i64, deepest: i64, prefix: &str) {
    if tree.dirs >= TREE_DIRS {
        tree.full = true;
        return;
    }
    tree.dirs += 1;
    let Ok(read) = fs::read_dir(dir) else { return };
    let mut names: Vec<(Vec<u8>, bool)> = Vec::new();
    for entry in read.flatten() {
        let name = entry.file_name();
        let bytes = name.as_bytes();
        if bytes.first() == Some(&b'.') && (!tree.hidden || bytes.len() == 1 || bytes == b"..") {
            continue;
        }
        if names.len() == TREE_NAMES {
            tree.full = true;
            break;
        }
        names.push((bytes.to_vec(), entry.file_type().is_ok_and(|t| t.is_dir())));
    }
    // directories first, then by the bytes of the name
    names.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    let count = names.len();
    for (i, (name, is_dir)) in names.into_iter().enumerate() {
        let last = i + 1 == count;
        if tree.rows.len() >= tree.max {
            tree.full = true;
            break;
        }
        let line = format!("{prefix}{}{}{}", if last { "`-- " } else { "|-- " }, String::from_utf8_lossy(&name), if is_dir { "/" } else { "" });
        tree.rows.push(line);
        if is_dir && depth < deepest && !tree.full {
            let deeper = format!("{prefix}{}", if last { "    " } else { "|   " });
            walk(tree, &dir.join(OsStr::from_bytes(&name)), depth + 1, deepest, &deeper);
        }
    }
}

/// The depth of the trees, from `NNN_TREE_DEPTH` as `atoi` reads it.
fn tree_depth() -> i64 {
    let Some(text) = std::env::var("NNN_TREE_DEPTH").ok() else { return TREE_DEPTH };
    let text = text.trim_start();
    let (sign, digits) = match text.strip_prefix('-') {
        Some(rest) => (-1, rest),
        None => (1, text.strip_prefix('+').unwrap_or(text)),
    };
    let number = digits.bytes().take_while(u8::is_ascii_digit).fold(0i64, |n, d| n.saturating_mul(10).saturating_add(i64::from(d - b'0')));
    (sign * number).clamp(1, 16)
}

/// Draws the border and what the hovered entry holds, over the right half.
pub fn draw(grid: &mut Grid, app: &mut App, shown: isize) {
    if !app.preview || app.listed == 0 {
        return;
    }
    let Some((border, width)) = layout(grid.columns) else { return };
    let column = border + 2;
    let dim = Style::default().dim();
    for row in 0..shown - 1 {
        grid.put(row, border, "\u{2502}", dim);
    }
    let maxrows = shown - 2;
    let Some(entry) = app.hovered() else { return };
    let (path, name) = (app.path_of(entry), entry.name_bytes().to_vec());
    let put = |grid: &mut Grid, rows: Vec<(isize, Vec<u8>)>| {
        for (row, text) in rows {
            grid.put(row, column, &String::from_utf8_lossy(&text), Style::default());
        }
    };
    let Ok(mut meta) = fs::symlink_metadata(&path) else { return };

    if meta.is_dir() {
        let mut tree = Tree { rows: Vec::new(), max: (maxrows - 2).max(0) as usize, dirs: 0, full: false, hidden: app.shown.hidden };
        grid.put(1, column, "[directory]", Style::default());
        walk(&mut tree, &path, 1, tree_depth(), "");
        for (i, line) in tree.rows.iter().enumerate() {
            grid.put(2 + i as isize, column, cut(line, width), Style::default());
        }
        let after = 2 + tree.rows.len() as isize;
        if tree.full && after <= maxrows {
            grid.put(after, column, "...", Style::default());
        }
        return;
    }

    let mut row = 1;
    if meta.file_type().is_symlink() {
        if let Ok(target) = fs::read_link(&path) {
            let text = format!("-> {}", String::from_utf8_lossy(target.as_os_str().as_bytes()));
            grid.put(1, column, cut(&text, width), Style::default());
            row = 2;
        }
        match fs::metadata(&path) {
            Ok(m) if m.is_file() => meta = m,
            _ => return,
        }
    }
    if !meta.is_file() {
        return;
    }
    if meta.size() == 0 {
        grid.put(row, column, "[empty file]", Style::default());
        return;
    }

    // the last answer about this file
    if let Some(cached) = app.preview_cache.as_ref().filter(|c| c.path == path.as_os_str() && c.modified == meta.mtime() && c.size == meta.size()) {
        let (rows, next) = text_block(&cached.info, row, maxrows, width);
        put(grid, rows);
        if let Some(tool) = cached.tool.as_ref().filter(|_| next + 1 < maxrows) {
            put(grid, text_block(tool, next + 1, maxrows, width).0);
        }
        return;
    }
    // keys wait: only a mark for the file now; the next draw, when the keyboard is idle, has the preview
    if app.keys_waiting {
        grid.put(row, column, "[...]", Style::default());
        return;
    }

    if !is_text(&path) {
        let info = information(&path, &meta);
        let tool = tool_report(&name, &path);
        let (rows, next) = text_block(&info, row, maxrows, width);
        put(grid, rows);
        if let Some(tool) = tool.as_ref().filter(|_| next + 1 < maxrows) {
            put(grid, text_block(tool, next + 1, maxrows, width).0);
        }
        app.preview_cache = Some(Cached { path: path.into_os_string(), modified: meta.mtime(), size: meta.size(), info, tool });
        return;
    }

    let mut text = Vec::new();
    if File::open(&path).and_then(|f| f.take(TEXT_BYTES as u64).read_to_end(&mut text)).is_ok() {
        put(grid, text_block(&text, row, maxrows, width).0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(text: &[u8], width: usize) -> Vec<String> {
        text_block(text, 1, 100, width).0.into_iter().map(|(_, t)| String::from_utf8_lossy(&t).into_owned()).collect()
    }

    #[test]
    fn the_pane_needs_a_wide_screen() {
        assert_eq!(layout(80), Some((40, 37)));
        assert_eq!(layout(49), None);
        assert_eq!(list_columns(true, 80), 40);
        assert_eq!(list_columns(true, 48), 48);
        assert_eq!(list_columns(false, 80), 80);
    }

    #[test]
    fn text_loses_its_controls_and_wraps() {
        assert_eq!(rows(b"a\tb\n\nc", 10), ["a b", "", "c"]);
        assert_eq!(rows(b"\x1b[31mred\x1b[0m ok", 10), ["red ok"]);
        assert_eq!(rows(b"abcdefgh", 3), ["abc", "def", "gh"]);
        // a two-byte letter is not cut in half
        assert_eq!(rows("aaé".as_bytes(), 3), ["aa", "é"]);
        // the text ends at a NUL, and rows end at the last row
        assert_eq!(rows(b"x\0y", 5), ["x"]);
        assert_eq!(text_block(b"1\n2\n3\n4", 1, 3, 5).0.len(), 2);
    }

    #[test]
    fn extensions_are_looked_up_without_case() {
        assert!(has_extension(b"A.PNG", ".png .jpg "));
        assert!(!has_extension(b"png", ".png "));
        assert!(!has_extension(b"a.pngs", ".png "));
        assert!(!has_extension(b"a.verylongext", ".verylongext "));
    }

    #[test]
    fn binary_files_are_not_text() {
        let dir = std::env::temp_dir().join(format!("nnn-preview-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let (text, elf, nul, bell) = (dir.join("t"), dir.join("e"), dir.join("n"), dir.join("b"));
        fs::write(&text, "hello\n\tworld\r\n").unwrap();
        fs::write(&elf, b"\x7fELF....").unwrap();
        fs::write(&nul, b"ab\0cd").unwrap();
        fs::write(&bell, b"ab\x07cd").unwrap();
        assert!(is_text(&text));
        assert!(!is_text(&elf) && !is_text(&nul) && !is_text(&bell));
        assert!(!is_text(&dir.join("missing")));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_program_is_captured_with_its_status() {
        let (out, status) = capture("sh", &[OsStr::new("-c"), OsStr::new("echo out; echo err >&2; exit 3")], 100, Duration::from_secs(2)).unwrap();
        assert_eq!((String::from_utf8_lossy(&out).into_owned(), status), ("out\nerr\n".to_string(), 3));
        assert_eq!(capture("no-such-program-here", &[], 100, Duration::from_secs(1)), Some((Vec::new(), 127)));
        let (_, status) = capture("sleep", &[OsStr::new("5")], 100, Duration::from_millis(100)).unwrap();
        assert_eq!(status, 124);
        let (out, _) = capture("sh", &[OsStr::new("-c"), OsStr::new("yes")], 10, Duration::from_secs(2)).unwrap();
        assert_eq!(out.len(), 10);
    }
}
