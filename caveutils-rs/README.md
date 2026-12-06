# caveutils-rs

Programs of caveutils rewritten in Rust, one crate a program. No dependencies outside the standard library.

| crate | state |
|---|---|
| [fzf](fzf) | the search engine, filter mode (`-f`) and the interface with key bindings, the preview window and frames around every section |
| [nnn](nnn) | the basics ported: list, filter, selection, trash/copy/move/rename, editor, shell, commands, open with, hidden/links/details, preview; the rest of the C version is left out by choice |

## fzf

```sh
cargo build --release          # target/release/fzf
fzf/test                       # unit tests, the suite of the C version, random comparison with the C and Go fzf,
                               # and with feet installed the screen comparison
fzf/uitest                     # the interface and the original given the same keys: same cells, cursor and output
fzf/walkcheck                  # the built-in walker (--walker, --walker-root, --walker-skip) against the original
fzf/typocheck                  # --typos against the same worked out the slow way; --rank LIST measures the order
fzf/bench                      # time against both, filter mode
fzf/latency                    # the interface: time to the first picture and from each key to the next one
lean4/run                      # proofs about the search, and the program held to their model (lean4/README.md)
```

It does not replace the installed `fzf` yet. The interface does what the original does in the 708 scenarios of
`fzf/uitest`: the three layouts, `--multi`, headers and footer, `--info`, colour schemes and `--color`, `--height`,
`--wrap` and `--wrap=word` (`--wrap-sign`, `toggle-wrap`, paging by lines), lines with newlines (`--read0`,
`--no-multi-line`, `--marker-multi-line`, `toggle-multi-line`), `--raw` (`toggle-raw`, `--gutter-raw`, `up-match`), `--border` (every shape, `--border-label` and its position, `line` under `--height`), `--list-border`, `--input-border`,
`--header-border`, `--footer-border` and `--preview-label` with their labels (and the `change-`/`transform-` actions for them), `--style=default|minimal|full`, `--margin`, `--padding`,
`--gap` and `--gap-line`, `--history` and `--history-size` (CTRL-P/CTRL-N, `prev-history`, `next-history`, the file as the original writes it),
`--walker`, `--walker-root` and `--walker-skip` (the built-in walker, also under `-f`), `--bash`, `--zsh` and `--fish`
(the scripts of the original; CTRL-T, CTRL-R and ALT-C of the bash one were driven in a private shell), `--expect`, `--select-1`, `--exit-0`, `--accept-nth`, line editing, the mouse, `--preview` with
`--preview-window`
(places, sizes, borders, wrapping, scrolling by shift-up/down and the wheel, the placeholders and `FZF_*` variables),
and `--bind` with its events, `reload`, `execute`, `become`, the `transform` actions, `--disabled` and `--no-input`.

Options that need what is not ported (`--header-lines-border=line|inline`,
`--track`, `--listen`) are refused by name, and so are bindings that need it: `bg-transform-*-label`,
`change-nth`, `change-with-nth`, `change-header-lines`, the info command, tracking, jumping,
the `bg-` transforms, `sigstop` and the events `every`, `click-header` and `click-footer`. Image protocols in
the preview are not ported.

On one machine (12 threads, 1,000,000 paths of 28 MB, 2026-12-05) filter mode took 14-66 ms where the original took
68-1690 ms, with the same output; the closest case was a two-word fuzzy query over 250,000 long log lines, 154 ms to
418 ms. `fzf/bench` repeats it.

In the interface, on the same 1,000,000 paths, the whole list stood after 35-110 ms and 56-70 MB against some 205 ms
and 223-256 MB. Keys over 250,000 long log lines are the close case: some of them the original answers sooner.
`fzf/latency` repeats it; the machine was not idle, so single times spread widely.

Regular expression delimiters (`-d '[:/]'`, `-d '\s+'`) run on a small engine of our own (`fzf/src/regex.rs`) for the syntax
Go's `regexp` has that delimiters use; a pattern outside it is plain text, as in the original. `--with-nth` takes
templates too (`--with-nth='{2}:{1}'`), except `{n}` in them, which is refused with a message.

### --typos, which fzf does not have

```sh
fd . | target/release/fzf --typos          # or FZF_DEFAULT_OPTS=--typos
```

A word of 5 characters or more is also found where a piece of the line differs from it by one mistake (a character
wrong, missing, added, or two swapped), a word of 9 or more by two. Each line is ranked by the better of the two
readings, so `laucnher` brings up `launcher`. Shorter words and words written with `'`, `^`, `$` or `!` mean what they
say. Without the flag nothing changes. While typing, a longer query is searched in all lines again, not only in what
the shorter one found, because it may match more.

On a list of 4,287 file paths, with a word taken from them typed with one random mistake (400 words), a line holding
the word was in the first five in 96 % of the tries, 39 % without the flag. Words typed right kept their first line in
300 of 300 tries and their first five in 266; 300 abbreviations of paths ranked their line as before. Random mistakes
are not the ones fingers make. In filter mode on 1,000,000 lines the flag added 30-90 ms, still under the original's
time without it (2026-12-06). `fzf/typocheck --rank LIST` repeats the first figures.

## Differences

Two differences from the C version on purpose, both where it differs from the original fzf: full-width characters are
folded to ASCII (the C table has the entries but its range check never reaches them), and the exhaustive matcher gives
way to the greedy one at 100*1024 cells (line length times pattern length), not at 1<<21.

One difference from the original on purpose: pasted text only goes into the query, newlines and tabs as spaces. The
original takes pasted control characters as keys, so a pasted newline accepts a line.
