#!/usr/bin/env python3
"""bench.py: time nnn (C vs Rust) on flat directories in a pty: start to first screen with the first entry, to exit after q,
peak RSS (median of RUNS, default 5). The pty answers the terminal query (DA1) at once, as a real terminal does; the C
version otherwise waits 150 ms for it at start.
usage: bench.py [RUNS]        needs bench/mkdirs.sh run first (makes dirs/1000, 50000, 300000 next to this file).
env:   NNN_BENCH_DIRS  where the test directories are (default: dirs/ next to this file)
       NNN_C   the C binary   (default: nnn on PATH)
       NNN_RS  the Rust one   (default: ../target/release/nnn, from `cargo build --release` in the crate)"""
import os, pty, sys, time, select, struct, fcntl, termios, resource, statistics as st
here = os.path.dirname(os.path.abspath(__file__))
BINS = {'C': os.environ.get('NNN_C') or __import__('shutil').which('nnn'), 'Rust': os.environ.get('NNN_RS') or here + '/../target/release/nnn'}
RUNS = int(sys.argv[1]) if len(sys.argv) > 1 else 5
def run(binp, d, first):
    pid, fd = pty.fork()
    if pid == 0:
        env = {k: v for k, v in os.environ.items() if not k.startswith('NNN_')}
        env['TERM'] = 'xterm-256color'; env['HOME'] = here + '/home'
        os.execve(binp, [binp, d], env)
    fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack('HHHH', 40, 120, 0, 0))
    t0 = time.perf_counter(); buf = b''; tfirst = None
    while tfirst is None and time.perf_counter() - t0 < 60:
        r, _, _ = select.select([fd], [], [], 0.05)
        if r:
            try: chunk = os.read(fd, 65536)
            except OSError: break
            buf += chunk
            if b'\x1b[c' in chunk: os.write(fd, b'\x1b[?62;c')   # a real terminal answers DA1 at once
            if first in buf: tfirst = time.perf_counter() - t0
    os.write(fd, b'q'); tq = time.perf_counter()
    while True:
        r, _, _ = select.select([fd], [], [], 0.05)
        if r:
            try: os.read(fd, 65536)
            except OSError: p, status, ru = os.wait4(pid, 0); break
        p, status, ru = os.wait4(pid, os.WNOHANG)
        if p: break
    return tfirst, time.perf_counter() - t0, ru.ru_maxrss
DIRS = os.environ.get('NNN_BENCH_DIRS') or here + '/dirs'
if not os.path.isdir(DIRS): sys.exit('bench.py: ' + DIRS + ' is missing, run bench/mkdirs.sh first')
os.makedirs(here + '/home', exist_ok=True)
print(f"{'files':>8} {'bin':>5} {'first screen ms':>16} {'total ms':>9} {'peak RSS MB':>12}")
for n in sorted(int(x) for x in os.listdir(DIRS)):
    d = f'{DIRS}/{n}'
    for name, b in BINS.items():
        rs = [run(b, d, b'file_0000001') for _ in range(RUNS)]
        f = [r[0] * 1000 for r in rs if r[0] is not None]
        print(f"{n:>8} {name:>5} {st.median(f) if f else float('nan'):>16.1f} {st.median(r[1] for r in rs)*1000:>9.1f} {st.median(r[2] for r in rs)/1024:>12.1f}")
