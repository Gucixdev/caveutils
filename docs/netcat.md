# netcat

A minimal TCP pipe: stdin and stdout go both ways over one socket.

```
netcat HOST PORT   connect to HOST:PORT
netcat -l PORT     listen on PORT for one connection
```

Scope on purpose: TCP over IPv4, one connection, no UDP. Use the real `nc(1)` for anything more.

Build: `make netcat` in `src/`. Man page: `src/manpages/netcat.1`.
