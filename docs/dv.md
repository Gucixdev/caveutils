# dv

Disk view: sizes a directory recursively and prints the biggest entries first. A non-interactive slice of what
ncdu shows.

```
dv [-n N | --top N] [-v | --verbose] [-q | --quiet] [-exclude PATTERN]... [DIR]
```

`DIR` defaults to the current directory. Output is one line per entry: size, then path.

- `-n N`, `--top N`: how many entries to print (default 20).
- `-v`, `--verbose`: print each directory as it is entered during the scan.
- `-q`, `--quiet`: do not print the final listing.
- `-exclude PATTERN`: skip every directory matching the glob `PATTERN`, so it is not walked at all. Can be given
  several times.

```
$ dv -n 3 deps
  107.4K  deps
   45.0K  deps/libutil
   27.5K  deps/utils
```

Sizes are file sizes (`st_size`), not blocks on disk.

Build: `make dv` in `src/`. There is a Rust version in `rewrite/dv`. The man page `src/manpages/dv.1` still calls the
tool `diskview`.
