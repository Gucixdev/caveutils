//! The terminal: `/dev/tty` in raw mode, its size, waiting for it and for the other threads at once, and the signals.
//! The few calls into the C library that this takes are declared here.

use std::ffi::{c_int, c_ulong, c_void};
use std::fs::{File, OpenOptions};
use std::io::{self, ErrorKind, Read, Write};
use std::os::fd::{AsRawFd, IntoRawFd};
use std::os::unix::net::UnixStream;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

/// `struct termios`, which is only ever handed back to the library; 60 bytes in glibc, 60 in musl.
#[repr(C, align(8))]
#[derive(Clone, Copy)]
struct Termios([u8; 256]);

#[repr(C)]
struct WindowSize {
    rows: u16,
    columns: u16,
    width: u16,
    height: u16,
}

#[repr(C)]
struct PollFd {
    fd: c_int,
    events: i16,
    revents: i16,
}

const TIOCGWINSZ: c_ulong = 0x5413;
const POLLIN: i16 = 1;
const TCSANOW: c_int = 0;
const SIGHUP: c_int = 1;
const SIGINT: c_int = 2;
const SIGKILL: c_int = 9;
const SIGTERM: c_int = 15;
const SIGWINCH: c_int = 28;

unsafe extern "C" {
    fn tcgetattr(fd: c_int, termios: *mut Termios) -> c_int;
    fn tcsetattr(fd: c_int, actions: c_int, termios: *const Termios) -> c_int;
    fn cfmakeraw(termios: *mut Termios);
    fn ioctl(fd: c_int, request: c_ulong, ...) -> c_int;
    fn poll(fds: *mut PollFd, count: c_ulong, timeout: c_int) -> c_int;
    fn signal(number: c_int, handler: usize) -> usize;
    fn kill(process: c_int, number: c_int) -> c_int;
    fn write(fd: c_int, bytes: *const c_void, count: usize) -> isize;
}

static RESIZED: AtomicBool = AtomicBool::new(false);
static STOPPED: AtomicBool = AtomicBool::new(false);
/// Set while a command has the terminal: ctrl-c is then meant for it.
static LENT: AtomicBool = AtomicBool::new(false);
static WAKE_FD: AtomicI32 = AtomicI32::new(-1);
/// What a panic has to put back: the tty and its modes, and the text that undoes what was switched on.
static ON_PANIC: OnceLock<(c_int, Termios)> = OnceLock::new();
static UNDO: Mutex<Vec<u8>> = Mutex::new(Vec::new());

extern "C" fn on_signal(number: c_int) {
    if number == SIGWINCH {
        RESIZED.store(true, Ordering::Relaxed);
    } else if number != SIGINT || !LENT.load(Ordering::Relaxed) {
        STOPPED.store(true, Ordering::Relaxed);
    }
    // SAFETY: write is safe to call from a signal handler; the descriptor stays open for the life of the process.
    unsafe {
        write(WAKE_FD.load(Ordering::Relaxed), b"s".as_ptr().cast(), 1);
    }
}

/// Whether the terminal changed its size since the last call.
pub fn resized() -> bool {
    RESIZED.swap(false, Ordering::Relaxed)
}

/// Whether a command has the terminal from now on.
pub fn lend(lent: bool) {
    LENT.store(lent, Ordering::Relaxed);
}

/// Whether the process was told to end.
pub fn stopped() -> bool {
    STOPPED.load(Ordering::Relaxed)
}

/// Kills a command started in a process group of its own, with everything it started.
pub fn kill_group(leader: u32) {
    // SAFETY: kill takes no pointers; a negative number names the group of a child not yet waited for.
    unsafe {
        kill(-(leader as c_int), SIGKILL);
    }
}

/// Whether a read would not block, within so many milliseconds.
pub fn readable(fd: c_int, millis: c_int) -> bool {
    let mut fds = [PollFd { fd, events: POLLIN, revents: 0 }];
    // SAFETY: fds is an array of one struct pollfd.
    unsafe { poll(fds.as_mut_ptr(), 1, millis) > 0 }
}

/// Ends a wait of the main thread from another thread.
pub struct Waker(UnixStream);

impl Waker {
    pub fn wake(&self) {
        // a full pipe means that a wake-up is waiting already
        let _ = (&self.0).write(b"w");
    }
    pub fn try_clone(&self) -> io::Result<Waker> {
        self.0.try_clone().map(Waker)
    }
}

pub struct Tty {
    file: File,
    wake: UnixStream,
    saved: Termios,
    /// Undoes what `switch` switched on.
    leave: Vec<u8>,
    raw: bool,
}

impl Tty {
    /// Opens the terminal without changing it, and catches the signals.
    pub fn open() -> io::Result<(Tty, Waker)> {
        let file = OpenOptions::new().read(true).write(true).open("/dev/tty")?;
        let mut saved = Termios([0; 256]);
        // SAFETY: the buffer is larger than any struct termios.
        if unsafe { tcgetattr(file.as_raw_fd(), &mut saved) } != 0 {
            return Err(io::Error::last_os_error());
        }
        let (wake, waker) = UnixStream::pair()?;
        wake.set_nonblocking(true)?;
        waker.set_nonblocking(true)?;
        WAKE_FD.store(waker.try_clone()?.into_raw_fd(), Ordering::Relaxed);
        for number in [SIGWINCH, SIGINT, SIGTERM, SIGHUP] {
            // SAFETY: the handler only touches atomics and calls write.
            unsafe {
                signal(number, on_signal as extern "C" fn(c_int) as usize);
            }
        }
        Ok((Tty { file, wake, saved, leave: Vec::new(), raw: false }, Waker(waker)))
    }

    /// Raw mode. The terminal is given back by `restore`, by dropping this, or by a panic.
    pub fn raw(&mut self) -> io::Result<()> {
        let fd = self.file.as_raw_fd();
        let mut raw = self.saved;
        // SAFETY: raw is a copy of what tcgetattr filled in.
        unsafe {
            cfmakeraw(&mut raw);
            if tcsetattr(fd, TCSANOW, &raw) != 0 {
                return Err(io::Error::last_os_error());
            }
        }
        self.raw = true;
        if ON_PANIC.set((fd, self.saved)).is_ok() {
            let report = std::panic::take_hook();
            std::panic::set_hook(Box::new(move |info| {
                if let (Some((fd, saved)), Ok(undo)) = (ON_PANIC.get(), UNDO.try_lock()) {
                    // SAFETY: the same calls as in `restore`.
                    unsafe {
                        write(*fd, undo.as_ptr().cast(), undo.len());
                        tcsetattr(*fd, TCSANOW, saved);
                    }
                }
                report(info);
            }));
        }
        Ok(())
    }

    /// Sends `on`; `off` will be sent when the terminal is given back, before what undoes earlier calls.
    pub fn switch(&mut self, on: &[u8], off: &[u8]) -> io::Result<()> {
        self.leave.splice(0..0, off.iter().copied());
        if let Ok(mut undo) = UNDO.lock() {
            undo.clone_from(&self.leave);
        }
        self.send(on)
    }

    pub fn restore(&mut self) {
        if !self.raw {
            return;
        }
        self.raw = false;
        let leave = std::mem::take(&mut self.leave);
        let _ = self.send(&leave);
        // SAFETY: saved is what tcgetattr filled in.
        unsafe {
            tcsetattr(self.file.as_raw_fd(), TCSANOW, &self.saved);
        }
    }

    /// Another descriptor of the terminal, as the input or output of a command.
    pub fn handle(&self) -> io::Result<File> {
        self.file.try_clone()
    }

    pub fn send(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.file.write_all(bytes)
    }

    /// Rows and columns.
    pub fn size(&self) -> (usize, usize) {
        let mut size = WindowSize { rows: 0, columns: 0, width: 0, height: 0 };
        // SAFETY: TIOCGWINSZ writes one struct winsize.
        let failed = unsafe { ioctl(self.file.as_raw_fd(), TIOCGWINSZ, &mut size as *mut WindowSize) } != 0;
        if failed || size.rows == 0 || size.columns == 0 { (24, 80) } else { (size.rows as usize, size.columns as usize) }
    }

    /// Waits for typing or for a wake-up and appends what was typed to `input`.
    pub fn wait(&mut self, timeout: Option<Duration>, input: &mut Vec<u8>) -> io::Result<()> {
        let mut fds =
            [PollFd { fd: self.file.as_raw_fd(), events: POLLIN, revents: 0 }, PollFd { fd: self.wake.as_raw_fd(), events: POLLIN, revents: 0 }];
        let millis = timeout.map_or(-1, |t| t.as_micros().div_ceil(1000).min(60_000) as c_int);
        // SAFETY: fds is an array of two struct pollfd.
        if unsafe { poll(fds.as_mut_ptr(), 2, millis) } < 0 {
            let error = io::Error::last_os_error();
            return if error.kind() == ErrorKind::Interrupted { Ok(()) } else { Err(error) };
        }
        let mut buf = [0; 4096];
        if fds[1].revents != 0 {
            while matches!(self.wake.read(&mut buf), Ok(n) if n > 0) {}
        }
        if fds[0].revents != 0 {
            let n = self.file.read(&mut buf)?;
            if n == 0 {
                return Err(io::Error::new(ErrorKind::UnexpectedEof, "the terminal is gone"));
            }
            input.extend_from_slice(&buf[..n]);
        }
        Ok(())
    }
}

impl Drop for Tty {
    fn drop(&mut self) {
        self.restore();
    }
}
