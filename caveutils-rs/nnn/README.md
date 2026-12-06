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
`NNN_TMPFILE`. Options `-H -d -i -u -R -V -h` and a path. `NNN_COLORS`, `NNN_FCOLORS`, `NNN_BAR`, `NNN_CAPTION`.

The filter (`/`): a part of the name, letters in order or a regular expression (`/` again switches), with or without
case (`:`), `>100k`, `<=300`, `cloc=42` on the lines of a file, going into the only directory left, `^L` for the filter
before. The selection: `Space` `+`, ranges with `m`, `a`, `A`, the size with `S`, the selection file (`NNN_SEL` or
`.selection`), and `Q` printing it.

`nnn/uitest` shows the same screens, selection files, exit codes, shell lines and opened files as the C version in its
109 scenarios.

## What is not ported yet

Copying, moving, trashing and renaming (so the selection can only be printed or read from its file), editing the
selection (`E`), new files, `e` and "open with", running commands, the sort menu, contexts `1`-`8`, the preview, help, plugins, bookmarks, sessions, the question on opening an archive,
the mouse, hints for a held modifier, and the other options. The list does not refresh by itself: `^L`. A key of the C
version that does nothing here says so; the hint bar already lists all of them.

## Where it differs on purpose

- A name that is not UTF-8 is shown with a replacement character; the C version shows an empty name.
- `^Q` quits; in the C version the terminal takes it for flow control.
- At 36 to 39 columns neither version has room to show a name; the C version also leaks a letter of one under the list.
- A directory of a path given on the command line that is missing is an error; the C version creates it.
- `^L` in the filter brings back the whole filter before; after something else was typed and erased, the C version
  brings back only its first character.
- On leaving, a selection file is removed only if this run wrote it; the C version removes whatever is there, also what
  another running `nnn` has picked.
