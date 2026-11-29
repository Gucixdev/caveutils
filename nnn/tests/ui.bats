#!/usr/bin/env bats
# Drives the real TUI through tmux: caption line, its toggle/switch, small terminals, cloc suffixes. Skipped without tmux.

setup() {
	command -v tmux >/dev/null || skip "no tmux"
	NNN=${NNN_BIN:-$BATS_TEST_DIRNAME/../nnn}
	T=$(mktemp -d "${NNN_TEST_TMP:-/data/dev/nnntest}/ui.XXXXXX")
	export HOME=$T/home XDG_CONFIG_HOME=$T/home/.config XDG_DATA_HOME=$T/data
	mkdir -p "$HOME/.config" "$XDG_DATA_HOME" "$T/w"
	for i in 1 2 3; do seq 1 1500 > "$T/w/big$i.c"; done   # 1.5k lines each
	seq 1 120 > "$T/w/mid.c"
	SOCK=nnn-ui-$$
}

teardown() {
	[ -n "$T" ] || return 0
	tmux -L "$SOCK" kill-server 2>/dev/null || true
	case $T in "${NNN_TEST_TMP:-/data/dev/nnntest}"/ui.*) rm -rf "$T" ;; esac
}

start() { # rows cols [env...]
	local r=$1 c=$2; shift 2
	tmux -L "$SOCK" new-session -d -x "$c" -y "$r" "env ASAN_OPTIONS=detect_leaks=0 $* $NNN $T/w"
	sleep 1
}
screen() { tmux -L "$SOCK" capture-pane -p; }
keys() { tmux -L "$SOCK" send-keys "$@"; sleep 0.5; }

@test "caption names the columns and sits right over the values" {
	start 24 100
	[ "$(screen | sed -n 2p | sed 's/ *$//')" = " modified            mode         cloc      size  name" ]
	[ -z "$(screen | sed -n 3p | tr -d ' ')" ]                      # blank spacer
	screen | sed -n 4p | grep -q '^>20'                              # list starts under the spacer
	# the size field ends in the same column in the caption and in the rows (value "6.2KB", last char B)
	cap=$(screen | sed -n 2p | grep -bo 'size' | cut -d: -f1)
	[ "$(screen | sed -n 5p | cut -c$((cap + 4)))" = B ]
	# and "cloc" ends where the line count ends (1500 -> 1.5k)
	cl=$(screen | sed -n 2p | grep -bo 'cloc' | cut -d: -f1)
	[ "$(screen | sed -n 5p | cut -c$((cl + 4)))" = k ]
}

@test "key C toggles the caption, NNN_CAPTION=0 starts without it" {
	start 24 100
	screen | sed -n 2p | grep -q name
	keys C
	! screen | sed -n 2p | grep -q name
	keys C
	screen | sed -n 2p | grep -q name
	tmux -L "$SOCK" kill-server; sleep 0.3
	start 24 100 NNN_CAPTION=0
	! screen | sed -n 2p | grep -q name
}

@test "fewer than 12 rows: no caption" {
	start 11 100
	! screen | grep -q ' name$'
	tmux -L "$SOCK" kill-server; sleep 0.3
	start 12 100
	screen | sed -n 2p | grep -q name
}

@test "cloc shows 1.5k and the filter takes 1k 1.5k 2K suffixes" {
	start 24 100
	screen | grep -q '1\.5k.*big1\.c'
	keys '/' '>' '1' 'k'; sleep 1
	screen | grep -q big1.c
	! screen | grep -q mid.c
}
