# nnn: what is next

His words of 2026-12-20 on finishing the Rust version, in the order he gave them. Many features of the C version are
not wanted in the end; this is about a tool in his own style, not a port of everything.

## Order, most critical first (his word 2026-12-20: "co najbardziej krytyczne i implementuj")

Upstream jarun/nnn is 93 commits past v5.3 (the base of the C fork); the fork is merged with it in three ways, with
upstream v5.3 as the base, until it builds and `nnn/uitest` passes.

1. Security: command injection in listing mode (`e52ac832`: selected paths went through `sed` in a shell; the fork has the same code).
2. Crashes and data: unchecked `malloc` (`2e8633da`), history lost and `cfgpath` corrupted after cd on quit (`333fe4de`),
   control bytes in names sanitized before measuring the width (`67961dd1`), doubled `/` for relative paths in `/` (`a2c9bf18`).
3. Settings: `NNN_OPTS` parsed, the command line first (`35295005`).
4. Contexts, which he uses: `R` reopens a closed context (`fbb47ac4`), the last visited one is remembered (`30ac1b68`);
   then `q` leaves the whole nnn and another key closes one context.
5. fzf instead of the filter and the search; a richer filter.
6. Rust: contexts first, because the C version cannot be replaced without them; then the rest of the list above.
7. The four "Optimization" commits of upstream (`017910ae`, `abfa8b66`, `5b764c8b`, `e22fdb20`, no descriptions): read what they change.

## Wanted

- fzf instead of the filter and the search: one picker for finding in the list, richer than the two it replaces
  (`../fzf` is his fzf; `src/term.rs` already comes from it).
- Search and filter more developed than now (name, size, lines, age, kind), not a command line.

## Not wanted

- Batch rename (`R` in the C version) and a better sort menu (his words, 2026-12-20).
- A command line.
- The rarely used parts of the C version listed under "What is not ported yet" in the README, unless a wish above needs one.

## Contexts

- Port the contexts 1-8 with a key of their own that closes one context (`q` leaves the whole nnn, see below).

## To redesign

- Leaving. With several contexts ("workspaces", 1 to 8 in the C version) open in one terminal, `q` closes only the
  current context and drops him into another one; he wants to leave the nnn. Decided (his words: "moze q zwykle"):
  plain `q` quits the whole nnn at once, whatever the number of open contexts; `^Q` too. Closing a single context
  needs another key, not chosen yet (a context is only closed on purpose). The Rust version has no contexts yet and
  `q` already quits there; he uses contexts, so they have to be ported before it can replace the C one. In the C version
  `^Q` never arrives: `cbreak()` leaves the terminal's flow control (IXON) on (not tried).

## Done

- Benchmark of the C and the Rust version, `bench/` (numbers in the README).
