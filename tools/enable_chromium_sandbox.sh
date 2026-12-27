#!/bin/sh
set -eu
target=/usr/bin/chromium
expected=/usr/local/share/chromium/chrome-linux/chrome
while [ -L "$target" ]; do
    link=$(readlink "$target") || break
    case "$link" in
        /*) target=$link ;;
        *) target=$(dirname -- "$target")/$link ;;
    esac
done
if [ ! -e "$target" ]; then
    printf 'unexpected Chromium executable: %s; expected %s\n' "$target" "$expected" >&2
    exit 1
fi
resolved=$(CDPATH='' cd -P -- "$(dirname -- "$target")" && printf '%s/%s\n' "$(pwd -P)" "$(basename -- "$target")")
if [ "$resolved" != "$expected" ]; then
    printf 'unexpected Chromium executable: %s; expected %s\n' "$resolved" "$expected" >&2
    exit 1
fi
sudo apparmor_parser -r .github/chromium.apparmor
