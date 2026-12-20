# caveutils

Many small programs in one place. Take the one you need: each folder builds on its own and keeps its own
README and licence.

| folder | what it is |
|---|---|
| [src](#src-small-tools) | small command-line tools, one C source file and one man page each (table below) |
| [caveutils-rs](caveutils-rs) | programs of this repo rewritten in Rust; so far the search engine of fzf |
| [autodemo](autodemo) | scripted, non-interactive demo recorder for GitHub READMEs |
| [ergokeys](ergokeys) | measures how awkward keyboard shortcuts are to press |
| [fzf](fzf) | the fuzzy finder of `src`, split into several files |
| [gael](gael) | a small language where everything is a hygienic macro |
| [netman](netman) | network and Bluetooth manager for Linux: command line and terminal UI |
| [nnn](nnn) | local fork of the nnn file manager |
| [notify](notify) | one message to every notification channel you enabled |
| [qlogin](qlogin) | login program |
| [vecindex](vecindex) | vector database in C89 for approximate nearest-neighbour search |
| [unused](unused) | retired code, kept but not built |
| qwiki | planned: a static wiki, inspired by Otter Wiki |
| watchdog | planned: container updates, GPG and SSH keys |

## src: small tools

Things GNU coreutils already does well are deliberately not reimplemented here.

| tool | what it does |
|---|---|
| `cb` | clipboard manager: owns the X11 `CLIPBOARD` selection, keeps a history, lets you pick an entry back |
| `cloc` | counts lines of code per language: `cloc [--table \| --files] [ROOT]` |
| `colorado` | stdin colorizer for log-level words, quoted strings, IPv4 addresses and numbers (the idea of grc/ccze, no config file) |
| `dv` | disk view: sizes a directory recursively and prints the biggest entries first (a non-interactive slice of ncdu) |
| `fuck` | fixes a mistyped command line without running it again: program, subcommand, flags and paths; modes `fuck flags`, `fuck argument`, `fuck sudo`, `fuck trash`; a bash/zsh function from `fuck init` |
| `fzf` | fuzzy finder compatible with fzf 0.74's command line, in one file; see [fzf.md](docs/fzf.md) |
| `gtop` | system monitor TUI (CPU/GPU, RAM, disk, net, processes); its palette commands are in `share/gtop/commands`; see [gtop.md](docs/gtop.md) |
| `netcat` | minimal TCP pipe: `netcat HOST PORT` connects, `netcat -l PORT` listens for one connection, stdin/stdout both ways |
| `snip` | command snippet manager with tags in the spirit of pet: `snip add -t git -d "undo" CMD`, pick with fzf, `<param=default>` placeholders, a shell key (Ctrl-X s) that pastes a snippet into the line you are typing |
| `tgates` | ternary logic gates on the command line over balanced ternary {-1, 0, 1}: `neg`, `min`, `max`, `diff` |
| `trash` | moves files to the freedesktop.org Trash instead of deleting them, restorable from a file manager; meant for AI agents and scripts that must not `rm` |
| `tree` | `tree(1)`-compatible directory listing, written from scratch and tested against the real `tree` |

## Build and test

```sh
cd src
make              # bin/<tool> for every tool; `make cloc` builds one
make test         # tests/run and the per-tool scripts in tests/ (tree is compared with the real tree when installed)
make install      # PREFIX=/usr/local: binaries and man pages
```

C standard: `-std=gnu11 -D_GNU_SOURCE -U_FORTIFY_SOURCE` (see the Makefile). The tools share a
handful of single-file headers from `deps/`, so the tree builds on its own.
