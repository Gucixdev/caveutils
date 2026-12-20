# shot

Screenshot, screen recording and area selection for Wayland.

```
shot [OPTIONS] [MODE]       take a screenshot (default mode: full)
shot rec [OPTIONS] [MODE]   start a screen recording; run it again to stop it, so it fits one key
shot sel                    drag an area and print it as X,Y WxH
shot -l                     list the screens
```

| mode | what is captured |
|---|---|
| `full` | every screen together (default) |
| `output` | one screen: `-o NAME`, or the selected screen under dwl |
| `area` | a rectangle you drag |
| `window` | the focused window (dwl, read from its control socket) |

| option | meaning |
|---|---|
| `-o NAME` | which screen (implies `output`) |
| `-f FILE` | write to FILE instead of `~/Pictures/shot-DATE.png` |
| `-d SEC` | wait before capturing |
| `-c` | clipboard only, no file |
| `-n` | no clipboard copy and no notification |
| `-a` | (with `rec`) record audio too |

Needs `grim`, `slurp`, `wf-recorder` and `wl-copy`; `notify-send` is optional. State files:
`$XDG_RUNTIME_DIR/shot.rec` (pid and file of the running recorder) and `$XDG_RUNTIME_DIR/dwl.sock` (the dwl
control socket).

Build: `make shot` in `src/`. Man page: `src/manpages/shot.1`. There is a Rust version in `rewrite/shot`.
