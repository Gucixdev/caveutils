# Bundled examples: which program they run

The demos in `.autodemo/examples/` carry no machine paths. `$AUTODEMO_ROOT` is this repository; `frost` and `filem8` are taken from
`PATH` unless `FROST` / `FILEM8` name the binary; the netman demo adds `$NETMAN_BIN` to `PATH` when it is set.
`FROST=~/src/frost/target/release/frost autodemo preview .autodemo/examples/frost.demo` shows a screen from a build you made.

Back to the [README](../README.md).
