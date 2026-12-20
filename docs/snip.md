# snip

Command snippet manager with tags, in the spirit of [pet](https://github.com/knqyf263/pet). It keeps commands you
want to find again.

```
snip add [-t TAGS] [-d DESC] [--] COMMAND...   store a snippet (COMMAND from stdin when absent)
snip list [-t TAG]                             print the snippets
snip pick [-t TAG]                             choose one, fill the placeholders, print the command
snip run  [-t TAG]                             like pick, then run it with sh -c
snip rm   [-t TAG]                             choose a snippet and delete it
snip tags                                      every tag and how many snippets carry it
snip edit                                      open the store in $EDITOR (vi when unset)
snip init bash|zsh                             print shell code for the key binding
```

- A snippet has a command, an optional description and optional comma separated tags. A command that is already
  stored is refused.
- Choosing happens in `fzf` when one is on `PATH`, else in a numbered menu on the terminal.
- A command may contain placeholders `<name>` or `<name=default>`. They are asked for when the snippet is picked;
  the same name is asked once.
- After `eval "$(snip init bash)"` in your rc file, **Ctrl-X s** in the middle of a command line picks a snippet,
  fills it and puts the text at the cursor. The zsh variant is untested.
- To store the command you just ran: `snip add -t git -d "undo commit" -- !!`

The store is `$SNIP_FILE`, else `$XDG_CONFIG_HOME/snip/snippets`, else `~/.config/snip/snippets`: one snippet per
line, tags, description and command separated by tabs.

Exit status: 0 success, 1 failure or a cancelled pick, 2 usage error.

Build: `make snip` in `src/`. Man page: `src/manpages/snip.1`.
