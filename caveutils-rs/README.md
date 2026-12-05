# caveutils-rs

Programs of caveutils rewritten in Rust, one crate a program. No dependencies outside the standard library.

| crate | state |
|---|---|
| [fzf](fzf) | filter mode (`-f`) with the whole search engine; no interactive interface yet |
| nnn | planned, not started |

## fzf

```sh
cargo build --release          # target/release/fzf
fzf/test                       # unit tests, the suite of the C version, random comparison with the C and Go fzf
fzf/bench                      # time against both
```

It does not replace the installed `fzf` yet: without `-f` it only says that the interface is not ported.

On one machine (12 threads, 1,000,000 paths of 28 MB, 2026-12-05) filter mode took 14-66 ms where the original took
68-1690 ms, with the same output; the closest case was a two-word fuzzy query over 250,000 long log lines, 154 ms to
418 ms. `fzf/bench` repeats it.

Not ported: the interface, regular expression delimiters (`-d '[:/]'`) and `--with-nth` templates; the last two are
refused with a message. `--header-lines` is ignored by `-f`, as in the C version.

Two differences from the C version on purpose, both where it differs from the original fzf: full-width characters are
folded to ASCII (the C table has the entries but its range check never reaches them), and the exhaustive matcher gives
way to the greedy one at 100*1024 cells (line length times pattern length), not at 1<<21.
