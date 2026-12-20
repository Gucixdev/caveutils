# caveutils

Many small programs in one place. Click a name to open its page. Things GNU coreutils already does well are
deliberately not reimplemented here.

| tool | what it does |
|---|---|
| [autodemo](autodemo/README.md) | scripted, non-interactive demo recorder for GitHub READMEs |
| [caveutils-rs](caveutils-rs/README.md) | programs of this repo rewritten in Rust; so far the search engine of fzf |
| [cb](docs/cb.md) | clipboard manager for X11 and Wayland: owns the clipboard, keeps a history, lets you pick an entry back |
| [cloc](docs/cloc.md) | counts lines of code per language: `cloc [--table \| --files] [ROOT]` |
| [colorado](docs/colorado.md) | stdin colorizer for log-level words, quoted strings, IPv4 addresses and numbers |
| [dv](docs/dv.md) | disk view: sizes a directory recursively and prints the biggest entries first |
| [ergokeys](ergokeys/README.md) | measures how awkward keyboard shortcuts are to press |
| [fuck](docs/fuck.md) | fixes a mistyped command line without running it again: program, subcommand, flags and paths; modes such as `fuck flags` and `fuck argument`; a bash/zsh function from `fuck init` |
| [fzf](docs/fzf.md) | fuzzy finder compatible with fzf 0.74's command line, in one file (also split into several files in the `fzf` folder) |
| [gael](gael/README.md) | a small language where everything is a hygienic macro |
| [gtop](docs/gtop.md) | system monitor TUI: CPU/GPU, RAM, disk, net, processes |
| [netcat](docs/netcat.md) | minimal TCP pipe: `netcat HOST PORT` connects, `netcat -l PORT` listens for one connection |
| [netman](netman/README.md) | network and Bluetooth manager for Linux: command line and terminal UI |
| [nnn](nnn/README.md) | local fork of the nnn file manager |
| [notify](notify/README.md) | one message to every notification channel you enabled |
| [notts](docs/notts.md) | notification daemon and sender, speaks D-Bus itself, with a history and do-not-disturb |
| [qlogin](qlogin/readme.md) | terminal login greeter and a small `org.freedesktop.login1` service |
| [scenario](docs/scenario.md) | keyboard and mouse macro recorder and player (evdev in, uinput out) |
| [shot](docs/shot.md) | screenshot, screen recording and area selection for Wayland |
| [snip](docs/snip.md) | command snippet manager with tags, in the spirit of pet; a shell key pastes a snippet into the line |
| [tgates](docs/tgates.md) | ternary logic gates on the command line: `neg`, `min`, `max`, `diff` |
| [trash](docs/trash.md) | moves files to the freedesktop.org Trash instead of deleting them; meant for AI agents and scripts that must not `rm` |
| [tree](docs/tree.md) | `tree(1)` compatible directory listing, written from scratch and tested against the real `tree` |
| [vecindex](vecindex/README.md) | vector database in C89 for approximate nearest-neighbour search |

Retired code that is kept but not built is in [unused](unused/README.md).

## Build and test

The small tools are one C file and one man page each, in `src/`.

```sh
cd src
make              # bin/<tool> for every small tool; `make cloc` builds one
make test         # tests/run and the per-tool scripts in tests/ (tree is compared with the real tree when installed)
make install      # PREFIX=/usr/local: binaries and man pages
```

C standard: `-std=gnu11 -D_GNU_SOURCE -U_FORTIFY_SOURCE` (see the Makefile). The tools share a handful of
single-file headers from `deps/`, so the tree builds on its own. The bigger projects (autodemo, ergokeys, gael,
netman, nnn, notify, qlogin, vecindex) build on their own, each from its own folder; see its page.
