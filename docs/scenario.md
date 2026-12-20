# scenario

Keyboard and mouse macro recorder and player. It records input events from evdev devices and replays them
through a virtual uinput device. One C file, no evemu, no cnee, no shell.

```
scenario record [NAME] [DEVICE...]   start recording in the background
scenario stop
scenario play [-s FACTOR] [-n TIMES] NAME
scenario list
scenario show NAME
scenario rename OLD NEW
scenario delete NAME
```

- Default devices: every keyboard and mouse found in `/proc/bus/input/devices`; one recorder per device.
- `-s FACTOR`: playback speed, 2 is twice as fast.
- `-n TIMES`: repeat count, 0 means until Ctrl-C.
- It needs root and runs itself again through `sudo` when it is not root.
- Recordings: `$XDG_DATA_HOME/scenario/NAME.N.evemu` (default `~/.local/share/scenario`), one file per device, in
  the text format of evemu.

**Warning:** a recording of a keyboard contains every key typed, passwords included. Delete such recordings.

Build: `make scenario` in `src/`. Man page: `src/manpages/scenario.1`. There is a Rust version in
`rewrite/scenario`.
