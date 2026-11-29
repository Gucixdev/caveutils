# unused

Tools that are not built or installed any more, kept for their code.

- `sudo.c`, `sudo.1`: own `sudo`. Installed without the setuid bit in `/usr/local/bin` it hid the system `sudo` and
  nothing could be run as root (2026-11-29). Build it by hand if ever needed: `cc -O2 -o sudo sudo.c -lpam`.
