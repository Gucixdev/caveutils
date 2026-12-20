# trash

Moves files to the freedesktop.org Trash instead of deleting them, so a file manager can restore them. Meant for
AI agents and scripts that must not run `rm`.

```
trash [--] FILE...
```

- Each `FILE` (a file, a directory with everything in it, or a symlink) goes to `$XDG_DATA_HOME/Trash`, else
  `~/.local/share/Trash`. The file lands in `files/` and `info/NAME.trashinfo` keeps its original absolute path
  and the time. trash-cli is not needed.
- A name that is already in the Trash becomes `NAME.2`, `NAME.3` and so on.
- A `FILE` on another filesystem is moved with `mv`.
- A symlink is trashed as the link; its target stays where it is.
- It prints `trashed: FILE` for each file moved.
- `--` ends the options, for a name that starts with a dash.

Exit status: 0 when every file was trashed; 1 when any was missing, was `.`, `..` or `/`, or could not be moved.
The other files are still trashed.

Build: `make trash` in `src/`. Man page: `src/manpages/trash.1`. See also [fuck](fuck.md), whose `trash` mode
turns `rm` into this.
