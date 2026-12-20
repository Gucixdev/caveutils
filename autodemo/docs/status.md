# Status (honest)

| Part | State |
|---|---|
| Script parser, `check` | done, tested |
| TUI/CLI backend (private tmux + software renderer) | done, tested on `ls`, frost, lazytui |
| Animated WebP (libwebp anim encoder, frame dedup, lossless or lossy) | done |
| mp4 / webm via ffmpeg | done (needs ffmpeg) |
| `preview` (ASCII key screens) | done |
| GUI backend (`Window gui`): tiny headless Wayland compositor built into the binary, no external tools | works with foot, filem8, Qt (PySide6) and Firefox (clicks in web content, `<select>` popup); popups, dialogs, `WaitFor title\|settle`: see docs/gui.md |
| `Audio "x.mp3" [volume]` | done: sound track under mp4/webm (looped, faded out at the end); webp has no sound and says so |
| `autodemo rec OUT.demo` | done: you play the scenario by hand, it writes the `.demo` (keys, pauses, mouse with `--mouse`) |
| Emacs mode | not started; the format is plain line-based on purpose |

Limits: wide (CJK) glyphs take one cell, no italics, no blinking cursor, no bold face for
non-ASCII fallback, text fonts are DejaVu (override the mono font with `AUTODEMO_FONT=/x.ttf`).
Recording is real time (a 10 s demo takes ~10 s). Per-run temp dirs `/tmp/autodemo-home-*`
are left behind (tiny); delete them yourself.

Back to the [README](../README.md).
