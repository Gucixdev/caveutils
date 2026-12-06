# caveutils-rs

Programs of caveutils rewritten in Rust, one crate a program. No dependencies outside the standard library.

| crate | state |
|---|---|
| [fzf](fzf) | the search engine, filter mode (`-f`) and the interface with key bindings and the preview window; no frames around the list yet |
| nnn | planned, not started |

## fzf

```sh
cargo build --release          # target/release/fzf
fzf/test                       # unit tests, the suite of the C version, random comparison with the C and Go fzf,
                               # and with feet installed the screen comparison
fzf/uitest                     # the interface and the original given the same keys: same cells, cursor and output
fzf/bench                      # time against both, filter mode
fzf/latency                    # the interface: time to the first picture and from each key to the next one
lean4/run                      # proofs about the search, and the program held to their model (lean4/README.md)
```

It does not replace the installed `fzf` yet. The interface does what the original does in the 309 scenarios of
`fzf/uitest`: the three layouts, `--multi`, headers and footer, `--info`, colour schemes and `--color`, `--height`,
`--expect`, `--select-1`, `--exit-0`, `--accept-nth`, line editing, the mouse, `--preview` with `--preview-window`
(places, sizes, borders, wrapping, scrolling by shift-up/down and the wheel, the placeholders and `FZF_*` variables),
and `--bind` with its events, `reload`, `execute`, `become`, the `transform` actions, `--disabled` and `--no-input`.

Options that need what is not ported (`--preview-label`, `--border` and the other frames, `--margin`, `--padding`,
`--wrap`, `--track`, `--history`, `--listen`) are refused by name, and so are bindings that need it: the labels,
`change-nth`, `change-with-nth`, `change-header-lines`, the info command, tracking, wrapping, raw mode, jumping,
history, the `bg-` transforms, `sigstop` and the events `every`, `click-header` and `click-footer`. Image protocols in
the preview are not ported.

On one machine (12 threads, 1,000,000 paths of 28 MB, 2026-12-05) filter mode took 14-66 ms where the original took
68-1690 ms, with the same output; the closest case was a two-word fuzzy query over 250,000 long log lines, 154 ms to
418 ms. `fzf/bench` repeats it.

In the interface, on the same 1,000,000 paths, the whole list stood after 35-110 ms and 56-70 MB against some 205 ms
and 223-256 MB. Keys over 250,000 long log lines are the close case: some of them the original answers sooner.
`fzf/latency` repeats it; the machine was not idle, so single times spread widely.

Also not ported: regular expression delimiters (`-d '[:/]'`) and `--with-nth` templates; both are refused with a
message.

Two differences from the C version on purpose, both where it differs from the original fzf: full-width characters are
folded to ASCII (the C table has the entries but its range check never reaches them), and the exhaustive matcher gives
way to the greedy one at 100*1024 cells (line length times pattern length), not at 1<<21.

One difference from the original on purpose: pasted text only goes into the query, newlines and tabs as spaces. The
original takes pasted control characters as keys, so a pasted newline accepts a line.
