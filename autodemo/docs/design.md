# Design

    script -> Cmd list -> executor --tick--> tmux capture-pane -e -> ANSI/SGR grid
                                              -> software renderer (FreeType) layer
                                              -> overlays (caption, pointer) -> frame
                                              -> dedup -> WebPAnimEncoder / ffmpeg

Backends: private tmux, or the built-in Wayland compositor (`src/gui.c`); the later stages work on plain RGBA images.

Back to the [README](../README.md).
