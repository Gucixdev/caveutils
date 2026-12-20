# tree

A `tree(1)` compatible directory listing, written from scratch. Its output is tested against the real `tree` when
that is installed (`make test` in `src/`).

```
tree [-acdfghilnpqrstuvxACDFJNQUX] [-L level] [-P pattern] [-I pattern]
     [-o file] [--dirsfirst] [--filesfirst] [--sort=name|version|mtime|ctime|none]
     [--noreport] [--prune] [--matchdirs] [--ignore-case] [--si]
     [--filelimit n] [--timefmt fmt] [--charset ascii|utf-8] [--] [directory ...]
```

The options mean what they mean in `tree(1)`; the full list is in the man page `src/manpages/tree.1`.

Build: `make tree` in `src/`. There is a Rust version in `rewrite/tree`.
