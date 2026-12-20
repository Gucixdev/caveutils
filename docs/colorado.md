# colorado

Colorizes standard input. The idea of grc or ccze, with a fixed set of common patterns and no config file.
Anything it does not recognise passes through unchanged, so putting it at the end of any pipe is safe.

```
some-command | colorado
```

| what | colour |
|---|---|
| `ERROR`, `FATAL` | bold red |
| `WARN`, `WARNING` | bold yellow |
| `INFO` | blue |
| `DEBUG` | dim |
| quoted strings | green |
| IPv4 addresses | cyan |
| numbers | yellow |

Build: `make colorado` in `src/`. There is a Rust version in `rewrite/colorado`.
