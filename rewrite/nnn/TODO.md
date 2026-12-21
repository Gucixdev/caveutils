# nnn: what is next

His words of 2026-12-20 on finishing the Rust version, in the order he gave them. Many features of the C version are
not wanted in the end; this is about a tool in his own style, not a port of everything.

## Order, most critical first (his word 2026-12-20: "co najbardziej krytyczne i implementuj")

Upstream jarun/nnn is 93 commits past v5.3 (the base of the C fork). A three-way merge of `nnn.c` gave 25 conflicts and
broken braces (the fork is 3257 lines away, upstream rewrote `main()`), so the fixes are ported one by one.

1. Security: command injection in listing mode (`e52ac832`: selected paths went through `sed` in a shell). Fixed in the C fork; the Rust version has no listing mode and never used a shell for it.
2. Crashes and data: unchecked `malloc` (`2e8633da`), history lost and `cfgpath` corrupted after cd on quit (`333fe4de`),
   control bytes in names sanitized before measuring the width (`67961dd1`), doubled `/` for relative paths in `/` (`a2c9bf18`).
3. Settings: `NNN_OPTS` read before the command line, which has the last word (`35295005`): done, `opts-env` of `uitest` is the same as the C version.
4. Contexts: done (see below), `w` goes back to the context left last. Saved sessions: done as `-S`.
5. fzf instead of the filter and the search; a richer filter: the filter is fzf now (`src/query.rs`), `str` and `fzy` are gone. The picker is `f` (find below, with the preview pane). The four upstream "Optimization" commits are C-only refactors (shared helpers, `xitoa`, binary size): nothing to port.
6. Rust: the rest of what the C version has that he uses.
7. The four "Optimization" commits of upstream (`017910ae`, `abfa8b66`, `5b764c8b`, `e22fdb20`, no descriptions): read what they change.

## Wanted

- fzf instead of the filter and the search: one picker for finding in the list, richer than the two it replaces
  (`../fzf` is his fzf; `src/term.rs` already comes from it).
- Search and filter more developed than now (name, size, lines, age, kind), not a command line.

## Not wanted

- Batch rename (`R` in the C version) and a better sort menu (his words, 2026-12-20).
- A command line.
- The rarely used parts of the C version listed under "What is not ported yet" in the README, unless a wish above needs one.

## Done

- Benchmark of the C and the Rust version, `bench/` (numbers in the README).
- Contexts 1-8 with `q` leaving the whole nnn, `w` closing one context and `R` reopening it (`src/contexts.rs`; the
  scenario `context-switch` of `uitest` is the same as the C version, `context-close` is shown with `--show`).
- From the upstream fixes of the C version (`e52ac832`, `333fe4de`, `a2c9bf18`, `2e8633da`) nothing was needed here:
  the selection never goes through a shell, paths are `PathBuf`, and there is no command history.
