#!/usr/bin/env bats
# scripts/opener and scripts/smart-edit with fake programs only. PATH holds the fakes and a few coreutils, and no
# display is set, so no real window can open.

setup() {
    HERE="$(cd "$BATS_TEST_DIRNAME/.." && pwd)"
    T="$BATS_TEST_TMPDIR"    # bats removes it itself
    OLD_PATH="$PATH"
    mkdir -p "$T/bin" "$T/sys" "$T/files" "$T/home/Downloads"
    for tool in bash env sh file readlink setsid awk sed grep cat mv mkdir basename dirname sleep tar unzip cp ln chmod; do
        ln -s "$(command -v $tool)" "$T/sys/$tool"
    done
    for prog in frost imv mpv vlc ffplay emacs nsxiv display less notify-send; do
        printf '#!/bin/sh\necho "%s $*" >> "%s/log"\n' "$prog" "$T" > "$T/bin/$prog"
        chmod +x "$T/bin/$prog"
    done
    # firefox and gimp are flatpaks on this machine
    cat > "$T/bin/flatpak" <<EOF
#!/bin/sh
if [ "\$1" = info ]; then case "\$2" in org.mozilla.firefox|org.gimp.GIMP) exit 0 ;; *) exit 1 ;; esac; fi
echo "flatpak \$*" >> "$T/log"
EOF
    chmod +x "$T/bin/flatpak"
    printf '%%PDF-1.4\n%%%%EOF\n' > "$T/files/a.pdf"
    echo '{"a": 1}' > "$T/files/a.json"
    printf '\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\0\1\0\0\0\1\10\2\0\0\0\x90wS\xde' > "$T/files/a.png"
    printf 'GIF89a\1\0\1\0\0\0\0;' > "$T/files/a.gif"
    echo 'hello' > "$T/files/a.txt"
    echo '<p>x</p>' > "$T/files/a.html"
    export OPENER_CONF="$T/conf/programs.conf" HOME="$T/home" PATH="$T/bin:$T/sys"
    unset DISPLAY WAYLAND_DISPLAY DBUS_SESSION_BUS_ADDRESS
    OPENER="$HERE/scripts/opener"
    EDIT="$HERE/scripts/smart-edit"
}

teardown() { PATH="$OLD_PATH"; }

# a window program is started apart, so its line may come a moment later
log() {
    local i
    for ((i = 0; i < 40; i++)); do [ -s "$T/log" ] && break; sleep 0.05; done
    cat "$T/log" 2>/dev/null
}

@test "Enter on a pdf with no terminal opens firefox and asks nothing" {
    run bash "$OPENER" "$T/files/a.pdf" </dev/null
    [ "$status" -eq 0 ]
    [[ "$(log)" == "flatpak run --file-forwarding org.mozilla.firefox @@ $T/files/a.pdf @@" ]]
    [[ "$output" != *"1)"* ]]
}

@test "Enter on a json opens firefox" {
    run bash "$OPENER" "$T/files/a.json" </dev/null
    [[ "$(log)" == *"org.mozilla.firefox @@ $T/files/a.json @@" ]]
}

@test "a file the firefox sandbox already sees is passed as a plain path" {
    cp "$T/files/a.pdf" "$T/home/Downloads/b.pdf"
    run bash "$OPENER" "$T/home/Downloads/b.pdf" </dev/null
    [[ "$(log)" == "flatpak run org.mozilla.firefox $T/home/Downloads/b.pdf" ]]
}

@test "Enter on a picture opens imv" {
    run bash "$OPENER" "$T/files/a.png" </dev/null
    [[ "$(log)" == "imv $T/files/a.png" ]]
}

@test "without an X server the X programs are not offered, with one they are" {
    run bash "$OPENER" --list "$T/files/a.png"
    [[ "$output" == *"image"*"imv mpv gimp"* ]]
    [[ "$output" != *nsxiv* && "$output" != *display* ]]
    DISPLAY=:9 run bash "$OPENER" --list "$T/files/a.png"
    [[ "$output" == *"nsxiv display"* ]]
}

@test "a program that is not installed is not offered" {
    run bash "$OPENER" --list "$T/files/a.png"
    [[ "$output" != *krita* ]]
}

@test "Enter on text without a terminal does not pick a terminal program" {
    run bash "$OPENER" "$T/files/a.txt" </dev/null
    [[ "$(log)" == *"firefox"* ]]
}

@test "e on text goes straight to frost" {
    run bash "$EDIT" "$T/files/a.txt" </dev/null
    [[ "$(log)" == "frost $T/files/a.txt" ]]
    [[ "$output" != *"1)"* ]]
}

@test "e on a json asks, and a bare Enter takes the first" {
    run bash "$EDIT" "$T/files/a.json" <<< ""
    [[ "$output" == *"1) firefox"* && "$output" == *"2) frost"* ]]
    [[ "$(log)" == *"org.mozilla.firefox"* ]]
}

@test "e on a json: 2 opens frost" {
    run bash "$EDIT" "$T/files/a.json" <<< "2"
    [[ "$(log)" == "frost $T/files/a.json" ]]
}

@test "e: q opens nothing" {
    run bash "$EDIT" "$T/files/a.json" <<< "q"
    sleep 0.2
    [ ! -e "$T/log" ]
}

@test "d2 opens the second and makes it the first from then on, comments kept" {
    run bash "$EDIT" "$T/files/a.json" <<< "d2"
    [[ "$(log)" == "frost $T/files/a.json" ]]
    run bash "$OPENER" --list "$T/files/a.json"
    [[ "$output" == *"frost firefox"* ]]
    grep -q '^#' "$OPENER_CONF"
    grep -q '^json? *frost firefox emacs' "$OPENER_CONF"
}

@test "d2 is remembered also for a kind an older list does not have yet" {
    mkdir -p "${OPENER_CONF%/*}"
    printf '# my list\ntext frost\n' > "$OPENER_CONF"
    run bash "$EDIT" "$T/files/a.gif" <<< "d3"
    [[ "$(log)" == "vlc --demux=avformat --repeat $T/files/a.gif" ]]
    run bash "$OPENER" --list "$T/files/a.gif"
    [[ "$output" == "gif: vlc mpv imv ffplay"* ]]
    grep -q '^text frost' "$OPENER_CONF"
}

@test "c in the menu opens the one list in frost" {
    run bash "$EDIT" "$T/files/a.json" <<< "c"
    [[ "$(log)" == "frost $OPENER_CONF" ]]
}

@test "a line you write yourself wins, and a type without ? never asks" {
    mkdir -p "${OPENER_CONF%/*}"
    printf 'json  mpv vlc\n' > "$OPENER_CONF"
    run bash "$EDIT" "$T/files/a.json" <<< "2"
    [[ "$(log)" == "mpv "*"$T/files/a.json" ]]
}

@test "a picture in mpv stays on screen" {
    mkdir -p "${OPENER_CONF%/*}"
    printf 'image mpv\n' > "$OPENER_CONF"
    run bash "$OPENER" "$T/files/a.png" </dev/null
    [[ "$(log)" == *"--image-display-duration=inf"* ]]
}

@test "Enter on a gif plays it in mpv, over and over" {
    run bash "$OPENER" "$T/files/a.gif" </dev/null
    [[ "$(log)" == "mpv --no-config --loop-file=inf --image-display-duration=inf --force-window=yes $T/files/a.gif" ]]
}

@test "e on a gif asks between the players" {
    run bash "$EDIT" "$T/files/a.gif" <<< "q"
    [[ "$output" == *"1) mpv"*"2) imv"*"3) vlc"*"4) ffplay"* ]]
}

@test "a gif in vlc moves and repeats" {
    # vlc's own pick for a gif shows one still frame; the ffmpeg reader animates it
    run bash "$EDIT" "$T/files/a.gif" <<< "3"
    [[ "$(log)" == "vlc --demux=avformat --repeat $T/files/a.gif" ]]
}

@test "a gif in ffplay loops" {
    run bash "$EDIT" "$T/files/a.gif" <<< "4"
    [[ "$(log)" == "ffplay -loop 0 $T/files/a.gif" ]]
}

@test "a video opens as the players do by themselves" {
    mkdir -p "${OPENER_CONF%/*}"
    printf 'gif vlc\n' > "$OPENER_CONF"
    printf '\0\0\0\x18ftypmp42\0\0\0\0mp42isom' > "$T/files/a.mp4"
    run bash "$OPENER" "$T/files/a.mp4" </dev/null
    [[ "$(log)" == "mpv --force-window=yes $T/files/a.mp4" ]]
}

@test "the helper that reads the log waits for a program that writes late" {
    printf '#!/bin/sh\nsleep 0.4\necho "imv $*" >> "%s/log"\n' "$T" > "$T/bin/imv"
    run bash "$OPENER" "$T/files/a.png" </dev/null
    [[ "$(log)" == "imv $T/files/a.png" ]]
}

@test "when nothing can open a file it says so instead of doing nothing" {
    mkdir -p "${OPENER_CONF%/*}"
    printf 'pdf zathura\n' > "$OPENER_CONF"
    run bash "$OPENER" "$T/files/a.pdf" </dev/null
    [ "$status" -ne 0 ]
    [[ "$(log)" == "notify-send "*"a.pdf"* ]]
}

@test "EDITOR called with more than a file goes to frost untouched" {
    run bash "$EDIT" +12 "$T/files/a.json" </dev/null
    [[ "$(log)" == "frost +12 $T/files/a.json" ]]
}

@test "e on a new file that is not there yet goes to frost" {
    run bash "$EDIT" "$T/files/new.json" </dev/null
    [[ "$(log)" == "frost $T/files/new.json" ]]
}

@test "smart-edit works through a symlink, as in ~/.local/bin" {
    ln -s "$EDIT" "$T/sys/smart-edit"
    run bash "$T/sys/smart-edit" "$T/files/a.txt" </dev/null
    [[ "$(log)" == "frost $T/files/a.txt" ]]
}
