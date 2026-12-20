# tgates

Ternary logic gates on the command line, over balanced ternary values. A `TRIT` is `-1`, `0` or `1`. A single
trit or a comma separated list both work; `min`, `max` and `diff` need two lists of the same length.

```
tgates neg TRIT[,TRIT...]
tgates min|max|diff TRIT[,TRIT...] TRIT[,TRIT...]
```

| gate | meaning |
|---|---|
| `neg` | ternary NOT: the negation |
| `min` | ternary AND: the lesser of the two values |
| `max` | ternary OR: the greater of the two values |
| `diff` | three-way compare: -1 if the first is less, 0 if equal, 1 if greater |

```
$ tgates neg 1,0,-1
-1,0,1
$ tgates min 1,0,-1 0,0,1
0,0,-1
$ tgates diff -1,1 1,1
-1,0
```

The definitions are Kleene and Lukasiewicz. Build: `make tgates` in `src/`. There is a Rust version in
`rewrite/tgates`.
