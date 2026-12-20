# feet: architecture

A terminal emulator and a terminal multiplexer in one program. Rust, Linux, Wayland, MIT.
Inspired by foot, kitty, Terminator and tmux. The original wishes are in `readme` and in `todo` at the root of
finedistro (`../../todo` from here).

The point of feet: **what you could scroll back to is still there tomorrow**, also after the window was closed or the
computer was switched off, unless you cleared it.

In order of importance:

1. Saved sessions: after a restart you see what you were just doing. Above all the last few commands and their output
   must be there; a very long history matters less. (The shell keeps its own command history; that is not feet's job.)
2. Clean splits into panes, as in Terminator.
3. Sessions you can detach from and attach to, as in tmux.

Tabs matter much less than splits.

## Clean room

feet is written from this document and from public specifications only: ECMA-48, xterm's control sequence
documentation, the DEC ANSI parser state diagram at vt100.net, and the Linux man pages. Do not open, fetch or copy the
source of any other terminal or multiplexer. This holds above all for GPL ones.

## One program, two processes

One binary, `feet`.

- **Server**: owns the PTYs, parses their output, keeps the grids and writes state to disk. Started on demand.
- **Client**: shows a session and sends input. It talks to the server over a Unix socket in `$XDG_RUNTIME_DIR/feet/`
  (directory mode 0700).

Closing the client leaves the server and the programs running. The user sees one program; the split is what makes
detach and attach possible.

## What survives what

| event | history, screen, layout, directories | running programs |
|---|---|---|
| window closed, detach | yes | yes, they keep running |
| server crashes or is killed | yes | no |
| reboot or normal power off | yes | no |
| power cut | all but about the last second | no |

feet does not resume running programs. After a restart each pane shows its old history, then a dim line
`── restored YYYY-MM-DD HH:MM ──`, then a new `$SHELL` in the saved directory (`$HOME` if that directory is gone).
It never runs a saved command again by itself.

Nothing may depend on a shutdown hook: state is written while the terminal runs.

## What clearing means

The history on disk is exactly what you could scroll back to.

| sequence | sent by | effect |
|---|---|---|
| `CSI 3 J` | `clear` | erase the scrollback, in memory and on disk |
| `CSI 2 J` | `clear -x`, Ctrl+L in bash, and as one step of `clear` | erase the screen only; the scrollback stays, as in xterm |
| `ESC c` (full reset) | `reset` | reset the terminal state; the history stays |
| alternate screen (`?1049`) | vim, htop, less | never enters the history, never written to disk |

Checked with `TERM=xterm-256color` on 2026-11-29: `clear` sends `CSI H`, `CSI 2 J`, `CSI 3 J` in that order, and
`clear -x` sends only the first two. `clear -x` behaves the standard way (the user, 2026-11-29, taking back an earlier
wish that it erase the history). Rows that were only on the screen when it was erased do not enter the history.

Ctrl+L in bash writes the same `CSI H`, `CSI 2 J` as `clear -x` (checked on 2026-11-29 with bash 5.3.20 on a real PTY,
default emacs keys), so it keeps the history too.

Checked on a real PTY: `reset` and `tput reset` write `ESC c` and mode settings, with neither `CSI 2 J` nor
`CSI 3 J`, so the history stays. `ESC c` blanks the screen, and the rows that were on it do not enter the history.
`CSI 3 J` erases the history from the alternate screen too.

## Compaction

History that repeats itself should not take space. No model, only fixed rules, applied to what is stored and restored,
never to the live screen:

- trailing blank cells are not stored;
- three or more identical neighbouring rows (same text and style) are stored once with a count, and restored as the
  row followed by a dim `(repeated N times)`;
- neighbouring blank rows are stored as one with a count, and restored as a single blank row;
- a progress bar redrawn in place is already one row, because cells are stored and not bytes.

Only exact matches are merged: rows that differ in a single character stay apart. Compaction must not weaken "no row
is lost or shown twice" (row numbers count rows before compaction). The row limit applies to stored rows.

`N` counts all the rows of the run, and the note stands on its own line. Two identical rows come back as two. A row
that wraps into the next one differs from one that does not, and keeps its trailing blank cells, which are part of
the line. The note is made when history is shown; it is never stored. The screen snapshot is not compacted.

## On disk

`$XDG_STATE_HOME/feet/` (default `~/.local/state/feet/`). Directories 0700, files 0600.

```
sessions/<name>/lock                held by the feet that runs the session; a second one is refused
sessions/<name>/layout              the tree of splits and their sizes, pane ids, directory and title of each pane
sessions/<name>/panes/<id>/history.<n>   append-only segments: rows that scrolled off
sessions/<name>/panes/<id>/screen        snapshot of the visible primary grid
```

- Store **rows of cells** (text and style runs, plus a "wraps into the next row" flag), not the raw PTY bytes.
  Replaying raw output would run escape sequences again, grow without limit and keep what was cleared.
- Every file starts with a magic number and a format version. Every history record carries its length and a checksum.
  A torn or damaged tail is dropped at load; loading never panics and never refuses the whole session.
- `layout` and `screen` are replaced atomically: write a temporary file, `fsync`, rename, `fsync` the directory.
- History rows are written as they leave the screen. The screen snapshot is written at most every 200 ms while it
  changes, and at once after a clear. `fdatasync` runs at most once a second, and once when the output goes quiet.
- A segment is append-only but for the repeat count of its last record. The count is stored twice, each copy with its
  own checksum, and a new count overwrites the older copy, so a torn update leaves the count before it.
- Opening a session cuts the damaged tail off its last segment and removes segment files that have no good header of
  a known version.
- **No row is lost or shown twice.** History rows are numbered. A snapshot records the number of the next history row
  at the moment it was taken. At load, if the history goes further than that, that many rows are dropped from the top
  of the snapshot, because they are already in the history. The history rows are written before a newer snapshot.
  Two limits. The rule assumes that rows leave the screen at its top: if a program also inserted lines there in the
  200 ms before a crash, the old snapshot can be out of step by those lines. And the snapshot is synced every time,
  the history at most once a second, so after a power cut the snapshot can be the newer one, with a gap of up to about
  a second of output before it.
- A clear must reach the disk before anything that follows it, so cleared text cannot come back after a crash. It
  removes the snapshot and every history file, then syncs the directory.
- Limits per pane: 50 000 rows and 64 MiB; the oldest segment is removed first. A segment holds up to 5000 stored rows
  or about 4 MiB.

The history holds whatever was printed, including secrets. It is not encrypted, and the README must say so. Needed:
`feet wipe <session>` and a way to run a pane without persistence (`--no-persist`).

The current directory comes from `/proc/<pid>/cwd` of the PTY's foreground process group leader, so no shell setup is
needed. `OSC 7` is accepted too; M1 uses it only when `/proc` cannot tell. The directory is looked up twice a second.

## Terminal emulation

`TERM=xterm-256color` until feet has its own terminfo entry. Own parser; the only dependency of the core is `libc`.

- UTF-8 (invalid bytes become U+FFFD), wide and combining characters
- cursor movement and saving, erasing, inserting and deleting rows and characters, scroll regions, tab stops
- SGR attributes with 16, 256 and 24-bit colours
- modes: autowrap, cursor visibility, alternate screen 1049, bracketed paste 2004, mouse 1000, 1002 and 1006
- replies to DSR and primary DA
- OSC 0, 2 and 7
- unknown or oversized sequences are consumed and ignored; parameter and string buffers have fixed limits
- also, because `TERM=xterm-256color` promises them: insert mode, REP, the DEC line drawing set, soft reset, and the
  alternate screen modes 47, 1047 and 1048

Character widths come from a table made from Unicode 16.0. In M1 the replies are worked out and then dropped: the
terminal outside gets the same bytes and answers itself, and a second answer would be typed twice.

Output of a program is untrusted input. No sequence may run a command, write a file outside the store, or make the
terminal type text back that the program chose (no title or clipboard read-back).

## Modules

| file | holds | touches the system |
|---|---|---|
| `src/lib.rs`, `src/vt/mod.rs` | the library the binary and the tests share | no |
| `src/vt/parser.rs` | bytes to actions | no |
| `src/vt/width.rs` | the width of each character | no |
| `src/vt/grid.rs` | cells, rows, cursor, scrolling | no |
| `src/vt/term.rs` | applies actions; emits "row left the screen" and "history cleared" | no |
| `src/store.rs` | the files above | files |
| `src/pty.rs` | PTY, child process, size, directory; the terminal outside, signals, local time | system calls |
| `src/pane.rs` | one pane: program, grid and what is saved of it; the restore | yes |
| `src/server.rs` | the server of one session | yes |
| `src/client.rs` | finding or starting the server; the client in a terminal | yes |
| `src/runtime.rs` | the directory of sockets and locks | files, sockets |
| `src/proto.rs` | what client and server say to each other | no |
| `src/layout.rs` | the tree of splits | no |
| `src/scrollback.rs`, `src/search.rs` | the rows one can scroll back to; search | search reads files |
| `src/keys.rs`, `src/draw.rs` | prefix keys and drawing in a terminal | no |
| `src/config.rs` | theme and config file | files |
| `src/window/` | the Wayland window (feature `window`, on lazyUI-rs) | yes |
| `src/main.rs` | command line and the run loop | yes |

All `unsafe` is in `pty.rs`, the terminal calls included, each with a comment saying why it is sound.

## Milestones

**M1: the core and persistence, no window.** `feet run [--session NAME] [--no-persist] [-- CMD...]` runs one pane
inside the terminal you are already in: input goes to the PTY, the PTY's bytes go to your terminal unchanged, and the
same bytes feed feet's own grid, which writes the history. Starting a session again prints its history with colours,
then the restored line, then starts the shell. `feet wipe <name>` and `feet list` work. No server yet.

In M1 the session name defaults to `default`; a name is 1 to 64 of `A-Z a-z 0-9 . _ -` and does not start with `.` or
`-`. At a restore, the old screen and the restored line join the history. `--no-persist` neither reads nor writes saved
state. Nothing uses `$XDG_RUNTIME_DIR` before the server exists. In M1 rows stay as they were written: no rewrapping.
Since M3 a session with a server rewraps lines when the width changes; `feet run` does not.

**M2: the multiplexer.** Server and client over the socket, clean splits as in Terminator, detach and attach as in
tmux, key bindings for both; the split layout is saved and restored. No tabs here. The client still draws inside an
existing terminal, so everything can be tested without a window.

**M3: the window.** Own Wayland window drawn by the CPU, as `foot` does it; mouse, selection, clipboard, reflow on
resize. It is built on lazyUI-rs, the UI standard of the whole environment (the user, 2026-11-29): `wl/`,
`gui/raster`. The core keeps depending on `libc` only. Splits handled with the mouse as in Terminator.
"GPU" in the wish list means that programs in a pane can compute on it, not that feet draws with it (the user,
2026-11-29): feet runs them as ordinary processes and puts nothing between them and the devices.
After a restart the same windows open again, each on its session (see below).

**M4: the comforts.** Search across panes, control from the command line, tabs if still wanted.

## Look and config

The theme is the user's green on black, the one they use in `foot` and as `matrix` in finedesktop (the user,
2026-11-29). It is built in, so feet looks right with no config file.

| slot | colour |
|---|---|
| background | `#000000` |
| foreground, accent, focused split border | `#00ff88` |
| dim text | `#00a35a` |
| unfocused split border | `#00552d` |
| selection | `#000000` on `#00ff88` |
| error | `#ff3355` |

The 16 terminal colours, in order 0 to 7: `1a1a1a cc0000 23fd00 e6c445 3584e4 a347ba 33c7de d0d0d0`; 8 to 15:
`5e5c64 f66151 5afe40 f9f06b 62a0ea c061cb 5bc8fb ffffff`.

Borders are 1 pixel, there are no gaps and no animations. The font is the bitmap Misc Fixed 6x13: the window reads
the BDF file (by default `~/.local/share/fonts/Fixed6x13.bdf`) and falls back to another monospace font with a message
when it is missing.

Config is deliberately small and meant to go away later (the user, 2026-11-29): one optional file,
`$XDG_CONFIG_HOME/feet/config`, lines of `key = value` and `#` comments. Keys: the colours above, `color0` to
`color15`, `font`, `shell`, the history limits and the multiplexer prefix key. A bad line is reported with its number
and skipped. No includes, no scripting, no per-profile sections.

## Windows after a restart

The user wants back not only the text but also which windows were open, and where. feet saves the list of open windows
with the session and size of each, and can reopen them all after login. **Where** a window sits is decided by the
compositor: as far as we know, a plain Wayland client cannot place its own window (not checked against the current
protocols). finedesktop is our own compositor, so placement is a feature for the two together: feet gives every window
a stable identity (the app id `feet.<session>`, and a command line that names the session), and finedesktop's session
restore remembers the windows and starts them again in their places. Checked in a virtual machine on 2026-12-05: the
windows came back on their sessions, and one that had been moved to another tag came back there. Other monitors and the
order within a tag were not checked.

Not part of feet for now: the screen saver and qlogin.

## M1 is done when these tests pass (`cargo test --offline`)

1. Byte sequences give the expected grid, for each item under "Terminal emulation".
2. Random bytes from a fixed seed never panic, and feeding a stream in any two pieces gives the same result as in one.
3. The store reads back what it wrote. A history file cut at **every** byte offset loads as a prefix without a panic.
4. On a real PTY: a command prints 5000 numbered lines, `feet` is killed with SIGKILL after they were printed, and the
   next start has all of them in order, none twice. Killing it **during** the output gives an unbroken prefix.
5. With the bytes the real `clear` sends, a marker printed before is in no file of the store and does not come back
   after a restore. After the real `clear -x`, what had scrolled off before it does come back.
6. Text printed on the alternate screen is in no file of the store.
7. Directories are 0700 and files 0600, also with a loose umask.
8. A restored session starts its shell in the saved directory, and in `$HOME` when that directory is gone.
9. Compaction: 10 000 identical rows take a few records and restore as the row with its count; runs of blank rows
   restore as one; rows differing in one character or only in style all stay; cutting and killing (tests 3 and 4) still
   hold with compacted history.

Every test sets `XDG_STATE_HOME` and `XDG_RUNTIME_DIR` to temporary directories. No test touches real state, a live
compositor or the network.

## M2, M3 and M4 are done when

Each milestone leaves feet usable and all tests green before the next one starts.

**M2** (tests on real PTYs, temporary directories only):

- killing the client with SIGKILL leaves the programs running, and attaching again shows their current screen;
- splits side by side and one above the other, focus moves between them, closing one gives its room back; every pane
  has its own PTY and its own saved history;
- after the server is killed with SIGKILL (the power-off case), the next start restores the layout, and each pane's
  history and directory;
- the socket lives in a 0700 directory under `$XDG_RUNTIME_DIR`, and a peer with another user id is refused;
- inside another terminal the keys go through a prefix, because such a terminal cannot tell Ctrl+Shift+letter from
  Ctrl+letter.

**M3** (rendering tested into a pixel buffer without a window; the window itself only in a virtual machine or a
headless compositor, never on the user's running desktop):

- theme colours and BDF glyphs come out pixel for pixel;
- keyboard, mouse, selection, copy and paste, scrollback by wheel, resize with rewrapping;
- Terminator's keys: Ctrl+Shift+O splits one above the other, Ctrl+Shift+E side by side, Ctrl+Shift+W closes,
  Alt+arrows move the focus; borders can be dragged;
- closing a window keeps its session, and one command reopens the windows that were open;
- a program in a pane can compute on the GPU as it can outside feet; how long drawing takes is measured and reported.

**M4:** search across panes and control from the command line. No tabs until the user asks.

Also part of done: `./install` (and `./install rollback`) puts feet in `~/.local/bin`, tested against a temporary
directory, and the README says how to start it.

## Open questions

- Encrypting the history at rest.
- Which commands, if any, may be restarted after a restore, from a list the user writes.
