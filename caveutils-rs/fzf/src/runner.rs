//! The command of the preview: run on a thread of its own, its output handed over in pieces while it runs, and killed
//! when another one is wanted. Ported from the previewer of the original.

use std::ffi::OsString;
use std::io::{self, Read};
use std::os::unix::ffi::OsStringExt;
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crate::term::{self, Waker};

/// How often the output of a command that still runs is shown.
const TICK: Duration = Duration::from_millis(100);
/// After this time without anything new on the screen, the preview says that it is loading.
const DELAY: Duration = Duration::from_millis(500);
/// A command that has shown nothing yet gets this long to finish before it is killed for the next one.
const GRACE: Duration = Duration::from_millis(500);
const CLEAR: &[u8] = b"\x1b[2J";

/// A command to run, with its placeholders filled in.
pub struct Job {
    pub command: Vec<u8>,
    /// Removed when the command is done with.
    pub files: Vec<PathBuf>,
    pub env: Vec<(&'static str, OsString)>,
    /// The line to show first.
    pub offset: usize,
}

pub enum Event {
    Output {
        /// Of the content: another one replaces what was there.
        version: u64,
        /// The lines that came since the last time.
        lines: Vec<Vec<u8>>,
        offset: Option<usize>,
        /// How far the spinner has turned, while the command runs.
        spinner: Option<usize>,
    },
    /// The command has been running for a while.
    Delayed(u64),
}

enum Message {
    /// None: nothing to show, the preview is emptied.
    Run(Option<Job>),
    Read(u64, Vec<u8>),
    End(u64),
    Quit,
}

pub struct Runner {
    to: Sender<Message>,
    pub events: Receiver<Event>,
    thread: Option<JoinHandle<()>>,
}

impl Runner {
    pub fn start(shell: Vec<String>, waker: Waker) -> Runner {
        let (to, messages) = mpsc::channel();
        let (events_to, events) = mpsc::channel();
        let back = to.clone();
        let worker = Worker { shell, back, events: events_to, waker, version: 0, reader: 0 };
        let thread = thread::spawn(move || worker.work(messages));
        Runner { to, events, thread: Some(thread) }
    }

    pub fn run(&self, job: Option<Job>) {
        let _ = self.to.send(Message::Run(job));
    }
}

impl Drop for Runner {
    /// Kills what runs and removes its files.
    fn drop(&mut self) {
        let _ = self.to.send(Message::Quit);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn discard(files: &[PathBuf]) {
    for file in files {
        // our own temporary files, made for this one command
        let _ = std::fs::remove_file(file);
    }
}

struct Running {
    child: Child,
    reader: u64,
    files: Vec<PathBuf>,
    /// The beginning of a line whose end has not come yet.
    partial: Vec<u8>,
    fresh: Vec<Vec<u8>>,
    lines: usize,
    version: u64,
    offset: Option<usize>,
    wanted: usize,
    next_tick: Instant,
    ticks: usize,
    delayed_at: Option<Instant>,
    kill_at: Option<Instant>,
    shown: bool,
    ended: bool,
}

impl Running {
    fn stop(mut self) {
        term::kill_group(self.child.id());
        let _ = self.child.wait();
        discard(&self.files);
    }
}

struct Worker {
    shell: Vec<String>,
    back: Sender<Message>,
    events: Sender<Event>,
    waker: Waker,
    version: u64,
    reader: u64,
}

impl Worker {
    fn send(&self, event: Event) {
        if self.events.send(event).is_ok() {
            self.waker.wake();
        }
    }

    fn spawn(&mut self, command: Vec<u8>, env: Vec<(&'static str, OsString)>) -> io::Result<(Child, u64)> {
        let (mut output, input) = io::pipe()?;
        let child = {
            let mut shell = Command::new(&self.shell[0]);
            shell.args(&self.shell[1..]).arg(OsString::from_vec(command)).envs(env).process_group(0);
            shell.stdin(Stdio::null()).stdout(input.try_clone()?).stderr(input);
            // dropping it closes our copies of the writing end
            shell.spawn()?
        };
        self.reader += 1;
        let (id, back) = (self.reader, self.back.clone());
        thread::spawn(move || {
            let mut buffer = vec![0; 64 * 1024];
            loop {
                match output.read(&mut buffer) {
                    Ok(0) => break,
                    Ok(n) => {
                        if back.send(Message::Read(id, buffer[..n].to_vec())).is_err() {
                            return;
                        }
                    }
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                    Err(_) => break,
                }
            }
            let _ = back.send(Message::End(id));
        });
        Ok((child, id))
    }

    fn begin(&mut self, job: Option<Job>) -> Option<Running> {
        self.version += 1;
        let version = self.version;
        let Some(job) = job else {
            self.send(Event::Output { version, lines: Vec::new(), offset: None, spinner: None });
            return None;
        };
        match self.spawn(job.command, job.env) {
            Ok((child, reader)) => {
                let now = Instant::now();
                Some(Running {
                    child,
                    reader,
                    files: job.files,
                    partial: Vec::new(),
                    fresh: Vec::new(),
                    lines: 0,
                    version,
                    offset: Some(job.offset),
                    wanted: job.offset,
                    next_tick: now + TICK,
                    ticks: 0,
                    delayed_at: Some(now + DELAY),
                    kill_at: None,
                    shown: false,
                    ended: false,
                })
            }
            Err(e) => {
                discard(&job.files);
                self.send(Event::Output { version, lines: vec![e.to_string().into_bytes()], offset: Some(0), spinner: None });
                None
            }
        }
    }

    fn line(&mut self, running: &mut Running, mut line: Vec<u8>) {
        if let Some(at) = line.windows(CLEAR.len()).position(|w| w == CLEAR) {
            line.drain(..at + CLEAR.len());
            self.version += 1;
            running.version = self.version;
            running.fresh.clear();
            running.lines = 0;
            running.offset = Some(0);
            if line.is_empty() {
                return;
            }
        }
        running.fresh.push(line);
        running.lines += 1;
    }

    fn read(&mut self, running: &mut Running, bytes: &[u8]) {
        let mut rest = bytes;
        while let Some(end) = rest.iter().position(|&b| b == b'\n') {
            let mut line = std::mem::take(&mut running.partial);
            line.extend_from_slice(&rest[..end]);
            rest = &rest[end + 1..];
            self.line(running, line);
        }
        running.partial.extend_from_slice(rest);
    }

    fn publish(&self, running: &mut Running, spinner: Option<usize>) {
        let lines = std::mem::take(&mut running.fresh);
        self.send(Event::Output { version: running.version, lines, offset: running.offset.take(), spinner });
        running.shown = true;
    }

    /// What is due by now: a picture of a command that still runs, the note that it takes long.
    fn clock(&self, running: &mut Running) {
        let now = Instant::now();
        if !running.ended && now >= running.next_tick {
            running.next_tick = now + TICK;
            if running.lines > 0 && running.lines >= running.wanted {
                // the first time round is skipped, so that a quick command is shown once
                if running.ticks > 0 {
                    self.publish(running, Some(running.ticks - 1));
                }
                running.ticks += 1;
            }
        }
        if running.delayed_at.is_some_and(|at| now >= at) {
            running.delayed_at = None;
            if !running.ended {
                self.send(Event::Delayed(running.version));
            }
        }
    }

    fn work(mut self, messages: Receiver<Message>) {
        let mut current: Option<Running> = None;
        let mut next: Option<Option<Job>> = None;
        loop {
            if current.is_none() {
                if let Some(job) = next.take() {
                    current = self.begin(job);
                }
            }
            let message = match &current {
                None => messages.recv().map_err(|_| RecvTimeoutError::Disconnected),
                Some(running) => {
                    let due = if running.ended {
                        // the output is closed, the command still runs
                        Instant::now() + Duration::from_millis(10)
                    } else {
                        running.delayed_at.map_or(running.next_tick, |at| at.min(running.next_tick))
                    };
                    let due = running.kill_at.map_or(due, |at| at.min(due));
                    messages.recv_timeout(due.saturating_duration_since(Instant::now()))
                }
            };
            match message {
                Ok(Message::Run(job)) => {
                    if let Some(Some(unstarted)) = next.replace(job) {
                        discard(&unstarted.files);
                    }
                    if let Some(running) = &mut current {
                        let grace = if running.shown { Duration::ZERO } else { GRACE };
                        running.kill_at.get_or_insert(Instant::now() + grace);
                    }
                }
                Ok(Message::Read(id, bytes)) => {
                    if let Some(running) = current.as_mut().filter(|r| r.reader == id) {
                        self.read(running, &bytes);
                    }
                }
                Ok(Message::End(id)) => {
                    if let Some(running) = current.as_mut().filter(|r| r.reader == id) {
                        if !running.partial.is_empty() {
                            let line = std::mem::take(&mut running.partial);
                            self.line(running, line);
                        }
                        running.ended = true;
                        self.publish(running, None);
                    }
                }
                Ok(Message::Quit) | Err(RecvTimeoutError::Disconnected) => {
                    if let Some(running) = current.take() {
                        running.stop();
                    }
                    if let Some(Some(unstarted)) = next.take() {
                        discard(&unstarted.files);
                    }
                    return;
                }
                Err(RecvTimeoutError::Timeout) => {}
            }
            if let Some(running) = &mut current {
                self.clock(running);
                if running.ended && matches!(running.child.try_wait(), Ok(Some(_)) | Err(_)) {
                    discard(&running.files);
                    current = None;
                } else if running.kill_at.is_some_and(|at| Instant::now() >= at) {
                    if let Some(running) = current.take() {
                        running.stop();
                    }
                }
            }
        }
    }
}
