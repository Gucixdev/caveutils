# cb

Clipboard manager for X11 and Wayland in one program. It keeps a history of everything you copy, not only the
newest entry, and can make an old entry current again.

```
cb [-p] copy [TEXT...]   copy TEXT (or stdin) onto the clipboard
cb paste                 print the clipboard
cb list                  print the whole history, newest first
cb select N              make history entry N the clipboard again
cb                       interactive TUI: fuzzy search, Enter re-activates an entry
```

## How it works

- One binary, daemon plus client. The first call starts a background daemon (display connection and a Unix
  socket at `$XDG_RUNTIME_DIR/cb.sock`, or `/tmp/.cb-<uid>.sock`); every later call talks to it.
- The history lives in RAM in a fixed ring buffer. No history file is written.
- Wayland (`WAYLAND_DISPLAY` set): the data-control protocol (`ext-data-control-v1`, else
  `zwlr_data_control_manager_v1`). It needs no focused window and works under dwl and other wlroots compositors.
  The last entry is kept alive when the app that owned it exits.
- X11: the ICCCM `CLIPBOARD` selection. If the compositor has no data-control protocol and `DISPLAY` is set, it
  falls back to XWayland.

## Options and environment

- `-p`: Wayland only. When this call starts the daemon, also record the PRIMARY (middle-click) selection.
- `CB_BACKEND=wayland` or `x11` forces the backend.

Build: `make cb` in `src/`. Man page: `src/manpages/cb.1`.
