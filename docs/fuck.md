# fuck

Fixes a command line you typed wrong. It prints the corrected line and never runs the failed command again, so
a fix cannot repeat a side effect.

```
fuck [MODE]... --line LINE   print LINE corrected; what changed goes to stderr
fuck init                    print a bash/zsh function named fuck
```

Exit status: 0 a corrected line was printed, 1 nothing to fix, 2 wrong usage.

The fixes come from `PATH`, from the help of the program (`PROGRAM --help`, `-h` for git, never with your
arguments, two seconds at most) and from directory listings. Only the first simple command is read: everything
from the first unquoted `| & ; < > ( )` on is copied unchanged. A correction is made only when exactly one
candidate is the nearest and it is one or two edits away (a swap of two letters counts as one).

## Modes

With no mode, `command`, `sub`, `flags` and `argument` are used together.

| mode | example |
|---|---|
| `command` | `gti status` becomes `git status`; `cd..` becomes `cd ..`; `git git push` becomes `git push` |
| `sub` | `git brnch` becomes `git branch`; `cargo buid` becomes `cargo build`; `systemctl statsu` becomes `systemctl status` |
| `flags` | `--verbos` becomes `--verbose`; `-verbose` becomes `--verbose`; `git commit --amnd` becomes `--amend`. Bundled short flags such as `-la` are left alone |
| `argument` | `cat Docuemnts/notes.txt` becomes `Documents/notes.txt`: the closest existing path, one component at a time, ignoring case, for programs that take files. The target of `cp`, `mv` and `ln` may be new and is left alone |
| `sudo` | puts `sudo` in front |
| `trash` | turns `rm` into `trash` and drops its `-r -f -i -v -d` flags (see [trash](trash.md)) |

## In the shell

Put this in `.bashrc` or `.zshrc`:

```sh
eval "$(fuck init)"
```

Then type `fuck` after a mistake (or `fuck flags`, `fuck argument`, ...). The function takes the previous line
from the history, shows the corrected one and asks `run it? [Y/n]`. The fixed line goes into the history and is
run. `FUCK_YES=1` skips the question. Only bash was tried; the zsh branch is untested.

## Not the same as thefuck

[thefuck](https://github.com/nvbn/thefuck) runs the failed command again and reads its error message. fuck does
not run anything, so it has no rules that need the error text (for example `permission denied` leading to `sudo`).
Use `fuck sudo` for that case.

Build: `make fuck` in `src/`. Man page: `src/manpages/fuck.1`.
