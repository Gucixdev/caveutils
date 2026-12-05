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

Not ported: the interface, regular expression delimiters (`-d '[:/]'`) and `--with-nth` templates; the last two are
refused with a message. `--header-lines` is ignored by `-f`, as in the C version.

One difference from the C version on purpose: full-width characters are folded to ASCII, as the original fzf does. The
C table has the entries but its range check never reaches them.
