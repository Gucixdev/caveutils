# nnn in Rust

The [nnn fork of caveutils](../../nnn) being ported to Rust. It does not replace the installed `nnn` yet.

```sh
cargo build --release -p nnn            # in caveutils-rs: target/release/nnn
target/release/nnn -Hdiu
cargo test --release -p nnn
make -C ../nnn O_NORL=1 && nnn/uitest   # the same keys to the C and the Rust version, in private feet sessions
```

## What works

The list with its columns (time, permissions, lines, size), the caption, the path and corner bar, the status line and
key hints; moving (`j` `k`, arrows, `PgUp` `PgDn`, `^D` `^U`, `g` `G`, `^Y`); into and out of directories (`Enter`,
`Right`, `Left`, `~` `` ` `` `@` `-`); files to `NNN_OPENER`; `.`/`h` hidden files, `l` symbolic links, `d` details,
`C` caption, `^L` reload; leaving with `q`, `Q`, `^G`, `Alt-q`, `Esc` twice and the line for the shell in
`NNN_TMPFILE`. Options `-H -d -i -u -R -V -h` and a path. `NNN_COLORS`, `NNN_FCOLORS`, `NNN_BAR`, `NNN_CAPTION`,
`NNN_TRASH`.

The filter (`/`) asks the way fzf does (`src/query.rs`): terms apart by a space must all hold, `a | b` either, a plain
term is letters in order, `'x` a part of the name, `^x` its start, `x$` its end, `!x` none of that; the fields
`size>4k`, `age<7d` (`s m h d w`), `lines>300`, `type:dir` (`file`, `link`); the best fit first, the matched letters
dim. `/` again, at the empty prompt, switches to a regular expression, `:` to a filter that cares about case; `>100k`,
`<=300`, `cloc=42` alone ask for the lines of a file; `^L` brings back the filter before. It never goes into the only
directory left, and may show nothing while a term is typed; `Enter` opens what is left. Find (`f`) lists everything below the directory by its path from there, asks the filter at once, and `Enter`
lands in the directory of the file with the cursor on it; `P` shows the file beside the list. `f` again, `Left` or `^L`
go back to the plain list; it stops at 100000 entries.

The selection: `Space` `+`, ranges with `m`, `a`, `A`, the size with `S`, the selection file (`NNN_SEL` or
`.selection`), and `Q` printing it.

The everyday file operations, on the hovered file or on the selection: `x` `^X` trash, `X` remove, `p` `^P` copy,
`v` `^V` move, `^R` rename (a line to edit; the same name asks for the name of a copy; a name that is taken asks
`overwrite?`; `~/` and `..` work in a name). Without `-u`, with a selection and a file under the cursor, `x` and `X` ask
`'c'urrent/'s'el?`; more than ten files for `X` ask twice. The trash is the one of the freedesktop.org spec (also on
other disks, `NNN_TRASH_HOME_ONLY=1` for the home one only). Copy, move and remove of the selection run `cp -iRp`,
`mv -i` and `rm -vr` on the terminal and ask there, as the C version does.

Programs: `e` the hovered file in `$VISUAL`, `$EDITOR` or `vi`; `!` a shell (`$SHELL`, one `NNNLVL` deeper, with `nnn`,
`d1`, `f1`, `PWD`, `NNN_INCLUDE_HIDDEN` and `NNN_PREFER_SELECTION` set); `]` commands, one line after the other until an
empty one, run by `$SHELL -c` and waited for with `Enter`, with `%j` for once per selected file and `%J` at the end for
all of them at once; `o` or `^O` "open with": a command, then `g` or `Enter` for an application with a window, `c` for
one on the terminal.

The preview, `P`: a pane on the right half of the screen (at 49 columns or more; the pane needs 24). A text file shows
its first 16 KiB, wrapped; a directory a tree (`NNN_TREE_DEPTH`, 1 to 16, 3 by default, at most 48 directories and 512
names each, hidden files as the list shows them); a link its target; an empty file says so; any other file its size,
mode, owner, times, `file` type and what `exiftool`/`identify`, `ffprobe`/`mediainfo`, `pdfinfo` or `bsdtar` report,
kept until the file changes. While keys wait to be read, `[...]` is drawn instead, so holding `j` is not slowed down.

`nnn/uitest` shows the same screens, selection files, exit codes, shell lines, opened files, what the started programs
were given and, for the scenarios of file operations and commands, the same files and trash left behind, as the C
version in its 174 scenarios. The 36 where this version differs on purpose (the fzf filter, the keys of the contexts)
are compared with the screens kept in `uitest.golden/`, written by `nnn/uitest --golden`.

## Benchmark

`bench/mkdirs.sh` makes flat directories of 1000, 50000 and 300000 empty files, `bench/bench.py` starts the C and the
Rust version on each in a pty (the pty answers the terminal query at once, as a real terminal does) and prints the
median time to the first screen and the peak memory. On one machine, warm cache, 7 runs, sorted by name:

| files | C | Rust |
|---|---|---|
| 1000 | 4.2 ms, 9.2 MB | 4.1 ms, 9.2 MB |
| 50000 | 127 ms, 12.6 MB | 97 ms, 9.2 MB |
| 300000 | 791 ms, 56.6 MB | 544 ms, 32.8 MB |

Both grow linearly: the arena of the C version and the growth of a `Vec` remove the same quadratic copying. What comes
next is in `TODO.md`.

## Proved and checked

The cursor and the part of the list on the screen (`src/cursor.rs`, the rules of `move_cursor` in `nnn.c`) are modelled in
Lean 4 and held to an optimum:

```sh
lean4/run     # proofs (core Lean, no Mathlib), axiom audit, source scan, then the Rust against the model on 354508 moves
julia/run     # the scroll of every `go` against an integer program (JuMP + HiGHS via devframework's Opt)
```

Proved for every list, screen and state (12 theorems, `lean4/Nnn/Cursor.lean`): after any key the cursor is in the list,
on the screen, and no blank rows are left under the list; the screen position is the nearest one to where the margin rule
wants it among all that satisfy this; a step scrolls by at most one row and keeps the margin, or what the cursor had.
A first reading of "a step always keeps the margin" was wrong (after a jump to the edge a step cannot restore it); a brute
force over small lists found it before the proof was tried, so the theorem says what is true. The theorems are about a
model written after the Rust; `lean4/run` and `julia/run` are what hold the program to it.

## What is not ported yet

Not at all, by choice, the rarely used parts of the C version: copy and move under another
name (`w`), editing the selection (`E`), batch rename (`R`), new files, the sort
menu, help, plugins, bookmarks, the question on opening an archive, the mouse, hints for
a held modifier, and the other options. The list does not refresh by itself: `^L`. A key of the C
version that does nothing here says so; the hint bar already lists all of them.

## Where it differs on purpose

- Contexts `1`-`8` (`src/contexts.rs`): the number or `Tab` (`Shift-Tab` back) goes to a context, a new one starts where
  this one is, and the header draws them as the C version does. `q` leaves the whole nnn however many are open (in the
  C version it closes only the current one and drops into another); `w` closes the current one and goes back to the
  context left last (else the next open one), `R` brings the one closed last back to its place. The C version has no `Shift-Tab`, and its `w` and `R` are copy under another name and
  batch rename. With `-S` (or the letter `S` in `NNN_OPTS`) the open contexts, where each is and the one on the screen are kept in
  `~/.config/nnn/session` (`src/session.rs`) and come back at the next start, unless a path is given.
- A name that is not UTF-8 is shown with a replacement character; the C version shows an empty name.
- `^Q` quits; in the C version the terminal takes it for flow control.
- `^]` (a shell in the C version) is not read; `!` does that. The command prompt keeps no history.
- At 36 to 39 columns neither version has room to show a name; the C version also leaks a letter of one under the list.
- A directory of a path given on the command line that is missing is an error; the C version creates it.
- `^L` in the filter brings back the whole filter before; after something else was typed and erased, the C version
  brings back only its first character.
- `p` and `v` with nothing selected say `0 selected`; the C version opens an editor to type the selection into.
- Any `NNN_TRASH` that is not empty means the built in trash; the C version runs the program it names (`1` is
  `trash-put`), and only `2` and `3` are the built in one. Unset, `x` removes like `X`.
- Rename does not have `Tab` (completing a name of the list) or the other editing keys of the C version beyond
  `^A ^E ^B ^F ^W ^K ^U ^L ^D`, `Backspace`, `Delete`, `Home` and `End`.
- The preview has no `.npreview` plugin, and what a `r` run prints does not go to the pane.
- On leaving, a selection file is removed only if this run wrote it; the C version removes whatever is there, also what
  another running `nnn` has picked.
