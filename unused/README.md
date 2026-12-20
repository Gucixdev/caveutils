# unused

Tools that are not built or installed any more, kept for their code.

- `sudo.c`, `sudo.1`: own `sudo`. Installed without the setuid bit in `/usr/local/bin` it hid the system `sudo` and
  nothing could be run as root (2026-11-29). Build it by hand if ever needed: `cc -O2 -o sudo sudo.c -lpam`.
- `man.c`, `man.1`: a minimal manual-page viewer. Moved here 2026-12-20: man-db and mandoc do the job. A copy built on
  2026-11-27 may still sit in `/usr/local/bin/man` and hide the system `man`; remove it with `sudo rm /usr/local/bin/man`.
- `rm.c`, `rm.1`, `rm.test`: `rm` with a progress bar for `-r`, every other call handed to `/usr/bin/rm`. Moved here
  2026-12-20: uutils-coreutils is in the repos. Built by hand it needs the src/ include flags (see `src/Makefile`).
