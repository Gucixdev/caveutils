//! The calls into the C library: the locale, the order of names, numbers at their start, case, regular expressions,
//! local time, free space and the text of an error.

use std::ffi::{CStr, CString, c_char, c_int, c_long, c_longlong};
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

/// `struct tm` of glibc and musl.
#[repr(C)]
struct Tm {
    sec: c_int,
    min: c_int,
    hour: c_int,
    mday: c_int,
    mon: c_int,
    year: c_int,
    wday: c_int,
    yday: c_int,
    isdst: c_int,
    gmtoff: c_long,
    zone: *const c_char,
}

const LC_ALL: c_int = 6;
const REG_EXTENDED: c_int = 1;
const REG_ICASE: c_int = 2;
const REG_NOSUB: c_int = 8;

unsafe extern "C" {
    fn setlocale(category: c_int, locale: *const c_char) -> *const c_char;
    fn strcoll(a: *const c_char, b: *const c_char) -> c_int;
    fn strtoll(text: *const c_char, end: *mut *const c_char, base: c_int) -> c_longlong;
    fn localtime_r(time: *const c_long, out: *mut Tm) -> *mut Tm;
    fn strftime(out: *mut u8, size: usize, format: *const c_char, tm: *const Tm) -> usize;
    fn time(out: *mut c_long) -> c_long;
    fn statvfs(path: *const c_char, out: *mut [u64; 32]) -> c_int;
    fn strerror(number: c_int) -> *const c_char;
    // struct passwd and struct group both begin with the name
    fn getpwuid(uid: u32) -> *const *const c_char;
    fn getgrgid(gid: u32) -> *const *const c_char;
    fn strcasestr(text: *const c_char, part: *const c_char) -> *const c_char;
    fn towlower(c: u32) -> u32;
    fn regcomp(out: *mut [u64; 32], pattern: *const c_char, flags: c_int) -> c_int;
    fn regexec(pattern: *const [u64; 32], text: *const c_char, matches: usize, out: *mut u8, flags: c_int) -> c_int;
    fn regfree(pattern: *mut [u64; 32]);
}

/// Where `part` is in `text` when case does not count.
pub fn find_any_case(text: &CStr, part: &CStr) -> Option<usize> {
    // SAFETY: both are C strings; what is returned is null or points into `text`.
    let found = unsafe { strcasestr(text.as_ptr(), part.as_ptr()) };
    (!found.is_null()).then(|| found as usize - text.as_ptr() as usize)
}

pub fn lower(c: char) -> char {
    // SAFETY: any number may be asked about.
    char::from_u32(unsafe { towlower(c.into()) }).unwrap_or(c)
}

/// A compiled extended regular expression of the C library.
pub struct Pattern(
    /// Longer than any `regex_t`. Boxed: it is not moved once compiled.
    Box<[u64; 32]>,
);

impl Pattern {
    pub fn new(text: &CStr, exact_case: bool) -> Option<Pattern> {
        let mut compiled = Box::new([0u64; 32]);
        let flags = REG_EXTENDED | REG_NOSUB | if exact_case { 0 } else { REG_ICASE };
        // SAFETY: the room is larger than a regex_t and the text is a C string.
        (unsafe { regcomp(&mut *compiled, text.as_ptr(), flags) } == 0).then(|| Pattern(compiled))
    }

    pub fn matches(&self, text: &CStr) -> bool {
        // SAFETY: the pattern was compiled; no positions are asked for.
        unsafe { regexec(&*self.0, text.as_ptr(), 0, std::ptr::null_mut(), 0) == 0 }
    }
}

impl Drop for Pattern {
    fn drop(&mut self) {
        // SAFETY: compiled, and freed this once.
        unsafe { regfree(&mut *self.0) }
    }
}

/// Takes the locale of the environment, for the order of names and the names of months.
pub fn use_locale() {
    // SAFETY: the empty string is a valid locale name; called before any thread is started.
    unsafe {
        setlocale(LC_ALL, c"".as_ptr());
    }
}

/// The order of two names as nnn has it: names that start with a number come first, by that number; the rest, and equal
/// numbers, as the locale collates them.
pub fn compare_names(a: &CStr, b: &CStr) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    let number = |s: &CStr| {
        let mut end = s.as_ptr();
        // SAFETY: s is a C string and end is left pointing into it.
        let value = unsafe { strtoll(s.as_ptr(), &mut end, 10) };
        (end != s.as_ptr()).then_some(value)
    };
    match (number(a), number(b)) {
        (Some(x), Some(y)) if x != y => return x.cmp(&y),
        (Some(_), None) => return Ordering::Less,
        (None, Some(_)) => return Ordering::Greater,
        _ => {}
    }
    // SAFETY: both are C strings.
    unsafe { strcoll(a.as_ptr(), b.as_ptr()) }.cmp(&0)
}

pub fn now() -> i64 {
    // SAFETY: a null pointer means that the time is only returned.
    unsafe { time(std::ptr::null_mut()) as i64 }
}

fn local(seconds: i64) -> Tm {
    let seconds = seconds as c_long;
    let mut tm = Tm { sec: 0, min: 0, hour: 0, mday: 1, mon: 0, year: 70, wday: 0, yday: 0, isdst: 0, gmtoff: 0, zone: std::ptr::null() };
    // SAFETY: both point to values of the right types; a time that cannot be converted leaves `tm` as it was.
    unsafe {
        localtime_r(&seconds, &mut tm);
    }
    tm
}

/// The name of a user, or of a group, as the system knows it.
fn account(found: *const *const c_char) -> Option<String> {
    // SAFETY: a result of getpwuid or getgrgid is null or points to a struct that starts with a pointer to the name,
    // which is null or a C string, and nothing else calls them meanwhile.
    unsafe {
        let name = if found.is_null() { return None } else { *found };
        (!name.is_null()).then(|| CStr::from_ptr(name).to_string_lossy().into_owned())
    }
}

pub fn user_name(uid: u32) -> Option<String> {
    // SAFETY: getpwuid takes a number.
    account(unsafe { getpwuid(uid) })
}

pub fn group_name(gid: u32) -> Option<String> {
    // SAFETY: getgrgid takes a number.
    account(unsafe { getgrgid(gid) })
}

/// `2023-11-14 22:13`, with the seconds when asked for.
pub fn date_time(seconds: i64, with_seconds: bool) -> String {
    let t = local(seconds);
    let mut text = format!("{}-{:02}-{:02} {:02}:{:02}", t.year + 1900, t.mon + 1, t.mday, t.hour, t.min);
    if with_seconds {
        text += &format!(":{:02}", t.sec);
    }
    text
}

/// The hour and minute, and the day and month in the words of the locale.
pub fn clock_and_day(seconds: i64) -> (String, String) {
    let t = local(seconds);
    let mut day = [0u8; 48];
    // SAFETY: the buffer and its size belong together and the format is a C string.
    let n = unsafe { strftime(day.as_mut_ptr(), day.len(), c"%d %b".as_ptr(), &t) };
    (format!("{:02}:{:02}", t.hour, t.min), String::from_utf8_lossy(&day[..n]).into_owned())
}

/// The bytes a user may still write on the filesystem of `path`.
pub fn free_space(path: &Path) -> Option<u64> {
    let path = CString::new(path.as_os_str().as_bytes()).ok()?;
    // longer than any struct statvfs; the second field is the block size, the fifth the free blocks
    let mut out = [0u64; 32];
    // SAFETY: path is a C string and out is larger than what is written.
    (unsafe { statvfs(path.as_ptr(), &mut out) } == 0).then(|| out[4].saturating_mul(out[1]))
}

/// What the C library says about an error, without the number Rust adds.
pub fn error_text(error: &io::Error) -> String {
    match error.raw_os_error() {
        // SAFETY: strerror returns a string that stays until the next call; it is copied at once.
        Some(number) => unsafe { CStr::from_ptr(strerror(number)) }.to_string_lossy().into_owned(),
        None => error.to_string(),
    }
}
