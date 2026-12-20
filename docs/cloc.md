# cloc

Counts lines of code per language: files, lines, code, comment and blank lines, and the share of code.

```
cloc [--table | --files] [ROOT]
```

`ROOT` defaults to the current directory.

```
$ cloc deps
language       files     lines      code   comment     blank   code%
---------------------------------------------------------------------
C/C++ hdr         11      4150      2370      1286       494   57.1%
...
TOTAL             34     18057     14679      1959      1419   81.3%
```

- no option: the table above, one row per language and a `TOTAL` row.
- `--table`: the same numbers as `|` separated lines, for scripts.
- `--files`: one `|` separated line per file (`file|lines|code|comment|blank|language`).

Build: `make cloc` in `src/`. There is a Rust version in `rewrite/cloc`.
