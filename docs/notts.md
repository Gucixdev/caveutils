# notts

Notification daemon and sender in one program. It speaks the D-Bus protocol itself, so it needs no libdbus and
no other library. Without arguments it runs as the `org.freedesktop.Notifications` daemon on the session bus.
Stop other daemons (dunst, mako) first: only one may own the name.

```
notts                                               run the daemon
notts send [-u low|normal|critical] [-t MS] [-a APP] SUMMARY [BODY]
notts history [N]                                   the last N notifications (default 20)
notts last                                          the newest one, for a status bar
notts dnd on|off|status                             do not disturb
```

`send` talks to whichever daemon runs and prints the notification id. In do-not-disturb mode notifications are
logged but silent; critical ones always pass.

Every notification is logged, and hooks and forwards can act on it.

## Files

- `~/.config/notts/config`: one `key value` per line.
  - `hook CMD`: run for every notification, with `NOTTS_ID`, `NOTTS_APP`, `NOTTS_SUMMARY`, `NOTTS_BODY` and
    `NOTTS_URGENCY` set.
  - `discord WEBHOOK_URL`, `telegram TOKEN CHAT_ID [BASE_URL]`: forward to these services (they need `curl`).
  - `ignore APP`.
  - A value written `@NAME` is read from the environment variable `NAME` or from a line `NAME=value` in
    `~/.secrets`, so the webhook and the token stay out of the config. curl gets its options on stdin, so they do
    not show in the process list.
  - Nothing is sent anywhere unless the line is in the config. There is no WhatsApp support (no free official API).
- `~/.local/state/notts/history`: tab separated log.
- `$XDG_RUNTIME_DIR/notts.last`: the newest notification.

Build: `make notts` in `src/`. Man page: `src/manpages/notts.1`. The folder [notify](../notify) is a separate
program that sends one message to every channel you enabled.
