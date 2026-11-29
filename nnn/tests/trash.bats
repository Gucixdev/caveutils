#!/usr/bin/env bats
# Built in freedesktop.org trash (src/trash.h) through `nnn --trash`. Needs bats; runs on a throw-away HOME.
# NNN_BIN selects the binary (default ../nnn). Other filesystem tests use /dev/shm (skipped when it is the same device).

setup() {
	NNN=${NNN_BIN:-$BATS_TEST_DIRNAME/../nnn}
	T=$(mktemp -d "${NNN_TEST_TMP:-/data/dev/nnntest}/trash.XXXXXX")
	export HOME=$T/home XDG_DATA_HOME=$T/data
	mkdir -p "$HOME" "$T/w"
	cd "$T/w"
	TR=$XDG_DATA_HOME/Trash
	unset NNN_TRASH_HOME_ONLY
}

teardown() {
	cd /
	chmod -R u+rwx "$T" 2>/dev/null || true
	[ -n "$SHM" ] && chmod -R u+rwx "$SHM" 2>/dev/null
	[ -n "$SHM" ] && case $SHM in /dev/shm/nnn-trash-test.*) rm -rf "$SHM" ;; esac
	case $T in "${NNN_TEST_TMP:-/data/dev/nnntest}"/trash.*) [ -n "$NNN_TEST_KEEP" ] || rm -rf "$T" ;; esac
}

shm() { # a scratch dir on another filesystem
	[ "$(stat -c %d /dev/shm)" != "$(stat -c %d "$T")" ] || skip "/dev/shm is on the same device"
	SHM=$(mktemp -d /dev/shm/nnn-trash-test.XXXXXX)
}

@test "file: moved, content kept, .trashinfo has Path and DeletionDate" {
	echo hello > f.txt
	run "$NNN" --trash f.txt
	[ "$status" -eq 0 ]
	[ ! -e f.txt ]
	[ "$(cat "$TR/files/f.txt")" = hello ]
	grep -qx '\[Trash Info\]' "$TR/info/f.txt.trashinfo"
	grep -qx "Path=$T/w/f.txt" "$TR/info/f.txt.trashinfo"
	grep -Eq '^DeletionDate=[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}$' "$TR/info/f.txt.trashinfo"
}

@test "empty directory" {
	mkdir e
	run "$NNN" --trash e
	[ "$status" -eq 0 ]
	[ ! -e e ]
	[ -d "$TR/files/e" ]
	[ -f "$TR/info/e.trashinfo" ]
}

@test "non-empty directory with nested content comes back identical" {
	mkdir -p d/a/b d/c
	echo one > d/a/b/1; echo two > d/c/2; : > d/empty; chmod 600 d/c/2
	cp -a d ref
	run "$NNN" --trash d
	[ "$status" -eq 0 ]
	[ ! -e d ]
	diff -r ref "$TR/files/d"
	[ "$(stat -c %a "$TR/files/d/c/2")" = 600 ]
}

@test "name collision: f, f.2, f.3 and each .trashinfo points at its own original" {
	mkdir other
	echo 1 > f; "$NNN" --trash f
	echo 2 > f; "$NNN" --trash f
	echo 3 > other/f; "$NNN" --trash other/f
	[ "$(cat "$TR/files/f")" = 1 ]
	[ "$(cat "$TR/files/f.2")" = 2 ]
	[ "$(cat "$TR/files/f.3")" = 3 ]
	grep -qx "Path=$T/w/f" "$TR/info/f.2.trashinfo"
	grep -qx "Path=$T/w/other/f" "$TR/info/f.3.trashinfo"
}

@test "collision with a directory of the same name" {
	mkdir x; echo a > x/in; "$NNN" --trash x
	mkdir x; echo b > x/in; "$NNN" --trash x
	[ "$(cat "$TR/files/x/in")" = a ]
	[ "$(cat "$TR/files/x.2/in")" = b ]
}

@test "symlinks (dangling and to a directory): the link moves, the target stays" {
	mkdir tgt; echo keep > tgt/k
	ln -s tgt dl; ln -s /nonexistent-nnn-target dang
	run "$NNN" --trash dl dang
	[ "$status" -eq 0 ]
	[ ! -L dl ] && [ ! -L dang ]
	[ -L "$TR/files/dl" ] && [ "$(readlink "$TR/files/dl")" = tgt ]
	[ -L "$TR/files/dang" ]
	[ "$(cat tgt/k)" = keep ]
}

@test "directory with an unreadable child: same filesystem is a rename and works" {
	[ "$(id -u)" -ne 0 ] || skip "root reads everything"
	mkdir -p d/locked; echo s > d/locked/secret; chmod 000 d/locked
	run "$NNN" --trash d
	[ "$status" -eq 0 ]
	[ ! -e d ]
	[ -d "$TR/files/d/locked" ]
	chmod 700 "$TR/files/d/locked"
	[ "$(cat "$TR/files/d/locked/secret")" = s ]
}

@test "unreadable child on another device with copy fallback: fails, original untouched, trash has no leftovers" {
	[ "$(id -u)" -ne 0 ] || skip "root reads everything"
	shm
	mkdir -p "$SHM/d/locked"; echo s > "$SHM/d/locked/secret"; echo ok > "$SHM/d/ok"; chmod 000 "$SHM/d/locked"
	NNN_TRASH_HOME_ONLY=1 run "$NNN" --trash "$SHM/d"
	[ "$status" -ne 0 ]
	[[ $output == *"original is untouched"* ]]
	[ -d "$SHM/d" ] && [ "$(cat "$SHM/d/ok")" = ok ]
	chmod 700 "$SHM/d/locked"; [ "$(cat "$SHM/d/locked/secret")" = s ]
	[ -z "$(ls -A "$TR/files")" ] && [ -z "$(ls -A "$TR/info")" ]
}

@test "other device: per-mount .Trash-UID, Path relative to the mount" {
	shm
	mkdir -p "$SHM/dir/sub"; echo x > "$SHM/dir/sub/f"
	run "$NNN" --trash "$SHM/dir"
	[ "$status" -eq 0 ]
	[ ! -e "$SHM/dir" ]
	[ -f /dev/shm/.Trash-$(id -u)/files/dir/sub/f ] || [ -f /dev/shm/.Trash/$(id -u)/files/dir/sub/f ]
	i=$(ls /dev/shm/.Trash-$(id -u)/info/dir.trashinfo /dev/shm/.Trash/$(id -u)/info/dir.trashinfo 2>/dev/null | head -1)
	grep -qx "Path=${SHM#/dev/shm/}/dir" "$i"
	[ -z "$(ls -A "$TR/files" 2>/dev/null)" ] # nothing went to the home trash
	rm -f "$i"; rm -rf /dev/shm/.Trash-$(id -u)/files/dir # our own test leftovers
}

@test "other device without a usable per-mount trash: copied into the home trash, original removed after" {
	shm
	mkdir -p "$SHM/d/n"; echo x > "$SHM/d/n/f"; ln -s n/f "$SHM/d/l"; chmod 640 "$SHM/d/n/f"
	cp -a "$SHM/d" "$T/ref"
	NNN_TRASH_HOME_ONLY=1 run "$NNN" --trash "$SHM/d"
	[ "$status" -eq 0 ]
	[ ! -e "$SHM/d" ]
	diff -r "$T/ref" "$TR/files/d"
	[ -L "$TR/files/d/l" ]
	[ "$(stat -c %a "$TR/files/d/n/f")" = 640 ]
	grep -qx "Path=$SHM/d" "$TR/info/d.trashinfo"
}

@test "special characters in the name are percent-encoded in Path" {
	echo x > 'a b%c é'
	run "$NNN" --trash 'a b%c é'
	[ "$status" -eq 0 ]
	grep -qx "Path=$T/w/a%20b%25c%20%C3%A9" "$TR/info/a b%c é.trashinfo"
}

@test "missing file: error on stderr, exit 1, the others are still trashed" {
	echo x > ok
	run "$NNN" --trash nope ok
	[ "$status" -eq 1 ]
	[[ $output == *"nope"* ]]
	[ -f "$TR/files/ok" ]
}

@test "refuses . .. and things already in the trash" {
	run "$NNN" --trash .
	[ "$status" -eq 1 ]
	echo x > f; "$NNN" --trash f
	run "$NNN" --trash "$TR/files/f"
	[ "$status" -eq 1 ]
	[ -f "$TR/files/f" ]
}
